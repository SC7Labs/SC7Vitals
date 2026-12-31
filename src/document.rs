//! Local COSMIC Files interchange. The format contains just normalized data.
//! A document cannot open a path or change preferences.
mod redact;
pub use redact::is_redacted;

use crate::engine::{Frame, History, MAX_FRAMES};
use gtk::glib;
use serde::{
    de::{Error, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use std::{
    fmt,
    fs::{self, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 192 * 1024 * 1024;
const NUL_ESCAPE: &[u8] = br"\u0000";

#[derive(Serialize)]
struct Capture<T> {
    sc7vitals: u8,
    frames: T,
}

#[derive(Deserialize)]
struct Recording {
    sc7vitals: u8,
    #[serde(deserialize_with = "read_history")]
    frames: History,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Expected a valid local SC7Vitals capture up to 192 MiB",
    )
}

// Avoid buffering the entire JSON document alongside its decoded history.
// Check chunks below the read/write buffers, including split NUL escapes.
struct Checked<T> {
    inner: T,
    remaining: usize,
    matched: usize,
}

impl<T> Checked<T> {
    fn new(inner: T) -> Self {
        Self {
            inner,
            remaining: MAX_BYTES,
            matched: 0,
        }
    }

    fn check(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.remaining = self.remaining.checked_sub(bytes.len()).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Capture exceeds 192 MiB. Choose a shorter history.",
            )
        })?;
        for &b in bytes {
            if b == NUL_ESCAPE[self.matched] {
                self.matched += 1;
                if self.matched == NUL_ESCAPE.len() {
                    self.matched = 0;
                    return Err(invalid());
                }
            } else {
                self.matched = usize::from(b == b'\\');
            }
        }
        Ok(())
    }
}

impl<T: Read> Read for Checked<T> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(bytes)?;
        self.check(&bytes[..n])?;
        Ok(n)
    }
}

impl<T: Write> Write for Checked<T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check(bytes)?;
        self.inner.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

pub fn folder() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Documents)
        .unwrap_or_else(|| glib::home_dir().join("Documents"))
        .join("SC7Vitals")
}

fn visible(history: &History, range: u64) -> io::Result<Vec<&Frame>> {
    let last = history.last().ok_or(io::ErrorKind::InvalidData)?;
    let start = last.elapsed_ms.saturating_sub(range.saturating_mul(1000));
    let frames: Vec<_> = history
        .frames
        .iter()
        .filter(|f| f.elapsed_ms >= start)
        .map(|f| f.as_ref())
        .collect();
    if frames.len() > MAX_FRAMES
        || frames
            .windows(2)
            .any(|w| w[0].elapsed_ms >= w[1].elapsed_ms)
    {
        return Err(invalid());
    }
    Ok(frames)
}

pub fn save(root: &Path, history: &History, range: u64) -> io::Result<PathBuf> {
    let frames = visible(history, range)?;
    let last = frames.last().ok_or(io::ErrorKind::InvalidData)?;
    write_capture(root, &format!("Vitals-{}", last.epoch_ms), frames)
}

/// Export the visible measurements with local aliases and a relative clock.
/// Hardware sizes, activity patterns and counters can still identify a host.
pub fn save_redacted(root: &Path, history: &History, range: u64) -> io::Result<PathBuf> {
    let frames = visible(history, range)?;
    write_capture(root, "Vitals-redacted", redact::Frames(&frames))
}

