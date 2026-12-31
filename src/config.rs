//! User preferences. Capture documents never carry executable configuration.
pub mod autostart;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Auto,
    Overview,
    Processor,
    Graphics,
    Memory,
    Storage,
    Inference,
    // Detail targets only. Never stored in the focus picker or hidden list.
    Cores,
    Cooling,
}

pub const FOCUSES: [Focus; 6] = [
    Focus::Auto,
    Focus::Overview,
    Focus::Processor,
    Focus::Graphics,
    Focus::Memory,
    Focus::Storage,
];
pub const PANELS: [Focus; 4] = [
    Focus::Processor,
    Focus::Graphics,
    Focus::Memory,
    Focus::Storage,
];
pub const DEFAULT_INTERVAL_MS: u64 = 300;
pub const INTERVALS: [u64; 7] = [50, 100, 300, 500, 1000, 2000, 5000];
pub const RANGES: [u64; 4] = [30, 60, 300, 900];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: Theme,
    pub focus: Focus,
    pub history_secs: u64,
    pub interval_ms: u64,
    pub endpoint: String,
    pub inference_ms: u64,
    pub fixed_scale: bool,
    pub share_clipboard: bool,
    pub hidden: Vec<Focus>,
    pub gpu_id: String,
    pub core_tiles: bool,
    pub files_path: String,
    pub economy: bool,
    pub idle_sampling: bool,
    #[serde(skip)]
    pub hide_pids: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            focus: Focus::Auto,
            history_secs: 60,
            interval_ms: DEFAULT_INTERVAL_MS,
            endpoint: String::new(),
            inference_ms: 0,
            fixed_scale: false,
            share_clipboard: true,
            hidden: Vec::new(),
            gpu_id: String::new(),
            core_tiles: false,
            files_path: String::new(),
            economy: false,
            idle_sampling: false,
            hide_pids: false,
        }
    }
}

pub fn base() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| gtk::glib::home_dir().join(".config"))
}

/// Keep the checked directory open for the entire read or atomic write. Each
/// Vitals-owned component is opened separately so a symlink cannot redirect a
/// settings or bookmark operation into Rack's profile.
pub struct ProfileDir(fs::File);

impl ProfileDir {
    fn open(path: &Path, create: bool) -> io::Result<Self> {
        if create {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path)?;
        }
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
            .map_err(|err| {
                if path.is_symlink() {
                    io::Error::other("The SC7Vitals profile or bookmarks folder is a symbolic link")
                } else {
                    err
                }
            })
    }

    fn profile(config: &Path, create: bool) -> io::Result<Self> {
        Self::open(&config.join("sc7-vitals"), create)
    }

    pub fn bookmarks(config: &Path, create: bool) -> io::Result<Self> {
        let profile = Self::profile(config, create)?;
        Self::open(&profile.path().join("bookmarks"), create)
    }

    /// Paths through this Linux descriptor remain valid only while it is open.
    pub fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }
}

impl Preferences {
    /// Auto focus may follow a busy model, but never rearranges the workspace.
    pub fn inference_card(&self) -> bool {
        self.focus == Focus::Inference && !self.hidden.contains(&Focus::Inference)
    }

    pub fn load() -> Self {
        Self::load_from(&base())
    }

    fn load_from(config: &Path) -> Self {
        let mut p: Self = ProfileDir::profile(config, false)
            .ok()
            .and_then(|root| read_local(&root.path().join("settings.json"), 32768))
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default();
        if !valid_folder(&p.files_path) {
            p.files_path.clear();
        }
        // A pre-1.0.1 profile must never silently resume polling. Only an
        // explicit --source for this invocation can supply a legacy endpoint.
        p.endpoint.clear();
        p.inference_ms = 0;
        p.hidden.retain(|panel| PANELS.contains(panel));
        if !RANGES.contains(&p.history_secs) {
            p.history_secs = 60;
        }
        if !INTERVALS.contains(&p.interval_ms) {
            p.interval_ms = DEFAULT_INTERVAL_MS;
        }
        p
    }
    pub fn prepare_dashboard(&mut self) {
        // Retain explicit legacy rendering for offscreen recording tools.
        if !FOCUSES.contains(&self.focus) {
            self.focus = Focus::Auto;
        }
        self.endpoint.clear();
        self.inference_ms = 0;
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_in(&base())
    }

