//! Linux DRM, hwmon and AMD KFD. Read only explicit telemetry attributes.
use super::{lane_count, pci_id, rank, ComputeProcess, Gpu, MIB};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Default)]
pub(super) struct Reader {
    names: BTreeMap<(String, String, String), String>,
    energy: BTreeMap<String, (Instant, u64)>,
    inventory: BTreeMap<String, Inventory>,
}

struct Inventory {
    sampled: Instant,
    identity: (String, String),
    hwmon: Option<PathBuf>,
    fan_rpm: Option<f64>,
    power_limit_w: Option<f64>,
    compute: Option<Vec<ComputeProcess>>,
}

impl Reader {
    pub(super) fn sample(
        &mut self,
        class: &Path,
        now: Instant,
        inventory_ms: u64,
        devices: &mut BTreeMap<String, Gpu>,
    ) {
        let mut energy = BTreeMap::new();
        for card in children(&class.join("drm"), "card") {
            let dev = card.join("device");
            let Some(id) = fs::canonicalize(&dev)
                .ok()
                .and_then(|d| pci_id(d.file_name()?.to_str()?))
            else {
                continue;
            };
            if let Some(gpu) = devices.get_mut(&id) {
                // A driver query may be unavailable for just one link field.
                if (gpu.pcie_generation.is_none() || gpu.pcie_width.is_none()) && awake(&dev) {
                    link(&dev, gpu);
                }
                continue;
            }
            let Some(vendor_id) = hex(&dev.join("vendor")) else {
                continue;
            };
            let vendor = match vendor_id.as_str() {
                "1002" => "AMD",
                "8086" => "Intel",
                "10de" => "NVIDIA",
                _ => continue,
            };
            let Some(model) = hex(&dev.join("device")) else {
                continue;
            };
            let identity = (vendor_id, model);
            let name = self
                .names
                .entry((id.clone(), identity.0.clone(), identity.1.clone()))
                .or_insert_with_key(|(_, v, m)| {
                    value(&dev.join("product_name"))
                        .or_else(|| pci_name(v, m))
                        .unwrap_or_else(|| format!("{vendor} GPU {m}"))
                })
                .clone();
            let mut gpu = Gpu {
                id: id.clone(),
                vendor: vendor.into(),
                name,
                source: "PCI".into(),
                ..Default::default()
            };
            // Avoid waking a runtime-suspended device for sysfs readings.
            if awake(&dev) {
                link(&dev, &mut gpu);
                let hwmon = children(&dev.join("hwmon"), "hwmon").find(|h| {
                    matches!(
                        value(&h.join("name")).as_deref(),
                        Some("amdgpu" | "radeon" | "i915" | "xe" | "nouveau")
                    )
                });
                let refresh = self.inventory.get(&id).is_none_or(|prev| {
                    prev.identity != identity
                        || prev.hwmon != hwmon
                        || now.duration_since(prev.sampled).as_millis() >= u128::from(inventory_ms)
                });
                if refresh {
                    let mut compute = (vendor == "AMD")
                        .then(|| kfd(&class.join("kfd/kfd"), &dev))
                        .flatten();
                    if let Some(clients) = &mut compute {
                        rank(clients);
                    }
                    let fan_rpm = hwmon.as_ref().and_then(|hw| number(hw, "fan1_input"));
                    let power_limit_w = hwmon
                        .as_ref()
                        .and_then(|hw| number(hw, "power1_cap"))
                        .filter(|w| *w > 0.)
                        .map(|uw| uw / 1e6);
                    self.inventory.insert(
                        id.clone(),
                        Inventory {
                            sampled: now,
                            identity,
                            hwmon: hwmon.clone(),
                            fan_rpm,
                            power_limit_w,
                            compute,
                        },
                    );
                }
                if let Some(saved) = self.inventory.get(&id) {
                    gpu.fan_rpm = saved.fan_rpm;
                    gpu.power_limit_w = saved.power_limit_w;
                    gpu.compute = saved.compute.clone();
                    if gpu.fan_rpm.is_some() || gpu.power_limit_w.is_some() || gpu.compute.is_some()
                    {
                        gpu.fan_process_age_ms =
                            Some(now.duration_since(saved.sampled).as_millis() as u64);
                    }
                }
                if let Some(h) = &hwmon {
                    sensors(h, &mut gpu);
                    if vendor == "Intel" && gpu.power_w.is_none() {
                        if let Some(uj) = integer(h, "energy1_input") {
                            if let Some((before, old)) = self.energy.get(&id) {
                                let dt = now.duration_since(*before).as_secs_f64();
                                if dt > 0. && uj >= *old {
                                    gpu.power_w = Some((uj - old) as f64 / 1e6 / dt);
                                    gpu.power_derived = true;
                                }
                            }
                            energy.insert(id.clone(), (now, uj));
                        }
                    }
                }
                if vendor == "AMD" {
                    gpu.usage_pct = percent(&dev, "gpu_busy_percent");
                    gpu.memory_busy_pct = percent(&dev, "mem_busy_percent");
                    gpu.vram_total_mib = number(&dev, "mem_info_vram_total")
                        .filter(|t| *t > 0.)
                        .map(|v| v / MIB);
                    gpu.vram_used_mib = number(&dev, "mem_info_vram_used")
                        .map(|v| v / MIB)
                        .filter(|used| gpu.vram_total_mib.is_none_or(|total| *used <= total));
                    gpu.core_mhz = gpu.core_mhz.or_else(|| dpm(&dev, "pp_dpm_sclk"));
                    gpu.memory_mhz = gpu.memory_mhz.or_else(|| dpm(&dev, "pp_dpm_mclk"));
                } else if vendor == "Intel" {
                    gpu.core_mhz = number(&card, "gt_act_freq_mhz")
                        .or_else(|| number(&card, "gt/gt0/rps_act_freq_mhz"))
                        .or_else(|| number(&dev, "tile0/gt0/freq0/act_freq"))
                        .or(gpu.core_mhz);
                }
                if hwmon.is_some()
                    || gpu.core_mhz.is_some()
                    || gpu.usage_pct.is_some()
                    || gpu.vram_total_mib.is_some()
                    || gpu.compute.is_some()
                {
                    gpu.source = "DRM".into();
                }
            }
            devices.insert(id, gpu);
        }
        self.names.retain(|(id, _, _), _| devices.contains_key(id));
        self.inventory
            .retain(|id, _| devices.get(id).is_some_and(|g| g.source == "DRM"));
        self.energy = energy;
    }
}

