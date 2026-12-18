//! OpenAPI 3.0 export (lib/exporters.js `toOpenApi`, `inferSchema`).

use super::js::{self, arr, get, getu, on, string, string_k, truthy, truthy_k};
use regex::{Captures, Regex};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// `inferSchema(v)`.
pub fn infer_schema(v: &Value) -> Value {
    infer(v, 0)
}
fn infer(v: &Value, depth: usize) -> Value {
    if depth > 8 {
        return json!({});
    }
    match v {
        Value::Null => json!({ "nullable": true }),
        Value::Array(a) => json!({ "type": "array", "items": if a.is_empty() { json!({}) } else { infer(&a[0], depth + 1) } }),
        Value::Object(m) => {
            let mut props = Map::new();
            for (k, x) in js::entries(m) {
                props.insert(k.clone(), infer(x, depth + 1));
            }
            json!({ "type": "object", "properties": props })
        }
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            json!({ "type": if f.is_finite() && f.fract() == 0.0 { "integer" } else { "number" } })
        }
        Value::Bool(_) => json!({ "type": "boolean" }),
        Value::String(s) => {
            static DT: OnceLock<Regex> = OnceLock::new();
            if re(&DT, r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}").is_match(s) {
                json!({ "type": "string", "format": "date-time" })
            } else {
                json!({ "type": "string" })
            }
        }
    }
}

/// `parseLooseJson`: JSON that may contain {{variables}}; None when it is not JSON.
fn parse_loose_json(text: Option<&Value>) -> Option<Value> {
    let text = match text {
        Some(Value::String(s)) if !js::is_undef(text.unwrap()) => s.as_str(),
        _ => return None,
    };
    if js::trim(text).is_empty() {
        return None;
    }
    if let Some(v) = js::parse(text) {
        return Some(v);
    }
    // .replace(/"\{\{([^{}]+)\}\}"/g, '"{{$1}}"') is the identity; then quote bare {{vars}}:
    // .replace(/(?<!")\{\{([^{}]+)\}\}(?!")/g, '"{{$1}}"')
    let b = text.as_bytes();
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'{' && b[i + 1] == b'{' && (i == 0 || b[i - 1] != b'"') {
            let mut j = i + 2;
            while j < b.len() && b[j] != b'{' && b[j] != b'}' {
                j += 1;
            }
            if j > i + 2 && j + 1 < b.len() && b[j] == b'}' && b[j + 1] == b'}' && b.get(j + 2) != Some(&b'"') {
                out.push_str(&text[last..i]);
                out.push('"');
                out.push_str(&text[i..j + 2]);
                out.push('"');
                last = j + 2;
                i = j + 2;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    js::parse(&out)
}

fn example_key(name: &str, taken: Option<&Map<String, Value>>) -> String {
    static A: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    let k = re(&A, r"[^A-Za-z0-9_.-]+").replace_all(name, "_");
    let k = re(&B, r"^_+|_+$").replace_all(&k, "");
    let mut k = if k.is_empty() { "example".to_string() } else { k.into_owned() };
    let mut i = 2;
    while let Some(t) = taken {
        if !truthy(t.get(&k)) {
            break;
        }
        k = format!("{}_{}", k, i);
        i += 1;
    }
    k
}

fn camel(s: &str) -> String {
    let t = js::nfkd_ascii(s);
    let t: String = t.chars().map(|c| if js::is_word(c) || c.is_ascii_whitespace() || c == '\x0B' || c == '-' { c } else { ' ' }).collect();
    let words: Vec<&str> = js::trim(&t).split(|c: char| c.is_ascii_whitespace() || c == '\x0B' || c == '_' || c == '-').filter(|w| !w.is_empty()).collect();
    let out: String = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (f, r) = w.split_at(1);
            if i > 0 { f.to_ascii_uppercase() + r } else { f.to_ascii_lowercase() + r }
        })
        .collect();
    if out.is_empty() { "operation".into() } else { out }
}

fn is_int_str(s: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^-?[0-9]+$").is_match(s)
}

fn obj<'a>(v: &'a mut Value) -> &'a mut Map<String, Value> {
    v.as_object_mut().unwrap()
}

