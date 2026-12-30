use super::*;
use std::fmt::Write;
fn flag(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "Detected",
        Some(false) => "No events",
        None => "Unavailable",
    }
}
fn state(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "On",
        Some(false) => "Off",
        None => "—",
    }
}
pub fn report(h: &History, select: Focus, p: &Preferences) -> String {
    let Some(f) = h.last() else {
        return "Collecting the first sample…".into();
    };
    let mut s = String::new();
    let sys = &f.system;
    let c = &sys.cpu;
    let a = &f.inference;
    let all = select == Focus::Overview;
    let _ = writeln!(
        s,
        "SC7Vitals    {}    •    {} samples    •    — unavailable\n",
        precise_time(f.epoch_ms),
        h.frames.len()
    );
    if let Some(seconds) = f.uptime_secs {
        let _ = writeln!(
            s,
            "System uptime    {} since boot (includes sleep)\n",
            uptime(seconds)
        );
    }
    for msg in f.alerts() {
        let _ = writeln!(s, "! {msg}");
    }
    if all {
        let _ = writeln!(
            s,
            "COLLECTOR UPDATES    Last 30 intervals, excluding timeouts"
        );
        for (name, group) in [
            ("CPU", Refresh::Main),
            ("GPU", Refresh::Main),
            ("System", Refresh::Other),
            ("Thermal", Refresh::Other),
            ("Inference", Refresh::Other),
        ] {
            let _ = writeln!(s, "{name:<16} {}", delivered(h, name, group));
        }
        s.push_str("Drivers can repeat a value across reads.\n");
        if p.economy {
            s.push_str("Economy enabled    Live history limited to selected range.\n");
        }
        s.push('\n');
    }
    if all || select == Focus::Auto {
        let _ = writeln!(
            s,
            "PROCESSES    ≈ CPU per logical processor    Resident memory"
        );
        let _ = writeln!(
            s,
            "Window {} ms    Sample age {} ms",
            num(sys.io_tasks_interval_ms),
            num(sys.io_tasks_age_ms)
        );
        for (i, t) in sys.processes.iter().enumerate() {
            let label = if p.hide_pids {
                format!("Process {:02}", i + 1)
            } else {
                format!("{}  {}", t.pid, t.name)
            };
            let _ = writeln!(
                s,
                "{label:<32}   {:>8}   {:>12}",
                fmt(t.cpu_pct, 1, "%"),
                fmt(t.rss_bytes.map(|v| v as f64 / 1048576.), 1, " MiB")
            );
        }
    }
    if all || matches!(select, Focus::Auto | Focus::Cooling) {
        s.push_str("\nCOOLING    Fan tachometers\n");
        if sys.fans.is_empty() {
            s.push_str("No readable fan sensors\n");
        }
        for fan in &sys.fans {
            let _ = writeln!(s, "{:<40}   {} rpm", fan.name, num(fan.rpm.map(u64::from)));
        }
        if select == Focus::Cooling {
            for gpu in &f.gpus {
                let _ = writeln!(
                    s,
                    "{}    {}    Fan {}    {}",
                    gpu.name,
                    temp(gpu.temp_c),
                    pct(gpu.fan_pct),
                    fmt(gpu.fan_rpm, 0, " rpm")
                );
            }
        }
        let _ = writeln!(s, "\nTHERMALS    All available sensor readings");
        for (label, value) in super::sensors::temperatures(f) {
            let _ = writeln!(s, "{label:<40}   {value:>6.1} °C");
        }
    }
    if all || select == Focus::Auto {
        s.push_str("\nNETWORK    ≈ Receive and transmit per interface\n");
        if sys.network.is_empty() {
            s.push_str("No readable interfaces\n");
        }
        for n in &sys.network {
            let _ = writeln!(
                s,
                "{:<24}  ↓ {:>14}    ↑ {:>14}",
                n.name,
                rate(n.rx_bps),
                rate(n.tx_bps)
            );
        }
        s.push_str("\nACCELERATORS\n");
        if sys.accelerators.is_empty() {
            s.push_str("No NPU telemetry exposed\n");
        }
        for n in &sys.accelerators {
            let _ = writeln!(
                s,
                "{:<28}  {}   {}",
                n.name,
                pct(n.busy_pct),
                fmt(n.mhz, 0, " MHz")
            );
        }
        s.push('\n');
    }
    if all || select == Focus::Inference {
        let _=writeln!(s,"INFERENCE    {}    {}\nModel ID      {}\nPrompt        {} tokens    {}\nGeneration    {} tokens    {}\nTTFT          {}    Sessions {}    Queued {}\nContext       {}    KV cache {}\nGPU layers    {} / {}    Resident {}    Weights {}\n",
            a.status,a.backend.as_deref().unwrap_or("—"),a.model.as_deref().unwrap_or("—"),
            num(a.prompt_tokens),fmt(a.prompt_tps,2,if a.prompt_derived{" t/s derived"}else{" t/s reported"}),
            num(a.generated_tokens),fmt(a.generation_tps,2,if a.generation_derived{" t/s derived"}else{" t/s reported"}),
            fmt(a.ttft_ms,1," ms"),num(a.sessions),num(a.queued),fmt(a.context_pct,2,if a.context_derived{"% derived"}else{"%"}),fmt(a.kv_cache_pct,2,if a.kv_cache_derived {"% derived"}else{"%"}),
            num(a.gpu_layers),num(a.total_layers),fmt(gib(a.model_bytes),2," GiB"),fmt(gib(a.weights_bytes),2," GiB"));
        let _ = writeln!(
            s,
            "Quantization {}    Model RAM {}    VRAM {}\nMean TTFT {}    Server lifetime",
            a.quantization.as_deref().unwrap_or("—"),
            fmt(gib(a.model_ram_bytes), 2, " GiB"),
            fmt(gib(a.model_vram_bytes), 2, " GiB"),
            fmt(a.mean_ttft_ms, 1, " ms")
        );
        let _ = writeln!(
            s,
            "Sustained    Prompt {}    Generation {}",
            fmt(a.sustained_prompt_tps, 2, " t/s"),
            fmt(a.sustained_generation_tps, 2, " t/s")
        );
        if let Some(age) = a.age_ms {
            let _ = writeln!(s, "Source sample age   {age} ms");
        }
        let _=writeln!(s,"CORRELATION    Prompt and generation in tokens/s\nTime       Prompt  Generate   CPU °C   MHz   GPU °C    GPU W  PSI %");
        let id = f.gpu(&p.gpu_id).map_or("", |g| &g.id);
        for t in h
            .frames
            .iter()
            .rev()
            .filter(|f| f.refresh.includes(Refresh::Other) && f.inference.age_ms.unwrap_or(0) == 0)
            .take(15)
        {
            let g = t.gpu(id);
            let _ = writeln!(
                s,
                "{}  {:>7}  {:>8}  {:>7}  {:>4}  {:>7}  {:>7}  {:>5}",
                precise_time(t.epoch_ms),
                fmt(t.inference.prompt_tps, 1, ""),
                fmt(t.inference.generation_tps, 1, ""),
                fmt(t.system.cpu.temp_c, 1, ""),
                fmt(t.system.cpu.mhz, 0, ""),
                fmt(g.and_then(|v| v.temp_c), 1, ""),
                fmt(g.and_then(|v| v.power_w), 1, ""),
                fmt(t.system.memory.pressure_pct, 2, "")
            );
        }
        let _ = writeln!(s, "\nEVENTS    Most recent first");
        if h.events.is_empty() {
            s.push_str("No changes recorded.\n");
        }
        for (t, event) in h.events.iter().rev() {
            let _ = writeln!(
                s,
                "−{:>5.1} s  {event}",
                f.elapsed_ms.saturating_sub(*t) as f64 / 1000.
            );
        }
        s.push('\n');
    }
    if all || matches!(select, Focus::Processor | Focus::Cores) {
        let _=writeln!(s,"PROCESSOR    {}\n≈ Load {}   ≈ Clock {} ({})\n{} {}    Power {} ({})\nThermal throttling {}    Power throttling {}",
            c.model,pct(c.usage_pct),fmt(c.mhz,0," MHz"),c.freq_source.as_deref().unwrap_or("—"),c.temp_source.as_deref().unwrap_or("Package"),temp(c.temp_c),
            fmt(c.power_w,2," W"),c.power_source.as_deref().unwrap_or("—"),flag(c.thermal_throttled),flag(c.power_throttled));
        let _ = writeln!(
            s,
            "Boost policy {}    Nominal {}    ≈ Threads above nominal {}",
            state(c.boost_enabled),
            fmt(c.nominal_mhz, 0, " MHz"),
            num(c.boosted_threads.map(u64::from))
        );
        if c.power_limits_w.is_empty() {
            s.push_str("Package power limits unavailable\n");
        }
        for (name, limit) in &c.power_limits_w {
            let _ = writeln!(s, "Power limit    {name}    {limit:.2} W");
        }
        for (k, t) in &c.ccd_c {
            let _ = writeln!(s, "{k}   {t:.1}°C");
        }
        s.push_str("Socket / die / core       ≈ load    Thread     ≈ load     MHz\n");
        let n = |v: Option<u32>| v.map_or_else(|| "—".into(), |x| x.to_string());
        for v in &c.cores {
            for t in &v.threads {
                let _ = writeln!(
                    s,
                    "{:>4}   / {:>3} / {:>4}      {:>6}      {:>4}     {:>6}    {:>5}",
                    n(v.package),
                    n(v.die),
                    n(v.id),
                    pct(v.usage_pct),
                    t.id,
                    pct(t.usage_pct),
                    fmt(t.mhz, 0, "")
                );
            }
        }
        s.push('\n');
    }
    if all || select == Focus::Graphics {
        for g in &f.gpus {
            let _=writeln!(s,"GRAPHICS    {}    {}    {}\nLoad {}    VRAM {} / {} MiB   Memory busy {}\nTemperature {}   Hotspot {}   GPU / SoC {}{}\nCore {}   Memory {}   Fan {}  {}\nPCIe RX {}   TX {}",
                g.name,g.id,g.source,pct(g.usage_pct),fmt(g.vram_used_mib,1,""),fmt(g.vram_total_mib,1,""),pct(g.memory_busy_pct),
                temp(g.temp_c),temp(g.hotspot_c),if g.power_derived{"≈ "}else{""},fmt(g.power_w,2," W"),fmt(g.core_mhz,0," MHz"),fmt(g.memory_mhz,0," MHz"),pct(g.fan_pct),fmt(g.fan_rpm,0," rpm"),
                fmt(g.pcie_rx_mib_s,2," MiB/s"),fmt(g.pcie_tx_mib_s,2," MiB/s"));
            let _ = writeln!(s, "Negotiated PCIe   Gen {} ×{}\nPower limit {}    Limiting {}\nThermal slowdown {}    Limiting {}",
                num(g.pcie_generation.map(u64::from)), num(g.pcie_width.map(u64::from)),
                fmt(g.power_limit_w,1," W"),state(g.power_limited),temp(g.thermal_limit_c),state(g.thermal_limited));
            if let Some(age) = g.pcie_age_ms {
                let _ = writeln!(s, "PCIe sample age   {age} ms");
            }
            if let Some(age) = g.fan_process_age_ms {
                let _ = writeln!(s, "Inventory age (fan, limits, clients)   {age} ms");
            }
            for (kind, clients) in [("Compute", &g.compute), ("Graphics", &g.graphics)] {
                let Some(ps) = clients else {
                    let _ = writeln!(s, "{kind} processes unavailable");
                    continue;
                };
                let _ = writeln!(
                    s,
                    "{kind} processes    {}    Shared PIDs may appear in both lists",
                    ps.len()
                );
                for v in ps {
                    let _ = writeln!(
                        s,
                        "PID {:>8}     {}",
                        if p.hide_pids {
                            "hidden".into()
                        } else {
                            v.pid.to_string()
                        },
                        fmt(v.vram_mib, 1, " MiB")
                    );
                }
            }
            s.push('\n');
        }
    }
    if all || select == Focus::Memory {
        let m = &sys.memory;
        let _ = writeln!(
            s,
            "Available {}    Cached {}",
            fmt(gib(m.available_bytes), 2, " GiB"),
            fmt(gib(m.cached_bytes), 2, " GiB")
        );
        let _=writeln!(s,"MEMORY    ≈ {} used of {}\nSwap      {} of {}\nZRAM      {} resident   {} original\nPSI 10 s  {} some   {} full\n",
            fmt(gib(m.used_bytes),2," GiB"),fmt(gib(m.total_bytes),2," GiB"),fmt(gib(m.swap_used_bytes),2," GiB"),fmt(gib(m.swap_total_bytes),2," GiB"),
            fmt(gib(m.zram_bytes),2," GiB"),fmt(gib(m.zram_original_bytes),2," GiB"),fmt(m.pressure_pct,2,"%"),fmt(m.full_pressure_pct,2,"%"));
    }
    if all || select == Focus::Storage {
        s.push_str("STORAGE    Volume capacity and device counters\n");
        for v in &sys.volumes {
            let _ = writeln!(
                s,
                "{}   {} / {}   Available {}",
                v.name,
                fmt(gib(Some(v.used_bytes)), 1, " GiB"),
                fmt(gib(Some(v.total_bytes)), 1, " GiB"),
                fmt(gib(Some(v.available_bytes)), 1, " GiB")
            );
        }
        for d in &sys.disks {
            let _=writeln!(s,"\n{}   {}    {}    {}\n≈ Read {}  ≈ Write {}   In flight {}\n≈ Busy {}   ≈ Request latency {}",
            d.name,fmt(gib(d.capacity_bytes),1," GiB"),temp(d.temp_c),d.health.as_deref().unwrap_or("Health unavailable"),rate(d.read_bps),rate(d.write_bps),num(d.inflight),pct(d.busy_pct),fmt(d.latency_ms,2," ms"));
            match d.smart_age_secs {
                Some(age @ 0..=3600) => {
                    let flags = match d.smart_critical_warnings.as_deref() {
                        Some([]) => "none".into(),
                        Some(names) => names.join(", "),
                        None => "—".into(),
                    };
                    let _ = writeln!(s, "SMART cache  {age} s old    Critical warnings  {flags}");
                    let _ = writeln!(
                        s,
                        "Endurance used {}   Spare {}   Power on {} h   Cached {}",
                        pct(d.smart_percent_used.map(f64::from)),
                        pct(d.smart_avail_spare.map(f64::from)),
                        num(d.smart_power_on_hours),
                        temp(d.smart_temp_c)
                    );
                    let _ = writeln!(
                        s,
                        "Media errors {}   Unsafe shutdowns {}",
                        num(d.smart_media_errors),
                        num(d.smart_unsafe_shutdowns)
                    );
                }
                Some(age) => {
                    let _ = writeln!(s, "SMART cache expired ({age} s old)");
                }
                None if d.name.starts_with("nvme") => s.push_str("SMART cache unavailable\n"),
                None => {}
            }
        }
        let _ = writeln!(
            s,
            "\nAccessible I/O tasks · Read / write · window {} ms · age {} ms",
            num(sys.io_tasks_interval_ms),
            num(sys.io_tasks_age_ms)
        );
        for t in &sys.io_tasks {
            let _ = writeln!(
                s,
                "PID {:>8}    {} / {}",
                if p.hide_pids {
                    "hidden".into()
                } else {
                    t.pid.to_string()
                },
                rate(Some(t.read_bps)),
                rate(Some(t.write_bps))
            );
        }
    }
    s
}

