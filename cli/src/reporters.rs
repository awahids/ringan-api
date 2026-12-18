//! Port of lib/reporters.js. `summary` has the shape built by the CLI run command
//! ({ collection, env, startedAt, durationMs, results: [{ name, path, method, url, status, timeMs, ok, skipped, error, scriptError, unresolved, tests: [{ name, passed, error, kind }] }] }).

use crate::exporters::js::{self, arr, truthy, truthy_k};
use serde_json::Value;

/// `xml()` / `html()` of reporters.js: escapes and drops control characters.
fn xml(v: Option<&Value>) -> String {
    let s = js::nullish_str(v);
    xml_s(&s)
}
fn xml_s(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '&' => o.push_str("&amp;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' => {}
            c => o.push(c),
        }
    }
    o
}
fn s(v: &Value, k: &str) -> String {
    js::string(v.get(k))
}
fn path_join(summary: &Value, r: &Value) -> Vec<Option<Value>> {
    let mut parts = vec![summary.get("collection").cloned()];
    parts.extend(arr(r, "path").iter().map(|x| Some(x.clone())));
    parts
}
fn join(parts: &[Option<Value>], sep: &str) -> String {
    let refs: Vec<Option<&Value>> = parts.iter().map(|x| x.as_ref()).collect();
    js::join(&refs, sep)
}

/// `JSON.stringify(summary, null, 2)`.
pub fn to_json(summary: &Value) -> String {
    js::stringify(summary, Some(2))
}

/// JUnit XML for CI.
pub fn to_junit(summary: &Value) -> String {
    let mut cases: Vec<String> = vec![];
    let mut failures = 0;
    let mut tests = 0;
    for r in arr(summary, "results") {
        let cls = xml_s(&join(&path_join(summary, r), "."));
        let t = js::num(js::as_f64(Some(&if truthy_k(r, "timeMs") { r["timeMs"].clone() } else { Value::from(0) })) / 1000.0);
        let name = xml(r.get("name"));
        if truthy_k(r, "skipped") {
            tests += 1;
            cases.push(format!("    <testcase classname=\"{}\" name=\"{}\" time=\"0\"><skipped/></testcase>", cls, name));
            continue;
        }
        if truthy_k(r, "error") {
            tests += 1;
            failures += 1;
            cases.push(format!(
                "    <testcase classname=\"{}\" name=\"{}\" time=\"{}\"><failure message=\"{}\">{}</failure></testcase>",
                cls,
                name,
                t,
                xml(r.get("error")),
                xml_s(&format!("{} {}\n{}", s(r, "method"), s(r, "url"), s(r, "error")))
            ));
            continue;
        }
        let list: Vec<Value> = if !arr(r, "tests").is_empty() {
            arr(r, "tests").to_vec()
        } else {
            vec![serde_json::json!({ "name": format!("{} {}", s(r, "method"), s(r, "status")), "passed": true })]
        };
        for tc in &list {
            tests += 1;
            if truthy_k(tc, "passed") {
                cases.push(format!("    <testcase classname=\"{}.{}\" name=\"{}\" time=\"{}\"/>", cls, name, xml(tc.get("name")), t));
            } else {
                failures += 1;
                let err = js::or_empty(tc.get("error"));
                cases.push(format!(
                    "    <testcase classname=\"{}.{}\" name=\"{}\" time=\"{}\"><failure message=\"{}\">{}</failure></testcase>",
                    cls,
                    name,
                    xml(tc.get("name")),
                    t,
                    xml_s(if err.is_empty() { "failed" } else { &err }),
                    xml_s(&format!("{} {} -> {}\n{}", s(r, "method"), s(r, "url"), s(r, "status"), err))
                ));
            }
        }
        if truthy_k(r, "scriptError") {
            tests += 1;
            failures += 1;
            cases.push(format!("    <testcase classname=\"{}.{}\" name=\"script\" time=\"0\"><failure message=\"{}\"/></testcase>", cls, name, xml(r.get("scriptError"))));
        }
    }
    let dur = js::num(js::as_f64(summary.get("durationMs")) / 1000.0);
    let coll = xml(summary.get("collection"));
    let env = if truthy_k(summary, "env") { format!(" [{}]", xml(summary.get("env"))) } else { String::new() };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"{coll}\" tests=\"{tests}\" failures=\"{failures}\" time=\"{dur}\">\n  <testsuite name=\"{coll}{env}\" tests=\"{tests}\" failures=\"{failures}\" time=\"{dur}\" timestamp=\"{ts}\">\n{cases}\n  </testsuite>\n</testsuites>\n",
        ts = xml(summary.get("startedAt")),
        cases = cases.join("\n"),
    )
}

/// `new Date(x).toLocaleString()` in the local time zone (format of the en-ID locale Node uses on
/// the reference machine: "17/12/2026, 15.05.03").
fn locale_string(v: Option<&Value>) -> String {
    use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
    let ms: Option<i64> = match v {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64),
        Some(Value::Null) => Some(0),
        Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
            .map(|d| d.timestamp_millis())
            .ok()
            .or_else(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis())),
        _ => None,
    };
    match ms.and_then(|ms| Utc.timestamp_millis_opt(ms).single()) {
        Some(d) => d.with_timezone(&Local).format("%d/%m/%Y, %H.%M.%S").to_string(),
        None => "Invalid Date".into(),
    }
}

