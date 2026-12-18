//! Postman Collection v2.0 / v2.1.

use super::common::*;
use super::jsutil::*;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

/// `String(pmGet(list, key))`
fn pm_get(list: Option<&Value>, key: &str) -> String {
    match list {
        Some(Value::Array(a)) => match a.iter().find(|x| is_str(x.get("key"), key)) {
            Some(f) => js_string(f.get("value")),
            None => String::new(),
        },
        _ => match get(list, key) {
            Some(v) if !v.is_null() => js_string(Some(v)),
            _ => String::new(),
        },
    }
}

fn pm_auth(a: Option<&Value>) -> Option<Value> {
    if !truthy(a) || !truthy(get(a, "type")) {
        return None;
    }
    let t = get(a, "type").and_then(Value::as_str).unwrap_or("");
    Some(match t {
        "noauth" => json!({ "type": "none" }),
        "bearer" => json!({ "type": "bearer", "token": pm_get(get(a, "bearer"), "token") }),
        "basic" => json!({ "type": "basic", "username": pm_get(get(a, "basic"), "username"), "password": pm_get(get(a, "basic"), "password") }),
        "apikey" => {
            let ak = get(a, "apikey");
            json!({ "type": "apikey", "key": pm_get(ak, "key"), "value": pm_get(ak, "value"), "in": if pm_get(ak, "in") == "query" { "query" } else { "header" } })
        }
        _ => json!({ "type": "none" }),
    })
}

fn pm_script(events: Option<&Value>, listen: &str) -> String {
    let parts: Vec<String> = arr(events)
        .iter()
        .filter(|e| is_str(e.get("listen"), listen) && truthy(e.get("script")))
        .map(|e| {
            let exec = or(get(e.get("script"), "exec"), json!([]));
            join_values(&concat_list(Some(&exec)), "\n")
        })
        .collect();
    js_trim(&parts.join("\n")).to_string()
}

fn pm_url(u: Option<&Value>) -> String {
    if !truthy(u) {
        return String::new();
    }
    if let Some(Value::String(s)) = u {
        return s.clone();
    }
    if truthy(get(u, "raw")) {
        return js_string(get(u, "raw"));
    }
    let host = join_values(&concat_list(Some(&or(get(u, "host"), json!([])))), ".");
    let p = join_values(&concat_list(Some(&or(get(u, "path"), json!([])))), "/");
    let q = arr(get(u, "query"))
        .iter()
        .filter(|x| !truthy(x.get("disabled")))
        .map(|x| {
            let v = x.get("value");
            format!("{}={}", js_string(x.get("key")), if nullish(v) { String::new() } else { js_string(v) })
        })
        .collect::<Vec<_>>()
        .join("&");
    let proto = get(u, "protocol");
    format!(
        "{}{}{}{}",
        if truthy(proto) { format!("{}://", js_string(proto)) } else { String::new() },
        host,
        if p.is_empty() { String::new() } else { format!("/{}", p) },
        if q.is_empty() { String::new() } else { format!("?{}", q) }
    )
}