    fn save_in(&self, config: &Path) -> io::Result<()> {
        let profile = ProfileDir::profile(config, true)?;
        let root = profile.path();
        let temp = root.join(format!("settings-{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let result = (|| {
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            fs::rename(&temp, root.join("settings.json"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    pub fn light(&self) -> bool {
        match self.theme {
            Theme::Dark => false,
            Theme::Light => true,
            Theme::System => read_local(
                &base().join("cosmic/com.system76.CosmicTheme.Mode/v1/is_dark"),
                64,
            )
            .and_then(|v| String::from_utf8(v).ok())
            .and_then(|s| s.trim().parse::<bool>().ok())
            .map(|dark| !dark)
            .unwrap_or_else(|| {
                env::var("GTK_THEME").is_ok_and(|t| t.to_lowercase().contains("light"))
            }),
        }
    }
}

pub fn valid_folder(value: &str) -> bool {
    value.is_empty()
        || (value.len() <= 4095
            && !value.chars().any(char::is_control)
            && std::path::Path::new(value).is_absolute())
}

/// Import only explicitly selected data. Never read a launcher or command string.
pub fn import_rack() -> io::Result<()> {
    import_rack_from(&base())
}

fn import_rack_from(config: &Path) -> io::Result<()> {
    let source = config.join("sc7-rack/settings.json");
    let bytes =
        read_local(&source, 32768).ok_or_else(|| io::Error::other("Cannot read Rack settings"))?;
    let mut profile = Preferences::default();
    profile.merge_rack(&bytes)?;
    // Atomic no-clobber, even if another process creates a profile concurrently.
    let directory = ProfileDir::profile(config, true)?;
    let root = directory.path();
    let path = root.join("settings.json");
    let temp = root.join(format!("import-{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec_pretty(&profile)?)?;
        file.sync_all()?;
        fs::hard_link(&temp, &path)
    })();
    let _ = fs::remove_file(temp);
    result
}

impl Preferences {
    fn merge_rack(&mut self, bytes: &[u8]) -> io::Result<()> {
        #[derive(Deserialize)]
        struct Rack {
            files_path: Option<String>,
            share_clipboard: Option<bool>,
        }
        let data: Rack = serde_json::from_slice(bytes)?;
        let mut folder = data.files_path.unwrap_or_default();
        if folder == "~" || folder.starts_with("~/") {
            folder = gtk::glib::home_dir()
                .join(folder[1..].trim_start_matches('/'))
                .into_os_string()
                .into_string()
                .map_err(|_| io::Error::other("Home folder must be UTF-8"))?;
        }
        if !valid_folder(&folder) {
            return Err(io::Error::other(
                "Rack Files folder must be an absolute path",
            ));
        }
        self.files_path = folder;
        if let Some(value) = data.share_clipboard {
            self.share_clipboard = value;
        }
        Ok(())
    }
}

fn read_local(path: &std::path::Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut bytes = vec![];
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

#[cfg(test)]
mod preference_tests {
    use super::*;

    #[test]
    fn linked_profile_cannot_read_or_replace_rack_settings() {
        use std::os::unix::fs::symlink;
        let config = env::temp_dir().join(format!("sc7-linked-profile-{}", std::process::id()));
        fs::create_dir(&config).unwrap();
        let rack = config.join("sc7-rack");
        let vitals = config.join("sc7-vitals");
        let original = br#"{"interval_ms":100,"files_path":"/rack"}"#;
        fs::create_dir(&rack).unwrap();
        fs::write(rack.join("settings.json"), original).unwrap();
        symlink(&rack, &vitals).unwrap();
        assert_eq!(
            Preferences::load_from(&config).interval_ms,
            DEFAULT_INTERVAL_MS
        );
        assert!(Preferences::default().save_in(&config).is_err());
        assert!(import_rack_from(&config).is_err());
        assert_eq!(fs::read(rack.join("settings.json")).unwrap(), original);
        assert_eq!(fs::read_dir(&rack).unwrap().count(), 1);
        fs::remove_file(&vitals).unwrap();
        import_rack_from(&config).unwrap();
        let mut prefs = Preferences::load_from(&config);
        assert_eq!(prefs.files_path, "/rack");
        prefs.interval_ms = 500;
        prefs.save_in(&config).unwrap();
        assert_eq!(Preferences::load_from(&config).interval_ms, 500);
        assert_eq!(fs::read(rack.join("settings.json")).unwrap(), original);
        fs::remove_dir_all(config).unwrap();
    }

    #[test]
    fn rack_migration_ignores_commands_and_rejects_invalid_data() {
        let mut p = Preferences::default();
        p.merge_rack(br#"{"files_path":"/data/folder 2","share_clipboard":false,"gpu_custom_command":"unused","endpoint":"lad"}"#).unwrap();
        assert!(!p.share_clipboard && p.endpoint.is_empty());
        assert_eq!(p.files_path, "/data/folder 2");
        p.merge_rack(br#"{"files_path":"~/Documents"}"#).unwrap();
        assert_eq!(
            std::path::Path::new(&p.files_path),
            gtk::glib::home_dir().join("Documents")
        );
        for bad in [
            r#"{"files_path":"../../bad"}"#,
            r#"{"files_path":"/data\u0000"}"#,
            r#"{"share_clipboard":"no"}"#,
            "{",
        ] {
            assert!(p.merge_rack(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn retired_source_stays_off_and_existing_desktop_preferences_survive() {
        let dir = env::temp_dir().join(format!("sc7-hardware-profile-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let profile = dir.join("sc7-vitals");
        fs::create_dir(&profile).unwrap();
        let path = profile.join("settings.json");
        let old = br#"{"endpoint":"lad","inference_ms":500,"focus":"Inference","interval_ms":100,
                     "hidden":["Memory","Inference"],"files_path":"/data","share_clipboard":false}"#;
        fs::write(&path, old).unwrap();
        let mut p = Preferences::load_from(&dir);
        assert!(p.endpoint.is_empty());
        assert_eq!(p.inference_ms, 0);
        p.prepare_dashboard();
        assert_eq!(p.focus, Focus::Auto);
        assert!(!FOCUSES.contains(&Focus::Inference));
        assert!(!PANELS.contains(&Focus::Inference));
        assert_eq!(p.hidden, [Focus::Memory]);
        assert_eq!(p.interval_ms, 100);
        assert_eq!(p.files_path, "/data");
        assert!(!p.share_clipboard);
        assert_eq!(fs::read(path).unwrap(), old);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_profile_keeps_rack_sharing_and_all_panel_cadence() {
        let old: Preferences = serde_json::from_str(r#"{"interval_ms":100}"#).unwrap();
        assert!(old.share_clipboard);
        assert!(!old.fixed_scale);
        assert_eq!((old.interval_ms, old.inference_ms), (100, 0));
        let new = Preferences {
            share_clipboard: false,
            fixed_scale: true,
            inference_ms: 1000,
            ..old
        };
        let restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&new).unwrap()).unwrap();
        assert!(!restored.share_clipboard);
        assert!(restored.fixed_scale);
        assert_eq!(restored.inference_ms, 1000);
    }
}
