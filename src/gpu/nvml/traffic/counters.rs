//! Read NVML's cumulative PCIe byte counts in pairs. Each direction gets
//! its own driver timestamps, even when one call requests both fields.
use super::{thread, Device, Driver, Duration, Status, Traffic};
use crate::gpu::{nvml::Read, MIB};
use std::time::{SystemTime, UNIX_EPOCH};

const TX_BYTES: u32 = 197; // NVML_FI_DEV_PCIE_COUNT_TX_BYTES
const RX_BYTES: u32 = 198; // NVML_FI_DEV_PCIE_COUNT_RX_BYTES
const UINT: u32 = 1; // NVML_VALUE_TYPE_UNSIGNED_INT

#[derive(Default)]
#[repr(C)]
struct Field {
    id: u32,
    scope: u32,
    timestamp_us: i64,
    latency_us: i64,
    kind: u32,
    status: Status,
    // nvmlValue_t occupies eight bytes. Only accept the unsigned int
    // member, at offset zero on both little- and big-endian hosts.
    value: [u32; 2],
}

type Query = unsafe extern "C" fn(Device, i32, *mut Field) -> Status;

pub(super) struct Pair {
    query: Query,
    bytes_per_us: u64,
}

impl Pair {
    pub(super) fn open(driver: &Driver, dev: Device) -> Option<Self> {
        // SAFETY: this worker holds the driver Arc and a live NVML handle.
        // The loaded functions use the unversioned Linux signatures.
        let maximum = |name| unsafe {
            let query = driver.lib.get::<Read<u32>>(name).ok()?;
            let mut value = 0;
            (query(dev, &mut value) == 0).then_some(value)
        };
        let generation = maximum("nvmlDeviceGetMaxPcieLinkGeneration")?;
        let width = maximum("nvmlDeviceGetMaxPcieLinkWidth")?;
        let bytes_per_us = capacity(generation, width)?;
        let query = unsafe { *driver.lib.get::<Query>("nvmlDeviceGetFieldValues").ok()? };
        Some(Self {
            query,
            bytes_per_us,
        })
    }

    fn sample(&self, dev: Device) -> Option<[Field; 2]> {
        let mut values = [RX_BYTES, TX_BYTES].map(|id| Field {
            id,
            ..Field::default()
        });
        let start = epoch_us()?;
        // SAFETY: two initialized, writable nvmlFieldValue_t entries.
        if unsafe { (self.query)(dev, 2, values.as_mut_ptr()) } != 0 {
            return None;
        }
        let end = epoch_us()?;
        for v in &values {
            // Reject unsupported fields and cached driver snapshots.
            if v.status != 0 || v.kind != UINT || !(start..=end).contains(&v.timestamp_us) {
                return None;
            }
        }
        Some(values)
    }

    pub(super) fn read(&self, dev: Device) -> Option<Traffic> {
        let [rx, tx] = self.sample(dev)?;
        thread::sleep(Duration::from_millis(20));
        let [rx2, tx2] = self.sample(dev)?;
        Some(Traffic {
            rx: Some(rate(rx, rx2, self.bytes_per_us)?),
            tx: Some(rate(tx, tx2, self.bytes_per_us)?),
            age_ms: None, // The background reader tracks the start of this pair.
        })
    }
}

fn epoch_us() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_micros()
        .try_into()
        .ok()
}

fn capacity(generation: u32, width: u32) -> Option<u64> {
    // Per-lane raw bit rate, an upper bound before encoding and framing.
    let mbps = match generation {
        1 => 2500,
        2 => 5000,
        3..=6 => 8000 << (generation - 3),
        _ => return None,
    };
    (1..=16)
        .contains(&width)
        .then(|| (mbps * u64::from(width)).div_ceil(8))
}

fn rate(first: Field, last: Field, bytes_per_us: u64) -> Option<f64> {
    let us = u64::try_from(last.timestamp_us.checked_sub(first.timestamp_us)?).ok()?;
    if !(20_000..=50_000).contains(&us) {
        return None;
    }
    // Use modulo subtraction only when the entire time window allows
    // fewer than 2^32 bytes. Reject physically impossible counter resets.
    let bound = u32::try_from(us * bytes_per_us).ok()?;
    let delta = last.value[0].wrapping_sub(first.value[0]);
    (delta <= bound).then(|| f64::from(delta) * 1e6 / (us as f64 * MIB))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(timestamp_us: i64, bytes: u32) -> Field {
        Field {
            timestamp_us,
            value: [bytes, 0],
            ..Field::default()
        }
    }

    #[test]
    fn field_abi_and_timestamped_mib_rates() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<Field>(), 40);
        assert_eq!(offset_of!(Field, timestamp_us), 8);
        assert_eq!(offset_of!(Field, kind), 24);
        assert_eq!(offset_of!(Field, status), 28);
        assert_eq!(offset_of!(Field, value), 32);
        let max = capacity(5, 16).unwrap();
        assert_eq!(max, 64_000);
        let start = u32::MAX - 17;
        let end = start.wrapping_add(1 << 20);
        assert_eq!(rate(count(0, start), count(20_000, end), max), Some(50.));
        assert_eq!(rate(count(0, start), count(25_000, end), max), Some(40.));
        assert_eq!(rate(count(0, 0), count(21_000, 0), max), Some(0.));
    }

    #[test]
    fn ambiguous_wrap_reset_and_stale_clocks_require_native_queries() {
        assert_eq!(capacity(7, 16), None);
        assert_eq!(capacity(5, 0), None);
        let max = capacity(6, 16).unwrap();
        // At Gen 6 x16 the link can carry over 4 GiB in 34 ms.
        assert_eq!(rate(count(0, 7), count(34_000, 8), max), None);
        assert_eq!(rate(count(0, 100), count(20_000, 0), max), None);
        for ts in [-1, 0, 5_000, 100_000] {
            assert_eq!(rate(count(0, 0), count(ts, 123), max), None);
        }
    }

    #[test]
    fn failed_unsupported_or_cached_direction_rejects_entire_pair() {
        unsafe extern "C" fn query(dev: Device, n: i32, fields: *mut Field) -> Status {
            if n != 2 {
                return 2;
            }
            // SAFETY: the test passes a local mode and Pair supplies two fields.
            let mode = unsafe { *dev.cast::<u32>() };
            let fields = unsafe { std::slice::from_raw_parts_mut(fields, 2) };
            if fields[0].id != RX_BYTES || fields[1].id != TX_BYTES {
                return 2;
            }
            for field in fields.iter_mut() {
                field.kind = UINT;
                field.timestamp_us = epoch_us().unwrap_or_default();
            }
            match mode {
                1 => return 3,
                2 => fields[0].status = 3,
                3 => fields[1].kind = 0,
                4 => fields[1].timestamp_us = 1,
                _ => {}
            }
            0
        }
        let pair = Pair {
            query,
            bytes_per_us: 64_000,
        };
        let mut mode = 0_u32;
        assert!(pair.sample((&mut mode as *mut u32).cast()).is_some());
        for mut mode in 1_u32..=4 {
            assert!(pair.read((&mut mode as *mut u32).cast()).is_none());
        }
    }
}
