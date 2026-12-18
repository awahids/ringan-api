//! Loading collections from a link: GitHub repo/folder/file, Gist, or any raw URL.

use super::jsutil::*;
use super::{files_to_collections, parse_text, SourceFile};
use crate::util::{encode_uri_component, now_iso};
use regex::Regex;
use reqwest::blocking::Client;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

fn client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("RinganAPI")
        .build()
        .map_err(|e| e.to_string())
}

fn net_err(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "The operation was aborted due to timeout".into()
    } else {
        "fetch failed".into()
    }
}

pub fn fetch_text(c: &Client, url: &str) -> Result<String, String> {
    static GH: OnceLock<Regex> = OnceLock::new();
    let gh = GH.get_or_init(|| Regex::new(r"(^|\.)github(usercontent)?\.com$").unwrap());
    let mut req = c.get(url).header("Accept", "application/json, text/plain, */*");
    if let Ok(tok) = std::env::var("GITHUB_TOKEN") {
        let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
        if !tok.is_empty() && gh.is_match(&host) {
            req = req.header("Authorization", format!("Bearer {}", tok));
        }
    }
    let res = req.send().map_err(net_err)?;
    let status = res.status().as_u16();
    if !res.status().is_success() {
        let mut msg = format!("Gagal mengambil {} (HTTP {})", url, status);
        if status == 404 {
            msg.push_str(". Pastikan link benar dan repository bersifat publik (atau set env GITHUB_TOKEN).");
        }
        if status == 403 || status == 429 {
            msg.push_str(". Kemungkinan rate limit GitHub; coba lagi nanti atau set env GITHUB_TOKEN.");
        }
        return Err(msg);
    }
    let len: f64 = res
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .map(str_to_number)
        .unwrap_or(0.0);
    if len > 30.0 * 1024.0 * 1024.0 {
        return Err("File terlalu besar (> 30 MB)".into());
    }
    let bytes = res.bytes().map_err(net_err)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

fn fetch_json(c: &Client, url: &str) -> Result<Value, String> {
    json_parse(&fetch_text(c, url)?)
}

fn map_limit(c: &Client, paths: &[String], raw: &(dyn Fn(&str) -> String + Sync), limit: usize) -> Result<Vec<SourceFile>, String> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<String, String>>>> = Mutex::new((0..paths.len()).map(|_| None).collect());
    let workers = limit.min(paths.len());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let idx = next.fetch_add(1, Ordering::SeqCst);
                if idx >= paths.len() {
                    break;
                }
                let r = fetch_text(c, &raw(&paths[idx]));
                let failed = r.is_err();
                results.lock().unwrap()[idx] = Some(r);
                if failed {
                    next.store(paths.len(), Ordering::SeqCst);
                }
            });
        }
    });
    let results = results.into_inner().unwrap();
    if let Some(Some(Err(e))) = results.iter().find(|r| matches!(r, Some(Err(_)))) {
        return Err(e.clone());
    }
    Ok(paths
        .iter()
        .zip(results)
        .map(|(p, r)| SourceFile { path: p.clone(), content: r.and_then(Result::ok).unwrap_or_default() })
        .collect())
}

fn ignored(p: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(^|/)(node_modules|\.git)/").unwrap()).is_match(p)
}

