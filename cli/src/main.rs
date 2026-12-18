//! Ringan API CLI (Rust). Same commands, options, output and exit codes as the former bin/ringan.js:
//!   ringan run <source> [options]
//!   ringan export <source> [options]
//!   ringan list
//! <source>: a Bruno collection folder, a JSON/YAML/.bru file, a link, or the name of a collection saved in the app.

use ringan::engine::{self, Ctx, Settings};
use ringan::importers::{self, SourceFile};
use ringan::sandbox::Sandbox;
use ringan::util::{arr_of, count_requests, each_request, js_str, str_of};
use ringan::{exporters, reporters};
use serde_json::{json, Value};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn help() -> String {
    format!(
        r#"Ringan API CLI {VERSION}

Pemakaian:
  ringan run <sumber> [opsi]     Jalankan semua request dalam koleksi
  ringan export <sumber> [opsi]  Export koleksi ke Postman / OpenAPI 3 / Bruno JSON / dokumentasi HTML
  ringan list                    Tampilkan koleksi yang tersimpan di aplikasi

<sumber>: folder koleksi Bruno, file JSON/YAML/.bru, link, atau nama koleksi di aplikasi.

Opsi run:
  -e, --env <nama>               Environment yang dipakai
      --env-var <key=value>      Set/override variabel environment (boleh berulang)
  -f, --folder <path>            Hanya jalankan folder tertentu, mis. "Users/Admin"
  -s, --scenario <nama>          Jalankan skenario (alur berurutan) yang dibuat di aplikasi
  -r, --reporter <list>          cli,json,junit,html (default: cli). Boleh dipisah koma
  -o, --output <dir>             Folder laporan (default: ./ringan-reports)
      --bail                     Berhenti di request pertama yang gagal
      --delay <ms>               Jeda antar request
      --timeout <ms>             Timeout per request (default 30000)
      --insecure                 Jangan verifikasi sertifikat TLS
      --no-redirect              Jangan ikuti redirect
      --store <file>             Lokasi store.json aplikasi (default: dicari otomatis)
      --collection <nama>        Pilih koleksi jika sumber berisi lebih dari satu
  -q, --quiet                    Hanya tampilkan ringkasan

Opsi export:
  -t, --format <f>               postman | openapi | openapi-yaml | bruno | html (default: postman)
  -o, --output <file|dir>        File tujuan, atau folder (nama file otomatis). Default: folder saat ini
  -e, --env <nama>               Environment untuk nilai server/contoh (OpenAPI) atau variabel (Postman)

Contoh:
  ringan run ./api-tests -e dev --scenario "Login lalu buat order"
  ringan export ./api-tests -t openapi-yaml -o openapi.yaml
  ringan export "Nama Koleksi" -t postman -o ./exports
  ringan export ./api-tests -t html -o docs.html

Exit code: 0 jika semua lulus, 1 jika ada yang gagal, 2 jika error pemakaian.
"#
    )
}

#[derive(Default)]
struct Opts {
    pos: Vec<String>,
    env: Option<String>,
    env_vars: Vec<String>,
    folder: Option<String>,
    scenario: Option<String>,
    reporters: Vec<String>,
    output: Option<String>,
    bail: bool,
    delay: u64,
    timeout: u64,
    insecure: bool,
    no_redirect: bool,
    store: Option<String>,
    collection: Option<String>,
    quiet: bool,
    format: Option<String>,
    help: bool,
    version: bool,
}

fn parse_args(argv: &[String]) -> Opts {
    let mut o = Opts { reporters: vec!["cli".into()], timeout: 30000, ..Default::default() };
    let mut i = 0;
    while i < argv.len() {
        let mut a = argv[i].clone();
        let mut val: Option<String> = None;
        if a.starts_with("--") {
            if let Some(eq) = a.find('=') {
                val = Some(a[eq + 1..].to_string());
                a.truncate(eq);
            }
        }
        let mut next = || -> String {
            if let Some(v) = val.take() {
                return v;
            }
            i += 1;
            argv.get(i).cloned().unwrap_or_default()
        };
        match a.as_str() {
            "-e" | "--env" => o.env = Some(next()),
            "--env-var" => o.env_vars.push(next()),
            "-f" | "--folder" => o.folder = Some(next()),
            "-s" | "--scenario" => o.scenario = Some(next()),
            "-r" | "--reporter" => o.reporters = next().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            "-o" | "--output" => o.output = Some(next()),
            "--bail" => o.bail = true,
            "--delay" => o.delay = next().parse::<f64>().map(|x| x.max(0.0) as u64).unwrap_or(0),
            "--timeout" => o.timeout = next().parse::<f64>().ok().filter(|x| *x > 0.0).map(|x| x as u64).unwrap_or(30000),
            "--insecure" => o.insecure = true,
            "--no-redirect" => o.no_redirect = true,
            "--store" => o.store = Some(next()),
            "--collection" => o.collection = Some(next()),
            "-q" | "--quiet" => o.quiet = true,
            "-t" | "--format" => o.format = Some(next()),
            "-h" | "--help" => o.help = true,
            "-v" | "--version" => o.version = true,
            _ => o.pos.push(a),
        }
        i += 1;
    }
    o
}

