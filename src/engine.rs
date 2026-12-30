//! A single sampling clock, isolated driver and runtime workers and bounded history.
use crate::{
    config::Focus,
    gpu::{self, Gpu},
    inference::{self, Inference},
    system::{self, System},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Fifteen minutes at 20 Hz including both endpoints.
pub const MAX_FRAMES: usize = 900 * 20 + 1;
pub const MAX_CLI_FRAMES: usize = MAX_FRAMES;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Refresh {
    #[default]
    All,
    Main,
    Other,
}

impl Refresh {
    fn is_all(&self) -> bool {
        *self == Self::All
    }
    pub fn includes(self, group: Self) -> bool {
        self == Self::All || self == group
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Frame {
    /// Other fields carry their previous readings when just one group sampled.
    #[serde(default, skip_serializing_if = "Refresh::is_all")]
    pub refresh: Refresh,
    pub epoch_ms: u64,
    pub elapsed_ms: u64,
    /// Linux time since boot, including suspend. Absent from legacy and redacted captures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    pub system: System,
    pub gpus: Vec<Gpu>,
    pub inference: Inference,
    pub delayed: Vec<String>,
    #[serde(default)]
    pub sensors: Vec<crate::thermal::Sensor>,
}

impl Frame {
    pub fn gpu(&self, id: &str) -> Option<&Gpu> {
        if !id.is_empty() {
            return self.gpus.iter().find(|g| g.id == id);
        }
        self.gpus.iter().max_by_key(|g| {
            (
                g.temp_c.is_some_and(|v| v >= 85.) || vram_pct(g).is_some_and(|v| v >= 95.),
                g.usage_pct.is_some_and(|v| v >= 60.),
                g.compute.as_ref().is_some_and(|p| !p.is_empty()),
                g.usage_pct.is_some() || g.vram_used_mib.is_some(),
                g.vram_total_mib.unwrap_or_default() as u64,
                g.usage_pct.unwrap_or_default() as u64,
            )
        })
    }
    pub fn ram_pct(&self) -> Option<f64> {
        let m = &self.system.memory;
        ratio(m.used_bytes? as f64, m.total_bytes? as f64)
    }
    pub fn alerts(&self) -> Vec<String> {
        let mut out = vec![];
        let c = &self.system.cpu;
        if c.thermal_throttled == Some(true) {
            out.push("CPU thermal throttling".into());
        }
        if c.power_throttled == Some(true) {
            out.push("CPU power limit".into());
        }
        if c.temp_c.is_some_and(|t| t >= 90.) {
            out.push("CPU ≥ 90°C".into());
        }
        if self.system.memory.pressure_pct.is_some_and(|x| x >= 5.) {
            out.push("Memory stalls ≥ 5%".into());
        }
        if self.ram_pct().is_some_and(|p| p >= 95.) {
            out.push("RAM ≥ 95%".into());
        }
        for g in &self.gpus {
            if g.thermal_limited == Some(true) {
                out.push(format!("{} thermal limiting", g.vendor));
            }
            if g.power_limited == Some(true) {
                out.push(format!("{} power limiting", g.vendor));
            }
            if g.temp_c.is_some_and(|t| t >= 85.) {
                out.push(format!("{} ≥ 85°C", g.vendor));
            }
            if vram_pct(g).is_some_and(|x| x >= 95.) {
                out.push(format!("{} VRAM ≥ 95%", g.vendor));
            }
        }
        for d in &self.system.disks {
            if smart_alert(d) {
                out.push(format!("{} SMART warning (cached ≤1 h)", d.name));
            }
            if d.temp_alarm == Some(true) {
                out.push(format!("{} temperature alarm", d.name));
            }
            if d.latency_ms.is_some_and(|v| v >= 50.) && d.busy_pct.is_some_and(|v| v >= 50.) {
                out.push(format!("{} latency ≥ 50 ms", d.name));
            }
        }
        for source in &self.delayed {
            out.push(format!("{source} timeout"));
        }
        out
    }
    pub fn activity(&self) -> Focus {
        use Focus::*;
        let s = &self.system;
        if s.cpu.thermal_throttled == Some(true)
            || s.cpu.power_throttled == Some(true)
            || s.cpu.temp_c.is_some_and(|t| t >= 90.)
        {
            return Processor;
        }
        if s.memory.pressure_pct.is_some_and(|p| p >= 2.)
            || self.ram_pct().is_some_and(|p| p >= 93.)
        {
            return Memory;
        }
        if self
            .gpus
            .iter()
            .any(|g| g.temp_c.is_some_and(|t| t >= 85.) || vram_pct(g).is_some_and(|v| v >= 95.))
        {
            return Graphics;
        }
        if s.disks.iter().any(|d| {
            smart_alert(d)
                || d.temp_alarm == Some(true)
                || d.busy_pct.is_some_and(|v| v >= 80.) && d.latency_ms.is_some_and(|t| t >= 25.)
        }) {
            return Storage;
        }
        let a = &self.inference;
        if a.sessions.unwrap_or(0) > 0
            || (a.sessions.is_none()
                && (a.generation_tps.unwrap_or(0.) > 0. || a.prompt_tps.unwrap_or(0.) > 0.))
        {
            return Inference;
        }
        if self
            .gpus
            .iter()
            .any(|g| g.usage_pct.is_some_and(|v| v >= 60.))
        {
            return Graphics;
        }
        if s.cpu.usage_pct.is_some_and(|v| v >= 60.) {
            return Processor;
        }
        if s.disks.iter().any(|d| d.busy_pct.is_some_and(|v| v >= 60.)) {
            return Storage;
        }
        Overview
    }
}

fn smart_alert(d: &system::Disk) -> bool {
    d.smart_age_secs.is_some_and(|age| age <= 3600)
        && d.smart_critical_warnings
            .as_ref()
            .is_some_and(|flags| !flags.is_empty())
}

pub fn ratio(used: f64, total: f64) -> Option<f64> {
    (total > 0.)
        .then_some(100. * used / total)
        .filter(|p| p.is_finite())
}
pub fn vram_pct(g: &Gpu) -> Option<f64> {
    ratio(g.vram_used_mib?, g.vram_total_mib?)
}

#[derive(Default, Clone)]
pub struct History {
    pub frames: VecDeque<Arc<Frame>>,
    pub events: VecDeque<(u64, String)>,
    pub focus: Focus,
    candidate: Focus,
    streak: usize,
}
impl History {
    pub fn add(&mut self, sample: Frame) {
        let t = sample.elapsed_ms;
        let a = sample.activity();
        let alerts = sample.alerts();
        if self.candidate != a {
            self.streak = 0;
            self.candidate = a;
        }
        let fresh = match a {
            Focus::Processor | Focus::Graphics => sample.refresh.includes(Refresh::Main),
            Focus::Memory | Focus::Storage => sample.refresh.includes(Refresh::Other),
            Focus::Inference => {
                sample.refresh.includes(Refresh::Other) && sample.inference.age_ms.unwrap_or(0) == 0
            }
            _ => true,
        };
        self.streak += usize::from(fresh);
        if self.focus == Focus::Auto {
            self.focus = Focus::Overview;
        }
        let switch = if a == Focus::Inference {
            fresh
        } else {
            self.streak >= 3 || !alerts.is_empty()
        };
        if self.focus != a && switch {
            self.focus = a;
            self.events.push_back((t, format!("{a:?} focus")));
        }
        let last = self.frames.back();
        let old = last.map(|f| f.alerts()).unwrap_or_default();
        if old != alerts {
            self.events.push_back((
                t,
                if alerts.is_empty() {
                    "Alerts cleared".into()
                } else {
                    alerts.join("  ·  ")
                },
            ));
        }
        if let Some(prev) = last {
            if prev.inference.sessions != sample.inference.sessions {
                if let Some(n) = sample.inference.sessions {
                    self.events.push_back((t, format!("Active sessions {n}")));
                }
            }
        }
        self.frames.push_back(Arc::new(sample));
        while self.frames.len() > MAX_FRAMES
            || self
                .frames
                .front()
                .is_some_and(|x| x.elapsed_ms.saturating_add(900_000) < t)
        {
            self.frames.pop_front();
        }
        while self.events.len() > 200
            || self
                .events
                .front()
                .is_some_and(|e| e.0.saturating_add(900_000) < t)
        {
            self.events.pop_front();
        }
    }
    /// Explicit low-memory mode keeps the requested viewport and its events only.
    pub fn trim_to(&mut self, seconds: u64) {
        let Some(last) = self.last() else {
            return;
        };
        let start = last.elapsed_ms.saturating_sub(seconds.saturating_mul(1000));
        while self.frames.front().is_some_and(|x| x.elapsed_ms < start) {
            self.frames.pop_front();
        }
        while self.events.front().is_some_and(|x| x.0 < start) {
            self.events.pop_front();
        }
    }
    pub fn gap_limit_ms(&self) -> u64 {
        let mut intervals = [0; 9];
        let mut n = 0;
        for (a, b) in self.frames.iter().zip(self.frames.iter().skip(1)).take(9) {
            intervals[n] = b.elapsed_ms.saturating_sub(a.elapsed_ms);
            n += 1;
        }
        intervals[..n].sort_unstable();
        let median = intervals[n / 2].clamp(50, 5000);
        if median < 150
            && self
                .frames
                .iter()
                .rev()
                .take(10)
                .all(|f| f.refresh == Refresh::All)
        {
            median * 2 + 25
        } else {
            median.max(300) * 2 + 500
        }
    }
    pub fn latest_for(&self, group: Refresh) -> Option<&Frame> {
        self.frames
            .iter()
            .rev()
            .find(|f| f.refresh.includes(group))
            .map(AsRef::as_ref)
    }
    pub fn last(&self) -> Option<&Frame> {
        self.frames.back().map(AsRef::as_ref)
    }
}

// A stalled driver cannot build up work or publish an old value as current.
struct Worker<T> {
    request: SyncSender<u64>,
    response: Receiver<(u64, T)>,
}
impl<T: Send + 'static> Worker<T> {
    fn new(name: &str, mut run: impl FnMut() -> T + Send + 'static) -> Self {
        let (request, rx) = mpsc::sync_channel(1);
        let (tx, response) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while let Ok(id) = rx.recv() {
                    if tx.send((id, run())).is_err() {
                        break;
                    }
                }
            })
            .expect("could not start collector thread");
        Self { request, response }
    }
    fn take(&self, id: u64, until: Instant) -> Option<T> {
        loop {
            let (n, v) = self
                .response
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .ok()?;
            if n == id {
                return Some(v);
            }
        }
    }
}

