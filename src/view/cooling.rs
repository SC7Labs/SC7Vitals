//! Board tachometers and temperatures from the selected sample.
use super::*;
use sc7_vitals::system::Fan;

fn visible_fans(fans: &[Fan], slots: usize) -> Vec<(usize, &Fan)> {
    // Keep physical channel order within each group. Sorting by RPM would
    // swap similar-speed fans back and forth on every update.
    let mut rows: Vec<_> = fans.iter().enumerate().collect();
    rows.sort_by_key(|(_, fan)| match fan.rpm {
        Some(1..) => 0,
        Some(0) => 1,
        None => 2,
    });
    rows.truncate(slots);
    rows
}

fn speed(frame: &Frame, index: usize, name: &str) -> Option<f64> {
    let fans = &frame.system.fans;
    fans.get(index)
        .filter(|v| v.name == name)
        .or_else(|| fans.iter().find(|v| v.name == name))?
        .rpm
        .map(f64::from)
}

impl Paint<'_> {
    pub(super) fn cooling(&self, r: Rect) {
        let p = self.p;
        let cpu = &self.f.system.cpu;
        let gpu = self.f.gpu(self.id);
        // A fan keeps its place while a reading is missing. Its value shows a dash.
        let listed = self.steady(|f| !f.system.fans.is_empty());
        let fans: Vec<_> = (listed.system.fans.iter().enumerate())
            .map(|(i, fan)| Fan {
                name: fan.name.clone(),
                rpm: fan.rpm.or_else(|| {
                    recent(self.h, self.f)
                        .find_map(|f| speed(f, i, &fan.name))
                        .map(|rpm| rpm as u32)
                }),
            })
            .collect();
        let active = fans.iter().filter(|v| v.rpm > Some(0)).count();
        let tag = if fans.is_empty() {
            "No board fan data".into()
        } else if fans.iter().all(|f| f.rpm.is_none()) {
            "Board fans unavailable".into()
        } else if fans.len() == 1 {
            format!("{active} active   /   1 channel")
        } else {
            format!("{active} active   /   {} channels", fans.len())
        };
        self.heading(r, "Cooling", p.blue, &tag);
        let Rect { x, w, .. } = r.inset(20.);
        let y = r.y;
        let label = match cpu.temp_source.as_deref() {
            Some("Tctl") => "CPU Tctl",
            Some("Tdie") => "CPU Tdie",
            _ => "CPU",
        };
        let duty = gpu.and_then(|g| g.fan_pct);
        let fan_value = if duty.is_some() {
            pct(duty)
        } else {
            fmt(gpu.and_then(|g| g.fan_rpm), 0, " RPM")
        };
        let metrics = [
            (label, temp(cpu.temp_c), p.gold),
            ("GPU", temp(gpu.and_then(|g| g.temp_c)), p.blue),
            ("GPU fan", fan_value, p.teal),
        ];
        let stacked = r.h >= 210. || fans.is_empty();
        let stride = (w + 12.) / 3.;
        for (i, (key, value, col)) in metrics.iter().enumerate() {
            if stacked {
                self.metric(
                    x + i as f64 * stride,
                    y + 56.,
                    stride - 10.,
                    key,
                    value,
                    *col,
                );
            } else {
                let edges = [0., 0.35, 0.60, 1.];
                let xx = x + w * edges[i];
                let width = w * (edges[i + 1] - edges[i]);
                let offset = self.text(xx, y + 55., 13., p.soft, false, key);
                self.fit(
                    rect(xx + offset + 6., y + 55., width - offset - 10., 0.),
                    14.,
                    *col,
                    true,
                    value,
                );
            }
        }

        // Older recordings lack hwmon tachometers. Keep their actual device
        // histories useful without substituting fan percentages for RPM.
        if fans.is_empty() {
            for (i, (_, _, col)) in metrics.iter().enumerate() {
                let band = rect(x + i as f64 * stride, y + 94., stride - 12., r.h - 113.);
                self.line(
                    band.x,
                    band.y + band.h,
                    band.x + band.w,
                    band.y + band.h,
                    p.edge,
                    1.,
                );
                let scale = match i {
                    2 if duty.is_none() => self
                        .readings(Refresh::Main)
                        .filter_map(|f| f.gpu(self.id)?.fan_rpm)
                        .fold(100., f64::max),
                    2 => 100.,
                    _ => 110.,
                };
                self.curve_for(Refresh::Main, band, *col, scale, true, |f| match i {
                    0 => f.system.cpu.temp_c,
                    1 => f.gpu(self.id)?.temp_c,
                    _ if duty.is_some() => f.gpu(self.id)?.fan_pct,
                    _ => f.gpu(self.id)?.fan_rpm,
                });
            }
            return;
        }
        let top = if stacked { 94. } else { 65. };
        self.line(x, y + top, x + w, y + top, p.edge, 1.);
        let available = r.h - top - 11.;
        let slots = (available / 22.).floor() as usize;
        // Do not fill spare space with arbitrary unused board headers. When
        // no fan is running keep the zero and unavailable states visible.
        let rows = visible_fans(
            &fans,
            if active == 0 {
                slots
            } else {
                slots.min(active)
            },
        );
        let row = available / rows.len().max(1) as f64;
        let gap = charts::panel_gap(self.h, Refresh::Other, self.f.elapsed_ms);
        let mut samples = Vec::new();
        for (i, (index, fan)) in rows.into_iter().enumerate() {
            let center = y + top + 2. + row * (i as f64 + 0.5);
            let name = fan.name.strip_prefix("NCT6687 · ").unwrap_or(&fan.name);
            self.fit(rect(x, center + 5., w * 0.36, 0.), 14., p.soft, false, name);
            let value = fmt(speed(self.f, index, &fan.name), 0, " RPM");
            self.right(x + w, center + 5., 14., p.ink, &value);

            let band = rect(x + w * 0.38, center - row * 0.3, w * 0.62 - 92., row * 0.6);
            samples.clear();
            let (mut low, mut high) = (f64::MAX, 0_f64);
            for f in self.readings(Refresh::Other) {
                let v = speed(f, index, &fan.name);
                if let Some(n) = v {
                    low = low.min(n);
                    high = high.max(n);
                }
                samples.push((f.elapsed_ms, v));
            }
            if low > high {
                continue;
            }
            let span = (high - low + 20.).max(100.);
            let base = ((high + low - span) / 2.).max(0.);
            let values = samples.iter().map(|&(t, v)| (t, v.map(|rpm| rpm - base)));
            self.trace_values(band, p.teal, span, true, gap, values);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fan(name: &str, rpm: Option<u32>) -> Fan {
        Fan {
            name: name.into(),
            rpm,
        }
    }

    #[test]
    fn active_channels_keep_their_order_ahead_of_zero_and_missing() {
        let fans = [
            fan("A", None),
            fan("B", Some(0)),
            fan("C", Some(800)),
            fan("D", Some(1200)),
        ];
        let shown: Vec<_> = visible_fans(&fans, 3).iter().map(|(i, _)| *i).collect();
        assert_eq!(shown, [2, 3, 1]);
    }

    #[test]
    fn fan_history_follows_the_channel_across_reordering_and_removal() {
        let mut f = Frame::default();
        f.system.fans = vec![fan("A", Some(700)), fan("B", Some(0)), fan("C", None)];
        assert_eq!(speed(&f, 0, "B"), Some(0.));
        assert_eq!(speed(&f, 2, "C"), None);
        assert_eq!(speed(&f, 0, "D"), None);
    }
}
