//! Self-contained HTML documentation of a collection (lib/docs-html.js `toHtmlDocs`, `md`, `curlFor`).

use super::js::{self, arr, esc, get, on, or_empty, or_empty_k, string, string_k, truthy, truthy_k};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

fn sensitive(k: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^(authorization|proxy-authorization|cookie|set-cookie|x-api-key|api-key|apikey|x-auth-token|x-access-token)$").is_match(&k.to_ascii_lowercase())
}
fn secret_name(k: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(pass(word)?|secret|token|api[-_]?key|private|credential)").is_match(&k.to_ascii_lowercase())
}
fn has_var_s(s: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"\{\{[^{}]+\}\}").is_match(s)
}
fn has_var(v: Option<&Value>) -> bool {
    has_var_s(&or_empty(v))
}
fn mask(v: Option<&Value>) -> String {
    let s = or_empty(v);
    if has_var_s(&s) || s.is_empty() { s } else { "••••••".into() }
}
fn esc_v(v: Option<&Value>) -> String {
    esc(&js::nullish_str(v))
}

fn slug(s: &str, used: &mut HashSet<String>) -> String {
    static A: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    let src = if s.is_empty() { "item".to_string() } else { s.to_string() };
    let t = js::nfkd_ascii(&src.to_lowercase());
    let t = re(&A, r"[^A-Za-z0-9_]+").replace_all(&t, "-");
    let t = re(&B, r"^-+|-+$").replace_all(&t, "");
    let base = if t.is_empty() { "item".to_string() } else { t.into_owned() };
    let mut out = base.clone();
    let mut i = 2;
    while used.contains(&out) {
        out = format!("{}-{}", base, i);
        i += 1;
    }
    used.insert(out.clone());
    out
}

/// Very small Markdown subset (headings, lists, code fences, inline code, bold, links); input is escaped first.
pub fn md(text: Option<&Value>) -> String {
    let src0 = or_empty(text).replace("\r\n", "\n");
    let src = js::trim(&src0);
    if src.is_empty() {
        return String::new();
    }
    static FENCE_LANG: OnceLock<Regex> = OnceLock::new();
    static CODE: OnceLock<Regex> = OnceLock::new();
    static BOLD: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    static HM: OnceLock<Regex> = OnceLock::new();
    static LM: OnceLock<Regex> = OnceLock::new();
    let fence_lang = re(&FENCE_LANG, r"^[A-Za-z0-9_]*\n");
    let code = re(&CODE, r"`([^`]+)`");
    let bold = re(&BOLD, r"\*\*([^*]+)\*\*");
    let link = re(&LINK, &format!(r"\[([^\]]+)\]\((https?://[^){ws}]+)\)", ws = js::WS));
    let hm_re = re(&HM, &format!(r"^(#{{1,4}})[{ws}]+({dot}*)$", ws = js::WS, dot = js::DOT));
    let lm_re = re(&LM, &format!(r"^[{ws}]*[-*][{ws}]+({dot}*)$", ws = js::WS, dot = js::DOT));
    let inline = |s: &str| -> String {
        let e = esc(s);
        let e = code.replace_all(&e, "<code>${1}</code>");
        let e = bold.replace_all(&e, "<b>${1}</b>");
        let e = link.replace_all(&e, r#"<a href="${2}" target="_blank" rel="noopener">${1}</a>"#);
        e.into_owned()
    };
    let mut out: Vec<String> = vec![];
    for (i, part) in src.split("```").enumerate() {
        if i % 2 == 1 {
            out.push(format!("<pre><code>{}</code></pre>", esc(&fence_lang.replace(part, ""))));
            continue;
        }
        let mut list: Option<Vec<String>> = None;
        fn flush(list: &mut Option<Vec<String>>, out: &mut Vec<String>) {
            if let Some(l) = list.take() {
                out.push(format!("<ul>{}</ul>", l.join("")));
            }
        }
        for line in part.split('\n') {
            if let Some(h) = hm_re.captures(line) {
                flush(&mut list, &mut out);
                let n = h[1].len() + 2;
                out.push(format!("<h{n}>{}</h{n}>", inline(&h[2])));
            } else if let Some(l) = lm_re.captures(line) {
                list.get_or_insert_with(Vec::new).push(format!("<li>{}</li>", inline(&l[1])));
            } else if js::trim(line).is_empty() {
                flush(&mut list, &mut out);
            } else {
                flush(&mut list, &mut out);
                out.push(format!("<p>{}</p>", inline(line)));
            }
        }
        flush(&mut list, &mut out);
    }
    out.join("\n")
}

fn auth_text(a: Option<&Value>) -> Option<String> {
    let a = a.filter(|a| truthy(Some(a)))?;
    match a.get("type").and_then(Value::as_str) {
        Some("bearer") => Some(format!("Bearer token: <code>{}</code>", esc(&mask(a.get("token"))))),
        Some("basic") => {
            let user = if has_var(a.get("username")) { string(a.get("username")) } else { or_empty_k(a, "username") };
            Some(format!("Basic auth: user <code>{}</code>, password <code>{}</code>", esc(&user), esc(&mask(a.get("password")))))
        }
        Some("apikey") => Some(format!(
            "API key di {} <code>{}</code> = <code>{}</code>",
            if js::s(a, "in") == "query" { "query" } else { "header" },
            esc(&or_empty_k(a, "key")),
            esc(&mask(a.get("value")))
        )),
        Some("none") => Some("Tanpa auth".into()),
        Some("inherit") => None,
        _ => Some(esc_v(a.get("type"))),
    }
}

enum AuthFrom<'a> {
    Own(&'a Value),
    Col,
    Nothing,
}

fn resolve_auth<'a>(col: &'a Value, anc: &[&'a Value], r: &'a Value) -> AuthFrom<'a> {
    let not_inherit = |a: &Value| a.get("type") != Some(&Value::String("inherit".into()));
    if let Some(a) = r.get("auth").filter(|a| truthy(Some(a))) {
        if not_inherit(a) {
            return AuthFrom::Own(a);
        }
    }
    for f in anc.iter().rev() {
        if let Some(a) = f.get("auth").filter(|a| truthy(Some(a))) {
            if not_inherit(a) {
                return AuthFrom::Own(a);
            }
        }
    }
    match col.get("auth").filter(|a| truthy(Some(a))) {
        Some(a) if not_inherit(a) => AuthFrom::Col,
        _ => AuthFrom::Nothing,
    }
}
fn auth_value<'a>(col: &'a Value, a: &AuthFrom<'a>) -> Option<&'a Value> {
    match a {
        AuthFrom::Own(v) => Some(v),
        AuthFrom::Col => col.get("auth"),
        AuthFrom::Nothing => None,
    }
}

