//! Aggregate JSON sidecar. Never inspect application logs, browser storage or slots.
use super::{http::MAX_BODY, label, model_id, Inference};
use serde::Deserialize;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_AGE: Duration = Duration::from_secs(15);

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Report {
    backend: Option<String>,
    model: Option<String>,
    quantization: Option<String>,
    #[serde(alias = "promptTokS")]
    prompt_tps: Option<f64>,
    #[serde(alias = "decodeTokS")]
    generation_tps: Option<f64>,
    sustained_prompt_tps: Option<f64>,
    sustained_generation_tps: Option<f64>,
    #[serde(alias = "promptTokens")]
    prompt_tokens: Option<u64>,
    #[serde(alias = "outputTokens")]
    generated_tokens: Option<u64>,
    #[serde(alias = "contextUsed")]
    context_used: Option<u64>,
    #[serde(alias = "contextMax")]
    context_max: Option<u64>,
    context_pct: Option<f64>,
    kv_cache_pct: Option<f64>,
    #[serde(alias = "modelTtftSec")]
    model_ttft_sec: Option<f64>,
    ttft_ms: Option<f64>,
    model_bytes: Option<u64>,
    model_ram_bytes: Option<u64>,
    model_vram_bytes: Option<u64>,
    weights_bytes: Option<u64>,
    gpu_layers: Option<u64>,
    total_layers: Option<u64>,
    sessions: Option<u64>,
    queued: Option<u64>,
    #[serde(alias = "lastUpdated")]
    updated_ms: Option<u64>,
}

pub(super) fn read(path: &Path) -> Result<Inference, &'static str> {
    let canon = path.canonicalize().map_err(|_| "Offline")?;
    if ["/proc", "/sys", "/dev"]
        .iter()
        .any(|root| canon.starts_with(root))
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err("Invalid source");
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|_| "Offline")?;
    let meta = file.metadata().map_err(|_| "Offline")?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    if !meta.is_file()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o022 != 0
        || meta.len() > MAX_BODY as u64
    {
        return Err("Invalid source");
    }
    let age = meta
        .modified()
        .and_then(|t| t.elapsed().map_err(std::io::Error::other));
    if !age.is_ok_and(|v| v <= MAX_AGE) {
        return Err("Stale");
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BODY as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "Offline")?;
    if data.len() > MAX_BODY {
        return Err("Invalid source");
    }
    parse(&data, SystemTime::now())
}

pub(super) fn parse(data: &[u8], now: SystemTime) -> Result<Inference, &'static str> {
    let r: Report = serde_json::from_slice(data).map_err(|_| "Invalid report")?;
    if let Some(ms) = r.updated_ms {
        let timestamp = UNIX_EPOCH
            .checked_add(Duration::from_millis(ms))
            .ok_or("Stale")?;
        if !now.duration_since(timestamp).is_ok_and(|v| v <= MAX_AGE) {
            return Err("Stale");
        }
    }

    let direct = r.context_pct.filter(|v| (0.0..=100.0).contains(v));
    let ratio = r
        .context_used
        .zip(r.context_max)
        .filter(|&(used, max)| max > 0 && used <= max)
        .map(|(used, max)| 100.0 * used as f64 / max as f64);
    let total_layers = r.total_layers.filter(|&n| n != 0);
    let mut sample = Inference {
        backend: r.backend.as_deref().and_then(label),
        model: r.model.as_deref().and_then(model_id),
        quantization: r.quantization.as_deref().and_then(label),
        prompt_tps: r.prompt_tps.filter(|&v| v >= 0.0),
        generation_tps: r.generation_tps.filter(|&v| v >= 0.0),
        sustained_prompt_tps: r.sustained_prompt_tps.filter(|&v| v >= 0.),
        sustained_generation_tps: r.sustained_generation_tps.filter(|&v| v >= 0.),
        prompt_tokens: r.prompt_tokens,
        generated_tokens: r.generated_tokens,
        context_pct: direct.or(ratio),
        context_derived: direct.is_none() && ratio.is_some(),
        kv_cache_pct: r.kv_cache_pct.filter(|v| (0.0..=100.0).contains(v)),
        ttft_ms: r
            .ttft_ms
            .or_else(|| r.model_ttft_sec.map(|v| v * 1000.0))
            .filter(|v| v.is_finite() && *v >= 0.0),
        model_bytes: r.model_bytes,
        model_ram_bytes: r.model_ram_bytes,
        model_vram_bytes: r.model_vram_bytes,
        weights_bytes: r.weights_bytes,
        total_layers,
        gpu_layers: r
            .gpu_layers
            .filter(|&n| total_layers.is_none_or(|total| n <= total)),
        sessions: r.sessions,
        queued: r.queued,
        ..Inference::default()
    };
    sample.status = if sample.has_metrics() {
        "Connected"
    } else if sample.model.is_some() {
        "Model only"
    } else {
        "No metrics"
    }
    .to_owned();
    Ok(sample)
}
