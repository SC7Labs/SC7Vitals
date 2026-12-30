//! Network rates, board fan tachometers and Linux accelerator-class devices.
//! No link addresses, endpoints, module loads or device control operations.
use super::{number, read, Accelerator, Fan, Network};
use crate::thermal::{chip_name, gpu, indexed, label};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Sampler {
    network: Interfaces,
    fans: Vec<Tachometer>,
    accelerators: Vec<Engine>,
    discovered: Option<Instant>,
}

impl Sampler {
    pub(super) fn sample(&mut self) -> (Vec<Network>, Vec<Accelerator>) {
        self.sample_at(
            Path::new("/sys/class"),
            &fs::read_to_string("/proc/net/dev").unwrap_or_default(),
            Instant::now(),
        )
    }

    fn sample_at(
        &mut self,
        class: &Path,
        counters: &str,
        now: Instant,
    ) -> (Vec<Network>, Vec<Accelerator>) {
        let network = self.network.sample(&class.join("net"), counters, now);
        if self
            .discovered
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30))
        {
            self.fans = Tachometer::discover(class);
            self.accelerators = Engine::discover(class, std::mem::take(&mut self.accelerators));
            self.discovered = Some(now);
        }
        let accelerators = self.accelerators.iter_mut().map(Engine::sample).collect();
        (network, accelerators)
    }

    pub(super) fn fans(&self) -> Vec<Fan> {
        // Every channel on a board shares the same runtime power state.
        self.fans
            .chunk_by(|a, b| a.power == b.power)
            .flat_map(|fans| {
                let active = fans[0].power.as_ref().is_none_or(|p| awake(p));
                fans.iter().map(move |fan| fan.sample(active))
            })
            .collect()
    }
}

#[derive(Default)]
struct Interfaces {
    at: Option<Instant>,
    previous: BTreeMap<String, (Option<u32>, u64, u64)>,
}

impl Interfaces {
    fn sample(&mut self, net: &Path, data: &str, now: Instant) -> Vec<Network> {
        let elapsed = self
            .at
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f64())
            .filter(|dt| *dt > 0.);
        let mut next = BTreeMap::new();
        let mut readings = Vec::new();
        for line in data.lines() {
            let Some((name, row)) = line.rsplit_once(':') else {
                continue;
            };
            let name = name.trim();
            // Linux interface names are single path components up to 15 bytes.
            if name.is_empty()
                || name.len() > 15
                || matches!(name, "." | "..")
                || name.contains(['/', ':'])
                || name.contains(char::is_control)
            {
                continue;
            }
            let mut fields = row.split_ascii_whitespace();
            let parse = |s: &str| s.parse::<u64>().ok();
            let Some(rx) = fields.next().and_then(parse) else {
                continue;
            };
            let Some(tx) = fields.nth(7).and_then(parse) else {
                continue;
            };
            let id = number::<u32>(net.join(name).join("ifindex")).filter(|n| *n > 0);
            let mut row = Network {
                name: name.to_owned(),
                ..Default::default()
            };
            if let (Some(t), Some(&(old, a, b))) = (elapsed, self.previous.get(name)) {
                if id.is_some() && id == old {
                    row.rx_bps = rx.checked_sub(a).map(|v| v as f64 / t);
                    row.tx_bps = tx.checked_sub(b).map(|v| v as f64 / t);
                }
            }
            next.insert(row.name.clone(), (id, rx, tx));
            readings.push(row);
            if readings.len() == 128 {
                break;
            }
        }
        self.previous = next;
        readings
    }
}

struct Tachometer {
    name: String,
    input: PathBuf,
    fault: Option<PathBuf>,
    enabled: Option<PathBuf>,
    power: Option<PathBuf>,
}

fn awake(power: &Path) -> bool {
    !matches!(read(power).as_deref(), Some("suspended" | "suspending"))
}

