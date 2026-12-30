//! PCI identity joins native device APIs to the Linux DRM inventory.
//! Missing hardware, permissions or features leave individual fields absent.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

mod drm;
mod nvml;

const MIB: f64 = 1_048_576.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ComputeProcess {
    pub pid: u32,
    pub vram_mib: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Gpu {
    /// Canonical PCI domain:bus:slot.function, stable across DRM renumbering.
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub source: String,
    pub usage_pct: Option<f64>,
    pub temp_c: Option<f64>,
    pub hotspot_c: Option<f64>,
    pub vram_used_mib: Option<f64>,
    pub vram_total_mib: Option<f64>,
    /// Time spent accessing memory, independent of occupied capacity.
    pub memory_busy_pct: Option<f64>,
    pub core_mhz: Option<f64>,
    pub memory_mhz: Option<f64>,
    /// Driver's device or SoC reading. AMD APU power may include the CPU.
    pub power_w: Option<f64>,
    pub power_derived: bool,
    /// Enforced power limit from NVML or active hwmon power cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_limit_w: Option<f64>,
    /// Hardware slowdown temperature or the critical die temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_limit_c: Option<f64>,
    /// Current driver-reported clock restrictions. Absent when unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_limited: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_limited: Option<bool>,
    /// Age of the fan, power cap and process inventory, in milliseconds.
    pub fan_process_age_ms: Option<u64>,
    pub fan_pct: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub pcie_rx_mib_s: Option<f64>,
    pub pcie_tx_mib_s: Option<f64>,
    /// Negotiated generation and lane count. Never substitute link maxima.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcie_generation: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcie_width: Option<u32>,
    /// Age from the start of a background RX/TX pair. Absent for direct reads.
    #[serde(default)]
    pub pcie_age_ms: Option<u64>,
    /// None means inaccessible, Some(empty) means no reported compute clients.
    pub compute: Option<Vec<ComputeProcess>>,
    /// Graphics clients can also have compute contexts. Never add both lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics: Option<Vec<ComputeProcess>>,
}

#[derive(Default)]
pub struct Collector {
    nvml: Option<nvml::Client>,
    last_attempt: Option<Instant>,
    drm: drm::Reader,
}

impl Collector {
    pub fn sample(&mut self) -> Vec<Gpu> {
        self.collect(1000)
    }
    pub(crate) fn collect(&mut self, interval_ms: u64) -> Vec<Gpu> {
        self.collect_with_inventory(interval_ms, 0)
    }
    pub(crate) fn collect_with_inventory(
        &mut self,
        interval_ms: u64,
        inventory_ms: u64,
    ) -> Vec<Gpu> {
        let now = Instant::now();
        if self.nvml.is_none()
            && self
                .last_attempt
                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30))
        {
            self.last_attempt = Some(now);
            self.nvml = nvml::Client::open();
        }

        let mut by_slot = BTreeMap::new();
        if let Some(client) = self.nvml.as_mut() {
            if let Some(devices) = client.sample(interval_ms, inventory_ms) {
                for gpu in devices {
                    by_slot.insert(gpu.id.clone(), gpu);
                }
            } else {
                // Driver disappeared. Throttle initialization retries.
                self.nvml = None;
                self.last_attempt = Some(now);
            }
        }
        self.drm.sample(
            Path::new("/sys/class"),
            Instant::now(),
            inventory_ms,
            &mut by_slot,
        );
        by_slot.into_values().collect()
    }
}

fn rank(clients: &mut [ComputeProcess]) {
    clients.sort_unstable_by(|a, b| {
        b.vram_mib
            .unwrap_or(-1.)
            .total_cmp(&a.vram_mib.unwrap_or(-1.))
            .then(a.pid.cmp(&b.pid))
    });
}

fn lane_count(width: u32) -> Option<u32> {
    matches!(width, 1 | 2 | 4 | 8 | 12 | 16 | 32).then_some(width)
}