fn table(rows: &[Vec<String>], cols: &[&str]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let head: String = cols.iter().map(|c| format!("<th>{}</th>", esc(c))).collect();
    let body: String = rows
        .iter()
        .map(|r| {
            let cells: String = r.iter().enumerate().map(|(i, c)| if i == 0 { format!("<td><code>{}</code></td>", esc(c)) } else { format!("<td>{}</td>", esc(c)) }).collect();
            format!("<tr>{}</tr>", cells)
        })
        .collect();
    format!("<table><thead><tr>{}</tr></thead><tbody>{}</tbody></table>", head, body)
}

fn pretty_body(text: Option<&Value>) -> String {
    let t = js::nullish_str(text);
    match js::parse(&t) {
        Some(v) => js::stringify(&v, Some(2)),
        None => t,
    }
}

/// `x || ''` for a table cell.
fn cell(v: Option<&Value>) -> String {
    or_empty(v)
}

/// The cURL snippet of a request (secrets masked).
pub fn curl_for(col: &Value, anc: &[&Value], r: &Value) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let qs: Vec<String> = arr(r, "params").iter().filter(|p| on(p)).map(|p| format!("{}={}", crate::util::encode_uri_component(&string_k(p, "key")), string_k(p, "value"))).collect();
    let url_full = or_empty_k(r, "url");
    let mut url = url_full.split('?').next().unwrap().to_string();
    for p in arr(r, "pathParams") {
        if truthy_k(p, "key") && truthy_k(p, "value") {
            let needle = format!(":{}", string_k(p, "key"));
            let mut from = 0;
            while let Some(i) = url[from..].find(&needle) {
                let at = from + i;
                let end = at + needle.len();
                if end == url.len() || url[end..].starts_with('/') {
                    url = js::replace_first_at(&url, at, needle.len(), &string_k(p, "value"));
                    break;
                }
                from = at + needle.chars().next().unwrap().len_utf8();
            }
        }
    }
    if !qs.is_empty() {
        url.push('?');
        url.push_str(&qs.join("&"));
    }
    let mut lines = vec![format!("curl -X {} {}", string_k(r, "method"), q(&url))];
    let mut headers: Vec<(String, (String, String))> = vec![];
    fn set(h: &mut Vec<(String, (String, String))>, k: String, v: (String, String)) {
        match h.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = v,
            None => h.push((k, v)),
        }
    }
    let mut srcs: Vec<&[Value]> = vec![arr(col, "headers")];
    for f in anc {
        srcs.push(arr(f, "headers"));
    }
    srcs.push(arr(r, "headers"));
    for src in srcs {
        for h in src.iter().filter(|h| on(h)) {
            let k = string_k(h, "key");
            let v = if sensitive(&k) { mask(h.get("value")) } else { string(h.get("value")) };
            set(&mut headers, k.to_lowercase(), (k, v));
        }
    }
    let af = resolve_auth(col, anc, r);
    if let Some(a) = auth_value(col, &af) {
        match js::s(a, "type") {
            "bearer" => set(&mut headers, "authorization".into(), ("Authorization".into(), format!("Bearer {}", mask(a.get("token"))))),
            "basic" => lines.push(format!("  -u {}", q(&format!("{}:{}", or_empty_k(a, "username"), mask(a.get("password")))))),
            "apikey" if js::s(a, "in") != "query" && truthy_k(a, "key") => {
                let k = string_k(a, "key");
                set(&mut headers, k.to_lowercase(), (k, mask(a.get("value"))));
            }
            _ => {}
        }
    }
    let empty = Value::Object(Default::default());
    let b = r.get("body").filter(|b| truthy(Some(b))).unwrap_or(&empty);
    let mode = b.get("mode").and_then(Value::as_str).unwrap_or("\u{0}");
    let raw_mode = matches!(mode, "json" | "text" | "xml");
    if raw_mode && !headers.iter().any(|e| e.0 == "content-type") {
        let ct = match mode {
            "json" => "application/json",
            "xml" => "application/xml",
            _ => "text/plain",
        };
        set(&mut headers, "content-type".into(), ("Content-Type".into(), ct.into()));
    }
    for (_, (k, v)) in &headers {
        lines.push(format!("  -H {}", q(&format!("{}: {}", k, v))));
    }
    if raw_mode && !js::trim(&or_empty(b.get("content"))).is_empty() {
        lines.push(format!("  --data {}", q(&string(b.get("content")))));
    } else if mode == "form" {
        for f in arr(b, "form").iter().filter(|f| on(f)) {
            lines.push(format!("  --data-urlencode {}", q(&format!("{}={}", string_k(f, "key"), string_k(f, "value")))));
        }
    } else if mode == "multipart" {
        for f in arr(b, "form").iter().filter(|f| on(f)) {
            let s = if js::s(f, "type") == "file" {
                format!("{}=@{}", string_k(f, "key"), { let n = or_empty_k(f, "fileName"); if n.is_empty() { "file".to_string() } else { n } })
            } else {
                format!("{}={}", string_k(f, "key"), string_k(f, "value"))
            };
            lines.push(format!("  -F {}", q(&s)));
        }
    }
    lines.join(" \\\n")
}

