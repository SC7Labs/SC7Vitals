use super::*;
use crate::{
    document::{load, save, save_redacted},
    engine::Refresh,
};
use std::{fs, os::unix::fs::PermissionsExt};

const LABEL: &str = "private-canary/Δ";
const IDENTIFIER: u32 = 789_512;

fn fixture() -> Frame {
    Frame {
        refresh: Refresh::Other,
        elapsed_ms: 9_876_543,
        epoch_ms: 1_881_223_344_556,
        uptime_secs: Some(172_801),
        delayed: vec![LABEL.into(), "GPU".into()],
        system: System {
            cpu: Cpu {
                model: LABEL.into(),
                power_limits_w: vec![(LABEL.into(), 95.)],
                freq_source: Some(LABEL.into()),
                power_source: Some(LABEL.into()),
                temp_source: Some(LABEL.into()),
                ccd_c: vec![(LABEL.into(), 45.5)],
                cores: vec![Core {
                    package: Some(IDENTIFIER),
                    die: Some(IDENTIFIER),
                    id: Some(IDENTIFIER),
                    threads: vec![Thread {
                        id: IDENTIFIER,
                        freq_source: Some(LABEL.into()),
                        mhz: Some(2300.),
                        ..Thread::default()
                    }],
                    ..Core::default()
                }],
                ..Cpu::default()
            },
            fans: vec![Fan {
                name: LABEL.into(),
                rpm: Some(580),
            }],
            network: vec![Network {
                name: LABEL.into(),
                rx_bps: Some(22.),
                tx_bps: None,
            }],
            accelerators: vec![Accelerator {
                name: LABEL.into(),
                busy_pct: Some(0.),
                mhz: None,
            }],
            disks: vec![Disk {
                name: LABEL.into(),
                health: Some(LABEL.into()),
                smart_age_secs: Some(12),
                smart_critical_warnings: Some(vec![LABEL.into(), "degraded".into()]),
                ..Disk::default()
            }],
            volumes: vec![Volume {
                name: LABEL.into(),
                available_bytes: 42,
                ..Volume::default()
            }],
            processes: vec![Process {
                pid: IDENTIFIER,
                name: LABEL.into(),
                cpu_pct: Some(301.),
                rss_bytes: None,
            }],
            io_tasks: vec![IoTask {
                pid: IDENTIFIER,
                read_bps: 11.,
                write_bps: 2.,
            }],
            ..System::default()
        },
        gpus: vec![Gpu {
            id: LABEL.into(),
            name: LABEL.into(),
            vendor: LABEL.into(),
            source: LABEL.into(),
            graphics: Some(vec![ComputeProcess {
                pid: IDENTIFIER,
                vram_mib: Some(40.),
            }]),
            compute: Some(vec![ComputeProcess {
                pid: IDENTIFIER,
                vram_mib: Some(4096.),
            }]),
            ..Gpu::default()
        }],
        sensors: vec![Sensor {
            name: LABEL.into(),
            temp_c: 41.,
        }],
        inference: Inference {
            status: LABEL.into(),
            model: Some(LABEL.into()),
            backend: Some(LABEL.into()),
            quantization: Some(LABEL.into()),
            age_ms: Some(50),
            generation_tps: Some(55.5),
            ..Inference::default()
        },
    }
}

