//! Port of the js-yaml 4 dumper (lib/vendor/js-yaml.js) for JSON values, with the options the
//! exporter uses: `yaml.dump(doc, { noRefs: true, lineWidth: 120 })` (indent 2, single quotes,
//! DEFAULT_SCHEMA implicit types). Strings are handled as UTF-16 like in JavaScript.

use super::js;
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

const INDENT: usize = 2;

pub(crate) fn dump(v: &Value, line_width: i64) -> String {
    let st = State { line_width };
    st.write_node(0, v, true, true, false) + "\n"
}

struct State {
    line_width: i64,
}

fn next_line(level: usize) -> String {
    format!("\n{}", " ".repeat(INDENT * level))
}

impl State {
    fn write_node(&self, level: usize, v: &Value, block: bool, compact: bool, iskey: bool) -> String {
        let inblock = block;
        match v {
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => {
                let f = n.as_f64().unwrap_or(f64::NAN);
                if f.is_finite() && f % 1.0 == 0.0 && !(f == 0.0 && f.is_sign_negative()) {
                    js::num(f)
                } else if f.is_nan() {
                    ".nan".into()
                } else if f == f64::INFINITY {
                    ".inf".into()
                } else if f == f64::NEG_INFINITY {
                    "-.inf".into()
                } else if f == 0.0 {
                    "-0.0".into()
                } else {
                    let r = js::num(f);
                    static SCI: OnceLock<Regex> = OnceLock::new();
                    if SCI.get_or_init(|| Regex::new(r"^[-+]?[0-9]+e").unwrap()).is_match(&r) {
                        r.replacen('e', ".e", 1)
                    } else {
                        r
                    }
                }
            }
            Value::Object(m) => {
                if block && !js::entries(m).is_empty() {
                    self.write_block_mapping(level, v, compact)
                } else {
                    "{}".into()
                }
            }
            Value::Array(a) => {
                if block && !a.is_empty() {
                    self.write_block_sequence(level, a, compact)
                } else {
                    "[]".into()
                }
            }
            Value::String(s) => self.write_scalar(s, level, iskey, inblock),
        }
    }

    fn write_block_sequence(&self, level: usize, a: &[Value], compact: bool) -> String {
        let mut result = String::new();
        for item in a {
            let item = if js::is_undef(item) { &Value::Null } else { item };
            let dump = self.write_node(level + 1, item, true, true, false);
            if !compact || !result.is_empty() {
                result += &next_line(level);
            }
            result += if dump.starts_with('\n') { "-" } else { "- " };
            result += &dump;
        }
        if result.is_empty() { "[]".into() } else { result }
    }

    fn write_block_mapping(&self, level: usize, v: &Value, compact: bool) -> String {
        let mut result = String::new();
        for (k, val) in js::entries(v.as_object().unwrap()) {
            let mut pair = String::new();
            if !compact || !result.is_empty() {
                pair += &next_line(level);
            }
            let key = self.write_scalar(k, level + 1, true, true);
            let explicit = js::utf16_len(&key) > 1024;
            if explicit {
                pair += if key.starts_with('\n') { "?" } else { "? " };
            }
            pair += &key;
            if explicit {
                pair += &next_line(level);
            }
            let dump = self.write_node(level + 1, val, true, explicit, false);
            pair += if dump.starts_with('\n') { ":" } else { ": " };
            pair += &dump;
            result += &pair;
        }
        if result.is_empty() { "{}".into() } else { result }
    }

    fn write_scalar(&self, string: &str, level: usize, iskey: bool, inblock: bool) -> String {
        if string.is_empty() {
            return "''".into();
        }
        const DEPRECATED_BOOLEANS: [&str; 16] = ["y", "Y", "yes", "Yes", "YES", "on", "On", "ON", "n", "N", "no", "No", "NO", "off", "Off", "OFF"];
        static BASE60: OnceLock<Regex> = OnceLock::new();
        let base60 = BASE60.get_or_init(|| Regex::new(r"^[-+]?[0-9_]+(?::[0-9_]+)+(?:\.[0-9_]*)?$").unwrap());
        if DEPRECATED_BOOLEANS.contains(&string) || base60.is_match(string) {
            return format!("'{}'", string);
        }
        let indent = INDENT * level.max(1);
        let line_width = if self.line_width == -1 { -1 } else { self.line_width.min(40).max(self.line_width - indent as i64) };
        let u: Vec<u16> = string.encode_utf16().collect();
        match choose_scalar_style(&u, iskey, line_width, string, inblock) {
            Style::Plain => string.to_string(),
            Style::Single => format!("'{}'", string.replace('\'', "''")),
            Style::Literal => format!("|{}{}", block_header(&u), drop_ending_newline(&indent_string(string, indent))),
            Style::Folded => {
                let folded = String::from_utf16_lossy(&fold_string(&u, line_width));
                format!(">{}{}", block_header(&u), drop_ending_newline(&indent_string(&folded, indent)))
            }
            Style::Double => format!("\"{}\"", escape_string(string)),
        }
    }
}

