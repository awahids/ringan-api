//! OpenAPI 3.x / Swagger 2.0 (JSON or YAML, already parsed).

use super::common::*;
use super::jsutil::*;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

fn deref<'a>(spec: &'a Value, x: Option<&'a Value>) -> Option<&'a Value> {
    let mut x = x;
    let mut depth = 0;
    while depth < 30 {
        let Some(Value::Object(m)) = x else { break };
        let Some(Value::String(r)) = m.get("$ref") else { break };
        if !r.starts_with("#/") {
            break;
        }
        let mut o: Option<&'a Value> = Some(spec);
        for k in r[2..].split('/') {
            let k = k.replace("~1", "/").replace("~0", "~");
            o = if truthy(o) { prop(o, &k) } else { None };
        }
        x = o;
        depth += 1;
    }
    x
}

/// `Object.entries(x)` for the shapes met in specs.
fn entries(v: Option<&Value>) -> Vec<(String, Value)> {
    match v {
        Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        Some(Value::String(s)) => s.chars().enumerate().map(|(i, c)| (i.to_string(), json!(c.to_string()))).collect(),
        _ => vec![],
    }
}
fn values(v: Option<&Value>) -> Vec<&Value> {
    match v {
        Some(Value::Object(m)) => m.values().collect(),
        Some(Value::Array(a)) => a.iter().collect(),
        _ => vec![],
    }
}
fn keys(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(Value::Array(a)) => (0..a.len()).map(|i| i.to_string()).collect(),
        _ => vec![],
    }
}
fn ci_contains(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(needle)
}

fn sample(spec: &Value, schema: Option<&Value>, depth: usize) -> Value {
    let schema = deref(spec, schema);
    if !truthy(schema) || depth > 6 {
        return Value::Null;
    }
    let Some(Value::Object(s)) = schema else { return Value::Null };
    if let Some(e) = s.get("example") {
        return e.clone();
    }
    if let Some(d) = s.get("default") {
        return d.clone();
    }
    if let Some(Value::Array(e)) = s.get("enum") {
        if !e.is_empty() {
            return e[0].clone();
        }
    }
    if truthy(s.get("allOf")) {
        let mut out = Map::new();
        for sub in arr(s.get("allOf")) {
            let v = sample(spec, Some(sub), depth + 1);
            match v {
                Value::Object(m) => {
                    for (k, x) in m {
                        out.insert(k, x);
                    }
                }
                Value::Array(a) => {
                    for (i, x) in a.into_iter().enumerate() {
                        out.insert(i.to_string(), x);
                    }
                }
                _ => {}
            }
        }
        return Value::Object(js_order_obj(out));
    }
    let one = if truthy(s.get("oneOf")) { s.get("oneOf") } else { s.get("anyOf") };
    if truthy(one) {
        return sample(spec, prop(one, "0"), depth + 1);
    }
    let ty = match s.get("type") {
        Some(Value::Array(a)) => a.first(),
        x => x,
    };
    if is_str(ty, "object") || truthy(s.get("properties")) {
        let mut o = Map::new();
        for (k, v) in entries(Some(&or(s.get("properties"), json!({})))) {
            o.insert(k, sample(spec, Some(&v), depth + 1));
        }
        return Value::Object(js_order_obj(o));
    }
    if is_str(ty, "array") {
        return json!([sample(spec, s.get("items"), depth + 1)]);
    }
    if is_str(ty, "integer") || is_str(ty, "number") {
        return json!(0);
    }
    if is_str(ty, "boolean") {
        return json!(true);
    }
    if is_str(ty, "string") {
        let f = s.get("format");
        if is_str(f, "date-time") {
            return json!("1970-01-01T00:00:00.000Z");
        }
        if is_str(f, "date") {
            return json!("2024-01-01");
        }
        if is_str(f, "email") {
            return json!("user@example.com");
        }
        if is_str(f, "uuid") {
            return json!("00000000-0000-0000-0000-000000000000");
        }
        return json!("string");
    }
    Value::Null
}

fn param_example(spec: &Value, p: &Value) -> String {
    let po = Some(p);
    let mut v: Option<Value> = get(po, "example").filter(|x| !x.is_null()).cloned();
    if v.is_none() {
        let ps = get(po, "schema");
        let x: Option<Value> = if !truthy(ps) {
            ps.cloned()
        } else {
            let d = deref(spec, ps);
            if !truthy(d) {
                d.cloned()
            } else {
                [get(d, "example"), get(d, "default")]
                    .into_iter()
                    .flatten()
                    .find(|x| !x.is_null())
                    .cloned()
                    .or_else(|| match get(d, "enum") {
                        Some(e) if truthy(Some(e)) => prop(Some(e), "0").cloned(),
                        _ => None,
                    })
            }
        };
        v = if nullish(x.as_ref()) { get(po, "default").cloned() } else { x };
    }
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x @ (Value::Object(_) | Value::Array(_))) => js_stringify(&x, false),
        Some(x) => js_string(Some(&x)),
    }
}

