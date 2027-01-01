//! Resolve by device or sensor identity for every point, even after hotplug.
use super::*;

enum Source<'a> {
    Package,
    Ccd(&'a str),
    Gpu(&'a str, bool),
    Drive(&'a str),
    Other(&'a str, usize),
}

struct Reading<'a> {
    label: String,
    source: Source<'a>,
    /// The latest measurement. It decides the scale and the colour.
    value: f64,
    /// False while the selected sample lacks this measurement.
    current: bool,
}

impl Reading<'_> {
    // Resolve each sensor by identity only once per visible sample. Reuse the
    // same buffer for every channel and include missing readings as gaps.
    fn trace(
        &self,
        paint: &Paint<'_>,
        band: Rect,
        color: Color,
        expanded: bool,
        samples: &mut Vec<(u64, Option<f64>)>,
    ) -> (f64, f64) {
        let (mut lo, mut hi) = (self.value, self.value);
        samples.clear();
        for f in paint.readings(self.source.group()) {
            let value = self.source.read(f);
            if let Some(v) = value {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            samples.push((f.elapsed_ms, value));
        }
        let spread = if expanded {
            (hi - lo + 1.).max(4.)
        } else {
            (hi - lo + 2.).max(6.)
        };
        let base = (hi + lo - spread) * 0.5;
        let values = samples.iter().map(|&(t, v)| (t, v.map(|n| n - base)));
        paint.trace_values(
            band,
            color,
            spread,
            true,
            charts::panel_gap(paint.h, self.source.group(), paint.f.elapsed_ms),
            values,
        );
        (lo, hi)
    }
}

impl Source<'_> {
    fn group(&self) -> Refresh {
        match self {
            Self::Package | Self::Ccd(_) | Self::Gpu(_, _) => Refresh::Main,
            Self::Other(..) | Self::Drive(_) => Refresh::Other,
        }
    }
    /// The same channel in another sample, whatever its position there.
    fn same(&self, other: &Source<'_>) -> bool {
        match (self, other) {
            (Self::Package, Source::Package) => true,
            (Self::Gpu(a, hotspot), Source::Gpu(b, other)) => hotspot == other && a == b,
            (Self::Ccd(a), Source::Ccd(b))
            | (Self::Drive(a), Source::Drive(b))
            | (Self::Other(a, _), Source::Other(b, _)) => a == b,
            _ => false,
        }
    }
    fn label(&self, f: &Frame) -> String {
        match self {
            Self::Package => format!(
                "CPU · {}",
                f.system.cpu.temp_source.as_deref().unwrap_or("Package")
            ),
            Self::Ccd(key) => key.replace("Tccd", "CCD "),
            Self::Gpu(id, hotspot) => {
                let index = f.gpus.iter().position(|g| g.id == *id).unwrap_or(0);
                let vendor = &f.gpus[index].vendor;
                let mut name = format!("{vendor} GPU");
                if f.gpus.iter().filter(|g| g.vendor == *vendor).count() > 1 {
                    name = format!("{name} {}", index + 1);
                }
                if *hotspot {
                    name += " hotspot";
                }
                name
            }
            Self::Drive(name) | Self::Other(name, _) => (*name).to_owned(),
        }
    }
    fn read(&self, f: &Frame) -> Option<f64> {
        match self {
            Self::Package => f.system.cpu.temp_c,
            Self::Ccd(key) => f
                .system
                .cpu
                .ccd_c
                .iter()
                .find(|(k, _)| k == key)
                .map(|v| v.1),
            Self::Gpu(id, true) => f.gpu(id)?.hotspot_c,
            Self::Gpu(id, false) => f.gpu(id)?.temp_c,
            Self::Drive(name) => f.system.disks.iter().find(|d| d.name == *name)?.temp_c,
            Self::Other(name, index) => f
                .sensors
                .get(*index)
                .filter(|s| s.name == *name)
                .or_else(|| f.sensors.iter().find(|s| s.name == *name))
                .map(|s| s.temp_c),
        }
        .filter(|x| x.is_finite() && x.abs() < 1000.)
    }
}

/// Every channel with a measurement in this sample, in the order of the collectors.
fn measured(f: &Frame) -> impl Iterator<Item = (Source<'_>, f64)> {
    std::iter::once(Source::Package)
        .chain(f.system.cpu.ccd_c.iter().map(|(name, _)| Source::Ccd(name)))
        .chain(
            f.gpus
                .iter()
                .flat_map(|g| [Source::Gpu(&g.id, false), Source::Gpu(&g.id, true)]),
        )
        .chain(f.system.disks.iter().map(|d| Source::Drive(&d.name)))
        .chain(
            f.sensors
                .iter()
                .enumerate()
                .map(|(i, s)| Source::Other(&s.name, i)),
        )
        .filter_map(|source| source.read(f).map(|value| (source, value)))
}

fn readings(f: &Frame) -> Vec<Reading<'_>> {
    measured(f)
        .map(|(source, value)| Reading {
            label: source.label(f),
            source,
            value,
            current: true,
        })
        .collect()
}