/// Treats our `undefined` stand-in like JS does for `x || y` / `x !== undefined`.
fn defined(v: Option<&Value>) -> Option<&Value> {
    v.filter(|x| !js::is_undef(x))
}

/// mergeOperation(target, op, name)
fn merge_operation(target: &mut Value, op: Value, name: &Value) {
    let name_s = string(Some(name));
    for prm in arr(&op, "parameters").to_vec() {
        if !truthy(target.get("parameters")) {
            obj(target).insert("parameters".into(), json!([]));
        }
        let params = target["parameters"].as_array_mut().unwrap();
        if !params.iter().any(|x| x.get("in") == prm.get("in") && x.get("name") == prm.get("name")) {
            if js::s(&prm, "in") == "path" {
                params.push(prm);
            } else {
                let mut p = prm.clone();
                obj(&mut p).insert("required".into(), Value::Bool(false));
                params.push(p);
            }
        }
    }
    if let Some(rb) = defined(op.get("requestBody")) {
        if !truthy(target.get("requestBody")) {
            obj(target).insert("requestBody".into(), json!({ "required": false, "content": {} }));
        }
        let summary = getu(target, "summary");
        let summary_s = string(Some(&summary));
        let content = target["requestBody"]["content"].as_object_mut().unwrap();
        for (ct, media) in js::obj_entries(&rb["content"]) {
            let media_example = defined(media.get("example"));
            let t = match content.get_mut(&ct) {
                None => {
                    let v = match media_example {
                        Some(ex) => {
                            let mut examples = Map::new();
                            examples.insert(example_key(&name_s, None), json!({ "summary": name, "value": ex }));
                            json!({ "schema": getu(media, "schema"), "examples": examples })
                        }
                        None => media.clone(),
                    };
                    content.insert(ct.clone(), v);
                    continue;
                }
                Some(t) => t,
            };
            if let Some(tex) = defined(t.get("example")).cloned() {
                let mut examples = Map::new();
                examples.insert(example_key(&summary_s, None), json!({ "summary": summary, "value": tex }));
                obj(t).insert("examples".into(), Value::Object(examples));
                obj(t).shift_remove("example");
            }
            if let Some(ex) = media_example {
                if !truthy(t.get("examples")) {
                    obj(t).insert("examples".into(), json!({}));
                }
                let k = example_key(&name_s, t["examples"].as_object());
                obj(&mut t["examples"]).insert(k, json!({ "summary": name, "value": ex }));
            }
        }
    }
    if let Some(resps) = defined(op.get("responses")) {
        for (code, resp) in js::obj_entries(resps) {
            let cur = target["responses"].get(&code);
            let replace = match cur {
                None => true,
                Some(c) if !truthy(Some(c)) => true,
                Some(c) => c.get("description") == Some(&Value::String("OK".into())) && !truthy(c.get("content")),
            };
            if replace {
                obj(&mut target["responses"]).insert(code, resp.clone());
            }
        }
    }
    if !truthy(target.get("x-ringan-requests")) {
        let s = getu(target, "summary");
        obj(target).insert("x-ringan-requests".into(), json!([s]));
    }
    target["x-ringan-requests"].as_array_mut().unwrap().push(name.clone());
    let variants: Vec<Option<&Value>> = target["x-ringan-requests"].as_array().unwrap().iter().map(Some).collect();
    let joined = js::join(&variants, ", ");
    let mut parts = vec![];
    if truthy(target.get("description")) {
        let d = string_k(target, "description");
        if !d.starts_with("Variasi request") {
            parts.push(d);
        }
    }
    parts.push(format!("Variasi request di koleksi: {}", joined));
    let desc = parts.join("\n\n");
    obj(target).insert("description".into(), Value::String(desc));
}

