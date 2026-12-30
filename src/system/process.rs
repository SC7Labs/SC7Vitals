//! One /proc traversal shared with per-process storage accounting.
use super::Process;
use std::{cmp::Ordering, collections::HashMap, fs::File, io::Read, path::Path};

const LIMIT: usize = 8;

fn rank(a: &Process, b: &Process) -> Ordering {
    b.cpu_pct
        .unwrap_or(-1.)
        .total_cmp(&a.cpu_pct.unwrap_or(-1.))
        .then_with(|| b.rss_bytes.cmp(&a.rss_bytes))
        .then_with(|| a.pid.cmp(&b.pid))
}

// The start tick distinguishes a new task reusing the same numeric PID.
pub(super) type Ticks = HashMap<(u32, u64), u64>;

/// Both Linux task files contain one short record ending in a newline.
/// Reject partial records so a truncated counter cannot become a reset.
pub(super) fn record(mut file: File, buffer: &mut [u8]) -> Option<&[u8]> {
    let len = file.read(buffer).ok()?;
    let data = &buffer[..len];
    (len < buffer.len() && data.ends_with(b"\n")).then_some(data)
}

pub(super) struct Scan<'a> {
    previous: &'a Ticks,
    interval_ticks: Option<f64>,
    page_size: Option<u64>,
    ticks: Ticks,
    rows: Vec<Process>,
}

impl<'a> Scan<'a> {
    pub(super) fn new(previous: &'a Ticks, seconds: Option<f64>) -> Self {
        // SAFETY: both sysconf keys are read-only constants without pointers.
        let (hz, page) = unsafe {
            (
                libc::sysconf(libc::_SC_CLK_TCK),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        Self {
            previous,
            interval_ticks: seconds
                .map(|dt| dt * hz as f64)
                .filter(|n| *n > 0. && n.is_finite()),
            page_size: (page > 0).then_some(page as u64),
            ticks: Ticks::with_capacity(previous.len()),
            rows: Vec::with_capacity(LIMIT),
        }
    }

    pub(super) fn observe(&mut self, directory: &Path, pid: u32, bytes: &mut [u8]) -> Option<()> {
        let data = record(File::open(directory.join("stat")).ok()?, bytes)?;
        self.add(pid, &String::from_utf8_lossy(data))
    }

    fn add(&mut self, pid: u32, stat: &str) -> Option<()> {
        // comm may contain both parentheses and embedded newlines.
        let (id, rest) = stat.split_once(" (")?;
        if id.parse::<u32>().ok()? != pid {
            return None;
        }
        let (name, fields) = rest.rsplit_once(')')?;
        let mut fields = fields.split_ascii_whitespace(); // starts at field 3
        let user = fields.nth(11)?.parse::<u64>().ok()?; // 14, utime
        let system = fields.next()?.parse::<u64>().ok()?; // 15, stime
        let start = fields.nth(6)?.parse::<u64>().ok()?; // 22, starttime
        let pages = fields.nth(1)?.parse::<u64>().ok(); // 24, rss
        let ticks = user.checked_add(system)?;
        let key = (pid, start);
        self.ticks.insert(key, ticks);
        let cpu_pct = self
            .previous
            .get(&key)
            .and_then(|old| ticks.checked_sub(*old))
            .zip(self.interval_ticks)
            .map(|(n, elapsed)| n as f64 * 100. / elapsed)
            .filter(|n| n.is_finite());
        let mut row = Process {
            pid,
            cpu_pct,
            rss_bytes: pages
                .zip(self.page_size)
                .and_then(|(n, size)| n.checked_mul(size)),
            ..Process::default()
        };
        // Retain counters for all PIDs, but only allocate task labels for
        // entries that actually reach the top eight.
        if self.rows.len() == LIMIT {
            if !rank(&row, self.rows.last()?).is_lt() {
                return Some(());
            }
            self.rows.pop();
        }
        row.name = name
            .chars()
            .take(32)
            .map(|c| {
                if c.is_alphanumeric() || " -_+.:()[]".contains(c) {
                    c
                } else {
                    '?'
                }
            })
            .collect();
        let position = self.rows.partition_point(|other| rank(other, &row).is_lt());
        self.rows.insert(position, row);
        Some(())
    }

    pub(super) fn finish(self) -> (Ticks, Vec<Process>) {
        (self.ticks, self.rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(pid: u32, start: u64, ticks: u64, rss: i64) -> String {
        format!("{pid} (a) b\nΔ\u{202e}) R 1 2 3 4 5 6 7 8 9 10 {ticks} 50 16 17 18 19 20 21 {start} 23 {rss} 25")
    }

    #[test]
    fn comm_ticks_and_rss_do_not_include_children() {
        let previous = Ticks::from([((7, 12), 100)]);
        let mut scan = Scan::new(&previous, Some(2.));
        scan.interval_ticks = Some(200.);
        scan.page_size = Some(4096);
        scan.add(7, &stat(7, 12, 450, 9)).unwrap();
        let (ticks, rows) = scan.finish();
        assert_eq!(rows[0].name, "a) b?Δ?");
        assert_eq!(rows[0].cpu_pct, Some(200.));
        assert_eq!(rows[0].rss_bytes, Some(9 * 4096));
        assert_eq!(ticks[&(7, 12)], 500);
    }

    #[test]
    fn ranking_resets_reused_pids_and_keeps_baselines_outside_top_eight() {
        let previous = Ticks::from([((7, 10), 100), ((8, 12), 200)]);
        let mut scan = Scan::new(&previous, Some(1.));
        assert!(scan.add(7, "7 (a) S").is_none());
        assert!(scan.add(7, &stat(9, 12, 70, 5)).is_none());
        scan.add(7, &stat(7, 12, 70, 8)).unwrap();
        scan.add(8, &stat(8, 12, 70, -1)).unwrap();
        assert!(scan.rows.iter().all(|p| p.cpu_pct.is_none()));
        assert!(scan.rows[1].rss_bytes.is_none());
        for pid in 9..20 {
            scan.add(pid, &stat(pid, 12, 70, i64::from(pid))).unwrap();
        }
        let (ticks, rows) = scan.finish();
        assert_eq!(ticks.len(), 13);
        assert_eq!(rows.len(), 8);
        assert_eq!(rows[0].pid, 19);
        let mut scan = Scan::new(&ticks, Some(3.));
        for pid in 7..20 {
            scan.add(pid, &stat(pid, 12, 100 - u64::from(pid), i64::from(pid)))
                .unwrap();
        }
        let (_, rows) = scan.finish();
        assert_eq!(rows[0].pid, 7);
        assert_eq!(rows[7].pid, 14);
    }
}