#[test]
fn redacted_export_is_private_replayable_and_independent_of_original() {
    let dir = std::env::temp_dir().join(format!("sc7-redact-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut history = History::default();
    assert!(save_redacted(&dir, &history, 1).is_err());
    assert!(!is_redacted(&history));
    let first = fixture();
    let mut excluded = first.clone();
    excluded.elapsed_ms -= 2000;
    excluded.gpus[0].id = "earlier".into();
    history.add(excluded);
    history.add(first.clone());
    let mut second = first;
    second.refresh = Refresh::Main;
    second.elapsed_ms += 300;
    second.epoch_ms -= 600; // clock correction must not alter relative spacing
    second.inference.status = "Connected".into();
    second.system.disks[0].health = Some("Thermal alarm".into());
    history.add(second);

    let full = save(&dir, &history, 1).unwrap();
    let path = save_redacted(&dir, &history, 1).unwrap();
    assert_eq!(path, dir.join("Vitals-redacted.sc7vitals"));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let raw = fs::read_to_string(&path).unwrap();
    let original = fs::read_to_string(&full).unwrap();
    assert_eq!(
        load(&full).unwrap().last().unwrap().uptime_secs,
        Some(172_801)
    );
    assert!(!raw.contains("uptime_secs"));
    for value in [LABEL, "789512", "9876543", "1881223344556"] {
        assert!(original.contains(value));
        assert!(!raw.contains(value));
    }
    assert!(!is_redacted(&history));
    assert_eq!(
        fs::read_to_string(save(&dir, &history, 1).unwrap()).unwrap(),
        original
    );
    let replay = load(&path).unwrap();
    assert!(is_redacted(&replay));
    assert_eq!(replay.frames.len(), 2);
    assert!(replay.events.iter().all(|(_, e)| !e.contains(LABEL)));
    let a = &replay.frames[0];
    let b = &replay.frames[1];
    assert_eq!(
        (a.elapsed_ms, a.epoch_ms, a.refresh),
        (0, 0, Refresh::Other)
    );
    assert_eq!(
        (b.elapsed_ms, b.epoch_ms, b.refresh),
        (300, 300, Refresh::Main)
    );
    assert_eq!(a.delayed, ["GPU"]);
    assert_eq!(a.inference.status, "Unavailable");
    assert_eq!(b.inference.status, "Connected");
    assert_eq!(a.inference.age_ms, Some(50));
    assert_eq!(a.inference.generation_tps, Some(55.5));
    let s = &a.system;
    assert_eq!(s.cpu.cores[0].threads[0].mhz, Some(2300.));
    assert_eq!(s.cpu.ccd_c[0].1, 45.5);
    assert_eq!(s.disks[0].health, None);
    assert_eq!(b.system.disks[0].health.as_deref(), Some("Thermal alarm"));
    assert_eq!(
        s.disks[0].smart_critical_warnings.as_ref().unwrap(),
        &["other", "degraded"]
    );
    assert_eq!(s.volumes[0].available_bytes, 42);
    let task = &s.processes[0];
    assert_eq!(task.cpu_pct, Some(301.));
    assert_eq!(task.rss_bytes, None);
    assert_eq!(task.pid, s.io_tasks[0].pid);
    let gpu = a.gpu("gpu-1").unwrap();
    let client = &gpu.compute.as_ref().unwrap()[0];
    assert_eq!(client.pid, task.pid);
    assert_eq!(client.vram_mib, Some(4096.));
    let again = save_redacted(&dir, &replay, 1).unwrap();
    assert_eq!(again, dir.join("Vitals-redacted-1.sc7vitals"));
    assert_eq!(fs::read_to_string(&again).unwrap(), raw);
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);

    // A replay can fake the presentation marker. Export must still sanitize it.
    let mut forged = fixture();
    forged.system.cpu.model = PROCESSOR.into();
    forged.epoch_ms = forged.elapsed_ms;
    let mut untrusted = History::default();
    untrusted.add(forged);
    assert!(is_redacted(&untrusted));
    let checked = save_redacted(&dir, &untrusted, 1).unwrap();
    assert!(!fs::read_to_string(checked).unwrap().contains(LABEL));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn aliases_follow_identity_across_reordering_and_restart_on_new_export() {
    let mut first = fixture();
    first.gpus.push(Gpu {
        id: "another".into(),
        ..Gpu::default()
    });
    first.sensors.push(Sensor {
        name: "another".into(),
        temp_c: 28.,
    });
    first.system.processes.push(Process {
        pid: 917_212,
        name: LABEL.into(),
        ..Process::default()
    });
    let mut next = first.clone();
    next.gpus.reverse();
    next.sensors.reverse();
    next.system.processes.reverse();
    next.inference.model = Some("another".into());
    let mut aliases = Aliases::default();
    let a = aliases.frame(&first, 0);
    let b = aliases.frame(&next, 0);
    assert_eq!(a.gpus[0].id, b.gpus[1].id);
    assert_ne!(a.gpus[0].id, b.gpus[0].id);
    assert_eq!(a.sensors[0].name, b.sensors[1].name);
    assert_ne!(a.sensors[0].name, b.sensors[0].name);
    assert_eq!(a.system.processes[0].name, b.system.processes[1].name);
    assert_ne!(a.system.processes[0].pid, b.system.processes[0].pid);
    assert_eq!(a.inference.backend, b.inference.backend);
    assert_ne!(a.inference.model, b.inference.model);
    let fresh = Aliases::default().frame(&next, 0);
    assert_eq!(fresh.inference.model, a.inference.model);
    assert_eq!(fresh.gpus[0].id, a.gpus[0].id);
}
