//! Optional UDisks NVMe cache reader. Device I/O stays under UDisks' control.
use super::Disk;
use gtk::{
    gio::{DBusCallFlags, DBusConnection, DBusConnectionFlags},
    glib::{self, variant::ToVariant, Variant, VariantDict, VariantTy},
};
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SERVICE: &str = "org.freedesktop.UDisks2";
const CONTROLLER: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const REFRESH: Duration = Duration::from_secs(60);
const MAX_AGE_SECS: u64 = 3600;
const BUDGET: Duration = Duration::from_millis(900);

// Keep only Linux namespace names and disk sequence numbers. No UDisks object
// paths, identifiers, full property dictionaries or driver errors leave the worker.
type Namespaces = BTreeMap<String, u64>;
type Reports = BTreeMap<String, (u64, Report)>;

#[derive(Default)]
struct Report {
    updated: u64,
    warnings: Option<Vec<String>>,
    hours: Option<u64>,
    temp_c: Option<f64>,
    used: Option<u8>,
    spare: Option<u8>,
    errors: Option<u64>,
    shutdowns: Option<u64>,
}

impl Report {
    fn apply(&self, disk: &mut Disk, now: u64) {
        let Some(age) = now.checked_sub(self.updated) else {
            return;
        };
        disk.smart_age_secs = Some(age);
        if age > MAX_AGE_SECS {
            return;
        }
        disk.smart_critical_warnings.clone_from(&self.warnings);
        disk.smart_power_on_hours = self.hours;
        disk.smart_temp_c = self.temp_c;
        disk.smart_percent_used = self.used;
        disk.smart_avail_spare = self.spare;
        disk.smart_media_errors = self.errors;
        disk.smart_unsafe_shutdowns = self.shutdowns;
    }
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn read_report(
    now: u64,
    mut property: impl FnMut(&str) -> Option<Variant>,
    attributes: impl FnOnce() -> Option<VariantDict>,
) -> Option<Report> {
    let updated = property("SmartUpdated")?.get::<u64>().filter(|&v| v != 0)?;
    let mut report = Report {
        updated,
        ..Report::default()
    };
    if now.checked_sub(updated)? > MAX_AGE_SECS {
        return Some(report); // Show only the age of old snapshots.
    }
    report.warnings = property("SmartCriticalWarning")
        .filter(|v| v.is_type(VariantTy::STRING_ARRAY) && v.size() <= 1024)
        .and_then(|v| v.get::<Vec<String>>())
        .map(|mut warnings| {
            for warning in &mut warnings {
                if !matches!(
                    warning.as_str(),
                    "spare"
                        | "temperature"
                        | "degraded"
                        | "readonly"
                        | "volatile_mem"
                        | "pmr_readonly"
                ) {
                    *warning = "other".into();
                }
            }
            warnings
        });
    report.hours = property("SmartPowerOnHours")
        .and_then(|v| v.get::<u64>())
        .filter(|&n| n > 0);
    report.temp_c = property("SmartTemperature")
        .and_then(|v| v.get::<u16>())
        .filter(|&k| k > 0)
        .map(|k| (f64::from(k) * 100. - 27315.) / 100.);
    if let Some(attrs) = attributes() {
        report.used = attrs.lookup("percent_used").ok().flatten();
        report.spare = attrs
            .lookup("avail_spare")
            .ok()
            .flatten()
            .filter(|&v| v <= 100);
        report.errors = attrs.lookup("media_errors").ok().flatten();
        report.shutdowns = attrs.lookup("unsafe_shutdowns").ok().flatten();
    }
    // Do not combine different UDisks updates into a single observation.
    (property("SmartUpdated")?.get::<u64>()? == updated).then_some(report)
}

struct Bus {
    connection: DBusConnection,
    deadline: Instant,
}

impl Bus {
    fn open() -> Option<Self> {
        // A private connection to the local Unix socket cannot be redirected
        // to a network transport. GDBus tracing would log opaque drive paths.
        if std::env::var_os("G_DBUS_DEBUG").is_some() {
            return None;
        }
        let deadline = Instant::now() + BUDGET;
        let connect = DBusConnection::for_address_future(
            "unix:path=/run/dbus/system_bus_socket",
            DBusConnectionFlags::AUTHENTICATION_CLIENT
                | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
        );
        let connection = glib::MainContext::new()
            .block_on(glib::future_with_timeout(
                Duration::from_millis(200),
                connect,
            ))
            .ok()?
            .ok()?;
        Some(Self {
            connection,
            deadline,
        })
    }

    fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        params: Variant,
        signature: &str,
    ) -> Option<Variant> {
        let ms = self
            .deadline
            .checked_duration_since(Instant::now())?
            .as_millis()
            .clamp(1, 100);
        self.connection
            .call_sync(
                Some(SERVICE),
                path,
                interface,
                method,
                Some(&params),
                Some(VariantTy::new(signature).ok()?),
                DBusCallFlags::NO_AUTO_START,
                ms as i32,
                None::<&gtk::gio::Cancellable>,
            )
            .ok()
    }

    fn property(&self, path: &str, interface: &str, key: &str) -> Option<Variant> {
        self.call(
            path,
            "org.freedesktop.DBus.Properties",
            "Get",
            (interface, key).to_variant(),
            "(v)",
        )?
        .get::<(Variant,)>()
        .map(|(v,)| v)
    }

    fn report(&self, name: &str) -> Option<Report> {
        if !name.starts_with("nvme") || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let block = format!("/org/freedesktop/UDisks2/block_devices/{name}");
        let drive = self.property(&block, "org.freedesktop.UDisks2.Block", "Drive")?;
        if !drive.is_type(VariantTy::OBJECT_PATH) {
            return None;
        }
        // Treat the returned path solely as a transient D-Bus routing token.
        let path = drive.str()?;
        if !path.starts_with("/org/freedesktop/UDisks2/drives/") {
            return None;
        }
        read_report(
            epoch_secs(),
            |key| self.property(path, CONTROLLER, key),
            || {
                let options = VariantDict::new(None);
                options.insert("auth.no_user_interaction", true);
                self.call(
                    path,
                    CONTROLLER,
                    "SmartGetAttributes",
                    (options,).to_variant(),
                    "(a{sv})",
                )?
                .get::<(VariantDict,)>()
                .map(|(d,)| d)
            },
        )
    }
}

fn fetch(namespaces: Namespaces) -> Reports {
    let mut reports = Reports::new();
    if let Some(bus) = Bus::open() {
        for (name, seq) in namespaces {
            if Instant::now() >= bus.deadline {
                break;
            }
            if let Some(snapshot) = bus.report(&name) {
                reports.insert(name, (seq, snapshot));
            }
        }
    }
    reports
}

#[derive(Default)]
pub(super) struct Cache {
    pending: Option<Receiver<Reports>>,
    started: Option<Instant>,
    reports: Reports,
}

