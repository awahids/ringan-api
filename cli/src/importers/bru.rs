//! Bruno .bru files and Bruno collection folders (lib/importers.js "Bruno .bru" section),
//! plus `scenariosFromFile` from lib/bru-writer.js.

use super::common::*;
use super::jsutil::*;
use crate::util::uid;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

const METHODS: [&str; 9] = ["get", "post", "put", "patch", "delete", "options", "head", "connect", "trace"];

pub type Blocks = HashMap<String, Vec<String>>;

pub fn parse_blocks(text: &str) -> Blocks {
    static R: OnceLock<Regex> = OnceLock::new();
    let re = re(r"^([A-Za-z][A-Za-z0-9_:.\-]*)\s*(\{|\[)\s*(\}|\])?\s*$", &R);
    let t = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = t.split('\n').collect();
    let mut blocks = Blocks::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some(m) = re.captures(lines[i]) {
            let name = m[1].to_string();
            let close = if &m[2] == "{" { "}" } else { "]" };
            if m.get(3).is_some() {
                blocks.insert(name, vec![]);
                i += 1;
                continue;
            }
            let mut body = vec![];
            i += 1;
            while i < lines.len() && js_trim_end(lines[i]) != close {
                body.push(lines[i].to_string());
                i += 1;
            }
            blocks.insert(name, body);
        }
        i += 1;
    }
    blocks
}

pub fn b_dict(body: Option<&Vec<String>>) -> Vec<Value> {
    let mut out = vec![];
    let Some(body) = body else { return out };
    let mut i = 0;
    while i < body.len() {
        let line = js_trim(&body[i]);
        let Some(idx) = line.find(':').filter(|_| !line.is_empty()) else {
            i += 1;
            continue;
        };
        let mut key = js_trim(&line[..idx]).to_string();
        let mut value = js_trim(&line[idx + 1..]).to_string();
        let mut enabled = true;
        if let Some(k) = key.strip_prefix('~') {
            enabled = false;
            key = k.to_string();
        }
        if key.len() > 1 && key.starts_with('"') && key.ends_with('"') {
            key = key[1..key.len() - 1].to_string();
        }
        if value == "'''" {
            let mut ml = vec![];
            i += 1;
            while i < body.len() && js_trim(&body[i]) != "'''" {
                let l = &body[i];
                let n = l.bytes().take(4).take_while(|b| *b == b' ').count();
                ml.push(l[n..].to_string());
                i += 1;
            }
            value = ml.join("\n");
        }
        out.push(kv_s(&key, &value, enabled));
        i += 1;
    }
    out
}

pub fn b_text(body: Option<&Vec<String>>) -> String {
    let Some(body) = body else { return String::new() };
    let s = body
        .iter()
        .map(|l| if let Some(r) = l.strip_prefix("  ") { r } else { js_trim_start(l) })
        .collect::<Vec<_>>()
        .join("\n");
    s.trim_end_matches('\n').to_string()
}

