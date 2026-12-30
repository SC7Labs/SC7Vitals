//! Minimal read-only NVML bindings. The pinned symbol versions and repr(C)
//! fields below correspond to the Linux driver ABI in NVIDIA's nvml.h.
use super::{lane_count, pci_id, rank, ComputeProcess, Gpu, MIB};
use libloading::Library;
use std::ffi::{c_char, c_void};
use std::{collections::BTreeMap, sync::Arc, time::Instant};

mod traffic;

const BACKGROUND_PCIE_MS: u64 = 100;

type Device = *mut c_void;
type Status = i32;
type Init = unsafe extern "C" fn() -> Status;
type Read<T> = unsafe extern "C" fn(Device, *mut T) -> Status;
type Indexed = unsafe extern "C" fn(Device, u32, *mut u32) -> Status;
type Count = unsafe extern "C" fn(*mut u32) -> Status;
type Handle = unsafe extern "C" fn(u32, *mut Device) -> Status;
type Name = unsafe extern "C" fn(Device, *mut c_char, u32) -> Status;
type Processes = unsafe extern "C" fn(Device, *mut u32, *mut Process) -> Status;

#[repr(C)]
#[derive(Default)]
struct Pci {
    legacy: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    device_id: u32,
    subsystem: u32,
    address: [u8; 32],
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    version: u32,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct LegacyMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Default, Clone)]
struct Process {
    pid: u32,
    memory: u64,
    gpu_instance: u32,
    compute_instance: u32,
}

#[repr(C)]
#[derive(Default)]
struct Fan {
    version: u32,
    index: u32,
    rpm: u32,
}

#[repr(C)]
#[derive(Default)]
struct Temperature {
    version: u32,
    sensor: u32,
    degrees: i32,
}

fn version<T>(v: u32) -> u32 {
    (v << 24) | std::mem::size_of::<T>() as u32
}

struct Inventory {
    sampled: Instant,
    fan_rpm: Option<f64>,
    fan_pct: Option<f64>,
    power_limit_w: Option<f64>,
    compute: Option<Vec<ComputeProcess>>,
    graphics: Option<Vec<ComputeProcess>>,
}

struct Metadata {
    device_id: u32,
    subsystem: u32,
    name: String,
    supported: Option<u64>,
    thermal_limit_c: Option<f64>,
}

pub(super) struct Client {
    metadata: BTreeMap<String, Metadata>,
    inventory: BTreeMap<String, Inventory>,
    traffic: BTreeMap<String, Option<traffic::Reader>>,
    driver: Arc<Driver>,
}

struct Driver {
    lib: Library,
    shutdown: Init,
}

impl Drop for Driver {
    fn drop(&mut self) {
        // SAFETY: the last reader owns the initialized library through shutdown.
        unsafe {
            (self.shutdown)();
        }
    }
}

impl Client {
    pub(super) fn open() -> Option<Self> {
        // SAFETY: load only the driver's standard SONAME through the system
        // loader. No configurable paths. Function signatures match nvml.h.
        unsafe {
            let lib = Library::new("libnvidia-ml.so.1").ok()?;
            let shutdown = *lib.get::<Init>("nvmlShutdown").ok()?;
            let init = lib.get::<Init>("nvmlInit_v2").ok()?;
            if init() != 0 {
                return None;
            }
            Some(Self {
                driver: Arc::new(Driver { lib, shutdown }),
                metadata: BTreeMap::new(),
                inventory: BTreeMap::new(),
                traffic: BTreeMap::new(),
            })
        }
    }

    pub(super) fn sample(&mut self, interval_ms: u64, inventory_ms: u64) -> Option<Vec<Gpu>> {
        if !use_background_pcie(interval_ms, inventory_ms) {
            self.traffic.clear();
        }
        // SAFETY: NVML writes to initialized local outputs. Never dereference
        // opaque handles. A failed or null device can't be passed to readers.
        unsafe {
            let count_fn = *self.driver.lib.get::<Count>("nvmlDeviceGetCount_v2").ok()?;
            let handle_fn = *self
                .driver
                .lib
                .get::<Handle>("nvmlDeviceGetHandleByIndex_v2")
                .ok()?;
            let mut count = 0u32;
            if count_fn(&mut count) != 0 || count > 1024 {
                return None;
            }
            let mut devices = Vec::new();
            for index in 0..count {
                let mut device = std::ptr::null_mut();
                if handle_fn(index, &mut device) == 0 && !device.is_null() {
                    devices.extend(self.device(device, interval_ms, inventory_ms));
                }
            }
            self.inventory
                .retain(|id, _| devices.iter().any(|v| v.id == *id));
            self.metadata
                .retain(|id, _| self.inventory.contains_key(id));
            self.traffic.retain(|id, _| self.inventory.contains_key(id));
            Some(devices)
        }
    }

