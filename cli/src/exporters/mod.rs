//! Port of lib/exporters.js (Postman v2.1, OpenAPI 3 JSON/YAML, Bruno JSON) and lib/docs-html.js.
//! Every exporter returns the document plus warnings telling the user what could not be mapped.
//! Output text is identical to the Node version (JSON key order and number formatting as in
//! `JSON.stringify`, YAML as js-yaml's `dump(doc, { noRefs: true, lineWidth: 120 })`).

pub(crate) mod js;
mod nfkd;
pub mod html;
pub mod openapi;
pub mod postman;
mod yaml;

use serde_json::Value;

pub use html::{curl_for, md, to_html_docs};
pub use openapi::{infer_schema, to_openapi};
pub use postman::{asserts_to_pm, to_postman, to_postman_with_id};

pub struct Export {
    pub filename: String,
    pub content: String,
    pub warnings: Vec<String>,
}

/// `FORMATS` of lib/exporters.js: (format, file extension, mime, label).
pub const FORMATS: [(&str, &str, &str, &str); 5] = [
    ("bruno", ".bruno.json", "application/json", "Bruno JSON"),
    ("postman", ".postman_collection.json", "application/json", "Postman Collection v2.1"),
    ("openapi", ".openapi.json", "application/json", "OpenAPI 3 (JSON)"),
    ("openapi-yaml", ".openapi.yaml", "application/yaml", "OpenAPI 3 (YAML)"),
    ("html", ".docs.html", "text/html", "Dokumentasi HTML"),
];

/// Bruno JSON of a collection (lib/importers.js `toBrunoJson`, ported in the importers module).
fn bruno_json(col: &Value) -> Result<Value, String> {
    Ok(crate::importers::to_bruno_json(col))
}

/// JSON text exactly like `JSON.stringify(v, null, 2)`.
pub fn to_json_text(v: &Value) -> String {
    js::stringify(v, Some(2))
}

/// YAML text exactly like js-yaml `dump(v, { noRefs: true, lineWidth: 120 })`.
pub fn to_yaml_text(v: &Value) -> String {
    yaml::dump(&js::normalize(v), 120)
}

/// Base file name of an export (`col.name` without characters Windows refuses).
fn base_name(col: &Value) -> String {
    let name = js::or_empty(col.get("name"));
    let name = if name.is_empty() { "collection".to_string() } else { name };
    let mut out = String::new();
    let mut last_bad = false;
    for c in name.chars() {
        let bad = matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
        if bad {
            if !last_bad {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        last_bad = bad;
    }
    // .replace(/\s+/g, ' ').trim()
    let mut collapsed = String::new();
    let mut in_ws = false;
    for c in out.chars() {
        if js::is_ws(c) {
            if !in_ws {
                collapsed.push(' ');
            }
            in_ws = true;
        } else {
            collapsed.push(c);
            in_ws = false;
        }
    }
    let t = js::trim(&collapsed).to_string();
    if t.is_empty() { "collection".into() } else { t }
}

/// lib/exporters.js `exportCollection(col, format, { includeEnv })`.
/// format: postman | openapi | openapi-yaml | bruno | html
pub fn export_collection(col: &Value, format: &str, include_env: bool) -> Result<Export, String> {
    let f = FORMATS.iter().find(|f| f.0 == format).ok_or_else(|| {
        format!("Format export tidak dikenal: {}. Pilihan: {}", format, FORMATS.iter().map(|f| f.0).collect::<Vec<_>>().join(", "))
    })?;
    let filename = base_name(col) + f.1;
    let empty = Value::Object(Default::default());
    match format {
        "html" => {
            let (content, warnings) = to_html_docs(col, &empty, None);
            Ok(Export { filename, content, warnings })
        }
        "bruno" => {
            let doc = bruno_json(col)?;
            let mut warnings = vec![];
            if js::arr(col, "environments").iter().any(|e| js::arr(e, "vars").iter().any(|v| js::truthy_k(v, "secret"))) {
                warnings.push("Nilai secret environment dikosongkan.".to_string());
            }
            Ok(Export { filename, content: to_json_text(&doc), warnings })
        }
        "postman" => {
            let (doc, warnings) = to_postman(col, include_env);
            Ok(Export { filename, content: to_json_text(&doc), warnings })
        }
        _ => {
            let (doc, warnings) = to_openapi(col, &empty);
            let content = if format == "openapi-yaml" { yaml::dump(&doc, 120) } else { to_json_text(&doc) };
            Ok(Export { filename, content, warnings })
        }
    }
}
