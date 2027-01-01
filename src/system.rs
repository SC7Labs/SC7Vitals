//! Read-only Linux counters. Missing inputs and warm-up intervals remain None.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod cpu;
mod devices;
mod memory;
mod process;
mod smart;
mod storage;
#[cfg(test)]
mod verify;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct System {
    pub cpu: Cpu,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub volumes: Vec<Volume>,
    pub io_tasks: Vec<IoTask>,
    pub io_tasks_age_ms: Option<u64>,
    pub io_tasks_interval_ms: Option<u64>,
    #[serde(default)]
    pub processes: Vec<Process>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network: Vec<Network>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fans: Vec<Fan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accelerators: Vec<Accelerator>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Network {
    pub name: String,
    /// Receive and transmit rates in bytes per second.
    pub rx_bps: Option<f64>,
    pub tx_bps: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Fan {
    pub name: String,
    pub rpm: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Accelerator {
    pub name: String,
    pub busy_pct: Option<f64>,
    pub mhz: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cpu {
    pub model: String,
    pub usage_pct: Option<f64>,
    pub mhz: Option<f64>,
    pub freq_source: Option<String>,
    pub temp_c: Option<f64>,
    pub temp_source: Option<String>,
    pub ccd_c: Vec<(String, f64)>,
    pub power_w: Option<f64>,
    pub power_source: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub power_limits_w: Vec<(String, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boost_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nominal_mhz: Option<f64>,
    /// Observed logical CPUs running above their individual nominal clocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boosted_threads: Option<u32>,
    /// Change in exposed event counters during this sample interval.
    pub thermal_throttled: Option<bool>,
    pub power_throttled: Option<bool>,
    pub cores: Vec<Core>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Core {
    pub package: Option<u32>,
    pub die: Option<u32>,
    pub id: Option<u32>,
    pub usage_pct: Option<f64>,
    pub mhz: Option<f64>,
    pub threads: Vec<Thread>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Thread {
    pub id: u32,
    pub usage_pct: Option<f64>,
    pub mhz: Option<f64>,
    pub freq_source: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Memory {
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub swap_used_bytes: Option<u64>,
    pub zram_bytes: Option<u64>,
    pub zram_original_bytes: Option<u64>,
    pub pressure_pct: Option<f64>,
    pub full_pressure_pct: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Disk {
    pub name: String,
    pub capacity_bytes: Option<u64>,
    /// Used and total bytes of the mounted filesystems on this drive. Each counts once, also below
    /// encryption, logical volumes or several mount points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_used_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_total_bytes: Option<u64>,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    pub busy_pct: Option<f64>,
    pub latency_ms: Option<f64>,
    pub inflight: Option<u64>,
    pub temp_c: Option<f64>,
    pub temp_alarm: Option<bool>,
    /// NVMe controller state with the composite temperature alarm if present.
    pub health: Option<String>,
    /// UDisks controller snapshot age, separate from live hwmon readings.
    pub smart_age_secs: Option<u64>,
    /// Empty means no critical warnings at the snapshot timestamp.
    pub smart_critical_warnings: Option<Vec<String>>,
    pub smart_power_on_hours: Option<u64>,
    pub smart_temp_c: Option<f64>,
    /// NVMe allows the reported endurance estimate to exceed 100%.
    pub smart_percent_used: Option<u8>,
    pub smart_avail_spare: Option<u8>,
    pub smart_media_errors: Option<u64>,
    pub smart_unsafe_shutdowns: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Volume {
    pub name: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct IoTask {
    pub pid: u32,
    pub read_bps: f64,
    pub write_bps: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    /// Sanitized kernel task name. Never the command line.
    pub name: String,
    /// 100% represents one logical CPU. Multithreaded processes can exceed it.
    pub cpu_pct: Option<f64>,
    pub rss_bytes: Option<u64>,
}

#[derive(Default)]
pub struct Collector {
    cpu: cpu::Sampler,
    disks: storage::Sampler,
    devices: devices::Sampler,
    inventory: Option<(Vec<Fan>, Vec<Volume>)>,
}

impl Collector {
    /// Advances only the processor counters, topology and CPU sensors.
    pub fn sample_cpu(&mut self) -> Cpu {
        self.cpu.sample()
    }

    /// Sample the other domains on the 500 ms schedule. The CPU field is
    /// empty so a caller cannot mistake a previous CPU reading for a new one.
    pub fn sample_rest(&mut self) -> System {
        self.sample_rest_at(500)
    }

    /// Use the dashboard's rest interval, with a 50 ms lower bound.
    /// The caller schedules each read. This method never sleeps.
    pub fn sample_rest_at(&mut self, interval_ms: u64) -> System {
        self.sample_rest_with_inventory(interval_ms, 0)
    }

    /// A nonzero inventory interval can slow process scans, fan readings and
    /// volume statistics together. io_tasks_age_ms reports their shared age.
    pub fn sample_rest_with_inventory(&mut self, interval_ms: u64, inventory_ms: u64) -> System {
        let refresh = interval_ms.clamp(50, 500);
        let inventory = inventory_ms.clamp(refresh, 5000);
        let interval = std::time::Duration::from_millis(inventory);
        self.collect_rest(storage::Cadence::Interactive(interval), inventory > refresh)
    }

    /// Complete snapshot for CLI and infrequent polling, with amortized task scans.
    pub fn sample(&mut self) -> System {
        let cpu = self.sample_cpu();
        System {
            cpu,
            ..self.collect_rest(storage::Cadence::Snapshot, false)
        }
    }

    fn collect_rest(&mut self, cadence: storage::Cadence, hold_inventory: bool) -> System {
        // Discover additions and removals promptly. The ZRAM and physical
        // device sources share the same directory traversal.
        let blocks: Vec<_> = paths("/sys/block").collect();
        let memory = memory::sample(&blocks);
        let previous_scan = self.disks.task_time;
        let (disks, io_tasks) = self.disks.sample(cadence, &blocks);
        let (network, accelerators) = self.devices.sample();
        let refresh = || (self.devices.fans(), storage::volumes());
        let (fans, volumes) = if hold_inventory {
            if previous_scan != self.disks.task_time {
                self.inventory = None;
            }
            self.inventory.get_or_insert_with(refresh).clone()
        } else {
            self.inventory = None;
            refresh()
        };
        System {
            cpu: Cpu::default(),
            memory,
            disks,
            volumes,
            io_tasks,
            io_tasks_age_ms: self.disks.task_age_ms(),
            io_tasks_interval_ms: self.disks.task_interval_ms,
            processes: self.disks.processes.clone(),
            network,
            fans,
            accelerators,
        }
    }
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
}

/// Sysfs scalar attributes fit in one small read. Avoid a metadata request,
/// heap buffer and second EOF read on every sensor poll.
pub(crate) fn number<T: std::str::FromStr>(path: impl AsRef<Path>) -> Option<T> {
    use std::io::Read;
    let mut data = [0; 64];
    let len = std::fs::File::open(path).ok()?.read(&mut data).ok()?;
    if len == data.len() {
        return None;
    }
    std::str::from_utf8(&data[..len]).ok()?.trim().parse().ok()
}

fn paths(dir: impl AsRef<Path>) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

fn temp(path: impl AsRef<Path>) -> Option<f64> {
    number::<i32>(path)
        .filter(|v| (-100_000..=250_000).contains(v))
        .map(|v| f64::from(v) / 1_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn optional_process_window_shares_inventory_without_losing_fast_rates() {
        let mut collector = Collector::default();
        let first = collector.sample_rest_with_inventory(100, 5000);
        let start = collector.disks.task_time;
        assert!(collector.inventory.is_some());
        let second = collector.sample_rest_with_inventory(100, 5000);
        assert_eq!(collector.disks.task_time, start);
        assert_eq!(first.fans.len(), second.fans.len());
        assert_eq!(first.volumes.len(), second.volumes.len());
        assert_eq!(first.processes.len(), second.processes.len());
        assert!(second.io_tasks_interval_ms.is_none());
        let fresh = collector.sample_rest_at(100);
        assert!(collector.inventory.is_none());
        assert!(fresh.io_tasks_interval_ms.is_some());
    }

    #[test]
    fn split_collection_keeps_independent_baselines() {
        let mut collector = Collector::default();
        let _ = collector.sample_cpu();
        assert!(collector.disks.task_age_ms().is_none());

        let mut collector = Collector::default();
        let rest = collector.sample_rest();
        assert!(rest.io_tasks_interval_ms.is_none());
        assert!(rest.io_tasks_age_ms.is_some());
        assert!(rest.processes.iter().all(|p| p.cpu_pct.is_none()));
        assert_eq!(
            serde_json::to_value(rest.cpu).unwrap(),
            serde_json::to_value(Cpu::default()).unwrap()
        );
        assert!(collector.sample_cpu().usage_pct.is_none());
        assert!(collector.disks.task_interval_ms.is_none());
    }

    #[test]
    #[ignore = "Three-second split sampler timing check on a Linux desktop"]
    fn live_split_cadence() {
        let mut cpu = Collector::default();
        let mut rest = Collector::default();
        let mut cpu_cost = Vec::new();
        let mut rest_cost = Vec::new();
        let mut process_windows = Vec::new();
        let start = Instant::now();
        for i in 0..=30 {
            let tick = start + Duration::from_millis(i * 100);
            std::thread::sleep(tick.saturating_duration_since(Instant::now()));
            if i % 3 == 0 {
                let begin = Instant::now();
                let c = cpu.sample_cpu();
                cpu_cost.push(begin.elapsed().as_micros());
                assert!(!c.cores.is_empty());
            }
            if i % 5 == 0 {
                let begin = Instant::now();
                let s = rest.sample_rest();
                rest_cost.push(begin.elapsed().as_micros());
                assert!(s.cpu.cores.is_empty());
                assert!(!s.processes.is_empty());
                if i > 0 {
                    process_windows.push(s.io_tasks_interval_ms.unwrap());
                    assert!(s.processes.iter().any(|p| p.cpu_pct.is_some()));
                    assert!(s.io_tasks_age_ms.is_some_and(|age| age < 300));
                }
            }
        }
        println!("CPU elapsed µs {cpu_cost:?}, other elapsed µs {rest_cost:?}, process interval ms {process_windows:?}");
        assert_eq!((cpu_cost.len(), rest_cost.len()), (11, 7));
        assert!(process_windows.iter().all(|ms| (450..=550).contains(ms)));
    }

    #[test]
    #[ignore = "Read-only 50 and 100 ms desktop sampling, including board temperatures"]
    fn live_fast_cadence() {
        for ms in [100u64, 50] {
            let mut cpu = Collector::default();
            let mut rest = Collector::default();
            let mut thermal = crate::thermal::Collector::default();
            let mut stages = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            let mut windows = Vec::new();
            let start = Instant::now();
            for n in 0..=40 {
                let tick = start + Duration::from_millis(ms * n);
                std::thread::sleep(tick.saturating_duration_since(Instant::now()));
                let begin = Instant::now();
                let c = cpu.sample_cpu();
                let cpu_done = Instant::now();
                let s = rest.sample_rest_at(ms);
                let rest_done = Instant::now();
                let board = thermal.sample();
                let done = Instant::now();
                assert!(rest.disks.task_time.is_some_and(|time| time >= cpu_done));
                assert!(!c.cores.is_empty() && !board.is_empty());
                assert!(
                    s.memory.total_bytes.is_some()
                        && !s.disks.is_empty()
                        && !s.processes.is_empty()
                );
                if n == 0 {
                    println!(
                        "{ms} ms initial read {} µs, {} thermal channels",
                        (done - begin).as_micros(),
                        board.len()
                    );
                    continue;
                }
                windows.push(s.io_tasks_interval_ms.unwrap());
                stages[0].push((cpu_done - begin).as_micros());
                stages[1].push((rest_done - cpu_done).as_micros());
                stages[2].push((done - rest_done).as_micros());
                stages[3].push((done - begin).as_micros());
                assert!(s.processes.iter().any(|p| p.cpu_pct.is_some()));
                assert!(s.disks.iter().any(|d| d.read_bps.is_some()));
            }
            for (name, costs) in ["CPU", "rest", "thermal", "sequential"]
                .into_iter()
                .zip(&mut stages)
            {
                costs.sort_unstable();
                println!(
                    "{name} elapsed µs median {}, p95 {}, max {}",
                    costs[19], costs[37], costs[39]
                );
            }
            windows.sort_unstable();
            println!(
                "process windows ms min {}, median {}, max {}",
                windows[0], windows[19], windows[39]
            );
            assert!(windows.iter().all(|&dt| dt >= ms / 2 && dt < (ms * 3) / 2));
        }
    }

    #[test]
    fn samples_are_json_safe() {
        let mut collector = Collector::default();
        for _ in 0..2 {
            let s = collector.sample();
            assert!(s.cpu.usage_pct.is_none_or(|x| (0.0..=100.0).contains(&x)));
            let encoded = serde_json::to_vec(&s).unwrap();
            let _: System = serde_json::from_slice(&encoded).unwrap();
        }
    }
}
