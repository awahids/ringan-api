//! Bruno JSON export: import (`fromBrunoJson`) and export (`toBrunoJson`).

use super::common::*;
use super::jsutil::*;
use crate::util::uid;
use rand::RngCore;
use serde_json::{json, Map, Value};

fn bj_kv(list: Option<&Value>) -> Vec<Value> {
    arr(list)
        .iter()
        .map(|x| kv(x.get("name"), x.get("value"), not_false(x.get("enabled"))))
        .collect()
}

fn bj_auth(a: Option<&Value>, dflt: &str) -> Value {
    if !truthy(a) || !truthy(get(a, "mode")) {
        return json!({ "type": dflt });
    }
    let mode = get(a, "mode").and_then(Value::as_str).unwrap_or("");
    let sub = |k: &str, f: &str| or_str(get(get(a, k), f), "");
    match mode {
        "bearer" => json!({ "type": "bearer", "token": sub("bearer", "token") }),
        "basic" => json!({ "type": "basic", "username": sub("basic", "username"), "password": sub("basic", "password") }),
        "apikey" => json!({
            "type": "apikey",
            "key": sub("apikey", "key"),
            "value": sub("apikey", "value"),
            "in": if is_str(get(get(a, "apikey"), "placement"), "queryparams") { "query" } else { "header" },
        }),
        "inherit" => json!({ "type": if dflt == "none" { "none" } else { "inherit" } }),
        _ => json!({ "type": "none" }),
    }
}

fn file_name_of(v: Option<&Value>) -> String {
    let list = concat_list(Some(&or(v, json!([]))));
    match list.first() {
        Some(x) if truthy(Some(x)) => {
            let s = js_string(Some(x));
            s.rsplit(['\\', '/']).next().unwrap_or("").to_string()
        }
        _ => String::new(),
    }
}

