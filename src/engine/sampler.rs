//! A monotonic dispatch clock runs independently of driver latency.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// BOOTTIME includes suspend, unlike Instant. Deadlines still use Instant to
/// avoid a burst of work on wake. Never derive graph spacing from UTC.
fn boot_ms() -> Option<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes to one initialized timespec.
    (unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) } == 0)
        .then(|| time.tv_sec as u64 * 1000 + time.tv_nsec as u64 / 1_000_000)
}

#[derive(Clone, Copy, Debug)]
pub enum Control {
    Pause(bool),
    Background(bool),
}
impl From<bool> for Control {
    fn from(value: bool) -> Self {
        Self::Pause(value)
    }
}

struct Clock {
    next_main: Instant,
    next_other: Instant,
    main: Duration,
    other: Duration,
}

impl Clock {
    fn new(start: Instant, interval_ms: u64) -> Self {
        let main = Duration::from_millis(interval_ms.max(50));
        Self {
            next_main: start,
            next_other: start,
            main,
            other: if interval_ms == 300 {
                Duration::from_millis(500)
            } else {
                main
            },
        }
    }

    fn dashboard(start: Instant, interval_ms: u64, economy: bool) -> Self {
        let mut clock = Self::new(start, interval_ms);
        if economy {
            clock.other = clock.other.max(Duration::from_millis(500));
        }
        clock
    }

    fn next(&self) -> Instant {
        self.next_main.min(self.next_other)
    }

    fn background(&mut self, now: Instant, original_ms: u64, economy: bool, enabled: bool) {
        let rate = if enabled {
            original_ms.max(1000)
        } else {
            original_ms
        };
        *self = Self::dashboard(now, rate, economy);
        if enabled {
            self.next_main += self.main;
            self.next_other += self.other;
        }
    }

    fn resume(&mut self, now: Instant) {
        self.next_main = now;
        self.next_other = now;
    }

    fn after_wake(&mut self, now: Instant) {
        // A wake forces a full sample. Discard both old deadlines.
        self.next_main = now + self.main;
        self.next_other = now + self.other;
    }

    fn advance(&mut self, now: Instant) -> Refresh {
        // Skip missed periods without a burst of near-zero counter intervals.
        let advance = |deadline: &mut Instant, period: Duration| {
            if *deadline > now {
                return false;
            }
            let late = now.duration_since(*deadline).as_nanos() % period.as_nanos();
            *deadline = now + period - Duration::from_nanos(late as u64);
            true
        };
        match (
            advance(&mut self.next_main, self.main),
            advance(&mut self.next_other, self.other),
        ) {
            (true, true) => Refresh::All,
            (true, false) => Refresh::Main,
            (false, true) => Refresh::Other,
            _ => unreachable!("clock advanced before its deadline"),
        }
    }
}

struct Tick {
    seq: u64,
    issued: Instant,
    woke: bool,
    refresh: Refresh,
    epoch_ms: u64,
    elapsed_ms: u64,
    uptime_secs: Option<u64>,
    deadline: Instant,
}

#[derive(Clone)]
struct Dispatcher {
    generation: Arc<AtomicU64>,
    slept_ms: u64,
    boot_start: Option<u64>,
    start: Instant,
    seq: u64,
    main: Vec<SyncSender<u64>>,
    other: Vec<SyncSender<u64>>,
    budget: Duration,
}

impl Dispatcher {
    fn woke(&mut self, sleep_ms: u64) -> bool {
        if sleep_ms.saturating_sub(self.slept_ms) < 250 {
            return false;
        }
        self.slept_ms = sleep_ms;
        self.generation.fetch_add(1, Ordering::Relaxed);
        true
    }
    fn issue(&mut self, refresh: Refresh) -> Tick {
        self.seq += 1;
        let now = Instant::now();
        let active_ms = now.duration_since(self.start).as_millis() as u64;
        let uptime = boot_ms();
        let elapsed_ms = self
            .boot_start
            .zip(uptime)
            .map(|(start, now)| now.saturating_sub(start))
            .unwrap_or_else(|| active_ms.saturating_add(self.slept_ms));
        // After sleep no old rate baseline, cache or sample may be promoted
        // as fresh. Reopen each worker on its own thread before the next read.
        let woke = self.woke(elapsed_ms.saturating_sub(active_ms));
        let refresh = if woke { Refresh::All } else { refresh };
        let tick = Tick {
            seq: self.seq,
            issued: now,
            woke,
            epoch_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            elapsed_ms,
            uptime_secs: uptime.map(|ms| ms / 1000),
            refresh,
            deadline: now + self.budget,
        };
        for (group, requests) in [(Refresh::Main, &self.main), (Refresh::Other, &self.other)] {
            if refresh.includes(group) {
                for request in requests {
                    let _ = request.try_send(tick.seq);
                }
            }
        }
        tick
    }
}

