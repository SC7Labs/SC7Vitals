//! XDG login entry, independent of the App Library and Rack. Existence is the
//! setting so an external removal also takes effect in the next Settings dialog.
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub struct LoginEntry {
    path: PathBuf,
    contents: String,
}

const SYSTEM_BINARY: &str = "/usr/lib/sc7-vitals/sc7-vitals";

impl LoginEntry {
    pub fn current() -> io::Result<Self> {
        Self::for_binary(&super::base(), &env::current_exe()?)
    }

    fn for_binary(config: &Path, binary: &Path) -> io::Result<Self> {
        let exe = binary
            .to_str()
            .ok_or_else(|| io::Error::other("The executable path must be UTF-8"))?;
        if !binary.is_absolute() || !binary.is_file() {
            return Err(io::Error::other(
                "Open the installed version of SC7Vitals first",
            ));
        }
        Ok(Self::entry(config, exe))
    }

    fn entry(config: &Path, exe: &str) -> Self {
        let path = config.join("autostart/dev.sc7labs.vitals.desktop");
        let command = desktop_exec(exe);
        let mut contents = format!(
            "[Desktop Entry]\nType=Application\nName=SC7Vitals\nExec={command}\nIcon=dev.sc7labs.vitals\nTerminal=false\nStartupWMClass=dev.sc7labs.vitals\nX-SC7Vitals-Autostart=true\n"
        );
        // Package managers cannot clean up individual users' login entries.
        // Leave per-user entries byte-compatible with their uninstaller.
        if exe == SYSTEM_BINARY {
            contents.push_str(&format!("TryExec={SYSTEM_BINARY}\n"));
        }
        Self { path, contents }
    }

    pub fn enabled(&self) -> io::Result<bool> {
        if self.path.ancestors().skip(1).take(2).any(Path::is_symlink) {
            return Err(io::Error::other("The login folder is a symbolic link"));
        }
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        let matches_entry = |bytes: Vec<u8>| {
            // RC4 package entries predate TryExec. Only the exact earlier
            // contents for this same executable also belong to us.
            bytes == self.contents.as_bytes()
                || self
                    .contents
                    .strip_suffix(&format!("TryExec={SYSTEM_BINARY}\n"))
                    .is_some_and(|legacy| bytes == legacy.as_bytes())
        };
        if metadata.is_file()
            && super::read_local(&self.path, self.contents.len() as u64).is_some_and(matches_entry)
        {
            return Ok(true);
        }
        Err(io::Error::other(
            "A different login entry already exists for SC7Vitals",
        ))
    }

    pub fn set(&self, enabled: bool) -> io::Result<()> {
        if enabled == self.enabled()? {
            return Ok(());
        }
        if !enabled {
            return fs::remove_file(&self.path);
        }
        let dir = self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        // Publish a complete entry without replacing a concurrently created file.
        let temp = dir.join(format!(".sc7-vitals-{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .mode(0o600)
            .create_new(true)
            .open(&temp)?;
        let result = file
            .write_all(self.contents.as_bytes())
            .and_then(|_| file.sync_all())
            .and_then(|_| fs::hard_link(&temp, &self.path));
        let _ = fs::remove_file(temp);
        result
    }
}

// Match scripts/install_launchers.py, including both Desktop Entry escape
// layers. Gio requires a wrapper for '%' or '=' in the program name.
fn desktop_exec(exe: &str) -> String {
    let args = if exe.contains(['%', '=']) {
        vec!["/bin/sh", "-c", r#"exec "$@""#, "sc7-vitals", exe]
    } else {
        vec![exe]
    };
    args.into_iter()
        .map(|arg| {
            let mut out = String::from("\"");
            for ch in arg.chars() {
                match ch {
                    '%' => out.push_str("%%"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\\' => out.push_str(r"\\\\"),
                    '"' | '`' | '$' => {
                        out.push_str(r"\\");
                        out.push(ch);
                    }
                    _ => out.push(ch),
                }
            }
            out.push('"');
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn system_login_guards_removal_and_recognizes_only_exact_legacy_content() {
        let config = env::temp_dir().join(format!("sc7-system-login-{}", std::process::id()));
        fs::create_dir(&config).unwrap();
        let entry = LoginEntry::entry(&config, SYSTEM_BINARY);
        entry.set(true).unwrap();
        let current = fs::read_to_string(&entry.path).unwrap();
        let previous = current
            .strip_suffix("TryExec=/usr/lib/sc7-vitals/sc7-vitals\n")
            .unwrap();
        assert!(entry.enabled().unwrap());
        fs::write(&entry.path, previous).unwrap();
        assert!(entry.enabled().unwrap());
        entry.set(false).unwrap();
        assert!(!entry.path.exists());
        fs::write(&entry.path, format!("{previous}Hidden=true\n")).unwrap();
        assert!(entry.set(false).is_err());
        assert!(entry.path.exists());
        fs::remove_dir_all(config).unwrap();
    }

    #[test]
    fn login_entry_is_opt_in_and_only_manages_its_exact_file() {
        let config = env::temp_dir().join(format!("sc7-login-{}", std::process::id()));
        fs::create_dir(&config).unwrap();
        let entry = LoginEntry::for_binary(&config, &env::current_exe().unwrap()).unwrap();
        assert!(!entry.contents.contains("TryExec="));
        assert!(!entry.enabled().unwrap());
        entry.set(true).unwrap();
        entry.set(true).unwrap();
        assert!(entry.enabled().unwrap());
        entry.set(false).unwrap();
        assert!(!entry.enabled().unwrap());
        let rack = config.join("autostart/sc7-rack.desktop");
        fs::write(&rack, "untouched").unwrap();
        symlink(&rack, &entry.path).unwrap();
        assert!(entry.set(true).is_err());
        assert!(entry.set(false).is_err());
        assert!(entry.path.is_symlink());
        fs::remove_file(&entry.path).unwrap();
        fs::write(&entry.path, "custom").unwrap();
        assert!(entry.set(false).is_err());
        assert_eq!(fs::read_to_string(&entry.path).unwrap(), "custom");
        assert_eq!(fs::read_to_string(&rack).unwrap(), "untouched");
        fs::remove_dir_all(config).unwrap();
    }
}
