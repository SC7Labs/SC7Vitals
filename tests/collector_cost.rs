//! Independent CPU cost by collector. Keep this out of ordinary unit test runs.
use sc7_vitals::{gpu, system};
use std::time::{Duration, Instant};

fn thread_cpu() -> Duration {
    let mut sample = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: sample is writable storage for one timespec on the calling thread.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut sample) };
    assert_eq!(result, 0);
    Duration::new(sample.tv_sec as u64, sample.tv_nsec as u32)
}

#[test]
#[ignore = "explicit 30-second read-only Linux driver measurement"]
fn collector_cost_by_thread() {
    let mut system = system::Collector::default();
    let mut gpu = gpu::Collector::default();
    let mut system_time = Duration::ZERO;
    let mut gpu_time = Duration::ZERO;
    let mut io_time = Duration::ZERO;
    let mut serialization_time = Duration::ZERO;
    for i in 0..=30 {
        let deadline = Instant::now() + Duration::from_secs(1);
        let start = thread_cpu();
        let sys = system.sample();
        let split = thread_cpu();
        let cards = gpu.sample();
        let done = thread_cpu();
        let _bytes = serde_json::to_vec(&(&sys, &cards)).unwrap();
        let encoded = thread_cpu();
        // Independent approximation of the per-process scan alone. Use the
        // same UID filter and read only kernel byte counters, no arguments.
        let mut scanned = 0;
        // SAFETY: getuid takes no parameters and has no preconditions.
        let uid = unsafe { libc::getuid() };
        use std::os::unix::fs::MetadataExt;
        for dir in std::fs::read_dir("/proc").unwrap().flatten() {
            if !dir
                .file_name()
                .as_encoded_bytes()
                .iter()
                .all(u8::is_ascii_digit)
            {
                continue;
            }
            let path = dir.path().join("io");
            if path.metadata().is_ok_and(|info| info.uid() == uid) && std::fs::read(path).is_ok() {
                scanned += 1;
            }
        }
        let io_done = thread_cpu();
        if i == 0 {
            let sources = cards.iter().map(|c| c.source.as_str()).collect::<Vec<_>>();
            println!("gpu_sources={sources:?}, accessible_io_files={scanned}");
        } else {
            system_time += split - start;
            gpu_time += done - split;
            serialization_time += encoded - done;
            io_time += io_done - encoded;
        }
        if i < 30 {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
    }
    for (component, total) in [
        ("system", system_time),
        ("gpu", gpu_time),
        ("serialization", serialization_time),
        ("separate_io_probe", io_time),
    ] {
        println!("{component} mean_cpu_us={}", total.as_micros() / 30);
    }
}