pub struct Sampler {
    slow: Arc<AtomicBool>,
    cpu: Option<Worker<system::Cpu>>,
    system: Worker<System>,
    thermal: Worker<Vec<crate::thermal::Sensor>>,
    gpu: Worker<Vec<Gpu>>,
    dispatch: Dispatcher,
}

impl<T: Send + 'static> Worker<T> {
    fn reloadable<C: Send + 'static>(
        name: &str,
        generation: &Arc<AtomicU64>,
        init: impl Fn() -> C + Send + 'static,
        mut read: impl FnMut(&mut C) -> T + Send + 'static,
    ) -> Self {
        let generation = generation.clone();
        let mut version = 0;
        let mut collector = None;
        Self::new(name, move || {
            let current = generation.load(Ordering::Relaxed);
            if version != current {
                collector = None;
                version = current;
            }
            read(collector.get_or_insert_with(&init))
        })
    }
}

impl Sampler {
    pub fn with_interval(interval_ms: u64) -> Self {
        Self::with_inventory(interval_ms, 0)
    }

    pub fn with_inventory(interval_ms: u64, inventory_ms: u64) -> Self {
        let interactive = interval_ms <= 500;
        let generation = Arc::<AtomicU64>::default();
        let cpu = interactive.then(|| {
            Worker::reloadable(
                "vitals-cpu",
                &generation,
                system::Collector::default,
                system::Collector::sample_cpu,
            )
        });
        let thermal = Worker::reloadable(
            "vitals-thermal",
            &generation,
            crate::thermal::Collector::default,
            crate::thermal::Collector::sample,
        );
        let system = Worker::reloadable(
            "vitals-system",
            &generation,
            system::Collector::default,
            move |s| {
                if interactive {
                    s.sample_rest_with_inventory(interval_ms, inventory_ms)
                } else {
                    s.sample()
                }
            },
        );
        let slow = Arc::<AtomicBool>::default();
        let slow_gpu = slow.clone();
        let gpu = Worker::reloadable(
            "vitals-gpu",
            &generation,
            gpu::Collector::default,
            move |collector| {
                // The old fast PCIe reader expires samples at three periods.
                // Switch to synchronous traffic and a matching budget while idle.
                let interval_ms = if slow_gpu.load(Ordering::Relaxed) {
                    interval_ms.max(1000)
                } else {
                    interval_ms
                };
                if inventory_ms == 0 {
                    collector.collect(interval_ms)
                } else {
                    collector.collect_with_inventory(interval_ms, inventory_ms)
                }
            },
        );
        let mut main = vec![gpu.request.clone()];
        if let Some(worker) = &cpu {
            main.push(worker.request.clone());
        }
        let dispatch = Dispatcher {
            generation,
            slept_ms: 0,
            boot_start: boot_ms(),
            start: Instant::now(),
            seq: 0,
            main,
            other: vec![system.request.clone(), thermal.request.clone()],
            budget: Duration::from_millis(match interval_ms {
                50 => 45,
                100 => 90,
                300 => 250,
                _ => 450,
            }),
        };
        Self {
            slow,
            cpu,
            system,
            thermal,
            gpu,
            dispatch,
        }
    }

    pub fn sample(&mut self) -> Frame {
        let tick = self.dispatch.issue(Refresh::All);
        let mut frame = Frame::default();
        self.collect(tick, &mut frame);
        frame
    }

    fn collect(&mut self, tick: Tick, f: &mut Frame) {
        let Tick {
            seq,
            refresh,
            deadline,
            epoch_ms,
            elapsed_ms,
            ..
        } = tick;
        let delta = elapsed_ms.saturating_sub(f.elapsed_ms);
        f.epoch_ms = epoch_ms;
        f.elapsed_ms = elapsed_ms;
        f.uptime_secs = tick.uptime_secs;
        f.refresh = refresh;
        f.delayed.retain(|name| match name.as_str() {
            "CPU" | "GPU" => !refresh.includes(Refresh::Main),
            _ => !refresh.includes(Refresh::Other),
        });
        if refresh.includes(Refresh::Other) {
            let cpu = std::mem::take(&mut f.system.cpu);
            f.system = self.system.take(seq, deadline).unwrap_or_else(|| {
                f.delayed.push("System".into());
                Default::default()
            });
            f.sensors = self.thermal.take(seq, deadline).unwrap_or_else(|| {
                f.delayed.push("Thermal".into());
                Vec::new()
            });
            if self.cpu.is_some() {
                f.system.cpu = cpu;
            }
        } else if let Some(age) = &mut f.system.io_tasks_age_ms {
            *age = age.saturating_add(delta);
        }
        if refresh.includes(Refresh::Main) {
            if let Some(cpu) = &self.cpu {
                f.system.cpu = cpu.take(seq, deadline).unwrap_or_else(|| {
                    f.delayed.push("CPU".into());
                    Default::default()
                });
            }
            f.gpus = self.gpu.take(seq, deadline).unwrap_or_else(|| {
                f.delayed.push("GPU".into());
                Vec::new()
            });
        } else {
            for g in &mut f.gpus {
                for age in [&mut g.fan_process_age_ms, &mut g.pcie_age_ms]
                    .into_iter()
                    .flatten()
                {
                    *age = age.saturating_add(delta);
                }
            }
        }
    }