mod sampler;
pub use sampler::{Control, Sampler};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn held_sessions_cannot_trigger_a_new_focus_event() {
        let mut h = History::default();
        let mut f = Frame::default();
        f.inference.sessions = Some(1);
        f.inference.age_ms = Some(0);
        f.system.cpu.temp_c = Some(91.);
        h.add(f.clone());
        assert_eq!(h.focus, Focus::Processor);
        f.system.cpu.temp_c = Some(65.);
        for t in [50, 100, 150] {
            f.elapsed_ms = t;
            f.inference.age_ms = Some(t);
            h.add(f.clone());
        }
        assert_eq!(h.focus, Focus::Processor);
        f.elapsed_ms = 500;
        f.inference.age_ms = Some(0);
        h.add(f);
        assert_eq!(h.focus, Focus::Inference);
        assert_eq!(h.events.back().unwrap().0, 500);
    }
    #[test]
    fn held_readings_do_not_count_toward_sustained_cpu_load() {
        let mut h = History::default();
        let mut f = Frame::default();
        f.system.cpu.usage_pct = Some(80.);
        h.add(f.clone());
        f.refresh = Refresh::Main;
        f.elapsed_ms = 300;
        h.add(f.clone());
        f.refresh = Refresh::Other;
        f.elapsed_ms = 500;
        h.add(f.clone());
        assert_eq!(h.focus, Focus::Overview);
        assert_eq!(h.latest_for(Refresh::Main).unwrap().elapsed_ms, 300);
        f.refresh = Refresh::Main;
        f.elapsed_ms = 600;
        h.add(f);
        assert_eq!(h.focus, Focus::Processor);
        assert_eq!(h.latest_for(Refresh::Other).unwrap().elapsed_ms, 500);
    }
    #[test]
    fn cached_smart_warning_changes_focus_and_expires() {
        let mut f = Frame::default();
        f.system.disks.push(system::Disk {
            smart_age_secs: Some(33),
            smart_critical_warnings: Some(vec!["degraded".into()]),
            ..Default::default()
        });
        assert_eq!(f.activity(), Focus::Storage);
        assert!(f.alerts()[0].contains("cached"));
        f.system.disks[0].smart_age_secs = Some(3601);
        assert!(f.alerts().is_empty());
        assert_eq!(f.activity(), Focus::Overview);
    }
    #[test]
    fn alerts_override_dwell_and_history_expires() {
        let mut h = History::default();
        let mut f = Frame::default();
        f.system.cpu.usage_pct = Some(80.);
        h.add(f.clone());
        h.add(f.clone());
        assert_eq!(h.focus, Focus::Overview);
        h.add(f.clone());
        assert_eq!(h.focus, Focus::Processor);
        f.system.memory.pressure_pct = Some(6.);
        f.elapsed_ms = 901000;
        h.add(f);
        assert_eq!(h.focus, Focus::Memory);
        assert_eq!(h.frames.len(), 1);
        assert!(h.events.back().unwrap().1.contains("stalls"));
    }
    #[test]
    fn stale_driver_results_are_discarded() {
        let worker = Worker::new("vitals-test", || 42);
        worker.request.send(1).unwrap();
        worker.request.send(2).unwrap();
        assert_eq!(
            worker.take(2, Instant::now() + Duration::from_secs(1)),
            Some(42)
        );
    }
}

#[cfg(test)]
mod device_selection {
    use super::*;
    #[test]
    fn auto_prefers_busy_secondary_and_fixed_never_substitutes() {
        let mut f = Frame::default();
        for (id, total, usage) in [("primary", 16384., 3.), ("secondary", 2048., 93.)] {
            f.gpus.push(Gpu {
                id: id.into(),
                vram_total_mib: Some(total),
                usage_pct: Some(usage),
                ..Default::default()
            });
        }
        assert_eq!(f.activity(), Focus::Graphics);
        assert_eq!(f.gpu("").unwrap().id, "secondary");
        assert_eq!(f.gpu("primary").unwrap().id, "primary");
        f.gpus.pop();
        assert!(f.gpu("secondary").is_none());
    }
}