fn pci_id(raw: &str) -> Option<String> {
    let (domain, address) = raw.split_once(':')?;
    let (bus, slot) = address.split_once(':')?;
    let (slot, function) = slot.split_once('.')?;
    let domain = u32::from_str_radix(domain, 16).ok()?;
    let bus = u8::from_str_radix(bus, 16).ok()?;
    let slot = u8::from_str_radix(slot, 16).ok()?;
    let function = u8::from_str_radix(function, 16).ok()?;
    (slot < 32 && function < 8).then(|| format!("{domain:04x}:{bus:02x}:{slot:02x}.{function}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_pci_address_across_apis() {
        assert_eq!(pci_id("00000000:AA:1F.3").as_deref(), Some("0000:aa:1f.3"));
        assert_eq!(pci_id("00010002:aa:01.0").as_deref(), Some("10002:aa:01.0"));
        assert!(pci_id("0000:00:20.0").is_none());
        assert!(pci_id("card1").is_none());
    }

    #[test]
    #[ignore = "times the reference workstation with NVML and PCIe traffic enabled"]
    fn live_fast() {
        const COUNT: u64 = 60;
        for interval in [100, 50] {
            let mut collector = Collector::default();
            let start = Instant::now();
            let first = collector.collect(interval);
            let cold = start.elapsed();
            let nv = first.iter().find(|g| g.source == "NVML").unwrap();
            assert!(nv.pcie_age_ms.is_none() && nv.pcie_rx_mib_s.is_none());
            let mut wall = Vec::new();
            let mut ages = Vec::new();
            let mut starts = Vec::new();
            for tick in 1..=COUNT {
                let due = start + Duration::from_millis(tick * interval);
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                let entered = Instant::now();
                starts.push(entered);
                let gpus = collector.collect(interval);
                wall.push(entered.elapsed());
                let gpu = gpus.iter().find(|g| g.id == nv.id).unwrap();
                assert_eq!(gpu.fan_process_age_ms, Some(0));
                assert!(gpu.fan_pct.is_some() && gpu.compute.is_some());
                if let Some(age) = gpu.pcie_age_ms {
                    assert!(gpu.pcie_rx_mib_s.is_some() && gpu.pcie_tx_mib_s.is_some());
                    assert!(age <= 3 * interval);
                    ages.push(age);
                }
            }
            wall.sort();
            ages.sort();
            let period = starts.last().unwrap().duration_since(starts[0]) / (COUNT - 1) as u32;
            let p95 = wall[wall.len() * 95 / 100 - 1];
            println!(
                "{interval} ms target, mean period {period:?}, cold {cold:?}, warm p50/p95/max {:?}/{p95:?}/{:?}, PCIe {}/{COUNT} pairs",
                wall[wall.len()/2], wall.last().unwrap(), ages.len()
            );
            assert!(ages.len() as u64 >= COUNT * 9 / 10);
            println!(
                "PCIe age p50/p95/max {}/{}/{} ms",
                ages[ages.len() / 2],
                ages[ages.len() * 95 / 100 - 1],
                ages.last().unwrap()
            );
            assert!(p95 < Duration::from_millis(interval));
            let direct = collector.sample();
            let gpu = direct.iter().find(|g| g.id == nv.id).unwrap();
            assert!(gpu.pcie_rx_mib_s.is_some() && gpu.pcie_tx_mib_s.is_some());
            assert_eq!(gpu.pcie_age_ms, None);
        }
    }

    #[test]
    #[ignore = "requires the reference NVIDIA / AMD workstation with both drivers"]
    fn live_devices() {
        fn smi(field: &str) -> String {
            let output = std::process::Command::new("nvidia-smi")
                .args([field, "--format=csv,noheader,nounits"])
                .env("LC_ALL", "C")
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        }

        let mut collector = Collector::default();
        let start = Instant::now();
        collector.sample();
        let warm = start.elapsed();
        let reference = smi("--query-gpu=pci.bus_id,memory.total,memory.used,temperature.gpu,clocks.current.graphics,clocks.current.memory,power.draw,utilization.gpu,fan.speed");
        let pids = smi("--query-compute-apps=pid");
        let start = Instant::now();
        let devices = collector.sample();
        println!(
            "Initial sample {warm:?}, repeated sample {:?}",
            start.elapsed()
        );
        let nv = devices.iter().find(|g| g.source == "NVML").unwrap();
        assert_eq!(devices.iter().filter(|g| g.id == nv.id).count(), 1);
        let line = reference
            .lines()
            .find(|s| pci_id(s.split(',').next().unwrap().trim()).as_deref() == Some(&nv.id))
            .unwrap();
        let fields: Vec<f64> = line
            .split(',')
            .skip(1)
            .map(|v| v.trim().parse().unwrap())
            .collect();
        assert_eq!(fields.len(), 8);
        let observed = [
            nv.vram_total_mib,
            nv.vram_used_mib,
            nv.temp_c,
            nv.core_mhz,
            nv.memory_mhz,
            nv.power_w,
            nv.usage_pct,
            nv.fan_pct,
        ]
        .map(Option::unwrap);
        println!("NVIDIA [total MiB, used MiB, °C, core MHz, memory MHz, W, busy %, fan %]\nSC7Vitals {observed:?}\nnvidia-smi {fields:?}");
        assert!((fields[0] - observed[0]).abs() <= 1.);
        assert!(
            (fields[1] - observed[1]).abs() < 256.,
            "Retest without concurrent allocation changes"
        );
        assert!((fields[2] - observed[2]).abs() < 5.);
        let clients = nv.compute.as_ref().unwrap();
        let (total, mut matched) = (pids.lines().count(), 0);
        for pid in pids.lines() {
            if clients
                .iter()
                .any(|p| Some(p.pid) == pid.trim().parse().ok())
            {
                matched += 1;
            }
        }
        println!("Compute clients in common {matched} of {total}");
        assert_eq!(matched, total, "Retest with stable compute processes");
        assert_eq!(clients.len(), total);
        let amd = devices.iter().find(|g| g.vendor == "AMD").unwrap();
        for g in [nv, amd] {
            println!(
                "{} negotiated PCIe {:?} x{:?}, cap {:?} W, die limit {:?} C, power/thermal restriction {:?}/{:?}, graphics clients {:?}",
                g.vendor, g.pcie_generation, g.pcie_width, g.power_limit_w, g.thermal_limit_c,
                g.power_limited, g.thermal_limited, g.graphics.as_ref().map(Vec::len)
            );
            assert!(g.pcie_generation.is_some());
            assert!(g.pcie_width.is_some());
        }
        assert!(nv.graphics.is_some() && nv.power_limit_w.is_some());
        let full = collector.collect(100);
        let nv_full = full.iter().find(|v| v.id == nv.id).unwrap();
        assert_eq!(nv_full.fan_process_age_ms, Some(0));
        let held = collector.collect_with_inventory(100, 5000);
        let nv_held = held.iter().find(|v| v.id == nv.id).unwrap();
        assert!(nv_held.fan_process_age_ms.is_some_and(|ms| ms > 0));
        let again = collector.collect(100);
        let nv_again = again.iter().find(|v| v.id == nv.id).unwrap();
        assert_eq!(nv_again.fan_process_age_ms, Some(0));
        let device = Path::new("/sys/bus/pci/devices").join(&amd.id);
        for (key, reading) in [
            ("mem_info_vram_total", amd.vram_total_mib),
            ("mem_info_vram_used", amd.vram_used_mib),
        ] {
            let bytes = std::fs::read_to_string(device.join(key))
                .unwrap()
                .trim()
                .parse::<u64>()
                .unwrap();
            let mib = bytes as f64 / MIB;
            println!("AMD {key} {:.3} / {mib:.3} MiB", reading.unwrap());
            assert!((mib - reading.unwrap()).abs() < 1.);
        }
    }
}