fn pm_item(it: &Value) -> Value {
    let io = Some(it);
    if let Some(Value::Array(children)) = it.get("item") {
        let items: Vec<Value> = children.iter().map(pm_item).collect();
        let mut f = new_folder(&props(vec![("name", it.get("name").cloned()), ("items", Some(Value::Array(items)))]));
        if let Some(a) = pm_auth(it.get("auth")) {
            set(&mut f, "auth", a);
        }
        set(&mut f, "preScript", json!(pm_script(it.get("event"), "prerequest")));
        set(&mut f, "tests", json!(pm_script(it.get("event"), "test")));
        if let Some(Value::String(d)) = it.get("description") {
            set(&mut f, "docs", json!(d));
        }
        return f;
    }
    let rq: Value = match get(io, "request") {
        Some(Value::String(s)) => json!({ "url": s, "method": "GET" }),
        x => or(x, json!({})),
    };
    let rqo = Some(&rq);
    let rurl = get(rqo, "url");
    let url = pm_url(rurl);
    let mut r = new_request(&props(vec![
        ("name", get(io, "name").cloned()),
        ("method", Some(or_str(get(rqo, "method"), "GET"))),
        ("url", Some(json!(url))),
    ]));
    let mut params = params_from_url(&url);
    if truthy(rurl) {
        if let Some(Value::Array(q)) = get(rurl, "query") {
            for x in q {
                if truthy(x.get("disabled")) {
                    params.push(kv(x.get("key"), x.get("value"), false));
                }
            }
        }
    }
    set(&mut r, "params", Value::Array(params));
    let pp = match get(rurl, "variable") {
        Some(Value::Array(v)) if truthy(rurl) => v.iter().map(|x| kv(x.get("key"), x.get("value"), true)).collect(),
        _ => path_params_from_url(&url),
    };
    set(&mut r, "pathParams", Value::Array(pp));
    let headers: Vec<Value> = arr(get(rqo, "header"))
        .iter()
        .map(|x| kv(x.get("key"), x.get("value"), !truthy(x.get("disabled"))))
        .collect();
    set(&mut r, "headers", Value::Array(headers));
    let b = get(rqo, "body");
    let mode = get(b, "mode");
    if truthy(b) && is_str(mode, "raw") {
        let lang = js_string(Some(&or_str(get(get(get(b, "options"), "raw"), "language"), "")));
        let raw = or_str(get(b, "raw"), "");
        static RE: OnceLock<Regex> = OnceLock::new();
        let looks_json = re(r"^\s*[\[{]", &RE).is_match(&js_string(Some(&raw)));
        let m = if lang == "json" || (lang.is_empty() && looks_json) {
            "json"
        } else if lang == "xml" {
            "xml"
        } else {
            "text"
        };
        set(&mut r, "body", json!({ "mode": m, "content": raw, "form": [] }));
    } else if truthy(b) && is_str(mode, "urlencoded") {
        let form: Vec<Value> = arr(get(b, "urlencoded"))
            .iter()
            .map(|x| kv(x.get("key"), x.get("value"), !truthy(x.get("disabled"))))
            .collect();
        set(&mut r, "body", json!({ "mode": "form", "content": "", "form": form }));
    } else if truthy(b) && is_str(mode, "formdata") {
        let form: Vec<Value> = arr(get(b, "formdata"))
            .iter()
            .map(|x| {
                let en = !truthy(x.get("disabled"));
                if is_str(x.get("type"), "file") {
                    let first = concat_list(Some(&or_str(x.get("src"), ""))).into_iter().next();
                    let s = js_string(Some(&or(first.as_ref(), json!(""))));
                    let name = s.rsplit(['\\', '/']).next().unwrap_or("").to_string();
                    extend(kv(x.get("key"), Some(&json!("")), en), vec![("type", json!("file")), ("fileName", json!(name))])
                } else {
                    extend(kv(x.get("key"), x.get("value"), en), vec![("type", json!("text"))])
                }
            })
            .collect();
        set(&mut r, "body", json!({ "mode": "multipart", "content": "", "form": form }));
    } else if truthy(b) && is_str(mode, "graphql") && truthy(get(b, "graphql")) {
        let g = get(b, "graphql");
        let gv = get(g, "variables");
        let variables = match gv {
            Some(Value::String(s)) => json_parse(if s.is_empty() { "{}" } else { s }).unwrap_or_else(|_| json!({})),
            x => or(x, json!({})),
        };
        let mut o = Map::new();
        o.insert("query".into(), or_str(get(g, "query"), ""));
        o.insert("variables".into(), variables);
        set(&mut r, "body", json!({ "mode": "json", "content": js_stringify(&Value::Object(o), true), "form": [] }));
    }
    if let Some(a) = pm_auth(get(rqo, "auth")) {
        set(&mut r, "auth", a);
    }
    set(&mut r, "preScript", json!(pm_script(get(io, "event"), "prerequest")));
    set(&mut r, "tests", json!(pm_script(get(io, "event"), "test")));
    let desc = get(rqo, "description");
    let docs = match desc {
        Some(Value::String(s)) => json!(s),
        _ => {
            if truthy(desc) {
                or_str(get(desc, "content"), "")
            } else {
                json!("")
            }
        }
    };
    set(&mut r, "docs", docs);
    r
}

pub fn from_postman(pc: &Value) -> Value {
    let po = Some(pc);
    let vars: Vec<Value> = arr(get(po, "variable"))
        .iter()
        .map(|v| kv(v.get("key"), v.get("value"), !truthy(v.get("disabled"))))
        .collect();
    let mut col = new_collection(&json!({
        "name": or_str(get(get(po, "info"), "name"), "Postman Collection"),
        "vars": vars,
    }));
    let mut auth = pm_auth(get(po, "auth")).unwrap_or_else(|| json!({ "type": "none" }));
    if is_str(auth.get("type"), "inherit") {
        auth = json!({ "type": "none" });
    }
    set(&mut col, "auth", auth);
    set(&mut col, "preScript", json!(pm_script(get(po, "event"), "prerequest")));
    set(&mut col, "tests", json!(pm_script(get(po, "event"), "test")));
    let items: Vec<Value> = arr(get(po, "item")).iter().map(pm_item).collect();
    set(&mut col, "items", Value::Array(items));
    col
}
