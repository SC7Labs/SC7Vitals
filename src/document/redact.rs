//! Build each frame from explicitly selected values. Keep these constructors
//! exhaustive so additions to a recording require a redaction decision.
use super::{Frame, History};
use crate::{
    gpu::{ComputeProcess, Gpu},
    inference::Inference,
    system::{
        Accelerator, Core, Cpu, Disk, Fan, IoTask, Memory, Network, Process, System, Thread, Volume,
    },
    thermal::Sensor,
};
use serde::{Serialize, Serializer};
use std::{collections::HashMap, hash::Hash};

#[cfg(test)]
mod tests;

const PROCESSOR: &str = "Processor (redacted)";

/// Presentation hint for the relative clock. Any input can imitate this
/// marker. Never use it as proof of privacy or to skip a redaction pass.
pub fn is_redacted(history: &History) -> bool {
    history
        .last()
        .is_some_and(|f| f.epoch_ms == f.elapsed_ms && f.system.cpu.model == PROCESSOR)
}

pub(super) struct Frames<'a>(pub(super) &'a [&'a Frame]);

impl Serialize for Frames<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let base = self.0[0].elapsed_ms; // visible() checked the nonempty, ordered range
        let mut aliases = Aliases::default();
        // Stream one transformed frame at a time. No original frame is
        // serialized, written to a temporary file or modified in place.
        serializer.collect_seq(self.0.iter().map(|f| aliases.frame(f, base)))
    }
}

fn ordinal<T: Eq + Hash>(map: &mut HashMap<T, u32>, key: T) -> u32 {
    let next = map.len() as u32 + 1;
    *map.entry(key).or_insert(next)
}

#[derive(Default)]
struct Aliases<'a> {
    labels: HashMap<&'static str, HashMap<&'a str, u32>>,
    gpus: HashMap<&'a str, u32>,
    tasks: HashMap<u32, u32>,
    packages: HashMap<u32, u32>,
    dies: HashMap<u32, u32>,
    cores: HashMap<u32, u32>,
    threads: HashMap<u32, u32>,
}

impl<'a> Aliases<'a> {
    fn label(&mut self, kind: &'static str, name: &'a str) -> String {
        let n = ordinal(self.labels.entry(kind).or_default(), name);
        format!("{kind} {n}")
    }

    fn frame(&mut self, f: &'a Frame, base: u64) -> Frame {
        let elapsed_ms = f.elapsed_ms - base;
        Frame {
            refresh: f.refresh,
            elapsed_ms,
            epoch_ms: elapsed_ms,
            uptime_secs: None,
            system: self.system(&f.system),
            gpus: f.gpus.iter().map(|g| self.gpu(g)).collect(),
            inference: self.inference(&f.inference),
            delayed: f
                .delayed
                .iter()
                .filter(|s| {
                    matches!(
                        s.as_str(),
                        "CPU" | "GPU" | "System" | "Thermal" | "Inference"
                    )
                })
                .cloned()
                .collect(),
            sensors: f
                .sensors
                .iter()
                .map(|s| Sensor {
                    name: self.label("Sensor", &s.name),
                    temp_c: s.temp_c,
                })
                .collect(),
        }
    }