fn bj_item(it: &Value) -> Option<Value> {
    let it_o = Some(it);
    if is_str(get(it_o, "type"), "folder") {
        let items: Vec<Value> = arr(get(it_o, "items")).iter().filter_map(bj_item).collect();
        let mut f = new_folder(&props(vec![("name", get(it_o, "name").cloned()), ("items", Some(Value::Array(items)))]));
        let root = get(it_o, "root");
        let seq = or(get(it_o, "seq"), or(get(get(root, "meta"), "seq"), json!(0)));
        // `it.root && it.root.meta && it.root.meta.seq`: a falsy root/meta short-circuits to that value, then `|| 0`.
        set(&mut f, "seq", seq);
        let fr = get(root, "request");
        if truthy(fr) {
            set(&mut f, "headers", Value::Array(bj_kv(get(fr, "headers"))));
            set(&mut f, "auth", bj_auth(get(fr, "auth"), "inherit"));
            set(&mut f, "preScript", or_str(get(get(fr, "script"), "req"), ""));
            set(&mut f, "postScript", or_str(get(get(fr, "script"), "res"), ""));
            set(&mut f, "tests", or_str(get(fr, "tests"), ""));
        }
        if truthy(get(root, "docs")) {
            set(&mut f, "docs", get(root, "docs").unwrap().clone());
        }
        return Some(f);
    }
    let ty = js_string(Some(&or_str(get(it_o, "type"), "")));
    if !ty.contains("http-request") && !ty.contains("graphql-request") {
        return None;
    }
    let empty = json!({});
    let q = if truthy(get(it_o, "request")) { get(it_o, "request").unwrap() } else { &empty };
    let q_o = Some(q);
    let mut r = new_request(&props(vec![
        ("name", get(it_o, "name").cloned()),
        ("method", get(q_o, "method").cloned()),
        ("url", get(q_o, "url").cloned()),
    ]));
    set(&mut r, "seq", or(get(it_o, "seq"), json!(0)));
    let params = arr(get(q_o, "params"));
    let query: Vec<Value> = params.iter().filter(|p| !is_str(p.get("type"), "path")).cloned().collect();
    let path: Vec<Value> = params.iter().filter(|p| is_str(p.get("type"), "path")).cloned().collect();
    set(&mut r, "params", Value::Array(bj_kv(Some(&Value::Array(query)))));
    let mut pp = bj_kv(Some(&Value::Array(path)));
    if pp.is_empty() {
        pp = path_params_from_url(&js_string(r.get("url")));
    }
    set(&mut r, "pathParams", Value::Array(pp));
    set(&mut r, "headers", Value::Array(bj_kv(get(q_o, "headers"))));
    let b = get(q_o, "body");
    let content = |k: &str| or_str(get(b, k), "");
    let body = match get(b, "mode").and_then(Value::as_str) {
        Some("json") => Some(json!({ "mode": "json", "content": content("json"), "form": [] })),
        Some("text") => Some(json!({ "mode": "text", "content": content("text"), "form": [] })),
        Some("xml") => Some(json!({ "mode": "xml", "content": content("xml"), "form": [] })),
        Some("formUrlEncoded") => Some(json!({ "mode": "form", "content": "", "form": bj_kv(get(b, "formUrlEncoded")) })),
        Some("multipartForm") => {
            let form: Vec<Value> = arr(get(b, "multipartForm"))
                .iter()
                .map(|x| {
                    let en = not_false(x.get("enabled"));
                    if is_str(x.get("type"), "file") {
                        extend(kv(x.get("name"), Some(&json!("")), en), vec![("type", json!("file")), ("fileName", json!(file_name_of(x.get("value"))))])
                    } else {
                        extend(kv(x.get("name"), x.get("value"), en), vec![("type", json!("text"))])
                    }
                })
                .collect();
            Some(json!({ "mode": "multipart", "content": "", "form": form }))
        }
        Some("graphql") => {
            let g = get(b, "graphql");
            let vtext = js_string(Some(&or_str(get(g, "variables"), "{}")));
            let variables = json_parse(&vtext).unwrap_or_else(|_| json!({}));
            let mut o = Map::new();
            o.insert("query".into(), or_str(get(g, "query"), ""));
            o.insert("variables".into(), variables);
            Some(json!({ "mode": "json", "content": js_stringify(&Value::Object(o), true), "form": [] }))
        }
        _ => None,
    };
    if let Some(body) = body {
        set(&mut r, "body", body);
    }
    set(&mut r, "auth", bj_auth(get(q_o, "auth"), "inherit"));
    set(&mut r, "vars", Value::Array(bj_kv(get(get(q_o, "vars"), "req"))));
    set(&mut r, "preScript", or_str(get(get(q_o, "script"), "req"), ""));
    let res = or_str(get(get(q_o, "script"), "res"), "");
    let post = join_truthy(&[post_vars_script(&bj_kv(get(get(q_o, "vars"), "res"))), if truthy(Some(&res)) { js_string(Some(&res)) } else { String::new() }], "\n");
    set(&mut r, "postScript", json!(post));
    set(&mut r, "tests", or_str(get(q_o, "tests"), ""));
    let asserts: Vec<Value> = arr(get(q_o, "assertions"))
        .iter()
        .map(|a| kv(a.get("name"), a.get("value"), not_false(a.get("enabled"))))
        .collect();
    set(&mut r, "asserts", Value::Array(asserts));
    set(&mut r, "docs", or_str(get(q_o, "docs"), ""));
    Some(r)
}

pub fn from_bruno_json(j: &Value) -> Value {
    let jo = Some(j);
    let mut col = new_collection(&json!({ "name": or_str(get(jo, "name"), "Bruno Collection") }));
    let root = get(get(jo, "root"), "request").filter(|v| truthy(Some(v)));
    set(&mut col, "headers", Value::Array(bj_kv(get(root, "headers"))));
    set(&mut col, "auth", bj_auth(get(root, "auth"), "none"));
    set(&mut col, "vars", Value::Array(bj_kv(get(get(root, "vars"), "req"))));
    set(&mut col, "preScript", or_str(get(get(root, "script"), "req"), ""));
    set(&mut col, "postScript", or_str(get(get(root, "script"), "res"), ""));
    set(&mut col, "tests", or_str(get(root, "tests"), ""));
    let envs: Vec<Value> = arr(get(jo, "environments"))
        .iter()
        .map(|e| {
            let vars: Vec<Value> = arr(e.get("variables"))
                .iter()
                .map(|v| {
                    let row = kv(v.get("name"), v.get("value"), not_false(v.get("enabled")));
                    if truthy(v.get("secret")) {
                        extend(row, vec![("secret", json!(true))])
                    } else {
                        row
                    }
                })
                .collect();
            json!({ "id": uid(), "name": or_str(e.get("name"), "env"), "vars": vars })
        })
        .collect();
    if let Some(first) = envs.first() {
        let id = first["id"].clone();
        set(&mut col, "environments", Value::Array(envs));
        set(&mut col, "activeEnvId", id);
    }
    let items: Vec<Value> = arr(get(jo, "items")).iter().filter_map(bj_item).collect();
    set(&mut col, "items", Value::Array(items));
    sort_tree(&mut col);
    col
}

