//! Small helpers that reproduce JavaScript semantics (truthiness, String(), Number(),
//! JSON.stringify, object key order, localeCompare, decodeURIComponent) on `serde_json::Value`s,
//! so the importers produce exactly what lib/importers.js produces.
#![allow(dead_code)]

use serde_json::{Map, Number, Value};
use std::cmp::Ordering;

/// JS `\s` / String.prototype.trim whitespace.
pub fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}
pub fn js_trim_start(s: &str) -> &str {
    s.trim_start_matches(is_js_ws)
}
pub fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_ws)
}

/// `v[k]` for objects (undefined for anything else).
pub fn get<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    v?.as_object()?.get(k)
}
/// Property access that also understands array indexes (`arr["0"]`).
pub fn prop<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    match v? {
        Value::Object(m) => m.get(k),
        Value::Array(a) => {
            if is_index_key(k) {
                a.get(k.parse::<usize>().ok()?)
            } else {
                None
            }
        }
        _ => None,
    }
}
pub fn get_str<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a str> {
    get(v, k)?.as_str()
}
/// `x === "lit"`.
pub fn is_str(v: Option<&Value>, lit: &str) -> bool {
    matches!(v, Some(Value::String(s)) if s == lit)
}

pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            f != 0.0 && !f.is_nan()
        }
        Some(Value::String(s)) => !s.is_empty(),
        _ => true,
    }
}
pub fn nullish(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Null))
}
/// `v || d`
pub fn or(v: Option<&Value>, d: Value) -> Value {
    if truthy(v) {
        v.unwrap().clone()
    } else {
        d
    }
}
pub fn or_str(v: Option<&Value>, d: &str) -> Value {
    or(v, Value::String(d.to_string()))
}
/// `(v || [])` used as an array (non-arrays act as empty).
pub fn arr(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    }
}
/// `[].concat(v)`.
pub fn concat_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        None => vec![Value::Null],
        Some(Value::Array(a)) => a.clone(),
        Some(x) => vec![x.clone()],
    }
}
/// Element formatting of Array.prototype.join.
pub fn join_elem(v: &Value) -> String {
    if v.is_null() {
        String::new()
    } else {
        js_string(Some(v))
    }
}
pub fn join_values(list: &[Value], sep: &str) -> String {
    list.iter().map(join_elem).collect::<Vec<_>>().join(sep)
}

/// JS `String(x)` (None = undefined).
pub fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => num_to_string(n),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => join_values(a, ","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// Number.prototype.toString().
pub fn js_num_to_string(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if f == 0.0 {
        return "0".into();
    }
    let s = format!("{:e}", f.abs());
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    let body = if k <= n && n <= 21 {
        format!("{}{}", digits, "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let e = n - 1;
        let sign = if e >= 0 { "+" } else { "-" };
        let m = if k == 1 { digits.clone() } else { format!("{}.{}", &digits[..1], &digits[1..]) };
        format!("{}e{}{}", m, sign, e.abs())
    };
    if f < 0.0 {
        format!("-{}", body)
    } else {
        body
    }
}

const SAFE: u64 = 1 << 53;

pub fn num_to_string(n: &Number) -> String {
    if let Some(i) = n.as_i64() {
        if i.unsigned_abs() <= SAFE {
            return i.to_string();
        }
        return js_num_to_string(i as f64);
    }
    if let Some(u) = n.as_u64() {
        if u <= SAFE {
            return u.to_string();
        }
        return js_num_to_string(u as f64);
    }
    js_num_to_string(n.as_f64().unwrap_or(f64::NAN))
}

/// JS `Number(str)`.
pub fn str_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |p: &str, r: u32| -> f64 {
        if p.is_empty() {
            return f64::NAN;
        }
        let mut acc = 0f64;
        for c in p.chars() {
            match c.to_digit(r) {
                Some(d) => acc = acc * r as f64 + d as f64,
                None => return f64::NAN,
            }
        }
        acc
    };
    let lower = t.to_ascii_lowercase();
    if let Some(p) = lower.strip_prefix("0x") {
        return radix(p, 16);
    }
    if let Some(p) = lower.strip_prefix("0o") {
        return radix(p, 8);
    }
    if let Some(p) = lower.strip_prefix("0b") {
        return radix(p, 2);
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// JS `Number(x)` (None = undefined).
pub fn js_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => str_to_number(s),
        Some(a @ Value::Array(_)) => str_to_number(&js_string(Some(a))),
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// A JS number as it would come out of JSON.stringify (non-finite -> null).
pub fn num_value(f: f64) -> Value {
    if !f.is_finite() {
        return Value::Null;
    }
    if f.fract() == 0.0 && f.abs() < 9.2e18 {
        return Value::Number(Number::from(f as i64));
    }
    Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
}

/// `JSON.stringify(v)` / `JSON.stringify(v, null, 2)`.
pub fn js_stringify(v: &Value, pretty: bool) -> String {
    let mut out = String::new();
    write_json(v, pretty, 0, &mut out);
    out
}
fn write_json(v: &Value, pretty: bool, level: usize, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if !f.is_finite() {
                out.push_str("null")
            } else {
                out.push_str(&num_to_string(n))
            }
        }
        Value::String(s) => out.push_str(&serde_json::to_string(s).unwrap_or_default()),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if pretty {
                    out.push('\n');
                    out.push_str(&"  ".repeat(level + 1));
                }
                write_json(x, pretty, level + 1, out);
            }
            if pretty {
                out.push('\n');
                out.push_str(&"  ".repeat(level));
            }
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if pretty {
                    out.push('\n');
                    out.push_str(&"  ".repeat(level + 1));
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                if pretty {
                    out.push(' ');
                }
                write_json(x, pretty, level + 1, out);
            }
            if pretty {
                out.push('\n');
                out.push_str(&"  ".repeat(level));
            }
            out.push('}');
        }
    }
}