#[derive(PartialEq)]
enum Style {
    Plain,
    Single,
    Literal,
    Folded,
    Double,
}

const CHAR_BOM: u32 = 65279;

fn is_whitespace(c: u32) -> bool {
    c == 32 || c == 9
}
fn is_printable(c: u32) -> bool {
    (32..=126).contains(&c) || ((161..=55295).contains(&c) && c != 8232 && c != 8233) || ((57344..=65533).contains(&c) && c != CHAR_BOM) || (65536..=1114111).contains(&c)
}
fn is_ns_char_or_whitespace(c: u32) -> bool {
    is_printable(c) && c != CHAR_BOM && c != 13 && c != 10
}
fn is_plain_safe(c: u32, prev: Option<u32>, inblock: bool) -> bool {
    let c_ns_ws = is_ns_char_or_whitespace(c);
    let c_ns = c_ns_ws && !is_whitespace(c);
    let flow_ok = |c: u32| !matches!(c, 44 | 91 | 93 | 123 | 125);
    let prev_colon = prev == Some(58);
    ((if inblock { c_ns_ws } else { c_ns_ws && flow_ok(c) }) && c != 35 && !(prev_colon && !c_ns))
        || (prev.map(|p| is_ns_char_or_whitespace(p) && !is_whitespace(p)).unwrap_or(false) && c == 35)
        || (prev_colon && c_ns)
}
fn is_plain_safe_first(c: u32) -> bool {
    is_printable(c)
        && c != CHAR_BOM
        && !is_whitespace(c)
        && !matches!(c, 45 | 63 | 58 | 44 | 91 | 93 | 123 | 125 | 35 | 38 | 42 | 33 | 124 | 61 | 62 | 39 | 34 | 37 | 64 | 96)
}
fn is_plain_safe_last(c: u32) -> bool {
    !is_whitespace(c) && c != 58
}
fn code_point_at(s: &[u16], pos: usize) -> u32 {
    let first = s[pos] as u32;
    if (55296..=56319).contains(&first) && pos + 1 < s.len() {
        let second = s[pos + 1] as u32;
        if (56320..=57343).contains(&second) {
            return (first - 55296) * 1024 + second - 56320 + 65536;
        }
    }
    first
}
fn need_indent_indicator(s: &[u16]) -> bool {
    let mut i = 0;
    while i < s.len() && s[i] == 10 {
        i += 1;
    }
    i < s.len() && s[i] == 32
}

fn choose_scalar_style(s: &[u16], single_line_only: bool, line_width: i64, string: &str, inblock: bool) -> Style {
    let mut ch: u32 = 0;
    let mut prev: Option<u32> = None;
    let mut has_line_break = false;
    let mut has_foldable_line = false;
    let track = line_width != -1;
    let mut previous_line_break: i64 = -1;
    let mut plain = is_plain_safe_first(code_point_at(s, 0)) && is_plain_safe_last(code_point_at(s, s.len() - 1));
    let mut i = 0usize;
    if single_line_only {
        while i < s.len() {
            ch = code_point_at(s, i);
            if !is_printable(ch) {
                return Style::Double;
            }
            plain = plain && is_plain_safe(ch, prev, inblock);
            prev = Some(ch);
            i += if ch >= 65536 { 2 } else { 1 };
        }
    } else {
        while i < s.len() {
            ch = code_point_at(s, i);
            if ch == 10 {
                has_line_break = true;
                if track {
                    has_foldable_line = has_foldable_line || (i as i64 - previous_line_break - 1 > line_width && s[(previous_line_break + 1) as usize] != 32);
                    previous_line_break = i as i64;
                }
            } else if !is_printable(ch) {
                return Style::Double;
            }
            plain = plain && is_plain_safe(ch, prev, inblock);
            prev = Some(ch);
            i += if ch >= 65536 { 2 } else { 1 };
        }
        has_foldable_line = has_foldable_line
            || (track && i as i64 - previous_line_break - 1 > line_width && s.get((previous_line_break + 1) as usize) != Some(&32));
    }
    let _ = ch;
    if !has_line_break && !has_foldable_line {
        if plain && !test_ambiguous_type(string) {
            return Style::Plain;
        }
        return Style::Single;
    }
    if INDENT > 9 && need_indent_indicator(s) {
        return Style::Double;
    }
    if has_foldable_line { Style::Folded } else { Style::Literal }
}

