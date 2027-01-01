use super::{
    charts::{total, Metric},
    *,
};
use sc7_vitals::{engine::ratio, system::Disk};

impl Paint<'_> {
    pub(super) fn processor(&self, r: Rect) {
        let p = self.p;
        let c = &self.f.system.cpu;
        let threads: usize = c.cores.iter().map(|t| t.threads.len()).sum();
        self.heading(
            r,
            "Processor",
            p.teal,
            &format!("{} cores   /   {threads} threads", c.cores.len()),
        );
        let Rect { x, w, .. } = r.inset(20.);
        let y = r.y;
        self.fit(rect(x, y + 57., w, 0.), 15., p.soft, false, &c.model);
        let each = w / 3.;
        self.metric(x, y + 86., each, "≈ Utilization", &pct(c.usage_pct), p.teal);
        self.metric(
            x + each,
            y + 86.,
            each,
            "≈ Frequency",
            &fmt(c.mhz.map(|v| v / 1000.), 2, " GHz"),
            p.ink,
        );
        self.metric(
            x + each * 2.,
            y + 86.,
            each,
            c.temp_source.as_deref().unwrap_or("Package"),
            &temp(c.temp_c),
            p.gold,
        );
        let bottom = r.y + r.h;
        let area = rect(x, y + 130., w, (r.h - 253.).max(72.));
        let n = c.cores.len().min(32);
        let cols = n.clamp(1, 8);
        let rows = n.div_ceil(cols).max(1);
        let cw = (area.w + 5.) / cols as f64;
        let ch = (area.h + 5.) / rows as f64;
        for (i, core) in c.cores.iter().take(n).enumerate() {
            let cx = area.x + (i % cols) as f64 * cw;
            let cy = area.y + (i / cols) as f64 * ch;
            let v = core.usage_pct.unwrap_or(0.).clamp(0., 100.);
            let cell = rect(cx, cy, cw - 5., ch - 5.);
            self.fill(cell, 5., p.track, 0.50);
            self.fill(cell, 5., p.teal, 0.04 + 0.43 * (v / 100.).sqrt());
            let count = core.threads.len();
            let tw = (cell.w - 6.) / count.max(1) as f64;
            for (j, t) in core.threads.iter().enumerate() {
                if let Some(u) = t.usage_pct {
                    self.fill(
                        rect(
                            cx + 3. + j as f64 * tw,
                            cy + cell.h - 6.,
                            (tw - 1.).max(0.),
                            3.,
                        ),
                        1.,
                        p.teal,
                        0.13 + 0.87 * (u / 100.).clamp(0., 1.).sqrt(),
                    );
                }
            }
            let s = if cell.h > 34. { 14. } else { 11. };
            let val = pct(core.usage_pct);
            self.font(s, true);
            if cell.h >= 18. {
                self.text(
                    cx + (cell.w - self.width(&val)) / 2.,
                    cy + cell.h / 2. + 2.,
                    s,
                    p.ink,
                    true,
                    &val,
                );
            }
        }
        let key = if c.cores.len() > n {
            format!("First {n} cores")
        } else {
            "Core load".into()
        };
        self.text(x, bottom - 102., 13., p.dim, false, &key);
        let temps = c
            .ccd_c
            .iter()
            .take(3)
            .map(|(name, t)| format!("{}  {t:.0}°", name.replace("Tccd", "CCD ")))
            .collect::<Vec<_>>()
            .join("     ");
        self.right(x + w, bottom - 102., 13., p.soft, &temps);
        let mid = w / 2. + 10.;
        for (j, (m, label, col, max)) in [
            (Metric::Clock, "Frequency · MHz", p.teal, 6000.),
            (Metric::Temp, "Temperature · °C", p.gold, 110.),
        ]
        .into_iter()
        .enumerate()
        {
            let xx = x + j as f64 * mid;
            self.text(xx, bottom - 73., 13., p.soft, false, label);
            self.line(xx, bottom - 17., xx + mid - 22., bottom - 17., p.edge, 1.);
            self.series(rect(xx, bottom - 61., mid - 22., 44.), m, col, max, true);
        }
    }
    pub(super) fn graphics(&self, r: Rect) {
        let p = self.p;
        let Rect { x, w, .. } = r.inset(20.);
        let y = r.y;
        let b = y + r.h;
        let Some(g) = self.f.gpu(self.id) else {
            self.heading(r, "Graphics", p.blue, "Unavailable");
            self.text(x, y + 74., 15., p.soft, false, "No matching GPU detected");
            return;
        };
        self.heading(
            r,
            "Graphics",
            p.blue,
            &format!("{}   /   {} GPUs", g.source, self.f.gpus.len()),
        );
        self.fit(rect(x, y + 57., w, 0.), 15., p.soft, false, &g.name);
        let each = w / 3.;
        self.metric(x, y + 86., each, "Utilization", &pct(g.usage_pct), p.blue);
        self.metric(
            x + each,
            y + 86.,
            each,
            "Temperature",
            &temp(g.temp_c),
            p.gold,
        );
        self.metric(
            x + each * 2.,
            y + 86.,
            each,
            if g.vendor == "AMD" {
                "GPU / SoC"
            } else if g.power_derived {
                "≈ Power"
            } else {
                "Power"
            },
            &fmt(g.power_w, 1, " W"),
            p.ink,
        );
        let chart = rect(x, y + 131., w, r.h - 331.);
        self.line(x, chart.y + chart.h, x + w, chart.y + chart.h, p.edge, 1.);
        self.series(chart, Metric::Gpu, p.blue, 100., true);
        let label = format!(
            "{} / {} GiB    {}",
            fmt(
                g.vram_used_mib.map(|v| v / 1024.),
                if g.vram_used_mib.is_some_and(|v| v < 1024.) {
                    2
                } else {
                    1
                },
                ""
            ),
            fmt(g.vram_total_mib.map(|v| v / 1024.), 1, ""),
            pct(vram_pct(g))
        );
        self.pair(x, b - 173., w, "VRAM", &label);
        self.bar(rect(x, b - 161., w, 8.), vram_pct(g), p.blue);
        self.metric(
            x,
            b - 126.,
            each,
            "Core",
            &fmt(g.core_mhz, 0, " MHz"),
            p.ink,
        );
        self.metric(
            x + each,
            b - 126.,
            each,
            "Memory",
            &fmt(g.memory_mhz, 0, " MHz"),
            p.ink,
        );
        self.metric(
            x + each * 2.,
            b - 126.,
            each,
            "Fan",
            &if g.fan_pct.is_some() {
                pct(g.fan_pct)
            } else {
                fmt(g.fan_rpm, 0, " rpm")
            },
            p.ink,
        );
        self.line(x, b - 82., x + w, b - 82., p.edge, 1.);
        self.pair(
            x,
            b - 58.,
            w,
            "PCIe  RX / TX",
            &format!(
                "{} / {} MiB/s",
                fmt(g.pcie_rx_mib_s, 1, ""),
                fmt(g.pcie_tx_mib_s, 1, "")
            ),
        );
        if self.f.gpus.len() > 1 {
            if let Some(other) = self.f.gpus.iter().find(|a| a.id != g.id) {
                self.pair(
                    x,
                    b - 26.,
                    w,
                    &format!("Other GPU  /  {}", other.vendor),
                    &format!("{}    ·    {}", pct(other.usage_pct), temp(other.temp_c)),
                );
            }
        } else {
            self.pair(x, b - 26., w, "Hotspot", &temp(g.hotspot_c));
        }
    }
    pub(super) fn memory(&self, r: Rect) {
        let p = self.p;
        let m = &self.f.system.memory;
        let Rect { x, w, .. } = r.inset(20.);
        let y = r.y;
        self.heading(
            r,
            "Memory",
            p.lilac,
            &format!("≈ {} used", pct(self.f.ram_pct())),
        );
        let s = format!(
            "{} / {} GiB",
            fmt(gib(m.used_bytes), 1, ""),
            fmt(gib(m.total_bytes), 1, "")
        );
        self.text(x, y + 64., 22., p.ink, true, &s);
        self.right(
            x + w,
            y + 63.,
            13.,
            p.soft,
            &format!("PSI  {}", fmt(m.pressure_pct, 2, "%")),
        );
        self.bar(rect(x, y + 79., w, 8.), self.f.ram_pct(), p.lilac);
        self.pair(
            x,
            y + 113.,
            w,
            "Swap",
            &format!(
                "{} / {} GiB",
                fmt(gib(m.swap_used_bytes), 1, ""),
                fmt(gib(m.swap_total_bytes), 1, "")
            ),
        );
        self.pair(
            x,
            y + 139.,
            w,
            "ZRAM resident",
            &fmt(gib(m.zram_bytes), 2, " GiB"),
        );
        if r.h >= 190. {
            self.series(
                rect(x, y + 155., w, r.h - 174.),
                Metric::Ram,
                p.lilac,
                100.,
                true,
            );
        }
    }
    pub(super) fn storage(&self, r: Rect) {
        let p = self.p;
        let Rect { x, w, .. } = r.inset(20.);
        let y = r.y;
        let listed = self.steady(|f| !f.system.disks.is_empty());
        let mut drives: Vec<_> = listed.system.disks.iter().collect();
        self.heading(
            r,
            "Storage",
            p.gold,
            &format!("{} drives   /   Busy · Latency · Temp", drives.len()),
        );
        // Each drive has a line for its activity and one for its space. Put the totals on a single
        // line when they would otherwise push out the transfer graph.
        let row = 35.;
        let stacked = r.h >= 141. + row * drives.len() as f64;
        for (i, (label, value, color)) in [
            ("≈ Read", total(self.f, |d| d.read_bps), p.blue),
            ("≈ Write", total(self.f, |d| d.write_bps), p.gold),
        ]
        .into_iter()
        .enumerate()
        {
            let (xx, half) = (x + i as f64 * w / 2., w / 2.);
            if stacked {
                self.metric(xx, y + 57., half, label, &rate(value), color);
            } else {
                let at = self.text(xx, y + 56., 13., p.soft, false, label) + 7.;
                let area = rect(xx + at, y + 56., half - at - 4., 0.);
                self.fit(area, 14., color, true, &rate(value));
            }
        }
        let top = if stacked { 103. } else { 74. };
        let count = ((r.h - top) / row).floor() as usize;
        // The order only changes when the busiest drives have to be picked.
        if drives.len() > count {
            drives.sort_by(|a, b| {
                b.busy_pct
                    .unwrap_or(-1.)
                    .total_cmp(&a.busy_pct.unwrap_or(-1.))
            });
            drives.truncate(count);
        }
        let amount = |d: &Disk| space(d.fs_used_bytes, d.fs_total_bytes.or(d.capacity_bytes));
        self.font(12., false);
        let widest = (drives.iter())
            .map(|d| self.width(&amount(d)))
            .fold(0., f64::max);
        for (i, d) in drives.iter().enumerate() {
            let yy = y + top + 7. + i as f64 * row;
            let now = self.f.system.disks.iter().find(|v| v.name == d.name);
            let busy = pct(now.and_then(|d| d.busy_pct));
            let latency = fmt(now.and_then(|d| d.latency_ms), 2, " ms");
            self.fit(rect(x, yy, w * 0.30, 0.), 14., p.soft, false, &d.name);
            self.right(x + w * 0.48, yy, 13., p.ink, &busy);
            self.right(x + w * 0.78, yy, 13., p.ink, &latency);
            self.right(x + w, yy, 13., p.ink, &temp(now.and_then(|d| d.temp_c)));

            let used = (d.fs_used_bytes.zip(d.fs_total_bytes))
                .and_then(|(used, total)| ratio(used as f64, total as f64));
            let (bar, text) = if used.is_some_and(|v| v >= 95.) {
                (p.red, p.red)
            } else {
                (p.gold, p.ink)
            };
            let track = rect(x, yy + 8.5, w * 0.78 - widest - 12., 6.);
            self.bar(track, used, bar);
            self.right(x + w * 0.78, yy + 16., 12., p.soft, &amount(d));
            self.right(x + w, yy + 16., 12., text, &pct(used));
        }
        let start = top + row * drives.len() as f64;
        if r.h - start > 26. {
            let (end, span) = self.span();
            let peak = self
                .h
                .frames
                .iter()
                .rev()
                .take_while(|s| end.saturating_sub(s.elapsed_ms) as f64 <= span)
                .flat_map(|s| {
                    [
                        Metric::Read.read(s, self.id),
                        Metric::Write.read(s, self.id),
                    ]
                })
                .flatten()
                .fold(1., f64::max);
            let band = rect(x, y + start, w, r.h - start - 12.);
            self.series(band, Metric::Read, p.blue, peak, true);
            self.series(band, Metric::Write, p.gold, peak, true);
        }
    }
}