impl Cache {
    pub(super) fn update(&mut self, namespaces: &Namespaces, disks: &mut [Disk]) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.reports = result;
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.reports.clear();
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        // A reattached device may reuse a kernel name but has a new diskseq.
        self.reports
            .retain(|name, (seq, _)| namespaces.get(name) == Some(seq));
        if namespaces.is_empty() {
            return;
        }
        let now = epoch_secs();
        for disk in disks {
            if let Some((_, report)) = self.reports.get(&disk.name) {
                report.apply(disk, now);
            }
        }
        if self.pending.is_some() || self.started.is_some_and(|t| t.elapsed() < REFRESH) {
            return;
        }
        self.started = Some(Instant::now());
        let keys = namespaces.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        if thread::Builder::new()
            .name("nvme-cache".into())
            .spawn(move || {
                let _ = tx.send(fetch(keys));
            })
            .is_ok()
        {
            self.pending = Some(rx);
        } else {
            self.reports.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_are_typed_and_warnings_are_allowlisted() {
        let report = read_report(
            303,
            |key| {
                Some(match key {
                    "SmartUpdated" => 300u64.to_variant(),
                    "SmartCriticalWarning" => vec!["degraded", "new-condition"].to_variant(),
                    "SmartTemperature" => 316u16.to_variant(),
                    "SmartPowerOnHours" => 300u64.to_variant(),
                    _ => panic!("Unexpected property"),
                })
            },
            || {
                let attributes = VariantDict::new(None);
                attributes.insert("percent_used", 105u8);
                attributes.insert("avail_spare", 100u8);
                attributes.insert("unsafe_shutdowns", 17u64);
                attributes.insert("media_errors", 0u64);
                Some(attributes)
            },
        )
        .unwrap();
        let mut disk = Disk {
            temp_c: Some(44.),
            ..Disk::default()
        };
        report.apply(&mut disk, 309);
        assert_eq!(disk.smart_age_secs, Some(9));
        assert_eq!(disk.smart_percent_used, Some(105));
        assert_eq!(disk.smart_avail_spare, Some(100));
        assert_eq!(disk.smart_media_errors, Some(0));
        assert_eq!(disk.smart_unsafe_shutdowns, Some(17));
        assert_eq!(disk.smart_power_on_hours, Some(300));
        assert_eq!(disk.smart_temp_c, Some(42.85));
        assert_eq!(disk.temp_c, Some(44.));
        assert_eq!(disk.smart_critical_warnings.unwrap(), ["degraded", "other"]);
        let mut expired = Disk::default();
        report.apply(&mut expired, 3901);
        assert_eq!(expired.smart_age_secs, Some(3601));
        assert!(expired.smart_critical_warnings.is_none() && expired.smart_media_errors.is_none());
    }

    #[test]
    fn invalid_dates_skip_attributes_and_mixed_snapshots_are_discarded() {
        for updated in [None, Some(0u64), Some(5001), Some(1)] {
            let report = read_report(
                5000,
                |key| {
                    assert_eq!(key, "SmartUpdated");
                    updated.map(|t| t.to_variant())
                },
                || panic!("Unexpected attribute lookup"),
            );
            assert_eq!(report.is_some(), updated == Some(1));
        }
        let mut updated = 5u64;
        assert!(read_report(
            10,
            |key| {
                if key != "SmartUpdated" {
                    return None;
                }
                updated += 1;
                Some(updated.to_variant())
            },
            || None
        )
        .is_none());
    }

    #[test]
    fn zero_sentinels_and_unavailable_attributes_remain_unknown() {
        let snapshot = read_report(
            100,
            |key| {
                Some(match key {
                    "SmartUpdated" => 95u64.to_variant(),
                    "SmartCriticalWarning" => Vec::<String>::new().to_variant(),
                    "SmartTemperature" => 0u16.to_variant(),
                    "SmartPowerOnHours" => 0u64.to_variant(),
                    _ => unreachable!(),
                })
            },
            || {
                let attrs = VariantDict::new(None);
                attrs.insert("avail_spare", 101u8);
                attrs.insert("media_errors", 10u16);
                Some(attrs)
            },
        )
        .unwrap();
        assert_eq!(snapshot.warnings, Some(vec![]));
        assert!(snapshot.hours.is_none() && snapshot.temp_c.is_none());
        assert!(snapshot.spare.is_none() && snapshot.errors.is_none() && snapshot.used.is_none());
    }

    #[test]
    fn cache_does_not_block_or_reuse_a_replaced_drive() {
        let namespaces = Namespaces::from([("nvme0n1".into(), 33)]);
        let (tx, rx) = mpsc::sync_channel(1);
        let mut cache = Cache {
            pending: Some(rx),
            started: Some(Instant::now()),
            ..Cache::default()
        };
        let mut disks = [Disk {
            name: "nvme0n1".into(),
            ..Disk::default()
        }];
        // Nothing has been sent. A blocking receive would deadlock here.
        cache.update(&namespaces, &mut disks);
        assert!(cache.pending.is_some());
        assert_eq!(disks[0].smart_age_secs, None);
        tx.send(Reports::from([(
            "nvme0n1".into(),
            (
                32,
                Report {
                    updated: epoch_secs(),
                    ..Report::default()
                },
            ),
        )]))
        .unwrap();
        cache.update(&namespaces, &mut disks);
        assert!(cache.reports.is_empty() && cache.pending.is_none());
        assert_eq!(disks[0].smart_age_secs, None);
    }

    #[test]
    #[ignore = "Requires two NVMe namespaces and a running UDisks service with recent cached SMART data"]
    fn live_controller_cache() {
        let mut sampler = crate::system::Collector::default();
        let cold = sampler.sample();
        assert!(cold.disks.iter().all(|d| d.smart_age_secs.is_none()));
        // Mirror the normal sampling interval, with time for the asynchronous lookup.
        thread::sleep(Duration::from_secs(1));
        let next = sampler.sample();
        for name in ["nvme0n1", "nvme1n1"] {
            let drive = next
                .disks
                .iter()
                .find(|d| d.name == name)
                .expect("reference NVMe namespace");
            println!("{name} age_s {:?} warnings {:?} hours {:?} temp_c {:?} used_pct {:?} spare_pct {:?} media_errors {:?} unsafe_shutdowns {:?}",
                drive.smart_age_secs, drive.smart_critical_warnings.as_ref().map(Vec::len),
                drive.smart_power_on_hours,drive.smart_temp_c, drive.smart_percent_used, drive.smart_avail_spare,
                drive.smart_media_errors, drive.smart_unsafe_shutdowns);
            assert!(drive.smart_age_secs.is_some_and(|age| age <= MAX_AGE_SECS));
            assert!(
                drive.smart_critical_warnings.is_some() && drive.smart_power_on_hours.is_some()
            );
            assert!(drive.smart_temp_c.is_some() && drive.smart_percent_used.is_some());
            assert!(drive.smart_avail_spare.is_some_and(|v| v <= 100));
            assert!(drive.smart_media_errors.is_some() && drive.smart_unsafe_shutdowns.is_some());
        }
    }
}
