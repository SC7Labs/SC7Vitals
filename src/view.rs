//! Shared Cairo renderer for the native window and offscreen qualification.
use super::*;
use cairo::{Context, FontSlant, FontWeight, LinearGradient};
use sc7_vitals::{
    config::Focus,
    engine::{vram_pct, Frame, Refresh},
};
use std::f64::consts::TAU;
mod charts;
mod cooling;
pub mod details;
mod devices;
mod panels;
pub(crate) mod sensors;
mod workspace;
pub use workspace::Pane;

type Color = u32;
#[derive(Copy, Clone)]
struct Palette {
    bg: Color,
    panel: Color,
    edge: Color,
    ink: Color,
    soft: Color,
    dim: Color,
    teal: Color,
    blue: Color,
    lilac: Color,
    gold: Color,
    red: Color,
    track: Color,
}
fn colors(light: bool) -> Palette {
    if light {
        Palette {
            bg: 0xeff2f6,
            panel: 0xffffff,
            edge: 0xdce2e9,
            ink: 0x152132,
            soft: 0x475569,
            dim: 0x56677c,
            teal: 0x007c66,
            blue: 0x1767c0,
            lilac: 0x7049c5,
            gold: 0xb65811,
            red: 0xb93740,
            track: 0xe6ebf2,
        }
    } else {
        Palette {
            bg: 0x0b0f16,
            panel: 0x131a24,
            edge: 0x253142,
            ink: 0xeff5fc,
            soft: 0xb0bfd1,
            dim: 0x8c9eb6,
            teal: 0x50e6bf,
            blue: 0x60baff,
            lilac: 0xb59aff,
            gold: 0xffba69,
            red: 0xff7e86,
            track: 0x283545,
        }
    }
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
    fn inset(self, v: f64) -> Rect {
        rect(self.x + v, self.y + v, self.w - 2. * v, self.h - 2. * v)
    }
}
#[derive(Default)]
pub struct Layout {
    pane: Pane,
    pub panels: Vec<(Focus, Rect)>,
    pub plot: Rect,
    pub scale: f64,
    pub height: i32,
}
fn panel_group(panel: Focus) -> Refresh {
    match panel {
        Focus::Overview | Focus::Processor | Focus::Cores | Focus::Graphics => Refresh::Main,
        _ => Refresh::Other,
    }
}

impl Layout {
    /// Only the dedicated device plots share a cursor. Each pane can have
    /// a different physical width, header height and scale.
    pub fn device_plot(&self) -> Option<Focus> {
        let focus = match self.pane {
            Pane::Trends => Focus::Graphics,
            Pane::System => Focus::Processor,
            _ => return None,
        };
        (self.plot.w > 0. && self.panels.iter().any(|(f, _)| *f == focus)).then_some(focus)
    }

    pub fn linked_cursor(&self, source: &Self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        if self.device_plot()? == source.device_plot()? {
            return None;
        }
        let sx = x / source.scale;
        let sy = y / source.scale;
        if !source.plot.contains(sx, sy) {
            return None;
        }
        let fraction = (sx - source.plot.x) / source.plot.w;
        Some((
            (self.plot.x + self.plot.w * fraction) * self.scale,
            (self.plot.y + self.plot.h * 0.5) * self.scale,
        ))
    }

    pub fn pointed_time(
        &self,
        mouse: Option<(f64, f64)>,
        history: &History,
        prefs: &Preferences,
    ) -> Option<u64> {
        let (x, y) = mouse?;
        let g = self.plot;
        if g.w <= 0. || !g.contains(x / self.scale, y / self.scale) {
            return None;
        }
        let device = self.device_plot().is_some();
        if device && prefs.core_tiles && self.pane == Pane::System {
            return None;
        }
        let end = if device {
            history.latest_for(Refresh::Main)?
        } else {
            history.last()?
        }
        .elapsed_ms;
        let span = end
            .saturating_sub(history.frames.front()?.elapsed_ms)
            .clamp(10000, prefs.history_secs * 1000);
        let t =
            end.saturating_sub(((g.x + g.w - x / self.scale) / g.w * span as f64).round() as u64);
        nearest_frame(history, t, device).map(|f| f.elapsed_ms)
    }
    pub fn scale_hit(&self, x: f64, y: f64) -> bool {
        let Some(panel) = self.device_plot() else {
            return false;
        };
        self.panels.iter().any(|(f, r)| {
            *f == panel
                && rect(r.x + r.w - 102., r.y + 36., 92., 28.)
                    .contains(x / self.scale, y / self.scale)
        })
    }
    pub fn events_hit(&self, x: f64, y: f64) -> bool {
        matches!(self.pane, Pane::Trends | Pane::Dashboard)
            && y / self.scale < 49.
            && x / self.scale > 8.
    }

