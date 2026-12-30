use super::*;
use sc7_vitals::system::Disk;

#[derive(Clone, Copy)]
enum Schedule {
    Panel(Refresh),
    Inference,
}

pub(super) fn panel_gap(h: &History, group: Refresh, end: u64) -> u64 {
    Schedule::Panel(group).gap_limit(h, end)
}

impl Schedule {
    fn sampled(self, f: &Frame) -> bool {
        match self {
            Self::Panel(group) => f.refresh.includes(group),
            // Legacy recordings polled on every Other tick.
            Self::Inference => {
                f.refresh.includes(Refresh::Other) && f.inference.age_ms.unwrap_or(0) == 0
            }
        }
    }

    fn readings(self, h: &History, start: u64, end: u64) -> impl Iterator<Item = &Frame> {
        // Hovering near the start of a long recording must not walk every
        // later frame for each core and sensor.
        let limit = if h.last().is_some_and(|last| last.elapsed_ms > end) {
            h.frames.partition_point(|f| f.elapsed_ms <= end)
        } else {
            h.frames.len()
        };
        h.frames
            .range(..limit)
            .rev()
            .take_while(move |f| f.elapsed_ms >= start)
            .filter(move |f| self.sampled(f))
            .map(AsRef::as_ref)
    }

    fn gap_limit(self, h: &History, end: u64) -> u64 {
        // Estimate the recording's actual poll cadence, including failed polls.
        // The local settings may be different during replay. A 5 s minimum
        // rounded up to a 2 s panel tick gives the longest regular wait, 6 s.
        let mut readings = self.readings(h, 0, end);
        let Some(mut prev) = readings.next() else {
            return h.gap_limit_ms();
        };
        let mut intervals = [0; 9];
        let mut n = 0;
        for f in readings.take(intervals.len()) {
            intervals[n] = prev.elapsed_ms.saturating_sub(f.elapsed_ms);
            prev = f;
            n += 1;
        }
        if n == 0 {
            return h.gap_limit_ms();
        }
        intervals[..n].sort_unstable();
        let period = intervals[(n - 1) / 2].clamp(50, 6000);
        if period < 150 {
            period * 2 + 25
        } else {
            period * 3 / 2 + 25
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Metric {
    Cpu,
    Gpu,
    Ram,
    Busy,
    Vram,
    Temp,
    Clock,
    Pressure,
    Read,
    Write,
    Prompt,
    Decode,
    GBand,
    Busiest,
}

pub(super) fn total(f: &Frame, key: fn(&Disk) -> Option<f64>) -> Option<f64> {
    f.system.disks.iter().filter_map(key).reduce(|a, b| a + b)
}

impl Metric {
    fn schedule(self) -> Schedule {
        use Metric::*;
        match self {
            Cpu | Gpu | Vram | Temp | Clock | GBand | Busiest => Schedule::Panel(Refresh::Main),
            Ram | Busy | Pressure | Read | Write => Schedule::Panel(Refresh::Other),
            Prompt | Decode => Schedule::Inference,
        }
    }
    pub(super) fn read(self, f: &Frame, id: &str) -> Option<f64> {
        use Metric::*;
        if !self.schedule().sampled(f) {
            return None;
        }
        match self {
            Cpu => f.system.cpu.usage_pct,
            Gpu => f.gpu(id)?.usage_pct,
            Ram => f.ram_pct(),
            Busy => f
                .system
                .disks
                .iter()
                .filter_map(|d| d.busy_pct)
                .reduce(f64::max),
            Vram => vram_pct(f.gpu(id)?),
            Temp => f.system.cpu.temp_c,
            Clock => f.system.cpu.mhz,
            Pressure => f.system.memory.pressure_pct,
            Read => total(f, |d| d.read_bps).map(|x| x / 1048576.),
            Write => total(f, |d| d.write_bps).map(|x| x / 1048576.),
            Prompt => f.inference.prompt_tps,
            Decode => f.inference.generation_tps,
            GBand => f.gpu(id)?.memory_busy_pct,
            Busiest => f
                .system
                .cpu
                .cores
                .iter()
                .filter_map(|c| c.usage_pct)
                .reduce(f64::max),
        }
        .filter(|x| x.is_finite() && x.abs() < 1e15)
    }
    fn caption(self) -> (&'static str, &'static str) {
        use Metric::*;
        match self {
            Cpu => ("CPU", "%"),
            Gpu => ("GPU", "%"),
            Ram => ("RAM", "%"),
            Busy => ("Disk busy", "%"),
            Vram => ("VRAM", "%"),
            Temp => ("CPU temp", "°C"),
            Clock => ("Frequency", " MHz"),
            Pressure => ("Stalls", "%"),
            Read => ("Read", " MiB/s"),
            Write => ("Write", " MiB/s"),
            Prompt => ("Prompt", " t/s"),
            Decode => ("Generation", " t/s"),
            GBand => ("Memory busy", "%"),
            Busiest => ("Busiest core", "%"),
        }
    }
}

/// A cursor can intersect several independent sampling schedules. Find the
/// closest actual frame on each, keeping earlier samples for exact ties.
struct Samples<'a> {
    main: Option<&'a Frame>,
    other: Option<&'a Frame>,
    inference: Option<&'a Frame>,
}

impl<'a> Samples<'a> {
    fn at(h: &'a History, start: u64, target: u64) -> Self {
        let target = target.max(start);
        let split = h.frames.partition_point(|f| f.elapsed_ms <= target);
        let nearest = |schedule: Schedule| {
            let before = h
                .frames
                .range(..split)
                .rev()
                .take_while(|f| f.elapsed_ms >= start)
                .find(|f| schedule.sampled(f));
            let after = h.frames.range(split..).find(|f| schedule.sampled(f));
            before
                .into_iter()
                .chain(after)
                .min_by_key(|f| f.elapsed_ms.abs_diff(target))
                .map(AsRef::as_ref)
        };
        Self {
            main: nearest(Schedule::Panel(Refresh::Main)),
            other: nearest(Schedule::Panel(Refresh::Other)),
            inference: nearest(Schedule::Inference),
        }
    }

    fn frame(&self, metric: Metric) -> Option<&'a Frame> {
        match metric.schedule() {
            Schedule::Panel(Refresh::Main) => self.main,
            Schedule::Panel(_) => self.other,
            Schedule::Inference => self.inference,
        }
    }

    fn anchor(&self, metrics: &[(Metric, Color)], target: u64) -> Option<&'a Frame> {
        metrics
            .iter()
            .filter_map(|(m, _)| self.frame(*m))
            .min_by_key(|f| (f.elapsed_ms.abs_diff(target), f.elapsed_ms))
    }
}