    fn system(&mut self, s: &'a System) -> System {
        let m = &s.memory;
        System {
            cpu: self.cpu(&s.cpu),
            memory: Memory {
                total_bytes: m.total_bytes,
                used_bytes: m.used_bytes,
                available_bytes: m.available_bytes,
                cached_bytes: m.cached_bytes,
                swap_total_bytes: m.swap_total_bytes,
                swap_used_bytes: m.swap_used_bytes,
                zram_bytes: m.zram_bytes,
                zram_original_bytes: m.zram_original_bytes,
                pressure_pct: m.pressure_pct,
                full_pressure_pct: m.full_pressure_pct,
            },
            fans: s
                .fans
                .iter()
                .map(|v| Fan {
                    name: self.label("Fan", &v.name),
                    rpm: v.rpm,
                })
                .collect(),
            network: s
                .network
                .iter()
                .map(|v| Network {
                    name: self.label("Interface", &v.name),
                    rx_bps: v.rx_bps,
                    tx_bps: v.tx_bps,
                })
                .collect(),
            accelerators: s
                .accelerators
                .iter()
                .map(|v| Accelerator {
                    name: self.label("Accelerator", &v.name),
                    busy_pct: v.busy_pct,
                    mhz: v.mhz,
                })
                .collect(),
            disks: s.disks.iter().map(|d| self.disk(d)).collect(),
            volumes: s
                .volumes
                .iter()
                .map(|v| Volume {
                    name: self.label("Volume", &v.name),
                    total_bytes: v.total_bytes,
                    used_bytes: v.used_bytes,
                    available_bytes: v.available_bytes,
                })
                .collect(),
            processes: s
                .processes
                .iter()
                .map(|p| {
                    let pid = ordinal(&mut self.tasks, p.pid);
                    Process {
                        pid,
                        name: format!("Process {pid}"),
                        cpu_pct: p.cpu_pct,
                        rss_bytes: p.rss_bytes,
                    }
                })
                .collect(),
            io_tasks: s
                .io_tasks
                .iter()
                .map(|p| IoTask {
                    pid: ordinal(&mut self.tasks, p.pid),
                    read_bps: p.read_bps,
                    write_bps: p.write_bps,
                })
                .collect(),
            io_tasks_age_ms: s.io_tasks_age_ms,
            io_tasks_interval_ms: s.io_tasks_interval_ms,
        }
    }

