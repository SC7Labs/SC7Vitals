use super::*;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[test]
fn poll_age_round_trips_and_legacy_age_remains_unknown() {
    for endpoint in ["", "invalid"] {
        let sample = Collector::new(endpoint).sample_at(50);
        assert_eq!(sample.age_ms, Some(0));
        let mut json = serde_json::to_value(sample).unwrap();
        json["age_ms"] = 967.into();
        let held: Inference = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(held.age_ms, Some(967));
        json.as_object_mut().unwrap().remove("age_ms");
        let legacy: Inference = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(legacy.age_ms, None);
        assert_eq!(serde_json::to_value(legacy).unwrap(), json);
    }
}

#[test]
fn only_opted_in_local_sources_are_valid() {
    for endpoint in [
        "",
        "lad",
        "/tmp/Δ folder/lad.json",
        "http://127.0.0.1:8087/metrics",
        "http://127.0.0.1:5000/v1/models",
    ] {
        assert!(valid_endpoint(endpoint));
    }
    for endpoint in [
        "http://localhost:8087/metrics",
        "https://127.0.0.1:8087/metrics",
        "http://192.0.2.1:8087/metrics",
        "http://127.0.0.1:80@host/metrics",
        "http://127.0.0.1:80/metrics?a",
        "http://127.0.0.1:8087/slots",
        "http://127.0.0.1:80/metrics\r\n",
        "http://127.0.0.1:65536/metrics",
        "http://127.0.0.1:0/metrics",
        "summary.json",
        "/tmp/report\0",
    ] {
        assert!(!valid_endpoint(endpoint));
        assert_eq!(Collector::new(endpoint).sample().status, "Invalid source");
    }
    assert_eq!(Collector::new("").sample().status, "Off");
}

#[test]
fn lad_aggregate_uses_model_ttft_and_direct_counts() {
    let report = br#"{
        "model":"Example-Q4", "backend":"CUDA", "promptTokS":351.2, "decodeTokS":46,
        "promptTokens":1350, "outputTokens":412, "contextUsed":2560, "contextMax":8192,
        "modelTtftSec":0.125, "model_bytes":4096, "gpu_layers":18, "total_layers":30,
        "sessions":1, "queued":0, "lastUpdated":31000
    }"#;
    let now = UNIX_EPOCH + Duration::from_secs(32);
    let sample = lad::parse(report, now).unwrap();
    assert_eq!(sample.status, "Connected");
    assert_eq!(sample.backend.as_deref(), Some("CUDA"));
    assert_eq!(sample.prompt_tps, Some(351.2));
    assert_eq!(sample.generation_tps, Some(46.));
    assert_eq!(sample.prompt_tokens, Some(1350));
    assert_eq!(sample.generated_tokens, Some(412));
    assert_eq!(sample.context_pct, Some(31.25));
    assert!(sample.context_derived);
    assert_eq!(sample.ttft_ms, Some(125.));
    assert_eq!(sample.model_bytes, Some(4096));
    assert_eq!(sample.gpu_layers, Some(18));
    assert_eq!(sample.total_layers, Some(30));
    assert_eq!(sample.sessions, Some(1));
    assert_eq!(sample.queued, Some(0));
    assert_eq!(
        lad::parse(report, now + Duration::from_secs(16)).unwrap_err(),
        "Stale"
    );
    assert_eq!(lad::parse(report, UNIX_EPOCH).unwrap_err(), "Stale");
}

