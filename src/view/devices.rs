//! Aligned utilization diagrams for the dedicated CPU and GPU views.
use super::*;
use charts::Metric;

pub(super) fn plot(r: Rect, which: Focus) -> Rect {
    let reserve = if which == Focus::Processor { 39. } else { 123. };
    rect(r.x + 54., r.y + 133., r.w - 77., r.h - 133. - reserve)
}

impl Paint<'_> {
    /// One history per physical core. All cells use the same 0–100% scale
    /// so a single busy core stays visible even with low aggregate load.
    pub(super) fn per_core(&self, r: Rect) {
        let cores = &self.f.system.cpu.cores;
        let n = cores.len().min(32);
        let p = self.p;
        let caption = if n < cores.len() {
            format!("First {n} of {}   /   0–100%", cores.len())
        } else {
            format!("{n} cores   /   0–100%")
        };
        self.heading(r, "Per-core load", p.teal, &caption);
        if n == 0 {
            self.text(
                r.x + 20.,
                r.y + 63.,
                14.,
                p.soft,
                false,
                "Per-core counters unavailable",
            );
            return;
        }
        let width = r.w - 40.;
        let columns = if n <= 16 { n.min(4) } else { 8 };
        let rows = n.div_ceil(columns);
        let stride = (width + 10.) / columns as f64;
        let row = (r.h - 54.) / rows as f64;
        let dense = stride < 70.;
        let highest = cores.iter().filter_map(|c| c.usage_pct).reduce(f64::max);
        for (i, core) in cores.iter().take(n).enumerate() {
            let x = r.x + 20. + (i % columns) as f64 * stride;
            let y = r.y + 43. + (i / columns) as f64 * row;
            let w = stride - 10.;
            let busiest = highest.is_some_and(|v| v > 0. && core.usage_pct == Some(v));
            let color = if busiest { p.blue } else { p.teal };
            let label = if dense {
                format!("{i:02}")
            } else {
                format!("C{i:02}")
            };
            self.text(
                x,
                y + 12.,
                if dense { 10. } else { 12. },
                p.soft,
                false,
                &label,
            );
            if w >= 53. {
                self.right(
                    x + w,
                    y + 12.,
                    if dense { 10. } else { 13. },
                    color,
                    &pct(core.usage_pct),
                );
            }
            let band = rect(x, y + 17., w, row - 24.);
            self.line(x, band.y + band.h, x + w, band.y + band.h, p.track, 1.);
            self.curve(band, color, 100., true, |frame| {
                let reading = frame.system.cpu.cores.get(i)?;
                // A CPU going offline can move another core into this slot.
                if (reading.package, reading.die, reading.id) != (core.package, core.die, core.id)
                    || reading.threads.first().map(|t| t.id) != core.threads.first().map(|t| t.id)
                {
                    return None;
                }
                reading.usage_pct
            });
        }
    }

    pub(super) fn device(&self, r: Rect, which: Focus, mouse: Option<(f64, f64)>) {
        let cpu = which == Focus::Processor;
        let p = self.p;
        let g = plot(r, which);
        let (end, span) = self.span();
        let cursor = mouse.filter(|&(x, y)| g.contains(x, y)).and_then(|(x, _)| {
            let t = end.saturating_sub(((g.x + g.w - x) / g.w * span).round() as u64);
            nearest_frame(self.h, t, true)
        });
        let f = cursor.unwrap_or(self.f);
        let chip = &f.system.cpu;
        let gpu = f.gpu(self.id);
        let main = if cpu { p.teal } else { p.blue };
        let second = if cpu { p.blue } else { p.lilac };
        let (key, other) = if cpu {
            (Metric::Cpu, Metric::Busiest)
        } else {
            (Metric::Gpu, Metric::GBand)
        };
        let x = r.x + 20.;
        let y = r.y;
        let w = r.w - 40.;
        let b = y + r.h;
        let threads = chip.cores.iter().map(|c| c.threads.len()).sum::<usize>();
        let tag = if cursor.is_some() {
            precise_time(f.epoch_ms)
        } else if cpu {
            format!("{} cores   /   {threads} threads", chip.cores.len())
        } else {
            gpu.map(|dev| format!("{}   /   {} GPUs", dev.source, f.gpus.len()))
                .unwrap_or_else(|| "Unavailable".into())
        };
        self.heading(
            r,
            if cpu {
                "CPU utilization"
            } else {
                "GPU utilization"
            },
            main,
            &tag,
        );
        let name = if cpu {
            chip.model.as_str()
        } else {
            gpu.map_or("No matching device", |d| d.name.as_str())
        };
        self.fit(rect(x, y + 56., w - 86., 0.), 15., p.soft, false, name);
        let right = x + w;
        self.fill(rect(right - 79., y + 38., 79., 24.), 7., p.teal, 0.09);
        self.right(
            right - 19.,
            y + 54.,
            11.5,
            p.teal,
            if self.prefs.fixed_scale {
                "0–100%"
            } else {
                "Auto scale"
            },
        );
        self.line(right - 14., y + 49., right - 10.5, y + 52.5, p.teal, 1.4);
        self.line(right - 10.5, y + 52.5, right - 7., y + 49., p.teal, 1.4);

        for (i, (label, value, color)) in [
            (
                if cpu { "≈ Total load" } else { "GPU load" },
                fmt(key.read(f, self.id), 1, "%"),
                main,
            ),
            (
                if cpu {
                    "≈ Busiest core"
                } else {
                    "Memory busy"
                },
                fmt(other.read(f, self.id), 1, "%"),
                second,
            ),
            (
                if cpu { "≈ Frequency" } else { "Core clock" },
                if cpu {
                    fmt(chip.mhz.map(|n| n / 1000.), 2, " GHz")
                } else {
                    fmt(gpu.and_then(|v| v.core_mhz), 0, " MHz")
                },
                p.ink,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let xx = x + i as f64 * w / 3.;
            let offset = if i < 2 {
                self.dot(xx + 4., y + 79., 4., color);
                15.
            } else {
                0.
            };
            self.fit(
                rect(xx + offset, y + 84., w / 3. - offset - 3., 0.),
                13.,
                p.soft,
                false,
                label,
            );
            self.fit(
                rect(xx, y + 112., w / 3. - 4., 0.),
                if w < 390. { 21. } else { 24. },
                color,
                true,
                &value,
            );
        }

        // Scale to round percentages in quiet periods. The bound is always
        // visible and includes every nonmissing point in the selected range.
        let max = if self.prefs.fixed_scale {
            100.
        } else {
            let peak = self
                .readings(Refresh::Main)
                .flat_map(|s| [key.read(s, self.id), other.read(s, self.id)])
                .flatten()
                .fold(0., f64::max);
            [10., 20., 40., 60., 80., 100.]
                .into_iter()
                .find(|m| *m >= peak * 1.04)
                .unwrap_or(100.)
        };
        let intervals = if max == 10. { 5 } else { 4 };
        for i in 0..=intervals {
            let t = i as f64 / intervals as f64;
            let yy = g.y + g.h * t;
            self.line(g.x, yy, g.x + g.w, yy, p.edge, 1.);
            self.right(
                g.x - 8.,
                yy + 4.,
                11.5,
                p.dim,
                &format!("{:.0}%", max * (1. - t)),
            );
        }
        let ticks = if g.w > 480. { 6 } else { 4 };
        for i in 0..=ticks {
            let k = i as f64 / ticks as f64;
            let xx = g.x + k * g.w;
            self.line(xx, g.y, xx, g.y + g.h, p.edge, 0.8);
            let age = (1. - k) * span / 1000.;
            let label = if i == ticks {
                clock(self.f.epoch_ms)
            } else if age >= 120. {
                format!("−{:.1}m", age / 60.)
            } else {
                format!("−{age:.0}s")
            };
            self.right(
                xx + if i == ticks { 3. } else { 13. },
                g.y + g.h + 18.,
                11.5,
                p.dim,
                &label,
            );
        }
        self.series(g, other, second, max, false);
        self.series(g, key, main, max, true);
        if cursor.is_some() {
            let xx = g.x + g.w * (1. - end.saturating_sub(f.elapsed_ms) as f64 / span);
            self.line(xx, g.y, xx, g.y + g.h, p.soft, 1.);
            for (metric, color) in [(key, main), (other, second)] {
                if let Some(v) = metric.read(f, self.id) {
                    self.dot(xx, g.y + g.h * (1. - v / max), 4., color);
                }
            }
        }
        if cpu {
            return;
        }
        if let Some(dev) = gpu {
            self.pair(
                x,
                b - 83.,
                w,
                "≈ VRAM allocated",
                &format!(
                    "{} / {} GiB    {}",
                    fmt(dev.vram_used_mib.map(|v| v / 1024.), 2, ""),
                    fmt(dev.vram_total_mib.map(|v| v / 1024.), 2, ""),
                    pct(vram_pct(dev))
                ),
            );
            self.bar(rect(x, b - 72., w, 7.), vram_pct(dev), p.lilac);
            let power = match (dev.vendor.as_str(), dev.power_derived) {
                ("AMD", _) => "GPU / SoC",
                (_, true) => "≈ Power",
                _ => "Power",
            };
            self.metric(x, b - 40., w / 3., power, &fmt(dev.power_w, 1, " W"), p.ink);
            self.metric(
                x + w / 3.,
                b - 40.,
                w / 3.,
                "Memory clock",
                &fmt(dev.memory_mhz, 0, " MHz"),
                p.ink,
            );
            self.metric(
                x + 2. * w / 3.,
                b - 40.,
                w / 3.,
                "Fan",
                &if dev.fan_pct.is_some() {
                    pct(dev.fan_pct)
                } else {
                    fmt(dev.fan_rpm, 0, " rpm")
                },
                p.ink,
            );
        }
    }

    pub(super) fn process_list(&self, r: Rect, inspecting: bool) {
        let p = self.p;
        let tasks = &self.f.system.processes;
        let x = r.x + 17.;
        let w = r.w - 34.;
        let age = self.f.system.io_tasks_age_ms;
        let rank = if inspecting {
            precise_time(self.f.epoch_ms)
        } else if tasks.is_empty() {
            "Unavailable".into()
        } else if tasks[0].cpu_pct.is_none() {
            "By RSS".into()
        } else if let Some(ms) = age.filter(|ms| self.prefs.economy && *ms > 0) {
            format!("By CPU · {ms} ms ago")
        } else if let Some(ms) = age.filter(|ms| *ms >= 1000) {
            format!("By CPU · {} s ago", ms / 1000)
        } else {
            "100% = 1 thread".into()
        };
        self.heading(r, "Processes", p.teal, &rank);
        self.text(x, r.y + 59., 13., p.dim, false, "Name");
        self.right(x + w - 82., r.y + 59., 13., p.dim, "≈ CPU");
        self.right(x + w, r.y + 59., 13., p.dim, "RSS");
        let foot = r.y + r.h - 56.;
        self.line(x, r.y + 71., x + w, r.y + 71., p.edge, 1.);
        if tasks.is_empty() {
            self.fit(
                rect(x, r.y + 104., w, 0.),
                14.,
                p.soft,
                false,
                "No process sample available",
            );
        }
        let step = ((r.h - 134.) / 8.).min(54.);
        for (i, t) in tasks.iter().take(8).enumerate() {
            let yy = r.y + 73. + i as f64 * step;
            let color = if i == 0 { p.teal } else { p.soft };
            let share = t.cpu_pct.unwrap_or(0.) / tasks[0].cpu_pct.unwrap_or(0.).max(1.);
            let part = share.clamp(0., 1.) * (w - 148.);
            if part > 0. {
                self.fill(rect(x - 4., yy + 2., part, step - 4.), 4., p.teal, 0.105);
            }
            let at = yy + step / 2. + 5.;
            let label = if self.prefs.hide_pids {
                format!("Process {:02}", i + 1)
            } else {
                t.name.clone()
            };
            self.fit(rect(x, at, w - 145., 0.), 14., p.ink, false, &label);
            self.right(x + w - 82., at, 13.5, color, &fmt(t.cpu_pct, 1, "%"));
            let mem = if t.rss_bytes.is_some_and(|n| n >= 1 << 30) {
                fmt(gib(t.rss_bytes), 1, " GiB")
            } else {
                fmt(t.rss_bytes.map(|n| n as f64 / 1048576.), 0, " MiB")
            };
            self.right(x + w, at, 13., p.soft, &mem);
        }
        self.line(x, foot, x + w, foot, p.edge, 1.);
        let g = self.f.gpu(self.id);
        self.text(x, foot + 20., 12., p.dim, false, "GPU PCIe");
        self.dot(x + 72., foot + 16., 3., p.blue);
        self.text(x + 80., foot + 20., 12., p.blue, true, "RX");
        self.dot(x + 111., foot + 16., 3., p.teal);
        self.text(x + 119., foot + 20., 12., p.teal, true, "TX");
        if let Some(age) = g.and_then(|g| g.pcie_age_ms) {
            self.right(x + w, foot + 20., 11., p.dim, &format!("{age} ms ago"));
        }
        self.text(
            x,
            foot + 42.,
            14.,
            p.blue,
            true,
            &format!(
                "{} / {} MiB/s",
                fmt(g.and_then(|v| v.pcie_rx_mib_s), 1, ""),
                fmt(g.and_then(|v| v.pcie_tx_mib_s), 1, "")
            ),
        );
        if w > 255. {
            let activity = |f: &Frame| {
                f.gpu(self.id)
                    .map(|dev| [dev.pcie_rx_mib_s, dev.pcie_tx_mib_s])
                    .unwrap_or([None, None])
            };
            let max = self
                .readings(Refresh::Main)
                .flat_map(activity)
                .flatten()
                .fold(1., f64::max);
            let band = rect(x + w * 0.6, foot + 26., w * 0.4, 17.);
            self.curve_for(Refresh::Main, band, p.teal, max, false, |f| activity(f)[1]);
            self.curve_for(Refresh::Main, band, p.blue, max, true, |f| activity(f)[0]);
        }
    }
}
