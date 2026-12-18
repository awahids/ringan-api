//! Postman Collection v2.1 export (lib/exporters.js `toPostman`, `assertsToPm`).

use super::js::{self, arr, get, getu, on, or_val, quote, string, string_k, truthy, truthy_k};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

const PM_SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

const PM_SHIM_POST: &str = concat!(
    "// --- shim Ringan/Bruno -> Postman (dibuat otomatis saat export) ---\n",
    "const res = (() => { let body; try { body = pm.response.json(); } catch (e) { body = pm.response.text(); } const getHeader = (n) => pm.response.headers.get(n);\n",
    "  const r = (path) => String(path).split(/[.[\\]]/).filter(Boolean).reduce((o, k) => (o == null ? undefined : o[k]), body);\n",
    "  return Object.assign(r, { status: pm.response.code, statusText: pm.response.status, body, responseTime: pm.response.responseTime, headers: pm.response.headers.toObject(),\n",
    "    getStatus: () => pm.response.code, getBody: () => body, getHeader, getHeaders: () => pm.response.headers.toObject(), getResponseTime: () => pm.response.responseTime }); })();",
);
const PM_SHIM_COMMON: &str = concat!(
    "const bru = { getEnvVar: (k) => pm.environment.get(k), setEnvVar: (k, v) => pm.environment.set(k, v), deleteEnvVar: (k) => pm.environment.unset(k),\n",
    "  getVar: (k) => pm.variables.get(k), setVar: (k, v) => pm.variables.set(k, v), deleteVar: (k) => pm.variables.unset(k),\n",
    "  getCollectionVar: (k) => pm.collectionVariables.get(k), interpolate: (s) => pm.variables.replaceIn(s), setNextRequest: (n) => postman.setNextRequest(n),\n",
    "  sleep: (ms) => new Promise((r) => setTimeout(r, ms)) };\n",
    "const test = pm.test; const expect = pm.expect;",
);
const PM_SHIM_PRE: &str = concat!(
    "// --- shim Ringan/Bruno -> Postman (dibuat otomatis saat export) ---\n",
    "const req = { getUrl: () => pm.request.url.toString(), setUrl: (u) => pm.request.url.update(u), getMethod: () => pm.request.method, setMethod: (m) => { pm.request.method = m; },\n",
    "  getHeader: (n) => pm.request.headers.get(n), setHeader: (n, v) => pm.request.headers.upsert({ key: n, value: String(v) }), deleteHeader: (n) => pm.request.headers.remove(n),\n",
    "  getBody: () => { try { return JSON.parse(pm.request.body.raw); } catch (e) { return pm.request.body && pm.request.body.raw; } },\n",
    "  setBody: (b) => { pm.request.body.update(typeof b === 'string' ? b : JSON.stringify(b)); } };",
);

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

fn uses_bru_api(code: &str) -> bool {
    static A: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    let ws = js::WS;
    let a = re(&A, &format!(r"(?-u:\b)(bru|res|req)[{ws}]*[.(]|(?-u:\b)test[{ws}]*\(|(?-u:\b)expect[{ws}]*\("));
    let b = re(&B, &format!(r"(?m)^[{ws}]*(const|let|var)[{ws}]+(res|bru|req)(?-u:\b)"));
    a.is_match(code) && !b.is_match(code)
}

fn js_str_lit(s: &str) -> String {
    quote(s)
}

