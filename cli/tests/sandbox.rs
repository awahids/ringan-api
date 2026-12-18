//! Script sandbox (QuickJS) and HTTP transport checks.
use ringan::sandbox::Sandbox;
use serde_json::{json, Value};

fn vars() -> Value {
    json!({ "env": { "APP_KEY": "k1", "APP_SECRET": "s3cr3t" }, "envName": "dev", "collection": {}, "request": {}, "runtime": {} })
}
fn no_send(_: &Value) -> Value {
    json!({ "error": "tidak dipakai" })
}

#[test]
fn pre_script_sets_vars_and_hmac_matches() {
    let code = r#"
      const key = pm.environment.get("APP_KEY"), secret = pm.environment.get("APP_SECRET");
      const sig = CryptoJS.enc.Base64.stringify(CryptoJS.HmacSHA256("appKey" + key + "timestamp1700000000000", secret));
      pm.variables.set("SIG", sig);
      pm.environment.set("TS", "1700000000000");
      console.log("halo", { a: 1 });
    "#;
    let job = json!({ "phase": "pre", "reqName": "R", "scripts": [{ "label": "Pre-request script", "code": code }], "req": { "method": "GET", "url": "http://x", "headers": {} }, "vars": vars() });
    let r = Sandbox::new(5000).run(&job, &no_send);
    assert!(r["error"].is_null(), "{r}");
    // HMAC-SHA256("appKeyk1timestamp1700000000000", "s3cr3t") in Base64, computed with Node's crypto.
    assert_eq!(r["vars"]["runtime"]["SIG"], json!("TUQowFSWQyHSjW5O5w4CFlUCBMrwBGKAhaFMAGvWawg="));
    assert_eq!(r["vars"]["envSet"]["TS"], json!("1700000000000"));
    assert_eq!(r["logs"][0]["msg"], json!("halo {\n  \"a\": 1\n}"));
}

#[test]
fn post_tests_asserts_and_send_request() {
    let code = r#"
      pm.test("status 200", () => pm.response.to.have.status(200));
      const r = await pm.sendRequest({ url: "http://host/token", method: "POST", body: { mode: "raw", raw: "{}" } });
      pm.test("token", () => pm.expect(r.json().token).to.eql("abc"));
      await new Promise((res) => setTimeout(res, 30));
      tests["legacy"] = responseCode.code === 200;
    "#;
    let job = json!({
        "phase": "post", "reqName": "R",
        "scripts": [{ "label": "Post-response script", "code": code }], "tests": [],
        "asserts": [{ "key": "res.body.items.length", "value": "eq 2" }, { "key": "res.status", "value": "eq 201" }],
        "req": { "method": "GET", "url": "http://x", "headers": {} },
        "res": { "status": 200, "statusText": "OK", "headers": { "content-type": "application/json" }, "body": { "items": [1, 2] }, "responseTime": 5, "size": 10, "url": "http://x" },
        "vars": vars(),
    });
    let sent = std::cell::RefCell::new(vec![]);
    let send = |req: &Value| {
        sent.borrow_mut().push(req.clone());
        json!({ "status": 200, "statusText": "OK", "headers": {}, "bodyText": "{\"token\":\"abc\"}", "timeMs": 1, "size": 15, "url": "http://host/token" })
    };
    let r = Sandbox::new(5000).run(&job, &send);
    assert!(r["error"].is_null(), "{r}");
    let names: Vec<(String, bool)> = r["tests"].as_array().unwrap().iter().map(|t| (t["name"].as_str().unwrap().to_string(), t["passed"].as_bool().unwrap())).collect();
    assert!(names.contains(&("status 200".into(), true)), "{names:?}");
    assert!(names.contains(&("token".into(), true)), "{names:?}");
    assert!(names.contains(&("legacy".into(), true)), "{names:?}");
    assert!(names.iter().any(|(n, p)| n.contains("res.status") && !p), "{names:?}");
    assert!(names.iter().any(|(n, p)| n.contains("length") && *p), "{names:?}");
    assert_eq!(sent.borrow()[0]["method"], json!("POST"));
}

#[test]
fn endless_script_is_stopped() {
    let job = json!({ "phase": "pre", "reqName": "R", "scripts": [{ "label": "Pre-request script", "code": "while (true) {}" }], "req": { "method": "GET", "url": "http://x", "headers": {} }, "vars": vars() });
    let t = std::time::Instant::now();
    let r = Sandbox::new(1000).run(&job, &no_send);
    assert!(t.elapsed().as_secs() < 5);
    assert!(r["error"].as_str().unwrap_or("").contains("batas waktu"), "{r}");
}

#[test]
fn script_error_has_label_and_hint() {
    let job = json!({ "phase": "pre", "reqName": "R", "scripts": [{ "label": "Pre-request script", "code": "pm.environment.get('NOPE').trim()" }], "req": { "method": "GET", "url": "http://x", "headers": {} }, "vars": vars() });
    let r = Sandbox::new(5000).run(&job, &no_send);
    let e = r["error"].as_str().unwrap_or("");
    assert!(e.starts_with("Pre-request script:"), "{e}");
    assert!(e.contains("Petunjuk"), "{e}");
}

#[test]
fn transport_errors_are_friendly() {
    // Nothing listens on port 1.
    let r = ringan::http::send(&json!({ "method": "GET", "url": "http://127.0.0.1:1/", "headers": [], "body": { "type": "none" }, "timeoutMs": 3000 }));
    assert!(r["error"].as_str().unwrap_or("").starts_with("Koneksi ditolak oleh 127.0.0.1:1"), "{r}");
    let r = ringan::http::send(&json!({ "method": "GET", "url": "ftp://x/", "headers": [] }));
    assert_eq!(r["error"], json!("Hanya URL http:// dan https:// yang didukung"));
}
