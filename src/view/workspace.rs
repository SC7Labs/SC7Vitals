//! Three independent Wayland surfaces are painted from the same frame and clock.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Pane {
    #[default]
    Dashboard,
    Trends,
    System,
    Resources,
}

impl Pane {
    pub fn layout(self, width: i32, height: i32, p: &Preferences) -> Layout {
        use Focus::*;
        if self == Self::Dashboard {
            return layout(width, height, p);
        }
        let k = (width as f64 / 815.)
            .min(height as f64 / if self == Self::Trends { 415. } else { 380. })
            .clamp(0.61, 1.37);
        let w = width as f64 / k;
        let margin = 10.;
        let gap = 10.;
        let top = if self == Self::Trends { 50. } else { margin };
        let mut order = match self {
            Self::Trends if matches!(p.focus, Auto | Graphics) && !p.hidden.contains(&Graphics) => {
                vec![Graphics, Auto]
            }
            Self::Trends => vec![Overview, Auto],
            Self::System => vec![Processor, Auto],
            Self::Resources => vec![
                Memory,
                if p.inference_card() {
                    Inference
                } else {
                    Cooling
                },
            ],
            Self::Dashboard => unreachable!(),
        };
        let memory = !p.hidden.contains(&Memory);
        let storage = !p.hidden.contains(&Storage);
        order.retain(|focus| match focus {
            Overview | Auto => true,
            Memory => memory || storage,
            _ => !p.hidden.contains(focus),
        });
        if order.is_empty() {
            order.push(Overview);
        }
        let stack = w < 750. && order.len() > 1;
        let rows = if stack { 2. } else { 1. };
        let h = (height as f64 / k).max(top + rows * (355. + gap));
        let rh = (h - top) / rows - gap;
        let space = w - 2. * margin;
        let left = if stack || order.len() == 1 {
            space
        } else {
            (space - gap) * if self != Self::Resources { 0.59 } else { 0.5 }
        };
        let mut panels = Vec::new();
        let mut plot = Rect::default();
        for (i, panel) in order.into_iter().enumerate() {
            let (x, y, rw) = match (i, stack) {
                (0, _) => (margin, top, left),
                (_, true) => (margin, top + rh + gap, left),
                _ => (margin + left + gap, top, space - left - gap),
            };
            let r = rect(x, y, rw, rh);
            match panel {
                Memory if memory && storage => {
                    let a = (rh - gap) * 0.47;
                    panels.push((Memory, rect(x, y, rw, a)));
                    panels.push((Storage, rect(x, y + a + gap, rw, rh - a - gap)));
                }
                Memory if storage => panels.push((Storage, r)),
                Cooling if !p.hidden.contains(&Processor) => {
                    panels.extend(core_and_cooling(r, gap))
                }
                Processor | Graphics => {
                    plot = super::devices::plot(r, panel);
                    panels.push((panel, r));
                }
                Overview => {
                    plot = rect(x + 53., y + 119., rw - 80., rh - 159.);
                    panels.push((panel, r));
                }
                _ => panels.push((panel, r)),
            }
        }
        Layout {
            panels,
            plot,
            scale: k,
            height: (h * k).round() as i32,
            pane: self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resource_pane_keeps_memory_and_storage_visible_across_focus_changes() {
        use Focus::*;
        let mut prefs = Preferences::default();
        for (w, h) in [(954, 534), (634, 354), (1714, 714), (380, 500)] {
            for focus in [
                Auto, Overview, Processor, Graphics, Storage, Memory, Inference,
            ] {
                prefs.focus = focus;
                let layout = Pane::Resources.layout(w, h, &prefs);
                let panels = &layout.panels;
                let expected = if focus == Inference {
                    vec![Memory, Storage, Inference]
                } else {
                    vec![Memory, Storage, Cores, Cooling]
                };
                assert_eq!(panels.iter().map(|v| v.0).collect::<Vec<_>>(), expected);
                assert_eq!(panels[0].1.x, panels[1].1.x);
                assert!(panels[0].1.y + panels[0].1.h < panels[1].1.y);
                for (i, &(key, r)) in panels.iter().enumerate() {
                    assert!(r.h >= 145. && r.y + r.h <= layout.height as f64 / layout.scale);
                    assert_eq!(
                        layout.hit((r.x + 10.) * layout.scale, (r.y + 10.) * layout.scale),
                        Some(key)
                    );
                    for &(_, other) in &panels[..i] {
                        assert!(other.x + other.w <= r.x || other.y + other.h <= r.y);
                    }
                }
            }
        }
        prefs.hidden = vec![Inference, Processor];
        let layout = Pane::Resources.layout(954, 534, &prefs);
        assert_eq!(
            layout.panels.iter().map(|v| v.0).collect::<Vec<_>>(),
            [Memory, Storage, Cooling]
        );
        assert_eq!(panel_group(Cores), Refresh::Main);
        assert_eq!(panel_group(Cooling), Refresh::Other);
    }

    #[test]
    fn cpu_and_gpu_cursors_stay_aligned_across_different_scales() {
        let p = Preferences::default();
        let gpu = Pane::Trends.layout(1710, 664, &p);
        let cpu = Pane::System.layout(950, 526, &p);
        let at = |l: &Layout| {
            (
                (l.plot.x + l.plot.w * 0.25) * l.scale,
                (l.plot.y + l.plot.h * 0.5) * l.scale,
            )
        };
        let pos = cpu.linked_cursor(&gpu, at(&gpu)).unwrap();
        assert!((pos.0 - at(&cpu).0).abs() < 0.001);
        let reverse = gpu.linked_cursor(&cpu, pos).unwrap();
        assert!((reverse.0 - at(&gpu).0).abs() < 0.001);
        assert_eq!(cpu.linked_cursor(&gpu, (0., 0.)), None);
        let pinned = Pane::Trends.layout(
            1710,
            664,
            &Preferences {
                focus: Focus::Storage,
                ..p
            },
        );
        assert_eq!(cpu.linked_cursor(&pinned, at(&pinned)), None);
    }

    #[test]
    fn linked_hover_selects_one_recorded_frame_and_its_process_and_heat_data() {
        let p = Preferences::default();
        let mut h = History::default();
        for step in 0..=200 {
            let mut f = Frame {
                elapsed_ms: step * 50,
                ..Default::default()
            };
            f.system.cpu.temp_c = Some(35. + step as f64 / 10.);
            f.system.processes.push(sc7_vitals::system::Process {
                pid: step as u32,
                ..Default::default()
            });
            h.add(f);
        }
        let top = Pane::Trends.layout(954, 446, &p);
        let bottom = Pane::System.layout(954, 534, &p);
        let xy = (
            (top.plot.x + top.plot.w * 0.4) * top.scale,
            (top.plot.y + 20.) * top.scale,
        );
        let time = top.pointed_time(Some(xy), &h, &p);
        assert_eq!(time, Some(4000));
        assert_eq!(
            bottom.pointed_time(bottom.linked_cursor(&top, xy), &h, &p),
            time
        );
        let frame = &h.frames[h
            .frames
            .binary_search_by_key(&time.unwrap(), |f| f.elapsed_ms)
            .unwrap()];
        assert_eq!(frame.system.cpu.temp_c, Some(43.));
        assert_eq!(frame.system.processes[0].pid, 80);
        assert_eq!(top.pointed_time(Some((10., 10.)), &h, &p), None);
    }

    #[test]
    fn quadrants_fit_without_scroll_at_desktop_sizes() {
        for (width, height) in [(1280, 720), (1480, 840), (1920, 1080), (3440, 1440)] {
            for pane in [Pane::Trends, Pane::System, Pane::Resources] {
                let h = height / 2 - 10 - if pane == Pane::Trends { 45 } else { 0 };
                let w = width / 2 - 10;
                let layout = pane.layout(w, h, &Preferences::default());
                assert_eq!(layout.height, h);
                for (focus, panel) in &layout.panels {
                    assert!((panel.x + panel.w) * layout.scale <= f64::from(w));
                    assert_eq!(
                        layout.hit((panel.x + 5.) * layout.scale, (panel.y + 5.) * layout.scale),
                        Some(*focus)
                    );
                }
            }
        }
    }
}