fn bruno_uid() -> String {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut bytes = [0u8; 21];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| A[(*b as usize) % A.len()] as char).collect()
}

/// Inserts `v` unless it is undefined (JSON.stringify drops undefined properties).
fn put(m: &mut Map<String, Value>, k: &str, v: Option<&Value>) {
    if let Some(v) = v {
        m.insert(k.to_string(), v.clone());
    }
}

fn kv_out(list: Option<&Value>, extra: Option<&str>) -> Vec<Value> {
    arr(list)
        .iter()
        .filter(|x| truthy(x.get("key")))
        .map(|x| {
            let mut m = Map::new();
            m.insert("uid".into(), json!(bruno_uid()));
            put(&mut m, "name", x.get("key"));
            put(&mut m, "value", x.get("value"));
            m.insert("enabled".into(), json!(not_false(x.get("enabled"))));
            if let Some(t) = extra {
                m.insert("type".into(), json!(t));
            }
            Value::Object(m)
        })
        .collect()
}

fn auth_out(a: Option<&Value>) -> Value {
    let none = json!({ "type": "none" });
    let a = if truthy(a) { a } else { Some(&none) };
    let mut o = Map::new();
    put(&mut o, "mode", get(a, "type"));
    let s = |k: &str| or_str(get(a, k), "");
    if is_str(get(a, "type"), "bearer") {
        o.insert("bearer".into(), json!({ "token": s("token") }));
    }
    if is_str(get(a, "type"), "basic") {
        o.insert("basic".into(), json!({ "username": s("username"), "password": s("password") }));
    }
    if is_str(get(a, "type"), "apikey") {
        o.insert(
            "apikey".into(),
            json!({ "key": s("key"), "value": s("value"), "placement": if is_str(get(a, "in"), "query") { "queryparams" } else { "header" } }),
        );
    }
    Value::Object(o)
}

fn body_out(b: &Value) -> Value {
    let bo = Some(b);
    let mode = get(bo, "mode");
    let mstr = js_string(mode);
    let is = |m: &str| is_str(mode, m);
    let mapped = match (mode.is_some(), mstr.as_str()) {
        (true, "none") => "none",
        (true, "json") => "json",
        (true, "text") => "text",
        (true, "xml") => "xml",
        (true, "form") => "formUrlEncoded",
        (true, "multipart") => "multipartForm",
        _ => "none",
    };
    let mut o = Map::new();
    o.insert("mode".into(), json!(mapped));
    for (k, m) in [("json", "json"), ("text", "text"), ("xml", "xml")] {
        if is(m) {
            put(&mut o, k, get(bo, "content"));
        } else {
            o.insert(k.into(), Value::Null);
        }
    }
    o.insert("formUrlEncoded".into(), Value::Array(if is("form") { kv_out(get(bo, "form"), None) } else { vec![] }));
    let mp: Vec<Value> = if is("multipart") {
        arr(get(bo, "form"))
            .iter()
            .filter(|x| truthy(x.get("key")))
            .map(|x| {
                let file = is_str(x.get("type"), "file");
                let mut m = Map::new();
                m.insert("uid".into(), json!(bruno_uid()));
                m.insert("type".into(), json!(if file { "file" } else { "text" }));
                put(&mut m, "name", x.get("key"));
                if file {
                    m.insert("value".into(), json!([]));
                } else {
                    put(&mut m, "value", x.get("value"));
                }
                m.insert("enabled".into(), json!(not_false(x.get("enabled"))));
                Value::Object(m)
            })
            .collect()
    } else {
        vec![]
    };
    o.insert("multipartForm".into(), Value::Array(mp));
    Value::Object(o)
}

fn script_obj(it: &Value) -> Value {
    json!({ "req": or_str(it.get("preScript"), ""), "res": or_str(it.get("postScript"), "") })
}