fn block_header(s: &[u16]) -> String {
    let ind = if need_indent_indicator(s) { INDENT.to_string() } else { String::new() };
    let n = s.len();
    let clip = n > 0 && s[n - 1] == 10;
    let keep = clip && ((n >= 2 && s[n - 2] == 10) || n == 1);
    let chomp = if keep { "+" } else if clip { "" } else { "-" };
    format!("{}{}\n", ind, chomp)
}
fn drop_ending_newline(s: &str) -> String {
    s.strip_suffix('\n').unwrap_or(s).to_string()
}
fn indent_string(s: &str, spaces: usize) -> String {
    let ind = " ".repeat(spaces);
    let mut result = String::new();
    for line in s.split_inclusive('\n') {
        if !line.is_empty() && line != "\n" {
            result += &ind;
        }
        result += line;
    }
    result
}

fn fold_string(s: &[u16], width: i64) -> Vec<u16> {
    let next_lf = s.iter().position(|&c| c == 10).unwrap_or(s.len());
    let mut result = fold_line(&s[..next_lf], width);
    let mut prev_more_indented = s.first() == Some(&10) || s.first() == Some(&32);
    // lineRe = /(\n+)([^\n]*)/g starting at nextLF
    let mut pos = next_lf;
    loop {
        let start = match s[pos.min(s.len())..].iter().position(|&c| c == 10) {
            Some(p) => pos + p,
            None => break,
        };
        let mut e = start;
        while e < s.len() && s[e] == 10 {
            e += 1;
        }
        let prefix = &s[start..e];
        let mut le = e;
        while le < s.len() && s[le] != 10 {
            le += 1;
        }
        let line = &s[e..le];
        let more_indented = line.first() == Some(&32);
        result.extend_from_slice(prefix);
        if !prev_more_indented && !more_indented && !line.is_empty() {
            result.push(10);
        }
        result.extend(fold_line(line, width));
        prev_more_indented = more_indented;
        pos = le;
        if pos >= s.len() {
            break;
        }
    }
    result
}

fn fold_line(line: &[u16], width: i64) -> Vec<u16> {
    if line.is_empty() || line[0] == 32 {
        return line.to_vec();
    }
    let mut start = 0usize;
    let mut curr = 0usize;
    let mut result: Vec<u16> = vec![];
    // breakRe = / [^ ]/g
    let mut i = 0;
    while i + 1 < line.len() {
        if line[i] == 32 && line[i + 1] != 32 {
            let next = i;
            if next as i64 - start as i64 > width {
                let end = if curr > start { curr } else { next };
                result.push(10);
                result.extend_from_slice(&line[start..end]);
                start = end + 1;
            }
            curr = next;
            i += 2;
        } else {
            i += 1;
        }
    }
    result.push(10);
    if line.len() as i64 - start as i64 > width && curr > start {
        result.extend_from_slice(&line[start..curr]);
        result.push(10);
        result.extend_from_slice(&line[curr + 1..]);
    } else {
        result.extend_from_slice(&line[start..]);
    }
    result[1..].to_vec()
}

fn escape_string(s: &str) -> String {
    let mut r = String::new();
    for c in s.chars() {
        let cp = c as u32;
        let seq = match cp {
            0 => Some("\\0"),
            7 => Some("\\a"),
            8 => Some("\\b"),
            9 => Some("\\t"),
            10 => Some("\\n"),
            11 => Some("\\v"),
            12 => Some("\\f"),
            13 => Some("\\r"),
            27 => Some("\\e"),
            34 => Some("\\\""),
            92 => Some("\\\\"),
            133 => Some("\\N"),
            160 => Some("\\_"),
            8232 => Some("\\L"),
            8233 => Some("\\P"),
            _ => None,
        };
        match seq {
            None if is_printable(cp) => r.push(c),
            Some(q) => r.push_str(q),
            None => {
                let hex = format!("{:X}", cp);
                let (h, l) = if cp <= 255 { ("x", 2) } else if cp <= 65535 { ("u", 4) } else { ("U", 8) };
                r.push('\\');
                r.push_str(h);
                r.push_str(&"0".repeat(l - hex.len()));
                r.push_str(&hex);
            }
        }
    }
    r
}