pub(crate) fn summary(h: &History, focus: Focus, pane: Pane, p: &Preferences) -> String {
    let Some(f) = h.last() else {
        return "Waiting for samples".into();
    };
    let cpu = fmt(f.system.cpu.usage_pct, 1, "%");
    let gpu = fmt(f.gpu(&p.gpu_id).and_then(|v| v.usage_pct), 1, "%");
    match focus {
        Focus::Cooling => format!(
            "Cooling, {} fan channels, CPU {}, GPU {}",
            f.system.fans.len(),
            temp(f.system.cpu.temp_c),
            temp(f.gpu(&p.gpu_id).and_then(|v| v.temp_c))
        ),
        Focus::Cores => format!(
            "Per-core load, {} physical cores, total {cpu}",
            f.system.cpu.cores.len()
        ),
        Focus::Processor => format!("CPU utilization {cpu}, {}", temp(f.system.cpu.temp_c)),
        Focus::Graphics => format!("GPU utilization {gpu}"),
        Focus::Memory => format!("Memory {} used", pct(f.ram_pct())),
        Focus::Storage => format!("Storage, {} disks", f.system.disks.len()),
        Focus::Inference => format!(
            "Inference {}, generation {}",
            f.inference.status,
            fmt(f.inference.generation_tps, 1, " tokens per second")
        ),
        Focus::Auto if pane == Pane::System => {
            format!("Temperatures, {} sensors", sensors::sensor_count(h))
        }
        Focus::Auto => format!("Processes, {} entries", f.system.processes.len()),
        Focus::Overview => format!(
            "Overview. CPU {cpu}, GPU {gpu}, {} alerts",
            f.alerts().len()
        ),
    }
}

fn delivered(h: &History, source: &str, group: Refresh) -> String {
    let mut times = h
        .frames
        .iter()
        .rev()
        .filter(|f| {
            f.refresh.includes(group)
                && !f.delayed.iter().any(|d| d == source)
                && (source != "Inference"
                    || f.inference.age_ms.unwrap_or(0) == 0 && f.inference.status != "Off")
        })
        .map(|f| f.elapsed_ms)
        .take(31);
    let Some(end) = times.next() else {
        return "—".into();
    };
    let Some((index, start)) = times.enumerate().last() else {
        return "—".into();
    };
    if end <= start {
        return "—".into();
    }
    format!(
        "{:.1} Hz",
        (index + 1) as f64 * 1000. / (end - start) as f64
    )
}
