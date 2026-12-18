//! Port of public/engine.js (the parts the CLI uses): variables, auth, URL building and the
//! pre-request -> send -> post-response flow, auto-refresh of tokens, sequential runs and scenarios.
//! Collections stay `serde_json::Value`s in the app's shape; requests run on clones of the item and
//! its folders while variable changes are written back into the collection.

use crate::sandbox::Sandbox;
use crate::util::{active_env, arr_of, each_request, encode_uri_component, js_str, kv, num_str, on, safe_decode, str_of, uid};
use base64::Engine as _;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

pub struct Settings {
    pub timeout_ms: u64,
    pub verify_tls: bool,
    pub follow_redirects: bool,
}

pub struct Ctx {
    pub settings: Settings,
    pub sandbox: Sandbox,
    /// Runtime variables per collection id (bru.setVar, pm.variables.set, scenario extracts).
    pub runtime: HashMap<String, Map<String, Value>>,
}

impl Ctx {
    fn transport(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("timeoutMs".into(), json!(self.settings.timeout_ms));
        m.insert("insecure".into(), json!(!self.settings.verify_tls));
        m.insert("followRedirects".into(), json!(self.settings.follow_redirects));
        m
    }
    fn send(&self, wire: &Value) -> Value {
        let mut o = self.transport();
        if let Some(w) = wire.as_object() {
            for (k, v) in w {
                o.insert(k.clone(), v.clone());
            }
        }
        crate::http::send(&Value::Object(o))
    }
}

/// A request to run with its ancestor folders (outer to inner), both cloned from the collection.
#[derive(Clone)]
pub struct Entry {
    pub item: Value,
    pub anc: Vec<Value>,
}

// ---------------------------------------------------------------- variables
fn var_obj(list: &[Value]) -> Map<String, Value> {
    let mut m = Map::new();
    for x in list.iter().filter(|x| on(x)) {
        let k = str_of(x, "key").trim().to_string();
        if !k.is_empty() {
            m.insert(k, x.get("value").cloned().unwrap_or(Value::String(String::new())));
        }
    }
    m
}
fn same_key(a: &str, b: &str) -> bool {
    a.trim() == b.trim()
}

fn merged_vars(col: &Value, item: &Value, runtime: Option<&Map<String, Value>>) -> Map<String, Value> {
    let mut m = var_obj(arr_of(col, "vars"));
    if let Some(env) = active_env(col) {
        m.extend(var_obj(arr_of(env, "vars")));
    }
    m.extend(var_obj(arr_of(item, "vars")));
    if let Some(r) = runtime {
        m.extend(r.clone());
    }
    m
}
fn var_state(col: &Value, item: &Value, runtime: Option<&Map<String, Value>>) -> Value {
    let env = active_env(col);
    json!({
        "env": env.map(|e| Value::Object(var_obj(arr_of(e, "vars")))).unwrap_or(Value::Null),
        "envName": env.map(|e| Value::String(str_of(e, "name").to_string())).unwrap_or(Value::Null),
        "collection": var_obj(arr_of(col, "vars")),
        "request": var_obj(arr_of(item, "vars")),
        "runtime": runtime.cloned().unwrap_or_default(),
    })
}

pub fn resolve_auth(item: &Value, anc: &[Value], col: &Value) -> Value {
    let t = |a: &Value| a.get("auth").map(|x| str_of(x, "type").to_string());
    if let Some(ty) = t(item) {
        if ty != "inherit" {
            return item["auth"].clone();
        }
    }
    for f in anc.iter().rev() {
        if let Some(ty) = t(f) {
            if ty != "inherit" {
                let mut a = Map::new();
                a.insert("from".into(), json!(format!("folder \"{}\"", str_of(f, "name"))));
                if let Some(o) = f["auth"].as_object() {
                    a.extend(o.clone());
                }
                return Value::Object(a);
            }
        }
    }
    let mut a = Map::new();
    a.insert("from".into(), json!("collection"));
    match col.get("auth").and_then(Value::as_object) {
        Some(o) => a.extend(o.clone()),
        None => {
            a.insert("type".into(), json!("none"));
        }
    }
    Value::Object(a)
}

