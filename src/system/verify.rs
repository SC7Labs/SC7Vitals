//! Independent comparison against host tools and counters on the reference rig.
//! Invoked explicitly, outside hardware-independent CI.
use super::Collector;
use std::{
    collections::BTreeMap,
    fs,
    process::Command,
    time::{Duration, Instant},
};

fn tool(name: &str, args: &[&str]) -> String {
    let output = Command::new(name)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(output.status.success(), "{name} failed");
    String::from_utf8(output.stdout).unwrap()
}

struct Reference {
    cpu: (u64, u64),
    disks: BTreeMap<String, [u64; 2]>,
    time: Instant,
}

fn reference() -> Reference {
    let cpu = fs::read_to_string("/proc/stat")
        .unwrap()
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(|v| v.parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    let disks = fs::read_to_string("/proc/diskstats")
        .unwrap()
        .lines()
        .map(|l| {
            let c: Vec<_> = l.split_whitespace().collect();
            (
                c[2].to_owned(),
                [c[5].parse().unwrap(), c[9].parse().unwrap()],
            )
        })
        .collect();
    Reference {
        cpu: (cpu[3] + cpu[4], cpu.iter().sum()),
        disks,
        time: Instant::now(),
    }
}

#[test]
#[ignore = "Reference amd-pstate and NCT6687 board, lm-sensors, procps and sysfs network counters"]
fn live_device_reference() {
    let counters = || {
        let now = Instant::now();
        let mut rows = BTreeMap::new();
        for path in super::paths("/sys/class/net") {
            let value =
                |key: &str| super::number::<u64>(path.join("statistics").join(key)).unwrap();
            rows.insert(
                path.file_name().unwrap().to_string_lossy().into_owned(),
                [value("rx_bytes"), value("tx_bytes")],
            );
        }
        (rows, now, Instant::now())
    };
    let mut devices = super::devices::Sampler::default();
    devices.sample();
    let (a, start, _) = counters();
    devices.sample();
    let (b, _, after_first) = counters();
    std::thread::sleep(Duration::from_millis(150));
    let (c, before_last, _) = counters();
    let (network, npu) = devices.sample();
    let (d, _, end) = counters();
    assert!(!network.is_empty());
    for n in &network {
        for (i, rate) in [n.rx_bps, n.tx_bps].into_iter().enumerate() {
            let lower = (c[&n.name][i] - b[&n.name][i]) as f64 / (end - start).as_secs_f64();
            let upper =
                (d[&n.name][i] - a[&n.name][i]) as f64 / (before_last - after_first).as_secs_f64();
            assert!((lower..=upper).contains(&rate.unwrap()));
        }
    }
    println!(
        "{} links within bounds, {} supported NPUs",
        network.len(),
        npu.len()
    );
    let fans = devices.fans();
    let reference = tool("sensors", &["-u", "nct6687-*"]);
    let mut count = 0;
    for line in reference.lines() {
        let Some((key, value)) = line.trim().split_once(": ") else {
            continue;
        };
        let Some(n) = key
            .strip_prefix("fan")
            .and_then(|s| s.strip_suffix("_input"))
        else {
            continue;
        };
        let rpm: f64 = value.parse().unwrap();
        let fan = fans
            .iter()
            .find(|f| f.name.starts_with("NCT6687 ") && f.name.ends_with(&format!(" #{n}")))
            .unwrap();
        let measured = f64::from(fan.rpm.unwrap());
        assert!((measured - rpm).abs() <= rpm * 0.15);
        count += 1;
    }
    assert!(count > 0);
    assert_eq!(
        count,
        fans.iter()
            .filter(|f| f.name.starts_with("NCT6687 "))
            .count()
    );
    println!(
        "{count} tachometers matched, {} nonzero",
        fans.iter()
            .filter(|f| f.rpm.is_some_and(|rpm| rpm > 0))
            .count()
    );
    let cpu = Collector::default().sample_cpu();
    let reference =
        super::number::<u64>("/sys/devices/system/cpu/cpu0/acpi_cppc/nominal_freq").unwrap() as f64;
    assert_eq!(cpu.nominal_mhz, Some(reference));
    assert_eq!(
        cpu.boost_enabled,
        super::number::<u8>("/sys/devices/system/cpu/cpufreq/boost").map(|v| v == 1)
    );
    let threads = cpu.cores.iter().flat_map(|c| &c.threads);
    if threads
        .clone()
        .all(|t| t.freq_source.as_deref() == Some("cpuinfo_avg_freq"))
    {
        assert_eq!(
            cpu.boosted_threads,
            Some(threads.filter(|t| t.mhz.unwrap() > reference).count() as u32)
        );
    }
    println!(
        "{reference} MHz nominal, boost {:?}, above nominal {:?}, {} limits",
        cpu.boost_enabled,
        cpu.boosted_threads,
        cpu.power_limits_w.len()
    );
    let memory = super::memory::sample(&[]);
    let available = tool("free", &["--bytes"])
        .lines()
        .find(|l| l.starts_with("Mem:"))
        .unwrap()
        .split_whitespace()
        .last()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    let cache = fs::read_to_string("/proc/meminfo")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("Cached:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse::<u64>()
        .unwrap()
        * 1024;
    let da = memory.available_bytes.unwrap().abs_diff(available);
    let dc = memory.cached_bytes.unwrap().abs_diff(cache);
    println!("available Δ {da} B, cached Δ {dc} B");
    assert!(da < 256 * 1024 * 1024 && dc < 256 * 1024 * 1024);
}

#[test]
#[ignore = "Requires Ryzen k10temp, NVMe, lm-sensors, util-linux and procps"]
fn live_reference() {
    let mut collector = Collector::default();
    collector.sample(); // warm discovery
    let a = reference();
    collector.sample();
    let b = reference();
    std::thread::sleep(Duration::from_secs(1));
    let c = reference();
    let s = collector.sample();
    let d = reference();

    let used = 100. * (1. - (d.cpu.0 - a.cpu.0) as f64 / (d.cpu.1 - a.cpu.1) as f64);
    let pct = s.cpu.usage_pct.unwrap();
    assert!((pct - used).abs() < 2.);
    println!("Busy {pct:.2}% / independent ticks {used:.2}%");
    let sensed: serde_json::Value =
        serde_json::from_str(&tool("sensors", &["-j", "k10temp-*"])).unwrap();
    let chip = sensed.as_object().unwrap().values().next().unwrap();
    for (label, temp) in std::iter::once(("Tctl", s.cpu.temp_c.unwrap()))
        .chain(s.cpu.ccd_c.iter().map(|(k, v)| (k.as_str(), *v)))
    {
        let reference = chip[label]
            .as_object()
            .unwrap()
            .iter()
            .find(|(key, _)| key.ends_with("_input"))
            .unwrap()
            .1
            .as_f64()
            .unwrap();
        println!("{label} {temp:.3} / sensors {reference:.3} °C");
        assert!((temp - reference).abs() <= 10.);
    }
    assert_eq!(s.cpu.ccd_c.len(), 2);
    let topology = tool("lscpu", &["--parse=CPU,CORE,SOCKET"]);
    let mut count = 0;
    for line in topology.lines().filter(|l| !l.starts_with('#')) {
        let ids: Vec<u32> = line.split(',').map(|v| v.parse().unwrap()).collect();
        assert!(s.cpu.cores.iter().any(|core| core.id == Some(ids[1])
            && core.package == Some(ids[2])
            && core.threads.iter().any(|t| t.id == ids[0])));
        count += 1;
    }
    assert_eq!(
        s.cpu.cores.iter().map(|c| c.threads.len()).sum::<usize>(),
        count
    );
    println!(
        "{} cores / {count} threads, source {:?}",
        s.cpu.cores.len(),
        s.cpu.freq_source
    );
    let free = tool("free", &["--bytes"]);
    let fields: Vec<_> = free
        .split_whitespace()
        .skip_while(|s| *s != "Mem:")
        .skip(1)
        .collect();
    assert_eq!(s.memory.total_bytes, fields[0].parse().ok());
    let delta = s
        .memory
        .used_bytes
        .unwrap()
        .abs_diff(fields[1].parse().unwrap());
    assert!(delta < 256 * 1024 * 1024);
    println!("RAM Δ vs free {delta} bytes");

    let capacities = tool("lsblk", &["-dnbo", "NAME,SIZE"]);
    for disk in &s.disks {
        let capacity = capacities
            .lines()
            .map(|l| l.split_whitespace())
            .find_map(|mut f| (f.next()? == disk.name).then_some(f.next()?))
            .unwrap();
        assert_eq!(disk.capacity_bytes, capacity.parse().ok());
        for (i, rate) in [disk.read_bps.unwrap(), disk.write_bps.unwrap()]
            .into_iter()
            .enumerate()
        {
            let sectors = |r: &Reference| r.disks[&disk.name][i];
            let min = (sectors(&c) - sectors(&b)) as f64 * 512. / (d.time - a.time).as_secs_f64();
            let max = (sectors(&d) - sectors(&a)) as f64 * 512. / (c.time - b.time).as_secs_f64();
            println!(
                "{} {} {rate:.1} in [{min:.1}, {max:.1}] B/s",
                disk.name,
                ["read", "write"][i]
            );
            assert!((min..=max).contains(&rate));
        }
    }
}
