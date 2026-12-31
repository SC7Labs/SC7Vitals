//! GTK owns window management, input, file dialogs, keyboard access and scaling.
use super::*;
use futures_util::StreamExt;
use gtk::{gdk, gio, glib, prelude::*, ApplicationWindow, DialogFlags, ResponseType};
use sc7_vitals::engine::Control;
use sc7_vitals::{
    config::{Focus, Theme, FOCUSES, PANELS, RANGES},
    engine::{Frame, Refresh},
};
use std::{cell::RefCell, rc::Rc, sync::mpsc};
mod dialogs;
mod events;
mod privacy;
mod replay;
mod timeline;
use privacy::Bridge;
use timeline::Action;
type Shared = Rc<RefCell<State>>;
struct Feed {
    frames: mpsc::Receiver<(Instant, Frame)>,
    accept_from: Instant,
    control: mpsc::Sender<Control>,
}
impl Feed {
    fn next_frame(&self) -> Option<Frame> {
        // A slow collector can finish after pause and resume. Compare
        // dispatch time, not the time the worker delivered its result.
        self.frames
            .try_iter()
            .find_map(|(issued, frame)| (issued >= self.accept_from).then_some(frame))
    }
}

#[test]
fn resume_skips_a_late_frame_from_before_the_pause() {
    let (send, frames) = mpsc::sync_channel(2);
    let accept_from = Instant::now();
    let feed = Feed {
        frames,
        accept_from,
        control: mpsc::channel().0,
    };
    for (issued, elapsed_ms) in [
        (accept_from - Duration::from_millis(1), 10),
        (accept_from, 20),
    ] {
        send.send((
            issued,
            Frame {
                elapsed_ms,
                ..Frame::default()
            },
        ))
        .unwrap();
    }
    assert_eq!(feed.next_frame().unwrap().elapsed_ms, 20);
    assert!(feed.next_frame().is_none());
}

struct State {
    prefs: Preferences,
    history: History,
    nav: timeline::Navigation,
    bar: timeline::Bar,
    bridge: Bridge,
    pause: gtk::Button,
    light: bool,
    stream: Option<Feed>,
    wake: futures_channel::mpsc::UnboundedSender<()>,
    painted: std::cell::Cell<Instant>,
    input: std::cell::Cell<Instant>,
    background: std::cell::Cell<bool>,
    paused: bool,
    canvases: Vec<(gtk::DrawingArea, Rc<RefCell<Pointer>>)>,
}
pub fn inside_workspace() -> bool {
    env::var("SC7_VITALS_INNER").as_deref() == Ok("1")
}

impl State {
    fn redraw(&self) {
        self.bar.sync(self);
        for (canvas, pointer) in &self.canvases {
            if let Ok(mut pointer) = pointer.try_borrow_mut() {
                pointer.mouse = None;
            }
            canvas.queue_draw();
        }
    }
    fn redraw_partner(&self) {
        for (area, pointer) in &self.canvases {
            if let Ok(ptr) = pointer.try_borrow() {
                if let Some(panel) = ptr.layout.device_plot() {
                    ptr.layout.redraw(area, panel);
                }
                ptr.layout.redraw_context(area);
            }
        }
    }

    fn toggle_pause(&mut self) {
        if let Some(feed) = &mut self.stream {
            while feed.frames.try_recv().is_ok() {}
            feed.accept_from = Instant::now();
            let _ = feed.control.send(Control::Pause(!self.paused));
            self.paused = !self.paused;
            self.reset_position();
        } else {
            self.live();
        }
    }

    fn seek(&mut self, time: u64) {
        if self.status() == "Live" {
            self.toggle_pause();
        }
        let _ = self.navigate(Action::Seek(time));
    }
    fn toggle_scale(&mut self) -> std::io::Result<()> {
        let mut p = self.prefs.clone();
        p.fixed_scale = !p.fixed_scale;
        p.save()?;
        self.prefs = p;
        Ok(())
    }
    fn activity(&self) {
        self.input.set(Instant::now());
        self.background(false);
    }

    fn background(&self, enabled: bool) {
        if self.background.replace(enabled) != enabled {
            if let Some(feed) = &self.stream {
                let _ = feed.control.send(Control::Background(enabled));
            }
        }
    }

