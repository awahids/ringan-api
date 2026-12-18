//! Model builders shared by the importers (newRequest / newFolder / newCollection, kv, sortTree, ...).

use super::jsutil::*;
use crate::util::uid;
use regex::Regex;
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::sync::OnceLock;

/// `kv(key, value, enabled)` from lib/importers.js (enabled already resolved as `enabled !== false`).
pub fn kv(key: Option<&Value>, value: Option<&Value>, enabled: bool) -> Value {
    let k = if nullish(key) { String::new() } else { js_string(key) };
    let v = match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(x @ (Value::Object(_) | Value::Array(_))) => js_stringify(x, false),
        other => js_string(other),
    };
    let mut m = Map::new();
    m.insert("key".into(), Value::String(k));
    m.insert("value".into(), Value::String(v));
    m.insert("enabled".into(), Value::Bool(enabled));
    Value::Object(m)
}
pub fn kv_s(key: &str, value: &str, enabled: bool) -> Value {
    json!({ "key": key, "value": value, "enabled": enabled })
}
/// `Object.assign(row, extra)`.
pub fn extend(mut row: Value, extra: Vec<(&str, Value)>) -> Value {
    let m = row.as_object_mut().expect("object");
    for (k, v) in extra {
        m.insert(k.to_string(), v);
    }
    row
}
/// `x !== false`
pub fn not_false(v: Option<&Value>) -> bool {
    v != Some(&Value::Bool(false))
}
/// Object literal from optional properties (None = property left undefined).
pub fn props(pairs: Vec<(&str, Option<Value>)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        if let Some(v) = v {
            m.insert(k.to_string(), v);
        }
    }
    Value::Object(m)
}
/// `Object.assign(base, over || {})`.
fn assign(mut base: Value, over: Option<&Value>) -> Value {
    if let (Some(Value::Object(o)), Some(m)) = (over, base.as_object_mut()) {
        for (k, v) in o {
            m.insert(k.clone(), v.clone());
        }
    }
    base
}
pub fn set(v: &mut Value, k: &str, x: Value) {
    if let Some(m) = v.as_object_mut() {
        m.insert(k.to_string(), x);
    }
}

pub fn new_request(p: &Value) -> Value {
    let g = |k: &str| p.get(k);
    let mut m = Map::new();
    m.insert("id".into(), Value::String(uid()));
    m.insert("type".into(), json!("request"));
    m.insert("name".into(), or_str(g("name"), "Untitled"));
    m.insert("method".into(), Value::String(js_string(Some(&or_str(g("method"), "GET"))).to_uppercase()));
    m.insert("url".into(), or_str(g("url"), ""));
    m.insert("params".into(), or(g("params"), json!([])));
    m.insert("pathParams".into(), or(g("pathParams"), json!([])));
    m.insert("headers".into(), or(g("headers"), json!([])));
    m.insert("body".into(), assign(json!({ "mode": "none", "content": "", "form": [] }), g("body")));
    m.insert("auth".into(), assign(json!({ "type": "inherit" }), g("auth")));
    m.insert("vars".into(), or(g("vars"), json!([])));
    m.insert("preScript".into(), or_str(g("preScript"), ""));
    m.insert("postScript".into(), or_str(g("postScript"), ""));
    m.insert("tests".into(), or_str(g("tests"), ""));
    m.insert("asserts".into(), or(g("asserts"), json!([])));
    m.insert("docs".into(), or_str(g("docs"), ""));
    Value::Object(m)
}

pub fn new_folder(p: &Value) -> Value {
    let g = |k: &str| p.get(k);
    let mut m = Map::new();
    m.insert("id".into(), Value::String(uid()));
    m.insert("type".into(), json!("folder"));
    m.insert("name".into(), or_str(g("name"), "Folder"));
    m.insert("items".into(), or(g("items"), json!([])));
    m.insert("headers".into(), or(g("headers"), json!([])));
    m.insert("auth".into(), assign(json!({ "type": "inherit" }), g("auth")));
    m.insert("preScript".into(), or_str(g("preScript"), ""));
    m.insert("postScript".into(), or_str(g("postScript"), ""));
    m.insert("tests".into(), or_str(g("tests"), ""));
    m.insert("docs".into(), or_str(g("docs"), ""));
    Value::Object(m)
}