    fn device(&mut self, dev: Device, interval_ms: u64, inventory_ms: u64) -> Option<Gpu> {
        // SAFETY: private reader invoked only for handles obtained above.
        // Keep each requested symbol adjacent to its exact output type.
        macro_rules! read {
            ($symbol:literal, $ty:ty, $value:expr) => {{
                let mut value: $ty = $value;
                unsafe {
                    self.driver
                        .lib
                        .get::<Read<$ty>>($symbol)
                        .ok()
                        .and_then(|f| (f(dev, &mut value) == 0).then_some(value))
                }
            }};
        }
        macro_rules! indexed {
            ($symbol:literal, $index:literal) => {{
                let mut value = 0;
                unsafe {
                    self.driver.lib.get::<Indexed>($symbol).ok().and_then(|f| {
                        (f(dev, $index, &mut value) == 0 && value != u32::MAX)
                            .then_some(f64::from(value))
                    })
                }
            }};
        }
        let pci = read!("nvmlDeviceGetPciInfo_v3", Pci, Pci::default())?;
        let id = pci_id(text(&pci.address)?)?;
        // Keep probing PCI identity on every tick so enumeration changes
        // cannot attach stale inventory to another adapter.
        if self
            .metadata
            .get(&id)
            .is_none_or(|m| m.device_id != pci.device_id || m.subsystem != pci.subsystem)
        {
            self.inventory.remove(&id);
            self.traffic.remove(&id);
            let mut buf = [0u8; 128];
            let name = unsafe {
                self.driver
                    .lib
                    .get::<Name>("nvmlDeviceGetName")
                    .ok()
                    .and_then(|f| {
                        (f(dev, buf.as_mut_ptr().cast(), buf.len() as u32) == 0)
                            .then(|| text(&buf))
                            .flatten()
                    })
            }
            .unwrap_or("NVIDIA GPU")
            .to_string();
            let supported = read!("nvmlDeviceGetSupportedClocksEventReasons", u64, 0)
                .or_else(|| read!("nvmlDeviceGetSupportedClocksThrottleReasons", u64, 0))
                .filter(|bits| *bits != u64::MAX);
            // NVML_TEMPERATURE_THRESHOLD_SLOWDOWN is an absolute reading.
            // A temperature margin or shutdown threshold is not equivalent.
            let thermal_limit_c = indexed!("nvmlDeviceGetTemperatureThreshold", 1)
                .filter(|c| (1.0..=250.).contains(c));
            self.metadata.insert(
                id.clone(),
                Metadata {
                    device_id: pci.device_id,
                    subsystem: pci.subsystem,
                    name,
                    supported,
                    thermal_limit_c,
                },
            );
        }
        let metadata = self.metadata.get(&id)?;
        let events = read!("nvmlDeviceGetCurrentClocksEventReasons", u64, 0)
            .or_else(|| read!("nvmlDeviceGetCurrentClocksThrottleReasons", u64, 0))
            .filter(|bits| *bits != u64::MAX);

        let usage = read!(
            "nvmlDeviceGetUtilizationRates",
            Utilization,
            Utilization::default()
        );
        let temp_c = read!(
            "nvmlDeviceGetTemperatureV",
            Temperature,
            Temperature {
                version: version::<Temperature>(1),
                ..Default::default()
            }
        )
        .map(|t| f64::from(t.degrees))
        .or_else(|| indexed!("nvmlDeviceGetTemperature", 0));

        let allocation = read!(
            "nvmlDeviceGetMemoryInfo_v2",
            Memory,
            Memory {
                version: version::<Memory>(2),
                ..Default::default()
            }
        )
        .map(|m| (m.total, m.used))
        .or_else(|| {
            read!(
                "nvmlDeviceGetMemoryInfo",
                LegacyMemory,
                LegacyMemory::default()
            )
            .map(|m| (m.total, m.used))
        })
        .filter(|(total, used)| *total > 0 && used <= total && *total != u64::MAX);
        // Keep the fast counters independent of the inventory clock.
        let now = Instant::now();
        if self.inventory.get(&id).is_none_or(|v| {
            due(
                now.duration_since(v.sampled).as_millis(),
                interval_ms,
                inventory_ms,
            )
        }) {
            let fan_rpm = read!(
                "nvmlDeviceGetFanSpeedRPM",
                Fan,
                Fan {
                    version: version::<Fan>(1),
                    ..Default::default()
                }
            )
            .and_then(|f| unsigned(f.rpm));

            let clients = |name| unsafe {
                self.driver
                    .lib
                    .get::<Processes>(name)
                    .ok()
                    .and_then(|f| processes(dev, *f))
            };
            let inventory = Inventory {
                sampled: now,
                fan_rpm,
                fan_pct: read!("nvmlDeviceGetFanSpeed", u32, 0).and_then(unsigned),
                power_limit_w: read!("nvmlDeviceGetEnforcedPowerLimit", u32, 0)
                    .and_then(unsigned)
                    .filter(|milliwatts| *milliwatts > 0.)
                    .map(|milliwatts| milliwatts / 1000.),
                compute: clients("nvmlDeviceGetComputeRunningProcesses_v3"),
                graphics: clients("nvmlDeviceGetGraphicsRunningProcesses_v3"),
            };
            self.inventory.insert(id.clone(), inventory);
        }
        let inventory = self.inventory.get(&id)?;
        let traffic = if use_background_pcie(interval_ms, inventory_ms) {
            self.traffic
                .entry(id.clone())
                .or_insert_with(|| traffic::Reader::open(self.driver.clone(), &id))
                .as_ref()
                .map(|reader| reader.sample_at(interval_ms, inventory_ms.min(500)))
                .unwrap_or_default()
        } else {
            self.driver.traffic(dev)
        };
        Some(Gpu {
            id,
            name: metadata.name.clone(),
            vendor: "NVIDIA".into(),
            source: "NVML".into(),
            usage_pct: usage
                .as_ref()
                .map(|u| f64::from(u.gpu))
                .filter(|v| *v <= 100.),
            memory_busy_pct: usage.map(|u| f64::from(u.memory)).filter(|v| *v <= 100.),
            temp_c,
            vram_used_mib: allocation.map(|(_, v)| v as f64 / MIB),
            vram_total_mib: allocation.map(|(v, _)| v as f64 / MIB),
            core_mhz: indexed!("nvmlDeviceGetClockInfo", 0),
            memory_mhz: indexed!("nvmlDeviceGetClockInfo", 2),
            power_w: read!("nvmlDeviceGetPowerUsage", u32, 0)
                .and_then(unsigned)
                .map(|v| v / 1000.),
            power_limit_w: inventory.power_limit_w,
            thermal_limit_c: metadata.thermal_limit_c,
            // SW power cap or HW power brake. SW or HW thermal slowdown.
            power_limited: restricted(metadata.supported, events, 0x04 | 0x80),
            thermal_limited: restricted(metadata.supported, events, 0x20 | 0x40),
            fan_pct: inventory.fan_pct,
            fan_rpm: inventory.fan_rpm,
            fan_process_age_ms: Some(now.duration_since(inventory.sampled).as_millis() as u64),
            pcie_rx_mib_s: traffic.rx,
            pcie_tx_mib_s: traffic.tx,
            pcie_age_ms: traffic.age_ms,
            pcie_generation: read!("nvmlDeviceGetCurrPcieLinkGeneration", u32, 0)
                .filter(|gen| (1..=7).contains(gen)),
            pcie_width: read!("nvmlDeviceGetCurrPcieLinkWidth", u32, 0).and_then(lane_count),
            compute: inventory.compute.clone(),
            graphics: inventory.graphics.clone(),
            ..Default::default()
        })
    }
}

