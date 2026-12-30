use super::{read, Memory};
use std::path::PathBuf;

fn parse(mem: &str, psi: &str) -> Memory {
    let bytes = |key: &str| {
        let mut fields = mem
            .lines()
            .find_map(|l| l.strip_prefix(key))?
            .split_whitespace();
        let kib = fields.next()?.parse::<u64>().ok()?;
        (fields.next()? == "kB").then_some(kib)?.checked_mul(1024)
    };
    let pressure = |key: &str| {
        let line = psi.lines().find_map(|l| l.strip_prefix(key))?;
        line.split_whitespace()
            .find_map(|word| word.strip_prefix("avg10="))?
            .parse::<f64>()
            .ok()
            .filter(|x| (0.0..=100.0).contains(x))
    };
    let total_bytes = bytes("MemTotal:");
    let available_bytes = bytes("MemAvailable:").filter(|&v| total_bytes.is_none_or(|n| v <= n));
    let swap_total_bytes = bytes("SwapTotal:");
    Memory {
        total_bytes,
        used_bytes: total_bytes.and_then(|total| total.checked_sub(available_bytes?)),
        available_bytes,
        cached_bytes: bytes("Cached:").filter(|&v| total_bytes.is_none_or(|n| v <= n)),
        swap_total_bytes,
        swap_used_bytes: swap_total_bytes.and_then(|total| total.checked_sub(bytes("SwapFree:")?)),
        pressure_pct: pressure("some "),
        full_pressure_pct: pressure("full "),
        ..Memory::default()
    }
}

fn zram(stats: impl Iterator<Item = Option<String>>) -> Option<(u64, u64)> {
    let mut sum = None;
    for values in stats {
        let values = values?;
        let mut fields = values.split_whitespace();
        let original = fields.next()?.parse::<u64>().ok()?;
        let physical = fields.nth(1)?.parse::<u64>().ok()?;
        let (o, p) = sum.unwrap_or((0u64, 0u64));
        sum = Some((o.checked_add(original)?, p.checked_add(physical)?));
    }
    sum
}

pub(super) fn sample(blocks: &[PathBuf]) -> Memory {
    let mut data = parse(
        &read("/proc/meminfo").unwrap_or_default(),
        &read("/proc/pressure/memory").unwrap_or_default(),
    );
    let stats = blocks
        .iter()
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b"zram"))
        })
        .map(|p| read(p.join("mm_stat")));
    if let Some((original, physical)) = zram(stats) {
        data.zram_original_bytes = Some(original);
        data.zram_bytes = Some(physical);
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_and_available_units() {
        let mem = parse("MemTotal: 8192 kB\nMemFree: 12 kB\nMemAvailable: 4096 kB\nCached: 300 kB\nSwapCached: 31 kB\nSwapTotal: 1024 kB\nSwapFree: 0 kB", "some avg10=3.25 avg60=2\nfull avg10=0.04");
        assert_eq!(mem.available_bytes, Some(4096 * 1024));
        assert_eq!(mem.cached_bytes, Some(300 * 1024));
        assert_eq!(mem.used_bytes, Some(4096 * 1024));
        assert_eq!(mem.swap_used_bytes, Some(1024 * 1024));
        assert_eq!(mem.pressure_pct, Some(3.25));
        assert_eq!(mem.full_pressure_pct, Some(0.04));
    }

    #[test]
    fn missing_data_is_unknown() {
        let mem = parse(
            "MemTotal: 4 kB\nMemAvailable: 5 kB\nSwapTotal: 1 MB",
            "some avg10=NaN",
        );
        assert!(
            mem.used_bytes.is_none()
                && mem.available_bytes.is_none()
                && mem.cached_bytes.is_none()
                && mem.swap_total_bytes.is_none()
                && mem.pressure_pct.is_none()
        );
    }

    #[test]
    fn zram_counts_physical_bytes_including_overhead() {
        let a = Some("500 200 300".to_owned());
        let b = Some("100 75 90 0 40 0".to_owned());
        assert_eq!(zram([a.clone(), b].into_iter()), Some((600, 390)));
        assert_eq!(zram([a, None].into_iter()), None);
        assert_eq!(zram(std::iter::empty()), None);
    }
}
