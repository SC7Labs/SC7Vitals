//! Scrubbing changes the displayed prefix. The original frames and document
//! stay intact. Bookmark offsets live in per-user storage outside recordings.
use super::*;
use sc7_vitals::config::{self, ProfileDir};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
};

const LIMIT: usize = 128;

#[derive(Default)]
pub(super) struct Navigation {
    prefix: Option<History>,
    name: Option<String>,
    marks: BTreeSet<u64>,
    file: Option<String>,
}

fn marker_file(path: &Path, h: &History) -> Option<String> {
    // Local lookup key only. Never persist the original path or model details.
    let first = h.frames.front()?;
    let last = h.last()?;
    let name = path.file_name()?.as_encoded_bytes();
    let id = name.iter().fold(0xcbf29ce484222325u64, |s, b| {
        (s ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    Some(format!(
        "{id:016x}-{}-{}-{}.json",
        first.epoch_ms,
        last.elapsed_ms,
        h.frames.len()
    ))
}

fn write_marks(config: &Path, name: &str, marks: &BTreeSet<u64>) -> io::Result<()> {
    let folder = ProfileDir::bookmarks(config, true)?;
    let path = folder.path().join(name);
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec(marks)?)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(super) fn save_marks(
    path: &Path,
    history: &History,
    marks: &BTreeSet<u64>,
    range: u64,
) -> io::Result<()> {
    if marks.is_empty() {
        return Ok(());
    }
    let mut visible = history.clone();
    let start = history
        .last()
        .map_or(0, |f| f.elapsed_ms.saturating_sub(range * 1000));
    visible.frames.retain(|f| f.elapsed_ms >= start);
    if let Some(file) = marker_file(path, &visible) {
        let included = marks
            .range(start..=visible.last().unwrap().elapsed_ms)
            .copied()
            .collect::<BTreeSet<_>>();
        if !included.is_empty() {
            write_marks(&config::base(), &file, &included)?;
        }
    }
    Ok(())
}

fn read_marks(config: &Path, name: &str, h: &History) -> Option<BTreeSet<u64>> {
    let folder = ProfileDir::bookmarks(config, false).ok()?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(folder.path().join(name))
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let items: BTreeSet<u64> = serde_json::from_reader(file.take(8192)).ok()?;
    Some(
        items
            .into_iter()
            .filter(|t| h.frames.binary_search_by_key(t, |f| f.elapsed_ms).is_ok())
            .take(LIMIT)
            .collect(),
    )
}

pub(super) fn prefix(h: &History, index: usize) -> History {
    let mut out = h.clone();
    out.frames.truncate(index.saturating_add(1));
    let end = out.last().map_or(0, |f| f.elapsed_ms);
    out.events.retain(|(t, _)| *t <= end);
    out.focus = out.last().map_or(Focus::Overview, Frame::activity);
    out
}

impl Navigation {
    pub fn new(path: Option<&Path>, history: &History) -> Self {
        let file = path.and_then(|p| marker_file(p, history));
        let name = path
            .and_then(Path::file_name)
            .map(|v| v.to_string_lossy().into_owned());
        let marks = file
            .as_deref()
            .and_then(|name| read_marks(&config::base(), name, history))
            .unwrap_or_default();
        Self {
            file,
            marks,
            name,
            prefix: None,
        }
    }
    pub fn prune(&mut self, first: u64) {
        self.marks.retain(|t| *t >= first);
    }
    pub fn marks(&self) -> BTreeSet<u64> {
        self.marks.clone()
    }
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Back,
    Forward,
    Seek(u64),
    Last,
    Bookmark,
    Previous,
    Next,
}

fn nearest(h: &History, time: u64) -> usize {
    let right = h.frames.partition_point(|f| f.elapsed_ms < time);
    if right == 0 {
        return 0;
    }
    if right == h.frames.len()
        || h.frames[right - 1].elapsed_ms.abs_diff(time)
            <= h.frames[right].elapsed_ms.abs_diff(time)
    {
        right - 1
    } else {
        right
    }
}

impl State {
    pub(super) fn visible(&self) -> &History {
        self.nav.prefix.as_ref().unwrap_or(&self.history)
    }
    pub(super) fn reset_position(&mut self) {
        self.nav.prefix = None;
    }
    pub(super) fn navigate(&mut self, action: Action) -> io::Result<()> {
        let Some(current) = self.visible().last().map(|f| f.elapsed_ms) else {
            return Ok(());
        };
        let size = self.history.frames.len();
        let idx = self.visible().frames.len() - 1;
        let target = match action {
            Action::Back => idx.saturating_sub(1),
            Action::Forward => (idx + 1).min(size - 1),
            Action::Last => size - 1,
            Action::Seek(t) => nearest(&self.history, t),
            Action::Bookmark => {
                let mut marks = self.nav.marks.clone();
                if !marks.remove(&current) {
                    if marks.len() >= LIMIT {
                        return Err(io::Error::other("Remove a bookmark before adding more."));
                    }
                    marks.insert(current);
                }
                if let Some(ref file) = self.nav.file {
                    write_marks(&config::base(), file, &marks)?;
                }
                self.nav.marks = marks;
                return Ok(());
            }
            Action::Previous | Action::Next => {
                let marks = &self.nav.marks;
                let next = if matches!(action, Action::Next) {
                    marks
                        .range((
                            std::ops::Bound::Excluded(current),
                            std::ops::Bound::Unbounded,
                        ))
                        .next()
                        .or_else(|| marks.first())
                } else {
                    marks.range(..current).next_back().or_else(|| marks.last())
                };
                let Some(t) = next else { return Ok(()) };
                nearest(&self.history, *t)
            }
        };
        self.nav.prefix = (target + 1 < size).then(|| prefix(&self.history, target));
        Ok(())
    }
}

pub(super) fn perform(s: &Shared, win: &ApplicationWindow, action: Action) {
    let Ok(mut current) = s.try_borrow_mut() else {
        return;
    };
    if current.status() == "Live" {
        return;
    }
    let result = current.navigate(action);
    drop(current);
    s.borrow().redraw();
    if let Err(e) = result {
        dialogs::notice(win, &e.to_string(), true);
    }
}

pub(super) struct Bar {
    pub row: gtk::Box,
    name: gtk::Label,
    scale: gtk::Scale,
    time: gtk::Label,
    mark: gtk::Button,
    jump: gtk::Button,
    origin: std::cell::Cell<u64>,
}

fn duration(ms: u64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}
impl Bar {
    pub fn new() -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.set_widget_name("timeline");
        row.set_no_show_all(true);
        let name = gtk::Label::new(None);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        name.set_max_width_chars(23);
        name.set_width_chars(12);
        name.set_xalign(0.);
        row.pack_start(&name, false, false, 0);
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 1., 1.);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.set_can_focus(false);
        scale.set_tooltip_text(Some(
            "Scrub history   ·   ← / → step one sample   ·   Home / End",
        ));
        row.pack_start(&scale, true, true, 0);
        let time = gtk::Label::new(None);
        time.set_widget_name("elapsed");
        row.add(&time);
        let mark = gtk::Button::with_label("☆");
        mark.set_tooltip_text(Some("Add or remove a local bookmark   ·   B"));
        let jump = gtk::Button::with_label("0  ›");
        jump.set_tooltip_text(Some("Next bookmark   ·   [ previous   ·   ] next"));
        for b in [&mark, &jump] {
            b.set_can_focus(false);
            row.add(b);
        }
        for child in row.children() {
            child.show_all();
        }
        Self {
            row,
            name,
            scale,
            time,
            mark,
            jump,
            origin: std::cell::Cell::new(0),
        }
    }
    pub fn connect(&self, state: &Shared, win: &ApplicationWindow) {
        for (b, action) in [(&self.mark, Action::Bookmark), (&self.jump, Action::Next)] {
            let s = state.clone();
            let win = win.clone();
            b.connect_clicked(move |_| perform(&s, &win, action));
        }
        let s = state.clone();
        let win = win.clone();
        self.scale.connect_value_changed(move |scale| {
            let Ok(st) = s.try_borrow() else { return };
            let t = st
                .bar
                .origin
                .get()
                .saturating_add(scale.value().round() as u64);
            drop(st);
            perform(&s, &win, Action::Seek(t));
        });
    }
    pub fn sync(&self, s: &State) {
        let visible = s.status() != "Live" && s.history.last().is_some();
        self.row.set_visible(visible);
        if !visible {
            return;
        }
        let first = s.history.frames.front().unwrap();
        let last = s.history.last().unwrap().elapsed_ms;
        let at = s.visible().last().unwrap().elapsed_ms;
        let name = s.nav.name.as_deref().unwrap_or("Paused history");
        let label = if s.prefs.hide_pids && s.stream.is_none() {
            "Recording"
        } else {
            name
        };
        self.name.set_text(label);
        let date = if document::is_redacted(&s.history) {
            "Relative time".into()
        } else {
            glib::DateTime::from_unix_local((first.epoch_ms / 1000) as i64)
                .ok()
                .and_then(|v| v.format("%Y-%m-%d  %H:%M:%S").ok())
                .map(|t| t.to_string())
                .unwrap_or_default()
        };
        self.name
            .set_tooltip_text(Some(&format!("{label}\n{date}")));
        let base = first.elapsed_ms;
        self.origin.set(base);
        self.scale.set_range(0., (last - base).max(1) as f64);
        self.scale.set_sensitive(last > base);
        self.scale.set_value((at - base) as f64);
        self.scale.clear_marks();
        for t in s.nav.marks.range(base..=last) {
            self.scale
                .add_mark((*t - base) as f64, gtk::PositionType::Bottom, None);
        }
        self.time.set_text(&format!(
            "{} / {}",
            duration(at - base),
            duration(last - base)
        ));
        self.mark.set_label(if s.nav.marks.contains(&at) {
            "★"
        } else {
            "☆"
        });
        self.jump.set_label(&format!("{}  ›", s.nav.marks.len()));
        self.jump.set_sensitive(!s.nav.marks.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn irregular_history_uses_time_and_hides_future_events() {
        let mut h = History::default();
        for t in [1050, 1150, 1700, 1750] {
            h.add(Frame {
                elapsed_ms: t,
                ..Default::default()
            });
        }
        h.events.push_back((1750, "Later".into()));
        assert_eq!(nearest(&h, 0), 0);
        assert_eq!(nearest(&h, 1100), 0);
        assert_eq!(nearest(&h, 1500), 2);
        assert_eq!(nearest(&h, 9999), 3);
        let display = prefix(&h, 1);
        assert!(display.events.is_empty());
        assert_eq!(display.last().unwrap().elapsed_ms, 1150);
        assert_eq!(h.frames.len(), 4);
        let config = std::env::temp_dir().join(format!("vitals-marks-{}", std::process::id()));
        fs::create_dir(&config).unwrap();
        let name = marker_file(Path::new("test.sc7vitals"), &h).unwrap();
        write_marks(&config, &name, &BTreeSet::from([1, 1150, 1750])).unwrap();
        assert_eq!(
            read_marks(&config, &name, &h).unwrap(),
            BTreeSet::from([1150, 1750])
        );
        fs::remove_dir_all(config).unwrap();
    }

    #[test]
    fn bookmarks_ignore_and_preserve_linked_directories() {
        use std::os::unix::fs::symlink;
        let config = std::env::temp_dir().join(format!("vitals-marks-link-{}", std::process::id()));
        fs::create_dir(&config).unwrap();
        let rack = config.join("sc7-rack");
        let profile = config.join("sc7-vitals");
        fs::create_dir_all(rack.join("bookmarks")).unwrap();
        let mut h = History::default();
        h.add(Frame::default());
        let name = marker_file(Path::new("test.sc7vitals"), &h).unwrap();
        let original = rack.join("bookmarks").join(&name);
        fs::write(&original, b"[0]").unwrap();
        for link in [&profile, &profile.join("bookmarks")] {
            symlink(
                if link == &profile {
                    rack.clone()
                } else {
                    rack.join("bookmarks")
                },
                link,
            )
            .unwrap();
            assert!(read_marks(&config, &name, &h).is_none());
            assert!(write_marks(&config, &name, &BTreeSet::new()).is_err());
            assert_eq!(fs::read(&original).unwrap(), b"[0]");
            fs::remove_file(link).unwrap();
            fs::create_dir_all(&profile).unwrap();
        }
        fs::remove_dir_all(config).unwrap();
    }
}