// ------------------------------------------------------------------ implicit type resolution

fn test_ambiguous_type(s: &str) -> bool {
    resolve_null(s) || resolve_bool(s) || resolve_int(s) || resolve_float(s) || resolve_timestamp(s) || s == "<<"
}
fn resolve_null(s: &str) -> bool {
    matches!(s, "~" | "null" | "Null" | "NULL")
}
fn resolve_bool(s: &str) -> bool {
    matches!(s, "true" | "True" | "TRUE" | "false" | "False" | "FALSE")
}
fn parse_radix(digits: &str, radix: u32) -> f64 {
    // parseInt: stops at the first invalid digit; the resolver has already validated.
    let mut acc = 0f64;
    for c in digits.chars() {
        match c.to_digit(radix) {
            Some(d) => acc = acc * radix as f64 + d as f64,
            None => break,
        }
    }
    acc
}
fn resolve_int(data: &str) -> bool {
    let d: Vec<char> = data.chars().collect();
    let max = d.len();
    if max == 0 {
        return false;
    }
    let mut index = 0;
    let mut has_digits = false;
    let mut ch = d.first().copied();
    if ch == Some('-') || ch == Some('+') {
        index += 1;
        ch = d.get(index).copied();
    }
    if ch == Some('0') {
        if index + 1 == max {
            return true;
        }
        index += 1;
        ch = d.get(index).copied();
        let radix = match ch {
            Some('b') => Some(2),
            Some('x') => Some(16),
            Some('o') => Some(8),
            _ => None,
        };
        if let Some(r) = radix {
            index += 1;
            while index < max {
                if !d[index].is_digit(r) || (r == 16 && !d[index].is_ascii_hexdigit()) {
                    return false;
                }
                has_digits = true;
                index += 1;
            }
            let digits: String = d.iter().skip_while(|c| **c == '-' || **c == '+').skip(2).collect();
            return has_digits && parse_radix(&digits, r).is_finite();
        }
    }
    while index < max {
        if !d[index].is_ascii_digit() {
            return false;
        }
        has_digits = true;
        index += 1;
    }
    if !has_digits {
        return false;
    }
    let digits: String = d.iter().filter(|c| c.is_ascii_digit()).collect();
    parse_radix(&digits, 10).is_finite()
}
fn resolve_float(s: &str) -> bool {
    static P: OnceLock<Regex> = OnceLock::new();
    static SP: OnceLock<Regex> = OnceLock::new();
    let p = P.get_or_init(|| {
        Regex::new(r"^(?:[-+]?(?:[0-9]+)(?:\.[0-9]*)?(?:[eE][-+]?[0-9]+)?|\.[0-9]+(?:[eE][-+]?[0-9]+)?|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$").unwrap()
    });
    let sp = SP.get_or_init(|| Regex::new(r"^(?:[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$").unwrap());
    if !p.is_match(s) {
        return false;
    }
    if sp.is_match(s) {
        return true;
    }
    js::to_number(s).is_finite()
}
fn resolve_timestamp(s: &str) -> bool {
    static D: OnceLock<Regex> = OnceLock::new();
    static T: OnceLock<Regex> = OnceLock::new();
    let d = D.get_or_init(|| Regex::new(r"^([0-9][0-9][0-9][0-9])-([0-9][0-9])-([0-9][0-9])$").unwrap());
    let t = T.get_or_init(|| {
        Regex::new(r"^([0-9][0-9][0-9][0-9])-([0-9][0-9]?)-([0-9][0-9]?)(?:[Tt]|[ \t]+)([0-9][0-9]?):([0-9][0-9]):([0-9][0-9])(?:\.([0-9]*))?(?:[ \t]*(Z|([-+])([0-9][0-9]?)(?::([0-9][0-9]))?))?$").unwrap()
    });
    d.is_match(s) || t.is_match(s)
}
