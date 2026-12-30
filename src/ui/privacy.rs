//! Clipboard commands affect the dedicated bridge only. Files keeps its socket.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Bridge {
    Waiting,
    On,
    Off,
    Error,
}

pub(super) fn forced_off() -> bool {
    env::var("SC7_VITALS_NO_CLIPBOARD").as_deref() == Ok("1")
}

pub(super) fn display(button: &gtk::Button, value: Bridge) {
    let (label, tip) = match value {
        Bridge::On => (
            "Clipboard on",
            "Clipboard sharing with the desktop is on. Click to disable.",
        ),
        Bridge::Off if forced_off() => (
            "Clipboard off",
            "Desktop sharing is disabled by SC7_VITALS_NO_CLIPBOARD.",
        ),
        Bridge::Off => (
            "Clipboard off",
            "Desktop clipboard sharing is off. Click to enable.",
        ),
        Bridge::Error => ("Retry", "Clipboard sharing unavailable. Click to retry."),
        Bridge::Waiting => ("Clipboard…", "Waiting for the clipboard bridge."),
    };
    button.set_label(label);
    button.set_tooltip_text(Some(&format!("{tip}  ·  Ctrl+Shift+C")));
    button.set_sensitive(!forced_off() && value != Bridge::Waiting);
    let style = button.style_context();
    if value == Bridge::On {
        style.add_class("sharing")
    } else {
        style.remove_class("sharing")
    }
}

pub(super) fn request(state: &Shared, button: &gtk::Button) {
    if !inside_workspace() || forced_off() {
        return;
    }
    let on = state.borrow().prefs.share_clipboard;
    state.borrow_mut().bridge = Bridge::Waiting;
    display(button, Bridge::Waiting);
    println!("clipboard {}", if on { "on" } else { "off" });
}

pub(super) fn toggle(state: &Shared, win: &ApplicationWindow, button: &gtk::Button) {
    if !inside_workspace() || forced_off() {
        return;
    }
    let mut s = state.borrow_mut();
    if s.bridge == Bridge::Waiting {
        return;
    }
    let mut prefs = s.prefs.clone();
    prefs.share_clipboard = s.bridge != Bridge::On;
    if let Err(e) = prefs.save() {
        drop(s);
        dialogs::notice(win, &e.to_string(), true);
        return;
    }
    s.prefs = prefs;
    drop(s);
    request(state, button);
}

fn confirm(win: &ApplicationWindow, history: &History) -> bool {
    let dialog = gtk::MessageDialog::new(
        Some(win),
        DialogFlags::MODAL,
        gtk::MessageType::Question,
        gtk::ButtonsType::None,
        "Save a redacted copy?",
    );
    dialog.set_widget_name("vitals-dialog");
    dialog.set_title("SC7Vitals   /   Redacted export");
    let span = history
        .last()
        .zip(history.frames.front())
        .map_or(0, |(a, b)| a.elapsed_ms.saturating_sub(b.elapsed_ms));
    dialog.set_secondary_text(Some(&format!(
        "{} samples  ·  {:.1} seconds\n\nReplaced with aliases\nProcess names and PIDs, devices, sensors, model and backend names. Clock times become relative.\n\nKept in the copy\nLoads, memory sizes, temperatures, rates and timing. These can still reveal hardware or activity.\n\nThe original stays unchanged. Bookmarks stay local.",
        history.frames.len(),span as f64/1000.)));
    dialog.add_button("Cancel", ResponseType::Cancel);
    dialog.add_button("Save redacted copy", ResponseType::Accept);
    dialog.set_default_response(ResponseType::Cancel);
    let ok = dialog.run() == ResponseType::Accept;
    dialog.hide();
    dialog.close();
    ok
}

pub(super) fn export(win: &ApplicationWindow, state: &Shared, redacted: bool) {
    let (mut history, range, marks) = {
        let s = state.borrow();
        (s.visible().clone(), s.prefs.history_secs, s.nav.marks())
    };
    let Some(end) = history.last().map(|f| f.elapsed_ms) else {
        return dialogs::notice(win, "Waiting for the first sample.", false);
    };
    history
        .frames
        .retain(|f| f.elapsed_ms >= end.saturating_sub(range * 1000));
    if redacted && !confirm(win, &history) {
        return;
    }
    let win = win.clone();
    let handle = thread::spawn(move || {
        if redacted {
            document::save_redacted(&document::folder(), &history, range).map(|path| (path, None))
        } else {
            let path = document::save(&document::folder(), &history, range)?;
            let error = timeline::save_marks(&path, &history, &marks, range).err();
            Ok((path, error))
        }
    });
    let mut task = Some(handle);
    glib::timeout_add_local(Duration::from_millis(50), move || {
        if !task.as_ref().unwrap().is_finished() {
            return glib::ControlFlow::Continue;
        }
        match task.take().unwrap().join() {
            Ok(Ok((path, error))) => {
                dialogs::saved(&win, path, redacted);
                if let Some(e) = error {
                    dialogs::notice(
                        &win,
                        &format!("Recording saved. Could not store local bookmarks. {e}"),
                        true,
                    );
                }
            }
            Ok(Err(e)) => dialogs::notice(&win, &format!("Could not save the capture. {e}"), true),
            Err(_) => dialogs::notice(&win, "Could not save the capture.", true),
        }
        glib::ControlFlow::Break
    });
}
