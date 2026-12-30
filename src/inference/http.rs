//! Two fixed loopback GETs. No proxy, DNS, redirects, compression or credentials.
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEADERS: usize = 8 * 1024;
pub(super) const MAX_BODY: usize = 64 * 1024;

pub(super) enum Route {
    Metrics,
    Models,
}

fn remaining(end: Instant) -> Result<Duration, &'static str> {
    end.checked_duration_since(Instant::now())
        .filter(|value| !value.is_zero())
        .ok_or("Timeout")
}

pub(super) fn get(port: u16, route: Route, end: Instant) -> Result<Vec<u8>, &'static str> {
    // Some engines serve recent requests as JSON unless the client explicitly
    // selects aggregate Prometheus text. Never deserialize that representation.
    let (path, accept) = match route {
        Route::Metrics => ("/metrics", "Accept: text/plain; version=0.0.4\r\n"),
        Route::Models => ("/v1/models", ""),
    };
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n{accept}Connection: close\r\n\r\n"
    );
    let mut socket =
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), remaining(end)?)
            .map_err(|_| "Offline")?;
    socket
        .set_write_timeout(Some(remaining(end)?))
        .map_err(|_| "Offline")?;
    socket
        .write_all(request.as_bytes())
        .map_err(|_| "Offline")?;

    let mut bytes = Vec::with_capacity(4096);
    let mut chunk = [0; 4096];
    let mut body_start = None;
    let mut declared = None;
    loop {
        socket
            .set_read_timeout(Some(remaining(end)?))
            .map_err(|_| "Offline")?;
        let count = socket.read(&mut chunk).map_err(|_| "Timeout")?;
        bytes.extend_from_slice(&chunk[..count]);
        if body_start.is_none() {
            let mut headers = [httparse::EMPTY_HEADER; 48];
            let mut reply = httparse::Response::new(&mut headers);
            let parsed = reply.parse(&bytes).map_err(|_| "Invalid response")?;
            let httparse::Status::Complete(start) = parsed else {
                if count == 0 || bytes.len() >= MAX_HEADERS {
                    return Err("Invalid response");
                }
                continue;
            };
            if start > MAX_HEADERS {
                return Err("Invalid response");
            }
            match reply.code {
                Some(200) => (),
                Some(401 | 403) => return Err("Auth required"),
                Some(404 | 405 | 501) => return Err("No metrics"),
                _ => return Err("Unavailable"),
            }
            for header in reply.headers.iter() {
                if matches!(route, Route::Metrics)
                    && header.name.eq_ignore_ascii_case("Content-Type")
                {
                    let mime = header
                        .value
                        .split(|&byte| byte == b';')
                        .next()
                        .unwrap_or_default()
                        .trim_ascii();
                    if !mime.eq_ignore_ascii_case(b"text/plain")
                        && !mime.eq_ignore_ascii_case(b"application/openmetrics-text")
                    {
                        return Err("Invalid response");
                    }
                }
                if header.name.eq_ignore_ascii_case("Content-Length") {
                    if declared.is_some() {
                        return Err("Invalid response");
                    }
                    declared = Some(
                        std::str::from_utf8(header.value)
                            .ok()
                            .and_then(|v| v.parse::<usize>().ok())
                            .filter(|v| *v <= MAX_BODY)
                            .ok_or("Invalid response")?,
                    );
                } else if header.name.eq_ignore_ascii_case("Transfer-Encoding")
                    || header.name.eq_ignore_ascii_case("Content-Encoding")
                {
                    return Err("Invalid response");
                }
            }
            body_start = Some(start);
        }
        if let Some(start) = body_start {
            let body = &bytes[start..];
            if body.len() > declared.unwrap_or(MAX_BODY) {
                return Err("Invalid response");
            }
            if declared == Some(body.len()) || (count == 0 && declared.is_none()) {
                // Also reject untyped or mislabelled JSON objects and arrays.
                if matches!(route, Route::Metrics)
                    && matches!(
                        body.strip_prefix(b"\xef\xbb\xbf")
                            .unwrap_or(body)
                            .trim_ascii_start()
                            .first(),
                        Some(b'{' | b'[')
                    )
                {
                    return Err("Invalid response");
                }
                return Ok(body.to_vec());
            }
            if count == 0 {
                return Err("Invalid response");
            }
        }
    }
}
