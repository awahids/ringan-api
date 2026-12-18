//! Small JavaScript-semantics helpers so the exporters/reporters produce exactly the text
//! the Node version produces: `String(x)`, truthiness, `JSON.stringify` (with JS property
//! order: integer-like keys first), number formatting, `trim()`, `toFixed()`, UTF-16 lengths.
#![allow(dead_code)]

use serde_json::{Map, Value};

/// Stand-in for a JS property whose value is `undefined`: the key keeps its position in the
/// object (as in JS) and is dropped when serialised (like `JSON.stringify`).
const UNDEF_STR: &str = "\u{0}\u{1}ringan:undefined\u{1}\u{0}";

pub(crate) fn undef() -> Value {
    Value::String(UNDEF_STR.to_string())
}
pub(crate) fn is_undef(v: &Value) -> bool {
    matches!(v, Value::String(s) if s == UNDEF_STR)
}
/// `obj.k` as a value, `undefined` when missing.
pub(crate) fn getu(obj: &Value, k: &str) -> Value {
    obj.get(k).cloned().unwrap_or_else(undef)
}
/// `obj.k`, None when missing or undefined.
pub(crate) fn get<'a>(obj: &'a Value, k: &str) -> Option<&'a Value> {
    obj.get(k).filter(|v| !is_undef(v))
}

/// JS truthiness.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None => false,
        Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            f != 0.0 && !f.is_nan()
        }
        Some(Value::String(s)) => !s.is_empty() && s != UNDEF_STR,
        Some(_) => true,
    }
}
pub(crate) fn truthy_k(obj: &Value, k: &str) -> bool {
    truthy(obj.get(k))
}

/// `String(x)` / template-literal conversion.
pub(crate) fn string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) if is_undef(v) => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => num(n.as_f64().unwrap_or(0.0)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| if x.is_null() || is_undef(x) { String::new() } else { string(Some(x)) })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}
pub(crate) fn string_k(obj: &Value, k: &str) -> String {
    string(obj.get(k))
}
/// `String(x || '')` (also `x || ''` used in a template).
pub(crate) fn or_empty(v: Option<&Value>) -> String {
    if truthy(v) { string(v) } else { String::new() }
}
pub(crate) fn or_empty_k(obj: &Value, k: &str) -> String {
    or_empty(obj.get(k))
}
/// `x || 'default'` kept as a JSON value.
pub(crate) fn or_val(v: Option<&Value>, d: &str) -> Value {
    if truthy(v) { v.unwrap().clone() } else { Value::String(d.into()) }
}
/// `String(x == null ? '' : x)` / `String(x ?? '')`.
pub(crate) fn nullish_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) if is_undef(x) => String::new(),
        x => string(x),
    }
}
/// `arr.join(sep)`: null/undefined become ''.
pub(crate) fn join(items: &[Option<&Value>], sep: &str) -> String {
    items.iter().map(|x| nullish_str(*x)).collect::<Vec<_>>().join(sep)
}
/// `x.enabled !== false && x.key` (truthy key, like the JS `on`).
pub(crate) fn on(x: &Value) -> bool {
    x.get("enabled") != Some(&Value::Bool(false)) && truthy(x.get("key"))
}
pub(crate) fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[])
}
pub(crate) fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    match v.get(k) {
        Some(Value::String(s)) if s != UNDEF_STR => s,
        _ => "",
    }
}

// ------------------------------------------------------------------ numbers

/// `Number.prototype.toString()`.
pub(crate) fn num(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    let neg = x < 0.0;
    let e = format!("{:e}", x.abs());
    let (mant, exp) = e.split_once('e').unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let exp: i32 = exp.parse().unwrap();
    let k = digits.len() as i32;
    let n = exp + 1;
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.push_str(&"0".repeat((n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-n) as usize));
        out.push_str(&digits);
    } else {
        let e = n - 1;
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&e.abs().to_string());
    }
    out
}

pub(crate) fn as_f64(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => if *b { 1.0 } else { 0.0 },
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) if s == UNDEF_STR => f64::NAN,
        Some(Value::String(s)) => to_number(s),
        _ => f64::NAN,
    }
}

/// `Number(string)`.
pub(crate) fn to_number(s: &str) -> f64 {
    let t = trim(s);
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
    if lower.starts_with("0x") {
        return radix(&t[2..], 16);
    }
    if lower.starts_with("0o") {
        return radix(&t[2..], 8);
    }
    if lower.starts_with("0b") {
        return radix(&t[2..], 2);
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let b = body.as_bytes();
    let mut i = 0;
    let mut int_digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        int_digits += 1;
    }
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            frac_digits += 1;
        }
    }
    if int_digits + frac_digits == 0 {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if st == i {
            return f64::NAN;
        }
    }
    if i != b.len() {
        return f64::NAN;
    }
    let mut norm = t.to_string();
    if norm.ends_with('.') {
        norm.push('0');
    }
    norm = norm.replace(".e", ".0e").replace(".E", ".0E");
    norm.parse::<f64>().unwrap_or(f64::NAN)
}