// ---------------------------------------------------------------- colours
struct C {
    on: bool,
}
impl C {
    fn wrap(&self, code: &str, s: &str) -> String {
        if self.on { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    fn g(&self, s: &str) -> String { self.wrap("32", s) }
    fn r(&self, s: &str) -> String { self.wrap("31", s) }
    fn y(&self, s: &str) -> String { self.wrap("33", s) }
    fn d(&self, s: &str) -> String { self.wrap("2", s) }
    fn b(&self, s: &str) -> String { self.wrap("1", s) }
}

// ---------------------------------------------------------------- app data
fn store_candidates(explicit: &Option<String>) -> Vec<PathBuf> {
    if let Some(e) = explicit {
        return vec![PathBuf::from(e)];
    }
    let mut list = vec![];
    if let Ok(d) = std::env::var("RINGAN_DATA") {
        list.push(Path::new(&d).join("store.json"));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        list.push(dir.join("data").join("store.json"));
    }
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    if cfg!(windows) {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| format!("{home}\\AppData\\Roaming"));
        list.push(Path::new(&appdata).join("Ringan API").join("data").join("store.json"));
    } else if cfg!(target_os = "macos") {
        list.push(Path::new(&home).join("Library/Application Support/Ringan API/data/store.json"));
    } else {
        let cfg = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
        list.push(Path::new(&cfg).join("Ringan API/data/store.json"));
    }
    list
}

fn load_stores(explicit: &Option<String>) -> Vec<(PathBuf, Value)> {
    let mut out = vec![];
    for f in store_candidates(explicit) {
        if let Ok(t) = std::fs::read_to_string(&f) {
            if let Ok(v) = serde_json::from_str::<Value>(&t) {
                if !out.iter().any(|(p, _): &(PathBuf, Value)| p == &f) {
                    out.push((f, v));
                }
            }
        }
    }
    out
}

fn read_tree(dir: &Path) -> Vec<SourceFile> {
    let mut files = vec![];
    fn walk(d: &Path, rel: &str, files: &mut Vec<SourceFile>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut ents: Vec<_> = rd.flatten().collect();
        ents.sort_by_key(|e| e.file_name());
        for ent in ents {
            let name = ent.file_name().to_string_lossy().into_owned();
            if name == "node_modules" || name == ".git" {
                continue;
            }
            let p = ent.path();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if p.is_dir() {
                walk(&p, &r, files);
            } else {
                let lower = name.to_lowercase();
                if lower.ends_with(".bru") || lower.ends_with(".json") || lower.ends_with(".yaml") || lower.ends_with(".yml") {
                    if let Ok(content) = std::fs::read_to_string(&p) {
                        files.push(SourceFile { path: r, content });
                    }
                }
            }
        }
    }
    walk(dir, "", &mut files);
    files
}

fn load_collections(src: &str, opts: &Opts) -> Result<Vec<Value>, String> {
    let lower = src.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return importers::from_url(src);
    }
    let p = Path::new(src);
    if p.exists() {
        if p.is_dir() {
            return importers::files_to_collections(&read_tree(p));
        }
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        if src.ends_with(".bru") {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            return importers::files_to_collections(&[SourceFile { path: name, content: text }]);
        }
        return importers::parse_text(&text);
    }
    for (_, data) in load_stores(&opts.store) {
        if let Some(c) = arr_of(&data, "collections").iter().find(|x| str_of(x, "name").to_lowercase() == lower) {
            return Ok(vec![c.clone()]);
        }
    }
    Err(format!("Sumber \"{src}\" tidak ditemukan: bukan folder/file/link, dan tidak ada koleksi dengan nama itu di aplikasi. Jalankan \"ringan list\" untuk melihat koleksi."))
}