fn merged_headers(item: &Value, anc: &[Value], col: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut add = |list: &[Value]| {
        for x in list.iter().filter(|x| on(x)) {
            let k = str_of(x, "key").to_string();
            out.retain(|(y, _)| y.to_lowercase() != k.to_lowercase());
            out.push((k, js_str(x.get("value").unwrap_or(&Value::Null))));
        }
    };
    add(arr_of(col, "headers"));
    for f in anc {
        add(arr_of(f, "headers"));
    }
    add(arr_of(item, "headers"));
    out
}

// ---------------------------------------------------------------- interpolation & URL
fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

fn dyn_var(name: &str) -> Option<String> {
    let rng = rand::random::<u32>;
    Some(match name {
        "$guid" | "$randomUUID" | "$uuid" => uid(),
        "$timestamp" => (crate::util::now_ms() / 1000).to_string(),
        "$isoTimestamp" => crate::util::now_iso(),
        "$randomInt" => (rng() % 1000).to_string(),
        "$randomEmail" => format!("user{}@example.com", rng() % 1_000_000),
        _ => return None,
    })
}

fn var_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Object(_) | Value::Array(_) => v.to_string(),
        Value::Number(n) => num_str(n),
        other => js_str(other),
    }
}

pub fn interpolate(s: &str, vars: &Map<String, Value>, miss: Option<&mut Vec<String>>) -> String {
    fn go(s: &str, vars: &Map<String, Value>, miss: &mut Option<&mut Vec<String>>, depth: u32) -> String {
        static RE: OnceLock<Regex> = OnceLock::new();
        let r = re(&RE, r"\{\{\s*([^{}\s][^{}]*?)\s*\}\}");
        let mut out = String::new();
        let mut last = 0;
        for c in r.captures_iter(s) {
            let m = c.get(0).unwrap();
            out.push_str(&s[last..m.start()]);
            last = m.end();
            let name = c.get(1).unwrap().as_str();
            if name.starts_with('$') {
                if let Some(d) = dyn_var(name) {
                    out.push_str(&d);
                    continue;
                }
            }
            if let Some(v) = vars.get(name) {
                let v = var_text(v);
                if depth < 5 && v.contains("{{") {
                    out.push_str(&go(&v, vars, miss, depth + 1));
                } else {
                    out.push_str(&v);
                }
                continue;
            }
            if let Some(ms) = miss.as_deref_mut() {
                if !ms.iter().any(|x| x == name) { ms.push(name.to_string()); }
            }
            out.push_str(m.as_str());
        }
        out.push_str(&s[last..]);
        out
    }
    let mut miss = miss;
    go(s, vars, &mut miss, 0)
}

fn split_url(url: &str) -> (&str, Option<&str>) {
    match url.find('?') {
        Some(i) => (&url[..i], Some(&url[i + 1..])),
        None => (url, None),
    }
}

fn finalize_url(url: &str, extra: &[(String, Option<String>)]) -> String {
    static SCHEME: OnceLock<Regex> = OnceLock::new();
    let mut url = if re(&SCHEME, r"(?i)^[a-z][a-z0-9+.-]*://").is_match(url) { url.to_string() } else { format!("http://{url}") };
    let mut hash = String::new();
    if let Some(hi) = url.find('#') {
        hash = url[hi..].to_string();
        url.truncate(hi);
    }
    let (base, q) = split_url(&url);
    let mut pairs: Vec<(String, Option<String>)> = q
        .map(|q| {
            q.split('&')
                .filter(|p| !p.is_empty())
                .map(|p| match p.find('=') {
                    Some(i) => (p[..i].to_string(), Some(p[i + 1..].to_string())),
                    None => (p.to_string(), None),
                })
                .collect()
        })
        .unwrap_or_default();
    pairs.extend(extra.iter().cloned());
    let enc = |s: &str| encode_uri_component(&safe_decode(s));
    let qs: Vec<String> = pairs.iter().map(|(k, v)| match v { Some(v) => format!("{}={}", enc(k), enc(v)), None => enc(k) }).collect();
    let qs = qs.join("&");
    format!("{}{}{}", base, if qs.is_empty() { String::new() } else { format!("?{qs}") }, hash)
}