    /// Dispatch concurrent work on time even if a previous tick is still in flight.
    /// Collect in dispatch order so history and captured frames stay monotonic.
    pub fn run_live<C: Into<Control> + Send + 'static>(
        interval_ms: u64,
        inventory_ms: u64,
        commands: Receiver<C>,
        mut deliver: impl FnMut(Instant, Frame) -> bool,
    ) {
        let mut sampler = Self::with_inventory(interval_ms, inventory_ms);
        let (send, pending) = mpsc::sync_channel(2);
        let mut dispatch = sampler.dispatch.clone();
        let slow = sampler.slow.clone();
        let regular_budget = dispatch.budget;
        thread::spawn(move || {
            let mut clock = Clock::dashboard(dispatch.start, interval_ms, inventory_ms != 0);
            let mut paused = false;
            let mut last_tick = None;
            loop {
                let command = if paused {
                    commands
                        .recv()
                        .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                } else {
                    let deadline = last_tick.map_or(clock.next(), |last: Instant| {
                        clock.next().max(last + Duration::from_millis(2))
                    });
                    commands.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                };
                match command.map(Into::into) {
                    Ok(Control::Pause(value)) => {
                        if paused && !value {
                            clock.resume(Instant::now());
                        }
                        paused = value;
                        continue;
                    }
                    Ok(Control::Background(value)) => {
                        slow.store(value, Ordering::Relaxed);
                        dispatch.budget = if value {
                            Duration::from_millis(450)
                        } else {
                            regular_budget
                        };
                        clock.background(Instant::now(), interval_ms, inventory_ms != 0, value);
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                let now = Instant::now();
                if now >= clock.next() {
                    last_tick = Some(now);
                    let refresh = clock.advance(now);
                    let tick = dispatch.issue(refresh);
                    if tick.woke {
                        clock.after_wake(tick.issued);
                    }
                    if send.send(tick).is_err() {
                        break;
                    }
                }
            }
        });
        let mut latest = Frame::default();
        let mut previous = None;
        for tick in pending {
            if previous.is_some_and(|ms| tick.elapsed_ms <= ms) {
                continue;
            }
            previous = Some(tick.elapsed_ms);
            let split = interval_ms == 300 || (inventory_ms != 0 && interval_ms < 500);
            let full_rate = tick.refresh == Refresh::All && !split;
            let issued = tick.issued;
            sampler.collect(tick, &mut latest);
            // Only split refresh needs the previous groups' measurements.
            let output = if full_rate {
                std::mem::take(&mut latest)
            } else {
                latest.clone()
            };
            if !deliver(issued, output) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_clocks_coincide_every_fifteen_hundred_ms() {
        let start = Instant::now();
        let mut clock = Clock::new(start, 300);
        let mut counts = [0; 2];
        for i in 0..4201 {
            let now = clock.next();
            let t = now.duration_since(start).as_millis();
            let refresh = clock.advance(now + Duration::from_micros(137));
            assert_eq!(refresh.includes(Refresh::Main), t % 300 == 0);
            assert_eq!(refresh.includes(Refresh::Other), t % 500 == 0);
            counts[0] += usize::from(refresh.includes(Refresh::Main));
            counts[1] += usize::from(refresh.includes(Refresh::Other));
            if i == 4200 {
                assert_eq!(t, 900_000);
            }
        }
        assert_eq!(counts, [3001, 1801]);
    }

    #[test]
    fn fast_modes_keep_all_sources_in_phase_and_leave_visible_gaps() {
        for ms in [50, 100] {
            let start = Instant::now();
            let mut clock = Clock::new(start, ms);
            let mut history = History::default();
            for frame in 0..=900_000 / ms {
                let elapsed = frame * ms;
                let next = start + Duration::from_millis(elapsed);
                assert_eq!(clock.next(), next);
                assert_eq!(
                    clock.advance(next + Duration::from_micros(900)),
                    Refresh::All
                );
                if frame < 12 {
                    history.add(Frame {
                        elapsed_ms: elapsed,
                        ..Default::default()
                    });
                }
            }
            assert!(history.gap_limit_ms() >= 2 * ms);
            assert!(history.gap_limit_ms() < 3 * ms);
        }
    }

    #[test]
    fn wake_and_resume_reset_both_deadlines_without_backlog() {
        let start = Instant::now();
        let mut clock = Clock::dashboard(start, 100, true);
        assert_eq!(clock.advance(start), Refresh::All);
        let wake = start + Duration::from_millis(900);
        clock.after_wake(wake);
        assert_eq!(clock.next(), wake + Duration::from_millis(100));
        assert_eq!(clock.advance(clock.next()), Refresh::Main);
        assert_eq!(
            clock.advance(wake + Duration::from_millis(500)),
            Refresh::All
        );
        let resume = start + Duration::from_secs(20);
        clock.resume(resume);
        assert_eq!(clock.advance(resume), Refresh::All);
        assert_eq!(clock.next(), resume + Duration::from_millis(100));
    }

    #[test]
    fn wake_discards_prior_collector_state_once() {
        let generation = Arc::<AtomicU64>::default();
        let mut dispatcher = Dispatcher {
            generation: generation.clone(),
            slept_ms: 0,
            boot_start: None,
            start: Instant::now(),
            seq: 0,
            main: vec![],
            other: vec![],
            budget: Duration::from_secs(1),
        };
        let worker = Worker::reloadable(
            "vitals-test",
            &generation,
            || 0,
            |i| {
                *i += 1;
                *i
            },
        );
        for (id, (slept, reset, expected)) in [
            (0, false, 1),
            (1, false, 2),
            (60_000, true, 1),
            (60_002, false, 2),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(dispatcher.woke(slept), reset);
            worker.request.send(id as u64).unwrap();
            assert_eq!(
                worker.take(id as u64, Instant::now() + Duration::from_secs(1)),
                Some(expected)
            );
        }
    }

    #[test]
    fn adaptive_avoids_backlog_and_restores_split_rates() {
        let start = Instant::now();
        let mut clock = Clock::new(start, 300);
        clock.background(start, 300, false, true);
        assert_eq!(clock.next(), start + Duration::from_secs(1));
        assert_eq!(clock.advance(start + Duration::from_secs(30)), Refresh::All);
        let resume = start + Duration::from_secs(31);
        clock.background(resume, 300, false, false);
        assert_eq!(clock.advance(resume), Refresh::All);
        assert_eq!(
            clock.advance(resume + Duration::from_millis(300)),
            Refresh::Main
        );
        assert_eq!(
            clock.advance(resume + Duration::from_millis(500)),
            Refresh::Other
        );
        let mut history = History::default();
        for elapsed_ms in [0, 100, 200, 30200] {
            history.add(Frame {
                elapsed_ms,
                ..Default::default()
            });
        }
        assert!(history.gap_limit_ms() < 30000);
        history.trim_to(30);
        assert_eq!(history.frames.len(), 2);
        assert!(boot_ms().is_some());
    }

    #[test]
    fn economy_keeps_fast_graphs_and_ages_secondary_samples() {
        for ms in [50, 100, 300, 500, 1000, 2000, 5000] {
            let start = Instant::now();
            let mut clock = Clock::dashboard(start, ms, true);
            for _ in 0..120 {
                let t = clock.next();
                let elapsed = t.duration_since(start).as_millis() as u64;
                let refresh = clock.advance(t);
                assert_eq!(refresh.includes(Refresh::Main), elapsed.is_multiple_of(ms));
                assert_eq!(
                    refresh.includes(Refresh::Other),
                    elapsed.is_multiple_of(ms.max(500))
                );
            }
        }
    }

    #[test]
    fn skips_backlog_and_preserves_phase() {
        let start = Instant::now();
        let mut clock = Clock::new(start, 300);
        assert_eq!(
            clock.advance(start + Duration::from_millis(871)),
            Refresh::All
        );
        assert_eq!(clock.next(), start + Duration::from_millis(900));
        for ms in [50, 100, 500, 1000, 2000, 5000] {
            let mut c = Clock::new(start, ms);
            assert_eq!(c.advance(start), Refresh::All);
            assert_eq!(c.next(), start + Duration::from_millis(ms));
        }
    }
}
