//! cURL command import (lib/importers.js `tokenizeShell` / `fromCurl`).

use super::common::*;
use super::jsutil::*;
use crate::util::encode_uri_component;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;

pub fn tokenize_shell(input: &str) -> Vec<String> {
    static CARET_NL: OnceLock<Regex> = OnceLock::new();
    static CARET: OnceLock<Regex> = OnceLock::new();
    static BS_NL: OnceLock<Regex> = OnceLock::new();
    static BT_NL: OnceLock<Regex> = OnceLock::new();
    let mut s = input.to_string();
    if s.contains("^\"") {
        s = re(r"\^\r?\n", &CARET_NL).replace_all(&s, " ").into_owned();
        s = re(r"\^([^\n\r\u{2028}\u{2029}])", &CARET).replace_all(&s, "$1").into_owned();
    }
    s = re(r"\\\r?\n", &BS_NL).replace_all(&s, " ").into_owned();
    s = re(r"`\r?\n", &BT_NL).replace_all(&s, " ").into_owned();
    let c: Vec<char> = s.chars().collect();
    let n = c.len();
    let mut out = vec![];
    let mut cur = String::new();
    let mut in_tok = false;
    let mut i = 0;
    while i < n {
        let ch = c[i];
        if ch == '$' && i + 1 < n && c[i + 1] == '\'' {
            in_tok = true;
            i += 2;
            while i < n && c[i] != '\'' {
                if c[i] == '\\' && i + 1 < n {
                    let e = c[i + 1];
                    cur.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                    i += 2;
                } else {
                    cur.push(c[i]);
                    i += 1;
                }
            }
            i += 1;
            continue;
        }
        if ch == '\'' {
            in_tok = true;
            let j = (i + 1..n).find(|k| c[*k] == '\'');
            let end = j.unwrap_or(n);
            cur.extend(&c[(i + 1).min(n)..end]);
            i = match j {
                Some(j) => j + 1,
                None => n,
            };
            continue;
        }
        if ch == '"' {
            in_tok = true;
            i += 1;
            while i < n && c[i] != '"' {
                if c[i] == '\\' && i + 1 < n && "\"\\$`".contains(c[i + 1]) {
                    cur.push(c[i + 1]);
                    i += 2;
                } else {
                    cur.push(c[i]);
                    i += 1;
                }
            }
            i += 1;
            continue;
        }
        if is_js_ws(ch) {
            if in_tok {
                out.push(std::mem::take(&mut cur));
                in_tok = false;
            }
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < n {
            cur.push(c[i + 1]);
            in_tok = true;
            i += 2;
            continue;
        }
        cur.push(ch);
        in_tok = true;
        i += 1;
    }
    if in_tok {
        out.push(cur);
    }
    out
}

const VALUE_FLAGS: [&str; 18] = [
    "-o", "--output", "-m", "--max-time", "--connect-timeout", "-w", "--write-out", "-x", "--proxy", "--retry", "-c",
    "--cookie-jar", "--cert", "--key", "--cacert", "-E", "--resolve", "--limit-rate",
];

fn is_ct(row: &Value) -> bool {
    row["key"].as_str().map(|k| k.eq_ignore_ascii_case("content-type")).unwrap_or(false)
}

pub fn from_curl(text: &str) -> Result<Value, String> {
    static CURL: OnceLock<Regex> = OnceLock::new();
    static EQ: OnceLock<Regex> = OnceLock::new();
    static ATT: OnceLock<Regex> = OnceLock::new();
    static SCHEME: OnceLock<Regex> = OnceLock::new();
    static JSONISH: OnceLock<Regex> = OnceLock::new();
    static FORMISH: OnceLock<Regex> = OnceLock::new();
    let t = tokenize_shell(js_trim(text));
    if t.is_empty() || !re(r"(?i)^curl(\.exe)?$", &CURL).is_match(&t[0]) {
        return Err("Bukan perintah cURL".into());
    }
    let mut method: Option<String> = None;
    let mut url = String::new();
    let mut user: Option<String> = None;
    let mut get_mode = false;
    let mut headers: Vec<Value> = vec![];
    let mut data: Vec<String> = vec![];
    let mut form: Vec<Value> = vec![];
    let eq_re = re(r"^(--[A-Za-z0-9_-]+)=((?s).*)$", &EQ);
    let att_re = re(r"^(-[XHdbuAeF])((?s).+)$", &ATT);
    let mut i = 1;
    while i < t.len() {
        let mut a = t[i].clone();
        let mut pending: Option<String> = None;
        if let Some(m) = eq_re.captures(&a.clone()) {
            a = m[1].to_string();
            pending = Some(m[2].to_string());
        }
        if let Some(m) = att_re.captures(&a.clone()) {
            a = m[1].to_string();
            pending = Some(m[2].to_string());
        }
        let mut next = |i: &mut usize| -> String {
            if let Some(p) = pending.take() {
                return p;
            }
            *i += 1;
            t.get(*i).cloned().unwrap_or_default()
        };
        match a.as_str() {
            "-X" | "--request" => method = Some(next(&mut i).to_uppercase()),
            "-H" | "--header" => {
                let hd = next(&mut i);
                if let Some(ix) = hd.find(':').filter(|ix| *ix > 0) {
                    headers.push(kv_s(js_trim(&hd[..ix]), js_trim(&hd[ix + 1..]), true));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => data.push(next(&mut i)),
            "--json" => {
                data.push(next(&mut i));
                if !headers.iter().any(is_ct) {
                    headers.push(kv_s("Content-Type", "application/json", true));
                }
            }
            "--data-urlencode" => {
                let d = next(&mut i);
                data.push(match d.find('=') {
                    Some(ix) => format!("{}{}", &d[..ix + 1], encode_uri_component(&d[ix + 1..])),
                    None => encode_uri_component(&d),
                });
            }
            "-F" | "--form" | "--form-string" => {
                let f = next(&mut i);
                let (k, v) = match f.find('=') {
                    Some(ix) => (f[..ix].to_string(), f[ix + 1..].to_string()),
                    None => (f.clone(), String::new()),
                };
                if v.starts_with('@') && a != "--form-string" {
                    let first = v[1..].split(';').next().unwrap_or("");
                    let name = first.rsplit(['\\', '/']).next().unwrap_or("");
                    form.push(extend(kv_s(&k, "", true), vec![("type", json!("file")), ("fileName", json!(name))]));
                } else {
                    form.push(extend(kv_s(&k, &v, true), vec![("type", json!("text"))]));
                }
            }
            "-u" | "--user" => user = Some(next(&mut i)),
            "-A" | "--user-agent" => headers.push(kv_s("User-Agent", &next(&mut i), true)),
            "-b" | "--cookie" => headers.push(kv_s("Cookie", &next(&mut i), true)),
            "-e" | "--referer" => headers.push(kv_s("Referer", &next(&mut i), true)),
            "-G" | "--get" => get_mode = true,
            "-I" | "--head" => method = Some("HEAD".into()),
            "--url" => url = next(&mut i),
            _ => {
                if VALUE_FLAGS.contains(&a.as_str()) {
                    next(&mut i);
                } else if !a.starts_with('-') && url.is_empty() {
                    url = a.clone();
                }
            }
        }
        i += 1;
    }
    if url.is_empty() {
        return Err("URL tidak ditemukan di perintah cURL".into());
    }
    if get_mode && !data.is_empty() {
        url = format!("{}{}{}", url, if url.contains('?') { "&" } else { "?" }, data.join("&"));
        data.clear();
    }
    if !re(r"(?i)^[a-z][a-z0-9+.-]*://", &SCHEME).is_match(&url) && !url.starts_with("{{") {
        url = format!("http://{}", url);
    }
    let ct_pos = headers.iter().position(is_ct);
    let ct = ct_pos.map(|p| headers[p]["value"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    let ct_l = ct.to_lowercase();
    let mut body = json!({ "mode": "none", "content": "", "form": [] });
    if !form.is_empty() {
        body = json!({ "mode": "multipart", "content": "", "form": form.clone() });
        if let Some(p) = ct_pos {
            headers.remove(p);
        }
    } else if !data.is_empty() {
        let d = data.join("&");
        if ct_l.contains("json") || re(r"^\s*[\[{]", &JSONISH).is_match(&d) {
            let pretty = json_parse(&d).map(|v| js_stringify(&v, true)).unwrap_or_else(|_| d.clone());
            body = json!({ "mode": "json", "content": pretty, "form": [] });
        } else if ct_l.contains("xml") {
            body = json!({ "mode": "xml", "content": d, "form": [] });
        } else if ct_l.contains("x-www-form-urlencoded")
            || (ct.is_empty() && re(r"^[^=&\s]+=[^&]*(&[^=&\s]+=[^&]*)*$", &FORMISH).is_match(&d))
        {
            let dec = |s: &str| {
                let s2 = s.replace('+', " ");
                decode_uri_component(&s2).unwrap_or_else(|| s.to_string())
            };
            let rows: Vec<Value> = d
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|p| match p.find('=') {
                    None => kv_s(&dec(p), &dec(""), true),
                    Some(i) => kv_s(&dec(&p[..i]), &dec(&p[i + 1..]), true),
                })
                .collect();
            body = json!({ "mode": "form", "content": "", "form": rows });
            if let Some(p) = ct_pos {
                headers.remove(p);
            }
        } else {
            body = json!({ "mode": "text", "content": d, "form": [] });
        }
    }
    let method = match method {
        Some(m) if !m.is_empty() => m,
        _ => {
            if !data.is_empty() || !form.is_empty() {
                "POST".into()
            } else {
                "GET".into()
            }
        }
    };
    let mut auth = json!({ "type": "inherit" });
    if let Some(u) = &user {
        let (un, pw) = match u.find(':') {
            Some(ix) => (&u[..ix], &u[ix + 1..]),
            None => (u.as_str(), ""),
        };
        auth = json!({ "type": "basic", "username": un, "password": pw });
    }
    let name = match url::Url::parse(&url) {
        Ok(u) => format!("{} {}", method, if u.path().is_empty() { "/" } else { u.path() }),
        Err(_) => format!("{} {}", method, url),
    };
    let r = new_request(&json!({
        "name": name,
        "method": method,
        "url": url,
        "headers": headers,
        "body": body,
        "auth": auth,
        "params": params_from_url(&url),
        "pathParams": path_params_from_url(&url),
    }));
    Ok(new_collection(&json!({ "name": "cURL Import", "items": [r] })))
}