fn item_out(it: &Value, i: usize) -> Value {
    let mut m = Map::new();
    m.insert("uid".into(), json!(bruno_uid()));
    put(&mut m, "name", it.get("name"));
    if is_str(it.get("type"), "folder") {
        m.insert("type".into(), json!("folder"));
        m.insert("seq".into(), json!(i + 1));
        m.insert(
            "root".into(),
            json!({
                "request": {
                    "headers": kv_out(it.get("headers"), None),
                    "auth": auth_out(it.get("auth")),
                    "script": script_obj(it),
                    "tests": or_str(it.get("tests"), ""),
                },
                "docs": or_str(it.get("docs"), ""),
            }),
        );
        let items: Vec<Value> = arr(it.get("items")).iter().enumerate().map(|(i, x)| item_out(x, i)).collect();
        m.insert("items".into(), Value::Array(items));
        return Value::Object(m);
    }
    m.insert("type".into(), json!("http-request"));
    m.insert("seq".into(), json!(i + 1));
    let mut q = Map::new();
    put(&mut q, "url", it.get("url"));
    put(&mut q, "method", it.get("method"));
    q.insert("headers".into(), Value::Array(kv_out(it.get("headers"), None)));
    let mut params = kv_out(it.get("params"), Some("query"));
    params.extend(kv_out(it.get("pathParams"), Some("path")));
    q.insert("params".into(), Value::Array(params));
    let none = json!({ "mode": "none" });
    q.insert("body".into(), body_out(if truthy(it.get("body")) { it.get("body").unwrap() } else { &none }));
    q.insert("auth".into(), auth_out(it.get("auth")));
    q.insert("script".into(), script_obj(it));
    q.insert("vars".into(), json!({ "req": kv_out(it.get("vars"), None), "res": [] }));
    q.insert("assertions".into(), Value::Array(kv_out(it.get("asserts"), None)));
    q.insert("tests".into(), or_str(it.get("tests"), ""));
    q.insert("docs".into(), or_str(it.get("docs"), ""));
    m.insert("request".into(), Value::Object(q));
    Value::Object(m)
}

/// lib/importers.js `toBrunoJson`: a Bruno collection JSON export of a Ringan collection.
pub fn to_bruno_json(col: &Value) -> Value {
    let mut out = Map::new();
    put(&mut out, "name", col.get("name"));
    out.insert("version".into(), json!("1"));
    let items: Vec<Value> = arr(col.get("items")).iter().enumerate().map(|(i, x)| item_out(x, i)).collect();
    out.insert("items".into(), Value::Array(items));
    let envs: Vec<Value> = arr(col.get("environments"))
        .iter()
        .map(|e| {
            let vars: Vec<Value> = arr(e.get("vars"))
                .iter()
                .filter(|v| truthy(v.get("key")))
                .map(|v| {
                    let secret = truthy(v.get("secret"));
                    let mut m = Map::new();
                    m.insert("uid".into(), json!(bruno_uid()));
                    put(&mut m, "name", v.get("key"));
                    if secret {
                        m.insert("value".into(), json!(""));
                    } else {
                        put(&mut m, "value", v.get("value"));
                    }
                    m.insert("enabled".into(), json!(not_false(v.get("enabled"))));
                    m.insert("secret".into(), json!(secret));
                    m.insert("type".into(), json!("text"));
                    Value::Object(m)
                })
                .collect();
            let mut m = Map::new();
            m.insert("uid".into(), json!(bruno_uid()));
            put(&mut m, "name", e.get("name"));
            m.insert("variables".into(), Value::Array(vars));
            Value::Object(m)
        })
        .collect();
    out.insert("environments".into(), Value::Array(envs));
    out.insert(
        "root".into(),
        json!({
            "request": {
                "headers": kv_out(col.get("headers"), None),
                "auth": auth_out(col.get("auth")),
                "vars": { "req": kv_out(col.get("vars"), None) },
                "script": script_obj(col),
                "tests": or_str(col.get("tests"), ""),
            }
        }),
    );
    let mut cfg = Map::new();
    cfg.insert("version".into(), json!("1"));
    put(&mut cfg, "name", col.get("name"));
    cfg.insert("type".into(), json!("collection"));
    cfg.insert("ignore".into(), json!(["node_modules", ".git"]));
    out.insert("brunoConfig".into(), Value::Object(cfg));
    Value::Object(out)
}