/// Key used to look requests up by id like a JS Map would (undefined is a key too).
fn id_key(v: Option<&Value>) -> String {
    match v {
        None => "u".into(),
        Some(Value::String(s)) if !js::is_undef(v.unwrap()) => format!("s:{}", s),
        Some(x) if js::is_undef(x) => "u".into(),
        Some(x) => format!("o:{}", x),
    }
}

/// `toHtmlDocs(col, { samples, now })`. `now_ms` = None uses the current time.
pub fn to_html_docs(col: &Value, samples: &Value, now_ms: Option<i64>) -> (String, Vec<String>) {
    let mut used: HashSet<String> = HashSet::new();
    let env = crate::util::active_env(col);
    let mut nav: Vec<String> = vec![];
    let mut sections: Vec<String> = vec![];
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut count = 0;

    struct Ctx<'a, 'b> {
        col: &'a Value,
        samples: &'a Value,
        used: &'b mut HashSet<String>,
        nav: &'b mut Vec<String>,
        sections: &'b mut Vec<String>,
        ids: &'b mut HashMap<String, String>,
        count: &'b mut usize,
    }
    fn walk<'a>(cx: &mut Ctx<'a, '_>, items: &'a [Value], anc: &mut Vec<&'a Value>, depth: usize) {
        for it in items {
            let mut names: Vec<Option<&Value>> = anc.iter().map(|a| get(a, "name")).collect();
            names.push(get(it, "name"));
            let id = slug(&js::join(&names, " "), cx.used);
            cx.ids.insert(id_key(it.get("id")), id.clone());
            if js::s(it, "type") == "folder" {
                cx.nav.push(format!("<div class=\"nf\" style=\"--d:{}\">{}</div>", depth, esc_v(it.get("name"))));
                let docs = if truthy_k(it, "docs") { format!("<div class=\"doc\">{}</div>", md(it.get("docs"))) } else { String::new() };
                cx.sections.push(format!("<h2 class=\"folder\" id=\"{}\">{}</h2>{}", id, esc(&js::join(&names, " / ")), docs));
                anc.push(it);
                walk(cx, arr(it, "items"), anc, depth + 1);
                anc.pop();
                continue;
            }
            *cx.count += 1;
            let col = cx.col;
            let m = esc(&{ let m = or_empty_k(it, "method"); if m.is_empty() { "GET".to_string() } else { m } });
            let data_k = esc(&format!("{} {} {}", string_k(it, "method"), string_k(it, "name"), string_k(it, "url")).to_lowercase());
            cx.nav.push(format!("<a class=\"nr\" style=\"--d:{}\" href=\"#{}\" data-k=\"{}\"><span class=\"m m-{m}\">{m}</span>{}</a>", depth, id, data_k, esc_v(it.get("name"))));
            let mut parts: Vec<String> = vec![];
            let docs = if truthy_k(it, "docs") { it.get("docs") } else { it.get("specDocs") };
            if truthy(docs) {
                parts.push(format!("<div class=\"doc\">{}</div>", md(docs)));
            }
            let af = resolve_auth(col, anc, it);
            let at = match af {
                AuthFrom::Col => None,
                ref other => auth_text(auth_value(col, other)),
            };
            if let Some(at) = at.filter(|s| !s.is_empty()) {
                parts.push(format!("<h4>Auth</h4><p>{}</p>", at));
            }
            let pp: Vec<Vec<String>> = arr(it, "pathParams").iter().filter(|x| truthy_k(x, "key")).map(|x| vec![string_k(x, "key"), cell(x.get("value")), cell(x.get("description"))]).collect();
            if !pp.is_empty() {
                parts.push(format!("<h4>Path parameter</h4>{}", table(&pp, &["Nama", "Contoh", "Keterangan"])));
            }
            let qp: Vec<Vec<String>> = arr(it, "params").iter().filter(|x| on(x)).map(|x| vec![string_k(x, "key"), cell(x.get("value")), cell(x.get("description"))]).collect();
            if !qp.is_empty() {
                parts.push(format!("<h4>Query parameter</h4>{}", table(&qp, &["Nama", "Contoh", "Keterangan"])));
            }
            let hs: Vec<Vec<String>> = arr(it, "headers")
                .iter()
                .filter(|x| on(x))
                .map(|x| {
                    let k = string_k(x, "key");
                    let v = if sensitive(&k) { mask(x.get("value")) } else { cell(x.get("value")) };
                    vec![k, v]
                })
                .collect();
            if !hs.is_empty() {
                parts.push(format!("<h4>Header</h4>{}", table(&hs, &["Nama", "Nilai"])));
            }
            let empty = Value::Object(Default::default());
            let b = it.get("body").filter(|b| truthy(Some(b))).unwrap_or(&empty);
            let mode = b.get("mode").and_then(Value::as_str).unwrap_or("\u{0}");
            if matches!(mode, "json" | "text" | "xml") && !js::trim(&or_empty(b.get("content"))).is_empty() {
                parts.push(format!("<h4>Body <small>{}</small></h4><pre><code>{}</code></pre>", esc(mode), esc(&pretty_body(b.get("content")))));
            } else if (mode == "form" || mode == "multipart") && arr(b, "form").iter().any(on) {
                let rows: Vec<Vec<String>> = arr(b, "form")
                    .iter()
                    .filter(|x| on(x))
                    .map(|x| {
                        let k = string_k(x, "key");
                        let v = if js::s(x, "type") == "file" {
                            format!("(file) {}", or_empty_k(x, "fileName"))
                        } else if secret_name(&k) {
                            mask(x.get("value"))
                        } else {
                            cell(x.get("value"))
                        };
                        vec![k, v]
                    })
                    .collect();
                parts.push(format!("<h4>Body <small>{}</small></h4>{}", if mode == "form" { "form-urlencoded" } else { "multipart" }, table(&rows, &["Field", "Nilai"])));
            }
            parts.push(format!("<h4>Contoh cURL</h4><pre class=\"curl\"><button class=\"cp\" type=\"button\">Salin</button><code>{}</code></pre>", esc(&curl_for(col, anc, it))));
            let sample = match it.get("id") {
                Some(Value::String(s)) => cx.samples.get(s),
                Some(other) => cx.samples.get(string(Some(other))),
                None => cx.samples.get("undefined"),
            };
            if let Some(s) = sample.filter(|s| truthy(Some(s))) {
                if !matches!(s.get("body"), None | Some(Value::Null)) {
                    let ok_cls = if js::as_f64(s.get("status")) < 400.0 { "ok" } else { "bad" };
                    let mut body = pretty_body(s.get("body"));
                    if js::utf16_len(&body) > 20000 {
                        body = js::utf16_prefix(&body, 20000) + "\n… (dipotong)";
                    }
                    parts.push(format!("<h4>Contoh response <span class=\"st {}\">{}</span></h4><pre><code>{}</code></pre>", ok_cls, esc_v(s.get("status")), esc(&body)));
                }
            }
            if let Some(rs) = it.get("responseSchemas").filter(|v| truthy(Some(v)) && (v.is_object() || v.is_array())) {
                for (code, schema) in js::obj_entries(rs).into_iter().take(4) {
                    if !truthy(Some(schema)) {
                        continue;
                    }
                    parts.push(format!("<details><summary>Schema response {}</summary><pre><code>{}</code></pre></details>", esc(&code), esc(&js::stringify(schema, Some(2)))));
                }
            }
            let crumb: Vec<Option<&Value>> = anc.iter().map(|x| get(x, "name")).collect();
            cx.sections.push(format!(
                "<section class=\"ep\" id=\"{}\" data-k=\"{}\">\n<div class=\"crumb\">{}</div>\n<h3><span class=\"m m-{m}\">{m}</span> {}</h3>\n<div class=\"url\"><code>{}</code></div>\n{}\n</section>",
                id,
                data_k,
                esc(&js::join(&crumb, " / ")),
                esc_v(it.get("name")),
                esc(&or_empty_k(it, "url")),
                parts.join("\n")
            ));
        }
    }
    {
        let mut cx = Ctx { col, samples, used: &mut used, nav: &mut nav, sections: &mut sections, ids: &mut ids, count: &mut count };
        walk(&mut cx, arr(col, "items"), &mut vec![], 0);
    }

    // Scenarios
    let scn: Vec<&Value> = arr(col, "scenarios").iter().filter(|s| !arr(s, "steps").is_empty()).collect();
    let mut scn_html = String::new();
    if !scn.is_empty() {
        let mut names: HashMap<String, &Value> = HashMap::new();
        crate::util::each_request(arr(col, "items"), &mut |r, _| {
            names.insert(id_key(r.get("id")), r);
        });
        scn_html.push_str("<h2 id=\"skenario\">Skenario</h2>");
        for s in &scn {
            let lis: String = arr(s, "steps")
                .iter()
                .filter(|st| st.get("enabled") != Some(&Value::Bool(false)))
                .map(|st| {
                    let r = names.get(&id_key(st.get("reqId")));
                    let ex = arr(st, "extract")
                        .iter()
                        .filter(|x| truthy_k(x, "var"))
                        .map(|x| {
                            let from = { let f = or_empty_k(x, "from"); if f.is_empty() { "body".to_string() } else { f } };
                            format!("<code>{{{{{}}}}}</code> ← {} <code>{}</code>", esc_v(x.get("var")), esc(&from), esc(&or_empty_k(x, "path")))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let link = match r {
                        Some(r) => format!(
                            "<a href=\"#{}\"><span class=\"m m-{}\">{}</span> {}</a>",
                            ids.get(&id_key(r.get("id"))).cloned().unwrap_or_else(|| "undefined".into()),
                            esc_v(r.get("method")),
                            esc_v(r.get("method")),
                            esc_v(r.get("name"))
                        ),
                        None => "<i>request tidak ditemukan</i>".into(),
                    };
                    let expect = if truthy_k(st, "expectStatus") { format!(" <small>harap status {}</small>", esc_v(st.get("expectStatus"))) } else { String::new() };
                    let exd = if ex.is_empty() { String::new() } else { format!("<div class=\"ex\">Ambil: {}</div>", ex) };
                    format!("<li>{}{}{}</li>", link, expect, exd)
                })
                .collect();
            scn_html.push_str(&format!("<div class=\"scn\"><h3>{}</h3><ol>{}</ol></div>", esc_v(s.get("name")), lis));
        }
        nav.push(format!("<a class=\"nr\" href=\"#skenario\" data-k=\"skenario\"><span class=\"m m-S\">SCN</span>Skenario ({})</a>", scn.len()));
    }

    // Variables (values of secret vars are never printed)
    let mut var_rows: Vec<Vec<String>> = vec![];
    for v in arr(col, "vars").iter().filter(|v| on(v)) {
        let k = string_k(v, "key");
        let val = if secret_name(&k) { mask(v.get("value")) } else { cell(v.get("value")) };
        var_rows.push(vec![k, val, "koleksi".into()]);
    }
    for e in arr(col, "environments") {
        for v in arr(e, "vars").iter().filter(|v| on(v)) {
            let k = string_k(v, "key");
            let val = if truthy_k(v, "secret") || secret_name(&k) { "(rahasia)".to_string() } else { cell(v.get("value")) };
            var_rows.push(vec![k, val, format!("env: {}", string_k(e, "name"))]);
        }
    }
    let col_auth = auth_text(col.get("auth")).filter(|s| !s.is_empty());
    let now = now_ms.unwrap_or_else(crate::util::now_ms);
    let generated = chrono::DateTime::from_timestamp_millis(now).map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default() + " UTC";
    let name = esc_v(col.get("name"));
    let env_txt = match env {
        Some(e) => format!(" · environment: {}", esc_v(e.get("name"))),
        None => String::new(),
    };
    let docs = if truthy_k(col, "docs") { format!("<div class=\"doc\">{}</div>", md(col.get("docs"))) } else { String::new() };
    let auth_html = match col_auth {
        Some(a) => format!("<h4>Auth koleksi</h4><p>{}</p>", a),
        None => String::new(),
    };
    let vars_html = if var_rows.is_empty() { String::new() } else { format!("<h4>Variabel</h4>{}", table(&var_rows, &["Nama", "Nilai", "Sumber"])) };

    let html = format!(
        r##"<!doctype html>
<html lang="id">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="generator" content="Ringan API">
<title>{name} — Dokumentasi API</title>
<style>
{css}
</style>
</head>
<body>
<div class="wrap">
<nav>
<h1>{name}</h1>
<input id="q" type="search" placeholder="Cari endpoint…" aria-label="Cari endpoint">
{nav}
</nav>
<main>
<h1>{name}</h1>
<p class="meta">{count} endpoint{env_txt} · dibuat {generated} dengan Ringan API</p>
{docs}
{auth_html}
{vars_html}
{sections}
{scn_html}
</main>
</div>
<script>
{script}
</script>
</body>
</html>
"##,
        name = name,
        css = CSS,
        nav = nav.join("\n"),
        count = count,
        env_txt = env_txt,
        generated = esc(&generated),
        docs = docs,
        auth_html = auth_html,
        vars_html = vars_html,
        sections = sections.join("\n"),
        scn_html = scn_html,
        script = SCRIPT,
    );
    let mut warnings = vec![];
    let has_samples = samples.as_object().map(|m| !js::entries(m).is_empty()).unwrap_or(false);
    if !has_samples {
        warnings.push("Belum ada response yang dikirim di sesi ini, jadi contoh response tidak ikut. Jalankan runner dulu agar dokumentasi berisi contoh response.".into());
    }
    (html, warnings)
}

const CSS: &str = r#":root{--bg:#fff;--fg:#1d2330;--mut:#667085;--line:#e4e7ec;--panel:#f7f8fa;--acc:#0e9f6e;--code:#f2f4f7}
@media (prefers-color-scheme:dark){:root{--bg:#14171c;--fg:#e6e8eb;--mut:#98a2b3;--line:#2a2f37;--panel:#1b1f25;--acc:#34d399;--code:#1f242c}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:14px/1.55 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
.wrap{display:grid;grid-template-columns:280px minmax(0,1fr);min-height:100vh}
nav{position:sticky;top:0;height:100vh;overflow:auto;border-right:1px solid var(--line);background:var(--panel);padding:16px 10px}
nav h1{font-size:16px;margin:0 6px 10px}nav input{width:100%;padding:7px 9px;border:1px solid var(--line);border-radius:7px;background:var(--bg);color:var(--fg);margin-bottom:10px}
.nf{padding:6px 6px 2px calc(6px + var(--d,0)*12px);color:var(--mut);font-size:12px;font-weight:600;text-transform:uppercase;letter-spacing:.03em}
.nr{display:flex;gap:8px;align-items:center;padding:4px 6px 4px calc(6px + var(--d,0)*12px);border-radius:6px;color:var(--fg);text-decoration:none;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.nr:hover{background:var(--code)}
main{padding:28px 36px;max-width:1000px}
.m{display:inline-block;min-width:44px;font:700 11px/1.8 ui-monospace,Consolas,monospace;text-align:center;border-radius:4px;padding:0 4px;color:#fff;background:#667085}
.m-GET{background:#0e9f6e}.m-POST{background:#d97706}.m-PUT{background:#2563eb}.m-PATCH{background:#7c3aed}.m-DELETE{background:#dc2626}.m-S{background:#0891b2}
h2.folder{margin-top:40px;padding-bottom:6px;border-bottom:2px solid var(--line)}
.ep{border:1px solid var(--line);border-radius:10px;padding:16px 18px;margin:18px 0;background:var(--bg)}
.ep h3{margin:2px 0 8px;display:flex;gap:10px;align-items:center}.crumb{color:var(--mut);font-size:12px}
.url code{display:block;padding:8px 10px;background:var(--code);border-radius:6px;word-break:break-all}
h4{margin:16px 0 6px;font-size:13px}h4 small{color:var(--mut);font-weight:400}
table{border-collapse:collapse;width:100%;font-size:13px}th,td{border:1px solid var(--line);padding:5px 8px;text-align:left;vertical-align:top;word-break:break-word}th{background:var(--panel)}
pre{position:relative;background:var(--code);padding:10px 12px;border-radius:7px;overflow:auto;max-height:420px;font:12.5px/1.5 ui-monospace,Consolas,monospace}
code{font-family:ui-monospace,Consolas,monospace}p code,td code,li code{background:var(--code);padding:1px 4px;border-radius:4px}
.cp{position:absolute;top:6px;right:6px;border:1px solid var(--line);background:var(--bg);color:var(--fg);border-radius:5px;font-size:11px;padding:2px 8px;cursor:pointer}
.st{padding:1px 7px;border-radius:9px;font-size:12px}.st.ok{background:#d1fae5;color:#065f46}.st.bad{background:#fee2e2;color:#991b1b}
.meta{color:var(--mut)}.doc{margin:8px 0}.scn{border:1px solid var(--line);border-radius:10px;padding:10px 16px;margin:12px 0}.scn a{color:inherit;text-decoration:none}.ex{color:var(--mut);font-size:12px}
details summary{cursor:pointer;color:var(--mut);margin-top:10px}
.hide{display:none!important}
@media (max-width:820px){.wrap{grid-template-columns:minmax(0,1fr)}nav{position:static;height:auto;max-height:45vh;border-right:0;border-bottom:1px solid var(--line)}main{padding:18px 16px}}
@media print{nav{display:none}.wrap{display:block}.cp{display:none}pre{max-height:none}}"#;

const SCRIPT: &str = r#"document.getElementById('q').addEventListener('input',function(e){var v=e.target.value.toLowerCase().trim();document.querySelectorAll('[data-k]').forEach(function(el){el.classList.toggle('hide',!!v&&el.getAttribute('data-k').indexOf(v)<0)});});
document.querySelectorAll('.cp').forEach(function(b){b.addEventListener('click',function(){var t=b.parentNode.querySelector('code').textContent;(navigator.clipboard?navigator.clipboard.writeText(t):Promise.reject()).then(function(){b.textContent='Tersalin';setTimeout(function(){b.textContent='Salin'},1200)},function(){});});});"#;
