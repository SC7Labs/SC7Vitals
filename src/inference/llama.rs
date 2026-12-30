//! Aggregate Prometheus counters and optional single-model metadata.
mod basalt;
use super::http::{get, Route};
use super::{label, model_id, Inference};
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
struct Catalog {
    data: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    id: String,
    meta: Option<Metadata>,
    owned_by: Option<String>,
}
#[derive(Deserialize)]
struct Metadata {
    size: Option<u64>,
    quantization: Option<String>,
}

struct SingleModel {
    name: String,
    bytes: Option<u64>,
    quantization: Option<String>,
    llama: bool,
}

fn single_model(data: &[u8]) -> Option<SingleModel> {
    let catalog: Catalog = serde_json::from_slice(data).ok()?;
    // A router's list of available models does not identify its active model.
    let [model] = catalog.data.as_slice() else {
        return None;
    };
    let bytes = model.meta.as_ref().and_then(|m| m.size).filter(|n| *n > 0);
    let llama = matches!(model.owned_by.as_deref(), Some("llamacpp" | "llama.cpp"));
    let quantization = model
        .meta
        .as_ref()
        .and_then(|m| m.quantization.as_deref())
        .and_then(label);
    Some(SingleModel {
        name: model_id(&model.id)?,
        bytes,
        quantization,
        llama,
    })
}

#[derive(Default)]
pub(super) struct Counters {
    prompt: Option<u64>,
    generated: Option<u64>,
    prompt_secs: Option<f64>,
    generation_secs: Option<f64>,
    // Distinguish label changes without keeping paths from model labels.
    basalt_scope: Option<u64>,
}

fn delta(
    count: Option<u64>,
    seconds: Option<f64>,
    old_count: Option<u64>,
    old_sec: Option<f64>,
) -> Option<f64> {
    let n = count?.checked_sub(old_count?)?;
    let dt = seconds? - old_sec?;
    let rate = n as f64 / dt;
    (dt > 0.0 && rate.is_finite()).then_some(rate)
}

fn count(v: f64) -> Option<u64> {
    (v.fract() == 0.0 && v <= (1_u64 << 53) as f64).then_some(v as u64)
}

pub(super) fn metrics(data: &str, old: Option<&Counters>) -> (Inference, Counters) {
    if data.contains("basalt_") {
        match basalt::parse(data) {
            Ok(Some((sample, counters))) => return finish(sample, counters, old),
            Err(()) => return (Inference::status("Invalid response"), Counters::default()),
            Ok(None) => {}
        }
    }
    // llama.cpp supports only the unlabelled aggregate series.
    let mut result = Inference::default();
    let mut now = Counters::default();
    let mut seen = [false; 9];
    for line in data.lines() {
        let mut words = line.split_ascii_whitespace();
        let Some(name) = words.next().and_then(|n| n.strip_prefix("llamacpp:")) else {
            continue;
        };
        let Some(value) = words
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n >= 0.0)
        else {
            continue;
        };
        if words.next().is_some() {
            continue;
        }
        let index = match name {
            "prompt_tokens_total" => {
                now.prompt = count(value);
                0
            }
            "tokens_predicted_total" => {
                now.generated = count(value);
                1
            }
            "prompt_seconds_total" => {
                now.prompt_secs = Some(value);
                2
            }
            "tokens_predicted_seconds_total" => {
                now.generation_secs = Some(value);
                3
            }
            "prompt_tokens_seconds" => {
                result.prompt_tps = Some(value);
                4
            }
            "predicted_tokens_seconds" => {
                result.generation_tps = Some(value);
                5
            }
            "requests_processing" => {
                result.sessions = count(value);
                6
            }
            "requests_deferred" => {
                result.queued = count(value);
                7
            }
            "kv_cache_usage_ratio" => {
                result.kv_cache_pct = (value <= 1.0).then_some(value * 100.0);
                8
            }
            _ => continue,
        };
        if seen[index] {
            return (Inference::status("Invalid response"), Counters::default());
        }
        seen[index] = true;
    }
    finish(result, now, old)
}

fn finish(mut result: Inference, now: Counters, old: Option<&Counters>) -> (Inference, Counters) {
    result.sustained_prompt_tps = delta(now.prompt, now.prompt_secs, Some(0), Some(0.));
    result.sustained_generation_tps = delta(now.generated, now.generation_secs, Some(0), Some(0.));
    if let Some(prev) = old.filter(|c| c.basalt_scope == now.basalt_scope) {
        if result.prompt_tps.is_none() {
            result.prompt_tps = delta(now.prompt, now.prompt_secs, prev.prompt, prev.prompt_secs);
            result.prompt_derived = result.prompt_tps.is_some();
        }
        if result.generation_tps.is_none() {
            result.generation_tps = delta(
                now.generated,
                now.generation_secs,
                prev.generated,
                prev.generation_secs,
            );
            result.generation_derived = result.generation_tps.is_some();
        }
    }
    result.derived_rates = result.prompt_derived || result.generation_derived;
    result.prompt_tokens = now.prompt;
    result.generated_tokens = now.generated;
    if result.has_metrics() {
        result.status = "Connected".to_owned();
        result.backend = Some(
            if now.basalt_scope.is_some() {
                "Basalt"
            } else {
                "llama.cpp"
            }
            .to_owned(),
        );
    } else {
        result.status = "No metrics".to_owned();
    }
    (result, now)
}