fn b_list(body: Option<&Vec<String>>) -> Vec<String> {
    body.map(|b| {
        b.iter()
            .map(|l| {
                let t = js_trim(l);
                t.strip_suffix(',').unwrap_or(t).to_string()
            })
            .filter(|s| !s.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

fn to_obj(list: &[Value]) -> HashMap<String, String> {
    list.iter().map(|x| (str_of(x, "key"), str_of(x, "value"))).collect()
}
fn str_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}
fn o_get(o: &HashMap<String, String>, k: &str) -> String {
    o.get(k).cloned().unwrap_or_default()
}

fn bru_auth(b: &Blocks, mode: &str, dflt: &str) -> Value {
    let m = if mode.is_empty() { dflt } else { mode }.to_lowercase();
    match m.as_str() {
        "bearer" => json!({ "type": "bearer", "token": o_get(&to_obj(&b_dict(b.get("auth:bearer"))), "token") }),
        "basic" => {
            let o = to_obj(&b_dict(b.get("auth:basic")));
            json!({ "type": "basic", "username": o_get(&o, "username"), "password": o_get(&o, "password") })
        }
        "apikey" => {
            let o = to_obj(&b_dict(b.get("auth:apikey")));
            let inq = o_get(&o, "placement").to_lowercase().contains("query");
            json!({ "type": "apikey", "key": o_get(&o, "key"), "value": o_get(&o, "value"), "in": if inq { "query" } else { "header" } })
        }
        "inherit" => json!({ "type": "inherit" }),
        _ => json!({ "type": "none" }),
    }
}

fn bru_body(b: &Blocks, mode: &str) -> Value {
    let m = if mode.is_empty() { "none" } else { mode }.to_lowercase().replace(['-', '_'], "");
    static FILE: OnceLock<Regex> = OnceLock::new();
    match m.as_str() {
        "json" => json!({ "mode": "json", "content": b_text(b.get("body:json")), "form": [] }),
        "text" => json!({ "mode": "text", "content": b_text(b.get("body:text")), "form": [] }),
        "xml" => json!({ "mode": "xml", "content": b_text(b.get("body:xml")), "form": [] }),
        "formurlencoded" => json!({ "mode": "form", "content": "", "form": b_dict(b.get("body:form-urlencoded")) }),
        "multipartform" => {
            let re = re(r"^@file\(([^\n\r\u{2028}\u{2029}]*)\)$", &FILE);
            let form: Vec<Value> = b_dict(b.get("body:multipart-form"))
                .into_iter()
                .map(|mut f| {
                    let val = str_of(&f, "value");
                    if let Some(c) = re.captures(&val) {
                        let first = c[1].split('|').next().unwrap_or("");
                        let name = first.rsplit(['\\', '/']).next().unwrap_or("").to_string();
                        set(&mut f, "value", json!(""));
                        extend(f, vec![("type", json!("file")), ("fileName", json!(name))])
                    } else {
                        extend(f, vec![("type", json!("text"))])
                    }
                })
                .collect();
            json!({ "mode": "multipart", "content": "", "form": form })
        }
        "graphql" => {
            let vars_text = b_text(b.get("body:graphql:vars"));
            let variables = json_parse(if vars_text.is_empty() { "{}" } else { &vars_text }).unwrap_or_else(|_| json!({}));
            let content = js_stringify(&json!({ "query": b_text(b.get("body:graphql")), "variables": variables }), true);
            json!({ "mode": "json", "content": content, "form": [] })
        }
        _ => json!({ "mode": "none", "content": "", "form": [] }),
    }
}

/// lib/importers.js `bruToRequest` (keeps the temporary `seq`).
pub fn bru_to_request(text: &str, fallback_name: &str) -> Option<Value> {
    let b = parse_blocks(text);
    let meta = to_obj(&b_dict(b.get("meta")));
    let ty = { let t = o_get(&meta, "type"); if t.is_empty() { "http".to_string() } else { t } }.to_lowercase();
    if ty != "http" && ty != "graphql" {
        return None;
    }
    let mk = METHODS.iter().find(|m| b.contains_key(**m))?;
    let mb = to_obj(&b_dict(b.get(*mk)));
    let name = o_get(&meta, "name");
    let url = o_get(&mb, "url");
    let mut r = new_request(&json!({
        "name": if name.is_empty() { fallback_name.to_string() } else { name },
        "method": mk,
        "url": url,
    }));
    let seq = str_to_number(&o_get(&meta, "seq"));
    let seq = if seq.is_nan() || seq == 0.0 { json!(0) } else { num_value(seq) };
    // `Number(meta.seq)` of a missing seq is NaN -> 0
    let seq = if meta.contains_key("seq") { seq } else { json!(0) };
    set(&mut r, "seq", seq);
    let params = b.get("params:query").or_else(|| b.get("query"));
    set(&mut r, "params", Value::Array(b_dict(params)));
    let mut pp = b_dict(b.get("params:path"));
    if pp.is_empty() {
        pp = path_params_from_url(&url);
    }
    set(&mut r, "pathParams", Value::Array(pp));
    set(&mut r, "headers", Value::Array(b_dict(b.get("headers"))));
    set(&mut r, "body", bru_body(&b, &o_get(&mb, "body")));
    set(&mut r, "auth", bru_auth(&b, &o_get(&mb, "auth"), "inherit"));
    set(&mut r, "vars", Value::Array(b_dict(b.get("vars:pre-request"))));
    set(&mut r, "preScript", json!(b_text(b.get("script:pre-request"))));
    let post = join_truthy(&[post_vars_script(&b_dict(b.get("vars:post-response"))), b_text(b.get("script:post-response"))], "\n");
    set(&mut r, "postScript", json!(post));
    set(&mut r, "tests", json!(b_text(b.get("tests"))));
    set(&mut r, "asserts", Value::Array(b_dict(b.get("assert"))));
    set(&mut r, "docs", json!(b_text(b.get("docs"))));
    Some(r)
}

fn apply_bru_folder_meta(target: &mut Value, b: &Blocks, is_col: bool) {
    let meta = to_obj(&b_dict(b.get("meta")));
    let name = o_get(&meta, "name");
    if !name.is_empty() && !is_col {
        set(target, "name", json!(name));
    }
    let seq = o_get(&meta, "seq");
    if !seq.is_empty() {
        let n = str_to_number(&seq);
        set(target, "seq", if n.is_nan() || n == 0.0 { json!(0) } else { num_value(n) });
    }
    set(target, "headers", Value::Array(b_dict(b.get("headers"))));
    let am = o_get(&to_obj(&b_dict(b.get("auth"))), "mode");
    if !am.is_empty() {
        set(target, "auth", bru_auth(b, &am, if is_col { "none" } else { "inherit" }));
    }
    if is_col && is_str(target.get("auth").and_then(|a| a.get("type")), "inherit") {
        set(target, "auth", json!({ "type": "none" }));
    }
    if is_col {
        set(target, "vars", Value::Array(b_dict(b.get("vars:pre-request"))));
    }
    set(target, "preScript", json!(b_text(b.get("script:pre-request"))));
    let post = join_truthy(&[post_vars_script(&b_dict(b.get("vars:post-response"))), b_text(b.get("script:post-response"))], "\n");
    set(target, "postScript", json!(post));
    set(target, "tests", json!(b_text(b.get("tests"))));
    set(target, "docs", json!(b_text(b.get("docs"))));
}

pub fn dir_of(p: &str) -> &str {
    match p.rfind('/') {
        Some(i) => &p[..i],
        None => "",
    }
}
pub fn base_of(p: &str) -> &str {
    match p.rfind('/') {
        Some(i) => &p[i + 1..],
        None => p,
    }
}
pub fn in_dir(p: &str, root: &str) -> bool {
    root.is_empty() || p.starts_with(&format!("{}/", root))
}

pub fn common_dir(paths: &[&str]) -> String {
    let dirs: Vec<Vec<&str>> = paths.iter().map(|p| dir_of(p).split('/').filter(|s| !s.is_empty()).collect()).collect();
    if dirs.is_empty() {
        return String::new();
    }
    let first = &dirs[0];
    let mut n = first.len();
    for d in &dirs {
        let mut i = 0;
        while i < n && i < d.len() && d[i] == first[i] {
            i += 1;
        }
        n = i;
    }
    first[..n].join("/")
}

pub struct RelFile {
    pub rel: String,
    pub content: String,
}

enum Child {
    Folder(usize),
    Req(Value),
}
struct Node {
    val: Value,
    children: Vec<Child>,
}

fn assemble(nodes: &mut Vec<Node>, idx: usize) -> Value {
    let children = std::mem::take(&mut nodes[idx].children);
    let items: Vec<Value> = children
        .into_iter()
        .map(|c| match c {
            Child::Folder(i) => assemble(nodes, i),
            Child::Req(r) => r,
        })
        .collect();
    let mut v = std::mem::take(&mut nodes[idx].val);
    set(&mut v, "items", Value::Array(items));
    v
}

fn get_folder(dir: &str, nodes: &mut Vec<Node>, folders: &mut HashMap<String, usize>) -> usize {
    if let Some(i) = folders.get(dir) {
        return *i;
    }
    let parent = get_folder(dir_of(dir), nodes, folders);
    let mut fo = new_folder(&json!({ "name": base_of(dir) }));
    set(&mut fo, "fsRel", json!(dir));
    nodes.push(Node { val: fo, children: vec![] });
    let idx = nodes.len() - 1;
    nodes[parent].children.push(Child::Folder(idx));
    folders.insert(dir.to_string(), idx);
    idx
}

pub fn build_bru_collection(root: &str, files: &[RelFile]) -> Value {
    let cfg = files
        .iter()
        .find(|f| f.rel == "bruno.json")
        .and_then(|f| json_parse(&f.content).ok())
        .unwrap_or_else(|| json!({}));
    let name = or(get(Some(&cfg), "name"), {
        let b = base_of(root);
        json!(if b.is_empty() { "Imported" } else { b })
    });
    let mut col = new_collection(&json!({ "name": name }));
    if let Some(cb) = files.iter().find(|f| f.rel == "collection.bru") {
        apply_bru_folder_meta(&mut col, &parse_blocks(&cb.content), true);
    }

    static ENV: OnceLock<Regex> = OnceLock::new();
    let env_re = re(r"^environments/[^/]+\.bru$", &ENV);
    let mut envs = vec![];
    for f in files {
        if !env_re.is_match(&f.rel) {
            continue;
        }
        let b = parse_blocks(&f.content);
        let mut vars = b_dict(b.get("vars"));
        for name in b_list(b.get("vars:secret")) {
            let key = name.strip_prefix('~').unwrap_or(&name).to_string();
            if let Some(v) = vars.iter_mut().find(|v| str_of(v, "key") == key) {
                set(v, "secret", json!(true));
            } else {
                vars.push(extend(kv_s(&key, "", !name.starts_with('~')), vec![("secret", json!(true))]));
            }
        }
        let n = base_of(&f.rel);
        envs.push(json!({ "id": uid(), "name": n.strip_suffix(".bru").unwrap_or(n), "vars": vars }));
    }
    if !envs.is_empty() {
        let first = envs[0]["id"].clone();
        set(&mut col, "environments", Value::Array(envs));
        set(&mut col, "activeEnvId", first);
    }

    let mut nodes = vec![Node { val: col, children: vec![] }];
    let mut folders: HashMap<String, usize> = HashMap::new();
    folders.insert(String::new(), 0);
    for f in files {
        if !f.rel.ends_with(".bru") || f.rel == "collection.bru" || f.rel.starts_with("environments/") {
            continue;
        }
        let dir = dir_of(&f.rel);
        let base = base_of(&f.rel);
        if base == "folder.bru" {
            if !dir.is_empty() {
                let i = get_folder(dir, &mut nodes, &mut folders);
                apply_bru_folder_meta(&mut nodes[i].val, &parse_blocks(&f.content), false);
            }
            continue;
        }
        if let Some(mut req) = bru_to_request(&f.content, base.strip_suffix(".bru").unwrap_or(base)) {
            set(&mut req, "fsRel", json!(f.rel));
            let i = get_folder(dir, &mut nodes, &mut folders);
            nodes[i].children.push(Child::Req(req));
        }
    }
    let mut col = assemble(&mut nodes, 0);
    sort_tree(&mut col);
    col
}

/// lib/bru-writer.js `scenariosFromFile`.
pub fn scenarios_from_file(text: &str, resolve: &dyn Fn(&str) -> Option<Value>) -> Vec<Value> {
    let Ok(data) = json_parse(text) else { return vec![] };
    let now36 = to_base36(crate::util::now_ms().max(0) as u64);
    arr(get(Some(&data), "scenarios"))
        .iter()
        .filter(|s| s.is_object() || s.is_array())
        .enumerate()
        .map(|(i, s)| {
            let s = Some(s);
            let steps: Vec<Value> = arr(get(s, "steps"))
                .iter()
                .enumerate()
                .map(|(j, st)| {
                    let st = Some(st);
                    let req = get(st, "request");
                    let req_id = match req {
                        Some(Value::String(p)) if truthy(req) => resolve(p),
                        _ => None,
                    };
                    let extract: Vec<Value> = arr(get(st, "extract"))
                        .iter()
                        .map(|x| {
                            let x = Some(x);
                            json!({
                                "from": or_str(get(x, "from"), "body"),
                                "path": or_str(get(x, "path"), ""),
                                "var": or_str(get(x, "var"), ""),
                                "scope": if is_str(get(x, "scope"), "env") { "env" } else { "runtime" },
                            })
                        })
                        .collect();
                    let delay = js_number(get(st, "delayMs"));
                    json!({
                        "id": js_string(Some(&or(get(st, "id"), json!(format!("st{}_{}", i, j))))),
                        "reqPath": or(req, Value::Null),
                        "reqId": req_id.filter(|v| truthy(Some(v))).unwrap_or(Value::Null),
                        "expectStatus": match get(st, "expectStatus") { None => String::new(), x => js_string(x) },
                        "delayMs": if delay.is_nan() || delay == 0.0 { json!(0) } else { num_value(delay) },
                        "enabled": not_false(get(st, "enabled")),
                        "extract": extract,
                    })
                })
                .collect();
            json!({
                "id": js_string(Some(&or(get(s, "id"), json!(format!("scn{}{}", now36, i))))),
                "name": js_string(Some(&or(get(s, "name"), json!(format!("Skenario {}", i + 1))))),
                "stopOnFail": not_false(get(s, "stopOnFail")),
                "steps": steps,
            })
        })
        .collect()
}

fn to_base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut v = vec![];
    while n > 0 {
        v.push(D[(n % 36) as usize]);
        n /= 36;
    }
    v.reverse();
    String::from_utf8(v).unwrap()
}
