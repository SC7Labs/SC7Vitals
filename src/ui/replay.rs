//! All panes share one reader and one replaceable request. A slow read cannot
//! block GTK or supersede a newer selection from another pane.
use super::*;
use std::io;

#[derive(Default)]
pub(super) struct Loader {
    active: Option<thread::JoinHandle<io::Result<(History, PathBuf)>>>,
    next: Option<PathBuf>,
}

impl Loader {
    pub(super) fn open(&mut self, path: PathBuf) {
        if self.active.is_some() {
            self.next = Some(path);
        } else {
            self.active = Some(thread::spawn(move || {
                document::load(&path).map(|h| (h, path))
            }));
        }
    }

    pub(super) fn poll(&mut self) -> Option<io::Result<(History, PathBuf)>> {
        if !self.active.as_ref()?.is_finished() {
            return None;
        }
        let result = self
            .active
            .take()?
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("Could not open the recording.")));
        if let Some(path) = self.next.take() {
            drop(result);
            self.open(path);
            return None;
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_selection_supersedes_pending_opens() {
        let dir = std::env::temp_dir().join(format!("vitals-load-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut history = History::default();
        history.add(Frame {
            elapsed_ms: 123,
            ..Default::default()
        });
        let recorded = document::save(&dir, &history, 30).unwrap();
        let mut loader = Loader::default();
        loader.open(dir.join("missing.sc7vitals"));
        loader.open(dir.join("skipped.sc7vitals"));
        loader.open(recorded);
        let start = Instant::now();
        let result = loop {
            if let Some(result) = loader.poll() {
                break result;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        };
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap().0.last().unwrap().elapsed_ms, 123);
        assert!(loader.poll().is_none());
    }
}
