use super::*;
use std::{
    os::unix::fs::symlink,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // Parallel test threads can observe the same wall-clock timestamp.
        let path = std::env::temp_dir().join(format!(
            "vitals-drm-{}-{:?}-{nonce}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn card(&self, card: &str, bdf: &str, vendor: &str) -> PathBuf {
        let device = self.0.join(bdf);
        let path = self.0.join("drm").join(card);
        fs::create_dir_all(&path).unwrap();
        write(
            &device,
            &[
                ("vendor", vendor),
                ("device", "0x1a00"),
                ("product_name", "GPU"),
            ],
        );
        symlink(&device, path.join("device")).unwrap();
        device
    }

    fn sample(&self, reader: &mut Reader, t: Instant) -> BTreeMap<String, Gpu> {
        let mut devices = BTreeMap::new();
        reader.sample(&self.0, t, 0, &mut devices);
        devices
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn write(path: &Path, values: &[(&str, &str)]) {
    for (key, val) in values {
        let file = path.join(key);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("{val}\n")).unwrap();
    }
}

#[test]
fn cards_merge_by_pci_identity_and_connectors_are_skipped() {
    let f = Fixture::new();
    let primary = "0000:01:00.0";
    f.card("card0", primary, "0x10de");
    f.card("card0-DP-1", "0000:02:00.0", "0x10de");
    f.card("card15", "0001:01:00.0", "0x10de");
    let mut inventory = BTreeMap::from([(
        primary.into(),
        Gpu {
            id: primary.into(),
            source: "NVML".into(),
            ..Gpu::default()
        },
    )]);
    let mut reader = Reader::default();
    reader.sample(&f.0, Instant::now(), 0, &mut inventory);
    assert_eq!(inventory.len(), 2);
    assert_eq!(inventory[primary].source, "NVML");
    assert_eq!(inventory["0001:01:00.0"].source, "PCI");
    assert_eq!(inventory["0001:01:00.0"].usage_pct, None);
    fs::remove_file(f.0.join("drm/card0/device")).unwrap();
    let next = f.sample(&mut reader, Instant::now());
    assert_eq!(next.len(), 1);
    assert!(!next.contains_key(primary));
}

#[test]
fn amdgpu_dpm_hwmon_and_per_device_kfd() {
    let f = Fixture::new();
    let id = "0000:7a:00.0";
    let dev = f.card("card1", id, "0x1002");
    write(
        &dev,
        &[
            ("gpu_busy_percent", "22"),
            ("mem_busy_percent", "101"),
            ("mem_info_vram_used", "10485760"),
            ("mem_info_vram_total", "2147483648"),
            ("pp_dpm_mclk", "0: 450MHz\n1: 2300 Mhz *"),
            ("pp_dpm_sclk", "0: 2200MHz *"),
        ],
    );
    write(
        &dev.join("hwmon/hwmon9"),
        &[
            ("name", "amdgpu"),
            ("temp1_input", "45000"),
            ("temp1_label", "edge"),
            ("temp2_input", "70100"),
            ("temp2_label", "junction"),
            ("temp3_input", "92000"),
            ("temp3_label", "mem"),
            ("power1_average", "11000000"),
            ("power1_input", "5000000"),
            ("freq1_input", "1500000000"),
            ("freq1_label", "sclk"),
            ("fan1_input", "1234"),
        ],
    );
    fs::create_dir_all(dev.join("drm/renderD129")).unwrap();
    write(
        &f.0.join("kfd/kfd"),
        &[
            ("topology/nodes/1/gpu_id", "27"),
            ("topology/nodes/1/properties", "drm_render_minor 129"),
            ("proc/123/vram_27", "524288"),
            ("proc/124/vram_27", "0"),
            ("proc/124/queues/0/gpuid", "99"),
            ("proc/125/queues/1/gpuid", "27"),
        ],
    );
    let mut reader = Reader::default();
    let devices = f.sample(&mut reader, Instant::now());
    let g = &devices[id];
    assert_eq!(g.source, "DRM");
    assert_eq!(g.usage_pct, Some(22.));
    assert_eq!(g.memory_busy_pct, None);
    assert_eq!(g.vram_total_mib, Some(2048.));
    assert_eq!(g.vram_used_mib, Some(10.));
    assert_eq!(g.temp_c, Some(45.));
    assert_eq!(g.hotspot_c, Some(70.1));
    assert_eq!(g.core_mhz, Some(1500.));
    assert_eq!(g.memory_mhz, Some(2300.));
    assert_eq!(g.power_w, Some(11.));
    assert!(!g.power_derived);
    assert_eq!(g.fan_rpm, Some(1234.));
    let clients = g.compute.as_ref().unwrap();
    assert_eq!(clients.len(), 2);
    assert!(clients
        .iter()
        .any(|c| c.pid == 123 && c.vram_mib == Some(0.5)));
    assert!(clients.iter().any(|c| c.pid == 125 && c.vram_mib.is_none()));

    write(
        &dev,
        &[
            ("pp_dpm_mclk", "0: 2GHz *"),
            ("gpu_busy_percent", "bogus"),
            ("mem_info_vram_used", "6442450944"),
        ],
    );
    let devices = f.sample(&mut reader, Instant::now());
    assert_eq!(devices[id].memory_mhz, None);
    assert_eq!(devices[id].usage_pct, None);
    assert_eq!(devices[id].vram_used_mib, None);
    write(&dev.join("hwmon/hwmon9"), &[("freq2_input", "620000000")]);
    write(&f.0.join("kfd/kfd"), &[("proc/122/vram_27", "0")]);
    let devices = f.sample(&mut reader, Instant::now());
    assert_eq!(devices[id].memory_mhz, Some(620.));
    assert!(devices[id].compute.is_none());
    write(&dev, &[("power/runtime_status", "suspended")]);
    let devices = f.sample(&mut reader, Instant::now());
    assert_eq!(devices[id].temp_c, None);
    assert_eq!(devices[id].source, "PCI");
}

#[test]
fn negotiated_link_and_inventory_refresh_independently() {
    let f = Fixture::new();
    let id = "0000:01:00.0";
    let dev = f.card("card0", id, "0x1002");
    let hw = dev.join("hwmon/hwmon1");
    write(
        &dev,
        &[
            ("current_link_width", "8"),
            ("current_link_speed", "2.5 GT/s PCIe"),
            ("max_link_width", "16"),
            ("max_link_speed", "32.0 GT/s PCIe"),
        ],
    );
    write(
        &hw,
        &[
            ("name", "amdgpu"),
            ("temp1_input", "48000"),
            ("temp1_crit", "98000"),
            ("temp2_input", "70000"),
            ("temp2_label", "junction"),
            ("temp2_crit", "110000"),
            ("fan1_input", "1234"),
            ("power1_cap", "95000000"),
        ],
    );
    let start = Instant::now();
    let mut reader = Reader::default();
    let mut at = |ms| {
        let mut devices = BTreeMap::new();
        reader.sample(&f.0, start + Duration::from_millis(ms), 1000, &mut devices);
        devices.remove(id).unwrap()
    };
    let first = at(0);
    assert_eq!(
        (first.pcie_generation, first.pcie_width),
        (Some(1), Some(8))
    );
    assert_eq!(first.thermal_limit_c, Some(98.));
    assert_eq!(first.power_limit_w, Some(95.));
    assert_eq!(first.thermal_limited, None);
    write(&dev, &[("current_link_speed", "16.0 GT/s PCIe")]);
    write(&hw, &[("fan1_input", "4321"), ("temp1_input", "55000")]);
    let held = at(100);
    assert_eq!(held.pcie_generation, Some(4));
    assert_eq!(held.temp_c, Some(55.));
    assert_eq!(held.fan_rpm, Some(1234.));
    assert_eq!(held.fan_process_age_ms, Some(100));
    assert_eq!(at(1000).fan_rpm, Some(4321.));
    write(
        &dev,
        &[
            ("current_link_width", "0"),
            ("current_link_speed", "Unknown"),
        ],
    );
    let missing = at(1100);
    assert_eq!((missing.pcie_generation, missing.pcie_width), (None, None));
    write(&dev, &[("power/runtime_status", "suspended")]);
    assert_eq!(at(1200).fan_rpm, None);
    write(&hw, &[("fan1_input", "1000")]);
    write(&dev, &[("power/runtime_status", "active")]);
    assert_eq!(at(1300).fan_rpm, Some(1000.));
}

#[test]
fn intel_actual_clock_and_safe_energy_deltas() {
    let f = Fixture::new();
    let id = "0000:00:02.0";
    let dev = f.card("card2", id, "0x8086");
    let hw = dev.join("hwmon/hwmon2");
    write(&hw, &[("name", "xe"), ("energy1_input", "12000000")]);
    write(
        &dev,
        &[
            ("tile0/gt0/freq0/act_freq", "435"),
            ("tile0/gt0/freq0/cur_freq", "800"),
        ],
    );
    let start = Instant::now();
    let mut reader = Reader::default();
    let first = f.sample(&mut reader, start);
    assert_eq!(first[id].core_mhz, Some(435.));
    assert_eq!(first[id].power_w, None);
    assert_eq!(first[id].usage_pct, None);
    write(&hw, &[("energy1_input", "17000000")]);
    let second = f.sample(&mut reader, start + Duration::from_secs(2));
    assert_eq!(second[id].power_w, Some(2.5));
    assert!(second[id].power_derived);
    write(&hw, &[("name", "i915"), ("energy1_input", "120")]);
    write(&f.0.join("drm/card2"), &[("gt_act_freq_mhz", "950")]);
    let third = f.sample(&mut reader, start + Duration::from_secs(3));
    assert_eq!(third[id].core_mhz, Some(950.));
    assert_eq!(third[id].power_w, None);
    assert!(!third[id].power_derived);
}