    fn cpu(&mut self, c: &'a Cpu) -> Cpu {
        Cpu {
            model: PROCESSOR.into(),
            usage_pct: c.usage_pct,
            mhz: c.mhz,
            freq_source: None,
            temp_c: c.temp_c,
            temp_source: c.temp_source.as_deref().map(|s| self.label("Probe", s)),
            ccd_c: c
                .ccd_c
                .iter()
                .map(|(s, v)| (self.label("CCD", s), *v))
                .collect(),
            power_w: c.power_w,
            power_source: None,
            nominal_mhz: c.nominal_mhz,
            boosted_threads: c.boosted_threads,
            boost_enabled: c.boost_enabled,
            power_limits_w: c
                .power_limits_w
                .iter()
                .map(|(label, w)| (self.label("Limit", label), *w))
                .collect(),
            thermal_throttled: c.thermal_throttled,
            power_throttled: c.power_throttled,
            cores: c
                .cores
                .iter()
                .map(|v| Core {
                    package: v.package.map(|id| ordinal(&mut self.packages, id)),
                    die: v.die.map(|id| ordinal(&mut self.dies, id)),
                    id: v.id.map(|id| ordinal(&mut self.cores, id)),
                    usage_pct: v.usage_pct,
                    mhz: v.mhz,
                    threads: v
                        .threads
                        .iter()
                        .map(|t| Thread {
                            id: ordinal(&mut self.threads, t.id),
                            usage_pct: t.usage_pct,
                            mhz: t.mhz,
                            freq_source: None,
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn disk(&mut self, d: &'a Disk) -> Disk {
        Disk {
            name: self.label("Drive", &d.name),
            capacity_bytes: d.capacity_bytes,
            read_bps: d.read_bps,
            write_bps: d.write_bps,
            busy_pct: d.busy_pct,
            latency_ms: d.latency_ms,
            inflight: d.inflight,
            temp_c: d.temp_c,
            temp_alarm: d.temp_alarm,
            health: d
                .health
                .as_deref()
                .filter(|s| {
                    matches!(
                        *s,
                        "Thermal alarm"
                            | "Live · no thermal alarm"
                            | "live"
                            | "new"
                            | "resetting"
                            | "connecting"
                            | "deleting"
                            | "dead"
                    )
                })
                .map(str::to_owned),
            smart_age_secs: d.smart_age_secs,
            smart_critical_warnings: d.smart_critical_warnings.as_ref().map(|flags| {
                flags
                    .iter()
                    .map(|s| match s.as_str() {
                        "spare" | "temperature" | "degraded" | "readonly" | "volatile_mem"
                        | "pmr_readonly" => s.clone(),
                        _ => "other".into(),
                    })
                    .collect()
            }),
            smart_power_on_hours: d.smart_power_on_hours,
            smart_temp_c: d.smart_temp_c,
            smart_percent_used: d.smart_percent_used,
            smart_avail_spare: d.smart_avail_spare,
            smart_media_errors: d.smart_media_errors,
            smart_unsafe_shutdowns: d.smart_unsafe_shutdowns,
        }
    }

    fn gpu(&mut self, g: &'a Gpu) -> Gpu {
        let n = ordinal(&mut self.gpus, g.id.as_str());
        Gpu {
            id: format!("gpu-{n}"),
            name: format!("GPU {n}"),
            vendor: format!("Device {n}"),
            source: "Redacted".into(),
            usage_pct: g.usage_pct,
            temp_c: g.temp_c,
            hotspot_c: g.hotspot_c,
            vram_used_mib: g.vram_used_mib,
            vram_total_mib: g.vram_total_mib,
            memory_busy_pct: g.memory_busy_pct,
            core_mhz: g.core_mhz,
            memory_mhz: g.memory_mhz,
            power_w: g.power_w,
            power_derived: g.power_derived,
            fan_process_age_ms: g.fan_process_age_ms,
            fan_pct: g.fan_pct,
            fan_rpm: g.fan_rpm,
            pcie_rx_mib_s: g.pcie_rx_mib_s,
            pcie_tx_mib_s: g.pcie_tx_mib_s,
            pcie_age_ms: g.pcie_age_ms,
            pcie_generation: g.pcie_generation,
            pcie_width: g.pcie_width,
            thermal_limit_c: g.thermal_limit_c,
            power_limit_w: g.power_limit_w,
            power_limited: g.power_limited,
            thermal_limited: g.thermal_limited,
            graphics: g.graphics.as_ref().map(|clients| {
                clients
                    .iter()
                    .map(|p| ComputeProcess {
                        pid: ordinal(&mut self.tasks, p.pid),
                        vram_mib: p.vram_mib,
                    })
                    .collect()
            }),
            compute: g.compute.as_ref().map(|clients| {
                clients
                    .iter()
                    .map(|p| ComputeProcess {
                        pid: ordinal(&mut self.tasks, p.pid),
                        vram_mib: p.vram_mib,
                    })
                    .collect()
            }),
        }
    }

    fn inference(&mut self, a: &'a Inference) -> Inference {
        Inference {
            age_ms: a.age_ms,
            status: match a.status.as_str() {
                "Connected" | "Model only" | "Off" | "Offline" | "No metrics"
                | "Invalid source" | "Invalid report" | "Invalid response" | "Auth required"
                | "Slow source" | "Stale" | "Timeout" => a.status.clone(),
                _ => "Unavailable".into(),
            },
            backend: a.backend.as_deref().map(|s| self.label("Backend", s)),
            model: a.model.as_deref().map(|s| self.label("Model", s)),
            quantization: a.quantization.as_deref().map(|id| self.label("Format", id)),
            model_ram_bytes: a.model_ram_bytes,
            model_vram_bytes: a.model_vram_bytes,
            mean_ttft_ms: a.mean_ttft_ms,
            kv_cache_derived: a.kv_cache_derived,
            sustained_prompt_tps: a.sustained_prompt_tps,
            sustained_generation_tps: a.sustained_generation_tps,
            prompt_tps: a.prompt_tps,
            generation_tps: a.generation_tps,
            prompt_tokens: a.prompt_tokens,
            generated_tokens: a.generated_tokens,
            ttft_ms: a.ttft_ms,
            context_pct: a.context_pct,
            kv_cache_pct: a.kv_cache_pct,
            model_bytes: a.model_bytes,
            weights_bytes: a.weights_bytes,
            gpu_layers: a.gpu_layers,
            total_layers: a.total_layers,
            sessions: a.sessions,
            queued: a.queued,
            derived_rates: a.derived_rates,
            prompt_derived: a.prompt_derived,
            generation_derived: a.generation_derived,
            context_derived: a.context_derived,
        }
    }
}