/// `Number.prototype.toFixed(d)`.
pub(crate) fn to_fixed(x: f64, d: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return num(x);
    }
    let neg = x < 0.0;
    let s = format!("{:.*}", d + 30, x.abs());
    let (ip, fp) = s.split_once('.').unwrap();
    let keep = &fp[..d];
    // The 30 extra digits are exact enough to tell a tie from "just below": ties round up (larger n).
    let up = fp.as_bytes()[d] >= b'5';
    let mut digits: Vec<u8> = format!("{}{}", ip, keep).into_bytes();
    if up {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let digits = String::from_utf8(digits).unwrap();
    let il = digits.len() - d;
    let mut out = String::new();
    let body = if d == 0 { digits.clone() } else { format!("{}.{}", &digits[..il], &digits[il..]) };
    if neg {
        // (-0.001).toFixed(2) === "-0.00"
        out.push('-');
    }
    out.push_str(&body);
    out
}

/// `Math.round`.
pub(crate) fn round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

// ------------------------------------------------------------------ strings

pub(crate) const WS: &str = r"\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
/// JS `.` (no line terminators).
pub(crate) const DOT: &str = r"[^\n\r\x{2028}\x{2029}]";

pub(crate) fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0B' | '\x0C' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}
/// `String.prototype.trim`.
pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_ws)
}
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}
/// `s.slice(0, n)` in UTF-16 units (a split surrogate pair becomes U+FFFD, as Node writes it).
pub(crate) fn utf16_prefix(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let l = c.len_utf16();
        if used + l > n {
            if used < n {
                out.push('\u{FFFD}');
            }
            break;
        }
        out.push(c);
        used += l;
    }
    out
}
pub(crate) fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Expands `$$`, `$&`, `` $` `` and `$'` in a String.prototype.replace replacement string (no groups).
pub(crate) fn replace_first_at(src: &str, start: usize, len: usize, rep: &str) -> String {
    let matched = &src[start..start + len];
    let before = &src[..start];
    let after = &src[start + len..];
    let mut r = String::new();
    let mut it = rep.chars().peekable();
    while let Some(c) = it.next() {
        if c == '$' {
            match it.peek() {
                Some('$') => { r.push('$'); it.next(); }
                Some('&') => { r.push_str(matched); it.next(); }
                Some('`') => { r.push_str(before); it.next(); }
                Some('\'') => { r.push_str(after); it.next(); }
                _ => r.push('$'),
            }
        } else {
            r.push(c);
        }
    }
    format!("{}{}{}", before, r, after)
}

/// Non-ASCII characters mapped through NFKD, keeping only the ASCII part (other chars -> space).
pub(crate) fn nfkd_ascii(s: &str) -> String {
    let t = super::nfkd::NFKD_ASCII;
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else if let Ok(i) = t.binary_search_by_key(&(c as u32), |e| e.0) {
            out.push_str(t[i].1);
        } else {
            out.push(' ');
        }
    }
    out
}

/// HTML/XML escaping used by docs-html (`esc`).
pub(crate) fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

// ------------------------------------------------------------------ objects / JSON

fn is_index(k: &str) -> bool {
    if k == "0" {
        return true;
    }
    let b = k.as_bytes();
    !b.is_empty() && b.len() <= 10 && b[0] != b'0' && b.iter().all(u8::is_ascii_digit) && k.parse::<u64>().map(|n| n < 4294967295).unwrap_or(false)
}

/// Property order of a JS object: array-index keys ascending, then the rest in insertion order.
/// Keys holding `undefined` are skipped.
pub(crate) fn entries(m: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut idx: Vec<(u64, &String, &Value)> = vec![];
    let mut rest = vec![];
    for (k, v) in m {
        if is_undef(v) {
            continue;
        }
        if is_index(k) {
            idx.push((k.parse().unwrap(), k, v));
        } else {
            rest.push((k, v));
        }
    }
    idx.sort_by_key(|e| e.0);
    let mut out: Vec<(&String, &Value)> = idx.into_iter().map(|(_, k, v)| (k, v)).collect();
    out.extend(rest);
    out
}
pub(crate) fn obj_entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Object(m) => entries(m).into_iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => vec![],
    }
}

/// `JSON.parse(JSON.stringify(v))`: drops undefined properties (undefined array slots become null)
/// and puts keys in JS order.
pub(crate) fn normalize(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut o = Map::new();
            for (k, x) in entries(m) {
                o.insert(k.clone(), normalize(x));
            }
            Value::Object(o)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| if is_undef(x) { Value::Null } else { normalize(x) }).collect()),
        other => other.clone(),
    }
}

pub(crate) fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// `JSON.stringify(v)` (indent None) or `JSON.stringify(v, null, n)`.
pub(crate) fn stringify(v: &Value, indent: Option<usize>) -> String {
    let mut out = String::new();
    write_json(&mut out, v, indent, 0);
    out
}

fn write_json(out: &mut String, v: &Value, indent: Option<usize>, level: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if f.is_finite() { out.push_str(&num(f)) } else { out.push_str("null") }
        }
        Value::String(s) => {
            if is_undef(v) { out.push_str("null") } else { out.push_str(&quote(s)) }
        }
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
                nl(out, indent, level + 1);
                write_json(out, x, indent, level + 1);
            }
            nl(out, indent, level);
            out.push(']');
        }
        Value::Object(m) => {
            let es = entries(m);
            if es.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in es.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                nl(out, indent, level + 1);
                out.push_str(&quote(k));
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                write_json(out, x, indent, level + 1);
            }
            nl(out, indent, level);
            out.push('}');
        }
    }
}
fn nl(out: &mut String, indent: Option<usize>, level: usize) {
    if let Some(n) = indent {
        out.push('\n');
        out.push_str(&" ".repeat(n * level));
    }
}

/// `JSON.parse` (None when it throws).
pub(crate) fn parse(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text).ok()
}

pub(crate) fn num_val(f: f64) -> Value {
    serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
}