    fn live(&mut self) {
        let (tx, rx) = mpsc::sync_channel(2);
        let interval = self.prefs.interval_ms;
        self.painted.set(Instant::now());
        self.input.set(Instant::now());
        self.background.set(false);
        let wake = self.wake.clone();
        let inventory = if self.prefs.economy { 1000 } else { 0 };
        let inference_ms = self.prefs.inference_ms.max(inventory);
        self.nav = timeline::Navigation::default();
        let endpoint = self.prefs.endpoint.clone();
        self.history = History::default();
        self.paused = false;
        let (control, commands) = mpsc::channel();
        self.stream = Some(Feed {
            frames: rx,
            accept_from: Instant::now(),
            control,
        });
        thread::spawn(move || {
            Sampler::run_live(
                endpoint,
                interval,
                inference_ms,
                inventory,
                commands,
                move |issued, frame| {
                    tx.send((issued, frame)).is_ok() && wake.unbounded_send(()).is_ok()
                },
            )
        });
    }
    fn refresh(&self, group: Refresh) {
        for (area, pointer) in &self.canvases {
            pointer.borrow().layout.refresh(area, group);
        }
    }
    fn status(&self) -> &'static str {
        if self.stream.is_none() {
            "Replay"
        } else if self.paused {
            "Paused"
        } else {
            "Live"
        }
    }
}
pub fn show(mut prefs: Preferences, history: History, opts: WindowOptions) -> Result<()> {
    prefs.prepare_dashboard();
    gtk::init()
        .map_err(|_| "Cannot connect to the desktop. Use --sample for headless operation.")?;
    glib::set_prgname(Some("dev.sc7labs.vitals"));
    glib::set_application_name("SC7Vitals");
    let app = gtk::Application::new(
        Some("dev.sc7labs.vitals"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    // Do not retain a large startup recording in the activation callback
    // after the user switches recordings or starts a fresh live session.
    let initial = RefCell::new(Some(history));
    app.connect_activate(move |app| {
        if let Some(history) = initial.take() {
            build_window(app, &prefs, &history, &opts);
        } else if let Some(win) = app.active_window() {
            win.present();
        }
    });
    app.run_with_args(&["sc7-vitals"]);
    Ok(())
}
pub struct WindowOptions {
    pub w: i32,
    pub h: i32,
    pub quit: Option<u32>,
    pub timings: bool,
    pub screenshot: Option<PathBuf>,
    pub recording: Option<PathBuf>,
    pub settings_at_start: bool,
}
fn build_window(
    app: &gtk::Application,
    prefs: &Preferences,
    history: &History,
    opts: &WindowOptions,
) {
    let WindowOptions {
        w,
        h,
        quit,
        timings,
        ref screenshot,
        ref recording,
        settings_at_start,
    } = *opts;
    let light = prefs.light();
    let win = ApplicationWindow::new(app);
    win.set_title("SC7Vitals");
    win.set_default_size(w, h);
    let head = gtk::HeaderBar::new();
    let tiled = inside_workspace();
    let pane = if tiled {
        view::Pane::Trends
    } else {
        view::Pane::Dashboard
    };
    head.set_show_close_button(!tiled);
    head.set_widget_name("vitals");
    // The brand already identifies the app. GTK's implicit title label still
    // reserves theme padding when the two sides meet during a narrow resize.
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_size_request(1, 1);
    head.set_custom_title(Some(&spacer));
    win.set_titlebar(Some(&head));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    let icon = gtk::gdk_pixbuf::Pixbuf::from_read(
        &include_bytes!("../assets/icons/dev.sc7labs.vitals.svg")[..],
    )
    .ok();
    win.set_icon(icon.as_ref());
    let logo = gtk::Image::from_pixbuf(
        icon.and_then(|a| a.scale_simple(30, 30, gtk::gdk_pixbuf::InterpType::Bilinear))
            .as_ref(),
    );
    let brand = gtk::Label::new(None);
    brand.set_markup("<b>SC7Vitals</b>\n<span size='small' alpha='75%'>by SC7Labs</span>");
    brand.set_xalign(0.0);
    row.add(&logo);
    row.add(&brand);
    let about = gtk::Button::new();
    about.add(&row);
    about.set_relief(gtk::ReliefStyle::None);
    about.set_tooltip_text(Some("About SC7Vitals by SC7Labs  ·  F1"));
    if let Some(accessible) = about.accessible() {
        accessible.set_name("About SC7Vitals by SC7Labs");
    }
    let parent = win.downgrade();
    about.connect_clicked(move |_| {
        if let Some(win) = parent.upgrade() {
            dialogs::about(&win);
        }
    });
    head.pack_start(&about);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    // A GTK title bar otherwise advertises the width of every control as a
    // hard window minimum. Sway tiles can shrink below that on a small output.
    let tools = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    tools.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
    tools.set_min_content_width(160);
    tools.set_propagate_natural_width(true);
    tools.add(&controls);
    head.pack_end(&tools);
    let focus = dialogs::combo(
        &[
            "Auto focus",
            "Overview",
            "Processor",
            "Graphics",
            "Memory",
            "Storage",
        ],
        FOCUSES.iter().position(|f| *f == prefs.focus).unwrap_or(0),
    );
    focus.set_tooltip_text(Some("Pin the main graph or follow workload changes"));
    let range = dialogs::combo(
        &["30 sec", "1 min", "5 min", "15 min"],
        RANGES
            .iter()
            .position(|s| *s == prefs.history_secs)
            .unwrap_or(1),
    );
    range.set_tooltip_text(Some("Graph and export history"));
    controls.add(&focus);
    controls.add(&range);
    let button = |name: &str, tip: &str| {
        let b = gtk::Button::from_icon_name(Some(name), gtk::IconSize::LargeToolbar);
        b.set_tooltip_text(Some(tip));
        b.set_relief(gtk::ReliefStyle::None);
        controls.add(&b);
        b
    };
    let pause = button(
        "media-playback-pause-symbolic",
        "Pause view or return to live  ·  Space",
    );
    let inspect = button(
        "view-list-symbolic",
        "Inspect counters and event history  ·  Ctrl+I",
    );
    let files = button(
        "folder-symbolic",
        if tiled {
            "Focus or reopen COSMIC Files  ·  Ctrl+F"
        } else {
            "Show captures in COSMIC Files  ·  Ctrl+F"
        },
    );
    let open = button("document-open-symbolic", "Open capture  ·  Ctrl+O");
    let save = button(
        "document-save-symbolic",
        "Save visible history in Documents  ·  Ctrl+S",
    );
    let export = button("security-high-symbolic", "Save redacted copy  ·  Ctrl+E");
    let sharing = gtk::Button::new();
    sharing.set_can_focus(false);
    if tiled {
        controls.add(&sharing);
        privacy::display(&sharing, Bridge::Waiting);
    }
    let settings = button("emblem-system-symbolic", "Settings  ·  Ctrl+,");
    let (wake, mut updates) = futures_channel::mpsc::unbounded();
    let state = Rc::new(RefCell::new(State {
        wake,
        painted: std::cell::Cell::new(Instant::now()),
        input: std::cell::Cell::new(Instant::now()),
        background: std::cell::Cell::new(false),
        prefs: prefs.clone(),
        pause: pause.clone(),
        nav: timeline::Navigation::new(recording.as_deref(), history),
        bar: timeline::Bar::new(),
        bridge: Bridge::Waiting,
        history: history.clone(),
        light,
        paused: false,
        stream: None,
        canvases: vec![],
    }));
    if history.frames.is_empty() {
        state.borrow_mut().live();
    }
    state.borrow().bar.connect(&state, &win);
    {
        let state = state.clone();
        let win = win.clone();
        sharing.connect_clicked(move |b| privacy::toggle(&state, &win, b));
    }
    set_play(&pause, state.borrow().status());
    let area = canvas(&win, &state, pane, timings);
    let mut windows = vec![win.clone()];
    if tiled {
        for (title, section) in [
            ("SC7Vitals System", view::Pane::System),
            // The Rack-style supervisor identifies this surface by its
            // original title. Its contents are now the resource panels.
            ("SC7Vitals Inference", view::Pane::Resources),
        ] {
            let unit = ApplicationWindow::new(app);
            unit.set_title(title);
            unit.set_decorated(false);
            unit.set_default_size(w / 2, h / 2);
            canvas(&unit, &state, section, timings);
            windows.push(unit);
        }
        workspace_stages(
            app,
            &windows,
            &state,
            &sharing,
            &settings,
            settings_at_start,
        );
    }
    for target in &windows {
        let state = state.clone();
        target.connect_event(move |_, event| {
            use gdk::EventType::*;
            if matches!(
                event.event_type(),
                MotionNotify | KeyPress | ButtonPress | Scroll
            ) {
                if let Ok(s) = state.try_borrow() {
                    s.activity();
                }
            }
            glib::Propagation::Proceed
        });
    }
    let css = gtk::CssProvider::new();
    if let Some(screen) = gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    style(&css, light);
    {
        let compact = [
            focus.clone().upcast::<gtk::Widget>(),
            range.clone().upcast(),
            inspect.clone().upcast(),
            open.clone().upcast(),
            brand.clone().upcast(),
            export.clone().upcast(),
        ];
        let update_controls = move |width| {
            for (widget, min) in compact.iter().zip(if tiled {
                [730, 600, 535, 565, 690, 460]
            } else {
                [830, 655, 580, 545, 495, 425]
            }) {
                widget.set_visible(width >= min);
            }
        };
        let previous = std::cell::Cell::new(0);
        win.connect_size_allocate(move |_, allocation| {
            let width = allocation.width();
            if previous.replace(width) != width {
                update_controls(width);
            }
        });
    }
    {
        let state = state.clone();
        let win = win.clone();
        inspect.connect_clicked(move |_| dialogs::details(&win, &state, Focus::Overview));
    }
    {
        let state = state.clone();
        let win = win.clone();
        let pause = pause.clone();
        let css = css.clone();
        let sharing = sharing.clone();
        settings.connect_clicked(move |button| {
            if !button.is_sensitive() {
                return;
            }
            button.set_sensitive(false);
            let before = state.borrow().prefs.share_clipboard;
            if dialogs::settings(&win, &state) {
                if before != state.borrow().prefs.share_clipboard {
                    privacy::request(&state, &sharing);
                }
                let light = state.borrow().light;
                let play = state.borrow().status();
                style(&css, light);
                set_play(&pause, play);
                for (area, _) in &state.borrow().canvases {
                    area.set_size_request(380, 300);
                }
                state.borrow().redraw();
            }
            button.set_sensitive(true);
        });
    }
    for (combo, is_focus) in [(&focus, true), (&range, false)] {
        let state = state.clone();
        let win = win.clone();
        combo.connect_changed(move |c| {
            if let Some(i) = c.active() {
                let saved = {
                    let mut s = state.borrow_mut();
                    if is_focus {
                        s.prefs.focus = FOCUSES[i as usize];
                    } else {
                        s.prefs.history_secs = RANGES[i as usize];
                    }
                    s.prefs.save()
                };
                if let Err(e) = saved {
                    dialogs::notice(&win, &e.to_string(), true);
                }
                state.borrow().redraw();
            }
        });
    }
    {
        let state = state.clone();
        pause.connect_clicked(move |b| {
            let mut s = state.borrow_mut();
            s.toggle_pause();
            let status = s.status();
            drop(s);
            set_play(b, status);
            state.borrow().redraw();
        });
    }
    {
        let state = state.clone();
        let win = win.clone();
        save.connect_clicked(move |_| privacy::export(&win, &state, false));
    }
    {
        let state = state.clone();
        let win = win.clone();
        export.connect_clicked(move |_| privacy::export(&win, &state, true));
    }
    {
        let win = win.clone();
        files.connect_clicked(move |_| {
            if inside_workspace() {
                println!("files");
                return;
            }
            if let Err(e) = dialogs::files() {
                dialogs::notice(&win, &e.to_string(), true);
            }
        });
    }
    let loader = Rc::new(RefCell::new(replay::Loader::default()));
    let spinner = gtk::Spinner::new();
    let open_image = open.image();
    let polling = Rc::new(std::cell::Cell::new(false));
    for target_window in &windows {
        let loader = loader.clone();
        let polling = polling.clone();
        let normal_image = open_image.clone();
        let loading_state = state.clone();
        let loading_pause = pause.clone();
        let parent = win.clone();
        let loading_button = open.clone();
        let spinner = spinner.clone();
        let win = target_window.clone();
        let replay = Rc::new(move |path: PathBuf| {
            loader.borrow_mut().open(path);
            loading_button.set_image(Some(&spinner));
            loading_button.set_tooltip_text(Some("Opening recording…"));
            spinner.start();
            if polling.replace(true) {
                return;
            }
            let polling = polling.clone();
            let loader = loader.clone();
            let open_image = normal_image.clone();
            let state = loading_state.clone();
            let pause = loading_pause.clone();
            let spinner = spinner.clone();
            let open = loading_button.clone();
            let feedback_window = parent.clone();
            glib::timeout_add_local(Duration::from_millis(25), move || {
                let loaded = loader.borrow_mut().poll();
                if let Some(result) = loaded {
                    polling.set(false);
                    spinner.stop();
                    open.set_image(open_image.as_ref());
                    open.set_tooltip_text(Some("Open capture  ·  Ctrl+O"));
                    match result {
                        Ok((history, path)) => {
                            let mut s = state.borrow_mut();
                            s.stream = None;
                            s.paused = false;
                            s.nav = timeline::Navigation::new(Some(&path), &history);
                            s.history = history;
                            drop(s);
                            set_play(&pause, "Replay");
                            state.borrow().redraw();
                        }
                        Err(error) => dialogs::notice(&feedback_window, &error.to_string(), true),
                    }

                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        });
        let paste = replay.clone();
        let feedback = win.clone();
        win.connect_key_press_event(move |_, event| {
            if event.keyval() != gdk::keys::constants::v
                || !event.state().contains(gdk::ModifierType::CONTROL_MASK)
            {
                return glib::Propagation::Proceed;
            }
            let action = paste.clone();
            let parent = feedback.clone();
            gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).request_uris(move |_, uris| {
                if let [uri] = uris {
                    if let Ok((path, None)) = glib::filename_from_uri(uri) {
                        action(path);
                        return;
                    }
                }
                dialogs::notice(
                    &parent,
                    "Copy a single local .sc7vitals document in Files first.",
                    true,
                );
            });
            glib::Propagation::Stop
        });
        let for_drop = replay.clone();
        let target = gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::empty(), 0);
        win.drag_dest_set(
            gtk::DestDefaults::MOTION | gtk::DestDefaults::HIGHLIGHT | gtk::DestDefaults::DROP,
            &[target],
            gdk::DragAction::COPY,
        );
        win.connect_drag_data_received(move |_, _, _, _, data, _, _| {
            if let [uri] = data.uris().as_slice() {
                if let Ok((path, None)) = glib::filename_from_uri(uri) {
                    for_drop(path);
                }
            }
        });
        if target_window != &windows[0] {
            continue;
        }
        open.connect_clicked(move |_| {
            let dialog = gtk::FileChooserNative::new(
                Some("Open SC7Vitals capture"),
                Some(&win),
                gtk::FileChooserAction::Open,
                Some("Open"),
                Some("Cancel"),
            );
            let filter = gtk::FileFilter::new();
            filter.add_pattern("*.sc7vitals");
            filter.set_name(Some("SC7Vitals captures"));
            dialog.add_filter(filter);
            if document::folder().exists() {
                dialog.set_current_folder(document::folder());
            }
            if dialog.run() == ResponseType::Accept {
                if let Some(path) = dialog.filename() {
                    replay(path);
                }
            }
        });
    }
    for target in &windows {
        let save = save.clone();
        let export = export.clone();
        let sharing = sharing.clone();
        let open = open.clone();
        let files = files.clone();
        let settings = settings.clone();
        let inspect = inspect.clone();
        let focus = focus.clone();
        let pause = pause.clone();
        let state = state.clone();
        target.connect_key_press_event(move |parent, e| {
            use gdk::keys::constants as key;
            let ctrl = e.state().contains(gdk::ModifierType::CONTROL_MASK);
            let shift = e.state().contains(gdk::ModifierType::SHIFT_MASK);
            if ctrl && shift && matches!(e.keyval(), key::C | key::c) && inside_workspace() {
                sharing.emit_clicked();
                return glib::Propagation::Stop;
            }
            if !ctrl && state.borrow().status() != "Live" {
                let action = match e.keyval() {
                    key::Left | key::KP_Left => Some(Action::Back),
                    key::Right | key::KP_Right => Some(Action::Forward),
                    key::Home => Some(Action::Seek(0)),
                    key::End => Some(Action::Last),
                    key::b | key::B => Some(Action::Bookmark),
                    key::bracketleft => Some(Action::Previous),
                    key::bracketright => Some(Action::Next),
                    _ => None,
                };
                if let Some(action) = action {
                    timeline::perform(&state, parent, action);
                    return glib::Propagation::Stop;
                }
            }
            if ctrl {
                if let Some(n) = e
                    .keyval()
                    .to_unicode()
                    .and_then(|ch| ch.to_digit(10))
                    .filter(|n| *n < FOCUSES.len() as u32)
                {
                    focus.set_active(Some(n));
                    return glib::Propagation::Stop;
                }
            }
            match (ctrl, e.keyval()) {
                (false, key::F1) => dialogs::about(parent),
                (true, key::e) => export.emit_clicked(),
                (true, key::l) => events::show(parent, &state),
                (true, key::g) => toggle_scale(parent, &state),
                (true, key::t) => dialogs::thermal_history(parent, &state),
                (true, key::s) => save.emit_clicked(),
                (true, key::o) => open.emit_clicked(),
                (true, key::f) => files.emit_clicked(),
                (true, key::comma) => settings.emit_clicked(),
                (true, key::i) => inspect.emit_clicked(),
                (false, key::space) => pause.emit_clicked(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
    }
    {
        let state = Rc::downgrade(&state);
        glib::MainContext::default().spawn_local(async move {
            while updates.next().await.is_some() {
                let Some(state) = state.upgrade() else {
                    break;
                };
                let mut s = state.borrow_mut();
                if !s.paused {
                    while let Some(f) = s.stream.as_ref().and_then(Feed::next_frame) {
                        let refresh = f.refresh;
                        if timings {
                            eprintln!(
                                "sample_ms={} refresh={refresh:?} timeouts={} delayed={}",
                                f.elapsed_ms,
                                f.delayed.len(),
                                f.delayed.join(",")
                            );
                        }
                        s.history.add(f);
                        if s.prefs.economy {
                            let range = s.prefs.history_secs;
                            s.history.trim_to(range);
                        }
                        if let Some(first) = s.history.frames.front().map(|f| f.elapsed_ms) {
                            s.nav.prune(first);
                        }
                        s.refresh(refresh);
                    }
                    if s.prefs.interval_ms < 1000 {
                        let hidden = s.painted.get().elapsed() > Duration::from_secs(3);
                        let idle = s.prefs.idle_sampling
                            && s.input.get().elapsed() >= Duration::from_secs(60);
                        s.background(hidden || idle);
                    }
                }
            }
        });
    }
    {
        let state = state.clone();
        glib::timeout_add_seconds_local(3, move || {
            let light = state.borrow().prefs.light();
            if light != state.borrow().light {
                state.borrow_mut().light = light;
                style(&css, light);
                state.borrow().redraw();
            }
            glib::ControlFlow::Continue
        });
    }
    if let Some(sec) = quit {
        let app = app.clone();
        glib::timeout_add_seconds_local_once(sec, move || app.quit());
    }
    win.show_all();
    state.borrow().redraw();
    area.grab_focus();
    if settings_at_start && !tiled {
        glib::idle_add_local_once(move || settings.emit_clicked());
    }
    if let Some(path) = screenshot.clone() {
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            if let Err(e) = window_snapshot(&win, &path) {
                eprintln!("Window capture failed: {e}");
            }
        });
    }
}

#[derive(Default)]
struct Pointer {
    mouse: Option<(f64, f64)>,
    keyboard: Option<Focus>,
    layout: view::Layout,
}

fn toggle_scale(win: &ApplicationWindow, state: &Shared) {
    let result = state.borrow_mut().toggle_scale();
    if let Err(e) = result {
        dialogs::notice(win, &e.to_string(), true);
    }
    state.borrow().redraw();
}

fn canvas(
    win: &ApplicationWindow,
    state: &Shared,
    pane: view::Pane,
    timings: bool,
) -> gtk::DrawingArea {
    let pointer = Rc::new(RefCell::new(Pointer::default()));
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let area = gtk::DrawingArea::new();
    area.set_can_focus(true);
    area.set_widget_name("telemetry");
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_size_request(380, 300);
    scroll.add(&area);
    if matches!(pane, view::Pane::Dashboard | view::Pane::Trends) {
        let stack = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.pack_start(&state.borrow().bar.row, false, false, 0);
        stack.pack_start(&scroll, true, true, 0);
        win.add(&stack);
    } else {
        win.add(&scroll);
    }
    state
        .borrow_mut()
        .canvases
        .push((area.clone(), pointer.clone()));
    {
        let area = area.clone();
        let state = state.clone();
        // GTK ignores size requests made while allocating the child. Coalesce
        // allocations and recompute from the final viewport after the layout pass.
        let pending = Rc::new(std::cell::Cell::new(false));
        scroll.connect_size_allocate(move |viewport, _| {
            if pending.replace(true) {
                return;
            }
            let viewport = viewport.clone();
            let state = state.clone();
            let area = area.clone();
            let pending = pending.clone();

            glib::idle_add_local_once(move || {
                pending.set(false);
                let width = viewport.allocated_width();

                let l = pane.layout(width, viewport.allocated_height(), &state.borrow().prefs);
                if area.height_request() != l.height {
                    area.set_size_request(380, l.height);
                }
            });
        });
    }
    {
        let pointer = pointer.clone();
        let state = state.clone();
        area.connect_draw(move |a, c| {
            let start = Instant::now();
            let s = state.borrow();
            s.painted.set(start);
            if !s.prefs.idle_sampling || s.input.get().elapsed() < Duration::from_secs(60) {
                s.background(false);
            }
            let mut pointer = pointer.borrow_mut();
            let w = a.allocated_width();
            let h = a.allocated_height();
            pointer.layout = pane.layout(w, h, &s.prefs);
            let hover = pointer.mouse.or_else(|| {
                if s.prefs.core_tiles || pointer.layout.device_plot().is_none() {
                    return None;
                }
                s.canvases.iter().find_map(|(_, other)| {
                    let source = other.try_borrow().ok()?;
                    pointer.layout.linked_cursor(&source.layout, source.mouse?)
                })
            });
            let history = s.visible();
            let time = pointer
                .layout
                .pointed_time(hover, history, &s.prefs)
                .or_else(|| {
                    s.canvases.iter().find_map(|(_, p)| {
                        let other = p.try_borrow().ok()?;
                        other.layout.pointed_time(other.mouse, history, &s.prefs)
                    })
                });
            view::draw(
                c,
                &pointer.layout,
                history,
                &s.prefs,
                s.light,
                view::Inspection {
                    mouse: hover,
                    time,
                    keyboard: pointer.keyboard,
                },
                if s.status() == "Live" && s.background.get() {
                    "Idle"
                } else {
                    s.status()
                },
            );
            if timings {
                eprintln!(
                    "paint_us={} width={w} height={h} pane={pane:?} frame_ms={}",
                    start.elapsed().as_micros(),
                    history.last().map_or(0, |f| f.elapsed_ms)
                );
            }
            glib::Propagation::Stop
        });
    }
    {
        use gtk::atk::prelude::AtkObjectExt;
        if let Some(accessible) = area.accessible() {
            accessible.set_name("SC7Vitals graphs");
            accessible.set_description(
                "F6 cycles through the panels. Enter opens readings. Control L opens alerts.",
            );
        }
        let pointer = pointer.clone();
        let state = state.clone();
        let win = win.clone();
        let scroll = scroll.clone();
        area.connect_key_press_event(move |a, event| {
            if let Ok(s) = state.try_borrow() {
                s.activity();
            }
            use gdk::keys::constants as key;
            let mut ptr = pointer.borrow_mut();
            let code = event.keyval();
            if code == key::F6 && !ptr.layout.panels.is_empty() {
                let len = ptr.layout.panels.len();
                let backward = event.state().contains(gdk::ModifierType::SHIFT_MASK);
                let index = ptr
                    .layout
                    .panels
                    .iter()
                    .position(|(f, _)| Some(*f) == ptr.keyboard);
                let next = match (index, backward) {
                    (Some(i), true) => (i + len - 1) % len,
                    (Some(i), false) => (i + 1) % len,
                    (None, true) => len - 1,
                    (None, false) => 0,
                };
                let (f, r) = ptr.layout.panels[next];
                ptr.keyboard = Some(f);
                let k = ptr.layout.scale;
                drop(ptr);
                scroll.vadjustment().clamp_page(r.y * k, (r.y + r.h) * k);
                if let Some(accessible) = a.accessible() {
                    let s = state.borrow();
                    accessible.set_name(&view::details::summary(s.visible(), f, pane, &s.prefs));
                }
                a.queue_draw();
                return glib::Propagation::Stop;
            }
            if let Some(f) = ptr.keyboard {
                if code == key::Escape {
                    ptr.keyboard = None;
                    a.queue_draw();
                    return glib::Propagation::Stop;
                }
                if matches!(code, key::Return | key::KP_Enter) {
                    drop(ptr);
                    if f == Focus::Auto && pane == view::Pane::System {
                        dialogs::thermal_history(&win, &state);
                    } else {
                        dialogs::details(&win, &state, f);
                    }
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
    }
    area.add_events(
        gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::LEAVE_NOTIFY_MASK
            | gdk::EventMask::BUTTON_PRESS_MASK,
    );
    {
        let pointer = pointer.clone();
        let state = state.clone();
        area.connect_motion_notify_event(move |a, e| {
            if let Ok(s) = state.try_borrow() {
                s.activity();
            }
            let Ok(mut pointer) = pointer.try_borrow_mut() else {
                return glib::Propagation::Proceed;
            };
            let (x, y) = e.position();
            if pointer.keyboard.take().is_some() {
                a.queue_draw();
            }
            let l = &pointer.layout;
            let at = l.hit(x, y);
            let last = pointer.mouse.and_then(|(x, y)| l.hit(x, y));
            let plot = l.plot.contains(x / l.scale, y / l.scale);
            let was = pointer
                .mouse
                .is_some_and(|(x, y)| l.plot.contains(x / l.scale, y / l.scale));
            // Both device cursors snap to a sample. Vertical motion within
            // that sample leaves the graphs, rankings and heat grid identical.
            if plot && was && l.device_plot().is_some() {
                if let Ok(s) = state.try_borrow() {
                    let time = |pos| l.pointed_time(pos, s.visible(), &s.prefs);
                    if time(pointer.mouse) == time(Some((x, y))) {
                        pointer.mouse = Some((x, y));
                        return glib::Propagation::Proceed;
                    }
                }
            }
            // Restrict pointer damage to panels whose border or cursor changed.
            if at != last {
                if let Some(panel) = last {
                    l.redraw(a, panel);
                }
                if let Some(panel) = at {
                    l.redraw(a, panel);
                }
            } else if plot != was
                || plot
                    && pointer
                        .mouse
                        .is_none_or(|(old_x, _)| (old_x - x).abs() > 1.0)
            {
                l.redraw(a, at.unwrap_or(Focus::Overview));
            }
            if plot || was {
                l.redraw_context(a);
                if let Ok(s) = state.try_borrow() {
                    s.redraw_partner();
                }
            }
            pointer.mouse = Some((x, y));
            glib::Propagation::Proceed
        });
    }
    {
        let pointer = pointer.clone();
        let state = state.clone();
        area.connect_leave_notify_event(move |a, _| {
            if let Ok(mut pointer) = pointer.try_borrow_mut() {
                if let Some((x, y)) = pointer.mouse.take() {
                    if let Ok(s) = state.try_borrow() {
                        s.redraw_partner();
                    }
                    pointer.layout.redraw_context(a);
                    if let Some(panel) = pointer.layout.hit(x, y) {
                        pointer.layout.redraw(a, panel);
                    }
                }
            }
            glib::Propagation::Proceed
        });
    }
    {
        let state = state.clone();
        let win = win.clone();
        area.connect_button_press_event(move |a, event| {
            if let Ok(s) = state.try_borrow() {
                s.activity();
            }
            a.grab_focus();
            let (x, y) = event.position();
            let target = pointer.borrow();
            let hit = target.layout.hit(x, y);
            let events = target.layout.events_hit(x, y);
            let scale = target.layout.scale_hit(x, y);
            let sample = {
                let s = state.borrow();
                target
                    .layout
                    .pointed_time(Some((x, y)), s.visible(), &s.prefs)
            };
            drop(target);
            if event.button() == 1 && events {
                events::show(&win, &state);
                return glib::Propagation::Stop;
            }
            if event.button() == 1 && scale {
                toggle_scale(&win, &state);
                return glib::Propagation::Stop;
            }
            if event.button() == 1 && event.state().contains(gdk::ModifierType::SHIFT_MASK) {
                if let Some(t) = sample {
                    let mut s = state.borrow_mut();
                    s.seek(t);
                    let status = s.status();
                    let pause = s.pause.clone();
                    drop(s);
                    set_play(&pause, status);
                    state.borrow().redraw();
                    return glib::Propagation::Stop;
                }
            }
            if let Some(f) = hit.filter(|_| event.button() == 1) {
                if f == Focus::Auto && pane == view::Pane::System {
                    dialogs::thermal_history(&win, &state);
                } else {
                    dialogs::details(&win, &state, f);
                }
            }
            glib::Propagation::Stop
        });
    }
    area
}

// A single GTK process owns all three windows. The supervisor sends a stage
// only after the previous toplevel was placed and the next split is prepared.
fn workspace_stages(
    app: &gtk::Application,
    windows: &[ApplicationWindow],
    state: &Shared,
    button: &gtk::Button,
    settings: &gtk::Button,
    settings_at_start: bool,
) {
    let settings = settings.clone();
    let state = state.clone();
    let button = button.clone();
    let (tx, mut rx) = futures_channel::mpsc::unbounded();
    thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(std::result::Result::ok) {
            if tx.unbounded_send(line).is_err() {
                break;
            }
        }
    });
    let app = app.clone();
    let system = windows[1].clone();
    let inference = windows[2].clone();
    glib::MainContext::default().spawn_local(async move {
        while let Some(name) = rx.next().await {
            match name.as_str() {
                "system" => system.show_all(),
                "inference" => {
                    inference.show_all();
                }
                "settings" | "ready" if name == "settings" || settings_at_start => {
                    let settings = settings.clone();
                    glib::idle_add_local_once(move || settings.emit_clicked());
                }
                _ if name.starts_with("clipboard ") => {
                    let mode = match name.as_str() {
                        "clipboard on" => Bridge::On,
                        "clipboard off" => Bridge::Off,
                        _ => Bridge::Error,
                    };
                    state.borrow_mut().bridge = mode;
                    privacy::display(&button, mode);
                }
                _ => (),
            }
        }
        app.quit();
    });
}

fn window_snapshot(win: &ApplicationWindow, path: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let surf = cairo::ImageSurface::create(
        cairo::Format::ARgb32,
        win.allocated_width(),
        win.allocated_height(),
    )?;
    let c = cairo::Context::new(&surf)?;
    win.draw(&c);
    c.status()?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    surf.write_to_png(&mut file)?;
    Ok(())
}
fn set_play(button: &gtk::Button, status: &str) {
    let (icon, tip) = match status {
        "Replay" => {
            button.set_image(Some(&gtk::Label::new(Some("Go live"))));
            button.set_tooltip_text(Some(
                "Leave this recording and start a new live history  ·  Space",
            ));
            return;
        }
        "Paused" => ("media-playback-start-symbolic", "Resume sampling  ·  Space"),
        _ => ("media-playback-pause-symbolic", "Pause sampling  ·  Space"),
    };
    button.set_tooltip_text(Some(tip));
    button.set_image(Some(&gtk::Image::from_icon_name(
        Some(icon),
        gtk::IconSize::LargeToolbar,
    )));
}
fn style(css: &gtk::CssProvider, light: bool) {
    let (bg, ink, button, hover) = if light {
        ("#ffffff", "#152132", "#edf2f7", "#dce4ee")
    } else {
        ("#131a24", "#eff5fc", "#212c3b", "#314157")
    };
    let (accent, subtle, alert) = if light {
        ("#007369", "#455871", "#b12437")
    } else {
        ("#49e6c3", "#abbdd1", "#ff939d")
    };
    let rules=format!("#vitals {{background: {bg};color: {ink};padding: 4px 9px; border: 0; border-bottom: 1px solid {button};}}
        #vitals-dialog, #vitals-dialog .dialog-action-box {{background:{bg};color:{ink};}}
        #vitals-dialog label {{color:{ink};text-shadow:none;}}
        #vitals-dialog button, #vitals-dialog entry {{background:{button}; color:{ink}; border:1px solid {hover};box-shadow:none; border-radius:7px;}}
        #vitals-dialog button:hover, #vitals-dialog button:focus {{background:{hover};}}
        #vitals-dialog #section-title {{color:{accent};font-size:14px;font-weight:bold;}}
        #vitals-dialog textview, #vitals-dialog textview text {{background:{bg};color:{ink};}}
        #vitals-dialog checkbutton check {{border:1px solid {subtle}; background:{button}; color:{bg};}}
        #vitals-dialog checkbutton check:checked {{background:{accent};border-color:{accent};}}
        #vitals-dialog checkbutton:disabled label {{color:{subtle};}}
        #event-log {{background:{bg};color:{ink};}}
        #event-log label {{color:{ink};text-shadow:none;}}
        #event-log #event-time {{font-family:monospace;}}
        #event-log button {{background:{button};border:0;box-shadow:none;padding:7px;}}
        #event-log button:hover {{background:{hover};}}
        #event-log button.alert label {{color:{alert};}}
        #thermal-history, #thermal-history .dialog-action-box {{background: {bg};color: {ink};}}
        #thermal-history label {{color: {ink};text-shadow:none;}}
        #thermal-history button {{background: {button};border:0;box-shadow:none;}}
        #thermal-history button:hover {{background: {hover};}}
        #vitals button {{color: {ink};background: transparent;box-shadow: none;border: 0;border-radius: 7px;padding: 4px;min-width: 24px; min-height: 24px;}}
        #vitals combobox button {{background: {button}; padding: 4px 9px;}}
        #vitals button.sharing {{ background:{button}; }} #vitals button.sharing label {{color:{accent};font-size:12px;}}
        #timeline {{ background:{bg}; color:{ink}; padding: 1px 12px 4px; }}
        #timeline label {{color:{ink}; text-shadow:none; font-size:12px;}}
        #timeline #elapsed {{font-family:monospace;color:{subtle};}}
        #timeline scale {{padding:4px 8px;}}
        #timeline scale trough {{min-height:4px; background:{hover};border:none;}}
        #timeline scale highlight {{background:{accent};border:none;}}
        #timeline scale slider {{border-radius:10px;background:{accent}; border:2px solid {bg};min-width:12px;min-height:12px;box-shadow:none;}}
        #timeline scale slider:hover {{border-color:{ink};}}
        #timeline scale marks indicator {{color:#e9a447;}}
        #timeline button {{background:{button}; color:{ink}; border:0;box-shadow:none; padding:2px 6px; min-height:22px;min-width:20px;}}
        #timeline button:hover {{background:{hover};}}
        #timeline button label {{font-weight:bold; font-size:15px;}}
        #vitals button:hover {{background:{hover};}} #vitals label {{color: {ink}; text-shadow:none;}}");
    if let Err(e) = css.load_from_data(rules.as_bytes()) {
        eprintln!("Theme error: {e}");
    }
}
