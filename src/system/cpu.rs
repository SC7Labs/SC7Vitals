use super::{number, paths, read, temp, Core, Cpu, Thread};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CPU: &str = "/sys/devices/system/cpu";

#[derive(Clone, Copy, Debug)]
struct Ticks([u64; 8]);

impl Ticks {
    fn parse(fields: &str) -> Option<Self> {
        // user and nice already include guest and guest_nice.
        let mut ticks = [0; 8];
        let mut n = 0;
        for (dest, word) in ticks.iter_mut().zip(fields.split_whitespace()) {
            *dest = word.parse().ok()?;
            n += 1;
        }
        (n >= 4).then_some(Self(ticks))
    }

    fn load(&self, prev: &Self) -> Option<f64> {
        let mut total = 0u64;
        let mut busy = 0u64;
        for (idx, (now, then)) in self.0.iter().zip(prev.0).enumerate() {
            // Drop the interval on counter reset, including decreasing iowait.
            let delta = now.checked_sub(then)?;
            total = total.checked_add(delta)?;
            if idx != 3 && idx != 4 {
                busy += delta;
            }
        }
        (total != 0).then_some(busy as f64 * 100.0 / total as f64)
    }
}

fn avg(iter: impl Iterator<Item = f64>) -> Option<f64> {
    let (total, n) = iter.fold((0.0, 0usize), |(sum, n), v| (sum + v, n + 1));
    (n > 0).then_some(total / n as f64)
}

#[derive(Default)]
struct Policy {
    nominal: Option<f64>,
    sources: Vec<(&'static str, PathBuf)>,
}

impl Policy {
    fn discover(base: &Path) -> Self {
        let freq = base.join("cpufreq");
        let nominal = number::<u64>(base.join("acpi_cppc/nominal_freq"))
            .filter(|&mhz| mhz > 0)
            .map(|mhz| mhz as f64)
            .or_else(|| {
                number::<u64>(freq.join("base_frequency"))
                    .filter(|&khz| khz > 0)
                    .map(|khz| khz as f64 / 1000.)
            });
        // Cache paths, never the measurements. Missing policy files are
        // reconsidered on topology changes and the periodic rescan.
        let sources = ["cpuinfo_avg_freq", "cpuinfo_cur_freq", "scaling_cur_freq"]
            .into_iter()
            .map(|name| (name, freq.join(name)))
            .filter(|(_, p)| p.exists())
            .collect();
        Self { nominal, sources }
    }

    fn frequency(&self) -> (Option<f64>, Option<String>) {
        for (source, path) in &self.sources {
            if let Some(khz) = number::<u64>(path).filter(|&v| v > 0) {
                return (Some(khz as f64 / 1_000.0), Some((*source).into()));
            }
        }
        (None, None)
    }

