//! Parity tests: ringan::importers against the JS importers (lib/importers.js).
//! Expected outputs are produced by `node cli/tests/parity/dump-importers.js`.

use ringan::importers::{self, SourceFile};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("importers")
}

fn run(r: Result<Vec<Value>, String>) -> Value {
    match r {
        Ok(cols) => {
            let bj: Vec<Value> = cols.iter().map(importers::to_bruno_json).collect();
            json!({ "collections": cols, "brunoJson": bj })
        }
        Err(e) => json!({ "error": e }),
    }
}

/// Replaces random ids with stable placeholders (by order of appearance) and timestamps with a constant.
struct Norm {
    ids: HashMap<String, String>,
    uuid: regex::Regex,
    scn: regex::Regex,
}
impl Norm {
    fn new() -> Self {
        Norm {
            ids: HashMap::new(),
            uuid: regex::Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap(),
            scn: regex::Regex::new(r"^scn[0-9a-z]{8}\d+$").unwrap(),
        }
    }
    fn value(&mut self, v: &Value) -> Value {
        match v {
            Value::String(s) if self.uuid.is_match(s) => {
                let n = self.ids.len();
                Value::String(self.ids.entry(s.clone()).or_insert_with(|| format!("<id-{}>", n)).clone())
            }
            Value::String(s) if self.scn.is_match(s) => json!("<scn>"),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.value(x)).collect()),
            Value::Object(m) => {
                let mut o = Map::new();
                for (k, x) in m {
                    let nv = match k.as_str() {
                        "uid" if x.is_string() => json!("<uid>"),
                        "importedAt" if x.is_string() => json!("<ts>"),
                        _ => self.value(x),
                    };
                    o.insert(k.clone(), nv);
                }
                Value::Object(o)
            }
            other => other.clone(),
        }
    }
}
fn norm(v: &Value) -> String {
    serde_json::to_string_pretty(&Norm::new().value(v)).unwrap()
}

fn compare(name: &str, actual: &Value, expected_file: &Path, failures: &mut Vec<String>) {
    let text = std::fs::read_to_string(expected_file)
        .unwrap_or_else(|_| panic!("missing {} (run node cli/tests/parity/dump-importers.js)", expected_file.display()));
    let expected: Value = serde_json::from_str(&text).unwrap();
    let (a, e) = (norm(actual), norm(&expected));
    if a != e {
        let (al, el): (Vec<&str>, Vec<&str>) = (a.lines().collect(), e.lines().collect());
        let i = al.iter().zip(el.iter()).position(|(x, y)| x != y).unwrap_or(al.len().min(el.len()));
        let ctx = |l: &Vec<&str>| l[i.saturating_sub(3)..(i + 3).min(l.len())].join("\n");
        failures.push(format!("{} differs at line {}:\n--- rust\n{}\n--- js\n{}", name, i + 1, ctx(&al), ctx(&el)));
    }
}