/// `toOpenApi(col, { samples })`. `samples` maps request id -> { status, body } (last responses seen in the app).
pub fn to_openapi(col: &Value, samples: &Value) -> (Value, Vec<String>) {
    let mut warnings: Vec<String> = vec![];
    let env = crate::util::active_env(col);
    // vars = Object.assign({}, kvObj(col.vars), env ? kvObj(env.vars) : {})
    let mut vars: HashMap<String, Option<Value>> = HashMap::new();
    let mut add_vars = |list: &[Value]| {
        for x in list.iter().filter(|x| on(x)) {
            vars.insert(string_k(x, "key"), defined(x.get("value")).cloned());
        }
    };
    add_vars(arr(col, "vars"));
    if let Some(e) = env {
        add_vars(arr(e, "vars"));
    }
    let vars = vars;
    static VAR_RE: OnceLock<Regex> = OnceLock::new();
    let var_re = re(&VAR_RE, &format!(r"\{{\{{[{ws}]*([^{{}}]+?)[{ws}]*\}}\}}", ws = js::WS));
    fn resolve_with(vars: &HashMap<String, Option<Value>>, var_re: &Regex, s: Option<&Value>, depth: usize) -> String {
        let src = js::or_empty(s);
        var_re
            .replace_all(&src, |c: &Captures| {
                let n = &c[1];
                match vars.get(n) {
                    Some(v) if depth < 5 => resolve_with(vars, var_re, v.as_ref(), depth + 1),
                    _ => c[0].to_string(),
                }
            })
            .into_owned()
    }
    let resolve = |s: Option<&Value>| resolve_with(&vars, var_re, s, 0);
    let resolve_str = |s: &str| resolve_with(&vars, var_re, Some(&Value::String(s.into())), 0);

    let mut servers: Vec<Value> = vec![];
    let mut add_server = |url: &str, description: Option<String>| {
        if !url.is_empty() && !servers.iter().any(|s| s["url"] == url) {
            servers.push(match description {
                Some(d) => json!({ "url": url, "description": d }),
                None => json!({ "url": url }),
            });
        }
    };
    static PV: OnceLock<Regex> = OnceLock::new();
    static ABS: OnceLock<Regex> = OnceLock::new();
    let pv_re = re(&PV, &format!(r"^\{{\{{[{ws}]*([^{{}}]+?)[{ws}]*\}}\}}({dot}*)$", ws = js::WS, dot = js::DOT));
    let abs_re = re(&ABS, &format!(r"^([a-zA-Z][a-zA-Z0-9+.-]*://[^/]+)({}*)$", js::DOT));
    // -> (server, serverVar, path)
    let split_url = |raw: Option<&Value>| -> (Option<String>, Option<String>, String) {
        let raw = js::or_empty(raw);
        let base = raw.split('?').next().unwrap().split('#').next().unwrap().to_string();
        if let Some(c) = pv_re.captures(&base) {
            let name = c[1].to_string();
            let value = resolve_str(&format!("{{{{{}}}}}", name));
            let unresolved = value.contains("{{");
            let server = if unresolved { format!("{{{}}}", name) } else { value.strip_suffix('/').unwrap_or(&value).to_string() };
            let path = if c[2].is_empty() { "/".to_string() } else { c[2].to_string() };
            return (Some(server), if unresolved { Some(name) } else { None }, path);
        }
        if let Some(c) = abs_re.captures(&base) {
            let path = if c[2].is_empty() { "/".to_string() } else { c[2].to_string() };
            return (Some(c[1].to_string()), None, path);
        }
        let path = if base.starts_with('/') { base } else { format!("/{}", base) };
        (None, None, path)
    };

    let mut doc = json!({
        "openapi": "3.0.3",
        "info": { "title": getu(col, "name"), "version": "1.0.0", "description": if truthy_k(col, "docs") { col["docs"].clone() } else { js::undef() } },
        "servers": [],
        "tags": [],
        "paths": {},
        "components": { "schemas": {}, "securitySchemes": {} },
    });
    let openapi = col.get("openapi").filter(|v| truthy(Some(v)));
    if let Some(oa) = openapi {
        if let Some(Value::Object(sch)) = oa.get("components").filter(|v| truthy(Some(v))).and_then(|c| c.get("schemas")) {
            for (k, v) in js::entries(sch) {
                obj(&mut doc["components"]["schemas"]).insert(k.clone(), v.clone());
            }
        }
        if let Some(Value::Object(defs)) = oa.get("definitions") {
            for (k, v) in js::entries(defs) {
                obj(&mut doc["components"]["schemas"]).insert(k.clone(), v.clone());
            }
        }
    }
    let fix_refs = |s: &Value| -> Value {
        let text = js::stringify(s, None).replace("\"#/definitions/", "\"#/components/schemas/");
        js::parse(&text).unwrap_or(Value::Null)
    };

    let scheme_for = |doc: &mut Value, a: Option<&Value>| -> Option<String> {
        let a = a.filter(|a| truthy(Some(a)))?;
        let ty = js::s(a, "type");
        let ss = &mut doc["components"]["securitySchemes"];
        match ty {
            "none" | "inherit" => None,
            "bearer" => {
                obj(ss).insert("bearerAuth".into(), json!({ "type": "http", "scheme": "bearer" }));
                Some("bearerAuth".into())
            }
            "basic" => {
                obj(ss).insert("basicAuth".into(), json!({ "type": "http", "scheme": "basic" }));
                Some("basicAuth".into())
            }
            "apikey" => {
                let key = js::or_empty(a.get("key"));
                let key = if key.is_empty() { "key".to_string() } else { key };
                let cleaned: String = key.chars().map(|c| if js::is_word(c) || c == '-' { c.to_string() } else { "_".repeat(c.len_utf16()) }).collect();
                let name = format!("apiKey_{}", cleaned);
                let place = if js::s(a, "in") == "query" { "query" } else { "header" };
                let hname = if truthy_k(a, "key") { a["key"].clone() } else { Value::String("X-API-Key".into()) };
                obj(ss).insert(name.clone(), json!({ "type": "apiKey", "in": place, "name": hname }));
                Some(name)
            }
            _ => None,
        }
    };
    let col_scheme = scheme_for(&mut doc, col.get("auth"));
    if let Some(cs) = &col_scheme {
        let mut m = Map::new();
        m.insert(cs.clone(), json!([]));
        obj(&mut doc).insert("security".into(), json!([m]));
    }

    let mut op_ids: HashSet<String> = HashSet::new();
    let mut tag_set: Vec<String> = vec![];
    let mut merged = 0;
    let mut merged_into: Vec<(String, usize)> = vec![];
    static PATH_PARAM: OnceLock<Regex> = OnceLock::new();
    static MULTI_SLASH: OnceLock<Regex> = OnceLock::new();
    let path_param_re = re(&PATH_PARAM, r"/:([A-Za-z_][A-Za-z0-9_-]*)");
    let multi_slash = re(&MULTI_SLASH, r"/{2,}");
    static SKIP_H: OnceLock<Regex> = OnceLock::new();
    let skip_h = re(&SKIP_H, r"^(content-type|authorization|accept|content-length|user-agent|cookie)$");

    let mut requests: Vec<(&Value, Vec<&Value>)> = vec![];
    crate::util::each_request(arr(col, "items"), &mut |r, anc| requests.push((r, anc.to_vec())));

    for (r, folders) in &requests {
        let (server, server_var, raw_path) = split_url(r.get("url"));
        if let Some(server) = &server {
            add_server(server, server_var.as_ref().map(|v| format!("isi variabel {}", v)));
        }
        let mut path_params: Vec<String> = vec![];
        let p = path_param_re
            .replace_all(&raw_path, |c: &Captures| {
                path_params.push(c[1].to_string());
                format!("/{{{}}}", &c[1])
            })
            .into_owned();
        let p = var_re
            .replace_all(&p, |c: &Captures| {
                path_params.push(c[1].to_string());
                format!("{{{}}}", &c[1])
            })
            .into_owned();
        let mut p = multi_slash.replace_all(&p, "/").into_owned();
        if p.is_empty() {
            p = "/".into();
        }
        if js::utf16_len(&p) > 1 {
            if let Some(x) = p.strip_suffix('/') {
                p = x.to_string();
            }
        }
        let method_orig = string_k(r, "method");
        let method = method_orig.to_lowercase();
        if !["get", "post", "put", "patch", "delete", "head", "options"].contains(&method.as_str()) {
            continue;
        }
        if !doc["paths"].get(&p).map(|x| truthy(Some(x))).unwrap_or(false) {
            obj(&mut doc["paths"]).insert(p.clone(), json!({}));
        }
        let existing = doc["paths"][&p].get(&method).is_some();
        let base_id = camel(&string_k(r, "name"));
        let mut op_id = base_id.clone();
        if !existing {
            let mut i = 2;
            while op_ids.contains(&op_id) {
                op_id = format!("{}{}", base_id, i);
                i += 1;
            }
            op_ids.insert(op_id.clone());
        }
        let names: Vec<Option<&Value>> = folders.iter().map(|f| get(f, "name")).collect();
        let tag = js::join(&names, " / ");
        if !tag.is_empty() && !tag_set.contains(&tag) {
            tag_set.push(tag.clone());
        }

        let mut parameters: Vec<Value> = vec![];
        let mut uniq: Vec<String> = vec![];
        for n in &path_params {
            if !uniq.contains(n) {
                uniq.push(n.clone());
            }
        }
        for n in &uniq {
            let pp = arr(r, "pathParams").iter().find(|x| x.get("key") == Some(&Value::String(n.clone())));
            let ex: Option<String> = match pp {
                Some(pp) => Some(resolve(pp.get("value"))),
                None => match vars.get(n) {
                    Some(Some(v)) => Some(resolve(Some(v))),
                    _ => None,
                },
            };
            let exs = ex.clone().unwrap_or_default();
            let mut prm = json!({ "name": n, "in": "path", "required": true, "schema": { "type": if is_int_str(&exs) { "integer" } else { "string" } } });
            if !exs.is_empty() && !exs.contains("{{") {
                obj(&mut prm).insert("example".into(), if is_int_str(&exs) { js::num_val(js::to_number(&exs)) } else { Value::String(exs) });
            }
            parameters.push(prm);
        }
        let url_s = js::or_empty(r.get("url"));
        let q = url_s.split('?').nth(1);
        let mut seen_q: HashSet<String> = HashSet::new();
        let mut add_q = |parameters: &mut Vec<Value>, key: Option<&Value>, value: Option<&Value>, enabled: bool| {
            if !truthy(key) {
                return;
            }
            let key = string(key);
            if seen_q.contains(&key) {
                return;
            }
            seen_q.insert(key.clone());
            let ex = resolve(value);
            let mut prm = json!({ "name": key, "in": "query", "required": false, "schema": { "type": if is_int_str(&ex) { "integer" } else { "string" } } });
            if !ex.is_empty() && !ex.contains("{{") {
                obj(&mut prm).insert("example".into(), if is_int_str(&ex) { js::num_val(js::to_number(&ex)) } else { Value::String(ex) });
            }
            if !enabled {
                obj(&mut prm).insert("description".into(), json!("(nonaktif di koleksi)"));
            }
            parameters.push(prm);
        };
        if let Some(q) = q {
            for part in q.split('&').filter(|x| !x.is_empty()) {
                match part.find('=') {
                    None => add_q(&mut parameters, Some(&Value::String(part.into())), Some(&Value::String(String::new())), true),
                    Some(i) => add_q(&mut parameters, Some(&Value::String(part[..i].into())), Some(&Value::String(part[i + 1..].into())), true),
                }
            }
        }
        for x in arr(r, "params") {
            if x.get("enabled") == Some(&Value::Bool(false)) {
                add_q(&mut parameters, get(x, "key"), get(x, "value"), false);
            }
        }
        let mut hdrs: Vec<&Value> = arr(col, "headers").iter().collect();
        for f in folders {
            hdrs.extend(arr(f, "headers"));
        }
        hdrs.extend(arr(r, "headers"));
        for hd in hdrs.into_iter().filter(|h| on(h)) {
            let key = string_k(hd, "key");
            if skip_h.is_match(&key.to_ascii_lowercase()) || parameters.iter().any(|x| js::s(x, "in") == "header" && js::s(x, "name").to_lowercase() == key.to_lowercase()) {
                continue;
            }
            let ex = resolve(hd.get("value"));
            let mut prm = json!({ "name": hd["key"].clone(), "in": "header", "required": false, "schema": { "type": "string" } });
            if !ex.is_empty() && !ex.contains("{{") {
                obj(&mut prm).insert("example".into(), Value::String(ex));
            }
            parameters.push(prm);
        }

        let mut op = json!({
            "tags": if tag.is_empty() { js::undef() } else { json!([tag]) },
            "summary": getu(r, "name"),
            "description": if truthy_k(r, "docs") { r["docs"].clone() } else { js::undef() },
            "operationId": op_id,
            "parameters": if parameters.is_empty() { js::undef() } else { Value::Array(parameters) },
        });
        let default_body = json!({ "mode": "none" });
        let b = r.get("body").filter(|b| truthy(Some(b))).unwrap_or(&default_body);
        let mode = js::s(b, "mode");
        if mode == "json" {
            let media = match parse_loose_json(b.get("content")) {
                Some(ex) => json!({ "schema": infer_schema(&ex), "example": ex }),
                None => json!({ "schema": { "type": "object" }, "example": getu(b, "content") }),
            };
            obj(&mut op).insert("requestBody".into(), json!({ "required": true, "content": { "application/json": media } }));
        } else if mode == "form" || mode == "multipart" {
            let ct = if mode == "form" { "application/x-www-form-urlencoded" } else { "multipart/form-data" };
            let mut properties = Map::new();
            let mut example = Map::new();
            for f in arr(b, "form").iter().filter(|x| truthy_k(x, "key")) {
                let k = string_k(f, "key");
                let is_file = js::s(f, "type") == "file";
                properties.insert(k.clone(), if is_file { json!({ "type": "string", "format": "binary" }) } else { json!({ "type": "string" }) });
                if !is_file {
                    example.insert(k, Value::String(resolve(f.get("value"))));
                }
            }
            let mut media = json!({ "schema": { "type": "object", "properties": properties } });
            if !example.is_empty() {
                obj(&mut media).insert("example".into(), Value::Object(example));
            }
            let mut content = Map::new();
            content.insert(ct.into(), media);
            obj(&mut op).insert("requestBody".into(), json!({ "required": true, "content": content }));
        } else if mode == "text" || mode == "xml" {
            let ct = if mode == "xml" { "application/xml" } else { "text/plain" };
            let ex = if truthy_k(b, "content") { b["content"].clone() } else { json!("") };
            let mut content = Map::new();
            content.insert(ct.into(), json!({ "schema": { "type": "string" }, "example": ex }));
            obj(&mut op).insert("requestBody".into(), json!({ "required": true, "content": content }));
        }

        let mut responses = Map::new();
        if let Some(rs) = r.get("responseSchemas").filter(|x| truthy(Some(x))) {
            for (code, schema) in js::obj_entries(rs) {
                let is_empty = truthy(Some(schema)) && truthy(schema.get("description")) && schema.as_object().map(|m| m.len() == 1).unwrap_or(false);
                let v = if is_empty {
                    json!({ "description": schema["description"].clone() })
                } else {
                    json!({ "description": if code == "default" { "Respons lain".to_string() } else { format!("Status {}", code) }, "content": { "application/json": { "schema": fix_refs(schema) } } })
                };
                responses.insert(code, v);
            }
        }
        let sample = r.get("id").and_then(|id| match id {
            Value::String(s) => samples.get(s),
            other => samples.get(string(Some(other))),
        });
        if let Some(sample) = sample.filter(|s| truthy(Some(s))) {
            if truthy(sample.get("status")) {
                let code = string(sample.get("status"));
                if !truthy(responses.get(&code)) {
                    let parsed = match sample.get("body") {
                        None | Some(Value::Null) => None,
                        Some(b) => js::parse(&string(Some(b))),
                    };
                    let v = match parsed {
                        Some(p) => json!({ "description": format!("Contoh dari response terakhir (status {})", code), "content": { "application/json": { "schema": infer_schema(&p), "example": p } } }),
                        None => json!({ "description": format!("Contoh dari response terakhir (status {})", code) }),
                    };
                    responses.insert(code, v);
                }
            }
        }
        if responses.is_empty() {
            responses.insert("200".into(), json!({ "description": "OK" }));
        }
        obj(&mut op).insert("responses".into(), Value::Object(responses));

        let r_auth = r.get("auth").filter(|a| truthy(Some(a)));
        let r_type = r_auth.map(|a| js::s(a, "type")).unwrap_or("");
        let scheme = if r_auth.is_some() && r_auth.unwrap().get("type") != Some(&json!("inherit")) { scheme_for(&mut doc, r_auth) } else { None };
        let sec = |s: &str| {
            let mut m = Map::new();
            m.insert(s.into(), json!([]));
            json!([m])
        };
        if r_auth.is_some() && r_type == "none" && col_scheme.is_some() {
            obj(&mut op).insert("security".into(), json!([]));
        } else if scheme.is_some() && scheme != col_scheme {
            obj(&mut op).insert("security".into(), sec(scheme.as_ref().unwrap()));
        } else if r_auth.is_some() && r_auth.unwrap().get("type") == Some(&json!("inherit")) {
            let fa = folders.iter().rev().find(|f| {
                let a = f.get("auth").filter(|a| truthy(Some(a)));
                a.is_some() && a.unwrap().get("type") != Some(&json!("inherit"))
            });
            if let Some(fa) = fa {
                let fs = scheme_for(&mut doc, fa.get("auth"));
                if fa["auth"].get("type") == Some(&json!("none")) {
                    obj(&mut op).insert("security".into(), json!([]));
                } else if fs.is_some() && fs != col_scheme {
                    obj(&mut op).insert("security".into(), sec(fs.as_ref().unwrap()));
                }
            }
        }
        if existing {
            let name = getu(r, "name");
            merge_operation(&mut doc["paths"][&p][&method], op, &name);
            merged += 1;
            let key = format!("{} {}", method_orig, p);
            match merged_into.iter_mut().find(|e| e.0 == key) {
                Some(e) => e.1 += 1,
                None => merged_into.push((key, 2)),
            }
        } else {
            obj(&mut doc["paths"][&p]).insert(method.clone(), op);
        }
    }

    let mut servers_v = if servers.is_empty() { vec![json!({ "url": "/" })] } else { servers };
    static SRV_VAR: OnceLock<Regex> = OnceLock::new();
    let srv_var = re(&SRV_VAR, r"^\{([^{}]+)\}$");
    for s in servers_v.iter_mut() {
        let url = js::s(s, "url").to_string();
        if let Some(c) = srv_var.captures(&url) {
            let mut vars = Map::new();
            vars.insert(c[1].to_string(), json!({ "default": "http://localhost" }));
            obj(s).insert("variables".into(), Value::Object(vars));
            warnings.push(format!("Variabel \"{}\" tidak punya nilai di environment aktif; server diisi placeholder.", &c[1]));
        }
    }
    doc["servers"] = Value::Array(servers_v);
    doc["tags"] = Value::Array(tag_set.iter().map(|n| json!({ "name": n })).collect());
    if tag_set.is_empty() {
        obj(&mut doc).shift_remove("tags");
    }
    if js::entries(doc["components"]["securitySchemes"].as_object().unwrap()).is_empty() {
        obj(&mut doc["components"]).shift_remove("securitySchemes");
    }
    if js::entries(doc["components"]["schemas"].as_object().unwrap()).is_empty() {
        obj(&mut doc["components"]).shift_remove("schemas");
    }
    if doc["components"].as_object().unwrap().is_empty() {
        obj(&mut doc).shift_remove("components");
    }
    if arr(col, "environments").len() > 1 {
        let e = match env {
            Some(e) => format!(" (\"{}\")", string_k(e, "name")),
            None => String::new(),
        };
        warnings.push(format!("Nilai server/contoh diambil dari environment aktif{}.", e));
    }
    if merged > 0 {
        let mut sorted = merged_into.clone();
        sorted.sort_by(|a, b| b.1.cmp(&a.1)); // stable, like Array.prototype.sort
        let top = sorted.iter().take(3).map(|(k, n)| format!("{} ({} request)", k, n)).collect::<Vec<_>>().join(", ");
        warnings.insert(0, format!("{} request memakai path+method yang sama dengan request lain; digabung ke satu operasi sebagai contoh (examples) body/response. Terbanyak: {}.", merged, top));
    }
    let script_count = requests
        .iter()
        .filter(|(r, _)| {
            let t = |k: &str| !js::trim(&js::or_empty(r.get(k))).is_empty();
            t("preScript") || t("postScript") || t("tests") || arr(r, "asserts").iter().any(on)
        })
        .count();
    if script_count > 0 {
        warnings.push(format!("Script, tests, dan assertion ({} request) tidak ada padanannya di OpenAPI dan tidak ikut di-export.", script_count));
    }
    (js::normalize(&doc), warnings)
}