type Point = (f64, f64);

/// Compact just the last logical pixel column of a contiguous path in place.
/// Keep endpoints and both extrema in traversal order, at their original x.
fn compact_column(points: &mut Vec<Point>, first: usize) {
    if points.len() - first <= 4 {
        return;
    }
    let last = points.len() - 1;
    let (mut low, mut high) = (first, first);
    for i in first + 1..=last {
        if points[i].1 < points[low].1 {
            low = i;
        }
        if points[i].1 > points[high].1 {
            high = i;
        }
    }
    let mut write = first + 1;
    for index in [low.min(high), low.max(high)] {
        if index != first && index != last {
            points[write] = points[index];
            write += 1;
        }
    }
    points[write] = points[last];
    points.truncate(write + 1);
}

fn segments(
    samples: impl Iterator<Item = (u64, Option<Point>)>,
    gap: u64,
    mut draw: impl FnMut(&[Point]),
) {
    let mut points = Vec::new();
    let mut previous = None;
    let mut column = 0;
    let mut pixel = f64::NAN;
    let mut finish = |points: &mut Vec<Point>, column| {
        if points.is_empty() {
            return;
        }
        compact_column(points, column);
        // Flat sensor readings often span many pixels. Keep both ends of
        // each plateau so the exact rise and fall remain at their timestamps.
        let mut write = 0;
        for i in 0..points.len() {
            let point = points[i];
            if write >= 2 && points[write - 1].1 == point.1 && points[write - 2].1 == point.1 {
                write -= 1;
            }
            points[write] = point;
            write += 1;
        }
        draw(&points[..write]);
        points.clear();
    };
    for (time, point) in samples {
        if point.is_none() || previous.is_some_and(|t: u64| t.abs_diff(time) > gap) {
            finish(&mut points, column);
            column = 0;
            pixel = f64::NAN;
        }
        if let Some(p) = point {
            let x = p.0.floor();
            if x != pixel {
                compact_column(&mut points, column);
                column = points.len();
                pixel = x;
            }
            points.push(p);
        }
        previous = Some(time);
    }
    finish(&mut points, column);
}