/// Request body as scripts see it (`req.body`): None = undefined.
fn script_body(b: &Value) -> Option<Value> {
    let content = str_of(b, "content");
    match str_of(b, "mode") {
        "json" => Some(serde_json::from_str(content).unwrap_or_else(|_| Value::String(content.to_string()))),
        "text" | "xml" => Some(Value::String(content.to_string())),
        "form" | "multipart" => {
            let mut m = Map::new();
            for f in arr_of(b, "form").iter().filter(|f| on(f) && str_of(f, "type") != "file") {
                m.insert(str_of(f, "key").to_string(), f.get("value").cloned().unwrap_or(json!("")));
            }
            Some(Value::Object(m))
        }
        _ => None,
    }
}

/// Turns the request model into the exact wire request (after pre-request scripts).
fn build_wire(item: &Value, col: &Value, anc: &[Value], req: &Value, vars: &Map<String, Value>) -> Value {
    let mut miss: Vec<String> = Vec::new();
    let i = |s: &str, miss: &mut Vec<String>| interpolate(s, vars, Some(miss));
    static PATH: OnceLock<Regex> = OnceLock::new();
    let raw_url = js_str(req.get("url").unwrap_or(&Value::Null));
    let mut url = String::new();
    let mut last = 0;
    for c in re(&PATH, r"/:([A-Za-z_][\w-]*)").captures_iter(&raw_url) {
        let m = c.get(0).unwrap();
        url.push_str(&raw_url[last..m.start()]);
        last = m.end();
        let n = c.get(1).unwrap().as_str();
        let p = arr_of(item, "pathParams").iter().find(|x| str_of(x, "key") == n && x.get("enabled") != Some(&Value::Bool(false)));
        match p {
            Some(p) if !str_of(p, "value").is_empty() => {
                let v = i(str_of(p, "value"), &mut miss);
                url.push('/');
                url.push_str(&encode_uri_component(&v));
            }
            _ => url.push_str(m.as_str()),
        }
    }
    url.push_str(&raw_url[last..]);
    let url = i(&url, &mut miss).trim().to_string();
    let mut headers: Vec<(String, String)> = vec![];
    if let Some(h) = req.get("headers").and_then(Value::as_object) {
        for (k, v) in h {
            let k = i(k, &mut miss).trim().to_string();
            if !k.is_empty() {
                let v = i(&js_str(v), &mut miss);
                headers.push((k, v));
            }
        }
    }
    let has = |h: &Vec<(String, String)>, n: &str| h.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
    let auth = resolve_auth(item, anc, col);
    let mut extra: Vec<(String, Option<String>)> = vec![];
    match str_of(&auth, "type") {
        "bearer" if !str_of(&auth, "token").is_empty() && !has(&headers, "authorization") => {
            let t = i(str_of(&auth, "token"), &mut miss);
            headers.push(("Authorization".into(), format!("Bearer {t}")));
        }
        "basic" if !has(&headers, "authorization") => {
            let s = format!("{}:{}", i(str_of(&auth, "username"), &mut miss), i(str_of(&auth, "password"), &mut miss));
            headers.push(("Authorization".into(), format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(s.as_bytes()))));
        }
        "apikey" if !str_of(&auth, "key").is_empty() => {
            let k = i(str_of(&auth, "key"), &mut miss);
            let v = i(str_of(&auth, "value"), &mut miss);
            if str_of(&auth, "in") == "query" {
                extra.push((k, Some(v)));
            } else if !has(&headers, &k) {
                headers.push((k, v));
            }
        }
        _ => {}
    }
    let url = finalize_url(&url, &extra);
    let ib = &item["body"];
    let mode = str_of(ib, "mode");
    let mut body = json!({ "type": "none" });
    let set_ct = |h: &mut Vec<(String, String)>, ct: &str| {
        if !h.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            h.push(("Content-Type".into(), ct.into()));
        }
    };
    let rb = req.get("body").filter(|b| !b.is_null());
    let rb_nonempty = rb.map(|b| b.as_str() != Some("")).unwrap_or(false);
    if mode == "json" || mode == "text" || mode == "xml" || (mode == "none" && rb_nonempty) {
        let raw = match rb {
            Some(Value::String(s)) => s.clone(),
            Some(v) => serde_json::to_string_pretty(v).unwrap_or_default(),
            None => String::new(),
        };
        let raw = i(&raw, &mut miss);
        if !raw.is_empty() {
            body = json!({ "type": "text", "text": raw });
            set_ct(&mut headers, match mode { "xml" => "application/xml", "text" => "text/plain", _ => "application/json" });
        }
    } else if mode == "form" {
        let parts: Vec<String> = arr_of(ib, "form")
            .iter()
            .filter(|f| on(f))
            .map(|f| {
                let k = i(str_of(f, "key"), &mut miss);
                let v = i(&js_str(f.get("value").unwrap_or(&Value::Null)), &mut miss);
                format!("{}={}", encode_uri_component(&k), encode_uri_component(&v))
            })
            .collect();
        body = json!({ "type": "text", "text": parts.join("&") });
        set_ct(&mut headers, "application/x-www-form-urlencoded");
    } else if mode == "multipart" {
        headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
        let parts: Vec<Value> = arr_of(ib, "form")
            .iter()
            .filter(|f| on(f))
            .map(|f| {
                if str_of(f, "type") == "file" {
                    let fname = str_of(f, "fileName");
                    let ct = str_of(f, "contentType");
                    json!({ "name": i(str_of(f, "key"), &mut miss), "file": true, "fileName": if fname.is_empty() { "file" } else { fname },
                        "contentType": if ct.is_empty() { "application/octet-stream" } else { ct }, "base64": str_of(f, "data") })
                } else {
                    json!({ "name": i(str_of(f, "key"), &mut miss), "value": i(&js_str(f.get("value").unwrap_or(&Value::Null)), &mut miss) })
                }
            })
            .collect();
        body = json!({ "type": "multipart", "parts": parts });
    }
    let method = { let m = js_str(req.get("method").unwrap_or(&Value::Null)).to_uppercase(); if m.is_empty() { "GET".into() } else { m } };
    let unresolved = miss;
    json!({
        "method": method,
        "url": url,
        "headers": headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "body": body,
        "unresolved": unresolved,
    })
}

