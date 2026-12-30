//! Basalt 0.0.4 text exposition. Accept only one aggregate model series per
//! metric. Never inspect request labels, hardware, buckets or conversations.
use super::{count, model_id, Counters, Inference};
use std::hash::{DefaultHasher, Hash, Hasher};

const ALLOWED: [&str; 12] = [
    "requests_running",
    "requests_waiting",
    "prompt_tokens_total",
    "generation_tokens_total",
    "prompt_seconds_total",
    "decode_seconds_total",
    "prefill_tokens_per_second",
    "decode_tokens_per_second",
    "kv_cache_used_tokens",
    "kv_cache_capacity_tokens",
    "time_to_first_token_seconds_sum",
    "time_to_first_token_seconds_count",
];

pub(super) fn parse(data: &str) -> Result<Option<(Inference, Counters)>, ()> {
    let mut identity = None;
    let mut llama = false;
    let mut values = [None; ALLOWED.len()];
    let mut seen = [false; ALLOWED.len()];
    for line in data.lines().map(str::trim) {
        llama |= line.starts_with("llamacpp:");
        let Some(rest) = line.strip_prefix("basalt_") else {
            continue;
        };
        let name = rest.split(['{', ' ', '\t']).next().ok_or(())?;
        let Some(i) = ALLOWED.iter().position(|&expected| expected == name) else {
            continue;
        };
        if seen[i] {
            return Err(());
        }
        seen[i] = true;
        let (model, tail) = rest[name.len()..]
            .strip_prefix("{model_name=\"")
            .and_then(|s| s.split_once("\"}"))
            .ok_or(())?;
        if model.is_empty()
            || model.len() > 4096
            || model.contains(['"', '\\'])
            || model.contains(char::is_control)
            || !tail.starts_with([' ', '\t'])
            || identity.is_some_and(|s| s != model)
        {
            return Err(());
        }
        identity = Some(model);
        values[i] = tail
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.);
    }
    let Some(raw) = identity else { return Ok(None) };
    if llama {
        return Err(());
    }
    let mut scope = DefaultHasher::new();
    raw.hash(&mut scope);
    let model = model_id(raw).ok_or(())?;
    let [running, waiting, prompt, generated, prompt_secs, generation_secs, prompt_tps, generation_tps, used, capacity, ttft_sum, ttft_count] =
        values;
    let kv_cache_pct = used
        .and_then(count)
        .zip(capacity.and_then(count))
        .filter(|&(n, cap)| cap > 0 && n <= cap)
        .map(|(n, cap)| n as f64 * 100. / cap as f64);
    let mean_ttft_ms = ttft_sum
        .zip(ttft_count.and_then(count))
        .filter(|&(_, n)| n > 0)
        .map(|(sum, n)| sum / n as f64 * 1000.)
        .filter(|ms| ms.is_finite());
    let sample = Inference {
        model: Some(model),
        sessions: running.and_then(count),
        queued: waiting.and_then(count),
        prompt_tps,
        generation_tps,
        kv_cache_pct,
        kv_cache_derived: kv_cache_pct.is_some(),
        mean_ttft_ms,
        ..Default::default()
    };
    let counters = Counters {
        prompt: prompt.and_then(count),
        generated: generated.and_then(count),
        prompt_secs,
        generation_secs,
        basalt_scope: Some(scope.finish()),
    };
    Ok(Some((sample, counters)))
}