impl Paint<'_> {
    pub(super) fn readings(&self, group: Refresh) -> impl Iterator<Item = &Frame> {
        let (end, span) = self.span();
        Schedule::Panel(group).readings(self.h, end.saturating_sub(span as u64), end)
    }
    pub(super) fn span(&self) -> (u64, f64) {
        let end = self.f.elapsed_ms;
        let avail = end.saturating_sub(self.h.frames.front().map_or(0, |a| a.elapsed_ms));
        (
            end,
            avail.clamp(10000, self.prefs.history_secs * 1000) as f64,
        )
    }
    pub(super) fn series(&self, r: Rect, metric: Metric, col: Color, max: f64, fill: bool) {
        self.trace(metric.schedule(), r, col, max, fill, |f| {
            metric.read(f, self.id)
        });
    }
    pub(super) fn curve(
        &self,
        r: Rect,
        col: Color,
        max: f64,
        fill: bool,
        read: impl Fn(&Frame) -> Option<f64>,
    ) {
        self.curve_for(self.group, r, col, max, fill, read);
    }
    pub(super) fn curve_for(
        &self,
        group: Refresh,
        r: Rect,
        col: Color,
        max: f64,
        fill: bool,
        read: impl Fn(&Frame) -> Option<f64>,
    ) {
        self.trace(Schedule::Panel(group), r, col, max, fill, read);
    }
    fn trace(
        &self,
        schedule: Schedule,
        r: Rect,
        col: Color,
        max: f64,
        fill: bool,
        read: impl Fn(&Frame) -> Option<f64>,
    ) {
        let (end, span) = self.span();
        let values = schedule
            .readings(self.h, end.saturating_sub(span as u64), end)
            .map(|f| (f.elapsed_ms, read(f)));
        self.trace_values(r, col, max, fill, schedule.gap_limit(self.h, end), values);
    }
    pub(super) fn trace_values(
        &self,
        r: Rect,
        col: Color,
        max: f64,
        fill: bool,
        gap: u64,
        values: impl Iterator<Item = (u64, Option<f64>)>,
    ) {
        let (end, span) = self.span();
        let c = self.c;
        let mut last = None;
        let draw = |pts: &[Point]| {
            if let &[(x, y)] = pts {
                self.dot(x, y, if r.h > 65. { 2. } else { 1.5 }, col);
                return;
            }
            // Cairo's fast antialiaser avoids expensive coverage calculations
            // on long paths. Keep round tips until the points are subpixel.
            let dense = pts.len() as f64 > r.w;
            let fast = dense || pts.len() >= 96;
            let antialias = c.antialias();
            if fast {
                c.set_antialias(cairo::Antialias::Fast);
            }
            c.move_to(pts[0].0, pts[0].1);
            for &(x, y) in &pts[1..] {
                c.line_to(x, y);
            }
            if fill {
                let g = LinearGradient::new(0., r.y, 0., r.y + r.h);
                let (a, b, d) = rgb(col);
                g.add_color_stop_rgba(0., a, b, d, 0.25);
                g.add_color_stop_rgba(1., a, b, d, 0.015);
                c.line_to(pts.last().unwrap().0, r.y + r.h);
                c.line_to(pts[0].0, r.y + r.h);
                let _ = c.set_source(&g);
                let _ = c.fill();
                c.move_to(pts[0].0, pts[0].1);
                for &(x, y) in &pts[1..] {
                    c.line_to(x, y);
                }
            }
            self.color(col, 1.);
            c.set_line_width(if r.h > 65. { 2. } else { 1.65 });
            c.set_line_join(if dense {
                cairo::LineJoin::Bevel
            } else {
                cairo::LineJoin::Round
            });
            let _ = c.stroke();
            if fast {
                c.set_antialias(antialias);
            }
            if dense {
                c.set_line_join(cairo::LineJoin::Round);
            }
        };
        let samples = values.enumerate().map(|(i, (time, value))| {
            let age = end - time;
            let point = value.filter(|v| v.is_finite()).map(|n| {
                let x = r.x + r.w * (1. - age as f64 / span);
                let y = r.y + r.h * (1. - (n / max).clamp(0., 1.));
                (x, y)
            });
            if i == 0 && age <= gap {
                last = point;
            }
            (time, point)
        });
        segments(samples, gap, draw);
        if let Some((x, y)) = last {
            self.dot(x, y, if r.h > 65. { 3.5 } else { 2.2 }, col);
        }
    }
    pub(super) fn activity(&self, r: Rect, g: Rect, mouse: Option<(f64, f64)>) {
        use Metric::*;
        let p = self.p;
        let (title, metrics): (&str, &[(Metric, Color)]) = match self.focus {
            Focus::Inference => (
                "Inference throughput",
                &[(Prompt, p.blue), (Decode, p.teal)],
            ),
            Focus::Graphics => (
                "GPU activity",
                &[(Gpu, p.blue), (Vram, p.lilac), (GBand, p.teal)],
            ),
            Focus::Processor => ("Processor load & heat", &[(Cpu, p.teal), (Temp, p.gold)]),
            Focus::Memory => (
                "Memory pressure",
                &[(Ram, p.lilac), (Pressure, p.gold), (Vram, p.blue)],
            ),
            Focus::Storage => ("Storage throughput", &[(Read, p.blue), (Write, p.gold)]),
            _ => (
                "System activity",
                &[(Cpu, p.teal), (Gpu, p.blue), (Ram, p.lilac), (Busy, p.gold)],
            ),
        };
        // All series share one visible time axis even on mixed schedules.
        let plot = Paint {
            f: self.h.last().unwrap_or(self.f),
            ..*self
        };
        let (end, span) = plot.span();
        let target = mouse
            .filter(|&(x, y)| g.contains(x, y))
            .map(|(x, _)| end.saturating_sub(((g.x + g.w - x) / g.w * span).round() as u64));
        let start = end.saturating_sub(span as u64);
        let mut selected = Samples::at(self.h, start, target.unwrap_or(end));
        let cursor = target.and_then(|t| selected.anchor(metrics, t));
        if let Some(frame) = cursor {
            // A slow poll can be seconds away from the pointer. Compare
            // system context at the marked inference timestamp. For mixed
            // charts keep the same device samples as the visible dots.
            if self.focus == Focus::Inference {
                selected = Samples::at(self.h, start, frame.elapsed_ms);
            }
            let event = self.h.events.iter().rev().find(|e| e.0 == frame.elapsed_ms);
            let context = event.map(|e| e.1.clone()).unwrap_or_else(|| {
                let g = selected.main.and_then(|f| f.gpu(self.id));
                format!(
                    "CPU {}  ·  {} GHz    GPU {}  ·  {} W    PSI {}",
                    temp(selected.main.and_then(|f| f.system.cpu.temp_c)),
                    fmt(
                        selected
                            .main
                            .and_then(|f| f.system.cpu.mhz)
                            .map(|v| v / 1000.),
                        2,
                        ""
                    ),
                    temp(g.and_then(|v| v.temp_c)),
                    fmt(g.and_then(|v| v.power_w), 1, ""),
                    fmt(
                        selected.other.and_then(|f| f.system.memory.pressure_pct),
                        2,
                        "%"
                    )
                )
            });
            if r.w >= 680. {
                self.fit(
                    rect(r.x + 240., r.y + 30., r.w - 345., 0.),
                    13.,
                    p.soft,
                    false,
                    &context,
                );
            }
        }
        self.heading(
            r,
            title,
            p.teal,
            &if let Some(f) = cursor {
                precise_time(f.epoch_ms)
            } else if self.prefs.focus == Focus::Auto {
                "Auto focus".into()
            } else {
                "Pinned".into()
            },
        );
        let mut max = if matches!(self.focus, Focus::Storage | Focus::Inference) {
            1.
        } else {
            100.0_f64
        };
        for (i, &(m, col)) in metrics.iter().enumerate() {
            let (label, unit) = m.caption();
            if matches!(
                self.focus,
                Focus::Storage | Focus::Inference | Focus::Processor
            ) {
                for a in self
                    .h
                    .frames
                    .iter()
                    .rev()
                    .take_while(|a| end.saturating_sub(a.elapsed_ms) as f64 <= span)
                {
                    if let Some(n) = m.read(a, self.id) {
                        max = max.max(n);
                    }
                }
            }
            let w = (r.w - 40.) / metrics.len() as f64;
            let x = r.x + 22. + w * i as f64;
            self.dot(x + 4., r.y + 57., 4., col);
            self.fit(
                rect(x + 16., r.y + 62., w - 18., 0.),
                13.,
                p.soft,
                false,
                if w < 106. && label == "Disk busy" {
                    "Disk"
                } else {
                    label
                },
            );
            let y = r.y + 95.;
            let n = selected.frame(m).and_then(|f| m.read(f, self.id));
            let value = fmt(n, if n.is_some_and(|v| v >= 100.) { 0 } else { 1 }, "");
            let sz = if w < 109. { 21. } else { 27. };
            let len = self.text(x, y, sz, p.ink, true, &value);
            if n.is_some() {
                self.text(x + len + 3., y, 14., col, true, unit);
            }
        }
        if max != 100. {
            let step = 10_f64.powf(max.log10().floor() - 1.);
            max = (max * 1.08 / step).ceil() * step;
        }
        for i in 0..=4 {
            let y = g.y + g.h * i as f64 / 4.;
            let label = max * (1. - i as f64 / 4.);
            self.right(
                g.x - 12.,
                y + 4.,
                12.,
                p.dim,
                &if max < 4. {
                    format!("{label:.1}")
                } else if label >= 10000. {
                    format!("{:.0}k", label / 1000.)
                } else {
                    format!("{label:.0}")
                },
            );
            self.line(g.x, y, g.x + g.w, y, p.edge, 1.);
        }
        let ticks = if g.w > 520. { 6 } else { 3 };
        for i in 0..=ticks {
            let x = g.x + g.w * i as f64 / ticks as f64;
            self.line(x, g.y, x, g.y + g.h, p.edge, 0.75);
            let t = span * (1. - i as f64 / ticks as f64) / 1000.;
            let label = if i == ticks {
                clock(plot.f.epoch_ms)
            } else if t >= 120. {
                format!("−{:.1}m", t / 60.)
            } else {
                format!("−{t:.0}s")
            };
            self.right(x + 12., g.y + g.h + 24., 12., p.dim, &label);
        }
        for &(t, _) in &self.h.events {
            let age = end.saturating_sub(t) as f64;
            if age <= span {
                let x = g.x + g.w * (1. - age / span);
                self.color(p.gold, 1.);
                self.c.move_to(x - 4., g.y - 8.);
                self.c.line_to(x + 4., g.y - 8.);
                self.c.line_to(x, g.y - 1.);
                self.c.close_path();
                let _ = self.c.fill();
            }
        }
        for &(m, col) in metrics {
            plot.series(g, m, col, max, true);
        }
        if let Some(anchor) = cursor {
            let position =
                |f: &Frame| g.x + g.w * (1. - end.saturating_sub(f.elapsed_ms) as f64 / span);
            let x = position(anchor);
            self.line(x, g.y, x, g.y + g.h, p.soft, 1.);
            for &(m, col) in metrics {
                let Some(f) = selected.frame(m) else { continue };
                if let Some(v) = m.read(f, self.id) {
                    self.dot(
                        position(f),
                        g.y + g.h * (1. - (v / max).clamp(0., 1.)),
                        4.,
                        col,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn mixed() -> History {
        let mut h = History::default();
        for (time, refresh) in [
            (0, Refresh::All),
            (300, Refresh::Main),
            (500, Refresh::Other),
            (600, Refresh::Main),
            (900, Refresh::Main),
            (1000, Refresh::Other),
            (1200, Refresh::Main),
        ] {
            let mut f = Frame {
                elapsed_ms: time,
                refresh,
                ..Default::default()
            };
            // Deliberately populate the held fields to catch accidental use.
            f.system.cpu.usage_pct = Some(time as f64 / 20.);
            f.system.memory.used_bytes = Some(time);
            f.system.memory.total_bytes = Some(2000);
            f.inference.prompt_tps = Some(8.);
            h.add(f);
        }
        h
    }

    #[test]
    fn mixed_cursor_and_labels_use_only_their_own_refreshes() {
        use Metric::*;
        let h = mixed();
        let selected = Samples::at(&h, 0, 515);
        for m in [Cpu, Gpu, Vram, Temp, Clock, GBand, Busiest] {
            assert_eq!(selected.frame(m).unwrap().elapsed_ms, 600);
        }
        for m in [Ram, Busy, Pressure, Read, Write, Prompt, Decode] {
            assert_eq!(selected.frame(m).unwrap().elapsed_ms, 500);
        }
        assert_eq!(Cpu.read(selected.main.unwrap(), ""), Some(30.));
        assert_eq!(Ram.read(selected.other.unwrap(), ""), Some(25.));
        assert_eq!(Cpu.read(selected.other.unwrap(), ""), None);
        assert_eq!(Prompt.read(selected.main.unwrap(), ""), None);
        let mixed = [(Cpu, 0), (Ram, 0)];
        assert_eq!(selected.anchor(&mixed, 515).unwrap().elapsed_ms, 500);
        assert_eq!(selected.anchor(&[(Gpu, 0)], 515).unwrap().elapsed_ms, 600);
        assert_eq!(Samples::at(&h, 0, 750).frame(Ram).unwrap().elapsed_ms, 500);
        assert_eq!(
            Samples::at(&h, 0, 1200).frame(Ram).unwrap().elapsed_ms,
            1000
        );
        assert!(Samples::at(&h, 1050, 1200).frame(Ram).is_none());
        let start = Samples::at(&h, 0, 0);
        assert!(std::ptr::eq(start.main.unwrap(), start.other.unwrap()));
    }

    fn inference_history(panel_ms: u64, poll_ms: u64) -> History {
        let mut h = History::default();
        for time in (0..=poll_ms * 6).step_by(panel_ms as usize) {
            let mut f = Frame {
                elapsed_ms: time,
                ..Default::default()
            };
            let age = time % poll_ms;
            f.inference.age_ms = Some(age);
            // Held fields must be excluded from the scale, cursor and line.
            f.inference.prompt_tps = Some(if age == 0 { time as f64 } else { 1e6 });
            f.inference.generation_tps = (time != poll_ms * 2).then_some(time as f64);
            h.add(f);
        }
        h
    }

    #[test]
    fn inference_cursor_snaps_to_actual_polls_including_failed_measurements() {
        use Metric::*;
        let h = inference_history(50, 1000);
        let selected = Samples::at(&h, 0, 1500);
        assert_eq!(selected.frame(Cpu).unwrap().elapsed_ms, 1500);
        assert_eq!(selected.frame(Ram).unwrap().elapsed_ms, 1500);
        assert_eq!(selected.frame(Prompt).unwrap().elapsed_ms, 1000);
        assert_eq!(
            selected.anchor(&[(Decode, 0)], 1500).unwrap().elapsed_ms,
            1000
        );
        assert_eq!(Prompt.read(selected.main.unwrap(), ""), None);
        let failed = Samples::at(&h, 0, 1510).frame(Decode).unwrap();
        assert_eq!(failed.elapsed_ms, 2000);
        assert_eq!(Decode.read(failed, ""), None);
        assert_eq!(Prompt.read(failed, ""), Some(2000.));
        assert_eq!(
            Samples::at(&h, 1001, 1050)
                .frame(Prompt)
                .unwrap()
                .elapsed_ms,
            2000
        );
    }

    #[test]
    fn slow_inference_joins_actual_polls_and_breaks_on_missing_values() {
        for (panel, period) in [(50, 500), (100, 1000), (50, 2000), (50, 5000), (2000, 6000)] {
            let h = inference_history(panel, period);
            let schedule = Schedule::Inference;
            let end = 6 * period;
            let gap = schedule.gap_limit(&h, end);
            assert!(gap > period && gap < period * 2);
            let paths = |metric: Metric, skip| {
                let mut groups = Vec::new();
                let points = schedule
                    .readings(&h, 0, end)
                    .filter(|f| f.elapsed_ms != skip)
                    .map(|f| {
                        let point = metric.read(f, "").map(|v| (f.elapsed_ms as f64, v));
                        (f.elapsed_ms, point)
                    });
                segments(points, gap, |path| {
                    groups.push(path.iter().map(|p| p.1 as u64 / period).collect::<Vec<_>>())
                });
                groups
            };
            assert_eq!(paths(Metric::Prompt, u64::MAX), [vec![6, 5, 4, 3, 2, 1, 0]]);
            // One metric was absent at poll 2, while the other was present.
            assert_eq!(
                paths(Metric::Decode, u64::MAX),
                [vec![6, 5, 4, 3], vec![1, 0]]
            );
            // A missed poll also splits the trace and preserves a lone point.
            assert_eq!(
                paths(Metric::Decode, 4 * period),
                [vec![6, 5], vec![3], vec![1, 0]]
            );
        }
    }

    #[test]
    fn custom_curve_uses_another_group_without_reading_future_frames() {
        let h = mixed();
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 256, 64).unwrap();
        let c = Context::new(&surface).unwrap();
        let paint = Paint {
            c: &c,
            p: colors(false),
            h: &h,
            group: Refresh::Other,
            f: h.latest_for(Refresh::Other).unwrap(),
            prefs: &Preferences::default(),
            id: "",
            focus: Focus::Overview,
        };
        let observed = RefCell::new(Vec::new());
        paint.curve_for(Refresh::Main, rect(5., 5., 240., 40.), 0, 100., true, |f| {
            observed.borrow_mut().push(f.elapsed_ms);
            f.system.cpu.usage_pct
        });
        assert_eq!(observed.into_inner(), [900, 600, 300, 0]);
        c.status().unwrap();
    }

    #[test]
    fn dense_columns_keep_exact_endpoints_and_extrema_in_both_orders() {
        let values = [5., 9., 6., 2., 4., 7., 3., 1., 4., 8., 3., 6.];
        let points: Vec<Point> = values
            .iter()
            .enumerate()
            .map(|(i, y)| ((11 - i) as f64 / 6., *y))
            .collect();
        let expected = [0, 1, 3, 5, 6, 7, 9, 11].map(|i| points[i]);
        let mut paths = Vec::new();
        segments(
            points
                .into_iter()
                .enumerate()
                .map(|(i, p)| (600 - i as u64 * 50, Some(p))),
            125,
            |path| paths.push(path.to_vec()),
        );
        assert_eq!(paths, [expected]);
    }

    #[test]
    fn flat_20hz_series_preserves_spikes_and_breaks_in_the_same_pixel() {
        let mut paths = Vec::new();
        let point = |i: u64| (i as f64 / 100., if i == 9002 { 91. } else { 50. });
        let samples = (0..=18000)
            .rev()
            .filter(|i| !(9005..9009).contains(i))
            .map(|i| (i * 50, (i != 9000).then(|| point(i))));
        segments(samples, 125, |path| paths.push(path.to_vec()));
        assert_eq!(
            paths,
            [
                vec![point(18000), point(9009)],
                vec![point(9004), point(9003), point(9002), point(9001)],
                vec![point(8999), point(0)],
            ]
        );
    }
}