fn awake(dev: &Path) -> bool {
    !matches!(
        value(&dev.join("power/runtime_status")).as_deref(),
        Some("suspended" | "suspending")
    )
}

fn link(dev: &Path, gpu: &mut Gpu) {
    if gpu.pcie_generation.is_none() {
        gpu.pcie_generation = value(&dev.join("current_link_speed"))
            .as_deref()
            .and_then(|raw| raw.strip_suffix(" GT/s PCIe"))
            .and_then(|speed| match speed {
                "2.5" => Some(1),
                "5" | "5.0" => Some(2),
                "8" | "8.0" => Some(3),
                "16" | "16.0" => Some(4),
                "32" | "32.0" => Some(5),
                "64" | "64.0" => Some(6),
                "128" | "128.0" => Some(7),
                _ => None,
            });
    }
    if gpu.pcie_width.is_none() {
        gpu.pcie_width = value(&dev.join("current_link_width"))
            .and_then(|raw| raw.parse().ok())
            .and_then(lane_count);
    }
}

fn children<'a>(dir: &Path, prefix: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(move |e| {
            e.file_name()
                .to_str()
                .and_then(|s| s.strip_prefix(prefix))
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|e| e.path())
}

fn value(path: &Path) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn hex(path: &Path) -> Option<String> {
    let n = u16::from_str_radix(value(path)?.strip_prefix("0x")?, 16).ok()?;
    Some(format!("{n:04x}"))
}

fn integer(dir: &Path, key: &str) -> Option<u64> {
    value(&dir.join(key))?
        .parse::<u64>()
        .ok()
        .filter(|v| *v != u64::MAX)
}

fn number(dir: &Path, key: &str) -> Option<f64> {
    integer(dir, key).map(|n| n as f64)
}

fn percent(dir: &Path, key: &str) -> Option<f64> {
    number(dir, key).filter(|v| *v <= 100.)
}