/// Canonical array index ("0", "12", < 2^32 - 1): JS puts these keys first, ascending.
pub fn is_index_key(k: &str) -> bool {
    if k.is_empty() || k.len() > 10 || !k.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if k.len() > 1 && k.starts_with('0') {
        return false;
    }
    k.parse::<u64>().map(|n| n < 4_294_967_295).unwrap_or(false)
}
/// Reorders one object's keys like a JS object.
pub fn js_order_obj(m: Map<String, Value>) -> Map<String, Value> {
    if !m.keys().any(|k| is_index_key(k)) {
        return m;
    }
    let mut idx: Vec<(u64, String, Value)> = vec![];
    let mut rest: Vec<(String, Value)> = vec![];
    for (k, v) in m {
        if is_index_key(&k) {
            idx.push((k.parse().unwrap(), k, v));
        } else {
            rest.push((k, v));
        }
    }
    idx.sort_by_key(|x| x.0);
    let mut out = Map::new();
    for (_, k, v) in idx {
        out.insert(k, v);
    }
    for (k, v) in rest {
        out.insert(k, v);
    }
    out
}
/// Makes a freshly parsed document look like what JSON.parse/js-yaml give in JS:
/// object key order and number precision.
pub fn normalize_input(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let m: Map<String, Value> = m.into_iter().map(|(k, v)| (k, normalize_input(v))).collect();
            Value::Object(js_order_obj(m))
        }
        Value::Array(a) => Value::Array(a.into_iter().map(normalize_input).collect()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if i.unsigned_abs() <= SAFE {
                    return Value::Number(n);
                }
                return num_value(i as f64);
            }
            if let Some(u) = n.as_u64() {
                return num_value(u as f64);
            }
            num_value(n.as_f64().unwrap_or(f64::NAN))
        }
        other => other,
    }
}

/// `JSON.parse` + JS normalisation.
pub fn json_parse(s: &str) -> Result<Value, String> {
    serde_json::from_str::<Value>(s).map(normalize_input).map_err(|e| e.to_string())
}

/// Strict `decodeURIComponent` (None where JS throws URIError).
pub fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3)?;
            if !h.iter().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Approximation of `String.prototype.localeCompare` (ICU root collation):
/// whitespace < punctuation/symbols < digits < letters, case-insensitive first, lowercase before uppercase.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    fn class(c: char) -> u8 {
        if is_js_ws(c) {
            0
        } else if c.is_alphabetic() {
            3
        } else if c.is_numeric() {
            2
        } else {
            1
        }
    }
    fn low(c: char) -> char {
        c.to_lowercase().next().unwrap_or(c)
    }
    let pa = a.chars().map(|c| (class(c), low(c)));
    let pb = b.chars().map(|c| (class(c), low(c)));
    let o = pa.cmp(pb);
    if o != Ordering::Equal {
        return o;
    }
    for (x, y) in a.chars().zip(b.chars()) {
        if x != y {
            let (xl, yl) = (x.is_lowercase(), y.is_lowercase());
            if xl && !yl {
                return Ordering::Less;
            }
            if !xl && yl {
                return Ordering::Greater;
            }
            return x.cmp(&y);
        }
    }
    a.cmp(b)
}

/// js-yaml `load` result as JSON.
pub fn yaml_to_json(y: serde_yaml::Value) -> Value {
    use serde_yaml::Value as Y;
    match y {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::Number(n) => {
            if let Some(i) = n.as_i64() {
                normalize_input(Value::Number(i.into()))
            } else if let Some(u) = n.as_u64() {
                normalize_input(Value::Number(u.into()))
            } else {
                num_value(n.as_f64().unwrap_or(f64::NAN))
            }
        }
        Y::String(s) => Value::String(s),
        Y::Sequence(s) => Value::Array(s.into_iter().map(yaml_to_json).collect()),
        Y::Mapping(m) => {
            let mut out = Map::new();
            for (k, v) in m {
                let key = match yaml_to_json(k) {
                    Value::String(s) => s,
                    other => js_string(Some(&other)),
                };
                out.insert(key, yaml_to_json(v));
            }
            Value::Object(js_order_obj(out))
        }
        Y::Tagged(t) => yaml_to_json(t.value),
    }
}
