//! Additional read-only Linux temperatures. CPU package/CCD, GPU and NVMe
//! composite temperatures have dedicated collectors and are not repeated.
use crate::system::number;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sensor {
    pub name: String,
    pub temp_c: f64,
}

#[derive(Default)]
pub struct Collector {
    discovered: Option<Instant>,
    devices: Vec<Device>,
}

struct Device {
    name: String,
    power: PathBuf,
    channels: Vec<Channel>,
}

struct Channel {
    label: String,
    input: PathBuf,
    fault: Option<PathBuf>,
    enabled: Option<PathBuf>,
    nvme: bool,
}

fn text(path: impl AsRef<Path>) -> Option<String> {
    let value = fs::read_to_string(path).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(crate) fn label(path: impl AsRef<Path>) -> Option<String> {
    let value: String = text(path)?
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ' || *c == '°')
        .take(48)
        .collect();
    (!value.trim().is_empty()).then_some(value)
}

// Only enumerate exact class and channel names. Never follow a label as a path.
pub(crate) fn indexed(dir: &Path, prefix: &str, suffix: &str) -> BTreeMap<u32, PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let n = name.to_str()?.strip_prefix(prefix)?.strip_suffix(suffix)?;
            n.bytes()
                .all(|c| c.is_ascii_digit())
                .then_some((n.parse().ok()?, entry.path()))
        })
        .collect()
}

pub(crate) fn gpu(name: &str) -> bool {
    matches!(
        name,
        "amdgpu" | "radeon" | "i915" | "xe" | "nouveau" | "nvidia"
    ) || name.starts_with("nvidia_")
}

pub(crate) fn chip_name(dir: &Path, driver: &str) -> String {
    let name = match driver {
        "nvme" => fs::read_link(dir.join("device"))
            .ok()
            .and_then(|p| Some(p.file_name()?.to_str()?.to_owned()))
            .filter(|s| {
                s.strip_prefix("nvme")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            })
            .unwrap_or_else(|| "NVMe".to_owned()),
        "coretemp" => "CPU".to_owned(),
        "prom21_xhci" => "PROM21 xHCI".to_owned(),
        "spd5118" => "SPD5118".to_owned(),
        "ath12k_hwmon" => "ath12k".to_owned(),
        s if s.starts_with("r8169_") => "r8169".to_owned(),
        s if s.starts_with("nct") => s.to_ascii_uppercase(),
        s => s.to_owned(),
    };
    // hwmon indices and the i2c bus number can change on reboot. Prefer a
    // chip's bus address to discovery order when the kernel provides one.
    let Some(device) = fs::canonicalize(dir.join("device")).ok() else {
        return name;
    };
    if driver == "spd5118" {
        if let Some((_, addr)) = device
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|n| n.split_once('-'))
        {
            if let Ok(id) = u8::from_str_radix(addr, 16) {
                return format!("{name} 0x{id:02X}");
            }
        }
    }
    if driver != "nvme" {
        for part in device.ancestors().filter_map(|p| p.file_name()?.to_str()) {
            // A PCI slot is a location, never a serial number or a MAC.
            if part.len() == 12
                && part.bytes().enumerate().all(|(i, b)| match i {
                    4 | 7 => b == b':',
                    10 => b == b'.',
                    _ => b.is_ascii_hexdigit(),
                })
            {
                return format!("{name} {}", part.strip_prefix("0000:").unwrap_or(part));
            }
        }
    }
    name
}

fn channels(dir: &Path, driver: &str) -> Vec<Channel> {
    let mut channels = Vec::new();
    let mut used = BTreeSet::new();
    for (i, input) in indexed(dir, "temp", "_input") {
        let attr = |suffix| dir.join(format!("temp{i}_{suffix}"));
        let mut channel = label(attr("label")).unwrap_or_default();
        match driver {
            "nvme" if i <= 1 || channel.eq_ignore_ascii_case("Composite") => continue,
            "coretemp" if !channel.starts_with("Core ") => continue,
            _ => {}
        }
        if channel.is_empty() && i != 1 {
            channel = format!("#{i}");
        } else if !used.insert(channel.clone()) {
            channel = format!("{channel} #{i}");
        }
        let optional = |suffix| {
            let path = attr(suffix);
            path.exists().then_some(path)
        };
        channels.push(Channel {
            label: channel,
            input,
            fault: optional("fault"),
            enabled: optional("enable"),
            nvme: driver == "nvme",
        });
    }
    channels
}