// ---------------------------------------------------------------- variable changes from scripts
fn apply_var_changes(col: &mut Value, vars: Option<&Value>, ctx: &mut Ctx) {
    let Some(vars) = vars else { return };
    let s = |v: &Value| match v { Value::String(s) => s.clone(), Value::Null => String::new(), other => other.to_string() };
    let env_id = col.get("activeEnvId").and_then(Value::as_str).map(str::to_string);
    if let Some(env_id) = env_id {
        if let Some(env) = col.get_mut("environments").and_then(Value::as_array_mut).and_then(|a| a.iter_mut().find(|e| str_of(e, "id") == env_id)) {
            let list = crate::util::arr_mut(env, "vars");
            if let Some(set) = vars.get("envSet").and_then(Value::as_object) {
                for (k, v) in set {
                    match list.iter_mut().find(|x| same_key(str_of(x, "key"), k)) {
                        Some(row) => {
                            row["value"] = json!(s(v));
                            row["enabled"] = json!(true);
                        }
                        None => list.push(kv(k, &json!(s(v)), true)),
                    }
                }
            }
            for k in arr_of(vars, "envUnset") {
                let k = js_str(k);
                list.retain(|x| !same_key(str_of(x, "key"), &k));
            }
        }
    }
    if let Some(set) = vars.get("colSet").and_then(Value::as_object) {
        let list = crate::util::arr_mut(col, "vars");
        for (k, v) in set {
            match list.iter_mut().find(|x| same_key(str_of(x, "key"), k)) {
                Some(row) => row["value"] = json!(s(v)),
                None => list.push(kv(k, &json!(s(v)), true)),
            }
        }
    }
    if let Some(rt) = vars.get("runtime").and_then(Value::as_object) {
        ctx.runtime.insert(str_of(col, "id").to_string(), rt.clone());
    }
}

/// JavaScript truthiness.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0 && !x.is_nan()).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn schema_job(item: &Value, col: &Value) -> Option<Value> {
    let map = item.get("responseSchemas").and_then(Value::as_object)?;
    if !truthy(item.get("schemaCheck")) || map.is_empty() {
        return None;
    }
    let oa = col.get("openapi");
    Some(json!({
        "schemas": map,
        "components": oa.and_then(|o| o.get("components")).cloned().unwrap_or(json!({})),
        "definitions": oa.and_then(|o| o.get("definitions")).cloned().unwrap_or(json!({})),
    }))
}

// ---------------------------------------------------------------- execute
fn push_logs(result: &mut Value, r: &Value) {
    let logs = crate::util::arr_mut(result, "logs");
    logs.extend(arr_of(r, "logs").iter().cloned());
}

