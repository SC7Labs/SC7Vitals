use super::{
    charts::{total, Metric},
    *,
};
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
        self.heading(
            r,
            "Storage",
            p.gold,
            &format!(
                "{} drives   /   Busy · Latency · Temp",
                self.f.system.disks.len()
            ),
        );
        self.metric(
            x,
            y + 57.,
            w / 2.,
            "≈ Read",
            &rate(total(self.f, |d| d.read_bps)),
            p.blue,
        );
        self.metric(
            x + w / 2.,
            y + 57.,
            w / 2.,
            "≈ Write",
            &rate(total(self.f, |d| d.write_bps)),
            p.gold,
        );
        let count = ((r.h - 96.) / 25.).floor() as usize;
        let mut ds: Vec<_> = self.f.system.disks.iter().collect();
        ds.sort_by(|a, b| {
            b.busy_pct
                .unwrap_or(-1.)
                .total_cmp(&a.busy_pct.unwrap_or(-1.))
        });
        for (i, d) in ds.iter().take(count).enumerate() {
            let yy = y + 110. + i as f64 * 25.;
            self.fit(rect(x, yy, w * 0.30, 0.), 14., p.soft, false, &d.name);
            self.right(x + w * 0.48, yy, 13., p.ink, &pct(d.busy_pct));
            self.right(x + w * 0.78, yy, 13., p.ink, &fmt(d.latency_ms, 2, " ms"));
            self.right(x + w, yy, 13., p.ink, &temp(d.temp_c));
        }
        let start = 103. + 25. * (count.min(ds.len()) as f64);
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
    pub(super) fn inference(&self, r: Rect, replay: bool) {
        let a = &self.f.inference;
        let p = self.p;
        let Rect { x, w, .. } = r.inset(20.);
        let y = r.y;
        let b = y + r.h;
        let age = a.age_ms.filter(|ms| *ms > 0 && a.status != "Off");
        let status = age.map_or_else(
            || a.status.clone(),
            |ms| format!("{} · {ms} ms ago", a.status),
        );
        self.heading(r, "Legacy source", p.lilac, &status);
        let label = match (&a.backend, &a.model) {
            (Some(v), Some(m)) => format!("{v}  /  {m}"),
            (Some(v), _) => v.clone(),
            (_, Some(m)) => m.clone(),
            _ if replay && a.status == "Off" => "No inference data in this recording".into(),
            _ if a.status == "Off" => "Choose Auto focus for per-core load and cooling".into(),
            _ => "No model identity reported".into(),
        };
        self.fit(rect(x, y + 57., w, 0.), 15., p.soft, false, &label);
        let m = w / 2.;
        let g = self.f.gpu(self.id);
        if a.status != "Connected" && a.status != "Model only" {
            self.line(x, y + 80., x + w, y + 80., p.edge, 1.);
            self.text(x, y + 108., 15., p.ink, true, "Available capacity");
            self.metric(
                x,
                y + 138.,
                m,
                "≈ Free VRAM",
                &fmt(
                    g.and_then(|g| Some((g.vram_total_mib? - g.vram_used_mib?) / 1024.)),
                    1,
                    " GiB",
                ),
                p.blue,
            );
            let ram = &self.f.system.memory;
            self.metric(
                x + m,
                y + 138.,
                m,
                if ram.available_bytes.is_some() {
                    "Available RAM"
                } else {
                    "≈ Available RAM"
                },
                &fmt(
                    gib(ram.available_bytes.or_else(|| {
                        ram.total_bytes
                            .zip(ram.used_bytes)
                            .map(|(t, u)| t.saturating_sub(u))
                    })),
                    1,
                    " GiB",
                ),
                p.lilac,
            );
            self.line(x, y + 183., x + w, y + 183., p.edge, 1.);
            let clients = g.and_then(|dev| dev.compute.as_ref());
            let age = g.and_then(|dev| dev.fan_process_age_ms).unwrap_or_default();
            let client_label = if age > 0 {
                format!("Compute · {age} ms ago")
            } else {
                "GPU compute processes".to_string()
            };
            let max = (((r.h - 229.) / 29.).floor() as usize).min(8);
            self.pair(
                x,
                y + 211.,
                w,
                &client_label,
                &clients
                    .map(|c| {
                        if c.len() > max {
                            format!("Top {max} of {}", c.len())
                        } else {
                            c.len().to_string()
                        }
                    })
                    .unwrap_or("—".into()),
            );
            if let Some(clients) = clients {
                let top = clients
                    .first()
                    .and_then(|a| a.vram_mib)
                    .unwrap_or(1.)
                    .max(1.);
                for (i, c) in clients.iter().take(max).enumerate() {
                    let yy = y + 242. + i as f64 * 29.;
                    self.text(
                        x,
                        yy,
                        13.,
                        p.soft,
                        false,
                        &if self.prefs.hide_pids {
                            format!("Client {:02}", i + 1)
                        } else {
                            format!("PID {}", c.pid)
                        },
                    );
                    self.bar(
                        rect(x + 99., yy - 9., w - 202., 6.),
                        c.vram_mib.map(|v| 100. * v / top),
                        p.blue,
                    );
                    self.right(x + w, yy, 14., p.ink, &fmt(c.vram_mib, 0, " MiB"));
                }
                if clients.is_empty() {
                    self.text(
                        x,
                        y + 244.,
                        14.,
                        p.dim,
                        false,
                        "No compute processes reported",
                    );
                }
            } else {
                self.text(
                    x,
                    y + 244.,
                    14.,
                    p.dim,
                    false,
                    "Process accounting unavailable",
                );
            }
            return;
        }
        self.metric(
            x,
            y + 86.,
            m,
            if a.prompt_derived {
                "≈ Prompt"
            } else {
                "Prompt avg"
            },
            &fmt(a.prompt_tps, 1, " t/s"),
            p.blue,
        );
        self.metric(
            x + m,
            y + 86.,
            m,
            if a.generation_derived {
                "≈ Generation"
            } else {
                "Generation avg"
            },
            &fmt(a.generation_tps, 1, " t/s"),
            p.teal,
        );
        let range = rect(x, y + 125., w, r.h - 305.);
        let (end, span) = self.span();
        let max = self
            .h
            .frames
            .iter()
            .rev()
            .take_while(|f| end.saturating_sub(f.elapsed_ms) as f64 <= span)
            .filter(|f| f.elapsed_ms <= end)
            .flat_map(|f| {
                [
                    Metric::Prompt.read(f, self.id),
                    Metric::Decode.read(f, self.id),
                ]
            })
            .flatten()
            .fold(1., f64::max);
        self.series(range, Metric::Prompt, p.blue, max, true);
        self.series(range, Metric::Decode, p.teal, max, true);
        self.pair(
            x,
            b - 153.,
            w,
            "Prompt / generated",
            &format!(
                "{} / {} tok",
                short_count(a.prompt_tokens),
                short_count(a.generated_tokens)
            ),
        );
        self.pair(
            x,
            b - 126.,
            w,
            "Time to first token",
            &fmt(a.ttft_ms, 0, " ms"),
        );
        self.pair(
            x,
            b - 99.,
            w,
            if a.context_pct.is_none() && a.kv_cache_pct.is_some() {
                "KV cache"
            } else if a.context_derived {
                "≈ Context"
            } else {
                "Context"
            },
            &pct(a.context_pct.or(a.kv_cache_pct)),
        );
        self.pair(
            x,
            b - 72.,
            w,
            "Offloaded layers",
            &format!(
                "{} / {}",
                short_count(a.gpu_layers),
                short_count(a.total_layers)
            ),
        );
        self.pair(
            x,
            b - 45.,
            w,
            if a.model_bytes.is_none() && a.weights_bytes.is_some() {
                "Model weights"
            } else {
                "Resident model"
            },
            &fmt(gib(a.model_bytes.or(a.weights_bytes)), 1, " GiB"),
        );
        self.pair(
            x,
            b - 18.,
            w,
            "Sessions / queued",
            &format!("{} / {}", short_count(a.sessions), short_count(a.queued)),
        );
    }
}

// Large runtime counters can be process-lifetime totals. Keep exact values in Details.
fn short_count(n: Option<u64>) -> String {
    match n {
        Some(v @ 10_000..=999_949) => format!("≈{:.1}k", v as f64 / 1e3),
        Some(v @ 999_950..=999_949_999) => format!("≈{:.1}M", v as f64 / 1e6),
        Some(v @ 999_950_000..=999_949_999_999) => format!("≈{:.1}B", v as f64 / 1e9),
        Some(v @ 999_950_000_000..) => format!("≈{v:.1e}"),
        _ => num(n),
    }
}
