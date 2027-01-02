use sc7_vitals::{
    config::{autostart::LoginEntry, Preferences},
    document,
    engine::{History, Sampler, MAX_CLI_FRAMES},
};
use std::{
    env,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
mod ui;
mod view;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn main() {
    if let Err(e) = run() {
        eprintln!("SC7Vitals: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut p = Preferences::load();
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| "Arguments must use UTF-8"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if args.first().is_some_and(|v| v == "--autostart") {
        let entry = LoginEntry::current()?;
        match args.as_slice() {
            [_, v] if v == "on" => entry.set(true)?,
            [_, v] if v == "off" => entry.set(false)?,
            [_, v] if v == "status" => {}
            _ => return Err("Use --autostart on, off or status".into()),
        }
        println!(
            "Start at boot (desktop login)  {}",
            if entry.enabled()? { "on" } else { "off" }
        );
        return Ok(());
    }
    if args.as_slice() == ["--import-rack"] {
        sc7_vitals::config::import_rack()?;
        println!(
            "Imported Rack folder and clipboard preferences. Existing settings are never replaced."
        );
        return Ok(());
    }
    if args.as_slice() == ["--status"] || args.as_slice() == ["--stop"] {
        return start_workspace(&p, Some(&args[0]), false);
    }
    let mut settings = false;
    let mut independent = false;
    let mut args = args.into_iter();
    let mut count = None;
    let mut explicit_interval = false;
    let mut output = None;
    let mut open = None;
    let mut render = None;
    let mut screenshot = None;
    let mut quit = None;
    let mut width = 1480;
    let mut height = 840;
    let mut print = false;
    let mut workspace = env::var_os("WAYLAND_DISPLAY").is_some()
        && env::var_os("SC7_VITALS_DASHBOARD").as_deref() != Some("1".as_ref())
        && Path::new("/usr/bin/cosmic-files").exists();
    while let Some(arg) = args.next() {
        let mut next = || args.next().ok_or("Missing option value");
        match arg.as_str() {
            "--version" => {
                println!("SC7Vitals {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "SC7Vitals [FILE.sc7vitals] [--light | --dark]
  --workspace       Four panes including real COSMIC Files (default on COSMIC)
  --settings        Show preferences, including the Files startup folder
  --status / --stop Check or close this user's primary workspace only
  --new-window      Start a separate, unregistered workspace
  --import-rack     Import Files path and clipboard into a new profile only
  --economy         Less background work: secondary panels at most every 500 ms,
                    processes and fans every second, only the selected range kept.
                    With --sample, only processes and fans slow down
  --idle-sampling   Drop to 1 Hz after 60 s without dashboard input
  --dashboard       Telemetry-only window without a nested session
  --autostart MODE  Start at desktop login (on, off or status). Use alone.
  --sample N        Print N live frames as JSON Lines (1 to {MAX_CLI_FRAMES})
  --record DIR      With --sample, also save the samples as a recording in DIR
  --interval MS     50, 100, 300, 500, 1000, 2000 or 5000 ms
                    GUI default 300 ms main graphs / 500 ms other panels
                    CLI default 1000 ms per complete sample
  --range SECONDS   Show 30, 60, 300 or 900 seconds
  --render PNG      Draw a capture or sampled frames offscreen to a new PNG
  --hide-pids       Hide process names and IDs on screen and in images only
  --window-png PNG  Save a picture of the app window after 1.5 seconds
  --size WxH        Size of the window or the --render picture, e.g. 1480x840
  --quit-after N    Close the live window after N seconds for qualification
  --timings         Write frame timings to stderr
  --version         Show version"
                );
                return Ok(());
            }
            "--sample" => {
                let n = next()?.parse::<usize>()?;
                if !(1..=MAX_CLI_FRAMES).contains(&n) {
                    return Err("Sample count out of range".into());
                }
                count = Some(n);
            }
            "--settings" => settings = true,
            "--new-window" => independent = true,
            "--economy" => p.economy = true,
            "--idle-sampling" => p.idle_sampling = true,
            "--dashboard" => workspace = false,
            "--workspace" => workspace = true,
            "--source" => {
                let value = next().map_err(|_| "--source was retired. Remove this option.")?;
                if value.starts_with("--") {
                    return Err("--source was retired. Remove this option.".into());
                }
                if !value.is_empty() && !ui::inside_workspace() {
                    eprintln!(
                        "SC7Vitals: --source is retired and ignored. Remove it from your command."
                    );
                }
            }
            _ if arg.starts_with("--source=") => {
                if !ui::inside_workspace() {
                    eprintln!(
                        "SC7Vitals: --source is retired and ignored. Remove it from your command."
                    );
                }
            }
            "--interval" => {
                explicit_interval = true;
                p.interval_ms = next()?.parse()?;
                if !sc7_vitals::config::INTERVALS.contains(&p.interval_ms) {
                    return Err("Invalid sample interval".into());
                }
            }
            "--range" => {
                p.history_secs = next()?.parse()?;
                if !sc7_vitals::config::RANGES.contains(&p.history_secs) {
                    return Err("Invalid history range".into());
                }
            }
            "--record" => output = Some(PathBuf::from(next()?)),
            "--render" => render = Some(PathBuf::from(next()?)),
            "--window-png" => screenshot = Some(PathBuf::from(next()?)),
            "--quit-after" => quit = Some(next()?.parse::<u32>()?),
            "--timings" => print = true,
            "--size" => {
                let v = next()?;
                let (a, b) = v.split_once('x').ok_or("Expected WIDTHxHEIGHT")?;
                width = a.parse::<i32>()?;
                height = b.parse::<i32>()?;
                if !(380..=7680).contains(&width) || !(300..=4320).contains(&height) {
                    return Err("Invalid viewport size".into());
                }
            }
            "--hide-pids" => p.hide_pids = true,
            "--light" => p.theme = sc7_vitals::config::Theme::Light,
            "--dark" => p.theme = sc7_vitals::config::Theme::Dark,
            _ if !arg.starts_with('-') && open.is_none() => open = Some(PathBuf::from(arg)),
            _ => return Err("Unknown argument. See --help".into()),
        }
    }
    if count.is_some() && open.is_some() {
        return Err("Choose either sampling or replay".into());
    }
    if output.is_some() && count.is_none() {
        return Err("--record requires --sample".into());
    }
    if workspace && count.is_none() && render.is_none() && !ui::inside_workspace() {
        return start_workspace(&p, None, independent || open.is_some());
    }
    let mut history = if let Some(ref path) = open {
        document::load(path)?
    } else {
        History::default()
    };
    if count.is_some() || (render.is_some() && open.is_none()) {
        let interval = if explicit_interval {
            p.interval_ms
        } else {
            1000
        };
        let mut sampler = Sampler::with_inventory(interval, if p.economy { 1000 } else { 0 });
        let mut tick = Instant::now();
        for i in 0..count.unwrap_or(2) {
            if i > 0 {
                thread::sleep(tick.saturating_duration_since(Instant::now()));
            }
            tick += Duration::from_millis(interval);
            if tick <= Instant::now() {
                tick = Instant::now() + Duration::from_millis(interval);
            }
            let f = sampler.sample();
            if count.is_some() {
                println!("{}", serde_json::to_string(&f)?);
            }
            history.add(f);
        }
        if let Some(dir) = output {
            eprintln!("{}", document::save(&dir, &history, 900)?.display());
        }
    }
    if let Some(png) = render {
        return view::png(&png, width, height, &history, &p);
    }
    if count.is_none() {
        ui::show(
            p,
            history,
            ui::WindowOptions {
                w: width,
                h: height,
                quit,
                timings: print,
                screenshot,
                recording: open,
                settings_at_start: settings,
            },
        )?;
    }
    Ok(())
}

fn start_workspace(p: &Preferences, command: Option<&str>, independent: bool) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let exe = env::current_exe()?;
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| gtk::glib::home_dir().join(".local/share"));
    let mut session = data.join("sc7-vitals/workspace/session.py");
    if let Some(dir) = exe.parent() {
        // The distribution package owns a self-contained /usr/lib directory.
        // Resolve the /usr/bin symlink via current_exe, even on staged installs.
        if dir.ends_with("usr/lib/sc7-vitals") {
            session = dir.join("workspace/session.py");
        } else if dir.parent().is_some_and(|path| path.ends_with("target"))
            && dir.join("../../workspace/session.py").is_file()
        {
            session = dir.join("../../workspace/session.py");
        }
    }
    if !session.is_file() {
        return Err("Workspace files missing. Run ./install.sh or use --dashboard.".into());
    }
    let mut launcher = std::process::Command::new("/usr/bin/python3");
    launcher.arg("-I").arg(session);
    if let Some(action) = command {
        return Err(launcher.arg(action).exec().into());
    }
    if !p.files_path.is_empty() && env::var_os("SC7_VITALS_FILES_PATH").is_none() {
        launcher.env("SC7_VITALS_FILES_PATH", &p.files_path);
    }
    Err(launcher
        .args(independent.then_some("--independent"))
        .args((!p.share_clipboard).then_some("--no-clipboard"))
        .arg(exe)
        .args(env::args_os().skip(1))
        .exec()
        .into())
}