fn sorted_dir(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn walk(dir: &Path, base: &str, out: &mut Vec<String>) {
    for name in sorted_dir(dir) {
        let full = dir.join(&name);
        let rel = if base.is_empty() { name.clone() } else { format!("{}/{}", base, name) };
        if full.is_dir() {
            walk(&full, &rel, out);
        } else {
            out.push(rel);
        }
    }
}

#[test]
fn text_fixtures_match_js() {
    let dir = fixtures().join("text");
    let mut failures = vec![];
    let mut n = 0;
    for name in sorted_dir(&dir) {
        let content = std::fs::read_to_string(dir.join(&name)).unwrap();
        let actual = run(importers::parse_text(&content));
        compare(&format!("text/{}", name), &actual, &fixtures().join("expected").join("text").join(format!("{}.json", name)), &mut failures);
        n += 1;
    }
    assert!(n >= 30, "expected the text fixtures, found {}", n);
    assert!(failures.is_empty(), "{} of {} text fixtures differ:\n\n{}", failures.len(), n, failures.join("\n\n"));
}

#[test]
fn folder_fixtures_match_js() {
    let dir = fixtures().join("folders");
    let mut failures = vec![];
    let mut n = 0;
    for name in sorted_dir(&dir) {
        let root = dir.join(&name);
        if !root.is_dir() {
            continue;
        }
        let mut rels = vec![];
        walk(&root, "", &mut rels);
        rels.sort();
        let files: Vec<SourceFile> = rels
            .iter()
            .map(|r| SourceFile { path: r.clone(), content: std::fs::read_to_string(root.join(r)).unwrap() })
            .collect();
        let actual = run(importers::files_to_collections(&files));
        compare(&format!("folders/{}", name), &actual, &fixtures().join("expected").join("folders").join(format!("{}.json", name)), &mut failures);
        n += 1;
    }
    assert!(n >= 4);
    assert!(failures.is_empty(), "{} of {} folder fixtures differ:\n\n{}", failures.len(), n, failures.join("\n\n"));
}

#[test]
fn windows_paths_and_ignored_dirs() {
    let files = vec![
        SourceFile { path: "\\\\col\\a.bru".into(), content: "get {\n  url: http://a\n}\n".into() },
        SourceFile { path: "col/.git/x.bru".into(), content: "get {\n  url: http://x\n}\n".into() },
        SourceFile { path: "".into(), content: "get {\n  url: http://y\n}\n".into() },
    ];
    let cols = importers::files_to_collections(&files).unwrap();
    assert_eq!(cols.len(), 1);
    assert_eq!(cols[0]["name"], "col");
    assert_eq!(cols[0]["items"].as_array().unwrap().len(), 1);
    assert_eq!(cols[0]["items"][0]["fsRel"], "a.bru");
    assert_eq!(
        importers::files_to_collections(&[SourceFile { path: "readme.md".into(), content: "x".into() }]).unwrap_err(),
        "Tidak ditemukan file .bru atau collection JSON."
    );
}

#[test]
fn body_hash_matches_js() {
    assert_eq!(importers::body_hash(&json!({ "mode": "json", "content": "{\n  \"a\": 1\n}", "form": [] })), "8604d5161c8521cc");
    assert_eq!(importers::body_hash(&Value::Null), "5b0e7b861bb78ddc");
    assert_eq!(
        importers::body_hash(&json!({ "mode": "multipart", "form": [{ "key": "f", "value": "" }, { "key": "t", "value": "v", "type": "file" }] })),
        "0297096047efa235"
    );
}

#[test]
fn from_url_rejects_bad_links() {
    assert_eq!(importers::from_url("not a url").unwrap_err(), "Link tidak valid");
    assert_eq!(importers::from_url("ftp://example.com/x.json").unwrap_err(), "Link harus http:// atau https://");
    assert_eq!(importers::from_url("file:///C:/x.json").unwrap_err(), "Link harus http:// atau https://");
    assert_eq!(
        importers::from_url("https://github.com/onlyowner").unwrap_err(),
        "Link GitHub harus berbentuk github.com/<owner>/<repo>[/tree/<branch>/<folder>]"
    );
}

/// Tiny HTTP server on 127.0.0.1 answering a fixed set of paths.
fn serve(routes: Vec<(&'static str, u16, String)>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = vec![0u8; 8192];
            let mut req = Vec::new();
            loop {
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let head = String::from_utf8_lossy(&req).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_string();
            let ua_ok = head.to_lowercase().contains("user-agent: ringanapi");
            let (status, body) = routes
                .iter()
                .find(|(p, _, _)| *p == path)
                .map(|(_, st, b)| (*st, b.clone()))
                .unwrap_or((404, "not found".into()));
            let status = if ua_ok { status } else { 400 };
            let resp = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, body.len(), body);
            let _ = s.write_all(resp.as_bytes());
        }
    });
    port
}

#[test]
fn from_url_raw_links_with_local_server() {
    let bru = "meta {\n  name: Remote\n  seq: 1\n}\n\nget {\n  url: http://remote/x\n}\n".to_string();
    let postman = r#"{"info":{"name":"Remote PM","schema":"postman"},"item":[]}"#.to_string();
    let port = serve(vec![
        ("/dir/remote.bru", 200, format!("\u{feff}{}", bru)),
        ("/pm.json", 200, postman),
        ("/limited", 429, "slow down".into()),
        ("/forbidden", 403, "no".into()),
        ("/boom", 500, "err".into()),
    ]);
    let base = format!("http://127.0.0.1:{}", port);

    let url = format!("{}/dir/remote.bru", base);
    let cols = importers::from_url(&url).unwrap();
    assert_eq!(cols.len(), 1);
    assert_eq!(cols[0]["name"], "Imported");
    assert_eq!(cols[0]["items"][0]["name"], "Remote");
    assert_eq!(cols[0]["items"][0]["fsRel"], "remote.bru");
    assert_eq!(cols[0]["source"]["type"], "url");
    assert_eq!(cols[0]["source"]["url"], url.as_str());
    let ts = cols[0]["source"]["importedAt"].as_str().unwrap();
    assert!(regex::Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$").unwrap().is_match(ts), "{}", ts);
    let keys: Vec<&String> = cols[0]["source"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["type", "url", "importedAt"]);

    let cols = importers::from_url(&format!("{}/pm.json?x=1", base)).unwrap();
    assert_eq!(cols[0]["name"], "Remote PM");
    // `source` keeps its place in the collection object (after activeEnvId).
    let keys: Vec<&String> = cols[0].as_object().unwrap().keys().collect();
    assert_eq!(keys.last().unwrap().as_str(), "source");

    let u = format!("{}/missing", base);
    assert_eq!(
        importers::from_url(&u).unwrap_err(),
        format!("Gagal mengambil {} (HTTP 404). Pastikan link benar dan repository bersifat publik (atau set env GITHUB_TOKEN).", u)
    );
    for (p, code) in [("/limited", 429), ("/forbidden", 403)] {
        let u = format!("{}{}", base, p);
        assert_eq!(
            importers::from_url(&u).unwrap_err(),
            format!("Gagal mengambil {} (HTTP {}). Kemungkinan rate limit GitHub; coba lagi nanti atau set env GITHUB_TOKEN.", u, code)
        );
    }
    let u = format!("{}/boom", base);
    assert_eq!(importers::from_url(&u).unwrap_err(), format!("Gagal mengambil {} (HTTP 500)", u));
}