/// Folder path "Users/Admin" -> list of folder ids from the root.
fn find_folder(col: &Value, folder_path: &str) -> Result<Vec<String>, String> {
    let mut items = arr_of(col, "items");
    let mut ids = vec![];
    for part in folder_path.split('/').map(str::trim).filter(|s| !s.is_empty()) {
        let f = items
            .iter()
            .find(|x| str_of(x, "type") == "folder" && str_of(x, "name").to_lowercase() == part.to_lowercase())
            .ok_or_else(|| format!("Folder \"{}\" tidak ditemukan di koleksi \"{}\"", folder_path, str_of(col, "name")))?;
        ids.push(str_of(f, "id").to_string());
        items = arr_of(f, "items");
    }
    Ok(ids)
}

fn kv(k: &str, v: &str) -> Value {
    json!({ "key": k, "value": v, "enabled": true })
}

fn pad(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len >= n { s.to_string() } else { format!("{s}{}", " ".repeat(n - len)) }
}

fn run_collection(col: &mut Value, opts: &Opts, c: &C) -> Result<Value, String> {
    let name = str_of(col, "name").to_string();
    if !col.get("environments").map(Value::is_array).unwrap_or(false) {
        col["environments"] = json!([]);
    }
    if let Some(want) = &opts.env {
        let env = arr_of(col, "environments").iter().find(|e| str_of(e, "name").to_lowercase() == want.to_lowercase()).cloned();
        match env {
            Some(e) => col["activeEnvId"] = e["id"].clone(),
            None => {
                let names: Vec<&str> = arr_of(col, "environments").iter().map(|e| str_of(e, "name")).collect();
                return Err(format!("Environment \"{}\" tidak ada di koleksi \"{}\". Tersedia: {}", want, name, if names.is_empty() { "(tidak ada)".into() } else { names.join(", ") }));
            }
        }
    } else if opts.env_vars.is_empty() {
        col["activeEnvId"] = Value::Null;
    }
    if !opts.env_vars.is_empty() {
        if ringan::util::active_env(col).is_none() {
            col["environments"].as_array_mut().unwrap().push(json!({ "id": "cli-env", "name": "cli", "vars": [] }));
            col["activeEnvId"] = json!("cli-env");
        }
        let env_id = str_of(col, "activeEnvId").to_string();
        let env = col["environments"].as_array_mut().unwrap().iter_mut().find(|e| str_of(e, "id") == env_id).unwrap();
        for pair in &opts.env_vars {
            let i = pair.find('=').filter(|i| *i >= 1).ok_or_else(|| format!("--env-var harus berbentuk key=value (dapat: {pair})"))?;
            let (k, v) = (&pair[..i], &pair[i + 1..]);
            let vars = ringan::util::arr_mut(env, "vars");
            match vars.iter_mut().find(|x| str_of(x, "key") == k) {
                Some(row) => {
                    row["value"] = json!(v);
                    row["enabled"] = json!(true);
                }
                None => vars.push(kv(k, v)),
            }
        }
    }
    let env_name = ringan::util::active_env(col).map(|e| str_of(e, "name").to_string());
    let scn = match &opts.scenario {
        Some(want) => {
            let all = arr_of(col, "scenarios");
            match all.iter().find(|x| str_of(x, "name").to_lowercase() == want.to_lowercase()) {
                Some(s) => Some(s.clone()),
                None => {
                    let names: Vec<&str> = all.iter().map(|x| str_of(x, "name")).collect();
                    return Err(format!("Skenario \"{}\" tidak ada di koleksi \"{}\". Tersedia: {}", want, name, if names.is_empty() { "(belum ada skenario)".into() } else { names.join(", ") }));
                }
            }
        }
        None => None,
    };
    let folder = match (&opts.folder, &scn) {
        (Some(f), None) => Some(find_folder(col, f)?),
        _ => None,
    };
    let list = if scn.is_some() { vec![] } else { engine::run_list(col, folder.as_deref()) };
    let mut ctx = Ctx {
        settings: Settings { timeout_ms: opts.timeout, verify_tls: !opts.insecure, follow_redirects: !opts.no_redirect },
        sandbox: Sandbox::new(10000),
        runtime: Default::default(),
    };
    let collection_label = match &scn { Some(s) => format!("{} — {}", name, str_of(s, "name")), None => name.clone() };
    let started = ringan::util::now_iso();
    let t0 = std::time::Instant::now();
    let head = match &scn {
        Some(s) => c.d(&format!("  [skenario: {}]  {} langkah", str_of(s, "name"), arr_of(s, "steps").len())),
        None => format!("{}  {}", match &opts.folder { Some(f) => c.d(&format!("  [folder: {f}]")), None => String::new() }, c.d(&format!("{} request", list.len()))),
    };
    if !opts.quiet {
        println!("\n{}{}{}\n", c.b(&name), env_name.as_ref().map(|e| c.d(&format!("  [env: {e}]"))).unwrap_or_default(), head);
    }

    let mut anc_of: std::collections::HashMap<String, Vec<String>> = Default::default();
    each_request(arr_of(col, "items"), &mut |it, anc| {
        anc_of.insert(str_of(it, "id").to_string(), anc.iter().map(|a| str_of(a, "name").to_string()).collect());
    });
    let mut results: Vec<Value> = vec![];
    let mut on_result = |item: &Value, path: Vec<String>, r: &Value| {
        let ok = engine::result_ok(r);
        let resp = r.get("response").filter(|x| !x.is_null());
        let tests: Vec<Value> = arr_of(r, "tests")
            .iter()
            .map(|t| json!({ "name": t.get("name").cloned().unwrap_or(Value::Null), "passed": t.get("passed").and_then(Value::as_bool).unwrap_or(false), "error": t.get("error").cloned().filter(|e| !e.is_null()).unwrap_or(Value::Null), "kind": t.get("kind").cloned().unwrap_or(Value::Null) }))
            .collect();
        let rec = json!({
            "name": item.get("name").cloned().unwrap_or(Value::Null),
            "path": path,
            "method": item.get("method").cloned().unwrap_or(Value::Null),
            "url": r.get("request").and_then(|q| q.get("url")).cloned().unwrap_or_else(|| item.get("url").cloned().unwrap_or(Value::Null)),
            "status": resp.and_then(|x| x.get("status")).cloned().unwrap_or(Value::Null),
            "timeMs": resp.and_then(|x| x.get("timeMs")).cloned().unwrap_or(Value::Null),
            "ok": ok,
            "skipped": r.get("skipped").and_then(Value::as_bool).unwrap_or(false),
            "error": r.get("error").cloned().filter(|e| !e.is_null()).unwrap_or(Value::Null),
            "scriptError": r.get("scriptError").cloned().filter(|e| !e.is_null()).unwrap_or(Value::Null),
            "unresolved": r.get("unresolved").cloned().unwrap_or(json!([])),
            "tests": tests,
        });
        if !opts.quiet {
            let skipped = rec["skipped"].as_bool().unwrap_or(false);
            let icon = if skipped { c.d("–") } else if ok { c.g("✓") } else { c.r("✗") };
            let st = match rec["status"].as_i64() { None => c.r("ERR"), Some(s) if s < 400 => c.g(&s.to_string()), Some(s) => c.r(&s.to_string()) };
            let t = rec["timeMs"].as_f64().map(|x| c.d(&format!("{} ms", x.round() as i64))).unwrap_or_default();
            let tl = arr_of(&rec, "tests");
            let tc = if tl.is_empty() { String::new() } else { c.d(&format!("  {}/{} test", tl.iter().filter(|x| x["passed"].as_bool() == Some(true)).count(), tl.len())) };
            let mut full: Vec<String> = arr_of(&rec, "path").iter().map(js_str).collect();
            full.push(js_str(&rec["name"]));
            println!("  {} {} {}  {}  {}{}", icon, pad(&js_str(&rec["method"]), 6), full.join(" / "), st, t, tc);
            if !rec["error"].is_null() { println!("{}", c.r(&format!("      {}", js_str(&rec["error"])))); }
            if !rec["scriptError"].is_null() { println!("{}", c.r(&format!("      {}", js_str(&rec["scriptError"])))); }
            let un: Vec<String> = arr_of(&rec, "unresolved").iter().map(js_str).collect();
            if !un.is_empty() { println!("{}", c.y(&format!("      variabel tidak ditemukan: {}", un.join(", ")))); }
            for x in tl.iter().filter(|x| x["passed"].as_bool() != Some(true)) {
                let err = if x["error"].is_null() { String::new() } else { c.d(&format!("\n        {}", js_str(&x["error"]).replace('\n', "\n        "))) };
                println!("{}{}", c.r(&format!("      ✗ {}", js_str(&x["name"]))), err);
            }
            for x in arr_of(r, "extracted") {
                if x["ok"].as_bool() == Some(true) {
                    let v = serde_json::to_string(&x["value"]).unwrap_or_default();
                    println!("{}", c.d(&format!("      → {{{{{}}}}} = {}", js_str(&x["var"]), v.chars().take(80).collect::<String>())));
                } else {
                    println!("{}", c.r(&format!("      ✗ {{{{{}}}}} tidak ditemukan ({} {})", js_str(&x["var"]), js_str(&x["from"]), js_str(&x["path"]))));
                }
            }
        }
        results.push(rec);
    };
    if let Some(s) = &scn {
        engine::run_scenario(s, col, &mut ctx, &mut |i, sr| {
            let req_id = str_of(&sr["step"], "reqId").to_string();
            let item = match sr.get("item") {
                Some(it) if !it.is_null() => it.clone(),
                _ => json!({ "name": format!("Langkah {} (request tidak ditemukan)", i + 1), "method": "?", "url": "" }),
            };
            let mut r = if sr.get("skipped").and_then(Value::as_bool).unwrap_or(false) {
                json!({ "skipped": true, "tests": [], "logs": [] })
            } else {
                sr.get("result").cloned().unwrap_or(json!({}))
            };
            if let Some(ex) = sr.get("extracted") {
                r["extracted"] = ex.clone();
            }
            on_result(&item, anc_of.get(&req_id).cloned().unwrap_or_default(), &r);
        });
    } else {
        engine::run_all(&list, col, &mut ctx, opts.delay, opts.bail, &mut |entry, r| {
            on_result(&entry.item, entry.anc.iter().map(|a| str_of(a, "name").to_string()).collect(), r);
        });
    }
    Ok(json!({ "collection": collection_label, "env": env_name, "startedAt": started, "durationMs": t0.elapsed().as_millis() as u64, "results": results }))
}

