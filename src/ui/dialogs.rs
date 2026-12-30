use super::*;

pub(super) fn about(win: &ApplicationWindow) {
    let dialog = gtk::AboutDialog::new();
    dialog.set_transient_for(Some(win));
    dialog.set_modal(true);
    dialog.set_program_name("SC7Vitals");
    dialog.set_version(Some(env!("CARGO_PKG_VERSION")));
    dialog.set_comments(Some("Native Linux & AI telemetry.\nby SC7Labs"));
    dialog.set_website(Some("https://sc7labs.dev"));
    dialog.set_website_label(Some("sc7labs.dev"));
    dialog.set_copyright(Some("© 2026 SC7Labs"));
    dialog.set_license_type(gtk::License::MitX11);
    dialog.set_logo_icon_name(Some("dev.sc7labs.vitals"));
    dialog.connect_response(|d, _| d.close());
    dialog.show();
}

pub(super) fn combo(items: &[&str], selected: usize) -> gtk::ComboBoxText {
    let widget = gtk::ComboBoxText::new();
    for item in items {
        widget.append_text(item);
    }
    widget.set_active(Some(selected as u32));
    widget
}
pub(super) fn notice(win: &ApplicationWindow, msg: &str, error: bool) {
    let d = gtk::MessageDialog::new(
        Some(win),
        DialogFlags::MODAL,
        if error {
            gtk::MessageType::Error
        } else {
            gtk::MessageType::Info
        },
        gtk::ButtonsType::Close,
        msg,
    );
    d.connect_response(|d, _| d.close());
    d.show_all();
}
pub(super) fn files() -> Result<()> {
    let dir = document::folder();
    std::fs::create_dir_all(&dir)?;
    let opener = if Path::new("/usr/bin/cosmic-files").exists() {
        "/usr/bin/cosmic-files"
    } else {
        "/usr/bin/xdg-open"
    };
    let mut command = std::process::Command::new(opener);
    // Show the saved folder on the host without replacing the working folder
    // in the top-right pane or tiling a fifth client inside the workspace.
    if inside_workspace() {
        command.env(
            "WAYLAND_DISPLAY",
            env::var_os("SC7_VITALS_PARENT").ok_or("Host display unavailable")?,
        );
        if let Some(parent) = env::var_os("SC7_VITALS_PARENT_IPC") {
            command.env("SWAYSOCK", parent);
        } else {
            command.env_remove("SWAYSOCK");
        }
        for key in [
            "SC7_VITALS_INNER",
            "SC7_VITALS_PARENT",
            "SC7_VITALS_PARENT_IPC",
        ] {
            command.env_remove(key);
        }
    }
    let mut process = command.arg(dir).spawn()?;
    thread::spawn(move || {
        let _ = process.wait();
    });
    Ok(())
}
pub(super) fn details(win: &ApplicationWindow, state: &Shared, select: Focus) {
    let d = gtk::Dialog::with_buttons(
        Some("SC7Vitals   /   Sample details"),
        Some(win),
        DialogFlags::MODAL,
        &[("Close", ResponseType::Close)],
    );
    d.set_widget_name("vitals-dialog");
    let s = state.borrow();
    let contents = view::details::report(s.visible(), select, &s.prefs);
    drop(s); // Presenting a dialog can synchronously send a leave event.
    let text = gtk::TextView::new();
    text.set_monospace(true);
    text.set_editable(false);
    text.set_cursor_visible(false);
    text.set_left_margin(18);
    text.set_right_margin(18);
    text.set_top_margin(18);
    text.set_bottom_margin(18);
    text.set_pixels_below_lines(3);
    text.buffer().unwrap().set_text(&contents);
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.add(&text);
    scroll.set_vexpand(true);
    d.content_area().add(&scroll);
    d.set_default_size(740, 550);
    show_readings(&d);
}

