//! Time-linked events remain available even when a panel is hidden.
use super::*;

fn resource(event: &str) -> Focus {
    if event.starts_with("CPU") || event == "Processor focus" {
        Focus::Processor
    } else if event.contains("VRAM")
        || event.starts_with("GPU")
        || event == "Graphics focus"
        || event.starts_with("NVIDIA")
        || event.starts_with("AMD")
    {
        Focus::Graphics
    } else if event.starts_with("RAM") || event.starts_with("Memory") {
        Focus::Memory
    } else if event.starts_with("Inference") || event.starts_with("Active sessions") {
        Focus::Inference
    } else if event.contains("latency")
        || event.contains("SMART")
        || event.contains("temperature alarm")
        || event == "Storage focus"
    {
        Focus::Storage
    } else if event.starts_with("Thermal") {
        Focus::Auto
    } else {
        Focus::Overview
    }
}

pub(super) fn show(win: &ApplicationWindow, state: &Shared) {
    let (history, selected) = {
        let s = state.borrow();
        (s.history.clone(), s.visible().last().map(|f| f.elapsed_ms))
    };
    let Some(time) = selected else { return };
    let dialog = gtk::Dialog::with_buttons(
        Some("SC7Vitals   /   Alerts and events"),
        Some(win),
        DialogFlags::MODAL,
        &[("Close", ResponseType::Close)],
    );
    dialog.set_widget_name("event-log");
    dialog.set_default_size(635, 440);
    let body = dialog.content_area();
    body.set_border_width(14);
    body.set_spacing(9);
    let mut rows = Vec::new();
    if let Ok(idx) = history.frames.binary_search_by_key(&time, |f| f.elapsed_ms) {
        for message in history.frames[idx].alerts() {
            rows.push((idx, message, true));
        }
    }
    let alerts = rows.len();
    let label = gtk::Label::new(Some(&format!(
        "{alerts} active   ·   Select an event to inspect that sample"
    )));
    label.set_xalign(0.);
    body.add(&label);
    for (t, event) in history.events.iter().rev() {
        if let Ok(idx) = history.frames.binary_search_by_key(t, |f| f.elapsed_ms) {
            if *t == time && alerts > 0 && history.frames[idx].alerts().join("  ·  ") == *event {
                continue;
            }
            rows.push((idx, event.clone(), false));
        }
    }
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
    if rows.is_empty() {
        list.add(&gtk::Label::new(Some(
            "No alerts or activity changes in this history.",
        )));
    }
    for (i, (idx, event, active)) in rows.iter().enumerate() {
        let button = gtk::Button::new();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        let clock = gtk::Label::new(Some(&view::precise_time(history.frames[*idx].epoch_ms)));
        clock.set_widget_name("event-time");
        line.pack_start(&clock, false, false, 0);
        let title = gtk::Label::new(Some(event));
        title.set_xalign(0.);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.pack_start(&title, true, true, 0);
        line.pack_end(&gtk::Label::new(Some("›")), false, false, 0);
        button.add(&line);
        button.set_tooltip_text(Some(event));
        if *active {
            button.style_context().add_class("alert");
        }
        let d = dialog.downgrade();
        button.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.response(ResponseType::Other(i as u16))
            }
        });
        list.add(&button);
    }
    scroll.add(&list);
    body.add(&scroll);
    dialog.connect_key_press_event(|d, e| {
        if e.keyval() == gdk::keys::constants::Escape {
            d.response(ResponseType::Close);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    dialog.show_all();
    let answer = dialog.run();
    dialog.hide();
    dialog.close();
    if let ResponseType::Other(i) = answer {
        let Some((idx, event, _)) = rows.get(i as usize) else {
            return;
        };
        let frame = &history.frames[*idx];
        let mut s = state.borrow_mut();
        if s.history
            .frames
            .iter()
            .any(|f| std::sync::Arc::ptr_eq(f, frame))
        {
            s.seek(frame.elapsed_ms);
            let status = s.status();
            let button = s.pause.clone();
            drop(s);
            set_play(&button, status);
            state.borrow().redraw();
            dialogs::details(win, state, resource(event));
        } else {
            drop(s);
            dialogs::notice(win, "This sample has left the rolling history.", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn events_route_to_the_corresponding_resource() {
        for (label, focus) in [
            ("CPU ≥ 90°C", Focus::Processor),
            ("NVIDIA VRAM ≥ 95%", Focus::Graphics),
            ("Memory stalls ≥ 5%", Focus::Memory),
            ("sda latency ≥ 50 ms", Focus::Storage),
            ("Thermal timeout", Focus::Auto),
            ("Inference timeout", Focus::Inference),
            ("Alerts cleared", Focus::Overview),
        ] {
            assert_eq!(resource(label), focus);
        }
    }
}
