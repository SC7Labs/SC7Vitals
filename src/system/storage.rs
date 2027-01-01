use super::{number, paths, process, read, temp, Disk, IoTask, Process, Volume};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn volume(name: &str, path: &CStr) -> Option<Volume> {
    let mut out = std::mem::MaybeUninit::uninit();
    // SAFETY: a NUL-terminated path and storage for one statvfs record.
    if unsafe { libc::statvfs(path.as_ptr(), out.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the successful call initialized the complete structure.
    let stat = unsafe { out.assume_init() };
    #[allow(clippy::unnecessary_cast)] // counters are platform dependent
    let bytes = |blocks: libc::fsblkcnt_t| (blocks as u64).checked_mul(stat.f_frsize as u64);
    Some(Volume {
        name: name.to_owned(),
        total_bytes: bytes(stat.f_blocks)?,
        used_bytes: bytes(stat.f_blocks.checked_sub(stat.f_bfree)?)?,
        available_bytes: bytes(stat.f_bavail)?,
    })
}

pub(super) fn volumes() -> Vec<Volume> {
    let mut data = Vec::new();
    data.extend(volume("root", c"/"));
    if let (Ok(root), Ok(home)) = (fs::metadata("/"), fs::metadata("/home")) {
        if root.dev() != home.dev() {
            data.extend(volume("home", c"/home"));
        }
    }
    data
}

/// A mount point as procfs writes it, with blanks and backslashes in octal.
fn mount_point(text: &str) -> Option<CString> {
    let mut path = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let octal = (byte == b'\\')
            .then(|| std::str::from_utf8(tail.get(..3)?).ok())
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        path.push(octal.unwrap_or(byte));
        rest = if octal.is_some() { &tail[3..] } else { tail };
    }
    CString::new(path).ok()
}

/// A partition belongs to its disk, an encrypted or logical volume to the devices below it.
fn disks_below(device: &Path, disks: &mut BTreeSet<String>) {
    let Ok(device) = fs::canonicalize(device) else {
        return;
    };
    let lower: Vec<_> = paths(device.join("slaves")).collect();
    if !lower.is_empty() {
        lower.iter().for_each(|path| disks_below(path, disks));
        return;
    }
    let disk = if device.join("partition").exists() {
        device.parent()
    } else {
        Some(device.as_path())
    };
    disks.extend(disk.and_then(|path| Some(path.file_name()?.to_str()?.to_owned())));
}

/// Used and total bytes of the mounted filesystems by drive. A filesystem counts once, however
/// often it is mounted. One that spans several drives belongs to none of them.
fn usage(
    sys: &Path,
    mounts: &str,
    measure: impl Fn(&CStr) -> Option<Volume>,
) -> BTreeMap<String, (u64, u64)> {
    let mut usage = BTreeMap::new();
    let (mut targets, mut counted) = (HashSet::new(), HashSet::new());
    // The newest mount on a directory hides the earlier ones.
    for line in mounts.lines().rev() {
        let fields: Vec<_> = line.split(' ').collect();
        let source = fields.iter().skip(6).skip_while(|f| **f != "-").nth(2);
        let (Some(number), Some(target), Some(source)) = (fields.get(2), fields.get(4), source)
        else {
            continue;
        };
        if !targets.insert(*target) {
            continue;
        }
        let block = |id: &str| fs::canonicalize(sys.join("dev/block").join(id)).ok();
        // Btrfs and FUSE mounts have a number of their own. Their source names the device.
        let Some(device) = block(number).or_else(|| {
            let id = source
                .starts_with("/dev/")
                .then(|| fs::metadata(source).ok())??
                .rdev();
            block(&format!("{}:{}", libc::major(id), libc::minor(id)))
        }) else {
            continue;
        };
        if counted.contains(&device) {
            continue;
        }
        let Some(volume) = mount_point(target).and_then(|path| measure(&path)) else {
            continue;
        };
        let mut disks = BTreeSet::new();
        disks_below(&device, &mut disks);
        counted.insert(device);
        if let (Some(disk), None) = (disks.pop_first(), disks.pop_first()) {
            let (used, total) = usage.entry(disk).or_insert((0, 0));
            *used += volume.used_bytes;
            *total += volume.total_bytes;
        }
    }
    usage
}

#[derive(Clone, Copy)]
struct Counters {
    reads: u64,
    read_sectors: u64,
    read_ms: u64,
    writes: u64,
    write_sectors: u64,
    write_ms: u64,
    inflight: u64,
    busy_ms: u64,
}

impl Counters {
    fn parse(stat: &str) -> Option<Self> {
        let mut cols = stat.split_whitespace();
        let mut next = || cols.next()?.parse::<u64>().ok();
        let reads = next()?;
        next()?; // merged reads
        let read_sectors = next()?;
        let read_ms = next()?;
        let writes = next()?;
        next()?; // merged writes
        Some(Self {
            reads,
            read_sectors,
            read_ms,
            writes,
            write_sectors: next()?,
            write_ms: next()?,
            inflight: next()?,
            busy_ms: next()?,
        })
    }

    fn rates(&self, old: &Self, dt: f64, out: &mut Disk) {
        if dt <= 0.0 {
            return;
        }
        let delta = |new: u64, old| new.checked_sub(old).map(|d| d as f64);
        out.read_bps = delta(self.read_sectors, old.read_sectors).map(|n| n * 512.0 / dt);
        out.write_bps = delta(self.write_sectors, old.write_sectors).map(|n| n * 512.0 / dt);
        out.busy_pct = delta(self.busy_ms, old.busy_ms).map(|ms| (ms / dt / 10.0).min(100.0));
        let ops = delta(self.reads, old.reads).zip(delta(self.writes, old.writes));
        let elapsed = delta(self.read_ms, old.read_ms).zip(delta(self.write_ms, old.write_ms));
        if let (Some((r, w)), Some((r_ms, w_ms))) = (ops, elapsed) {
            out.latency_ms = (r + w > 0.0).then_some((r_ms + w_ms) / (r + w));
        }
    }
}

struct NvmeMetadata {
    seq: Option<u64>,
    discovered: Instant,
    sensor: Option<PathBuf>,
}

fn nvme_sensor(device: &Path) -> Option<PathBuf> {
    paths(device)
        .filter(|p| {
            p.file_name()
                .is_some_and(|name| name.as_encoded_bytes().starts_with(b"hwmon"))
        })
        .find(|hwmon| {
            read(hwmon.join("name")).as_deref() == Some("nvme")
                && read(hwmon.join("temp1_label")).as_deref() == Some("Composite")
        })
}

pub(super) enum Cadence {
    Interactive(Duration),
    Snapshot,
}

// A timer fired a few milliseconds early should not lose a whole update.
// Keep the deadline anchored to avoid increasing the long-term scan rate.
const JITTER: Duration = Duration::from_millis(25);
/// Free space changes slowly and mounts are rare.
const USAGE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Sampler {
    devices: BTreeMap<(String, Option<u64>), Counters>,
    nvme: HashMap<String, NvmeMetadata>,
    smart: super::smart::Cache,
    usage: BTreeMap<String, (u64, u64)>,
    usage_time: Option<Instant>,
    // Distinguish recycled PIDs via the procfs file inode, without reading commands.
    tasks: HashMap<(u32, u64), (u64, u64)>,
    time: Option<Instant>,
    pub(super) task_time: Option<Instant>,
    next_scan: Option<(Duration, Instant)>,
    pub(super) task_interval_ms: Option<u64>,
    ranked: Vec<IoTask>,
    process_ticks: process::Ticks,
    pub(super) processes: Vec<Process>,
}

impl Sampler {
    fn nvme_health(&mut self, device: &Path, seq: Option<u64>, disk: &mut Disk) {
        // Cache identity and sensor location only. A diskseq change invalidates
        // the location immediately even if the kernel reuses a namespace name.
        if self.nvme.get(&disk.name).is_none_or(|previous| {
            seq.is_none()
                || previous.seq != seq
                || previous.discovered.elapsed() >= Duration::from_secs(10)
        }) {
            self.nvme.insert(
                disk.name.clone(),
                NvmeMetadata {
                    seq,
                    discovered: Instant::now(),
                    sensor: nvme_sensor(device),
                },
            );
        }
        let state = read(device.join("state"));
        if let Some(hwmon) = &self.nvme[&disk.name].sensor {
            disk.temp_c = temp(hwmon.join("temp1_input"));
            disk.temp_alarm = match number::<u8>(hwmon.join("temp1_alarm")) {
                Some(1) => Some(true),
                Some(0) => Some(false),
                _ => None,
            };
        }
        disk.health = match disk.temp_alarm {
            Some(true) => Some("Thermal alarm".into()),
            Some(false) if state.as_deref() == Some("live") => {
                Some("Live · no thermal alarm".into())
            }
            _ => state,
        };
    }

    pub(super) fn task_age_ms(&self) -> Option<u64> {
        self.task_time.map(|t| t.elapsed().as_millis() as u64)
    }
    fn scan_due(&mut self, now: Instant, cadence: Cadence) -> bool {
        match cadence {
            Cadence::Interactive(interval) => {
                let due = self
                    .next_scan
                    .filter(|&(period, _)| period == interval)
                    .map(|(_, due)| due)
                    .unwrap_or(now);
                let jitter = JITTER.min(interval / 4);
                if now + jitter < due {
                    return false;
                }
                // Reset the schedule after a late dispatch instead of catching up.
                let scheduled = if now > due + jitter { now } else { due };
                self.next_scan = Some((interval, scheduled + interval));
            }
            Cadence::Snapshot => {
                if self.task_interval_ms.is_some()
                    && self
                        .task_time
                        .is_some_and(|last| now.duration_since(last) < Duration::from_millis(2900))
                {
                    return false;
                }
                self.next_scan = None;
            }
        }
        true
    }

    pub(super) fn sample(
        &mut self,
        cadence: Cadence,
        blocks: &[PathBuf],
    ) -> (Vec<Disk>, Vec<IoTask>) {
        let now = Instant::now();
        let dt = self
            .time
            .replace(now)
            .map(|prev| now.duration_since(prev).as_secs_f64());
        if self
            .usage_time
            .is_none_or(|last| now.duration_since(last) >= USAGE_INTERVAL)
        {
            let mounts = fs::read("/proc/self/mountinfo").unwrap_or_default();
            let mounts = String::from_utf8_lossy(&mounts);
            self.usage = usage(Path::new("/sys"), &mounts, |path| volume("", path));
            self.usage_time = Some(now);
        }
        let mut disks = Vec::new();
        let mut namespaces = BTreeMap::new();
        let mut next = BTreeMap::new();
        // Whole disks with a backing device only. Partitions and dm layers
        // duplicate their physical devices' traffic.
        for path in blocks {
            let device = path.join("device");
            if !device.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
                continue;
            };
            let capacity = number::<u64>(path.join("size")).and_then(|n| n.checked_mul(512));
            // Larger than its drive means that other drives hold a part of it.
            let (used, total) = self
                .usage
                .get(name)
                .copied()
                .filter(|&(_, total)| capacity.is_none_or(|size| total <= size))
                .unzip();
            let mut disk = Disk {
                name: name.to_owned(),
                capacity_bytes: capacity,
                fs_used_bytes: used,
                fs_total_bytes: total,
                ..Disk::default()
            };
            let seq = number(path.join("diskseq"));
            if let Some(c) = read(path.join("stat")).as_deref().and_then(Counters::parse) {
                let key = (disk.name.clone(), seq);
                disk.inflight = Some(c.inflight);
                if let (Some(old), Some(dt)) = (self.devices.get(&key), dt) {
                    c.rates(old, dt, &mut disk);
                }
                next.insert(key, c);
            }
            if name.starts_with("nvme") {
                self.nvme_health(&device, seq, &mut disk);
                if let Some(id) = seq {
                    namespaces.insert(disk.name.clone(), id);
                }
            }
            disks.push(disk);
        }
        self.devices = next;
        self.nvme.retain(|name, _| namespaces.contains_key(name));
        self.smart.update(&namespaces, &mut disks);
        disks.sort_by(|a, b| a.name.cmp(&b.name));
        let now = Instant::now();
        if !self.scan_due(now, cadence) {
            return (disks, self.ranked.clone());
        }
        let dt = self
            .task_time
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f64());
        self.task_interval_ms = dt.map(|s| (s * 1000.).round() as u64);
        let mut tasks = Vec::new();
        let mut active = HashMap::with_capacity(self.tasks.len());
        let mut processes = process::Scan::new(&self.process_ticks, dt);
        let mut buffer = [0u8; 4096];
        // SAFETY: getuid has no arguments or pointer preconditions.
        let uid = unsafe { libc::getuid() };
        for p in paths("/proc") {
            let Some(pid) = p.file_name().and_then(|s| s.to_str()?.parse::<u32>().ok()) else {
                continue;
            };
            // CPU and RSS use all readable process stat files. I/O stays
            // restricted to the current user's counters.
            processes.observe(&p, pid, &mut buffer);
            let Some((ino, (r, w))) = task_bytes(&p, uid, &mut buffer) else {
                continue;
            };
            let key = (pid, ino);
            if let (Some((old_r, old_w)), Some(dt)) =
                (self.tasks.get(&key), dt.filter(|&v| v > 0.0))
            {
                if let (Some(dr), Some(dw)) = (r.checked_sub(*old_r), w.checked_sub(*old_w)) {
                    if dr > 0 || dw > 0 {
                        tasks.push(IoTask {
                            pid,
                            read_bps: dr as f64 / dt,
                            write_bps: dw as f64 / dt,
                        });
                    }
                }
            }
            active.insert(key, (r, w));
        }
        self.tasks = active;
        (self.process_ticks, self.processes) = processes.finish();
        tasks.sort_by(|a, b| (b.read_bps + b.write_bps).total_cmp(&(a.read_bps + a.write_bps)));
        tasks.truncate(5);
        self.ranked.clone_from(&tasks);
        (disks, tasks)
    }
}