fn show_readings(d: &gtk::Dialog) {
    d.set_default_response(ResponseType::Close);
    d.connect_key_press_event(|dialog, event| {
        if event.keyval() == gdk::keys::constants::Escape {
            dialog.response(ResponseType::Close);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    d.connect_response(|d, _| d.close());
    d.show_all();
}

pub(super) fn settings(win: &ApplicationWindow, state: &Shared) -> bool {
    let d = gtk::Dialog::with_buttons(
        Some("SC7Vitals   /   Settings"),
        Some(win),
        DialogFlags::MODAL,
        &[
            ("Cancel", ResponseType::Cancel),
            ("Apply", ResponseType::Apply),
        ],
    );
    d.set_widget_name("vitals-dialog");
    // Keep Cancel and Apply reachable on small displays even when the
    // optional resource controls are expanded, and honor Escape in combos.
    d.connect_key_press_event(|dialog, event| {
        if event.keyval() == gdk::keys::constants::Escape {
            dialog.response(ResponseType::Cancel);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let usable = win
        .window()
        .and_then(|w| w.display().monitor_at_window(&w))
        .map_or(640, |monitor| {
            (monitor.workarea().height() - 140).clamp(260, 800)
        });
    scroll.set_max_content_height(usable);
    scroll.set_propagate_natural_height(true);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    scroll.add(&body);
    d.content_area().pack_start(&scroll, true, true, 0);
    body.set_border_width(15);
    let mut p = state.borrow().prefs.clone();
    let redacted = document::is_redacted(&state.borrow().history);
    let themes = [Theme::System, Theme::Dark, Theme::Light];
    let theme = combo(
        &["COSMIC appearance", "Dark", "Light"],
        themes.iter().position(|t| *t == p.theme).unwrap_or(0),
    );
    let intervals = sc7_vitals::config::INTERVALS;
    let interval = combo(
        &[
            "All 50 ms  ·  20 Hz",
            "All 100 ms  ·  10 Hz",
            "Graphs 0.3 s · Other 0.5 s",
            "All 0.5 s",
            "All 1 second",
            "All 2 seconds",
            "All 5 seconds",
        ],
        intervals
            .iter()
            .position(|v| *v == p.interval_ms)
            .unwrap_or(2),
    );
    let gpu = combo(&["Automatic"], 0);
    let mut ids = vec![String::new()];
    if let Some(f) = state.borrow().history.last() {
        for g in &f.gpus {
            gpu.append_text(&g.name);
            ids.push(g.id.clone());
        }
    }
    gpu.set_active(Some(
        ids.iter().position(|v| *v == p.gpu_id).unwrap_or(0) as u32
    ));
    let pair = |name: &str, widget: &gtk::ComboBoxText| {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 25);
        row.pack_start(&gtk::Label::new(Some(name)), false, false, 0);
        row.pack_end(widget, false, false, 0);
        body.add(&row);
    };
    pair("Appearance", &theme);
    pair("Refresh", &interval);
    pair("Primary GPU", &gpu);
    if redacted {
        gpu.set_sensitive(false);
        gpu.set_tooltip_text(Some(
            "GPU identifiers in this copy are aliases. Live selection is preserved.",
        ));
    }
    let note = |text: &str| {
        let label = gtk::Label::new(Some(text));
        label.set_xalign(0.);
        body.add(&label);
    };
    let section = |title: &str| {
        let label = gtk::Label::new(Some(title));
        label.set_widget_name("section-title");
        label.set_xalign(0.);
        label.set_margin_top(3);
        body.add(&label);
    };
    section("Dashboard panels");
    let grid = gtk::Grid::new();
    grid.set_row_spacing(4);
    grid.set_column_spacing(12);
    let mut checks = vec![];
    for (i, section) in PANELS.iter().enumerate() {
        let label = if *section == Focus::Inference {
            "Inference on focus".to_owned()
        } else {
            format!("{section:?}")
        };
        let check = gtk::CheckButton::with_label(&label);
        check.set_active(!p.hidden.contains(section));
        grid.attach(&check, i as i32 % 3, i as i32 / 3, 1, 1);
        checks.push(check);
    }
    body.add(&grid);
    let tiles = gtk::CheckButton::with_label("Use a per-core heatmap in place of the CPU graph");
    tiles.set_active(p.core_tiles);
    body.add(&tiles);
    let fixed = gtk::CheckButton::with_mnemonic("Use a _fixed 0–100% scale on CPU and GPU graphs");
    fixed.set_active(p.fixed_scale);
    body.add(&fixed);
    let clipboard =
        gtk::CheckButton::with_mnemonic("Share the desktop _clipboard with the Files workspace");
    clipboard.set_active(p.share_clipboard && !privacy::forced_off());
    clipboard.set_sensitive(!privacy::forced_off());
    if privacy::forced_off() {
        clipboard.set_tooltip_text(Some("Disabled by SC7_VITALS_NO_CLIPBOARD"));
    } else {
        clipboard.set_tooltip_text(Some("Allow copying between this workspace and your desktop. Files stays open when disabled."));
    }
    body.add(&clipboard);
    let boot = gtk::CheckButton::with_mnemonic("Start at _boot (when I sign in to my desktop)");
    let login = LoginEntry::current().and_then(|entry| {
        let enabled = entry.enabled()?;
        Ok((entry, enabled))
    });
    match &login {
        Ok((_, enabled)) => boot.set_active(*enabled),
        Err(reason) => {
            boot.set_sensitive(false);
            boot.set_tooltip_text(Some(&reason.to_string()));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if boot.is_sensitive() {
            boot.set_tooltip_text(Some(&format!(
                "{}\nUses your saved refresh, clipboard and inference settings at sign-in.",
                exe.display()
            )));
        }
    }
    body.add(&boot);
    section("Local inference source");
    let src = gtk::Entry::new();
    src.set_placeholder_text(Some("Off   ·   Loopback URL or absolute JSON path"));
    src.set_text(&p.endpoint);
    body.add(&src);
    let ai_rates = sc7_vitals::config::AI_INTERVALS;
    let ai = combo(
        &[
            "Follow panels",
            "500 ms",
            "1 second",
            "2 seconds",
            "5 seconds",
        ],
        ai_rates
            .iter()
            .position(|ms| *ms == p.inference_ms)
            .unwrap_or(0),
    );
    pair("AI polling minimum", &ai);
    let advanced = gtk::Expander::new(Some("Files folder and resource use"));
    let extra = gtk::Box::new(gtk::Orientation::Vertical, 5);
    let files = gtk::Entry::new();
    files.set_placeholder_text(Some("Files folder on next start   ·   Blank for Home"));
    files.set_tooltip_text(Some(
        "Absolute folder for the top-right Files pane on the next launch",
    ));
    files.set_text(&p.files_path);
    extra.add(&files);
    let economy = gtk::CheckButton::with_label("Economy   ·   Keep only the selected live range");
    economy.set_active(p.economy);
    extra.add(&economy);
    let explanation = gtk::Label::new(Some("CPU and GPU graphs keep the selected rate.\nOther panels ≥ 500 ms. AI and inventory ≥ 1 s."));
    explanation.set_xalign(0.);
    extra.add(&explanation);
    let idle = gtk::CheckButton::with_label("Slow to 1 Hz after 60 s without dashboard input");
    idle.set_active(p.idle_sampling);
    extra.add(&idle);
    advanced.add(&extra);
    body.add(&advanced);
    let info = gtk::Label::new(None);
    info.set_xalign(0.);
    body.add(&info);
    let update = {
        let ai = ai.downgrade();
        let economy = economy.downgrade();
        let interval = interval.downgrade();
        let src = src.downgrade();
        move || {
            let (Some(ai), Some(interval), Some(src)) =
                (ai.upgrade(), interval.upgrade(), src.upgrade())
            else {
                return;
            };
            let period = intervals[interval.active().unwrap_or(2) as usize];
            let base = if period == 300 || economy.upgrade().is_some_and(|w| w.is_active()) {
                period.max(500)
            } else {
                period
            };
            let poll = ai_rates[ai.active().unwrap_or(0) as usize]
                .max(if economy.upgrade().is_some_and(|w| w.is_active()) {
                    1000
                } else {
                    0
                })
                .max(base)
                .div_ceil(base)
                * base;
            let source = src.text();
            let text = if source.trim().is_empty() {
                "Inference off   ·   Use a local URL or a file".into()
            } else if source.trim().starts_with('/') {
                format!("Local report   ·   Read every {poll} ms")
            } else {
                let n = if source.trim().ends_with("/v1/models") {
                    1.
                } else {
                    2.
                };
                format!(
                    "Every {poll} ms   ·   Up to {:.1} HTTP requests/s",
                    n * 1000. / poll as f64
                )
            };
            info.set_text(&text);
        }
    };
    update();
    let update = Rc::new(update);
    for combo in [&interval, &ai] {
        let update = update.clone();
        combo.connect_changed(move |_| update());
    }
    let update_economy = update.clone();
    economy.connect_toggled(move |_| update_economy());
    src.connect_changed(move |_| update());
    note("Some servers reset averages on read. Blank disables AI.\nChanging source or timing clears live history.");
    let error = gtk::Label::new(None);
    error.set_line_wrap(true);
    error.set_max_width_chars(54);
    error.set_no_show_all(true);
    error.connect_label_notify(|w| w.set_visible(!w.text().is_empty()));
    body.add(&error);
    d.show_all();
    theme.grab_focus();
    let mut success = false;
    while d.run() == ResponseType::Apply {
        p.files_path = files.text().to_string();
        if !sc7_vitals::config::valid_folder(&p.files_path)
            || (!p.files_path.is_empty()
                && p.files_path != state.borrow().prefs.files_path
                && !Path::new(&p.files_path).is_dir())
        {
            error.set_text("Choose an existing absolute Files folder or leave it blank.");
            advanced.set_expanded(true);
            continue;
        }
        p.economy = economy.is_active();
        p.idle_sampling = idle.is_active();
        p.core_tiles = tiles.is_active();
        p.fixed_scale = fixed.is_active();
        if !privacy::forced_off() {
            p.share_clipboard = clipboard.is_active();
        }
        p.inference_ms = ai_rates[ai.active().unwrap_or(0) as usize];
        p.endpoint = src.text().trim().to_string();
        if !sc7_vitals::inference::valid_endpoint(&p.endpoint) {
            error.set_text("Choose a loopback endpoint or an absolute path.");
            continue;
        }
        p.theme = themes[theme.active().unwrap_or(0) as usize];
        p.interval_ms = intervals[interval.active().unwrap_or(0) as usize];
        if !redacted {
            p.gpu_id = ids[gpu.active().unwrap_or(0) as usize].clone();
        }
        p.hidden = PANELS
            .iter()
            .zip(&checks)
            .filter_map(|(k, b)| (!b.is_active()).then_some(*k))
            .collect();
        let change = login
            .as_ref()
            .ok()
            .filter(|(_, before)| *before != boot.is_active());
        if let Some((entry, _)) = change {
            if let Err(e) = entry.set(boot.is_active()) {
                error.set_text(&format!("Unable to change startup. {e}"));
                continue;
            }
        }
        if let Err(e) = p.save() {
            if let Some((entry, before)) = change {
                if entry.set(*before).is_err() {
                    error.set_text("Could not save settings or restore startup. Reopen Settings.");
                    continue;
                }
            }
            error.set_text(&e.to_string());
            continue;
        }
        let mut s = state.borrow_mut();
        let restart = s.stream.is_some()
            && (s.prefs.endpoint != p.endpoint
                || s.prefs.interval_ms != p.interval_ms
                || s.prefs.economy != p.economy
                || s.prefs.inference_ms != p.inference_ms);
        s.light = p.light();
        s.prefs = p;
        if restart {
            s.live();
        }
        success = true;
        break;
    }
    d.close();
    success
}

// Files understands both the generic URI list and GNOME's explicit copy tag.
// No clipboard is observed unless the user explicitly asks to paste.
pub(super) fn saved(win: &ApplicationWindow, path: PathBuf, redacted: bool) {
    let Ok(uri) = glib::filename_to_uri(&path, None) else {
        return notice(win, "Saved capture", false);
    };
    let d = gtk::Dialog::with_buttons(
        Some("Capture saved"),
        Some(win),
        DialogFlags::MODAL,
        &[
            ("Copy file", ResponseType::Apply),
            ("Show in Files", ResponseType::Accept),
            ("Close", ResponseType::Close),
        ],
    );
    d.set_widget_name("vitals-dialog");
    let body = d.content_area();
    body.set_border_width(22);
    body.set_spacing(12);
    let source = gtk::EventBox::new();
    let label = gtk::Label::new(Some(&format!(
        "{}\nDrag this file into COSMIC Files",
        path.file_name().unwrap().to_string_lossy()
    )));
    source.add(&label);
    let targets = || {
        [
            gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::empty(), 0),
            gtk::TargetEntry::new("x-special/gnome-copied-files", gtk::TargetFlags::empty(), 1),
        ]
    };
    source.drag_source_set(
        gdk::ModifierType::BUTTON1_MASK,
        &targets(),
        gdk::DragAction::COPY,
    );
    let drag = uri.clone();
    source.connect_drag_data_get(move |_, _, data, info, _| transfer(data, info, &drag));
    body.add(&source);
    let hint = gtk::Label::new(Some(if redacted {
        "Redacted copy   ·   Measurements and timing remain visible."
    } else {
        "Includes identifiers. Use Ctrl+E for a redacted copy."
    }));
    body.add(&hint);
    let parent = win.clone();
    d.connect_response(move |d, choice| {
        match choice {
            ResponseType::Apply => {
                let file = uri.clone();
                let ok = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD)
                    .set_with_data(&targets(), move |_, data, info| transfer(data, info, &file));
                hint.set_text(if ok {
                    "File copied. Paste it into a folder in Files."
                } else {
                    "Clipboard unavailable"
                });
                return;
            }
            ResponseType::Accept => {
                if let Err(e) = files() {
                    notice(&parent, &e.to_string(), true);
                }
            }
            _ => {}
        }
        d.close();
    });
    d.connect_key_press_event(|dialog, event| {
        if event.keyval() == gdk::keys::constants::c
            && event.state().contains(gdk::ModifierType::CONTROL_MASK)
        {
            dialog.response(ResponseType::Apply);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    d.set_default_response(ResponseType::Close);
    d.show_all();
}
fn transfer(data: &gtk::SelectionData, info: u32, uri: &str) {
    if info == 1 {
        data.set(&data.target(), 8, format!("copy\n{uri}").as_bytes());
    } else {
        data.set_uris(&[uri]);
    }
}

pub(super) fn thermal_history(win: &ApplicationWindow, state: &Shared) {
    let d = gtk::Dialog::with_buttons(
        Some("SC7Vitals   /   Thermal history"),
        Some(win),
        DialogFlags::MODAL,
        &[("Close", ResponseType::Close)],
    );
    let (history, prefs, light) = {
        let s = state.borrow();
        (s.visible().clone(), s.prefs.clone(), s.light)
    };
    let area = gtk::DrawingArea::new();
    d.set_widget_name("thermal-history");
    let count = view::sensors::sensor_count(&history);
    if let Some(frame) = history
        .latest_for(Refresh::Other)
        .or_else(|| history.last())
    {
        let label = gtk::Label::new(Some(&format!(
            "Snapshot   ·   {}   ·   {count} sensors{}",
            view::clock(frame.epoch_ms),
            if count > 3 {
                "   ·   Scroll for more"
            } else {
                ""
            }
        )));
        label.set_margin_top(9);
        label.set_margin_bottom(4);
        d.content_area().add(&label);
    }
    let n = count.max(1);
    area.set_size_request(395, (n as i32).saturating_mul(133).saturating_add(9));
    area.connect_draw(move |a, c| {
        view::sensors::atlas(c, a.allocated_width() as f64, &history, &prefs, light);
        glib::Propagation::Stop
    });
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_vexpand(true);
    scroll.add(&area);
    d.content_area().add(&scroll);
    d.set_default_size(680, 595);
    show_readings(&d);
}