fn execute_once(item: &Value, anc: &[Value], col: &mut Value, ctx: &mut Ctx) -> Value {
    let col_id = str_of(col, "id").to_string();
    let mut result = json!({ "at": crate::util::now_ms(), "logs": [], "tests": [], "unresolved": [] });
    let mut headers_obj = Map::new();
    for (k, v) in merged_headers(item, anc, col) {
        headers_obj.insert(k, Value::String(v));
    }
    let mut req = json!({ "method": item.get("method").cloned().unwrap_or(json!("GET")), "url": item.get("url").cloned().unwrap_or(json!("")), "headers": headers_obj });
    if let Some(b) = script_body(&item["body"]) {
        req["body"] = b;
    }
    let chain = |col: &Value, key: &str, col_label: &str, folder_label: &str, item_label: &str| -> Vec<Value> {
        let mut out = vec![(col_label.to_string(), str_of(col, key).to_string())];
        for f in anc {
            out.push((format!("Folder \"{}\" {}", str_of(f, "name"), folder_label), str_of(f, key).to_string()));
        }
        out.push((item_label.to_string(), str_of(item, key).to_string()));
        out.into_iter().filter(|(_, c)| !c.trim().is_empty()).map(|(label, code)| json!({ "label": label, "code": code })).collect()
    };

    let pre = chain(col, "preScript", "Collection pre-request", "pre-request", "Pre-request script");
    if !pre.is_empty() {
        let job = json!({ "phase": "pre", "reqName": str_of(item, "name"), "scripts": pre, "req": req, "vars": var_state(col, item, ctx.runtime.get(&col_id)) });
        let r = run_sandbox(ctx, &job);
        push_logs(&mut result, &r);
        apply_var_changes(col, r.get("vars"), ctx);
        if let Some(e) = r.get("error").filter(|e| !e.is_null()) {
            result["error"] = e.clone();
            result["phase"] = json!("pre-request");
            return result;
        }
        if let Some(nr) = r.get("req").filter(|x| x.is_object()) {
            req = nr.clone();
        }
        if r.get("skip").and_then(Value::as_bool).unwrap_or(false) {
            result["skipped"] = json!(true);
            return result;
        }
        if let Some(n) = r.get("nextRequest") {
            result["nextRequest"] = n.clone();
        }
    }

    let vars = merged_vars(col, item, ctx.runtime.get(&col_id));
    let wire = build_wire(item, col, anc, &req, &vars);
    result["unresolved"] = wire["unresolved"].clone();
    let mut sent = wire.clone();
    sent.as_object_mut().unwrap().remove("unresolved");
    result["request"] = wire.clone();
    let resp = ctx.send(&sent);
    if let Some(e) = resp.get("error") {
        result["error"] = e.clone();
        result["phase"] = json!("request");
        return result;
    }
    let body_text = resp.get("bodyText").cloned().unwrap_or(Value::Null);
    let mut parsed = body_text.clone();
    if let Some(t) = body_text.as_str() {
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            parsed = v;
            result["isJson"] = json!(true);
        }
    }
    result["response"] = resp.clone();

    let post = chain(col, "postScript", "Collection post-response", "post-response", "Post-response script");
    let tests = chain(col, "tests", "Collection tests", "tests", "Tests");
    let vars = merged_vars(col, item, ctx.runtime.get(&col_id));
    let asserts: Vec<Value> = arr_of(item, "asserts")
        .iter()
        .filter(|a| on(a))
        .map(|a| json!({ "key": str_of(a, "key"), "value": interpolate(&js_str(a.get("value").unwrap_or(&Value::Null)), &vars, None) }))
        .collect();
    let schema = schema_job(item, col);
    if !post.is_empty() || !tests.is_empty() || !asserts.is_empty() || schema.is_some() {
        let wire_headers: Map<String, Value> = arr_of(&wire, "headers")
            .iter()
            .filter_map(|p| Some((js_str(p.get(0)?), p.get(1)?.clone())))
            .collect();
        let mut req_view = json!({ "method": wire["method"], "url": wire["url"], "headers": wire_headers });
        if let Some(b) = req.get("body") {
            req_view["body"] = b.clone();
        }
        let mut job = json!({
            "phase": "post", "reqName": str_of(item, "name"),
            "scripts": post, "tests": tests, "asserts": asserts,
            "req": req_view,
            "res": { "status": resp["status"], "statusText": resp["statusText"], "headers": resp["headers"], "body": parsed, "responseTime": resp["timeMs"], "size": resp["size"], "url": resp["url"] },
            "vars": var_state(col, item, ctx.runtime.get(&col_id)),
        });
        if let Some(s) = schema {
            job["schema"] = s;
        }
        let r = run_sandbox(ctx, &job);
        push_logs(&mut result, &r);
        result["tests"] = r.get("tests").cloned().unwrap_or(json!([]));
        apply_var_changes(col, r.get("vars"), ctx);
        if let Some(e) = r.get("error").filter(|e| !e.is_null()) {
            result["scriptError"] = e.clone();
        }
        if let Some(n) = r.get("nextRequest") {
            result["nextRequest"] = n.clone();
        }
    }
    result
}