pub(super) fn budget(interval_ms: u64) -> Duration {
    Duration::from_millis(if interval_ms < 300 {
        (interval_ms / 2).max(1)
    } else {
        160
    })
}

// Keep a slow metadata endpoint from throttling healthy aggregate counters.
// Retain only a failure reason, never readings from an earlier sample.
#[derive(Default)]
struct Cooldown(Option<(Instant, &'static str)>);

impl Cooldown {
    fn pause(&mut self, reason: &'static str) {
        self.0 = Some((Instant::now() + Duration::from_secs(1), reason));
    }

    fn request(
        &mut self,
        port: u16,
        route: Route,
        end: Instant,
        fast_budget: Option<Duration>,
    ) -> Result<Vec<u8>, &'static str> {
        let start = Instant::now();
        let Some(budget) = fast_budget else {
            self.0 = None;
            return get(port, route, end);
        };
        if let Some((until, reason)) = self.0 {
            if start < until {
                return Err(reason);
            }
        }
        // The previous route can consume the entire sample budget.
        if start >= end {
            return Err("Timeout");
        }
        let result = get(port, route, end);
        match result {
            Err(reason) => self.pause(reason),
            Ok(_) if start.elapsed() >= budget * 3 / 4 => self.pause("Slow source"),
            Ok(_) => self.0 = None,
        }
        result
    }
}

pub(super) struct Client {
    port: u16,
    scrape: bool,
    old: Option<(Option<String>, Counters)>,
    metrics_retry: Cooldown,
    models_retry: Cooldown,
}

impl Client {
    pub(super) fn new(port: u16, scrape: bool) -> Self {
        Self {
            port,
            scrape,
            old: None,
            metrics_retry: Cooldown::default(),
            models_retry: Cooldown::default(),
        }
    }

    pub(super) fn sample_at(&mut self, interval_ms: u64) -> Inference {
        let limit = budget(interval_ms);
        let end = Instant::now() + limit;
        let fast = (interval_ms < 300).then_some(limit);
        let scrape = self.scrape.then(|| {
            self.metrics_retry
                .request(self.port, Route::Metrics, end, fast)
        });
        // Basalt exports the model identity in the aggregate itself. Avoid
        // a redundant metadata request and a race with a catalog change.
        let self_describing = matches!(&scrape, Some(Ok(body)) if std::str::from_utf8(body)
            .is_ok_and(|data| data.lines().any(|line| line.trim_start().starts_with("basalt_requests_running{"))));
        let model = if self_describing {
            Err("No metrics")
        } else {
            self.models_retry
                .request(self.port, Route::Models, end, fast)
        };
        let metadata = model.as_ref().ok().and_then(|body| single_model(body));
        if fast.is_some() && model.is_ok() && metadata.is_none() {
            self.models_retry.pause("No metrics");
        }
        let id = metadata.as_ref().map(|m| m.name.clone());
        let previous = self.old.take();
        let old = previous
            .as_ref()
            .filter(|(name, _)| name == &id)
            .map(|(_, c)| c);
        let mut result = match scrape {
            Some(Ok(body)) => {
                let Ok(data) = std::str::from_utf8(&body) else {
                    if fast.is_some() {
                        self.metrics_retry.pause("Invalid response");
                    }
                    return Inference::status("Invalid response");
                };
                let (sample, counters) = metrics(data, old);
                if sample.has_metrics() {
                    self.old = Some((id, counters));
                } else if fast.is_some() {
                    self.metrics_retry.pause(if sample.status == "No metrics" {
                        "No metrics"
                    } else {
                        "Invalid response"
                    });
                }
                sample
            }
            Some(Err(reason)) => Inference::status(reason),
            None => Inference::status(model.err().unwrap_or("No metrics")),
        };
        // A Basalt scrape carries its own model identity. A separate catalog
        // can be stale, describe a different model, or list multiple models.
        if result.model.is_some() || result.status == "Invalid response" {
            return result;
        }
        if let Some(model) = metadata {
            if !result.has_metrics() {
                result.status = "Model only".to_owned();
            }
            if model.llama {
                result.backend = Some("llama.cpp".to_owned());
            }
            result.model = Some(model.name);
            result.weights_bytes = model.bytes;
            result.quantization = model.quantization;
        }
        result
    }
}