fn task_bytes(proc_dir: &Path, uid: u32, buffer: &mut [u8]) -> Option<(u64, (u64, u64))> {
    let file = fs::File::open(proc_dir.join("io")).ok()?;
    let meta = file.metadata().ok()?;
    if meta.uid() != uid {
        return None;
    }
    let data = std::str::from_utf8(process::record(file, buffer)?).ok()?;
    let value = |key| {
        data.lines()
            .find_map(|l| l.strip_prefix(key))?
            .trim()
            .parse::<u64>()
            .ok()
    };
    Some((meta.ino(), (value("read_bytes:")?, value("write_bytes:")?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_scans_tolerate_jitter_without_bursts() {
        let start = Instant::now();
        let mut sampler = Sampler::default();
        for (ms, due) in [
            (0, true),
            (200, false),
            (492, true),
            (960, false),
            (1001, true),
            (2888, true),
            (3000, false),
            (3389, true),
        ] {
            let time = start + Duration::from_millis(ms);
            assert_eq!(
                sampler.scan_due(time, Cadence::Interactive(Duration::from_millis(500))),
                due
            );
            if due {
                sampler.task_time = Some(time);
            }
        }
    }

    #[test]
    fn task_period_changes_do_not_inherit_a_slow_deadline() {
        let start = Instant::now();
        let mut sampler = Sampler::default();
        for (ms, period, due) in [
            (0, 500, true),
            (100, 100, true),
            (200, 100, true),
            (250, 50, true),
            (300, 50, true),
            (350, 50, true),
            (360, 50, false),
            (400, 50, true),
            (450, 500, true),
            (550, 500, false),
            (950, 500, true),
        ] {
            let now = start + Duration::from_millis(ms);
            assert_eq!(
                sampler.scan_due(now, Cadence::Interactive(Duration::from_millis(period))),
                due
            );
            if due {
                sampler.task_time = Some(now);
            }
        }
    }

    #[test]
    fn snapshots_keep_the_initial_pair_and_slower_rankings() {
        let start = Instant::now();
        let mut sampler = Sampler::default();
        for (sec, due) in [(0, true), (1, true), (2, false), (3, false), (4, true)] {
            let now = start + Duration::from_secs(sec);
            assert_eq!(sampler.scan_due(now, Cadence::Snapshot), due);
            if due {
                sampler.task_interval_ms = sampler
                    .task_time
                    .replace(now)
                    .map(|t| now.duration_since(t).as_millis() as u64);
            }
        }
        assert_eq!(sampler.task_interval_ms, Some(3000));
    }

    #[test]
    fn task_bytes_uses_storage_counters_and_checks_ownership() {
        let root = std::env::temp_dir().join(format!("sc7vitals-task-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let io = root.join("io");
        fs::write(&io,"rchar: 41000\nwchar: 10000\nread_bytes: 1024\nwrite_bytes: 2048\ncancelled_write_bytes: 128\n").unwrap();
        let meta = fs::metadata(&io).unwrap();
        let mut buffer = [0u8; 4096];
        assert_eq!(
            task_bytes(&root, meta.uid(), &mut buffer),
            Some((meta.ino(), (1024, 2048)))
        );
        assert_eq!(task_bytes(&root, meta.uid() ^ 1, &mut buffer), None);
        fs::write(&io, "read_bytes: 42\nwrite_bytes: 3").unwrap();
        assert_eq!(task_bytes(&root, meta.uid(), &mut buffer), None);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(task_bytes(&root, meta.uid(), &mut buffer), None);
    }

    #[test]
    fn nvme_alarm_does_not_imply_other_smart_fields() {
        let root = std::env::temp_dir().join(format!("sc7vitals-nvme-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("state"), "live").unwrap();
        let hwmon = root.join("hwmon28");
        fs::create_dir(&hwmon).unwrap();
        fs::write(hwmon.join("name"), "nvme").unwrap();
        fs::write(hwmon.join("temp1_label"), "Composite").unwrap();
        fs::write(hwmon.join("temp1_input"), "80850").unwrap();
        fs::write(hwmon.join("temp1_alarm"), "1").unwrap();
        let mut disk = Disk::default();
        let mut sampler = Sampler::default();
        sampler.nvme_health(&root, Some(1), &mut disk);
        assert_eq!(disk.temp_c, Some(80.85));
        assert_eq!(disk.temp_alarm, Some(true));
        assert_eq!(disk.health.as_deref(), Some("Thermal alarm"));
        fs::write(hwmon.join("temp1_input"), "40850").unwrap();
        fs::write(hwmon.join("temp1_alarm"), "0").unwrap();
        sampler.nvme_health(&root, Some(1), &mut disk);
        assert_eq!(disk.temp_c, Some(40.85));
        assert_eq!(disk.temp_alarm, Some(false));
        fs::rename(&hwmon, root.join("hwmon42")).unwrap();
        let mut replacement = Disk::default();
        sampler.nvme_health(&root, Some(2), &mut replacement);
        assert_eq!(replacement.temp_c, Some(40.85));
        fs::remove_dir_all(&root).unwrap();
        let mut unplugged = Disk::default();
        sampler.nvme_health(&root, Some(2), &mut unplugged);
        assert!(unplugged.health.is_none() && unplugged.temp_alarm.is_none());
    }

    #[test]
    fn each_filesystem_counts_once_for_the_drive_below_it() {
        use std::os::unix::fs::symlink;
        let sys = std::env::temp_dir().join(format!("sc7vitals-usage-{}", std::process::id()));
        let blocks = sys.join("dev/block");
        fs::create_dir_all(&blocks).unwrap();
        // EFI, LUKS with LVM and a second LUKS volume, one RAID over two drives, a loop device.
        for (number, device, below) in [
            ("259:0", "nvme0n1", &[][..]),
            ("259:1", "nvme0n1/nvme0n1p1", &[]),
            ("259:3", "nvme0n1/nvme0n1p3", &[]),
            ("8:0", "sda", &[]),
            ("8:1", "sda/sda1", &[]),
            ("8:2", "sda/sda2", &[]),
            ("8:16", "sdb", &[]),
            ("253:0", "dm-0", &["nvme0n1/nvme0n1p3"]),
            ("253:1", "dm-1", &["dm-0"]),
            ("253:2", "dm-2", &["sda/sda1"]),
            ("9:0", "md0", &["sda/sda2", "sdb"]),
            ("7:0", "loop0", &[]),
        ] {
            let path = sys.join("devices").join(device);
            fs::create_dir_all(path.join("slaves")).unwrap();
            if device.contains('/') {
                fs::write(path.join("partition"), "1").unwrap();
            }
            for lower in below {
                let name = Path::new(lower).file_name().unwrap();
                symlink(
                    sys.join("devices").join(lower),
                    path.join("slaves").join(name),
                )
                .unwrap();
            }
            symlink(&path, blocks.join(number)).unwrap();
        }
        let mounts = "\
21 1 253:1 / / rw,relatime shared:1 - ext4 /dev/mapper/data-root rw
22 21 259:1 / /boot/efi rw - vfat /dev/nvme0n1p1 rw
23 21 253:2 / /old rw - ext4 /dev/mapper/hidden rw
24 21 253:2 / /My\\040files rw - ext4 /dev/mapper/home rw
25 21 253:1 /srv /srv rw master:2 shared:9 - ext4 /dev/mapper/data-root rw
26 21 9:0 / /raid rw - ext4 /dev/md0 rw
27 21 7:0 / /snap/a ro - squashfs /dev/loop0 ro
28 21 0:50 / /run rw - tmpfs tmpfs rw
29 21 0:61 / /net rw - nfs4 server:/export rw
30 21 0:50 / /old rw - tmpfs tmpfs rw
broken line";
        let asked = std::cell::RefCell::new(Vec::new());
        let found = usage(&sys, mounts, |path| {
            let path = path.to_str().unwrap();
            asked.borrow_mut().push(path.to_owned());
            let (used_bytes, total_bytes) = match path {
                "/" | "/srv" => (600, 900),
                "/boot/efi" => (1, 4),
                "/My files" => (200, 930),
                "/raid" => (70, 80),
                _ => (5, 5),
            };
            Some(Volume {
                used_bytes,
                total_bytes,
                ..Volume::default()
            })
        });
        fs::remove_dir_all(&sys).unwrap();
        assert_eq!(found.get("nvme0n1"), Some(&(601, 904)));
        assert_eq!(found.get("sda"), Some(&(200, 930)));
        assert_eq!(found.get("sdb"), None);
        // Neither a hidden mount nor one without a block device is asked for its size.
        assert!(!asked.borrow().iter().any(|p| p == "/old" || p == "/net"));
    }

    #[test]
    fn disk_units_and_read_write_weighted_wait() {
        let prev = Counters::parse("20 0 256 40 20 0 256 40 0 800 0").unwrap();
        let current = Counters::parse("30 0 512 50 25 0 384 60 3 900 0").unwrap();
        let mut disk = Disk::default();
        current.rates(&prev, 0.5, &mut disk);
        assert_eq!(disk.read_bps, Some(262144.0));
        assert_eq!(disk.write_bps, Some(131072.0));
        assert_eq!(disk.latency_ms, Some(2.0));
        assert_eq!(disk.busy_pct, Some(20.0));
        assert_eq!(current.inflight, 3);
        current.rates(&current, 1.0, &mut disk);
        assert_eq!(disk.latency_ms, None);
        assert_eq!(disk.write_bps, Some(0.0));
        prev.rates(&current, 1.0, &mut disk);
        assert_eq!(disk.read_bps, None);
        assert_eq!(disk.latency_ms, None);
        assert!(Counters::parse("1 2 bad 4").is_none());
    }
}