fn discover(class: &Path) -> Vec<Device> {
    let mut devices = Vec::new();
    let mut mirrored = BTreeSet::new();
    let mut has_coretemp = false;
    for (_, dir) in indexed(&class.join("hwmon"), "hwmon", "") {
        let dir = fs::canonicalize(&dir).unwrap_or(dir);
        let Some(driver) = label(dir.join("name")) else {
            continue;
        };
        if gpu(&driver) || matches!(driver.as_str(), "k10temp" | "zenpower") {
            continue;
        }
        if driver == "coretemp" {
            has_coretemp = true;
            mirrored.insert("x86_pkg_temp".to_owned());
        }
        let sensors = channels(&dir, &driver);
        if sensors.is_empty() {
            continue;
        }
        mirrored.insert(driver.replace('-', "_"));
        devices.push(Device {
            name: chip_name(&dir, &driver),
            power: dir.join("device/power/runtime_status"),
            channels: sensors,
        });
    }
    if has_coretemp {
        devices.retain(|d| d.name != "x86_pkg_temp");
    }
    for (_, dir) in indexed(&class.join("thermal"), "thermal_zone", "") {
        let dir = fs::canonicalize(&dir).unwrap_or(dir);
        let Some(kind) = label(dir.join("type")) else {
            continue;
        };
        // Thermal zones can also register as hwmon devices under the same
        // normalized name. Keep the numbered hwmon inputs when both exist.
        if mirrored.contains(&kind.replace('-', "_"))
            || gpu(&kind)
            || matches!(kind.as_str(), "k10temp" | "zenpower" | "nvme")
        {
            continue;
        }
        devices.push(Device {
            name: kind,
            power: dir.join("device/power/runtime_status"),
            channels: vec![Channel {
                label: String::new(),
                input: dir.join("temp"),
                fault: None,
                enabled: None,
                nvme: false,
            }],
        });
    }

    // Number repeated chips at discovery time so an intermittent read failure
    // cannot shift another device's history onto the missing sensor.
    let mut counts = BTreeMap::new();
    for device in &devices {
        *counts.entry(device.name.clone()).or_insert(0) += 1;
    }
    let mut ordinal = BTreeMap::new();
    for device in &mut devices {
        if counts[&device.name] > 1 {
            let n = ordinal.entry(device.name.clone()).or_insert(0);
            *n += 1;
            device.name = format!("{} #{n}", device.name);
        }
        for c in &mut device.channels {
            c.label = if c.label.is_empty() {
                device.name.clone()
            } else {
                format!("{} · {}", device.name, c.label)
            };
        }
    }
    devices
}

impl Channel {
    fn read(&self) -> Option<Sensor> {
        if self
            .fault
            .as_ref()
            .is_some_and(|p| number::<u8>(p) != Some(0))
            || self
                .enabled
                .as_ref()
                .is_some_and(|p| number::<u8>(p) != Some(1))
        {
            return None;
        }
        let raw: i32 = number(&self.input)?;
        // Zero can indicate an unpopulated auxiliary NVMe temperature slot.
        if self.nvme && raw == 0 {
            return None;
        }
        (-100_000..=250_000).contains(&raw).then(|| Sensor {
            name: self.label.clone(),
            temp_c: f64::from(raw) / 1000.,
        })
    }
}

impl Collector {
    pub fn sample(&mut self) -> Vec<Sensor> {
        self.sample_at(Path::new("/sys/class"), Instant::now())
    }