    pub fn redraw_context(&self, widget: &gtk::DrawingArea) {
        use gtk::prelude::WidgetExt;
        if matches!(self.pane, Pane::Trends | Pane::Dashboard) {
            widget.queue_draw_area(
                0,
                0,
                widget.allocated_width(),
                (self.scale * 49.).ceil() as i32,
            );
        }
        self.redraw(widget, Focus::Auto);
        self.redraw(widget, Focus::Cooling);
        self.redraw(widget, Focus::Cores);
    }

    /// Damage only the panels with fresh readings. Other panes stay idle.
    pub fn refresh(&self, widget: &gtk::DrawingArea, group: Refresh) {
        use gtk::prelude::WidgetExt;
        if group == Refresh::All || self.panels.is_empty() {
            widget.queue_draw();
            return;
        }
        if group == Refresh::Main && matches!(self.pane, Pane::Trends | Pane::Dashboard) {
            widget.queue_draw_area(
                0,
                0,
                widget.allocated_width(),
                (self.scale * 49.).ceil() as i32,
            );
        }
        for &(panel, _) in &self.panels {
            if panel == Focus::Overview
                || group == panel_group(panel)
                || (panel == Focus::Auto && self.pane == Pane::Trends && group == Refresh::Main)
            {
                self.redraw(widget, panel);
            }
        }
    }

    pub fn redraw(&self, widget: &gtk::DrawingArea, panel: Focus) {
        use gtk::prelude::WidgetExt;
        if let Some((_, r)) = self.panels.iter().find(|(f, _)| *f == panel) {
            let k = self.scale;
            widget.queue_draw_area(
                (r.x * k).floor() as i32,
                (r.y * k).floor() as i32,
                (r.w * k).ceil() as i32 + 1,
                (r.h * k).ceil() as i32 + 1,
            );
        }
    }
    pub fn hit(&self, x: f64, y: f64) -> Option<Focus> {
        self.panels
            .iter()
            .find(|(_, r)| r.contains(x / self.scale, y / self.scale))
            .map(|(f, _)| *f)
    }
}
/// Share the same lower-right column in the tiled and single-window layouts.
fn core_and_cooling(r: Rect, gap: f64) -> [(Focus, Rect); 2] {
    let fans = (r.h * 0.38).clamp(146., 195.);
    let cores = r.h - gap - fans;
    [
        (Focus::Cores, rect(r.x, r.y, r.w, cores)),
        (Focus::Cooling, rect(r.x, r.y + cores + gap, r.w, fans)),
    ]
}

pub fn layout(width: i32, height: i32, p: &Preferences) -> Layout {
    let min_scale = if width >= 1150 { 0.86 } else { 1. };
    let k = (width as f64 / 1770.)
        .max(1.)
        .min(height as f64 / 803.)
        .clamp(min_scale, 1.86);
    let w = width as f64 / k;
    let cols = if w >= 1150. {
        3
    } else if w >= 764. {
        2
    } else {
        1
    };
    let gap = 14.;
    let margin = 18.;
    let mut order = vec![Focus::Overview, Focus::Processor, Focus::Graphics];
    order.retain(|f| !p.hidden.contains(f) || *f == Focus::Overview);
    let memory = !p.hidden.contains(&Focus::Memory);
    let disk = !p.hidden.contains(&Focus::Storage);
    if memory || disk {
        order.push(Focus::Memory);
    }
    order.push(Focus::Cooling);
    let per = if cols == 3 { 2 } else { 1 };
    let rows = 1 + (order.len().saturating_sub(per)).div_ceil(cols);
    let h = (height as f64 / k).max(55. + (360. + gap) * rows as f64);
    let rh = (h - 55. - gap * rows as f64) / rows as f64;
    let mut panels = vec![];
    let mut i = 0;
    for row in 0..rows {
        let n = if row == 0 {
            per.min(order.len())
        } else {
            cols.min(order.len() - i)
        };
        let span = if row == 0 && n == 2 { 3 } else { n };
        let cw = (w - 2. * margin - (span - 1) as f64 * gap) / span as f64;
        let mut x = margin;
        for _ in 0..n {
            let f = order[i];
            i += 1;
            let rw = if f == Focus::Overview && span == 3 {
                cw * 2. + gap
            } else {
                cw
            };
            let r = rect(x, 55. + row as f64 * (rh + gap), rw, rh);
            match f {
                Focus::Memory if memory && disk => {
                    let half = (rh - gap) * 0.47;
                    panels.push((Focus::Memory, rect(x, r.y, rw, half)));
                    panels.push((
                        Focus::Storage,
                        rect(x, r.y + half + gap, rw, rh - half - gap),
                    ));
                }
                Focus::Memory if disk => panels.push((Focus::Storage, r)),
                Focus::Cooling if !p.hidden.contains(&Focus::Processor) => {
                    panels.extend(core_and_cooling(r, gap));
                }
                _ => panels.push((f, r)),
            }
            x += rw + gap;
        }
    }
    let r = panels[0].1;
    Layout {
        pane: Pane::Dashboard,
        panels,
        scale: k,
        plot: rect(r.x + 53., r.y + 119., r.w - 80., r.h - 159.),
        height: (h * k).round() as i32,
    }
}
/// A row stays this long after its last reading.
const KEEP_ROW_MS: u64 = 30_000;