impl Tachometer {
    fn discover(class: &Path) -> Vec<Self> {
        let mut fans = Vec::new();
        for (_, path) in indexed(&class.join("hwmon"), "hwmon", "") {
            let Ok(path) = fs::canonicalize(path) else {
                continue;
            };
            let Some(driver) = label(path.join("name")) else {
                continue;
            };
            if gpu(&driver) {
                continue;
            }
            let chip = chip_name(&path, &driver);
            let power = path.join("device/power/runtime_status");
            let power = power.exists().then_some(power);
            for (n, input) in indexed(&path, "fan", "_input") {
                let attr = |suffix| path.join(format!("fan{n}_{suffix}"));
                let optional = |suffix| {
                    let p = attr(suffix);
                    p.exists().then_some(p)
                };
                let caption = label(attr("label")).unwrap_or_else(|| "Fan".to_owned());
                fans.push(Self {
                    name: format!("{chip} · {caption} #{n}"),
                    input,
                    fault: optional("fault"),
                    enabled: optional("enable"),
                    power: power.clone(),
                });
                if fans.len() == 128 {
                    return fans;
                }
            }
        }
        fans
    }

    fn sample(&self, active: bool) -> Fan {
        let invalid = !active
            || self
                .fault
                .as_ref()
                .is_some_and(|p| number::<u8>(p) != Some(0))
            || self
                .enabled
                .as_ref()
                .is_some_and(|p| number::<u8>(p) != Some(1));
        Fan {
            name: self.name.clone(),
            rpm: if invalid { None } else { number(&self.input) },
        }
    }
}

struct Engine {
    name: String,
    path: PathBuf,
    previous: Option<(Instant, u64)>,
}

impl Engine {
    fn discover(class: &Path, old: Vec<Engine>) -> Vec<Self> {
        let mut engines = Vec::new();
        for (_, node) in indexed(&class.join("accel"), "accel", "") {
            let Ok(path) = fs::canonicalize(node.join("device")) else {
                continue;
            };
            let Ok(driver) = fs::read_link(path.join("driver")) else {
                continue;
            };
            let kind = match driver.file_name().and_then(|n| n.to_str()) {
                Some("intel_vpu" | "ivpu") => "Intel NPU",
                Some("amdxdna") => "AMD XDNA",
                // Linux's accelerator class also includes non-NPU devices.
                _ => continue,
            };
            let Some(slot) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let name = format!("{kind} · {slot}");
            let previous = old
                .iter()
                .find(|e| e.path == path && e.name == name)
                .and_then(|e| e.previous);
            engines.push(Self {
                name,
                path,
                previous,
            });
            if engines.len() == 64 {
                break;
            }
        }
        engines
    }

    fn sample(&mut self) -> Accelerator {
        let mut result = Accelerator {
            name: self.name.clone(),
            ..Default::default()
        };
        if !awake(&self.path.join("power/runtime_status")) {
            self.previous = None;
            return result;
        }
        // Use only explicit frequency and busy-time values. A device name
        // alone cannot establish utilization or even whether work is active.
        result.mhz = number::<u64>(self.path.join("npu_current_frequency_mhz"))
            .filter(|v| *v > 0)
            .map(|v| v as f64);
        let busy = number::<u64>(self.path.join("npu_busy_time_us"));
        let now = Instant::now();
        result.busy_pct = busy.and_then(|value| {
            let (then, old) = self.previous?;
            Self::utilization(value, old, now.duration_since(then))
        });
        self.previous = busy.map(|v| (now, v));
        result
    }

