//! Accelerate the history clock only. Live driver and widget stability need a separate soak.
use sc7_vitals::engine::{History, Sampler};

fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("Linux procfs");
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|word| word.parse().ok())
        .expect("VmRSS in KiB")
}

#[test]
#[ignore = "explicit Linux memory measurement with local read-only collectors"]
fn accelerated_history_retention() {
    let frame = Sampler::with_interval(1000).sample();
    let mut history = History::default();
    let mut filled = 0;
    for sec in 0..=86_400 {
        let mut sample = frame.clone();
        sample.elapsed_ms = sec * 1000;
        // Force an event every second to exercise both retention limits.
        sample.system.cpu.thermal_throttled = Some(sec % 2 == 1);
        history.add(sample);
        if matches!(sec, 960 | 3600 | 28_800 | 86_400) {
            assert_eq!(history.frames.len(), 901);
            assert_eq!(
                history.frames.front().unwrap().elapsed_ms,
                (sec - 900) * 1000
            );
            assert_eq!(history.events.len(), 200);
            let rss = rss_kib();
            println!("simulated_seconds={sec} rss_kib={rss}");
            if sec == 960 {
                filled = rss;
            }
            assert!(rss <= filled + 8 * 1024, "growth exceeded 8 MiB");
        }
    }
}

#[test]
#[ignore = "accelerated Linux memory measurement with a read-only workstation sample"]
fn fast_history_retention() {
    // Reuse just one workstation inventory. This measures the cost of retaining
    // the readings without keeping a live machine under load for 30 minutes.
    let mut sampler = Sampler::with_interval(100);
    sampler.sample();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let frame = sampler.sample();
    assert!(frame.delayed.is_empty());
    for ms in [100, 50] {
        let mut history = History::default();
        let mut filled = 0;
        let capacity = 900_000 / ms + 1;
        for tick in 0..=1_800_000 / ms {
            let mut sample = frame.clone();
            sample.elapsed_ms = tick * ms;
            sample.system.cpu.thermal_throttled = Some(tick % 2 == 1);
            history.add(sample);
            if tick == 960_000 / ms || tick == 1_800_000 / ms {
                assert_eq!(history.frames.len(), capacity as usize);
                assert_eq!(
                    history.frames.front().unwrap().elapsed_ms,
                    tick * ms - 900_000
                );
                assert_eq!(history.events.len(), 200);
                let rss = rss_kib();
                println!(
                    "interval_ms={ms} frames={capacity} simulated_ms={} rss_kib={rss}",
                    tick * ms
                );
                if filled == 0 {
                    filled = rss;
                }
                assert!(rss <= filled + 8 * 1024, "growth exceeded 8 MiB");
            }
        }
    }
}