/// Earlier samples whose rows still belong to `f`, newest first.
fn recent<'a>(h: &'a History, f: &'a Frame) -> impl Iterator<Item = &'a Frame> {
    let before = h.frames.partition_point(|x| x.elapsed_ms < f.elapsed_ms);
    h.frames
        .range(..before)
        .rev()
        .take_while(|x| f.elapsed_ms - x.elapsed_ms <= KEEP_ROW_MS)
        .map(AsRef::as_ref)
}

struct Paint<'a> {
    c: &'a Context,
    p: Palette,
    h: &'a History,
    group: Refresh,
    f: &'a Frame,
    prefs: &'a Preferences,
    id: &'a str,
    focus: Focus,
}
fn rgb(v: Color) -> (f64, f64, f64) {
    (
        ((v >> 16) & 255) as f64 / 255.,
        ((v >> 8) & 255) as f64 / 255.,
        (v & 255) as f64 / 255.,
    )
}
fn fmt(n: Option<f64>, precision: usize, u: &str) -> String {
    n.filter(|v| v.is_finite() && v.abs() < 1e15)
        .map_or_else(|| "—".into(), |v| format!("{v:.precision$}{u}"))
}
fn num(n: Option<u64>) -> String {
    n.map_or_else(|| "—".into(), |v| v.to_string())
}
fn pct(n: Option<f64>) -> String {
    fmt(n, 0, "%")
}
fn temp(n: Option<f64>) -> String {
    fmt(n, 0, "°C")
}
fn gib(n: Option<u64>) -> Option<f64> {
    n.map(|v| v as f64 / 1073741824.)
}
/// Used and total space in the same unit, for example 671 / 908 GiB.
fn space(used: Option<u64>, total: Option<u64>) -> String {
    let (scale, digits, unit) = match total {
        Some(n) if n >= 10 << 40 => (1024., 1, " TiB"),
        Some(n) if n < 100 << 30 => (1., 1, " GiB"),
        _ => (1., 0, " GiB"),
    };
    let amount = |n, unit| fmt(gib(n).map(|v| v / scale), digits, unit);
    format!("{} / {}", amount(used, ""), amount(total, unit))
}
fn rate(n: Option<f64>) -> String {
    fmt(n.map(|x| x / 1048576.), 1, " MiB/s")
}
fn uptime(seconds: u64) -> String {
    format!(
        "{}h {:02}m {:02}s",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub(crate) fn precise_time(ms: u64) -> String {
    format!("{}.{:03}", clock(ms), ms % 1000)
}
pub(crate) fn clock(ms: u64) -> String {
    if ms <= 900_000 {
        return format!("+{:02}:{:02}", ms / 60000, ms / 1000 % 60);
    }
    gtk::glib::DateTime::from_unix_local((ms / 1000) as i64)
        .ok()
        .and_then(|d| d.format("%H:%M:%S").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

impl<'a> Paint<'a> {
    /// This sample, or the latest one that lists any of these rows. A source that answers too late
    /// leaves one sample empty. The panel then shows dashes and keeps its layout.
    fn steady(&self, listed: impl Fn(&Frame) -> bool) -> &'a Frame {
        std::iter::once(self.f)
            .chain(recent(self.h, self.f))
            .find(|f| listed(f))
            .unwrap_or(self.f)
    }
}

impl Paint<'_> {
    fn color(&self, v: Color, a: f64) {
        let (r, g, b) = rgb(v);
        self.c.set_source_rgba(r, g, b, a);
    }
    fn line(&self, x: f64, y: f64, xx: f64, yy: f64, v: Color, width: f64) {
        self.color(v, 1.);
        self.c.set_line_width(width);
        self.c.move_to(x, y);
        self.c.line_to(xx, yy);
        let _ = self.c.stroke();
    }
    fn rounded(&self, r: Rect, rad: f64) {
        let c = self.c;
        let d = rad.min(r.h / 2.).min(r.w / 2.).max(0.);
        c.new_sub_path();
        for (i, (x, y)) in [
            (r.x + r.w - d, r.y + d),
            (r.x + r.w - d, r.y + r.h - d),
            (r.x + d, r.y + r.h - d),
            (r.x + d, r.y + d),
        ]
        .into_iter()
        .enumerate()
        {
            c.arc(x, y, d, (i as f64 - 1.) * TAU / 4., i as f64 * TAU / 4.);
        }
        c.close_path();
    }
    fn fill(&self, r: Rect, d: f64, v: Color, a: f64) {
        self.rounded(r, d);
        self.color(v, a);
        let _ = self.c.fill();
    }
    fn dot(&self, x: f64, y: f64, d: f64, v: Color) {
        self.color(v, 1.);
        self.c.arc(x, y, d, 0., TAU);
        let _ = self.c.fill();
    }
    fn font(&self, s: f64, bold: bool) {
        self.c.select_font_face(
            "Fira Sans",
            FontSlant::Normal,
            if bold {
                FontWeight::Bold
            } else {
                FontWeight::Normal
            },
        );
        self.c.set_font_size(s);
    }
    fn width(&self, msg: &str) -> f64 {
        self.c
            .text_extents(msg)
            .map(|e| e.x_advance())
            .unwrap_or_default()
    }
    fn text(&self, x: f64, y: f64, s: f64, v: Color, bold: bool, msg: &str) -> f64 {
        self.font(s, bold);
        self.label(x, y, v, msg);
        self.c.current_point().map(|a| a.0 - x).unwrap_or(0.)
    }
    fn label(&self, x: f64, y: f64, v: Color, msg: &str) {
        self.color(v, 1.);
        self.c.move_to(x, y);
        let _ = self.c.show_text(msg);
    }
    fn right(&self, x: f64, y: f64, s: f64, v: Color, msg: &str) {
        self.font(s, false);
        self.label(x - self.width(msg), y, v, msg);
    }
    fn fit(&self, r: Rect, s: f64, v: Color, bold: bool, msg: &str) {
        self.font(s, bold);
        let mut t = if msg.len() <= 164 && !msg.chars().any(char::is_control) {
            std::borrow::Cow::Borrowed(msg)
        } else {
            std::borrow::Cow::Owned(
                msg.chars()
                    .take(164)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>(),
            )
        };
        if !t.is_empty() && self.width(&t) > r.w {
            // Probe whole UTF-8 prefixes. Long process and device names used to
            // shape nearly the same string once per discarded character.
            let ends: Vec<_> = t.char_indices().map(|(i, _)| i).collect();
            let n = ends.partition_point(|&i| self.width(&t[..i]) <= r.w - 14.);
            t.to_mut().truncate(ends[n.saturating_sub(1)]);
            t.to_mut().push('…');
        }
        self.label(r.x, r.y, v, &t);
    }
    fn bar(&self, r: Rect, v: Option<f64>, col: Color) {
        self.fill(r, 4., self.p.track, 1.);
        if let Some(p) = v {
            self.fill(
                rect(r.x, r.y, r.w * (p / 100.).clamp(0., 1.), r.h),
                4.,
                col,
                1.,
            );
        }
    }
    fn heading(&self, r: Rect, title: &str, accent: Color, tag: &str) {
        self.fill(rect(r.x + 19., r.y + 17., 4., 17.), 2., accent, 1.);
        self.text(r.x + 32., r.y + 31., 18., self.p.ink, true, title);
        self.right(r.x + r.w - 20., r.y + 30., 13., self.p.soft, tag);
    }
    fn metric(&self, x: f64, y: f64, w: f64, key: &str, value: &str, v: Color) {
        self.text(x, y, 13., self.p.dim, false, key);
        self.fit(rect(x, y + 25., w - 3., 0.), 19., v, true, value);
    }
    fn pair(&self, x: f64, y: f64, w: f64, label: &str, value: &str) {
        self.font(14., false);
        self.fit(
            rect(x, y, w - self.width(value) - 8., 0.),
            14.,
            self.p.soft,
            false,
            label,
        );
        self.right(x + w, y, 14., self.p.ink, value);
    }
}

// The same snap rule drives inspection, live hover and the standalone plots.
fn nearest_frame(history: &History, time: u64, device: bool) -> Option<&Frame> {
    let split = history.frames.partition_point(|f| f.elapsed_ms <= time);
    let eligible = |f: &&std::sync::Arc<Frame>| !device || f.refresh.includes(Refresh::Main);
    let earlier = history.frames.range(..split).rev().find(eligible);
    let later = history.frames.range(split..).find(eligible);
    earlier
        .into_iter()
        .chain(later)
        .min_by_key(|f| time.abs_diff(f.elapsed_ms))
        .map(AsRef::as_ref)
}

#[derive(Default)]
pub struct Inspection {
    pub mouse: Option<(f64, f64)>,
    pub time: Option<u64>,
    pub keyboard: Option<Focus>,
}
pub fn draw(
    c: &Context,
    layout: &Layout,
    history: &History,
    prefs: &Preferences,
    light: bool,
    inspect: Inspection,
    state: &str,
) {
    let _ = c.save();
    c.scale(layout.scale, layout.scale);
    let p = colors(light);
    let initial = Frame::default();
    let f = history.last().unwrap_or(&initial);
    let hover = inspect.mouse;
    let inspected = inspect
        .time
        .and_then(|time| {
            history
                .frames
                .binary_search_by_key(&time, |f| f.elapsed_ms)
                .ok()
        })
        .map(|i| history.frames[i].as_ref());
    let preferred = if document::is_redacted(history) && f.gpu(&prefs.gpu_id).is_none() {
        ""
    } else {
        &prefs.gpu_id
    };
    let id = f.gpu(preferred).map(|g| g.id.as_str()).unwrap_or(preferred);
    let focus = if prefs.focus == Focus::Auto {
        history.focus
    } else {
        prefs.focus
    };
    let mut d = Paint {
        group: Refresh::Main,
        c,
        p,
        h: history,
        f,
        prefs,
        id,
        focus,
    };
    d.color(p.bg, 1.);
    let _ = c.paint();
    if matches!(layout.pane, Pane::Trends | Pane::Dashboard) {
        let width = layout
            .panels
            .iter()
            .map(|(_, r)| r.x + r.w)
            .fold(0., f64::max);
        let alerts = f.alerts();
        let col = if !alerts.is_empty() {
            p.red
        } else if state == "Live" {
            p.teal
        } else {
            p.gold
        };
        d.fill(rect(18., 14., 76., 27.), 13., col, 0.12);
        d.dot(32., 27.5, 3.5, col);
        d.text(
            43.,
            32.,
            13.,
            col,
            true,
            if history.last().is_none() {
                "Start"
            } else {
                state
            },
        );
        let time = clock(f.epoch_ms);
        let status = if let Some(past) = inspected {
            format!("Inspecting   ·   {}", precise_time(past.epoch_ms))
        } else if !alerts.is_empty() {
            if alerts.len() == 1 {
                alerts[0].clone()
            } else {
                format!("{} alerts   ·   {}", alerts.len(), alerts[0])
            }
        } else if history.last().is_none() {
            "Reading Linux counters…".to_string()
        } else {
            let name = match f.activity() {
                Focus::Processor => format!("CPU   {}", pct(f.system.cpu.usage_pct)),
                Focus::Memory => format!("Memory   {} used", pct(f.ram_pct())),
                Focus::Graphics => format!("GPU   {}", pct(f.gpu(id).and_then(|g| g.usage_pct))),
                Focus::Storage => format!(
                    "Storage   {} busy",
                    pct(f
                        .system
                        .disks
                        .iter()
                        .filter_map(|d| d.busy_pct)
                        .reduce(f64::max))
                ),
                _ => "System overview".into(),
            };
            let suffix = if let Some(g) = f
                .gpu(id)
                .filter(|g| width >= 530. && vram_pct(g).is_some_and(|v| v > 80.))
            {
                format!("   /   {} VRAM allocated", pct(vram_pct(g)))
            } else {
                String::new()
            };
            format!("{name}{suffix}")
        };
        // Lay out the right-hand items from the clock inwards. Keep the
        // uptime independent of the activity text and any temporary alerts.
        let show_clock = f.uptime_secs.is_none() || width >= 540.;
        let mut edge = width - if show_clock { 177. } else { 90. };
        if let Some(seconds) = f.uptime_secs {
            let value = uptime(seconds);
            d.font(14., true);
            let value_width = d.width(&value);
            let start = (edge - value_width).max(164.);
            // Avoid a second width comparison after fractional scaling.
            // Only exceptionally long durations on small windows need clipping.
            if value_width <= edge - 164. {
                d.label(start, 33., p.ink, &value);
            } else {
                d.fit(rect(start, 33., edge - start, 0.), 14., p.ink, true, &value);
            }
            d.right(start - 7., 32., 13., p.soft, "Uptime");
            edge = start - 7. - d.width("Uptime") - 20.;
        }
        if width >= 740. {
            let rate = match (state, prefs.interval_ms) {
                ("Replay", _) if document::is_redacted(history) => "Aliases".to_string(),
                ("Replay", _) => gtk::glib::DateTime::from_unix_local((f.epoch_ms / 1000) as i64)
                    .ok()
                    .and_then(|v| v.format("%d %b %Y").ok())
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                ("Idle", _) => "Idle 1 Hz".to_string(),
                (_, ms) if prefs.economy && ms < 500 => format!("{ms} / 500 ms"),
                (_, 300) => "300 / 500 ms".to_string(),
                (_, ms) => format!("{ms} ms"),
            };
            let hint = if inspected.is_some() {
                "Shift + click to inspect this sample".into()
            } else {
                format!("≈ derived   — unavailable    ·    {rate}")
            };
            d.font(13., false);
            let text = if edge - d.width(&hint) >= 330. {
                &hint
            } else {
                &rate
            };
            d.right(edge, 32., 13., p.dim, text);
            edge -= d.width(text) + 20.;
        }
        if edge > 135. {
            d.fit(
                rect(108., 33., edge - 108., 0.),
                15.,
                if alerts.is_empty() { p.ink } else { p.red },
                true,
                &status,
            );
        }
        d.right(
            if show_clock { width - 81. } else { width },
            32.,
            13.,
            if alerts.is_empty() { p.teal } else { p.red },
            "Events  ›",
        );
        if show_clock && history.last().is_some() {
            d.right(width, 33., 15., p.soft, &time);
        }
    }
    let mouse = hover.map(|(x, y)| (x / layout.scale, y / layout.scale));
    let clip = c.clip_extents().ok();
    for &(which, r) in &layout.panels {
        if clip.is_some_and(|(x, y, right, bottom)| {
            x >= r.x + r.w || y >= r.y + r.h || right <= r.x || bottom <= r.y
        }) {
            continue;
        }
        d.group = panel_group(which);
        d.f = if (which == Focus::Auto && layout.pane == Pane::Trends)
            || (inspected.is_some() && matches!(which, Focus::Auto | Focus::Cores | Focus::Cooling))
        {
            inspected.unwrap_or(f)
        } else if which == Focus::Overview {
            f
        } else {
            history.latest_for(d.group).unwrap_or(f)
        };
        let _ = c.save();
        d.rounded(r.inset(0.5), 13.);
        d.color(p.panel, 1.);
        let _ = c.fill_preserve();
        d.color(
            if inspect.keyboard == Some(which) {
                p.blue
            } else if mouse.is_some_and(|(x, y)| r.contains(x, y)) {
                p.dim
            } else if which == focus && which != Focus::Overview {
                p.teal
            } else {
                p.edge
            },
            1.,
        );
        c.set_line_width(if inspect.keyboard == Some(which) {
            4.
        } else {
            1.
        });
        let _ = c.stroke();
        // Keep the rounded panel, but clip its padded content with an integer
        // rectangle. A rounded clip makes Cairo mask every glyph and trace.
        let k = layout.scale;
        let inner = r.inset(4.);
        let x = (inner.x * k).ceil();
        let y = (inner.y * k).ceil();
        c.rectangle(
            x / k,
            y / k,
            ((inner.x + inner.w) * k - x).floor() / k,
            ((inner.y + inner.h) * k - y).floor() / k,
        );
        c.clip();
        match which {
            Focus::Auto if layout.pane == Pane::System => d.thermals(r, inspected.is_some()),
            Focus::Auto => d.process_list(r, inspected.is_some()),
            Focus::Cooling => d.cooling(r),
            Focus::Cores => d.per_core(r),
            Focus::Processor if !prefs.core_tiles => d.device(r, which, mouse),
            Focus::Processor => d.processor(r),
            Focus::Graphics if layout.pane == Pane::Trends => d.device(r, which, mouse),
            Focus::Graphics => d.graphics(r),
            Focus::Storage => d.storage(r),
            Focus::Memory => d.memory(r),
            _ => d.activity(r, layout.plot, mouse),
        }
        let _ = c.restore();
    }
    let _ = c.restore();
}
pub fn png(path: &Path, w: i32, h: i32, history: &History, p: &Preferences) -> Result<()> {
    let layout = layout(w, h, p);
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, layout.height)?;
    let c = Context::new(&surface)?;
    draw(
        &c,
        &layout,
        history,
        p,
        p.light(),
        Inspection::default(),
        "Replay",
    );
    c.status()?;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    surface.write_to_png(&mut file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc7_vitals::system::{Disk, Fan};

    /// The pixel lines of one panel for the last sample.
    pub(super) fn painted(
        w: i32,
        h: i32,
        history: &History,
        draw: impl Fn(&Paint, Rect),
    ) -> Vec<Vec<u8>> {
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
        {
            let c = Context::new(&surface).unwrap();
            let prefs = Preferences::default();
            let paint = Paint {
                c: &c,
                p: colors(false),
                h: history,
                f: history.last().unwrap(),
                prefs: &prefs,
                id: "",
                group: Refresh::Other,
                focus: Focus::Auto,
            };
            draw(&paint, rect(0., 0., w as f64, h as f64));
            c.status().unwrap();
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        data.chunks(stride).map(<[u8]>::to_vec).collect()
    }

    fn storage_and_fans(late: bool) -> History {
        let mut h = History::default();
        for step in 0..50 {
            let mut f = Frame {
                elapsed_ms: step * 100,
                ..Default::default()
            };
            if !late || step < 49 {
                f.system.disks = ["nvme0n1", "nvme1n1", "sda"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| Disk {
                        name: name.into(),
                        capacity_bytes: Some(1000 << 30),
                        fs_used_bytes: (i != 2).then_some((700 + 280 * i as u64) << 30),
                        fs_total_bytes: (i != 2).then_some(990 << 30),
                        busy_pct: Some(((step + i as u64) % 3) as f64),
                        read_bps: Some(1e6),
                        ..Default::default()
                    })
                    .collect();
                f.system.fans = (1..=3)
                    .map(|i| Fan {
                        name: format!("Fan #{i}"),
                        rpm: Some(900 * i),
                    })
                    .collect();
            }
            h.add(f);
        }
        h
    }

    #[test]
    fn a_late_answer_keeps_the_rows_of_storage_and_cooling() {
        let (whole, late) = (storage_and_fans(false), storage_and_fans(true));
        let storage = |h| painted(392, 218, h, |d, r| d.storage(r));
        let cooling = |h| painted(392, 218, h, |d, r| d.cooling(r));
        // Names and capacity bars stay. The readings beside them turn into dashes.
        for (a, b, lines, width) in [
            (storage(&whole), storage(&late), 64..176, 150),
            (cooling(&whole), cooling(&late), 100..218, 140),
        ] {
            assert_ne!(a, b);
            for y in lines {
                assert_eq!(a[y][..width * 4], b[y][..width * 4], "line {y}");
            }
        }
    }

    #[test]
    fn space_uses_one_unit_for_both_numbers() {
        let gib = |n: u64| Some(n << 30);
        assert_eq!(space(gib(671), gib(908)), "671 / 908 GiB");
        assert_eq!(space(gib(3), gib(8)), "3.0 / 8.0 GiB");
        assert_eq!(space(gib(2048), gib(20480)), "2.0 / 20.0 TiB");
        assert_eq!(space(None, gib(932)), "— / 932 GiB");
        assert_eq!(space(None, None), "— / —");
    }
    use sc7_vitals::config::PANELS;
    #[test]
    fn uptime_counts_hours_across_days_without_wrapping() {
        assert_eq!(uptime(0), "0h 00m 00s");
        assert_eq!(uptime(3599), "0h 59m 59s");
        assert_eq!(uptime(3600), "1h 00m 00s");
        assert_eq!(uptime(48 * 3600 + 65), "48h 01m 05s");
    }

    #[test]
    fn device_hover_skips_held_samples_and_breaks_ties_toward_the_past() {
        let mut h = History::default();
        assert!(nearest_frame(&h, 0, true).is_none());
        for (elapsed_ms, refresh) in [
            (0, Refresh::All),
            (300, Refresh::Main),
            (500, Refresh::Other),
            (600, Refresh::Main),
        ] {
            h.add(Frame {
                elapsed_ms,
                refresh,
                ..Default::default()
            });
        }
        for (time, device, expected) in [
            (0, true, 0),
            (450, true, 300),
            (451, true, 600),
            (500, false, 500),
            (900, true, 600),
        ] {
            assert_eq!(
                nearest_frame(&h, time, device).unwrap().elapsed_ms,
                expected
            );
        }
    }

    #[test]
    fn full_rate_charts_restore_the_original_cairo_state() {
        let mut h = History::default();
        for i in 0..=300 {
            let mut frame = Frame {
                elapsed_ms: i * 100,
                ..Default::default()
            };
            frame.system.cpu.usage_pct = Some((i % 53) as f64);
            frame.system.cpu.model = "CPU 熱度\nΔ".repeat(100);
            h.add(frame);
        }
        let p = Preferences {
            interval_ms: 100,
            history_secs: 30,
            ..Default::default()
        };
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 954, 534).unwrap();
        let c = Context::new(&surface).unwrap();
        c.set_antialias(cairo::Antialias::Good);
        let clip = c.clip_extents().unwrap();
        for pane in [Pane::System, Pane::Trends, Pane::Resources] {
            draw(
                &c,
                &pane.layout(954, 534, &p),
                &h,
                &p,
                false,
                Inspection::default(),
                "Live",
            );
            assert_eq!(c.antialias(), cairo::Antialias::Good);
            assert_eq!(c.clip_extents().unwrap(), clip);
            c.status().unwrap();
        }
    }

    #[test]
    fn layout_reflows_for_every_panel_combination() {
        for mask in 0..(1 << PANELS.len()) {
            let prefs = Preferences {
                hidden: PANELS
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| (mask & (1 << i) != 0).then_some(*p))
                    .collect(),
                ..Default::default()
            };
            for (w, h) in [
                (380, 720),
                (673, 345),
                (830, 700),
                (1150, 700),
                (1366, 710),
                (1480, 840),
                (3440, 1440),
            ] {
                let l = layout(w, h, &prefs);
                if w >= 1150 {
                    assert!(l.height <= h);
                }
                assert_eq!(
                    l.panels.len(),
                    6 + usize::from(!prefs.hidden.contains(&Focus::Processor)) - prefs.hidden.len()
                );
                assert_eq!(l.panels[0].0, Focus::Overview);
                for &(f, r) in &l.panels {
                    assert!(!prefs.hidden.contains(&f));
                    assert!((r.x + r.w) * l.scale <= w as f64);
                    assert!((r.y + r.h) * l.scale <= l.height as f64);
                    assert_eq!(l.hit((r.x + 1.) * l.scale, (r.y + 1.) * l.scale), Some(f));
                }
            }
        }
    }
    #[test]
    fn overview_keeps_hardware_and_events() {
        let mut h = History::default();
        h.add(Frame::default());
        let text = details::report(&h, Focus::Overview, &Preferences::default());
        for section in ["PROCESSOR", "COOLING", "THERMALS", "EVENTS"] {
            assert!(text.contains(section), "missing {section}");
        }
    }

    #[test]
    fn every_plot_renders_with_missing_and_mixed_measurements() {
        let mut h = History::default();
        h.add(Frame::default());
        let mut sample = Frame {
            elapsed_ms: 5000,
            ..Default::default()
        };
        sample.system.cpu.usage_pct = Some(80.);
        sample.system.cpu.temp_c = Some(92.);
        h.add(sample);
        assert_eq!(h.focus, Focus::Processor);
        assert!(h.gap_limit_ms() > 5000);
        for &focus in &sc7_vitals::config::FOCUSES {
            let p = Preferences {
                focus,
                ..Default::default()
            };
            let l = layout(1150, 700, &p);
            let s = cairo::ImageSurface::create(cairo::Format::ARgb32, 1150, l.height).unwrap();
            let c = Context::new(&s).unwrap();
            for light in [true, false] {
                draw(
                    &c,
                    &l,
                    &h,
                    &p,
                    light,
                    Inspection {
                        mouse: Some((331., 200.)),
                        time: Some(0),
                        keyboard: None,
                    },
                    "Replay",
                );
                c.status().unwrap();
            }
        }
    }
}
