//! Helpers shared by every module. Collections are `serde_json::Value`s with exactly the
//! shape the app and the Node libraries use (see lib/importers.js newRequest/newFolder/newCollection),
//! so the same data can be read from and written to the app's store.json.
#![allow(dead_code)]

use serde_json::{json, Map, Value};

/// Random id like `crypto.randomUUID()`.
pub fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// JS `String(x)` for the values we meet in collections.
pub fn js_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => num_str(n),
        other => other.to_string(),
    }
}

/// Number formatting like JavaScript (1.0 -> "1").
pub fn num_str(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    let f = n.as_f64().unwrap_or(0.0);
    if f.fract() == 0.0 && f.abs() < 1e21 {
        format!("{}", f as i64)
    } else {
        format!("{}", f)
    }
}

/// `kv(key, value, enabled)` row. Non-string values are stored like the JS version
/// (objects as JSON, others via String()).
pub fn kv(key: &str, value: &Value, enabled: bool) -> Value {
    let v = match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Object(_) | Value::Array(_) => value.to_string(),
        other => js_str(other),
    };
    json!({ "key": key, "value": v, "enabled": enabled })
}
pub fn kvs(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": value, "enabled": true })
}

/// `x.enabled !== false && x.key`
pub fn on(x: &Value) -> bool {
    x.get("enabled") != Some(&Value::Bool(false)) && !str_of(x, "key").is_empty()
}

pub fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
pub fn arr_of<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[])
}
pub fn obj_mut<'a>(v: &'a mut Value) -> &'a mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().unwrap()
}
/// Mutable array at `v[k]`, created when missing.
pub fn arr_mut<'a>(v: &'a mut Value, k: &str) -> &'a mut Vec<Value> {
    let o = obj_mut(v);
    let e = o.entry(k.to_string()).or_insert_with(|| Value::Array(vec![]));
    if !e.is_array() {
        *e = Value::Array(vec![]);
    }
    e.as_array_mut().unwrap()
}

/// Visits every request with its ancestor folders (outer to inner).
pub fn each_request<'a>(items: &'a [Value], f: &mut dyn FnMut(&'a Value, &[&'a Value])) {
    fn walk<'a>(items: &'a [Value], anc: &mut Vec<&'a Value>, f: &mut dyn FnMut(&'a Value, &[&'a Value])) {
        for it in items {
            if str_of(it, "type") == "folder" {
                anc.push(it);
                walk(arr_of(it, "items"), anc, f);
                anc.pop();
            } else {
                f(it, anc);
            }
        }
    }
    walk(items, &mut vec![], f);
}

/// Number of requests in a tree.
pub fn count_requests(items: &[Value]) -> usize {
    let mut n = 0;
    each_request(items, &mut |_, _| n += 1);
    n
}

/// Active environment of a collection.
pub fn active_env(col: &Value) -> Option<&Value> {
    let id = col.get("activeEnvId")?.as_str()?;
    arr_of(col, "environments").iter().find(|e| str_of(e, "id") == id)
}

/// Same escaping as JavaScript `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
    const SET: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~')
        .remove(b'*').remove(b'\'').remove(b'(').remove(b')');
    utf8_percent_encode(s, SET).to_string()
}
/// `decodeURIComponent`, returning the input unchanged when it is not valid.
pub fn safe_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8()
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| s.to_string())
}

/// `JSON.stringify(v, null, 2)`.
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// ISO timestamp like `new Date().toISOString()`.
pub fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