/// The channels of a sample and those measured shortly before it, in a steady order.
/// A driver can miss one reading. Without its row, all other rows would change their
/// place, height and text size for a single sample.
fn channels<'a>(h: &'a History, f: &'a Frame) -> Vec<Reading<'a>> {
    let mut out = readings(f);
    for earlier in recent(h, f) {
        let mut row = 0;
        for (source, value) in measured(earlier) {
            // The next row matches unless a channel came or went in between.
            if let Some(i) = (row..out.len())
                .chain(0..row)
                .find(|&i| out[i].source.same(&source))
            {
                row = i + 1;
                continue;
            }
            out.insert(
                row,
                Reading {
                    label: source.label(earlier),
                    source,
                    value,
                    current: false,
                },
            );
            row += 1;
        }
    }
    out
}

pub(super) fn temperatures(f: &Frame) -> Vec<(String, f64)> {
    readings(f)
        .into_iter()
        .map(|s| (s.label, s.value))
        .collect()
}

impl Paint<'_> {
    pub(super) fn thermals(&self, r: Rect, inspecting: bool) {
        let p = self.p;
        let readings = channels(self.h, self.f);
        let count = readings.len();
        let columns = if count <= 9 {
            1
        } else if count > 24 && r.w > 450. {
            3
        } else {
            2
        };
        let max_rows = ((r.h - 52.) / 24.).floor() as usize;
        let shown = count.min(max_rows * columns);
        let hint = if inspecting {
            precise_time(self.f.epoch_ms)
        } else if count > shown {
            format!("{shown}/{count} sensors")
        } else {
            format!("{count} sensors")
        };
        self.heading(r, "Thermals", p.gold, &hint);
        if shown == 0 {
            self.text(
                r.x + 20.,
                r.y + 73.,
                14.,
                p.dim,
                false,
                "No readable temperatures",
            );
            return;
        }
        let rows = shown.div_ceil(columns);
        let row = (r.h - 54.) / rows as f64;
        let gap = 16.;
        let col = (r.w - 2. * gap - (columns - 1) as f64 * gap) / columns as f64;
        let mut samples = Vec::new();
        for (i, s) in readings.iter().take(shown).enumerate() {
            let x = r.x + gap + (col + gap) * (i / rows) as f64;
            let y = r.y + 44. + row * (i % rows) as f64;
            let color = match s.value {
                v if v >= 85. => p.red,
                v if v >= 60. => p.gold,
                v if v >= 45. => p.teal,
                _ => p.blue,
            };
            let label = s
                .label
                .strip_prefix("NCT6687 · ")
                .unwrap_or(&s.label)
                .replace("AMD TSI Addr ", "AMD TSI ")
                .replace(" · Sensor ", " · S");
            let size = if row < 30. { 11.5 } else { 13. };
            let value = temp(s.current.then_some(s.value));
            self.font(size + 1., true);
            let value_width = self.width(&value);
            self.fit(
                rect(x, y + size, col - value_width - 5., 0.),
                size,
                p.soft,
                false,
                &label,
            );
            self.text(
                x + col - value_width,
                y + size,
                size + 1.,
                if s.current { color } else { p.dim },
                true,
                &value,
            );
            let band = rect(x, y + size + 3., col, (row - size - 8.).max(3.));
            self.line(x, band.y + band.h, x + col, band.y + band.h, p.edge, 0.8);
            s.trace(self, band, color, false, &mut samples);
        }
    }
}