    fn above_nominal(&self, t: &Thread) -> Option<bool> {
        // scaling_cur_freq can be the requested P-state. Never use it as
        // evidence that the core clock actually exceeded its nominal value.
        match t.freq_source.as_deref() {
            Some("cpuinfo_avg_freq" | "cpuinfo_cur_freq") => Some(t.mhz? > self.nominal?),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Throttle(BTreeMap<PathBuf, Option<u64>>);

impl Throttle {
    fn discover(&mut self, base: &Path, names: &[&str]) {
        for path in names.iter().map(|n| base.join(n)).filter(|p| p.exists()) {
            self.0.insert(path, None);
        }
    }

    fn changed(&mut self) -> Option<bool> {
        let mut seen = false;
        let mut complete = !self.0.is_empty();
        for (path, old) in &mut self.0 {
            let now = number(path);
            match now.and_then(|n: u64| n.checked_sub((*old)?)) {
                Some(delta) => seen |= delta > 0,
                None => complete = false,
            }
            *old = now;
        }
        (complete || seen).then_some(seen)
    }
}

#[derive(Default)]
struct Sensors {
    temps: Vec<(String, PathBuf)>,
    package_power: Vec<PathBuf>,
    packages: BTreeMap<String, PathBuf>,
    limits: BTreeMap<String, PathBuf>,
    boost: Option<(PathBuf, bool)>,
    last_energy: Option<(Instant, BTreeMap<String, u64>)>,
    thermal: Throttle,
    power: Throttle,
}

impl Sensors {
    fn scan() -> Self {
        let mut s = Self::default();
        for p in paths("/sys/class/hwmon") {
            match read(p.join("name")).as_deref() {
                Some("fam15h_power") => {
                    s.package_power.push(p.join("power1_input"));
                    continue;
                }
                Some("k10temp" | "zenpower" | "coretemp") => {}
                _ => continue,
            }
            for attr in paths(&p) {
                let Some(name) = attr
                    .file_name()
                    .and_then(|v| v.to_str())
                    .and_then(|v| v.strip_suffix("_label"))
                    .filter(|v| v.starts_with("temp"))
                else {
                    continue;
                };
                if let Some(label) = read(&attr).filter(|label| {
                    label.starts_with("Tccd")
                        || label.starts_with("Package id")
                        || matches!(label.as_str(), "Tctl" | "Tdie")
                }) {
                    s.temps.push((label, p.join(format!("{name}_input"))));
                }
            }
        }
        s.temps.sort();
        s.boost = [("cpufreq/boost", false), ("intel_pstate/no_turbo", true)]
            .into_iter()
            .map(|(file, inverted)| (Path::new(CPU).join(file), inverted))
            .find(|(path, _)| path.exists());
        s.powercap(Path::new("/sys/class/powercap"));
        s
    }

    fn powercap(&mut self, class: &Path) {
        let mut domains = paths(class).collect::<Vec<_>>();
        domains.sort();
        for p in domains {
            if let Some(package) = read(p.join("name")).filter(|name| name.starts_with("package-"))
            {
                // RAPL and MMIO may expose the same package twice.
                let path = p.join("energy_uj");
                if !self.packages.contains_key(&package) || number::<u64>(&path).is_some() {
                    self.packages.insert(package.clone(), path);
                }
                for attr in paths(&p) {
                    let Some(id) = attr
                        .file_name()
                        .and_then(|s| s.to_str())
                        .and_then(|s| s.strip_prefix("constraint_"))
                        .and_then(|s| s.strip_suffix("_power_limit_uw"))
                        .and_then(|s| s.parse::<u32>().ok())
                    else {
                        continue;
                    };
                    let label = crate::thermal::label(p.join(format!("constraint_{id}_name")))
                        .unwrap_or_else(|| format!("limit {id}"));
                    let key = format!("{package} · {label}");
                    if !self.limits.contains_key(&key) || number::<u64>(&attr).is_some() {
                        self.limits.insert(key, attr);
                    }
                }
            }
        }
    }

    fn read(&mut self, cpu: &mut Cpu) {
        let mut peak: Option<(&str, f64)> = None;
        for (label, path) in &self.temps {
            let Some(c) = temp(path) else { continue };
            if label.starts_with("Tccd") {
                cpu.ccd_c.push((label.clone(), c));
            } else if label.starts_with("Package id") || matches!(label.as_str(), "Tctl" | "Tdie") {
                // Prefer die readings over control temperature when both exist.
                if peak.is_none_or(|(old, t)| (label != "Tctl", c) > (old != "Tctl", t)) {
                    peak = Some((label, c));
                }
            }
        }
        if let Some((name, c)) = peak {
            cpu.temp_c = Some(c);
            cpu.temp_source = Some(name.to_owned());
        }
        cpu.thermal_throttled = self.thermal.changed();
        cpu.power_throttled = self.power.changed();
        cpu.boost_enabled = self.boost.as_ref().and_then(|(path, inverted)| {
            number::<u8>(path)
                .filter(|n| *n <= 1)
                .map(|n| (n == 1) != *inverted)
        });
        cpu.power_limits_w = self
            .limits
            .iter()
            .filter_map(|(label, p)| {
                let uw = number::<u64>(p).filter(|n| *n > 0)?;
                Some((label.clone(), uw as f64 / 1e6))
            })
            .collect();
        if self.packages.is_empty() {
            if !self.package_power.is_empty() {
                let power = self
                    .package_power
                    .iter()
                    .try_fold(0_u64, |sum, p| sum.checked_add(number::<u64>(p)?));
                cpu.power_w = power.map(|uw| uw as f64 / 1e6);
                cpu.power_source = cpu.power_w.map(|_| "fam15h_power".into());
            }
            return;
        }
        let now = Instant::now();
        let current = self
            .packages
            .iter()
            .map(|(name, p)| Some((name.clone(), number::<u64>(p)?)))
            .collect::<Option<BTreeMap<_, _>>>();
        if let (Some(samples), Some((then, old))) = (&current, &self.last_energy) {
            cpu.power_w = watts(samples, old, now.duration_since(*then));
            cpu.power_source = cpu.power_w.map(|_| "powercap Δenergy_uj".into());
        }
        self.last_energy = current.map(|energy| (now, energy));
    }
}

fn watts(
    now: &BTreeMap<String, u64>,
    old: &BTreeMap<String, u64>,
    elapsed: Duration,
) -> Option<f64> {
    if elapsed.is_zero() || now.is_empty() || now.len() != old.len() {
        return None;
    }
    // Discard wrap/reset intervals. RAPL counters can also be reset by software.
    let delta = now.iter().try_fold(0u64, |sum, (package, uj)| {
        sum.checked_add(uj.checked_sub(*old.get(package)?)?)
    })?;
    Some(delta as f64 / 1e6 / elapsed.as_secs_f64())
}

#[derive(Default)]
pub(super) struct Sampler {
    previous: BTreeMap<Option<u32>, Ticks>,
    topology: Vec<Core>,
    policies: BTreeMap<u32, Policy>,
    sensors: Sensors,
    model: String,
    discovered: Option<Instant>,
}

impl Sampler {
    fn discover(&mut self, ids: impl Iterator<Item = u32>) {
        self.model = read("/proc/cpuinfo")
            .as_deref()
            .and_then(|s| {
                s.lines()
                    .filter_map(|l| l.split_once(':'))
                    .find_map(|(k, v)| {
                        matches!(k.trim(), "model name" | "Hardware" | "Processor")
                            .then(|| v.trim().to_owned())
                    })
            })
            .unwrap_or_default();

        let mut sensors = Sensors::scan();
        self.policies.clear();
        let mut cores = BTreeMap::new();
        for id in ids {
            let base = Path::new(CPU).join(format!("cpu{id}"));
            self.policies.insert(id, Policy::discover(&base));
            let topology = base.join("topology");
            let package = number(topology.join("physical_package_id"));
            let die = number(topology.join("die_id"));
            let core: Option<u32> = number(topology.join("core_id"));
            // Some virtual platforms have no useful package/core IDs.
            let siblings = read(topology.join("thread_siblings_list"));
            let unknown =
                (siblings.is_none() && (core.is_none() || package.is_none())).then_some(id);
            cores
                .entry((package, die, core, siblings, unknown))
                .or_insert_with(|| Core {
                    package,
                    die,
                    id: core,
                    ..Core::default()
                })
                .threads
                .push(Thread {
                    id,
                    ..Thread::default()
                });
            sensors.thermal.discover(
                &base,
                &[
                    "thermal_throttle/core_throttle_count",
                    "thermal_throttle/package_throttle_count",
                    "thermal_throttle/core_throttle_total_time_ms",
                    "thermal_throttle/package_throttle_total_time_ms",
                    "cpufreq/throttle_stats/overtemp",
                ],
            );
            sensors
                .power
                .discover(&base, &["cpufreq/throttle_stats/powercap"]);
        }
        // Preserve valid baselines across periodic re-discovery.
        if sensors.packages == self.sensors.packages {
            sensors.last_energy = self.sensors.last_energy.take();
        }
        for target in [&mut sensors.thermal, &mut sensors.power] {
            for (path, prev) in &mut target.0 {
                *prev = self
                    .sensors
                    .thermal
                    .0
                    .get(path)
                    .or_else(|| self.sensors.power.0.get(path))
                    .copied()
                    .flatten();
            }
        }
        self.sensors = sensors;
        self.topology = cores.into_values().collect();
        self.discovered = Some(Instant::now());
    }

    pub(super) fn sample(&mut self) -> Cpu {
        let mut ticks = BTreeMap::new();
        let data = std::fs::read_to_string("/proc/stat").unwrap_or_default();
        for line in data.lines().take_while(|l| l.starts_with("cpu")) {
            let Some((tag, fields)) = line[3..].split_once(char::is_whitespace) else {
                continue;
            };
            let id = if tag.is_empty() {
                None
            } else if let Ok(id) = tag.parse::<u32>() {
                Some(id)
            } else {
                continue;
            };
            if let Some(t) = Ticks::parse(fields) {
                ticks.insert(id, t);
            }
        }
        if self
            .discovered
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
            || ticks.keys().ne(self.previous.keys())
        {
            self.discover(ticks.keys().filter_map(|id| *id));
        }
        let load = |key| ticks.get(&key)?.load(self.previous.get(&key)?);
        let mut cpu = Cpu {
            model: self.model.clone(),
            cores: self.topology.clone(),
            usage_pct: load(None),
            ..Cpu::default()
        };
        // Report a common nominal value only on homogeneous systems.
        cpu.nominal_mhz = self
            .policies
            .values()
            .next()
            .and_then(|p| p.nominal)
            .filter(|v| self.policies.values().all(|p| p.nominal == Some(*v)));
        cpu.boosted_threads = (!self.policies.is_empty()).then_some(0);
        for core in &mut cpu.cores {
            for thread in &mut core.threads {
                thread.usage_pct = load(Some(thread.id));
                let policy = &self.policies[&thread.id];
                (thread.mhz, thread.freq_source) = policy.frequency();
                cpu.boosted_threads = cpu
                    .boosted_threads
                    .and_then(|n| Some(n + u32::from(policy.above_nominal(thread)?)));
                if let Some(source) = &thread.freq_source {
                    match &cpu.freq_source {
                        None => cpu.freq_source = Some(source.clone()),
                        Some(prev) if prev != source && prev != "mixed" => {
                            cpu.freq_source = Some("mixed".into())
                        }
                        _ => {}
                    }
                }
            }
            core.mhz = avg(core.threads.iter().filter_map(|t| t.mhz));
            core.usage_pct = avg(core.threads.iter().filter_map(|t| t.usage_pct));
        }
        cpu.mhz = avg(cpu
            .cores
            .iter()
            .flat_map(|c| c.threads.iter())
            .filter_map(|t| t.mhz));
        self.sensors.read(&mut cpu);
        self.previous = ticks;
        cpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utilization_excludes_iowait_and_guest_duplicates() {
        let a = Ticks::parse("10 5 2 100 0 1 3 2 0 0").unwrap();
        let b = Ticks::parse("20 10 4 150 30 2 4 3 10 5").unwrap();
        assert_eq!(b.load(&a), Some(20.0));
        assert!(b.load(&b).is_none());
        assert!(a.load(&b).is_none());
        assert!(Ticks::parse("9 1 1 error").is_none());
    }

    #[test]
    fn sensor_fallback_and_counter_reset() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("sc7vitals-cpu-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        assert_eq!(Policy::discover(&root).frequency(), (None, None));
        fs::create_dir(root.join("cpufreq")).unwrap();
        fs::write(root.join("cpufreq/scaling_cur_freq"), "999000").unwrap();
        fs::write(root.join("cpufreq/base_frequency"), "3000000").unwrap();
        let policy = Policy::discover(&root);
        assert_eq!(policy.nominal, Some(3000.));
        let mut thread = Thread {
            freq_source: Some("scaling_cur_freq".to_owned()),
            mhz: Some(4200.),
            ..Default::default()
        };
        assert_eq!(policy.above_nominal(&thread), None);
        fs::create_dir(root.join("acpi_cppc")).unwrap();
        fs::write(root.join("acpi_cppc/nominal_freq"), "4300").unwrap();
        let policy = Policy::discover(&root);
        assert_eq!(policy.nominal, Some(4300.));
        thread.freq_source = Some("cpuinfo_avg_freq".to_owned());
        assert_eq!(policy.above_nominal(&thread), Some(false));
        thread.mhz = Some(4500.);
        assert_eq!(policy.above_nominal(&thread), Some(true));
        assert_eq!(
            Policy::discover(&root).frequency(),
            (Some(999.), Some("scaling_cur_freq".into()))
        );
        fs::write(root.join("cpufreq/cpuinfo_avg_freq"), "4210100").unwrap();
        assert_eq!(
            Policy::discover(&root).frequency(),
            (Some(4210.1), Some("cpuinfo_avg_freq".into()))
        );
        let mut sensor = Sensors::default();
        fs::write(root.join("temp1_input"), "60625").unwrap();
        sensor.temps.push(("Tctl".into(), root.join("temp1_input")));
        let mut cpu = Cpu::default();
        sensor.read(&mut cpu);
        assert_eq!(cpu.temp_c, Some(60.625));
        assert!(cpu.power_w.is_none() && cpu.power_throttled.is_none());
        let throttle = root.join("powercap");
        fs::write(&throttle, "3").unwrap();
        sensor.power.discover(&root, &["powercap"]);
        assert_eq!(sensor.power.changed(), None);
        assert_eq!(sensor.power.changed(), Some(false));
        fs::write(&throttle, "4").unwrap();
        assert_eq!(sensor.power.changed(), Some(true));
        fs::write(&throttle, "0").unwrap();
        assert_eq!(sensor.power.changed(), None);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(sensor.power.changed(), None);
    }

    #[test]
    fn package_limits_and_policy_flags_are_direct_inputs() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("sc7-limits-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for (tag, name) in [("zone", "package-0"), ("nested", "core")] {
            let dir = root.join(tag);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("name"), name).unwrap();
            fs::write(dir.join("constraint_0_name"), "long_term").unwrap();
            fs::write(dir.join("constraint_0_power_limit_uw"), "55500000").unwrap();
            fs::write(dir.join("constraint_1_power_limit_uw"), "0").unwrap();
        }
        let flag = root.join("no_turbo");
        let mut sensor = Sensors {
            boost: Some((flag.clone(), true)),
            ..Default::default()
        };
        sensor.powercap(&root);
        let mut cpu = Cpu::default();
        fs::write(&flag, "0").unwrap();
        sensor.read(&mut cpu);
        assert_eq!(cpu.power_limits_w, [("package-0 · long_term".into(), 55.5)]);
        assert!(cpu.power_w.is_none());
        assert_eq!(cpu.boost_enabled, Some(true));
        fs::write(&flag, "1").unwrap();
        fs::write(root.join("zone/constraint_0_power_limit_uw"), "invalid").unwrap();
        sensor.read(&mut cpu);
        assert_eq!(cpu.boost_enabled, Some(false));
        assert!(cpu.power_limits_w.is_empty());
        fs::write(&flag, "2").unwrap();
        sensor.read(&mut cpu);
        assert!(cpu.boost_enabled.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn power_uses_package_deltas_and_real_elapsed() {
        let a = BTreeMap::from([("p0".into(), 5), ("p1".into(), 10)]);
        let b = BTreeMap::from([("p0".into(), 50_000_005), ("p1".into(), 40_000_010)]);
        assert_eq!(watts(&b, &a, Duration::from_millis(500)), Some(180.0));
        assert_eq!(watts(&a, &b, Duration::from_secs(1)), None);
        assert_eq!(watts(&b, &a, Duration::ZERO), None);
    }
}