    fn utilization(busy: u64, old: u64, elapsed: Duration) -> Option<f64> {
        let pct = busy.checked_sub(old)? as f64 / (elapsed.as_secs_f64() * 10_000.);
        (0.0..=100.0).contains(&pct).then_some(pct)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("sc7-devices-{name}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn write(&self, file: &str, value: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, value).unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn elapsed_network_rates_reset_on_link_change_and_individual_wrap() {
        let f = Fixture::new("net");
        let mut links = Interfaces::default();
        let begin = Instant::now();
        let net = f.0.join("net");
        let mut poll = |ms, rx: u64, tx: u64| {
            let data = format!("Inter-| Receive\n ../: 9 0 0 0 0 0 0 0 9\n bogus: nonnumeric\n eth0: {rx} 1 2 3 4 5 6 7 {tx} 8 9 10 11 12 13 14");
            let rows = links.sample(&net, &data, begin + Duration::from_millis(ms));
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].name, "eth0");
            (rows[0].rx_bps, rows[0].tx_bps)
        };
        f.write("net/eth0/ifindex", "9");
        assert_eq!(poll(0, 5, 10), (None, None));
        assert_eq!(poll(50, 105, 210), (Some(2000.), Some(4000.)));
        assert_eq!(poll(150, 5, 210), (None, Some(0.)));
        assert_eq!(poll(150, 5, 210), (None, None));
        f.write("net/eth0/ifindex", "10");
        assert_eq!(poll(200, 105, 220), (None, None));
        f.write("net/eth0/ifindex", "invalid");
        assert_eq!(poll(250, 205, 320), (None, None));
        assert_eq!(poll(300, 305, 420), (None, None));
        assert!(links
            .sample(&net, "", begin + Duration::from_secs(1))
            .is_empty());
        assert!(links.previous.is_empty());
    }

    #[test]
    fn fans_preserve_zero_without_reporting_faults_gpu_or_sleeping_devices() {
        let f = Fixture::new("fans");
        let write = |file: &str, value| f.write(&format!("hwmon/hwmon1/{file}"), value);
        write("name", "nct6687");
        write("fan1_input", "0");
        write("fan2_input", "1705");
        write("fan2_label", "Pump");
        write("fan3_input", "999");
        write("fan3_fault", "1");
        write("fan4_input", "999");
        write("fan4_enable", "0");
        write("fan5_input", "-35");
        write("device/power/runtime_status", "active");
        f.write("hwmon/hwmon2/name", "amdgpu");
        f.write("hwmon/hwmon2/fan1_input", "702");
        let mut sampler = Sampler::default();
        let start = Instant::now();
        let mut poll = |sec| {
            sampler.sample_at(&f.0, "", start + Duration::from_secs(sec));
            sampler.fans()
        };
        let fans = poll(0);
        assert_eq!(fans.len(), 5);
        assert_eq!(fans[0].rpm, Some(0));
        assert_eq!(fans[1].rpm, Some(1705));
        assert_eq!(fans[1].name, "NCT6687 · Pump #2");
        assert!(fans[2..].iter().all(|f| f.rpm.is_none()));
        write("device/power/runtime_status", "suspended");
        assert!(poll(1).iter().all(|f| f.rpm.is_none()));
        fs::remove_dir_all(f.0.join("hwmon/hwmon1")).unwrap();
        assert!(poll(2).iter().all(|f| f.rpm.is_none()));
        assert!(poll(30).is_empty());
    }

    #[test]
    fn accelerator_class_is_not_proof_of_npu_activity() {
        let f = Fixture::new("accel");
        for (n, driver) in ["intel_vpu", "amdxdna", "other"].iter().enumerate() {
            let device = f.0.join(format!("0000:0{n}:00.0"));
            let node = f.0.join(format!("accel/accel{n}"));
            fs::create_dir_all(&node).unwrap();
            fs::create_dir(&device).unwrap();
            symlink(driver, device.join("driver")).unwrap();
            symlink(device, node.join("device")).unwrap();
        }
        f.write("0000:00:00.0/npu_current_frequency_mhz", "1300");
        f.write("0000:00:00.0/npu_busy_time_us", "30000");
        let mut engines = Engine::discover(&f.0, Vec::new());
        assert_eq!(engines.len(), 2);
        let first = engines[0].sample();
        assert_eq!(first.name, "Intel NPU · 0000:00:00.0");
        assert_eq!(first.mhz, Some(1300.));
        assert!(first.busy_pct.is_none());
        assert_eq!(engines[0].sample().busy_pct, Some(0.));
        let amd = engines[1].sample();
        assert_eq!(amd.name, "AMD XDNA · 0000:01:00.0");
        assert!(amd.mhz.is_none() && amd.busy_pct.is_none());
        let mut engines = Engine::discover(&f.0, engines);
        assert!(engines[0].previous.is_some());
        f.write("0000:00:00.0/power/runtime_status", "suspended");
        let disabled = engines[0].sample();
        assert!(disabled.mhz.is_none() && disabled.busy_pct.is_none());
        assert!(engines[0].previous.is_none());
        let elapsed = Duration::from_millis(100);
        assert_eq!(Engine::utilization(35_000, 10_000, elapsed), Some(25.));
        assert_eq!(Engine::utilization(1, 2, elapsed), None);
        assert_eq!(Engine::utilization(100_001, 0, elapsed), None);
        assert_eq!(Engine::utilization(0, 0, Duration::ZERO), None);
    }
}