fn dpm(dir: &Path, key: &str) -> Option<f64> {
    // Only the line explicitly marked active. Some drivers put a space
    // between the integer and the MHz suffix.
    let raw = value(&dir.join(key))?;
    let line = raw.lines().find(|line| line.contains('*'))?;
    let mhz = line.split_once(':')?.1.trim().to_ascii_lowercase();
    let (freq, suffix) = mhz.split_once("mhz")?;
    if suffix.trim() != "*" {
        return None;
    }
    Some(freq.trim().parse::<u32>().ok()? as f64)
}

fn sensors(hw: &Path, gpu: &mut Gpu) {
    for n in 1..=3 {
        let Some(mc) =
            value(&hw.join(format!("temp{n}_input"))).and_then(|v| v.parse::<i32>().ok())
        else {
            continue;
        };
        if !(-273_150..=250_000).contains(&mc) {
            continue;
        }
        let temp = (mc as f64) / 1000.;
        let label = value(&hw.join(format!("temp{n}_label")))
            .unwrap_or_default()
            .to_ascii_lowercase();
        match label.as_str() {
            "edge" | "gpu" | "package" | "" if n == 1 || !label.is_empty() => {
                gpu.temp_c = Some(temp);
                gpu.thermal_limit_c = number(hw, &format!("temp{n}_crit"))
                    .filter(|mc| (1.0..=250_000.).contains(mc))
                    .map(|mc| mc / 1000.);
            }
            "junction" | "hotspot" | "hot spot" => gpu.hotspot_c = Some(temp),
            _ => {}
        }
    }
    for n in 1..=2 {
        let Some(hz) = number(hw, &format!("freq{n}_input")) else {
            continue;
        };
        let mhz = Some(hz / 1e6);
        match value(&hw.join(format!("freq{n}_label"))).as_deref() {
            Some("sclk" | "gfxclk") => gpu.core_mhz = mhz,
            Some("mclk" | "uclk") => gpu.memory_mhz = mhz,
            None if gpu.vendor == "AMD" && n == 1 => gpu.core_mhz = mhz,
            None if gpu.vendor == "AMD" && n == 2 => gpu.memory_mhz = mhz,
            _ => {}
        }
    }
    gpu.power_w = number(hw, "power1_average")
        .or_else(|| number(hw, "power1_input"))
        .map(|v| v / 1e6);
}

fn kfd(root: &Path, dev: &Path) -> Option<Vec<ComputeProcess>> {
    let gpu_id = children(&root.join("topology/nodes"), "").find_map(|node| {
        let id = integer(&node, "gpu_id").filter(|id| *id > 0)?;
        let props = value(&node.join("properties"))?;
        let minor = props
            .lines()
            .find_map(|s| s.strip_prefix("drm_render_minor "))?
            .trim()
            .parse::<u32>()
            .ok()?;
        dev.join(format!("drm/renderD{minor}"))
            .exists()
            .then_some(id)
    })?;
    let mut processes = Vec::new();
    for entry in fs::read_dir(root.join("proc")).ok()? {
        let entry = entry.ok()?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        let path = entry.path();
        let vram = number(&path, &format!("vram_{gpu_id}")).map(|v| v / MIB);
        // An idle KFD client may have a zero-valued entry for every card.
        let mut assigned = vram.is_some_and(|v| v > 0.);
        if !assigned {
            for queue in fs::read_dir(path.join("queues")).ok()? {
                if integer(&queue.ok()?.path(), "gpuid")? == gpu_id {
                    assigned = true;
                    break;
                }
            }
        }
        if assigned {
            processes.push(ComputeProcess {
                pid,
                vram_mib: vram,
            });
        } else if vram.is_none() {
            // An unreadable or exiting client cannot establish an empty list.
            return None;
        }
    }
    Some(processes)
}

// Use the installed PCI ID database only for identification and cache matches.
// Avoid spawning lspci or embedding a hardware database in the binary.
fn pci_name(vendor: &str, model: &str) -> Option<String> {
    let data = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
        .iter()
        .find_map(|p| fs::read_to_string(p).ok())?;
    let start = format!("{vendor}  ");
    let key = format!("\t{model}  ");
    let mut lines = data
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'));
    lines.find(|l| l.starts_with(&start))?;
    let name = lines
        .take_while(|l| l.starts_with('\t'))
        .find_map(|l| l.strip_prefix(&key))?;
    Some(name.trim().to_owned())
}

#[cfg(test)]
mod tests;