/// Standalone HTML run report.
pub fn to_html(summary: &Value) -> String {
    let results = arr(summary, "results");
    let passed = results.iter().filter(|r| truthy_k(r, "ok")).count();
    let failed = results.iter().filter(|r| !truthy_k(r, "ok") && !truthy_k(r, "skipped")).count();
    let t_total: usize = results.iter().map(|r| arr(r, "tests").len()).sum();
    let t_pass: usize = results.iter().map(|r| arr(r, "tests").iter().filter(|t| truthy_k(t, "passed")).count()).sum();
    let rows: String = results
        .iter()
        .map(|r| {
            let ok = truthy_k(r, "ok");
            let skipped = truthy_k(r, "skipped");
            let tests = arr(r, "tests");
            let mut path = path_join(&Value::Null, r);
            path.remove(0);
            path.push(r.get("name").cloned());
            let status = js::nullish_str(r.get("status"));
            let time = match r.get("timeMs") {
                None | Some(Value::Null) => String::new(),
                Some(t) => format!("{} ms", js::num(js::round(js::as_f64(Some(t))))),
            };
            let count = if tests.is_empty() { String::new() } else { format!("{}/{}", tests.iter().filter(|t| truthy_k(t, "passed")).count(), tests.len()) };
            let lis: String = tests
                .iter()
                .map(|t| {
                    let p = truthy_k(t, "passed");
                    let e = if truthy_k(t, "error") { format!("<div class=\"e\">{}</div>", xml(t.get("error"))) } else { String::new() };
                    format!("<li class=\"{}\">{} {}{}</li>", if p { "ok" } else { "fail" }, if p { "✓" } else { "✗" }, xml(t.get("name")), e)
                })
                .collect();
            format!(
                "\n    <details class=\"r {cls}\"{open}>\n      <summary><span class=\"ic\">{ic}</span><span class=\"m\">{m}</span><span class=\"n\">{n}</span><span class=\"s\">{status}</span><span class=\"t\">{time}</span><span class=\"c\">{count}</span></summary>\n      <div class=\"d\">\n        <div class=\"u\">{m} {u}</div>\n        {err}\n        {serr}\n        <ul>{lis}</ul>\n      </div>\n    </details>",
                cls = if skipped { "skip" } else if ok { "ok" } else { "fail" },
                open = if ok { "" } else { " open" },
                ic = if skipped { "–" } else if ok { "✓" } else { "✗" },
                m = xml(r.get("method")),
                n = xml_s(&join(&path, " / ")),
                u = xml_s(&js::or_empty(r.get("url"))),
                err = if truthy_k(r, "error") { format!("<div class=\"e\">{}</div>", xml(r.get("error"))) } else { String::new() },
                serr = if truthy_k(r, "scriptError") { format!("<div class=\"e\">{}</div>", xml(r.get("scriptError"))) } else { String::new() },
            )
        })
        .collect();
    let coll = xml(summary.get("collection"));
    let env = if truthy(summary.get("env")) { js::string(summary.get("env")) } else { "-".to_string() };
    format!(
        r#"<!doctype html>
<html lang="id"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Laporan {coll}</title>
<style>
{css}
</style></head><body><main>
<h1>{coll}</h1>
<div class="mut">Environment: {env} · {date} · durasi {dur} s</div>
<div class="stats"><div class="st ok"><b>{passed}</b>request lulus</div><div class="st fail"><b>{failed}</b>request gagal</div><div class="st"><b>{t_pass}/{t_total}</b>test lulus</div></div>
{rows}
</main></body></html>
"#,
        css = CSS,
        env = xml_s(&env),
        date = xml_s(&locale_string(summary.get("startedAt"))),
        dur = js::to_fixed(js::as_f64(summary.get("durationMs")) / 1000.0, 2),
    )
}

const CSS: &str = r#":root{--bg:#fff;--fg:#1c2026;--mut:#6b7280;--line:#e5e7eb;--ok:#15803d;--bad:#dc2626;--soft:#f6f7f9}
@media (prefers-color-scheme:dark){:root{--bg:#15171c;--fg:#e5e7eb;--mut:#9aa3b2;--line:#2c313b;--ok:#4ade80;--bad:#f87171;--soft:#1b1e24}}
body{margin:0;background:var(--bg);color:var(--fg);font:14px/1.5 "Segoe UI",system-ui,sans-serif}
main{max-width:1000px;margin:0 auto;padding:24px 16px}
h1{font-size:20px;margin:0 0 4px}.mut{color:var(--mut)}
.stats{display:flex;gap:10px;flex-wrap:wrap;margin:16px 0}.st{border:1px solid var(--line);border-radius:8px;padding:8px 14px;background:var(--soft)}.st b{display:block;font-size:20px}
.ok b,.r.ok .ic{color:var(--ok)}.fail b,.r.fail .ic{color:var(--bad)}
details.r{border-bottom:1px solid var(--line)}summary{display:grid;grid-template-columns:20px 64px 1fr 50px 70px 50px;gap:8px;padding:8px 4px;cursor:pointer;align-items:center}
.m{font-weight:700;font-size:12px}.n{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.s,.t,.c{color:var(--mut);text-align:right}
.d{padding:0 8px 12px 32px}.u{font-family:Consolas,monospace;font-size:12px;color:var(--mut);word-break:break-all}.e{color:var(--bad);font-family:Consolas,monospace;font-size:12px;white-space:pre-wrap}
ul{list-style:none;padding:0;margin:8px 0 0}li{padding:3px 0}li.ok{color:var(--ok)}li.fail{color:var(--bad)}
@media (max-width:600px){summary{grid-template-columns:20px 50px 1fr 40px}.t,.c{display:none}}"#;
