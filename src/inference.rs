//! Opt-in, aggregate-only inference sources. See docs/INFERENCE.md.
mod http;
mod lad;
mod llama;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Inference {
    /// Milliseconds since the local poll, including failures. Absent in older captures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<u64>,
    pub status: String,
    pub backend: Option<String>,
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    pub prompt_tps: Option<f64>,
    pub generation_tps: Option<f64>,
    /// Cumulative phase throughput over the producer's reporting window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sustained_prompt_tps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sustained_generation_tps: Option<f64>,
    pub prompt_tokens: Option<u64>,
    pub generated_tokens: Option<u64>,
    pub ttft_ms: Option<f64>,
    /// Cumulative histogram mean, independent of any current request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_ttft_ms: Option<f64>,
    pub context_pct: Option<f64>,
    pub kv_cache_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kv_cache_derived: bool,
    /// Resident model memory if independently reported by the producer.
    pub model_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_ram_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_vram_bytes: Option<u64>,
    /// Tensor size is not evidence of residency or accelerator placement.
    pub weights_bytes: Option<u64>,
    pub gpu_layers: Option<u64>,
    pub total_layers: Option<u64>,
    pub sessions: Option<u64>,
    pub queued: Option<u64>,
    pub derived_rates: bool,
    #[serde(default)]
    pub prompt_derived: bool,
    #[serde(default)]
    pub generation_derived: bool,
    pub context_derived: bool,
}

impl Inference {
    fn status(value: &str) -> Self {
        Self {
            status: value.to_owned(),
            ..Self::default()
        }
    }

    fn has_metrics(&self) -> bool {
        self.sessions.is_some()
            || self.queued.is_some()
            || self.prompt_tps.is_some()
            || self.generation_tps.is_some()
            || self.sustained_prompt_tps.is_some()
            || self.sustained_generation_tps.is_some()
            || self.prompt_tokens.is_some()
            || self.generated_tokens.is_some()
            || self.ttft_ms.is_some()
            || self.mean_ttft_ms.is_some()
            || self.context_pct.is_some()
            || self.model_bytes.is_some()
            || self.model_ram_bytes.is_some()
            || self.model_vram_bytes.is_some()
            || self.weights_bytes.is_some()
            || self.gpu_layers.is_some()
            || self.total_layers.is_some()
            || self.kv_cache_pct.is_some()
    }
}

fn label(value: &str) -> Option<String> {
    let name = value.trim();
    (!name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || " .-_:,+()[]".contains(ch)))
    .then(|| name.to_owned())
}

fn model_id(value: &str) -> Option<String> {
    // Local servers sometimes advertise an absolute GGUF path as their id.
    value.rsplit('/').next().and_then(label)
}

enum Source {
    Off,
    Lad(PathBuf),
    Llama(llama::Client),
}

fn parse(endpoint: &str) -> Option<Source> {
    match endpoint {
        "" => return Some(Source::Off),
        "lad" => return Some(Source::Llama(llama::Client::new(8087, true))),
        _ => {}
    }
    if endpoint.len() > 4096 || endpoint.chars().any(char::is_control) {
        return None;
    }
    let file = Path::new(endpoint);
    if file.is_absolute() && file.file_name().is_some() {
        return Some(Source::Lad(file.to_owned()));
    }
    let (port, path) = endpoint
        .strip_prefix("http://127.0.0.1:")?
        .split_once('/')?;
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|p| *p > 0)?;
    let metrics = match path {
        "metrics" => true,
        "v1/models" => false,
        _ => return None,
    };
    Some(Source::Llama(llama::Client::new(port, metrics)))
}

pub fn valid_endpoint(endpoint: &str) -> bool {
    parse(endpoint).is_some()
}

pub struct Collector {
    source: Option<Source>,
}

impl Collector {
    pub fn new(endpoint: &str) -> Self {
        Self {
            source: parse(endpoint),
        }
    }

    pub fn sample(&mut self) -> Inference {
        self.sample_at(1000)
    }

    /// Request fresh data at the selected cadence. Fast HTTP samples use a
    /// shorter shared deadline, leaving the dispatcher time to publish them.
    pub fn sample_at(&mut self, interval_ms: u64) -> Inference {
        let mut reading = match &mut self.source {
            Some(Source::Off) => Inference::status("Off"),
            Some(Source::Lad(path)) => lad::read(path).unwrap_or_else(Inference::status),
            Some(Source::Llama(client)) => client.sample_at(interval_ms),
            None => Inference::status("Invalid source"),
        };
        reading.age_ms = Some(0);
        reading
    }
}

#[cfg(test)]
mod tests;
