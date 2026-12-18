//! Port of lib/http.js: sends one wire request and returns the same response object the app uses
//! ({ status, statusText, headers, headerList, contentType, bodyText, bodyBase64, size, timeMs, ttfbMs, url, redirects, sent }).

use crate::util::str_of;
use base64::Engine as _;
use serde_json::{json, Map, Value};
use std::io::Read;
use std::time::{Duration, Instant};

const MAX_RESPONSE: usize = 50 * 1024 * 1024;
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Resolves names with the system resolver, IPv4 addresses first: "localhost" then reaches servers
/// that only listen on 127.0.0.1 immediately instead of after the IPv6 attempt times out.
struct Ipv4First;
impl reqwest::dns::Resolve for Ipv4First {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            use std::net::ToSocketAddrs;
            let mut addrs: Vec<std::net::SocketAddr> = (host.as_str(), 0)
                .to_socket_addrs()
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?
                .collect();
            addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
            let it: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(it)
        })
    }
}

/// One pooled client per TLS mode, reused across requests (keep-alive like Node's agent).
fn client(insecure: bool) -> Result<reqwest::blocking::Client, String> {
    use std::sync::{Mutex, OnceLock};
    static CLIENTS: OnceLock<Mutex<[Option<reqwest::blocking::Client>; 2]>> = OnceLock::new();
    let lock = CLIENTS.get_or_init(|| Mutex::new([None, None]));
    let mut g = lock.lock().map_err(|e| e.to_string())?;
    let slot = &mut g[insecure as usize];
    if let Some(c) = slot {
        return Ok(c.clone());
    }
    let c = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .danger_accept_invalid_certs(insecure)
        .dns_resolver(std::sync::Arc::new(Ipv4First))
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;
    *slot = Some(c.clone());
    Ok(c)
}

struct Built {
    buf: Option<Vec<u8>>,
    content_type: Option<String>,
}

fn build_body(body: &Value) -> Built {
    let none = Built { buf: None, content_type: None };
    match str_of(body, "type") {
        "text" => Built { buf: Some(crate::util::js_str(body.get("text").unwrap_or(&Value::Null)).into_bytes()), content_type: None },
        "base64" => Built { buf: Some(base64::engine::general_purpose::STANDARD.decode(str_of(body, "base64")).unwrap_or_default()), content_type: None },
        "multipart" => {
            let boundary = format!("----RinganBoundary{}", hex::encode(rand::random::<[u8; 12]>()));
            let q = |s: &str| s.replace('"', "%22").replace("\r\n", " ").replace('\n', " ");
            let mut out: Vec<u8> = vec![];
            for p in crate::util::arr_of(body, "parts") {
                let name = q(str_of(p, "name"));
                if p.get("file").and_then(Value::as_bool).unwrap_or(false) {
                    let fname = str_of(p, "fileName");
                    let ct = str_of(p, "contentType");
                    out.extend(format!(
                        "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                        q(if fname.is_empty() { "file" } else { fname }),
                        if ct.is_empty() { "application/octet-stream" } else { ct }
                    ).as_bytes());
                    out.extend(base64::engine::general_purpose::STANDARD.decode(str_of(p, "base64")).unwrap_or_default());
                    out.extend(b"\r\n");
                } else {
                    let v = crate::util::js_str(p.get("value").unwrap_or(&Value::Null));
                    out.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{v}\r\n").as_bytes());
                }
            }
            out.extend(format!("--{boundary}--\r\n").as_bytes());
            Built { buf: Some(out), content_type: Some(format!("multipart/form-data; boundary={boundary}")) }
        }
        _ => none,
    }
}

fn decompress(buf: &[u8], enc: &str) -> Vec<u8> {
    let enc = enc.trim().to_lowercase();
    let mut out = vec![];
    let ok = match enc.as_str() {
        "gzip" | "x-gzip" => flate2::read::MultiGzDecoder::new(buf).read_to_end(&mut out).is_ok(),
        "br" => brotli::Decompressor::new(buf, 4096).read_to_end(&mut out).is_ok(),
        "deflate" => {
            flate2::read::ZlibDecoder::new(buf).read_to_end(&mut out).is_ok() || {
                out.clear();
                flate2::read::DeflateDecoder::new(buf).read_to_end(&mut out).is_ok()
            }
        }
        _ => false,
    };
    if ok { out } else { buf.to_vec() }
}