fn run_sandbox(ctx: &Ctx, job: &Value) -> Value {
    let send = |w: &Value| ctx.send(w);
    ctx.sandbox.run(job, &send)
}

/// executeOnce plus auto-refresh of the token (collection `authRefresh`): on e.g. 401, run the
/// login request once and retry.
pub fn execute(item: &Value, anc: &[Value], col: &mut Value, ctx: &mut Ctx) -> Value {
    let result = execute_once(item, anc, col, ctx);
    let rf = col.get("authRefresh").cloned().unwrap_or(Value::Null);
    let enabled = rf.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let req_id = str_of(&rf, "reqId").to_string();
    if !enabled || req_id.is_empty() || str_of(item, "id") == req_id {
        return result;
    }
    let wanted_raw = rf.get("status").map(js_str).filter(|s| !s.is_empty()).unwrap_or_else(|| "401".into());
    let wanted: Vec<&str> = wanted_raw.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let Some(status) = result.get("response").and_then(|r| r.get("status")).cloned() else { return result };
    if !wanted.contains(&js_str(&status).as_str()) {
        return result;
    }
    if str_of(&resolve_auth(item, anc, col), "type") == "none" {
        return result;
    }
    let mut login: Option<Entry> = None;
    each_request(arr_of(col, "items"), &mut |it, a| {
        if str_of(it, "id") == req_id {
            login = Some(Entry { item: it.clone(), anc: a.iter().map(|x| (*x).clone()).collect() });
        }
    });
    let mut result = result;
    let note = |result: &mut Value, level: &str, msg: String| crate::util::arr_mut(result, "logs").push(json!({ "level": level, "msg": msg }));
    let Some(login) = login else {
        note(&mut result, "warn", "Auto-refresh token: request login tidak ditemukan (dihapus?). Pilih ulang di pengaturan koleksi.".into());
        return result;
    };
    let lr = execute_once(&login.item, &login.anc, col, ctx);
    let st = lr.get("response").and_then(|r| r.get("status")).and_then(Value::as_i64);
    let lerr = lr.get("error").filter(|e| !e.is_null());
    if lerr.is_some() || st.map(|s| !(200..300).contains(&s)).unwrap_or(true) {
        let why = lerr.map(js_str).unwrap_or_else(|| st.map(|s| s.to_string()).unwrap_or_else(|| "null".into()));
        note(&mut result, "warn", format!("Auto-refresh token: login \"{}\" gagal ({}). Request tidak diulang.", str_of(&login.item, "name"), why));
        return result;
    }
    let mut retry = execute_once(item, anc, col, ctx);
    let mut logs = vec![json!({ "level": "info", "msg": format!("Auto-refresh token: dapat {}, login \"{}\" dijalankan ({}), request diulang.", js_str(&status), str_of(&login.item, "name"), st.unwrap_or(0)) })];
    logs.extend(arr_of(&retry, "logs").iter().cloned());
    retry["logs"] = Value::Array(logs);
    retry["refreshed"] = json!(true);
    retry
}

pub fn result_ok(r: &Value) -> bool {
    r.get("error").map(|e| e.is_null()).unwrap_or(true)
        && r.get("scriptError").map(|e| e.is_null()).unwrap_or(true)
        && r.get("response").map(|x| !x.is_null()).unwrap_or(false)
        && arr_of(r, "tests").iter().all(|t| t.get("passed").and_then(Value::as_bool).unwrap_or(false))
}