fn use_background_pcie(interval_ms: u64, inventory_ms: u64) -> bool {
    interval_ms <= BACKGROUND_PCIE_MS || (inventory_ms > 0 && interval_ms < 500)
}

fn due(age_ms: u128, interval_ms: u64, inventory_ms: u64) -> bool {
    // Preserve the original power-saving schedule for default slow presets.
    let minimum = if inventory_ms == 0 && interval_ms > 500 {
        2900
    } else {
        inventory_ms
    };
    age_ms >= u128::from(minimum)
}

fn restricted(supported: Option<u64>, current: Option<u64>, mask: u64) -> Option<bool> {
    if current? & mask != 0 {
        Some(true)
    } else {
        (supported? & mask != 0).then_some(false)
    }
}

fn text(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|b| *b == 0)?;
    std::str::from_utf8(&bytes[..end])
        .ok()
        .filter(|s| !s.is_empty())
}

fn unsigned(value: u32) -> Option<f64> {
    (value != u32::MAX).then_some(f64::from(value))
}

unsafe fn processes(dev: Device, query: Processes) -> Option<Vec<ComputeProcess>> {
    const INSUFFICIENT_SIZE: Status = 7;
    let mut records = vec![Process::default(); 16];
    for _ in 0..3 {
        let mut size = records.len() as u32;
        // SAFETY: valid device + v3 symbol from this library. Buffer capacity
        // in records given on every call, even if processes exit mid-query.
        let status = unsafe { query(dev, &mut size, records.as_mut_ptr()) };
        let size = size as usize;
        if status == INSUFFICIENT_SIZE && size > records.len() && size <= 4096 {
            records.resize(size, Process::default());
        } else if status == 0 && size <= records.len() {
            records.truncate(size);
            let mut clients: Vec<_> = records
                .into_iter()
                .filter(|p| p.pid > 0)
                .map(|p| ComputeProcess {
                    pid: p.pid,
                    vram_mib: (p.memory != u64::MAX).then_some(p.memory as f64 / MIB),
                })
                .collect();
            rank(&mut clients);
            return Some(clients);
        } else {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_and_unavailable_values() {
        assert_eq!(version::<Fan>(1), 0x0100000c);
        assert_eq!(version::<Temperature>(1), 0x0100000c);
        assert_eq!(std::mem::size_of::<Pci>(), 68);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(version::<Memory>(2), 0x02000028);
        assert_eq!(text(b"GPU\0tail"), Some("GPU"));
        assert_eq!(text(b"unterminated"), None);
        assert_eq!(unsigned(0), Some(0.));
        assert_eq!(unsigned(u32::MAX), None);
    }

    #[test]
    fn inventory_intervals_and_supported_clock_events() {
        assert!(due(0, 100, 0));
        assert!(due(0, 50, 0));
        assert!(!due(999, 100, 1000));
        assert!(due(1000, 100, 1000));
        assert!(!due(2000, 1000, 0));
        assert!(due(3000, 1000, 0));
        assert_eq!(restricted(Some(0xff), Some(0x08), 0x60), Some(false));
        assert_eq!(restricted(Some(0x04), Some(0x04), 0x60), None);
        assert_eq!(restricted(None, Some(0), 0x60), None);
        assert_eq!(restricted(Some(0xff), None, 0x84), None);
        assert_eq!(restricted(None, Some(0x40), 0x60), Some(true));
        assert_eq!(restricted(Some(0xff), Some(0x80), 0x84), Some(true));
    }

    #[test]
    fn client_list_changes_between_queries() {
        unsafe extern "C" fn changing(_: Device, size: *mut u32, out: *mut Process) -> Status {
            unsafe {
                if *size < 21 {
                    *size = 21;
                    return 7;
                }
                *size = 2;
                (*out).pid = 42;
                (*out).memory = u64::MAX;
                (*out.add(1)).pid = 43;
                (*out.add(1)).memory = 2097152;
                0
            }
        }
        unsafe extern "C" fn corrupt(_: Device, size: *mut u32, _: *mut Process) -> Status {
            unsafe {
                *size = u32::MAX;
            }
            7
        }
        let dev = std::ptr::null_mut();
        let clients = unsafe { processes(dev, changing) }.unwrap();
        assert_eq!(clients.len(), 2);
        assert_eq!((clients[0].pid, clients[0].vram_mib), (43, Some(2.)));
        assert_eq!((clients[1].pid, clients[1].vram_mib), (42, None));
        assert!(unsafe { processes(dev, corrupt) }.is_none());
    }
}