/// Converts declarative assertions ("res.status: eq 200") into a Postman test script.
pub fn asserts_to_pm(asserts: &[Value]) -> String {
    let list: Vec<&Value> = asserts.iter().filter(|a| on(a)).collect();
    if list.is_empty() {
        return String::new();
    }
    static NUMLIKE: OnceLock<Regex> = OnceLock::new();
    static LIT: OnceLock<Regex> = OnceLock::new();
    static QUOTED: OnceLock<Regex> = OnceLock::new();
    static HDR: OnceLock<Regex> = OnceLock::new();
    static OP: OnceLock<Regex> = OnceLock::new();
    let numlike = re(&NUMLIKE, r"^-?[0-9]+(\.[0-9]+)?$");
    let lit = re(&LIT, r"^(true|false|null)$");
    let quoted = re(&QUOTED, &format!(r#"^["']{}*["']$"#, js::DOT));
    let hdr = re(&HDR, &format!(r"^res\.headers\.({}+)$", js::DOT));
    let opre = re(&OP, &format!(r"^[{ws}]*([A-Za-z0-9_]+)[{ws}]*((?s:.)*)$", ws = js::WS));

    let lhs = |k: &str| -> String {
        let t = js::trim(k);
        if let Some(c) = hdr.captures(t) {
            return format!("pm.response.headers.get({})", js_str_lit(&c[1]));
        }
        if t == "res.status" {
            return "pm.response.code".into();
        }
        if t == "res.responseTime" {
            return "pm.response.responseTime".into();
        }
        if t.starts_with("res.body") {
            return format!("__body{}", &t[8..]);
        }
        format!("({})", k)
    };
    let rhs = |s: &str| -> String {
        let s = js::trim(s);
        if numlike.is_match(s) || lit.is_match(s) {
            return s.to_string();
        }
        if quoted.is_match(s) {
            let inner: String = {
                let mut c = s.chars();
                c.next();
                c.next_back();
                c.collect()
            };
            return js_str_lit(&inner);
        }
        if (s.starts_with('[') || s.starts_with('{')) && js::parse(s).is_some() {
            return s.to_string();
        }
        js_str_lit(s)
    };
    let number = |s: &str| js::num(js::to_number(s));

    let mut lines = vec![
        "// --- assertion dari Ringan (dibuat otomatis saat export) ---".to_string(),
        "let __body; try { __body = pm.response.json(); } catch (e) { __body = pm.response.text(); }".to_string(),
    ];
    for a in list {
        let value = js::or_empty(a.get("value"));
        let (op, arg) = match opre.captures(&value) {
            Some(c) => (c[1].to_string(), c[2].to_string()),
            None => ("eq".to_string(), String::new()),
        };
        let key = string_k(a, "key");
        let v = lhs(&key);
        let list_of = |arg: &str| arg.split(',').map(|x| rhs(x)).collect::<Vec<_>>().join(", ");
        let body = match op.as_str() {
            "eq" => format!("pm.expect({v}).to.eql({});", rhs(&arg)),
            "neq" => format!("pm.expect({v}).to.not.eql({});", rhs(&arg)),
            "gt" => format!("pm.expect({v}).to.be.above({});", number(&arg)),
            "gte" => format!("pm.expect({v}).to.be.at.least({});", number(&arg)),
            "lt" => format!("pm.expect({v}).to.be.below({});", number(&arg)),
            "lte" => format!("pm.expect({v}).to.be.at.most({});", number(&arg)),
            "contains" => format!("pm.expect({v}).to.include({});", rhs(&arg)),
            "notContains" => format!("pm.expect({v}).to.not.include({});", rhs(&arg)),
            "length" => format!("pm.expect({v}).to.have.lengthOf({});", number(&arg)),
            "matches" => format!("pm.expect(String({v})).to.match(new RegExp({}));", js_str_lit(js::trim(&arg))),
            "notMatches" => format!("pm.expect(String({v})).to.not.match(new RegExp({}));", js_str_lit(js::trim(&arg))),
            "startsWith" => format!("pm.expect(String({v}).startsWith({})).to.be.true;", rhs(&arg)),
            "endsWith" => format!("pm.expect(String({v}).endsWith({})).to.be.true;", rhs(&arg)),
            "in" => format!("pm.expect([{}]).to.deep.include({v});", list_of(&arg)),
            "notIn" => format!("pm.expect([{}]).to.not.deep.include({v});", list_of(&arg)),
            "between" => {
                let parts: Vec<&str> = arg.split(',').collect();
                let lo = number(parts[0]);
                let hi = parts.get(1).map(|x| number(x)).unwrap_or_else(|| "undefined".into());
                format!("pm.expect({v}).to.be.within({lo}, {hi});")
            }
            "isEmpty" => format!("pm.expect({v}).to.be.empty;"),
            "isNotEmpty" => format!("pm.expect({v}).to.not.be.empty;"),
            "isNull" => format!("pm.expect({v}).to.be.null;"),
            "isUndefined" => format!("pm.expect({v}).to.be.undefined;"),
            "isDefined" => format!("pm.expect({v}).to.not.be.undefined;"),
            "isTruthy" => format!("pm.expect({v}).to.be.ok;"),
            "isFalsy" => format!("pm.expect({v}).to.not.be.ok;"),
            "isJson" => format!("pm.expect({v}).to.be.an('object');"),
            "isNumber" => format!("pm.expect({v}).to.be.a('number');"),
            "isString" => format!("pm.expect({v}).to.be.a('string');"),
            "isBoolean" => format!("pm.expect({v}).to.be.a('boolean');"),
            "isArray" => format!("pm.expect({v}).to.be.an('array');"),
            _ => format!("pm.expect({v}).to.eql({});", rhs(&js::or_empty(a.get("value")))),
        };
        let name = format!("{}: {}", key, string(a.get("value")));
        lines.push(format!("pm.test({}, () => {{ {} }});", js_str_lit(&name), body));
    }
    lines.join("\n")
}

fn pm_auth_out(a: Option<&Value>) -> Value {
    let a = match a {
        Some(a) if truthy(Some(a)) => a,
        _ => return js::undef(),
    };
    let ty = a.get("type");
    let t = |s: &str| ty == Some(&Value::String(s.into()));
    let kv = |k: &str, v: Value| json!({ "key": k, "value": v, "type": "string" });
    if t("inherit") {
        return js::undef();
    }
    if t("none") {
        return json!({ "type": "noauth" });
    }
    if t("bearer") {
        return json!({ "type": "bearer", "bearer": [kv("token", or_val(a.get("token"), ""))] });
    }
    if t("basic") {
        return json!({ "type": "basic", "basic": [kv("username", or_val(a.get("username"), "")), kv("password", or_val(a.get("password"), ""))] });
    }
    if t("apikey") {
        let place = if t_in(a) { "query" } else { "header" };
        return json!({ "type": "apikey", "apikey": [kv("key", or_val(a.get("key"), "")), kv("value", or_val(a.get("value"), "")), kv("in", Value::String(place.into()))] });
    }
    js::undef()
}
fn t_in(a: &Value) -> bool {
    a.get("in") == Some(&Value::String("query".into()))
}

/// `pre`/`post` are None for `undefined`.
fn pm_events(pre: Option<&str>, post: &str, warnings: &mut Vec<String>, where_: &str) -> Value {
    let mut ev = vec![];
    let exec = |code: &str| -> Value {
        let c = code.replace("\r\n", "\n").replace('\r', "\n");
        Value::Array(c.split('\n').map(|l| Value::String(l.into())).collect())
    };
    if let Some(pre) = pre {
        if !js::trim(pre).is_empty() {
            let code = if uses_bru_api(pre) { format!("{}\n{}\n// --- script asli ---\n{}", PM_SHIM_PRE, PM_SHIM_COMMON, pre) } else { pre.to_string() };
            ev.push(json!({ "listen": "prerequest", "script": { "type": "text/javascript", "exec": exec(&code) } }));
        }
    }
    if !js::trim(post).is_empty() {
        let code = if uses_bru_api(post) { format!("{}\n{}\n// --- script asli ---\n{}", PM_SHIM_POST, PM_SHIM_COMMON, post) } else { post.to_string() };
        ev.push(json!({ "listen": "test", "script": { "type": "text/javascript", "exec": exec(&code) } }));
    }
    let all = format!("{}\n{}", pre.unwrap_or("undefined"), post);
    if all.contains("require(") || all.contains("bru.runner") || all.contains("bru.getProcessEnv") {
        warnings.push(format!("{}: script memakai API yang tidak ada padanannya di Postman, periksa manual.", where_));
    }
    if ev.is_empty() { js::undef() } else { Value::Array(ev) }
}

fn opt_str<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    get(v, k).and_then(Value::as_str)
}

/// `[a, b, c].filter((s) => s && s.trim()).join('\n\n')`
fn join_scripts(parts: &[Option<&str>]) -> String {
    parts.iter().flatten().filter(|s| !js::trim(s).is_empty()).cloned().collect::<Vec<_>>().join("\n\n")
}

fn disabled(x: &Value) -> Value {
    if x.get("enabled") == Some(&Value::Bool(false)) { Value::Bool(true) } else { js::undef() }
}

fn pm_url_out(r: &Value) -> Value {
    static M: OnceLock<Regex> = OnceLock::new();
    static P: OnceLock<Regex> = OnceLock::new();
    let raw = js::or_empty(r.get("url"));
    let mut sp = raw.split('?');
    let base = sp.next().unwrap_or("");
    let q = sp.next();
    let mut u = Map::new();
    u.insert("raw".into(), Value::String(raw.clone()));
    let m = re(&M, &format!(r"^(\{{\{{[^}}]+\}}\}}|[a-zA-Z][a-zA-Z0-9+.-]*://[^/]+)({}*)$", js::DOT));
    if let Some(c) = m.captures(base) {
        let host_part = &c[1];
        let proto = re(&P, r"^([a-zA-Z][a-zA-Z0-9+.-]*)://");
        if let Some(pc) = proto.captures(host_part) {
            u.insert("protocol".into(), Value::String(pc[1].to_string()));
            let rest = &host_part[pc[0].len()..];
            u.insert("host".into(), Value::Array(rest.split('.').map(|x| Value::String(x.into())).collect()));
        } else {
            u.insert("host".into(), json!([host_part]));
        }
        u.insert("path".into(), Value::Array(c[2].split('/').filter(|x| !x.is_empty()).map(|x| Value::String(x.into())).collect()));
    }
    let mut query = vec![];
    if let Some(q) = q {
        if !q.is_empty() {
            for p in q.split('&').filter(|x| !x.is_empty()) {
                match p.find('=') {
                    None => query.push(json!({ "key": p, "value": null })),
                    Some(i) => query.push(json!({ "key": &p[..i], "value": &p[i + 1..] })),
                }
            }
        }
    }
    for p in arr(r, "params") {
        if p.get("enabled") == Some(&Value::Bool(false)) && truthy_k(p, "key") {
            query.push(json!({ "key": getu(p, "key"), "value": getu(p, "value"), "disabled": true }));
        }
    }
    if !query.is_empty() {
        u.insert("query".into(), Value::Array(query));
    }
    if !arr(r, "pathParams").is_empty() {
        u.insert(
            "variable".into(),
            Value::Array(arr(r, "pathParams").iter().filter(|p| truthy_k(p, "key")).map(|p| json!({ "key": getu(p, "key"), "value": getu(p, "value") })).collect()),
        );
    }
    Value::Object(u)
}

fn pm_body_out(b: Option<&Value>) -> Value {
    let b = match b {
        Some(b) if truthy(Some(b)) => b,
        _ => return js::undef(),
    };
    let mode = b.get("mode").and_then(Value::as_str);
    let raw = |lang: &str| json!({ "mode": "raw", "raw": or_val(b.get("content"), ""), "options": { "raw": { "language": lang } } });
    match mode {
        Some("none") => js::undef(),
        Some("json") => raw("json"),
        Some("xml") => raw("xml"),
        Some("text") => raw("text"),
        Some("form") => json!({ "mode": "urlencoded", "urlencoded": arr(b, "form").iter().filter(|f| truthy_k(f, "key")).map(|f| json!({ "key": getu(f, "key"), "value": getu(f, "value"), "type": "text", "disabled": disabled(f) })).collect::<Vec<_>>() }),
        Some("multipart") => json!({ "mode": "formdata", "formdata": arr(b, "form").iter().filter(|f| truthy_k(f, "key")).map(|f| {
            if f.get("type") == Some(&Value::String("file".into())) {
                json!({ "key": getu(f, "key"), "type": "file", "src": or_val(f.get("fileName"), ""), "disabled": disabled(f) })
            } else {
                json!({ "key": getu(f, "key"), "value": getu(f, "value"), "type": "text", "disabled": disabled(f) })
            }
        }).collect::<Vec<_>>() }),
        _ => js::undef(),
    }
}

fn item(it: &Value, warnings: &mut Vec<String>) -> Value {
    let name = string_k(it, "name");
    if js::s(it, "type") == "folder" {
        let mut f = Map::new();
        f.insert("name".into(), getu(it, "name"));
        let children: Vec<Value> = arr(it, "items").iter().map(|c| item(c, warnings)).collect();
        f.insert("item".into(), Value::Array(children));
        let a = pm_auth_out(it.get("auth"));
        if !js::is_undef(&a) {
            f.insert("auth".into(), a);
        }
        let pre = if truthy_k(it, "preScript") { js::string_k(it, "preScript") } else { String::new() };
        let ev = pm_events(Some(&pre), &join_scripts(&[opt_str(it, "postScript"), opt_str(it, "tests")]), warnings, &format!("Folder \"{}\"", name));
        if !js::is_undef(&ev) {
            f.insert("event".into(), ev);
        }
        if truthy_k(it, "docs") {
            f.insert("description".into(), it["docs"].clone());
        }
        if arr(it, "headers").iter().any(on) {
            warnings.push(format!("Folder \"{}\": header tingkat folder tidak didukung Postman, tidak ikut di-export.", name));
        }
        return Value::Object(f);
    }
    let mut headers: Vec<Value> = arr(it, "headers")
        .iter()
        .filter(|h| truthy_k(h, "key"))
        .map(|h| json!({ "key": getu(h, "key"), "value": getu(h, "value"), "disabled": disabled(h) }))
        .collect();
    let body = it.get("body");
    let body_mode = body.and_then(|b| b.get("mode")).and_then(Value::as_str);
    if body.map(|b| truthy(Some(b))).unwrap_or(false) && body_mode == Some("json") && !headers.iter().any(|h| js::string_k(h, "key").eq_ignore_ascii_case("content-type")) {
        headers.push(json!({ "key": "Content-Type", "value": "application/json" }));
    }
    let asserts = asserts_to_pm(arr(it, "asserts"));
    let tests = join_scripts(&[opt_str(it, "postScript"), Some(&asserts), opt_str(it, "tests")]);
    let event = pm_events(opt_str(it, "preScript"), &tests, warnings, &format!("Request \"{}\"", name));
    let description = if truthy_k(it, "docs") { it["docs"].clone() } else { js::undef() };
    let out = json!({
        "name": getu(it, "name"),
        "event": event,
        "request": {
            "method": getu(it, "method"),
            "header": headers,
            "url": pm_url_out(it),
            "body": pm_body_out(body),
            "auth": pm_auth_out(it.get("auth")),
            "description": description,
        },
        "response": [],
    });
    if body_mode == Some("multipart") && arr(body.unwrap(), "form").iter().any(|f| f.get("type") == Some(&Value::String("file".into()))) {
        warnings.push(format!("Request \"{}\": file multipart tidak ikut, pilih ulang file di Postman.", name));
    }
    out
}

/// `toPostman(col, { includeEnv })` with the `_postman_id` given by the caller.
pub fn to_postman_with_id(col: &Value, include_env: bool, postman_id: &str) -> (Value, Vec<String>) {
    let mut warnings = vec![];
    let mut vars: Vec<Value> = arr(col, "vars")
        .iter()
        .filter(|v| truthy_k(v, "key"))
        .map(|v| json!({ "key": getu(v, "key"), "value": getu(v, "value"), "disabled": disabled(v) }))
        .collect();
    let env = crate::util::active_env(col);
    if include_env {
        if let Some(env) = env {
            for v in arr(env, "vars").iter().filter(|x| truthy_k(x, "key")) {
                let value = if truthy_k(v, "secret") { Value::String(String::new()) } else { getu(v, "value") };
                let key = getu(v, "key");
                if let Some(ex) = vars.iter_mut().find(|x| x.get("key") == Some(&key)) {
                    ex["value"] = value;
                } else {
                    vars.push(json!({ "key": key, "value": value, "disabled": disabled(v) }));
                }
            }
            if arr(env, "vars").iter().any(|v| truthy_k(v, "secret")) {
                warnings.push(format!("Nilai secret dari environment \"{}\" dikosongkan.", string_k(env, "name")));
            }
        }
    }
    let n_env = arr(col, "environments").len();
    if n_env > if include_env && env.is_some() { 1 } else { 0 } {
        warnings.push("Postman Collection tidak menyimpan environment; hanya environment aktif yang disertakan sebagai collection variables.".into());
    }
    let items: Vec<Value> = arr(col, "items").iter().map(|it| item(it, &mut warnings)).collect();
    let col_headers: Vec<&Value> = arr(col, "headers").iter().filter(|h| on(h)).collect();
    let mut pre_parts = vec![];
    if !col_headers.is_empty() {
        let lines: Vec<String> = col_headers
            .iter()
            .map(|h| {
                let v = match get(h, "value") {
                    Some(v) => js::stringify(v, None),
                    None => "undefined".into(),
                };
                format!("pm.request.headers.upsert({{ key: {}, value: pm.variables.replaceIn({}) }});", js::stringify(&h["key"], None), v)
            })
            .collect();
        pre_parts.push(format!("// header koleksi dari Ringan\n{}", lines.join("\n")));
    }
    if truthy_k(col, "preScript") {
        pre_parts.push(string_k(col, "preScript"));
    }
    let pre_col = pre_parts.join("\n\n");
    let event = pm_events(Some(&pre_col), &join_scripts(&[opt_str(col, "postScript"), opt_str(col, "tests")]), &mut warnings, "Koleksi");
    let auth = match col.get("auth") {
        Some(a) if truthy(Some(a)) && a.get("type") != Some(&Value::String("none".into())) => pm_auth_out(Some(a)),
        _ => js::undef(),
    };
    let doc = json!({
        "info": { "_postman_id": postman_id, "name": getu(col, "name"), "description": if truthy_k(col, "docs") { col["docs"].clone() } else { js::undef() }, "schema": PM_SCHEMA },
        "item": items,
        "event": event,
        "variable": vars,
        "auth": auth,
    });
    (js::normalize(&doc), warnings)
}

/// `toPostman(col, { includeEnv })`.
pub fn to_postman(col: &Value, include_env: bool) -> (Value, Vec<String>) {
    to_postman_with_id(col, include_env, &crate::util::uid())
}
