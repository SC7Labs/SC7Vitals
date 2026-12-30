//! Fast presets request both directions in one background sampling window.
//! Older drivers use the two separate native throughput queries.
use super::{unsigned, Device, Driver, Indexed, Status};
mod counters;
use std::{
    ffi::{c_char, CString},
    sync::{
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

type ByPci = unsafe extern "C" fn(*const c_char, *mut Device) -> Status;

#[derive(Clone, Copy, Default)]
pub(super) struct Traffic {
    pub rx: Option<f64>,
    pub tx: Option<f64>,
    pub age_ms: Option<u64>,
}

impl Traffic {
    fn cached(mut self, age: Duration, interval_ms: u64) -> Self {
        if age > Duration::from_millis(interval_ms.saturating_mul(3))
            || (self.rx.is_none() && self.tx.is_none())
        {
            return Self::default();
        }
        self.age_ms = Some(age.as_millis() as u64);
        self
    }
}

impl Driver {
    pub(super) fn traffic(&self, dev: Device) -> Traffic {
        // SAFETY: this module only passes a live handle from this driver.
        // The counter identifiers match NVML_PCIE_UTIL_RX_BYTES / TX_BYTES.
        let Ok(query) = (unsafe { self.lib.get::<Indexed>("nvmlDeviceGetPcieThroughput") }) else {
            return Traffic::default();
        };
        let read = |direction| {
            let mut value = 0;
            if unsafe { query(dev, direction, &mut value) } == 0 {
                unsigned(value).map(|v| v / 1024.)
            } else {
                None
            }
        };
        Traffic {
            rx: read(1),
            tx: read(0),
            age_ms: None,
        }
    }
}

pub(super) struct Reader {
    request: SyncSender<()>,
    latest: Arc<Mutex<Option<(Instant, Traffic)>>>,
}

impl Reader {
    pub(super) fn open(driver: Arc<Driver>, id: &str) -> Option<Self> {
        let bus = CString::new(id).ok()?;
        // SAFETY: NVML permits concurrent queries. The Arc keeps the library
        // initialized and loaded for the lifetime of the copied function.
        let lookup = unsafe {
            *driver
                .lib
                .get::<ByPci>("nvmlDeviceGetHandleByPciBusId_v2")
                .ok()?
        };
        let mut counters = None;
        Self::spawn(move || {
            // Resolve the slot each time, never share handles or use an index
            // that could have been reassigned between the two worker ticks.
            let mut dev = std::ptr::null_mut();
            if unsafe { lookup(bus.as_ptr(), &mut dev) } == 0 && !dev.is_null() {
                // Probe lazily on the worker. An unsupported counter, bad
                // timestamp or ambiguous wrap reverts to the native pair.
                let reader = counters.get_or_insert_with(|| counters::Pair::open(&driver, dev));
                if let Some(pair) = reader {
                    if let Some(rates) = pair.read(dev) {
                        return rates;
                    }
                    *reader = None;
                }
                driver.traffic(dev)
            } else {
                Traffic::default()
            }
        })
    }

    fn spawn(mut read: impl FnMut() -> Traffic + Send + 'static) -> Option<Self> {
        // One in-flight pair and at most one follow-up request per device.
        // No polling timer runs while the dashboard is paused or closed.
        let (request, jobs) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(None));
        let output = Arc::downgrade(&latest);
        thread::Builder::new()
            .name("nvml-pcie".into())
            .spawn(move || {
                while jobs.recv().is_ok() {
                    let Some(slot) = output.upgrade() else { break };
                    let started = Instant::now();
                    let pair = read();
                    // Never hold the result lock during a driver call.
                    let Ok(mut frame) = slot.lock() else { break };
                    *frame = Some((started, pair));
                }
            })
            .ok()?;
        Some(Self { request, latest })
    }

    #[cfg(test)]
    pub(super) fn sample(&self, interval_ms: u64) -> Traffic {
        self.sample_at(interval_ms, 0)
    }

    pub(super) fn sample_at(&self, interval_ms: u64, minimum_ms: u64) -> Traffic {
        let previous = self.latest.lock().ok().and_then(|slot| *slot);
        let due =
            previous.is_none_or(|(time, _)| time.elapsed() >= Duration::from_millis(minimum_ms));
        if due && self.request.try_send(()) == Err(mpsc::TrySendError::Disconnected(())) {
            return Traffic::default();
        }
        previous
            .map(|(started, pair)| pair.cached(started.elapsed(), interval_ms.max(minimum_ms)))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expires_the_whole_pair_and_preserves_unknown_directions() {
        for interval in [50, 100] {
            let pair = Traffic {
                rx: Some(0.),
                ..Default::default()
            };
            let limit = Duration::from_millis(3 * interval);
            let valid = pair.cached(limit, interval);
            assert_eq!(valid.rx, Some(0.));
            assert_eq!(valid.tx, None);
            assert_eq!(valid.age_ms, Some(3 * interval));
            let expired = pair.cached(limit + Duration::from_nanos(1), interval);
            assert_eq!(expired.rx, None);
            assert_eq!(expired.age_ms, None);
            assert_eq!(Traffic::default().cached(limit, interval).age_ms, None);
        }
    }

    #[test]
    fn blocked_reader_is_bounded_and_a_failure_replaces_the_last_pair() {
        let (ready, waiting) = mpsc::channel();
        let (send, values) = mpsc::channel();
        let reader = Reader::spawn(move || {
            ready.send(()).unwrap();
            values.recv().unwrap()
        })
        .unwrap();
        let started = || waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(reader.sample(100).rx, None);
        started();
        for _ in 0..100 {
            assert_eq!(reader.sample(100).rx, None);
        }
        send.send(Traffic {
            rx: Some(3.),
            ..Default::default()
        })
        .unwrap();
        started();
        assert_eq!(reader.latest.lock().unwrap().unwrap().1.rx, Some(3.));
        assert!(reader.request.try_send(()).is_ok());
        send.send(Traffic::default()).unwrap();
        started();
        assert_eq!(reader.sample(100).rx, None);
        drop(reader);
        send.send(Traffic::default()).unwrap();
        assert!(matches!(
            waiting.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }
}