#[test]
fn sidecar_rejects_unknown_keys_and_invalid_measurements() {
    let now = SystemTime::now();
    let input = br#"{"model":"/private/model.gguf","sessions":0,
        "context_used":20,"context_max":0,"gpu_layers":99,"total_layers":21,
        "generation_tps":-1,"modelTtftSec":1e308}"#;
    let sample = lad::parse(input, now).unwrap();
    assert_eq!(sample.model.as_deref(), Some("model.gguf"));
    assert_eq!(sample.sessions, Some(0));
    assert!(sample.gpu_layers.is_none() && sample.context_pct.is_none());
    assert!(sample.generation_tps.is_none() && sample.ttft_ms.is_none());
    assert!(lad::parse(br#"{"prompt":"example","sessions":1}"#, now).is_err());
    assert!(lad::parse(br#"{"sessions":2,"sessions":1}"#, now).is_err());
    assert_eq!(lad::parse(b"{}", now).unwrap().status, "No metrics");
}

#[test]
fn aggregate_memory_and_quantization_require_explicit_report_fields() {
    let input = br#"{"model":"Example-Q4","quantization":"Q4_K_M","model_ram_bytes":120,
        "model_vram_bytes":0,"kv_cache_pct":22.5,"sustained_prompt_tps":42,
        "sustained_generation_tps":14.25}"#;
    let sample = lad::parse(input, SystemTime::now()).unwrap();
    assert_eq!(sample.status, "Connected");
    assert_eq!(sample.quantization.as_deref(), Some("Q4_K_M"));
    assert_eq!(sample.model_ram_bytes, Some(120));
    assert_eq!(sample.model_vram_bytes, Some(0));
    assert_eq!(sample.model_bytes, None);
    assert_eq!(sample.kv_cache_pct, Some(22.5));
    assert!(!sample.kv_cache_derived);
    assert!(sample.context_pct.is_none());
    assert_eq!(sample.sustained_prompt_tps, Some(42.));
    assert_eq!(sample.sustained_generation_tps, Some(14.25));
    assert!(sample.prompt_tps.is_none() && sample.generation_tps.is_none());
    let invalid = br#"{"model":"Example-Q4","quantization":"/private/invalid",
        "kv_cache_pct":101,"sustained_prompt_tps":-1}"#;
    let sample = lad::parse(invalid, SystemTime::now()).unwrap();
    assert_eq!(sample.status, "Model only");
    assert!(sample.quantization.is_none() && sample.kv_cache_pct.is_none());
    assert!(sample.sustained_prompt_tps.is_none());
}

#[test]
fn sidecar_recovers_when_file_changes() {
    let dir = std::env::temp_dir().join(format!("vitals-Δ lad-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("report.json");
    let mut source = Collector::new(path.to_str().unwrap());
    assert_eq!(source.sample().status, "Offline");
    fs::write(&path, br#"{"generation_tps":23.6}"#).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(source.sample().generation_tps, Some(23.6));
    let link = dir.join("alias");
    symlink(&path, &link).unwrap();
    assert_eq!(lad::read(&link).unwrap_err(), "Invalid source");
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(UNIX_EPOCH).unwrap();
    assert_eq!(source.sample().status, "Stale");
    file.set_len(http::MAX_BODY as u64 + 1).unwrap();
    assert_eq!(source.sample().status, "Invalid source");
    file.set_len(0).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(source.sample().status, "Invalid source");
    fs::remove_dir_all(dir).unwrap();
}

const PROM: &str = "# HELP llamacpp:prompt_tokens_total Number of prompt tokens processed
llamacpp:prompt_tokens_total 2e3
llamacpp:tokens_predicted_total 140
llamacpp:prompt_tokens_seconds 234.75
llamacpp:predicted_tokens_seconds 46.2
llamacpp:requests_processing 2
llamacpp:requests_deferred 3
llamacpp:kv_cache_usage_ratio 0.54
llamacpp:n_tokens_max 123456
llamacpp:spec_decode_num_accepted_tokens_per_pos_total{position=\"2\"} 500
";

#[test]
fn averages_counts_and_cache_occupancy_are_distinct() {
    let (sample, _) = llama::metrics(PROM, None);
    assert_eq!(sample.status, "Connected");
    assert_eq!(sample.prompt_tps, Some(234.75));
    assert_eq!(sample.generation_tps, Some(46.2));
    assert!(!sample.derived_rates);
    assert_eq!(sample.prompt_tokens, Some(2000));
    assert_eq!(sample.generated_tokens, Some(140));
    assert_eq!(sample.sessions, Some(2));
    assert_eq!(sample.queued, Some(3));
    assert_eq!(sample.kv_cache_pct, Some(54.));
    assert!(sample.context_pct.is_none());
    assert!(sample.gpu_layers.is_none());
    assert!(sample.ttft_ms.is_none());
}

#[test]
fn rates_need_monotonic_runtime_durations_and_counts() {
    let counters = |n, seconds| {
        format!("llamacpp:prompt_tokens_total {n}\nllamacpp:prompt_seconds_total {seconds}\nllamacpp:tokens_predicted_total {n}\nllamacpp:tokens_predicted_seconds_total {seconds}\n")
    };
    let (a, prev) = llama::metrics(&counters(100, 8.), None);
    assert_eq!(a.sustained_prompt_tps, Some(12.5));
    assert_eq!(a.sustained_generation_tps, Some(12.5));
    assert!(llama::metrics(&counters(100, 0.), None)
        .0
        .sustained_generation_tps
        .is_none());
    assert!(a.prompt_tps.is_none());
    let (b, _) = llama::metrics(&counters(124, 8.5), Some(&prev));
    assert_eq!(b.prompt_tps, Some(48.));
    assert_eq!(b.generation_tps, Some(48.));
    assert!(b.derived_rates && b.prompt_derived && b.generation_derived);
    let mixed = counters(124, 8.5) + "llamacpp:prompt_tokens_seconds 72.5\n";
    let (c, _) = llama::metrics(&mixed, Some(&prev));
    assert!(c.derived_rates && !c.prompt_derived && c.generation_derived);
    assert_eq!(c.prompt_tps, Some(72.5));
    for bad in [counters(1, 10.), counters(124, 8.), counters(134, 7.)] {
        assert!(llama::metrics(&bad, Some(&prev)).0.generation_tps.is_none());
    }
}

const BASALT: &str = r#"# TYPE basalt_requests_running gauge
basalt_requests_running{model_name="Example"} 2
basalt_requests_waiting{model_name="Example"} 1
basalt_kv_cache_used_tokens{model_name="Example"} 8192
basalt_kv_cache_capacity_tokens{model_name="Example"} 32768
basalt_max_context_tokens{model_name="Example"} 8192
basalt_prompt_tokens_total{model_name="Example"} 3600
basalt_generation_tokens_total{model_name="Example"} 100
basalt_prompt_seconds_total{model_name="Example"} 4.5
basalt_decode_seconds_total{model_name="Example"} 2
basalt_prefill_tokens_per_second{model_name="Example"} 950.5
basalt_decode_tokens_per_second{model_name="Example"} 45.5
basalt_time_to_first_token_seconds_sum{model_name="Example"} 1.5
basalt_time_to_first_token_seconds_count{model_name="Example"} 6
basalt_time_to_first_token_seconds_bucket{model_name="Example",le="2"} 5
basalt_ram_experts_bytes{model_name="Example"} 4096
basalt_requests_finished_total{model_name="Example",finished_reason="excluded"} 10
"#;

#[test]
fn basalt_preserves_single_model_aggregate_provenance() {
    let (s, _) = llama::metrics(BASALT, None);
    assert_eq!(s.status, "Connected");
    assert_eq!(s.model.as_deref(), Some("Example"));
    assert_eq!(s.backend.as_deref(), Some("Basalt"));
    assert_eq!(s.sessions, Some(2));
    assert_eq!(s.queued, Some(1));
    assert_eq!(s.prompt_tokens, Some(3600));
    assert_eq!(s.generated_tokens, Some(100));
    assert_eq!(s.prompt_tps, Some(950.5));
    assert_eq!(s.generation_tps, Some(45.5));
    assert_eq!(s.sustained_prompt_tps, Some(800.));
    assert_eq!(s.sustained_generation_tps, Some(50.));
    assert!(!s.derived_rates);
    assert_eq!(s.kv_cache_pct, Some(25.));
    assert!(s.kv_cache_derived && s.context_pct.is_none());
    assert_eq!(s.mean_ttft_ms, Some(250.));
    assert!(s.ttft_ms.is_none());
    assert!(s.model_ram_bytes.is_none() && s.model_vram_bytes.is_none());
    assert!(!serde_json::to_string(&s).unwrap().contains("excluded"));
}

#[test]
fn basalt_rejects_conflicting_unsafe_and_ambiguous_series() {
    for data in [
        format!("{BASALT}{PROM}"),
        format!("{BASALT}{BASALT}"),
        BASALT.replacen("Example", "Other", 1),
        BASALT.replacen("Example", "Example\",tag=\"other", 1),
        BASALT.replace("Example", "bad\\nname"),
        BASALT.replace("{model_name=\"Example\"}", ""),
    ] {
        let (s, _) = llama::metrics(&data, None);
        assert_eq!(s.status, "Invalid response");
        assert!(s.model.is_none() && !s.has_metrics());
    }
    let invalid = BASALT
        .replace(" 8192", " 50000")
        .replace(" 6\n", " 0\n")
        .replace(" 950.5", " NaN")
        .replace(" 45.5", " -12");
    let (s, _) = llama::metrics(&invalid, None);
    assert!(s.kv_cache_pct.is_none() && !s.kv_cache_derived);
    assert!(s.mean_ttft_ms.is_none());
    assert!(s.prompt_tps.is_none() && s.generation_tps.is_none());
}

#[test]
fn basalt_counter_deltas_are_scoped_before_path_stripping() {
    let partial = r#"basalt_generation_tokens_total{model_name="a/Model"} 500
basalt_decode_seconds_total{model_name="a/Model"} 10"#;
    let (first, old) = llama::metrics(partial, None);
    assert_eq!(first.model.as_deref(), Some("Model"));
    let step = partial.replace(" 500", " 600").replace(" 10", " 12");
    let (same, _) = llama::metrics(&step, Some(&old));
    assert_eq!(same.generation_tps, Some(50.));
    assert!(same.generation_derived);
    let (other, _) = llama::metrics(&step.replace("a/", "b/"), Some(&old));
    assert!(other.generation_tps.is_none());
    let (reset, _) = llama::metrics(&step.replace(" 600", " 2"), Some(&old));
    assert!(reset.generation_tps.is_none());
}

#[test]
fn invalid_or_ambiguous_prometheus_series_are_unavailable() {
    let (sample, _) = llama::metrics(
        "llamacpp:requests_processing{tag=\"example\"} 6
llamacpp:prompt_tokens_total 1.3
llamacpp:requests_deferred -1
llamacpp:predicted_tokens_seconds NaN
llamacpp:prompt_tokens_seconds +Inf
llamacpp:kv_cache_usage_ratio 3",
        None,
    );
    assert_eq!(sample.status, "No metrics");
    let (s, _) = llama::metrics(&format!("{PROM}{PROM}"), None);
    assert_eq!(s.status, "Invalid response");
    assert!(s.generation_tps.is_none());
}

fn reply(body: &str) -> String {
    format!(
        "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn local_server(responses: Vec<(&'static str, String)>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let thread = thread::spawn(move || {
        for (path, response) in responses {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut request = BufReader::new(&socket);
            let mut lines = String::new();
            while !lines.ends_with("\r\n\r\n") {
                assert_ne!(request.read_line(&mut lines).unwrap(), 0);
            }
            let accept = if path == "/metrics" {
                "Accept: text/plain; version=0.0.4\r\n"
            } else {
                ""
            };
            assert_eq!(
                lines,
                format!(
                    "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n{accept}Connection: close\r\n\r\n"
                )
            );
            socket.write_all(response.as_bytes()).unwrap();
        }
    });
    (port, thread)
}

#[test]
#[ignore = "requires IPv4 loopback sockets"]
fn loopback_gets_only_aggregate_routes() {
    let models = reply(
        r#"{"data":[{"id":"/private/path/a.gguf","owned_by":"llamacpp","meta":{"size":4096,"quantization":"Q6_K"}}]}"#,
    )
    .replace(
        "Content-Length:",
        "Content-Type: application/json\r\nContent-Length:",
    );
    let metrics = reply(PROM).replace(
        "Content-Length:",
        "Content-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length:",
    );
    let (port, thread) = local_server(vec![
        ("/metrics", metrics),
        ("/v1/models", models.clone()),
        ("/v1/models", models),
    ]);
    let mut source = Collector::new(&format!("http://127.0.0.1:{port}/metrics"));
    let result = source.sample();
    assert_eq!(result.model.as_deref(), Some("a.gguf"));
    assert_eq!(result.weights_bytes, Some(4096));
    assert_eq!(result.quantization.as_deref(), Some("Q6_K"));
    assert_eq!(result.model_bytes, None);
    assert_eq!(result.generation_tps, Some(46.2));
    let sample = Collector::new(&format!("http://127.0.0.1:{port}/v1/models")).sample();
    assert_eq!(sample.status, "Model only");
    assert_eq!(sample.backend.as_deref(), Some("llama.cpp"));
    assert_eq!(sample.generation_tps, None);
    thread.join().unwrap();
    let lost = source.sample();
    assert_eq!(lost.status, "Offline");
    assert!(lost.sessions.is_none() && lost.model.is_none());
}

#[test]
#[ignore = "requires IPv4 loopback sockets"]
fn basalt_scrape_uses_only_the_self_describing_aggregate_route() {
    let (port, thread) = local_server(vec![
        ("/metrics", reply(BASALT)),
        ("/metrics", reply(BASALT)),
    ]);
    let mut source = Collector::new(&format!("http://127.0.0.1:{port}/metrics"));
    for _ in 0..2 {
        let sample = source.sample();
        assert_eq!(sample.model.as_deref(), Some("Example"));
        assert_eq!(sample.generation_tps, Some(45.5));
        assert!(sample.ttft_ms.is_none());
    }
    thread.join().unwrap();
}

#[test]
#[ignore = "requires IPv4 loopback sockets"]
fn rejects_json_metrics_redirects_overflows_and_truncations() {
    for bad in [
        "HTTP/1.0 200 OK\r\nContent-Type: application/json; charset=utf-8\r\n\r\nllamacpp:requests_processing 2",
        "HTTP/1.0 200 OK\r\ncontent-type: APPLICATION/PROBLEM+JSON\r\n\r\n{}",
        "HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\n\r\n  {\"requests\":[]}",
        "HTTP/1.0 200 OK\r\n\r\n\u{feff} \n[]",
        "HTTP/1.0 302 Found\r\nLocation: https://example.invalid\r\n\r\n",
        "HTTP/1.0 200 OK\r\nContent-Length: 100000\r\n\r\n",
        "HTTP/1.0 200 OK\r\nContent-Length: 200\r\n\r\nllamacpp:requests_processing 2",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
    ] {
        let (port, thread) = local_server(vec![("/metrics", bad.to_owned())]);
        let result = http::get(
            port,
            http::Route::Metrics,
            Instant::now() + Duration::from_secs(1),
        );
        assert!(result.is_err());
        thread.join().unwrap();
    }
}

#[test]
#[ignore = "requires IPv4 loopback sockets"]
fn hung_endpoint_cannot_hold_the_collector() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let start = Instant::now();
    let response = http::get(
        listener.local_addr().unwrap().port(),
        http::Route::Models,
        start + Duration::from_millis(20),
    );
    assert_eq!(response.unwrap_err(), "Timeout");
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn fast_sampling_leaves_headroom_and_preserves_normal_budgets() {
    for (ms, limit) in [(50, 25), (100, 50), (300, 160), (500, 160), (1000, 160)] {
        assert_eq!(llama::budget(ms), Duration::from_millis(limit));
        assert_eq!(Collector::new("").sample_at(ms).status, "Off");
    }
}

#[test]
#[ignore = "requires IPv4 loopback sockets"]
fn fast_catalog_errors_do_not_stop_metrics_or_delay_normal_polling() {
    let models = reply(r#"{"data":[{"id":"test"}]}"#);
    let (port, server) = local_server(vec![
        ("/metrics", reply(PROM)),
        ("/v1/models", "HTTP/1.0 503 Busy\r\n\r\n".to_owned()),
        ("/metrics", reply("llamacpp:requests_processing 7\n")),
        ("/metrics", reply(PROM)),
        ("/v1/models", models),
    ]);
    let mut source = Collector::new(&format!("http://127.0.0.1:{port}/metrics"));
    assert_eq!(source.sample_at(50).sessions, Some(2));
    let next = source.sample_at(100);
    assert_eq!(next.sessions, Some(7));
    assert!(next.model.is_none() && next.generation_tps.is_none());
    assert_eq!(source.sample_at(300).model.as_deref(), Some("test"));
    server.join().unwrap();
}

#[test]
#[ignore = "requires IPv4 loopback sockets"]
fn fast_stalled_source_uses_one_connection_during_cooldown() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut source = Collector::new(&format!("http://127.0.0.1:{port}/v1/models"));
    let start = Instant::now();
    for _ in 0..10 {
        let result = source.sample_at(50);
        assert_eq!(result.status, "Timeout");
        assert!(result.model.is_none() && result.sessions.is_none());
    }
    assert!(start.elapsed() < Duration::from_millis(200));
    listener.set_nonblocking(true).unwrap();
    drop(listener.accept().unwrap());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