fn print_summary(s: &Value, c: &C) -> bool {
    let rs = arr_of(s, "results");
    let ok = rs.iter().filter(|r| r["ok"].as_bool() == Some(true)).count();
    let fail = rs.iter().filter(|r| r["ok"].as_bool() != Some(true) && r["skipped"].as_bool() != Some(true)).count();
    let t_total: usize = rs.iter().map(|r| arr_of(r, "tests").len()).sum();
    let t_pass: usize = rs.iter().map(|r| arr_of(r, "tests").iter().filter(|t| t["passed"].as_bool() == Some(true)).count()).sum();
    let dur = s["durationMs"].as_f64().unwrap_or(0.0) / 1000.0;
    println!(
        "\n  Request: {}, {}   Test: {}/{}   Durasi: {:.2} s",
        c.g(&format!("{ok} lulus")),
        if fail > 0 { c.r(&format!("{fail} gagal")) } else { "0 gagal".into() },
        t_pass,
        t_total,
        dur
    );
    fail == 0
}

fn write_reports(summaries: &[Value], opts: &Opts, c: &C) -> Result<(), String> {
    let kinds: Vec<&String> = opts.reporters.iter().filter(|r| r.as_str() != "cli").collect();
    if kinds.is_empty() {
        return Ok(());
    }
    let dir = std::path::absolute(opts.output.clone().unwrap_or_else(|| "ringan-reports".into())).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let re = regex::Regex::new(r#"[\\/:*?"<>|\s]+"#).unwrap();
    for s in summaries {
        let base = re.replace_all(str_of(s, "collection"), "_").to_string();
        for k in &kinds {
            let (file, content) = match k.as_str() {
                "json" => (dir.join(format!("{base}.json")), reporters::to_json(s)),
                "junit" => (dir.join(format!("{base}.junit.xml")), reporters::to_junit(s)),
                "html" => (dir.join(format!("{base}.html")), reporters::to_html(s)),
                other => {
                    eprintln!("Reporter tidak dikenal: {other}");
                    continue;
                }
            };
            std::fs::write(&file, content).map_err(|e| e.to_string())?;
            println!("{}", c.d(&format!("  Laporan {}: {}", k, file.display())));
        }
    }
    Ok(())
}

fn export_cmd(src: &str, opts: &Opts, c: &C) -> Result<i32, String> {
    let mut cols = load_collections(src, opts)?;
    if let Some(want) = &opts.collection {
        cols.retain(|x| str_of(x, "name").to_lowercase() == want.to_lowercase());
    }
    if cols.is_empty() {
        return Err("Tidak ada koleksi untuk di-export.".into());
    }
    let format = opts.format.clone().unwrap_or_else(|| "postman".into());
    let many = cols.len() > 1;
    for col in cols.iter_mut() {
        if let Some(want) = &opts.env {
            let env = arr_of(col, "environments").iter().find(|e| str_of(e, "name").to_lowercase() == want.to_lowercase()).cloned();
            match env {
                Some(e) => col["activeEnvId"] = e["id"].clone(),
                None => return Err(format!("Environment \"{}\" tidak ada di koleksi \"{}\".", want, str_of(col, "name"))),
            }
        }
        let out = exporters::export_collection(col, &format, true)?;
        let mut file = std::path::absolute(opts.output.clone().unwrap_or_else(|| out.filename.clone())).map_err(|e| e.to_string())?;
        if (opts.output.is_some() && file.is_dir()) || many {
            let dir = match &opts.output { Some(o) => std::path::absolute(o).map_err(|e| e.to_string())?, None => std::env::current_dir().map_err(|e| e.to_string())? };
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            file = dir.join(&out.filename);
        }
        std::fs::write(&file, &out.content).map_err(|e| e.to_string())?;
        println!("{} {} -> {}", c.g("✓"), str_of(col, "name"), file.display());
        for w in &out.warnings {
            println!("{}", c.y(&format!("  • {w}")));
        }
    }
    Ok(0)
}

fn real_main(c: &C) -> Result<i32, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let opts = parse_args(&argv);
    if opts.version {
        println!("{VERSION}");
        return Ok(0);
    }
    let cmd = opts.pos.first().cloned();
    let src = opts.pos.get(1).cloned();
    let Some(cmd) = cmd else {
        println!("{}", help());
        return Ok(2);
    };
    if opts.help {
        println!("{}", help());
        return Ok(0);
    }
    if cmd == "list" {
        let stores = load_stores(&opts.store);
        if stores.is_empty() {
            println!("Tidak ada data aplikasi yang ditemukan.");
            return Ok(0);
        }
        for (file, data) in stores {
            println!("{}", c.d(&file.display().to_string()));
            for col in arr_of(&data, "collections") {
                let n = count_requests(arr_of(col, "items"));
                let envs: Vec<&str> = arr_of(col, "environments").iter().map(|e| str_of(e, "name")).collect();
                let fs_path = str_of(col, "fsPath");
                println!(
                    "  {}  {}",
                    str_of(col, "name"),
                    c.d(&format!("{} request · env: {}{}", n, if envs.is_empty() { "-".into() } else { envs.join(", ") }, if fs_path.is_empty() { String::new() } else { format!(" · folder: {fs_path}") }))
                );
            }
        }
        return Ok(0);
    }
    if cmd == "export" {
        if let Some(src) = &src {
            return export_cmd(src, &opts, c);
        }
    }
    let (true, Some(src)) = (cmd == "run", src) else {
        eprintln!("{}", help());
        return Ok(2);
    };
    let mut cols = load_collections(&src, &opts)?;
    if let Some(want) = &opts.collection {
        cols.retain(|x| str_of(x, "name").to_lowercase() == want.to_lowercase());
    }
    if cols.is_empty() {
        return Err("Tidak ada koleksi untuk dijalankan.".into());
    }
    let mut summaries = vec![];
    let mut all_ok = true;
    for col in cols.iter_mut() {
        let s = run_collection(col, &opts, c)?;
        if !print_summary(&s, c) {
            all_ok = false;
        }
        summaries.push(s);
    }
    write_reports(&summaries, &opts, c)?;
    println!();
    Ok(if all_ok { 0 } else { 1 })
}

fn main() {
    #[cfg(windows)]
    {
        // UTF-8 output for ✓ ✗ → on older Windows consoles.
        extern "system" {
            fn SetConsoleOutputCP(id: u32) -> i32;
        }
        unsafe {
            SetConsoleOutputCP(65001);
        }
    }
    let c = C { on: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() };
    let code = match real_main(&c) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{}", c.r(&format!("Error: {e}")));
            2
        }
    };
    std::process::exit(code);
}