fn is_textual(ct: &str, buf: &[u8]) -> bool {
    let ct = ct.to_lowercase();
    if ["json", "text", "xml", "javascript", "x-www-form-urlencoded", "html", "csv", "yaml", "graphql"].iter().any(|x| ct.contains(x)) {
        return true;
    }
    if ["image/", "audio/", "video/", "font/"].iter().any(|x| ct.starts_with(x)) || ["octet-stream", "pdf", "zip", "protobuf"].iter().any(|x| ct.contains(x)) {
        return false;
    }
    !buf[..buf.len().min(2048)].contains(&0)
}

/// Turns a transport error into the same Indonesian messages as the Node version.
fn friendly_error(e: &reqwest::Error, u: &url::Url, timeout_ms: u64) -> String {
    let host = match u.port() { Some(p) => format!("{}:{}", u.host_str().unwrap_or(""), p), None => u.host_str().unwrap_or("").to_string() };
    if e.is_timeout() {
        return format!("Timeout setelah {timeout_ms} ms");
    }
    let mut chain = String::new();
    let mut src: Option<&dyn std::error::Error> = Some(e);
    while let Some(s) = src {
        chain.push_str(&s.to_string().to_lowercase());
        chain.push(' ');
        if let Some(io) = s.downcast_ref::<std::io::Error>() {
            match io.kind() {
                std::io::ErrorKind::ConnectionRefused => return format!("Koneksi ditolak oleh {host}. Server tidak berjalan atau port salah."),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted => return format!("Koneksi diputus oleh {host}."),
                std::io::ErrorKind::TimedOut => return format!("Koneksi ke {host} timeout."),
                _ => {}
            }
        }
        src = s.source();
    }
    if chain.contains("dns error") || chain.contains("no such host") || chain.contains("failed to lookup") {
        return format!("Host {} tidak ditemukan (DNS).", u.host_str().unwrap_or(""));
    }
    if chain.contains("connection refused") || chain.contains("actively refused") || chain.contains("10061") {
        return format!("Koneksi ditolak oleh {host}. Server tidak berjalan atau port salah.");
    }
    if chain.contains("expired") && chain.contains("cert") {
        return "Sertifikat TLS server sudah kedaluwarsa.".into();
    }
    if chain.contains("self-signed") || chain.contains("self signed") || chain.contains("unknownissuer") || chain.contains("unknown issuer") {
        return "Sertifikat TLS self-signed. Matikan \"Verifikasi TLS\" di Pengaturan jika ini server lokal/testing.".into();
    }
    if chain.contains("certificate") {
        return "Sertifikat TLS tidak bisa diverifikasi. Matikan \"Verifikasi TLS\" di Pengaturan jika ini server testing.".into();
    }
    if chain.contains("connection closed") || chain.contains("reset") {
        return format!("Koneksi diputus oleh {host}.");
    }
    // The innermost message is usually the useful one.
    let mut last = e.to_string();
    let mut s: Option<&dyn std::error::Error> = std::error::Error::source(e);
    while let Some(x) = s { last = x.to_string(); s = x.source(); }
    last
}