    fn sample_at(&mut self, class: &Path, now: Instant) -> Vec<Sensor> {
        if self
            .discovered
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30))
        {
            self.devices = discover(class);
            self.discovered = Some(now);
        }
        self.devices
            .iter()
            .filter(|d| !matches!(text(&d.power).as_deref(), Some("suspended" | "suspending")))
            .flat_map(|d| d.channels.iter().filter_map(Channel::read))
            .take(512)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::symlink, process::Command};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("sc7-thermal-{name}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn write(&self, dir: &str, values: &[(&str, &str)]) {
            let path = self.0.join(dir);
            fs::create_dir_all(&path).unwrap();
            for (key, value) in values {
                fs::write(path.join(key), value).unwrap();
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn auxiliary_channels_do_not_repeat_package_gpu_or_drive_temperatures() {
        let f = Fixture::new("drivers");
        for (i, name) in [
            "k10temp",
            "amdgpu",
            "i915",
            "xe",
            "radeon",
            "nvidia",
            "nouveau",
            "zenpower",
            "x86_pkg_temp",
        ]
        .iter()
        .enumerate()
        {
            f.write(
                &format!("hwmon/hwmon{i}"),
                &[("name", name), ("temp1_input", "92000")],
            );
        }
        f.write(
            "hwmon/hwmon9",
            &[
                ("name", "nvme"),
                ("temp1_label", "Composite"),
                ("temp1_input", "85000"),
                ("temp2_label", "Sensor 1"),
                ("temp2_input", "44850"),
                ("temp3_input", "-273150"),
                ("temp4_input", "0"),
            ],
        );
        symlink("../../nvme2", f.0.join("hwmon/hwmon9/device")).unwrap();
        f.write(
            "hwmon/hwmon10",
            &[
                ("name", "coretemp"),
                ("temp1_label", "Package id 0"),
                ("temp1_input", "99000"),
                ("temp2_label", "Core 0"),
                ("temp2_input", "45000"),
            ],
        );
        f.write(
            "thermal/thermal_zone0",
            &[("type", "x86_pkg_temp"), ("temp", "84000")],
        );
        let sensors = Collector::default().sample_at(&f.0, Instant::now());
        assert_eq!(sensors.len(), 2);
        assert_eq!(sensors[0].name, "nvme2 · Sensor 1");
        assert_eq!(sensors[0].temp_c, 44.85);
        assert_eq!(sensors[1].name, "CPU · Core 0");
        assert_eq!(sensors[1].temp_c, 45.);
    }

    #[test]
    fn slot_labels_survive_hwmon_and_i2c_renumbering() {
        let f = Fixture::new("slots");
        for (n, device, driver, expected) in [
            (1, "13-0051", "spd5118", "SPD5118 0x51"),
            (7, "9-0051", "spd5118", "SPD5118 0x51"),
            (4, "9-0053", "spd5118", "SPD5118 0x53"),
            (0, "0000:12:00.1", "prom21_xhci", "PROM21 xHCI 12:00.1"),
            (8, "0000:10:00.0", "r8169_0_100", "r8169 10:00.0"),
        ] {
            let dir = format!("hwmon/hwmon{n}");
            f.write(&dir, &[]);
            f.write(device, &[]);
            let path = f.0.join(dir);
            symlink(f.0.join(device), path.join("device")).unwrap();
            assert_eq!(chip_name(&path, driver), expected);
        }
    }

    #[test]
    fn retain_repeated_channels_and_distinguish_chips_across_failed_reads() {
        let f = Fixture::new("duplicates");
        f.write(
            "hwmon/hwmon1",
            &[
                ("name", "nct6687"),
                ("temp3_label", "Thermistor 15"),
                ("temp6_label", "Thermistor 15"),
                ("temp3_input", "44500"),
                ("temp6_input", "44500"),
            ],
        );
        for i in [10, 2] {
            f.write(
                &format!("hwmon/hwmon{i}"),
                &[("name", "spd5118"), ("temp1_input", "39500")],
            );
        }
        let mut c = Collector::default();
        let now = Instant::now();
        let readings = c.sample_at(&f.0, now);
        assert_eq!(readings.len(), 4);
        assert_ne!(readings[0].name, readings[1].name);
        assert_eq!(readings[2].name, "SPD5118 #1");
        assert_eq!(readings[3].name, "SPD5118 #2");
        f.write("hwmon/hwmon2", &[("temp1_input", "N/A")]);
        f.write("hwmon/hwmon10", &[("temp1_input", "40500")]);
        let readings = c.sample_at(&f.0, now + Duration::from_secs(1));
        assert_eq!(readings.len(), 3);
        assert_eq!(readings[2].name, "SPD5118 #2");
        assert_eq!(readings[2].temp_c, 40.5);
    }

    #[test]
    fn skip_faults_invalid_values_suspended_devices_and_mirrored_zones() {
        let f = Fixture::new("zones");
        let mut c = Collector::default();
        let now = Instant::now();
        assert!(c.sample_at(&f.0, now).is_empty());
        f.write(
            "hwmon/hwmon0",
            &[
                ("name", "board_temp"),
                ("temp1_input", "37500"),
                ("temp2_input", "90000"),
                ("temp2_fault", "1"),
                ("temp3_input", "86000"),
                ("temp3_enable", "0"),
                ("temp4_input", "9999999"),
                ("temp5_input", "NaN"),
                ("temp6_alarm", "1"),
            ],
        );
        f.write(
            "hwmon/hwmon3",
            &[("name", "radio"), ("temp1_input", "39000")],
        );
        f.write(
            "hwmon/hwmon3/device/power",
            &[("runtime_status", "suspended")],
        );
        f.write(
            "thermal/thermal_zone2",
            &[("type", "board-temp"), ("temp", "37500")],
        );
        f.write(
            "thermal/thermal_zone3",
            &[("type", "ambient"), ("temp", "-4500")],
        );
        f.write(
            "thermal/cooling_device0",
            &[("type", "fan"), ("temp", "31000")],
        );
        let readings = c.sample_at(&f.0, now + Duration::from_secs(30));
        assert_eq!(readings.len(), 2);
        assert_eq!(readings[0].name, "board_temp");
        assert_eq!(readings[1].name, "ambient");
        assert_eq!(readings[1].temp_c, -4.5);
        f.write("hwmon/hwmon3/device/power", &[("runtime_status", "active")]);
        assert_eq!(c.sample_at(&f.0, now + Duration::from_secs(31)).len(), 3);
    }

    #[test]
    #[ignore = "Reference board and lm-sensors required"]
    fn reference_board_matches_lm_sensors() {
        let mut c = Collector::default();
        let start = Instant::now();
        let actual = c.sample();
        println!("{} channels in {:?}", actual.len(), start.elapsed());
        for sensor in &actual {
            println!("{}  {:.3} °C", sensor.name, sensor.temp_c);
        }
        // Plain -u preserves both NCT6687 channels labelled Thermistor 15.
        let out = Command::new("sensors")
            .arg("-u")
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(out.status.success());
        let raw = String::from_utf8(out.stdout).unwrap();
        for (driver, prefix) in [
            ("nct6687", "NCT6687"),
            ("r8169", "r8169"),
            ("prom21_xhci", "PROM21"),
            ("ath12k", "ath12k"),
            ("spd5118", "SPD5118"),
            ("nvme", "nvme"),
        ] {
            let mut expected = Vec::new();
            let mut active = false;
            for line in raw.lines() {
                if line.contains("-") && !line.starts_with(' ') && !line.contains(' ') {
                    active = line.starts_with(driver);
                }
                let Some((key, value)) = line.trim().split_once(": ") else {
                    continue;
                };
                if active
                    && key.starts_with("temp")
                    && key.ends_with("_input")
                    && !(driver == "nvme" && key == "temp1_input")
                {
                    expected.push(value.parse::<f64>().unwrap());
                }
            }
            let mut got: Vec<_> = actual
                .iter()
                .filter(|s| s.name.starts_with(prefix))
                .map(|s| s.temp_c)
                .collect();
            assert!(!got.is_empty(), "{driver}");
            assert_eq!(got.len(), expected.len(), "{driver}");
            got.sort_by(f64::total_cmp);
            expected.sort_by(f64::total_cmp);
            for (a, b) in got.iter().zip(expected) {
                assert!((a - b).abs() <= 5., "{driver} {a} versus {b}");
            }
        }
    }
}