// A scrollable snapshot keeps the scales and labels steady while inspecting
// a specific interval. Clip work to the handful of graphs on screen.
pub(crate) fn sensor_count(history: &History) -> usize {
    history
        .latest_for(Refresh::Other)
        .or_else(|| history.last())
        .map_or(0, |f| channels(history, f).len())
}
pub(crate) fn atlas(c: &Context, w: f64, h: &History, prefs: &Preferences, light: bool) {
    let Some(f) = h.latest_for(Refresh::Other).or_else(|| h.last()) else {
        return;
    };
    let p = colors(light);
    let d = Paint {
        group: Refresh::Other,
        c,
        p,
        h,
        f,
        prefs,
        id: &prefs.gpu_id,
        focus: Focus::Auto,
    };
    d.color(p.bg, 1.);
    let _ = c.paint();
    let sensors = channels(h, f);
    if sensors.is_empty() {
        d.text(
            22.,
            36.,
            16.,
            p.soft,
            false,
            "No temperature data for this sample",
        );
        return;
    }
    let (_, span) = d.span();
    let mut samples = Vec::new();
    let clip = c.clip_extents().ok();
    for (i, s) in sensors.iter().enumerate() {
        let y = i as f64 * 133. + 9.;
        if clip.is_some_and(|(_, top, _, bottom)| top > y + 124. || bottom < y) {
            continue;
        }
        d.fill(rect(10., y, w - 20., 123.), 9., p.panel, 1.);
        d.fit(rect(28., y + 25., w - 163., 0.), 15., p.ink, true, &s.label);
        let value = fmt(s.current.then_some(s.value), 1, "°C");
        d.right(w - 27., y + 25., 17., p.gold, &value);
        let g = rect(28., y + 39., w - 57., 52.);
        for j in 0..=4 {
            let x = g.x + g.w * j as f64 / 4.;
            d.line(x, g.y, x, g.y + g.h, p.edge, 1.);
        }
        d.line(g.x, g.y + g.h, g.x + g.w, g.y + g.h, p.edge, 1.);
        let (lo, hi) = s.trace(&d, g, p.gold, true, &mut samples);
        d.text(
            28.,
            y + 111.,
            13.,
            p.soft,
            false,
            &format!("Low  {lo:.1}°C      High  {hi:.1}°C"),
        );
        d.right(
            w - 27.,
            y + 111.,
            12.,
            p.dim,
            &format!("−{:.0} s   /   {}", span / 1000., clock(f.epoch_ms)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::painted, *};
    use sc7_vitals::thermal::Sensor;
    #[test]
    fn thermal_scale_and_trace_share_the_inspected_window_and_missing_samples() {
        let mut h = History::default();
        for (elapsed_ms, refresh, temp) in [
            (0, Refresh::All, Some(97.)), // outside the 30 s window
            (100, Refresh::Other, Some(41.)),
            (200, Refresh::Main, Some(94.)), // held, not an auxiliary update
            (300, Refresh::Other, None),
            (30100, Refresh::Other, Some(48.)),
            (30200, Refresh::Other, Some(99.)), // after the cursor
        ] {
            let mut frame = Frame {
                elapsed_ms,
                refresh,
                ..Default::default()
            };
            if let Some(temp_c) = temp {
                frame.sensors.push(Sensor {
                    name: "Board".into(),
                    temp_c,
                });
            }
            h.add(frame);
        }
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 128, 48).unwrap();
        let c = Context::new(&surface).unwrap();
        let prefs = Preferences {
            history_secs: 30,
            ..Default::default()
        };
        let paint = Paint {
            c: &c,
            p: colors(false),
            h: &h,
            f: &h.frames[4],
            prefs: &prefs,
            id: "",
            group: Refresh::Other,
            focus: Focus::Auto,
        };
        let mut samples = vec![(9, Some(123.))];
        let sensor = readings(paint.f).pop().unwrap();
        for expanded in [false, true] {
            assert_eq!(
                sensor.trace(
                    &paint,
                    rect(0., 0., 128., 42.),
                    paint.p.gold,
                    expanded,
                    &mut samples
                ),
                (41., 48.)
            );
            assert_eq!(samples, [(30100, Some(48.)), (300, None), (100, Some(41.))]);
        }
        c.status().unwrap();
    }

    /// Ten channels at 100 ms. `change` takes readings out of single samples.
    fn board(samples: u64, change: impl Fn(u64, &mut Frame)) -> History {
        let mut h = History::default();
        for step in 0..samples {
            let mut f = Frame {
                elapsed_ms: step * 100,
                sensors: (0..9)
                    .map(|i| Sensor {
                        name: format!("Board {i}"),
                        temp_c: 40. + i as f64,
                    })
                    .collect(),
                ..Default::default()
            };
            f.system.cpu.temp_c = Some(50.);
            change(step, &mut f);
            h.add(f);
        }
        h
    }

    #[test]
    fn a_missed_reading_keeps_its_row_until_the_channel_stays_away() {
        let h = board(400, |step, f| match step {
            20 => drop(f.sensors.remove(4)),
            21 => f.sensors.clear(),
            22 => f.system.cpu.temp_c = None,
            30.. => drop(f.sensors.remove(4)),
            _ => {}
        });
        let rows = |step: usize| channels(&h, &h.frames[step]);
        let names = |step| -> Vec<_> { rows(step).into_iter().map(|r| r.label).collect() };
        let missing = |step| -> Vec<_> {
            rows(step)
                .into_iter()
                .filter(|r| !r.current)
                .map(|r| r.label)
                .collect()
        };
        let all = names(0);
        assert_eq!(all.len(), 10);
        assert_eq!(missing(19), [""; 0]);
        assert_eq!(missing(20), ["Board 4"]);
        assert_eq!(missing(21), all[1..]);
        assert_eq!(missing(22), ["CPU · Package"]);
        // Measured last at 2.9 s. Its row stays for 30 s and then goes.
        for step in [20, 21, 22, 23, 30, 329] {
            assert_eq!(names(step), all);
        }
        assert_eq!(names(330).len(), 9);
        assert!(!names(330).contains(&all[5]));
    }

    #[test]
    fn a_missed_reading_leaves_every_other_row_as_it_was() {
        // Ten channels fill two columns, nine only one with taller rows.
        let (w, h) = (560, 330);
        let image = |miss: bool| {
            let history = board(120, |step, f| {
                if miss && step == 119 {
                    f.sensors.remove(4);
                }
            });
            painted(w, h, &history, |d, r| d.thermals(r, false))
        };
        let (whole, missed) = (image(false), image(true));
        assert_ne!(whole, missed);
        // "Board 4" is the sixth channel, on top of the second column.
        let own = 44..44 + (h as usize - 54) / 5;
        for (y, (a, b)) in whole.iter().zip(&missed).enumerate() {
            let same = if own.contains(&y) {
                a.len() / 2
            } else {
                a.len()
            };
            assert_eq!(a[..same], b[..same], "line {y}");
        }
    }

    #[test]
    fn full_history_includes_channels_beyond_card_capacity() {
        let mut h = History::default();
        let mut f = Frame {
            sensors: (0..42)
                .map(|i| Sensor {
                    name: format!("sensor {i}"),
                    temp_c: 20. + i as f64,
                })
                .collect(),
            ..Default::default()
        };
        let key = Source::Other("sensor 3", 3);
        assert_eq!(key.read(&f), Some(23.));
        h.add(f.clone());
        f.sensors.remove(2);
        f.elapsed_ms = 1000;
        assert_eq!(key.read(&f), Some(23.));
        h.add(f);
        // The missing channel keeps its row for now.
        assert_eq!(sensor_count(&h), 42);
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 560, 440).unwrap();
        let c = Context::new(&surface).unwrap();
        c.translate(0., -5100.);
        atlas(&c, 560., &h, &Preferences::default(), false);
        c.status().unwrap();
    }
}