fn write_capture(root: &Path, stem: &str, frames: impl Serialize) -> io::Result<PathBuf> {
    let capture = Capture {
        sc7vitals: 1,
        frames,
    };
    fs::create_dir_all(root)?;
    for n in 0..10_000 {
        let name = if n == 0 {
            format!("{stem}.sc7vitals")
        } else {
            format!("{stem}-{n}.sc7vitals")
        };
        let path = root.join(name);
        let file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => result?,
        };
        let mut out = BufWriter::new(Checked::new(&file));
        let result = serde_json::to_writer(&mut out, &capture)
            .map_err(io::Error::from)
            .and_then(|_| out.flush())
            .and_then(|_| file.sync_all());
        if let Err(e) = result {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        return Ok(path);
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub fn load(path: &Path) -> io::Result<History> {
    if path.extension().is_none_or(|s| s != "sc7vitals") || !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return Err(invalid());
    }
    decode(file)
}

fn decode(source: impl Read) -> io::Result<History> {
    let reader = BufReader::new(Checked::new(source));
    let data: Recording = serde_json::from_reader(reader).map_err(|_| invalid())?;
    if data.sc7vitals != 1 {
        return Err(invalid());
    }
    Ok(data.frames)
}

// Validate each frame before adding it. Count independently of the deque
// since a long recording can evict earlier frames during replay.
fn read_history<'de, D: Deserializer<'de>>(input: D) -> Result<History, D::Error> {
    struct Frames;
    impl<'de> Visitor<'de> for Frames {
        type Value = History;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "one to {MAX_FRAMES} ordered SC7Vitals frames")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<History, A::Error> {
            let mut history = History::default();
            let mut count = 0;
            while let Some(mut f) = seq.next_element::<Frame>()? {
                count += 1;
                if count > MAX_FRAMES
                    || history
                        .last()
                        .is_some_and(|prev| f.elapsed_ms <= prev.elapsed_ms)
                    || f.gpus.len() > 64
                    || f.gpus.iter().any(|g| {
                        [&g.compute, &g.graphics]
                            .into_iter()
                            .flatten()
                            .any(|ps| ps.len() > 4096)
                    })
                    || f.system.network.len() > 4096
                    || f.system.fans.len() > 1024
                    || f.system.accelerators.len() > 256
                    || f.system.cpu.power_limits_w.len() > 1024
                    || f.system.disks.len() > 1024
                    || f.system.cpu.cores.len() > 4096
                    || f.sensors.len() > 512
                    || f.system.processes.len() > 256
                    || f.delayed.len() > 5
                    || f.epoch_ms > 253402300799999
                {
                    return Err(A::Error::custom("Invalid capture frame"));
                }
                // Old recordings can have a fifth collector. Its fields are
                // ignored by serde. Drop its timeout before rebuilding events.
                f.delayed.retain(|name| name != "Inference");
                history.add(f);
            }
            if count == 0 {
                return Err(A::Error::invalid_length(0, &self));
            }
            Ok(history)
        }
    }
    input.deserialize_seq(Frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Refresh;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn capture_handles_spaces_unicode_and_does_not_overwrite() {
        let p = std::env::temp_dir().join(format!("sc7 Δ # {}", std::process::id()));
        fs::create_dir(&p).unwrap();
        let mut h = History::default();
        for t in [1000, 2000, 3000] {
            h.add(Frame {
                elapsed_ms: t,
                ..Default::default()
            });
        }
        let a = save(&p, &h, 1).unwrap();
        let b = save(&p, &h, 10).unwrap();
        assert_ne!(a, b);
        assert_eq!(
            fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(load(&a).unwrap().frames.len(), 2);
        assert_eq!(load(&b).unwrap().frames.len(), 3);
        let link = p.join("link.sc7vitals");
        symlink(&a, &link).unwrap();
        assert!(load(&link).is_err());
        fs::write(&a, r#"{"sc7vitals":9,"frames":[]}"#).unwrap();
        assert!(load(&a).is_err());
        fs::File::create(&a)
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert!(load(&a).is_err());
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn fifteen_minutes_of_interleaved_updates_round_trip() {
        let dir = std::env::temp_dir().join(format!("sc7-refresh-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut h = History::default();
        for t in (0..=900_000).step_by(100) {
            let refresh = match (t % 300, t % 500) {
                (0, 0) => Refresh::All,
                (0, _) => Refresh::Main,
                (_, 0) => Refresh::Other,
                _ => continue,
            };
            h.add(Frame {
                elapsed_ms: t,
                refresh,
                ..Default::default()
            });
        }
        assert_eq!(h.frames.len(), 4201);
        let full = load(&save(&dir, &h, 900).unwrap()).unwrap();
        assert_eq!(full.frames.len(), 4201);
        assert!(full
            .frames
            .iter()
            .zip(&h.frames)
            .all(|(a, b)| a.elapsed_ms == b.elapsed_ms && a.refresh == b.refresh));
        let short = load(&save(&dir, &h, 30).unwrap()).unwrap();
        assert_eq!(short.frames.len(), 141);
        assert_eq!(short.frames[0].elapsed_ms, 870_000);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_recording_keeps_hardware_and_discards_retired_metadata() {
        let mut frame = serde_json::to_value(Frame::default()).unwrap();
        frame["system"]["cpu"]["temp_c"] = 63.5.into();
        frame["inference"] = serde_json::json!({
            "status": "Connected", "model": "legacy-private-label", "sessions": 3,
            "generation_tps": 15.0, "backend": "legacy-private-backend",
        });
        frame["delayed"] = serde_json::json!(["GPU", "Inference"]);
        let doc = serde_json::json!({"sc7vitals":1, "frames":[frame]});
        let history = decode(doc.to_string().as_bytes()).unwrap();
        let sample = history.last().unwrap();
        assert_eq!(sample.system.cpu.temp_c, Some(63.5));
        assert_eq!(sample.alerts(), ["GPU timeout"]);
        assert!(history
            .events
            .iter()
            .all(|(_, label)| !label.contains("Inference")));

        let dir = std::env::temp_dir().join(format!("sc7-legacy-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for path in [save(&dir, &history, 30), save_redacted(&dir, &history, 30)] {
            let encoded = fs::read_to_string(path.unwrap()).unwrap();
            assert!(!encoded.contains("legacy-private"));
            assert!(!encoded.contains("inference"));
            let replay = decode(encoded.as_bytes()).unwrap();
            assert_eq!(replay.last().unwrap().system.cpu.temp_c, Some(63.5));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v1_defaults_and_delayed_collectors() {
        let mut legacy = serde_json::to_value(Frame::default()).unwrap();
        assert!(legacy.get("refresh").is_none());
        legacy.as_object_mut().unwrap().remove("sensors");
        legacy["system"]
            .as_object_mut()
            .unwrap()
            .remove("processes");
        let mut doc = serde_json::json!({"sc7vitals":1, "frames":[legacy]});
        let read = |v: &serde_json::Value| decode(v.to_string().as_bytes());
        let old = read(&doc).unwrap();
        assert_eq!(old.frames[0].refresh, Refresh::All);
        assert!(old.frames[0].sensors.is_empty());
        assert!(old.frames[0].system.processes.is_empty());
        doc["frames"][0]["delayed"] =
            serde_json::json!(["CPU", "GPU", "System", "Thermal", "Inference"]);
        assert_eq!(
            read(&doc).unwrap().frames[0].delayed,
            ["CPU", "GPU", "System", "Thermal"]
        );
        doc["frames"][0]["delayed"]
            .as_array_mut()
            .unwrap()
            .push("extra".into());
        assert!(read(&doc).is_err());
    }

    #[test]
    #[ignore = "Exercises a full-size recording larger than 64 MiB"]
    fn large_capture_exceeds_the_old_byte_ceiling() {
        let dir = std::env::temp_dir().join(format!("sc7-large-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut h = History::default();
        let mut frame = Frame::default();
        frame.system.cpu.cores = vec![
            crate::system::Core {
                threads: vec![crate::system::Thread::default(); 2],
                ..Default::default()
            };
            42
        ];
        for i in 0..MAX_FRAMES {
            frame.elapsed_ms = i as u64 * 50;
            h.add(frame.clone());
        }
        let path = save(&dir, &h, 900).unwrap();
        drop(h);
        let size = fs::metadata(&path).unwrap().len();
        assert!(size > 64 * 1024 * 1024 && size <= MAX_BYTES as u64);
        assert_eq!(load(&path).unwrap().frames.len(), MAX_FRAMES);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn count_limit_does_not_reset_on_time_eviction() {
        let samples: Vec<_> = (0..=MAX_FRAMES)
            .map(|n| Frame {
                elapsed_ms: n as u64 * 1000,
                ..Default::default()
            })
            .collect();
        let data = serde_json::to_vec(&Capture {
            sc7vitals: 1,
            frames: &samples,
        })
        .unwrap();
        assert!(decode(&data[..]).is_err());
    }

    #[test]
    fn byte_budget_and_nul_escape_apply_across_chunks() {
        let mut output = Checked::new(Vec::new());
        output.remaining = 3;
        output.write_all(b"abc").unwrap();
        assert!(output.write_all(b"d").is_err());
        assert_eq!(output.inner, b"abc");
        let mut input = Checked::new(&b"abcd"[..]);
        input.remaining = 3;
        input.read_exact(&mut [0; 3]).unwrap();
        assert!(input.read(&mut [0; 1]).is_err());
        for split in 1..NUL_ESCAPE.len() {
            let mut checked = Checked::new(io::sink());
            checked.write_all(&NUL_ESCAPE[..split]).unwrap();
            assert!(checked.write_all(&NUL_ESCAPE[split..]).is_err());
        }
    }
}
