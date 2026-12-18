//! Port of lib/importers.js (+ scenariosFromFile from lib/bru-writer.js).
//! Every function returns collections in the app's JSON shape (same fields, defaults and key order
//! as the JS objects).

mod bru;
mod bruno_json;
mod common;
mod curl;
mod jsutil;
mod link;
mod openapi;
mod postman;

use bru::{common_dir, dir_of, in_dir, RelFile};
use jsutil::*;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

pub use bruno_json::to_bruno_json;
pub use common::body_hash;

/// One file of a collection folder: path relative to the folder root ("/" separators) and its text.
pub struct SourceFile {
    pub path: String,
    pub content: String,
}

fn rx(pat: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// lib/importers.js `parseText`: cURL, OpenAPI YAML/JSON, a single .bru request, Postman v2.x, Bruno JSON.
pub fn parse_text(text: &str) -> Result<Vec<Value>, String> {
    static CURL: OnceLock<Regex> = OnceLock::new();
    static OAS: OnceLock<Regex> = OnceLock::new();
    static BRU: OnceLock<Regex> = OnceLock::new();
    let t = js_trim(text.strip_prefix('\u{feff}').unwrap_or(text));
    if t.is_empty() {
        return Err("Tidak ada isi untuk di-import".into());
    }
    if rx(r"(?i)^curl(\.exe)?\s", &CURL).is_match(t) {
        return Ok(vec![curl::from_curl(t)?]);
    }
    if rx(r#"(?m)^["']?(openapi|swagger)["']?\s*:"#, &OAS).is_match(t) && !t.starts_with('{') {
        let doc: serde_yaml::Value =
            serde_yaml::from_str(t).map_err(|e| format!("YAML OpenAPI tidak valid: {}", e))?;
        let mut doc = doc;
        let _ = doc.apply_merge();
        return parse_json(&yaml_to_json(doc));
    }
    if !t.starts_with('{') && !t.starts_with('[') && rx(r"(?m)^(meta|get|post|put|patch|delete|options|head)\s*\{", &BRU).is_match(t) {
        return files_to_collections(&[SourceFile { path: "request.bru".into(), content: t.to_string() }]);
    }
    if t.starts_with('<') {
        return Err("Isinya halaman HTML, bukan collection. Gunakan link \"raw\" ke file JSON/.bru.".into());
    }
    let j = json_parse(t).map_err(|_| {
        "Format tidak dikenali. Didukung: koleksi Bruno (.bru / JSON export), Postman v2.x JSON, OpenAPI/Swagger JSON, perintah cURL."
            .to_string()
    })?;
    parse_json(&j)
}

/// lib/importers.js `parseJson`.
pub fn parse_json(j: &Value) -> Result<Vec<Value>, String> {
    let mut j = j;
    if truthy(get(Some(j), "collection")) && truthy(get(get(Some(j), "collection"), "info")) {
        j = j.get("collection").unwrap();
    }
    let jo = Some(j);
    let info = get(jo, "info");
    if truthy(jo)
        && truthy(info)
        && (matches!(get(jo, "item"), Some(Value::Array(_)))
            || js_string(Some(&or_str(get(info, "schema"), ""))).to_lowercase().contains("postman"))
    {
        return Ok(vec![postman::from_postman(j)]);
    }
    if truthy(jo) && (truthy(get(jo, "openapi")) || truthy(get(jo, "swagger"))) {
        return Ok(vec![openapi::from_openapi(j)]);
    }
    if truthy(jo)
        && matches!(get(jo, "items"), Some(Value::Array(_)))
        && (truthy(get(jo, "version")) || truthy(get(jo, "brunoConfig")) || truthy(get(jo, "environments")) || truthy(get(jo, "name")))
    {
        return Ok(vec![bruno_json::from_bruno_json(j)]);
    }
    if truthy(jo) && truthy(get(jo, "requests")) && truthy(get(jo, "folders")) {
        return Err("Postman Collection v1 tidak didukung. Export ulang dari Postman sebagai v2.1.".into());
    }
    Err("JSON tidak dikenali sebagai collection Bruno, Postman v2.x, atau OpenAPI/Swagger.".into())
}

/// lib/importers.js `filesToCollections`: Bruno folder(s) of .bru files (+ bruno.json, environments, ringan-scenarios.json).
pub fn files_to_collections(files: &[SourceFile]) -> Result<Vec<Value>, String> {
    static IGN: OnceLock<Regex> = OnceLock::new();
    static DOC: OnceLock<Regex> = OnceLock::new();
    static BJ: OnceLock<Regex> = OnceLock::new();
    let ign = rx(r"(^|/)(node_modules|\.git)/", &IGN);
    let bj = rx(r"(^|/)bruno\.json$", &BJ);
    let files: Vec<(String, &str)> = files
        .iter()
        .map(|f| (f.path.replace('\\', "/").trim_start_matches('/').to_string(), f.content.as_str()))
        .filter(|(p, _)| !p.is_empty() && !ign.is_match(p))
        .collect();

    let bru_files: Vec<&str> = files.iter().filter(|(p, _)| p.ends_with(".bru")).map(|(p, _)| p.as_str()).collect();
    if bru_files.is_empty() {
        let doc = rx(r"(?i)\.(json|ya?ml)$", &DOC);
        let mut out = vec![];
        for (p, c) in &files {
            if doc.is_match(p) && !bj.is_match(p) {
                out.extend(parse_text(c)?);
            }
        }
        if out.is_empty() {
            return Err("Tidak ditemukan file .bru atau collection JSON.".into());
        }
        return Ok(out);
    }

    let mut roots: Vec<String> = files.iter().filter(|(p, _)| bj.is_match(p)).map(|(p, _)| dir_of(p).to_string()).collect();
    if roots.is_empty() {
        roots.push(common_dir(&bru_files));
    }
    let longest = |p: &str| -> Option<&String> {
        let mut c: Vec<&String> = roots.iter().filter(|r| in_dir(p, r)).collect();
        c.sort_by(|a, b| b.len().cmp(&a.len()));
        c.first().copied()
    };
    let mut out = vec![];
    for root in &roots {
        let own: Vec<RelFile> = files
            .iter()
            .filter(|(p, _)| in_dir(p, root) && longest(p) == Some(root))
            .map(|(p, c)| RelFile {
                rel: if root.is_empty() { p.clone() } else { p[root.len() + 1..].to_string() },
                content: c.to_string(),
            })
            .collect();
        let mut col = bru::build_bru_collection(root, &own);
        if let Some(sf) = own.iter().find(|f| f.rel == "ringan-scenarios.json") {
            let mut by_path: HashMap<String, Value> = HashMap::new();
            fn walk(items: &[Value], m: &mut HashMap<String, Value>) {
                for it in items {
                    if truthy(it.get("fsRel")) {
                        m.insert(js_string(it.get("fsRel")), it.get("id").cloned().unwrap_or(Value::Null));
                    }
                    if is_str(it.get("type"), "folder") {
                        walk(arr(it.get("items")), m);
                    }
                }
            }
            walk(arr(col.get("items")), &mut by_path);
            let sc = bru::scenarios_from_file(&sf.content, &|p: &str| by_path.get(p).cloned());
            common::set(&mut col, "scenarios", Value::Array(sc));
        }
        out.push(col);
    }
    Ok(out)
}

/// lib/importers.js `fromUrl`: GitHub repo/folder/file, Gist, or a raw URL. Sets `source` on each collection.
pub fn from_url(url: &str) -> Result<Vec<Value>, String> {
    link::from_url(url)
}