/// Flattens a collection (or the folder at `folder_path`, a list of folder ids) into a run list.
pub fn run_list(col: &Value, folder: Option<&[String]>) -> Vec<Entry> {
    let mut items: &[Value] = arr_of(col, "items");
    let mut base: Vec<Value> = vec![];
    if let Some(path) = folder {
        for id in path {
            if let Some(f) = items.iter().find(|x| str_of(x, "id") == id) {
                base.push(f.clone());
                items = arr_of(f, "items");
            }
        }
    }
    let mut list = vec![];
    each_request(items, &mut |it, a| {
        let mut anc = base.clone();
        anc.extend(a.iter().map(|x| (*x).clone()));
        list.push(Entry { item: it.clone(), anc });
    });
    list
}

/// Runs a list in order, honouring bru.setNextRequest / pm.execution.setNextRequest.
pub fn run_all(list: &[Entry], col: &mut Value, ctx: &mut Ctx, delay_ms: u64, bail: bool, on_result: &mut dyn FnMut(&Entry, &Value)) {
    let mut i = 0;
    let mut steps = 0;
    while i < list.len() && steps < list.len() * 10 {
        steps += 1;
        let entry = &list[i];
        // Re-read the item from the collection so changes made by earlier scripts are seen.
        let r = execute(&entry.item, &entry.anc, col, ctx);
        on_result(entry, &r);
        let ok = r.get("skipped").and_then(Value::as_bool).unwrap_or(false) || result_ok(&r);
        if !ok && bail {
            break;
        }
        match r.get("nextRequest") {
            Some(Value::Null) => break,
            Some(Value::String(name)) => {
                if let Some(j) = list.iter().position(|x| str_of(&x.item, "name") == name) {
                    i = j;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
        if delay_ms > 0 && i < list.len() {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
    }
}

// ---------------------------------------------------------------- scenarios
pub fn get_path(obj: &Value, path: &str) -> Option<Value> {
    let p = path.trim();
    if p.is_empty() || p == "$" {
        return Some(obj.clone());
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    let stripped = p.strip_prefix("$.").or_else(|| p.strip_prefix('$')).unwrap_or(p);
    let mut cur = obj.clone();
    for c in re(&RE, r#"\[(\d+|"[^"]*"|'[^']*')\]|[^.\[\]]+"#).captures_iter(stripped) {
        let key: String = match c.get(1) {
            Some(br) => {
                let b = br.as_str();
                if b.starts_with('"') || b.starts_with('\'') { b[1..b.len() - 1].to_string() } else { b.to_string() }
            }
            None => c.get(0).unwrap().as_str().to_string(),
        };
        let next = match &cur {
            Value::Object(o) => o.get(&key).cloned(),
            Value::Array(a) if key == "length" => Some(json!(a.len())),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i).cloned()),
            Value::String(s) if key == "length" => Some(json!(s.encode_utf16().count())),
            _ => None,
        };
        cur = next?;
    }
    Some(cur)
}

/// "200", "2xx", "200,201,204" -> does the status match? Empty = no expectation.
pub fn status_matches(expect: &str, status: i64) -> bool {
    let e = expect.trim();
    if e.is_empty() {
        return true;
    }
    e.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()).any(|p| {
        let pl = p.to_lowercase();
        if pl.len() == 3 && pl.ends_with("xx") && pl.as_bytes()[0].is_ascii_digit() {
            status.to_string().as_bytes()[0] == pl.as_bytes()[0]
        } else {
            p.parse::<f64>().map(|n| n == status as f64).unwrap_or(false)
        }
    })
}

fn extract_value(ex: &Value, resp: &Value) -> Option<Value> {
    match str_of(ex, "from") {
        "status" => resp.get("status").cloned(),
        "header" => {
            let want = str_of(ex, "path").to_lowercase();
            let h = resp.get("headers")?.as_object()?;
            let (_, v) = h.iter().find(|(k, _)| k.to_lowercase() == want)?;
            Some(match v {
                Value::Array(a) => Value::String(a.iter().map(js_str).collect::<Vec<_>>().join(", ")),
                other => other.clone(),
            })
        }
        _ => {
            let text = resp.get("bodyText").cloned().unwrap_or(Value::Null);
            let body = text.as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).unwrap_or(text);
            get_path(&body, str_of(ex, "path"))
        }
    }
}

/// Runs a scenario: steps in order; values extracted from one step become variables for the next.
/// on_step(index, step_result) where step_result = { step, skipped?, item?, result?, extracted, ok }.
pub fn run_scenario(scn: &Value, col: &mut Value, ctx: &mut Ctx, on_step: &mut dyn FnMut(usize, &Value)) -> bool {
    let mut index: HashMap<String, Entry> = HashMap::new();
    each_request(arr_of(col, "items"), &mut |it, a| {
        index.insert(str_of(it, "id").to_string(), Entry { item: it.clone(), anc: a.iter().map(|x| (*x).clone()).collect() });
    });
    let col_id = str_of(col, "id").to_string();
    let stop_on_fail = scn.get("stopOnFail") != Some(&Value::Bool(false));
    let mut all_ok = true;
    let mut count = 0;
    for (i, step) in arr_of(scn, "steps").iter().enumerate() {
        count += 1;
        if step.get("enabled") == Some(&Value::Bool(false)) {
            on_step(i, &json!({ "step": step, "skipped": true, "ok": true }));
            continue;
        }
        let Some(found) = index.get(str_of(step, "reqId")).cloned() else {
            all_ok = false;
            on_step(i, &json!({ "step": step, "ok": false, "result": { "error": "Request untuk langkah ini tidak ditemukan (mungkin sudah dihapus).", "tests": [], "logs": [] }, "extracted": [] }));
            if stop_on_fail { break } else { continue }
        };
        if let Some(d) = step.get("delayMs").and_then(Value::as_f64).filter(|d| *d > 0.0) {
            std::thread::sleep(std::time::Duration::from_millis(d as u64));
        }
        // Use the current version of the request (scripts may have changed variables, not items).
        let mut r = execute(&found.item, &found.anc, col, ctx);
        let expect = step.get("expectStatus").map(js_str).unwrap_or_default();
        let status = r.get("response").and_then(|x| x.get("status")).and_then(Value::as_i64);
        if let Some(st) = status {
            if !expect.trim().is_empty() {
                let pass = status_matches(&expect, st);
                let mut t = json!({ "name": format!("Status {st} sesuai harapan ({expect})"), "passed": pass, "kind": "scenario" });
                if !pass {
                    t["error"] = json!(format!("harapan {expect}, dapat {st}"));
                }
                crate::util::arr_mut(&mut r, "tests").insert(0, t);
            }
        }
        let mut extracted = vec![];
        for ex in arr_of(step, "extract") {
            let var = str_of(ex, "var");
            if var.is_empty() {
                continue;
            }
            let from = { let f = str_of(ex, "from"); if f.is_empty() { "body" } else { f } };
            let v = r.get("response").filter(|x| !x.is_null()).and_then(|resp| extract_value(ex, resp));
            let scope = { let s = str_of(ex, "scope"); if s.is_empty() { "runtime" } else { s } };
            extracted.push(json!({ "var": var, "from": from, "path": ex.get("path").cloned().unwrap_or(Value::Null), "value": v.clone().unwrap_or(Value::Null), "ok": v.is_some(), "scope": scope }));
            let Some(v) = v else {
                crate::util::arr_mut(&mut r, "tests").push(json!({ "name": format!("Ambil {} {} → {{{{{}}}}}", from, str_of(ex, "path"), var), "passed": false, "error": "nilai tidak ditemukan di response", "kind": "scenario" }));
                continue;
            };
            ctx.runtime.entry(col_id.clone()).or_default().insert(var.to_string(), v.clone());
            if scope == "env" {
                let s = match &v { Value::String(s) => s.clone(), other => other.to_string() };
                let env_id = col.get("activeEnvId").and_then(Value::as_str).map(str::to_string);
                if let Some(env_id) = env_id {
                    if let Some(env) = col.get_mut("environments").and_then(Value::as_array_mut).and_then(|a| a.iter_mut().find(|e| str_of(e, "id") == env_id)) {
                        let list = crate::util::arr_mut(env, "vars");
                        match list.iter_mut().find(|x| str_of(x, "key") == var) {
                            Some(row) => {
                                row["value"] = json!(s);
                                row["enabled"] = json!(true);
                            }
                            None => list.push(kv(var, &json!(s), true)),
                        }
                    }
                }
            }
        }
        let ok = result_ok(&r);
        if !ok {
            all_ok = false;
        }
        on_step(i, &json!({ "step": step, "item": found.item, "result": r, "extracted": extracted, "ok": ok }));
        if !ok && stop_on_fail {
            break;
        }
    }
    all_ok && count > 0
}