/// `sendHttp(o)`: o = { method, url, headers: [[k, v]], body, timeoutMs, insecure, followRedirects }.
/// Errors come back as `{ error }` like the CLI's catch in bin/ringan.js.
pub fn send(o: &Value) -> Value {
    match send_inner(o) {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

fn send_inner(o: &Value) -> Result<Value, String> {
    let mut url = str_of(o, "url").to_string();
    let mut method = { let m = str_of(o, "method").to_uppercase(); if m.is_empty() { "GET".to_string() } else { m } };
    let mut headers: Vec<(String, String)> = crate::util::arr_of(o, "headers")
        .iter()
        .filter_map(|p| p.as_array().map(|a| (crate::util::js_str(a.first().unwrap_or(&Value::Null)), crate::util::js_str(a.get(1).unwrap_or(&Value::Null)))))
        .collect();
    let built = build_body(o.get("body").unwrap_or(&Value::Null));
    let mut body_buf = built.buf;
    if let Some(ct) = built.content_type {
        headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
        headers.push(("Content-Type".into(), ct));
    }
    let timeout_ms = o.get("timeoutMs").and_then(Value::as_f64).filter(|x| *x > 0.0).unwrap_or(30000.0).clamp(1000.0, 600000.0) as u64;
    let insecure = o.get("insecure").and_then(Value::as_bool).unwrap_or(false);
    let follow = o.get("followRedirects") != Some(&Value::Bool(false));
    let cl = client(insecure)?;
    let t0 = Instant::now();
    let mut redirects = vec![];
    let mut i = 0;
    loop {
        let u = url::Url::parse(&url).map_err(|_| format!("URL tidak valid: {url}"))?;
        if u.scheme() != "http" && u.scheme() != "https" {
            return Err("Hanya URL http:// dan https:// yang didukung".into());
        }
        // Same header merging as Node: repeated names become one header (cookies joined with "; ").
        let mut merged: Vec<(String, String)> = vec![];
        for (k, v) in &headers {
            if k.is_empty() { continue; }
            if let Some(ex) = merged.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(k)) {
                ex.1 = if k.eq_ignore_ascii_case("cookie") { format!("{}; {}", ex.1, v) } else { format!("{}, {}", ex.1, v) };
            } else {
                merged.push((k.clone(), v.clone()));
            }
        }
        let has = |n: &str, m: &Vec<(String, String)>| m.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
        if !has("user-agent", &merged) { merged.push(("User-Agent".into(), format!("RinganAPI/{VERSION}"))); }
        if !has("accept", &merged) { merged.push(("Accept".into(), "*/*".into())); }
        // Same messages as Node for what its http module refuses before connecting.
        if let Some((k, _)) = merged.iter().find(|(k, _)| reqwest::header::HeaderName::from_bytes(k.as_bytes()).is_err()) {
            return Err(format!("Header name must be a valid HTTP token [\"{k}\"]"));
        }
        if let Some(h) = u.host_str() {
            let ok = h.starts_with('[') || h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_');
            if !ok {
                return Err(format!("Host {h} tidak ditemukan (DNS)."));
            }
        }
        let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| format!("Method tidak valid: {method}"))?;
        let mut rb = cl.request(m, u.clone()).timeout(Duration::from_millis(timeout_ms));
        for (k, v) in &merged {
            rb = rb.header(k.as_str(), v.as_str());
        }
        if let Some(b) = &body_buf {
            rb = rb.body(b.clone());
        }
        let ts = Instant::now();
        let resp = rb.send().map_err(|e| friendly_error(&e, &u, timeout_ms))?;
        let ttfb = ts.elapsed().as_secs_f64() * 1000.0;
        let status = resp.status().as_u16();
        let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
        let mut header_list: Vec<(String, String)> = vec![];
        for (k, v) in resp.headers() {
            header_list.push((k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()));
        }
        let get = |n: &str| header_list.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
        if follow && [301, 302, 303, 307, 308].contains(&status) && i < 10 {
            if let Some(loc) = get("location") {
                redirects.push(json!({ "status": status, "url": url }));
                let next = u.join(&loc).map_err(|_| format!("URL tidak valid: {loc}"))?;
                if status == 303 || ((status == 301 || status == 302) && method != "GET" && method != "HEAD") {
                    method = "GET".into();
                    body_buf = None;
                    headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type") && !k.eq_ignore_ascii_case("content-length"));
                }
                if next.host_str() != u.host_str() || next.port_or_known_default() != u.port_or_known_default() {
                    headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization") && !k.eq_ignore_ascii_case("cookie"));
                }
                url = next.to_string();
                i += 1;
                continue;
            }
        }
        let mut raw = vec![];
        let mut reader = resp.take(MAX_RESPONSE as u64 + 1);
        reader.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        if raw.len() > MAX_RESPONSE {
            return Err("Response terlalu besar (> 50 MB)".into());
        }
        let decoded = decompress(&raw, &get("content-encoding").unwrap_or_default());
        let ct = get("content-type").unwrap_or_default();
        let text = is_textual(&ct, &decoded);
        // Node's res.headers: lower-case names, set-cookie as an array, other repeats joined with ", ".
        let mut hobj = Map::new();
        for (k, v) in &header_list {
            let k = k.to_lowercase();
            if k == "set-cookie" {
                let e = hobj.entry(k).or_insert_with(|| Value::Array(vec![]));
                if let Some(a) = e.as_array_mut() { a.push(Value::String(v.clone())); }
            } else if let Some(Value::String(prev)) = hobj.get_mut(&k) {
                *prev = format!("{prev}, {v}");
            } else {
                hobj.insert(k, Value::String(v.clone()));
            }
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        let round = |x: f64| (x * 10.0).round() / 10.0;
        return Ok(json!({
            "status": status,
            "statusText": status_text,
            "headers": hobj,
            "headerList": header_list.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "contentType": ct,
            "bodyText": if text { Value::String(String::from_utf8_lossy(&decoded).into_owned()) } else { Value::Null },
            "bodyBase64": if !text && decoded.len() <= 15 * 1024 * 1024 { Value::String(b64.encode(&decoded)) } else { Value::Null },
            "size": raw.len(),
            "timeMs": round(t0.elapsed().as_secs_f64() * 1000.0),
            "ttfbMs": round(ttfb),
            "url": url,
            "redirects": redirects,
            "sent": { "method": method, "url": url, "headers": merged.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>() },
        }));
    }
}