fn from_github(c: &Client, u: &url::Url) -> Result<Vec<Value>, String> {
    let seg: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    if seg.len() < 2 {
        return Err("Link GitHub harus berbentuk github.com/<owner>/<repo>[/tree/<branch>/<folder>]".into());
    }
    let owner = seg[0];
    let repo = seg[1].strip_suffix(".git").unwrap_or(seg[1]);
    let mut branch: Option<String> = None;
    let mut sub = String::new();
    let kind = seg.get(2).copied();
    if kind == Some("tree") || kind == Some("blob") {
        branch = seg.get(3).map(|s| s.to_string());
        sub = decode_uri_component(&seg[4.min(seg.len())..].join("/")).ok_or("URI malformed")?;
    }
    let branch = match branch.filter(|b| !b.is_empty()) {
        Some(b) => b,
        None => {
            let info = fetch_json(c, &format!("https://api.github.com/repos/{}/{}", owner, repo))?;
            js_string(get(Some(&info), "default_branch"))
        }
    };
    let raw = |p: &str| {
        format!(
            "https://raw.githubusercontent.com/{}/{}/{}/{}",
            owner,
            repo,
            branch,
            p.split('/').map(encode_uri_component).collect::<Vec<_>>().join("/")
        )
    };
    if kind == Some("blob") {
        let text = fetch_text(c, &raw(&sub))?;
        return if sub.ends_with(".bru") {
            files_to_collections(&[SourceFile { path: sub.clone(), content: text }])
        } else {
            parse_text(&text)
        };
    }
    let tree = fetch_json(
        c,
        &format!("https://api.github.com/repos/{}/{}/git/trees/{}?recursive=1", owner, repo, encode_uri_component(&branch)),
    )?;
    let in_sub = |p: &str| sub.is_empty() || p == sub || p.starts_with(&format!("{}/", sub));
    let blobs: Vec<String> = arr(get(Some(&tree), "tree"))
        .iter()
        .filter(|x| is_str(x.get("type"), "blob"))
        .map(|x| js_string(x.get("path")))
        .filter(|p| in_sub(p) && !ignored(p))
        .collect();
    static BJ: OnceLock<Regex> = OnceLock::new();
    let bj = BJ.get_or_init(|| Regex::new(r"(^|/)bruno\.json$").unwrap());
    let bru: Vec<String> = blobs.iter().filter(|p| p.ends_with(".bru") || bj.is_match(p)).cloned().collect();
    if !bru.is_empty() {
        if bru.len() > 2000 {
            return Err(format!("Terlalu banyak file ({}). Arahkan link ke folder koleksi yang lebih spesifik.", bru.len()));
        }
        let files = map_limit(c, &bru, &raw, 8)?;
        return files_to_collections(&files);
    }
    static PM: OnceLock<Regex> = OnceLock::new();
    static OA: OnceLock<Regex> = OnceLock::new();
    let pm = PM.get_or_init(|| Regex::new(r"(?i)\.postman_collection\.json$").unwrap());
    let oa = OA.get_or_init(|| Regex::new(r"(?i)(^|/)(openapi|swagger)\.(json|ya?ml)$").unwrap());
    let json_files: Vec<&String> = blobs.iter().filter(|p| pm.is_match(p) || oa.is_match(p)).collect();
    if json_files.is_empty() {
        return Err("Tidak ditemukan koleksi Bruno (.bru), *.postman_collection.json, atau openapi.json/.yaml di link tersebut.".into());
    }
    let mut out = vec![];
    for p in json_files.into_iter().take(20) {
        out.extend(parse_text(&fetch_text(c, &raw(p))?)?);
    }
    Ok(out)
}

fn from_gist(c: &Client, u: &url::Url) -> Result<Vec<Value>, String> {
    let id = u.path().split('/').filter(|s| !s.is_empty()).last().unwrap_or("undefined").to_string();
    let gist = fetch_json(c, &format!("https://api.github.com/gists/{}", id))?;
    let gf = get(Some(&gist), "files");
    let list: Vec<&Value> = match gf {
        Some(Value::Object(m)) => m.values().collect(),
        Some(Value::Array(a)) => a.iter().collect(),
        _ => vec![],
    };
    let mut files = vec![];
    for f in list {
        let fo = Some(f);
        let content = if truthy(get(fo, "truncated")) {
            fetch_text(c, &js_string(get(fo, "raw_url")))?
        } else {
            let v = get(fo, "content");
            if nullish(v) {
                String::new()
            } else {
                js_string(v)
            }
        };
        let path = if truthy(get(fo, "filename")) { js_string(get(fo, "filename")) } else { String::new() };
        files.push(SourceFile { path, content });
    }
    files_to_collections(&files)
}

pub fn from_url(url: &str) -> Result<Vec<Value>, String> {
    let u = url::Url::parse(url).map_err(|_| "Link tidak valid".to_string())?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return Err("Link harus http:// atau https://".into());
    }
    let c = client()?;
    let host = u.host_str().unwrap_or("");
    let mut cols = if host == "github.com" {
        from_github(&c, &u)?
    } else if host == "gist.github.com" {
        from_gist(&c, &u)?
    } else {
        let text = fetch_text(&c, url)?;
        if u.path().ends_with(".bru") {
            let name = u.path().rsplit('/').next().unwrap_or("").to_string();
            files_to_collections(&[SourceFile { path: name, content: text }])?
        } else {
            parse_text(&text)?
        }
    };
    for c in cols.iter_mut() {
        if let Some(m) = c.as_object_mut() {
            m.insert("source".into(), json!({ "type": "url", "url": url, "importedAt": now_iso() }));
        }
    }
    Ok(cols)
}