pub fn new_collection(p: &Value) -> Value {
    let g = |k: &str| p.get(k);
    let mut m = Map::new();
    m.insert("id".into(), Value::String(uid()));
    m.insert("name".into(), or_str(g("name"), "Collection"));
    m.insert("items".into(), or(g("items"), json!([])));
    m.insert("headers".into(), or(g("headers"), json!([])));
    m.insert("auth".into(), assign(json!({ "type": "none" }), g("auth")));
    m.insert("vars".into(), or(g("vars"), json!([])));
    m.insert("preScript".into(), or_str(g("preScript"), ""));
    m.insert("postScript".into(), or_str(g("postScript"), ""));
    m.insert("tests".into(), or_str(g("tests"), ""));
    m.insert("docs".into(), or_str(g("docs"), ""));
    m.insert("environments".into(), or(g("environments"), json!([])));
    m.insert("activeEnvId".into(), or(g("activeEnvId"), Value::Null));
    m.insert("source".into(), or(g("source"), Value::Null));
    Value::Object(m)
}

pub fn params_from_url(url: &str) -> Vec<Value> {
    let Some(qi) = url.find('?') else { return vec![] };
    let q = url[qi + 1..].split('#').next().unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.find('=') {
            None => kv_s(p, "", true),
            Some(i) => kv_s(&p[..i], &p[i + 1..], true),
        })
        .collect()
}

pub fn path_params_from_url(url: &str) -> Vec<Value> {
    static R: OnceLock<Regex> = OnceLock::new();
    let re = R.get_or_init(|| Regex::new(r"/:([A-Za-z_][A-Za-z0-9_-]*)").unwrap());
    let base = url.split('?').next().unwrap_or("");
    re.captures_iter(base).map(|c| kv_s(&c[1], "", true)).collect()
}

/// sortTree: folders first, then by `seq`, then by name; removes `seq` from the items.
pub fn sort_tree(node: &mut Value) {
    let Some(Value::Array(items)) = node.get_mut("items") else { return };
    let key = |it: &Value| -> (bool, f64, String) {
        let s = js_number(Some(&or(it.get("seq"), json!(0))));
        (
            is_str(it.get("type"), "folder"),
            if s.is_nan() { 0.0 } else { s },
            js_string(it.get("name")),
        )
    };
    items.sort_by(|a, b| {
        let (fa, sa, na) = key(a);
        let (fb, sb, nb) = key(b);
        if fa != fb {
            return if fa { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal).then_with(|| locale_compare(&na, &nb))
    });
    for it in items.iter_mut() {
        if is_str(it.get("type"), "folder") {
            sort_tree(it);
        }
        if let Some(m) = it.as_object_mut() {
            m.shift_remove("seq");
        }
    }
}

pub fn post_vars_script(list: &[Value]) -> String {
    list.iter()
        .filter(|v| truthy(v.get("enabled")) && truthy(v.get("key")) && truthy(v.get("value")))
        .map(|v| {
            format!(
                "bru.setVar({}, (() => {{ try {{ return {}; }} catch (e) {{ return undefined; }} }})());",
                js_stringify(v.get("key").unwrap(), false),
                js_string(v.get("value"))
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `[a, b].filter(Boolean).join('\n')`
pub fn join_truthy(parts: &[String], sep: &str) -> String {
    parts.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(sep)
}

/// Stable hash of a request body (lib/importers.js `bodyHash`).
pub fn body_hash(body: &Value) -> String {
    let dflt = json!({ "mode": "none" });
    let b = if truthy(Some(body)) { body } else { &dflt };
    let form: Vec<Value> = arr(b.get("form"))
        .iter()
        .map(|f| {
            json!([
                f.get("key").cloned().unwrap_or(Value::Null),
                f.get("value").cloned().unwrap_or(Value::Null),
                or_str(f.get("type"), "text")
            ])
        })
        .collect();
    let a = json!([or_str(b.get("mode"), "none"), or_str(b.get("content"), ""), form]);
    let mut h = Sha1::new();
    h.update(js_stringify(&a, false).as_bytes());
    hex::encode(h.finalize())[..16].to_string()
}

pub fn re(pat: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}