fn response_schemas(spec: &Value, op: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let empty = json!({});
    for (code, raw) in entries(Some(&or(op.get("responses"), json!({})))) {
        let d = deref(spec, Some(&raw)).cloned();
        let resp = if truthy(d.as_ref()) { d.unwrap() } else { empty.clone() };
        let ro = Some(&resp);
        let mut schema: Option<Value> = None;
        let content = get(ro, "content");
        if truthy(content) {
            let ks = keys(content);
            if let Some(t) = ks.iter().find(|t| ci_contains(t, "json")) {
                let s = get(prop(content, t), "schema");
                schema = if truthy(s) { s.cloned() } else { None };
            }
        } else if truthy(get(ro, "schema")) {
            schema = get(ro, "schema").cloned();
        }
        if truthy(schema.as_ref()) {
            out.insert(code.to_uppercase(), schema.unwrap());
        } else if code.starts_with('2') && !truthy(content) && !truthy(get(ro, "schema")) {
            out.insert(code.clone(), json!({ "description": "tanpa body" }));
        }
    }
    out
}

enum Slot {
    Req(Value),
    Folder(usize),
}

pub fn from_openapi(spec: &Value) -> Value {
    let so = Some(spec);
    let mut base = String::new();
    if truthy(get(so, "swagger")) {
        let scheme = or_str(prop(get(so, "schemes"), "0").filter(|_| truthy(get(so, "schemes"))), "https");
        base = format!(
            "{}://{}{}",
            js_string(Some(&scheme)),
            js_string(Some(&or_str(get(so, "host"), "localhost"))),
            js_string(Some(&or_str(get(so, "basePath"), "")))
        );
    } else if truthy(get(so, "servers")) && truthy(prop(get(so, "servers"), "0")) {
        let s = prop(get(so, "servers"), "0");
        let url = js_string(Some(&or_str(get(s, "url"), "")));
        static VAR: OnceLock<Regex> = OnceLock::new();
        base = re(r"\{([^}]+)\}", &VAR)
            .replace_all(&url, |c: &regex::Captures| {
                let d = get(get(get(s, "variables"), &c[1]), "default");
                if truthy(get(s, "variables")) && truthy(get(get(s, "variables"), &c[1])) && truthy(d) {
                    js_string(d)
                } else {
                    c[0].to_string()
                }
            })
            .into_owned();
    }
    if base.ends_with('/') {
        base.pop();
    }
    let mut col = new_collection(&json!({
        "name": or_str(get(get(so, "info"), "title"), "OpenAPI"),
        "vars": [kv_s("baseUrl", &base, true)],
    }));
    set(
        &mut col,
        "openapi",
        json!({
            "components": { "schemas": or(get(get(so, "components"), "schemas"), json!({})) },
            "definitions": or(get(so, "definitions"), json!({})),
        }),
    );
    let schemes_v = {
        let a = get(get(so, "components"), "securitySchemes");
        if truthy(a) {
            a
        } else {
            get(so, "securityDefinitions")
        }
    };
    let sch: Vec<Option<&Value>> = values(schemes_v).into_iter().map(|s| deref(spec, Some(s))).collect();
    let ty = |s: &Option<&Value>, t: &str| truthy(*s) && is_str(get(*s, "type"), t);
    let scheme_has = |s: &Option<&Value>, w: &str| ci_contains(&js_string(Some(&or_str(get(*s, "scheme"), ""))), w);
    let mut vars: Vec<Value> = col["vars"].as_array().cloned().unwrap_or_default();
    if sch.iter().any(|s| (ty(s, "http") && scheme_has(s, "bearer")) || ty(s, "oauth2") || ty(s, "openIdConnect")) {
        set(&mut col, "auth", json!({ "type": "bearer", "token": "{{token}}" }));
        vars.push(kv_s("token", "", true));
    } else if sch.iter().any(|s| ty(s, "http") && scheme_has(s, "basic")) || sch.iter().any(|s| ty(s, "basic")) {
        set(&mut col, "auth", json!({ "type": "basic", "username": "{{username}}", "password": "{{password}}" }));
        vars.push(kv_s("username", "", true));
        vars.push(kv_s("password", "", true));
    } else if let Some(ak) = sch.iter().find(|s| ty(s, "apiKey")) {
        set(
            &mut col,
            "auth",
            json!({
                "type": "apikey",
                "key": or_str(get(*ak, "name"), "X-API-Key"),
                "value": "{{apiKey}}",
                "in": if is_str(get(*ak, "in"), "query") { "query" } else { "header" },
            }),
        );
        vars.push(kv_s("apiKey", "", true));
    }
    set(&mut col, "vars", Value::Array(vars));

    let mut top: Vec<Slot> = vec![];
    let mut folders: Vec<(Value, Vec<Value>)> = vec![];
    let mut by_tag: HashMap<String, usize> = HashMap::new();
    static PATH_VAR: OnceLock<Regex> = OnceLock::new();
    let path_var = re(r"\{([^}]+)\}", &PATH_VAR);
    let empty = json!({});

    let paths = or(get(so, "paths"), json!({}));
    let path_list: Vec<(String, &Value)> = match get(so, "paths") {
        Some(Value::Object(m)) if truthy(Some(&paths)) => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
        _ => vec![],
    };
    for (p, ops_raw) in path_list {
        let ops = deref(spec, Some(ops_raw)).filter(|v| truthy(Some(v))).unwrap_or(&empty);
        let oo = Some(ops);
        let common: Vec<&Value> = arr(get(oo, "parameters")).iter().collect();
        for method in ["get", "post", "put", "patch", "delete", "head", "options"] {
            let op = get(oo, method);
            if !truthy(op) {
                continue;
            }
            let op_v = op.unwrap();
            let params: Vec<&Value> = common
                .iter()
                .copied()
                .chain(arr(get(op, "parameters")).iter())
                .filter_map(|x| deref(spec, Some(x)))
                .filter(|x| truthy(Some(x)))
                .collect();
            let p_in = |x: &Value, w: &str| is_str(x.get("in"), w);
            let upper = method.to_uppercase();
            let name = {
                let s = get(op, "summary");
                if truthy(s) {
                    s.unwrap().clone()
                } else {
                    or(get(op, "operationId"), json!(format!("{} {}", upper, p)))
                }
            };
            let mut r = new_request(&json!({ "name": name, "method": method }));
            let qparams: Vec<Value> = params
                .iter()
                .filter(|x| p_in(x, "query"))
                .map(|q| kv(q.get("name"), Some(&json!(param_example(spec, q))), truthy(q.get("required"))))
                .collect();
            let enabled_q = qparams
                .iter()
                .filter(|q| q["enabled"] == json!(true))
                .map(|q| format!("{}={}", q["key"].as_str().unwrap_or(""), q["value"].as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join("&");
            let url = format!(
                "{{{{baseUrl}}}}{}{}",
                path_var.replace_all(&p, ":$1"),
                if enabled_q.is_empty() { String::new() } else { format!("?{}", enabled_q) }
            );
            set(&mut r, "url", json!(url));
            let param_keys: Vec<Value> = qparams.iter().map(|x| x["key"].clone()).collect();
            set(&mut r, "params", Value::Array(qparams));
            let pp: Vec<Value> = params
                .iter()
                .filter(|x| p_in(x, "path"))
                .map(|x| kv(x.get("name"), Some(&json!(param_example(spec, x))), true))
                .collect();
            set(&mut r, "pathParams", Value::Array(pp));
            let hd: Vec<Value> = params
                .iter()
                .filter(|x| p_in(x, "header"))
                .map(|x| kv(x.get("name"), Some(&json!(param_example(spec, x))), truthy(x.get("required"))))
                .collect();
            set(&mut r, "headers", Value::Array(hd));

            let rb = deref(spec, get(op, "requestBody"));
            if truthy(rb) && truthy(get(rb, "content")) {
                let content = get(rb, "content");
                let types = keys(content);
                let pick = types
                    .iter()
                    .find(|t| ci_contains(t, "json"))
                    .or_else(|| types.iter().find(|t| ci_contains(t, "x-www-form-urlencoded")))
                    .or_else(|| types.iter().find(|t| ci_contains(t, "multipart")))
                    .or(types.first())
                    .cloned();
                let pick_s = pick.clone().unwrap_or_else(|| "undefined".into());
                let media = pick.as_deref().and_then(|k| prop(content, k)).filter(|m| truthy(Some(m))).unwrap_or(&empty);
                let mo = Some(media);
                let ex: Option<Value> = if let Some(e) = get(mo, "example") {
                    Some(e.clone())
                } else if truthy(get(mo, "examples")) {
                    let first = values(get(mo, "examples")).into_iter().next();
                    let d = deref(spec, first).filter(|v| truthy(Some(v))).unwrap_or(&empty);
                    get(Some(d), "value").cloned()
                } else {
                    Some(sample(spec, get(mo, "schema"), 0))
                };
                let body = if ci_contains(&pick_s, "json") {
                    let v = if nullish(ex.as_ref()) { json!({}) } else { ex.clone().unwrap() };
                    json!({ "mode": "json", "content": js_stringify(&v, true), "form": [] })
                } else if ci_contains(&pick_s, "x-www-form-urlencoded") {
                    let src = if truthy(ex.as_ref()) { ex.clone().unwrap() } else { json!({}) };
                    let form: Vec<Value> = entries(Some(&src)).iter().map(|(k, v)| kv(Some(&json!(k)), Some(v), true)).collect();
                    json!({ "mode": "form", "content": "", "form": form })
                } else if ci_contains(&pick_s, "multipart") {
                    let ms = deref(spec, get(mo, "schema")).filter(|v| truthy(Some(v)));
                    let props_v = or(get(ms, "properties"), json!({}));
                    let exv = if truthy(ex.as_ref()) { ex.clone() } else { None };
                    let form: Vec<Value> = entries(Some(&props_v))
                        .iter()
                        .map(|(k, v)| {
                            let dv = deref(spec, Some(v)).filter(|x| truthy(Some(x)));
                            if is_str(get(dv, "format"), "binary") {
                                extend(kv_s(k, "", true), vec![("type", json!("file"))])
                            } else {
                                extend(kv(Some(&json!(k)), prop(exv.as_ref(), k), true), vec![("type", json!("text"))])
                            }
                        })
                        .collect();
                    json!({ "mode": "multipart", "content": "", "form": form })
                } else {
                    let mode = if ci_contains(&pick_s, "xml") { "xml" } else { "text" };
                    let c = match &ex {
                        Some(Value::String(s)) => s.clone(),
                        _ => String::new(),
                    };
                    json!({ "mode": mode, "content": c, "form": [] })
                };
                set(&mut r, "body", body);
            } else {
                let bp = params.iter().find(|x| p_in(x, "body"));
                let fd: Vec<&&Value> = params.iter().filter(|x| p_in(x, "formData")).collect();
                if let Some(bp) = bp {
                    let s = sample(spec, bp.get("schema"), 0);
                    let v = if s.is_null() { json!({}) } else { s };
                    set(&mut r, "body", json!({ "mode": "json", "content": js_stringify(&v, true), "form": [] }));
                } else if !fd.is_empty() {
                    let mode = if fd.iter().any(|x| is_str(x.get("type"), "file")) { "multipart" } else { "form" };
                    let form: Vec<Value> = fd
                        .iter()
                        .map(|x| {
                            extend(
                                kv(x.get("name"), Some(&json!(param_example(spec, x))), truthy(x.get("required"))),
                                vec![("type", json!(if is_str(x.get("type"), "file") { "file" } else { "text" }))],
                            )
                        })
                        .collect();
                    set(&mut r, "body", json!({ "mode": mode, "content": "", "form": form }));
                }
            }
            let mut docs_parts: Vec<String> = vec![];
            if truthy(get(op, "description")) {
                docs_parts.push(js_string(get(op, "description")));
            }
            if truthy(get(op, "operationId")) {
                docs_parts.push(format!("operationId: {}", js_string(get(op, "operationId"))));
            }
            let docs = docs_parts.join("\n\n");
            set(&mut r, "docs", json!(docs));
            let schemas = response_schemas(spec, op_v);
            if !schemas.is_empty() {
                set(&mut r, "responseSchemas", Value::Object(schemas));
                set(&mut r, "schemaCheck", json!(true));
            }
            set(&mut r, "specKey", json!(format!("{} {}", upper, p)));
            let n = r["name"].clone();
            set(&mut r, "specName", n);
            set(&mut r, "specDocs", json!(docs));
            let h = body_hash(&r["body"]);
            set(&mut r, "specBodyHash", json!(h));
            set(&mut r, "specParamKeys", Value::Array(param_keys));

            let tags = get(op, "tags");
            let tag = if truthy(tags) { prop(tags, "0") } else { tags };
            if !truthy(tag) {
                top.push(Slot::Req(r));
            } else {
                let t = tag.unwrap();
                let key = serde_json::to_string(t).unwrap_or_default();
                let idx = match by_tag.get(&key) {
                    Some(i) => *i,
                    None => {
                        folders.push((new_folder(&json!({ "name": t })), vec![]));
                        let i = folders.len() - 1;
                        by_tag.insert(key, i);
                        top.push(Slot::Folder(i));
                        i
                    }
                };
                folders[idx].1.push(r);
            }
        }
    }
    let mut folders: Vec<Option<(Value, Vec<Value>)>> = folders.into_iter().map(Some).collect();
    let items: Vec<Value> = top
        .into_iter()
        .map(|s| match s {
            Slot::Req(r) => r,
            Slot::Folder(i) => {
                let (mut f, items) = folders[i].take().unwrap();
                set(&mut f, "items", Value::Array(items));
                f
            }
        })
        .collect();
    set(&mut col, "items", Value::Array(items));
    col
}
