//! Script sandbox: runs public/sandbox-worker.js (the exact code the app uses for pre-request,
//! post-response, tests, assertions and schema checks) inside an embedded QuickJS engine.
//! Scripts get no file, process or network access; `pm.sendRequest` is answered by the host through
//! the same transport as the run's requests. A run that exceeds the time limit is interrupted.

use rquickjs::{Context, Function, Runtime};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const WORKER: &str = include_str!("../../public/sandbox-worker.js");

/// Browser globals the worker expects (a Worker scope has them; QuickJS does not).
const PRELUDE: &str = r#"
globalThis.self = globalThis;
self.postMessage = (m) => __host_post(JSON.stringify(m));
(() => {
  const timers = []; let seq = 0;
  globalThis.setTimeout = (fn, ms, ...a) => { const id = ++seq; timers.push({ id, at: Date.now() + (Number(ms) || 0), fn, a }); return id; };
  globalThis.clearTimeout = (id) => { const i = timers.findIndex((t) => t.id === id); if (i >= 0) timers.splice(i, 1); };
  globalThis.setInterval = (fn, ms, ...a) => setTimeout(fn, ms, ...a);
  globalThis.clearInterval = clearTimeout;
  globalThis.queueMicrotask = (fn) => { Promise.resolve().then(fn); };
  globalThis.__nextTimer = () => (timers.length ? Math.max(0, Math.min(...timers.map((t) => t.at)) - Date.now()) : -1);
  globalThis.__fireTimers = () => {
    const now = Date.now();
    for (const t of timers.filter((x) => x.at <= now)) { timers.splice(timers.indexOf(t), 1); try { t.fn(...t.a); } catch (e) {} }
  };
  globalThis.structuredClone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
  globalThis.TextEncoder = class TextEncoder {
    encode(s) {
      s = String(s ?? ''); const out = [];
      for (let i = 0; i < s.length; i++) {
        let c = s.codePointAt(i); if (c > 0xffff) i++;
        if (c < 0x80) out.push(c);
        else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
        else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
        else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
      }
      return new Uint8Array(out);
    }
  };
  globalThis.TextDecoder = class TextDecoder {
    decode(b) {
      if (!b) return ''; b = b instanceof Uint8Array ? b : new Uint8Array(b.buffer || b); let s = '';
      for (let i = 0; i < b.length;) {
        const c = b[i++];
        let cp;
        if (c < 0x80) cp = c;
        else if (c < 0xe0) cp = ((c & 31) << 6) | (b[i++] & 63);
        else if (c < 0xf0) cp = ((c & 15) << 12) | ((b[i++] & 63) << 6) | (b[i++] & 63);
        else cp = ((c & 7) << 18) | ((b[i++] & 63) << 12) | ((b[i++] & 63) << 6) | (b[i++] & 63);
        s += String.fromCodePoint(cp);
      }
      return s;
    }
  };
  const A = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  globalThis.btoa = (s) => {
    s = String(s); let o = '';
    for (let i = 0; i < s.length; i += 3) {
      const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2);
      if (a > 255 || b > 255 || c > 255) throw new Error('btoa: karakter di luar Latin1');
      const n = (a << 16) | ((b || 0) << 8) | (c || 0);
      o += A[n >> 18] + A[(n >> 12) & 63] + (i + 1 < s.length ? A[(n >> 6) & 63] : '=') + (i + 2 < s.length ? A[n & 63] : '=');
    }
    return o;
  };
  globalThis.atob = (s) => {
    s = String(s).replace(/[\s=]+/g, ''); let o = '';
    for (let i = 0; i < s.length; i += 4) {
      const n = (A.indexOf(s[i]) << 18) | (A.indexOf(s[i + 1]) << 12) | ((A.indexOf(s[i + 2]) & 63) << 6) | (A.indexOf(s[i + 3]) & 63);
      o += String.fromCharCode(n >> 16);
      if (i + 2 < s.length) o += String.fromCharCode((n >> 8) & 255);
      if (i + 3 < s.length) o += String.fromCharCode(n & 255);
    }
    return o;
  };
  globalThis.URL = class URL {
    constructor(u, base) {
      u = String(u);
      if (base !== undefined && !/^[a-z][a-z0-9+.-]*:/i.test(u)) { const b = new URL(base); u = u.startsWith('/') ? b.origin + u : b.origin + b.pathname.replace(/[^/]*$/, '') + u; }
      const m = /^([a-z][a-z0-9+.-]*:)\/\/(?:([^@/?#]*)@)?([^/?#:]*|\[[^\]]*\])(?::(\d+))?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(u);
      if (!m) throw new TypeError('Invalid URL: ' + u);
      this.protocol = m[1].toLowerCase(); this.hostname = m[3].toLowerCase(); this.port = m[4] || '';
      this.pathname = m[5] || '/'; this.search = m[6] && m[6] !== '?' ? m[6] : ''; this.hash = m[7] && m[7] !== '#' ? m[7] : '';
      this.host = this.hostname + (this.port ? ':' + this.port : ''); this.origin = this.protocol + '//' + this.host;
      this.href = this.origin + this.pathname + this.search + this.hash;
    }
    toString() { return this.href; }
  };
})();
"#;

pub struct Sandbox {
    pub timeout_ms: i64,
}

fn now_ms() -> i64 {
    crate::util::now_ms()
}

impl Sandbox {
    pub fn new(timeout_ms: i64) -> Self {
        Sandbox { timeout_ms }
    }

    /// Runs one job (same message the app posts to its Worker) and returns the worker's result.
    /// `send` answers pm.sendRequest with a wire request; it should not fail (errors as `{ error }`).
    pub fn run(&self, job: &Value, send: &dyn Fn(&Value) -> Value) -> Value {
        let mut job = job.clone();
        if let Some(o) = job.as_object_mut() {
            o.insert("id".into(), json!(1));
        }
        match self.run_inner(&job, send) {
            Ok(v) => v,
            Err(e) => json!({ "id": 1, "error": e, "logs": [], "tests": [] }),
        }
    }

    fn run_inner(&self, job: &Value, send: &dyn Fn(&Value) -> Value) -> Result<Value, String> {
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(512 * 1024 * 1024);
        rt.set_max_stack_size(4 * 1024 * 1024);
        let deadline = Arc::new(AtomicI64::new(now_ms() + self.timeout_ms));
        let interrupted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            let d = deadline.clone();
            let flag = interrupted.clone();
            rt.set_interrupt_handler(Some(Box::new(move || {
                let over = now_ms() > d.load(Ordering::Relaxed);
                if over {
                    flag.store(true, Ordering::Relaxed);
                }
                over
            })));
        }
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        let outbox: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
        let timeout_msg = format!("Script dihentikan: melebihi batas waktu {} detik.", self.timeout_ms / 1000);

        // Evaluates JS; turns an exception into a message.
        let eval = |code: &str| -> Result<(), String> {
            ctx.with(|c| {
                c.eval::<(), _>(code).map_err(|e| {
                    let ex = c.catch();
                    let msg = ex
                        .as_exception()
                        .and_then(|x| x.message())
                        .or_else(|| ex.as_string().and_then(|s| s.to_string().ok()))
                        .unwrap_or_else(|| e.to_string());
                    if interrupted.load(Ordering::Relaxed) { timeout_msg.clone() } else { msg }
                })
            })
        };
        ctx.with(|c| -> rquickjs::Result<()> {
            let ob = outbox.clone();
            c.globals().set("__host_post", Function::new(c.clone(), move |s: String| ob.borrow_mut().push(s))?)?;
            c.globals().set("__job", serde_json::to_string(job).unwrap_or_default())?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        eval(PRELUDE)?;
        eval(WORKER).map_err(|e| format!("Sandbox error: {e}"))?;
        eval("self.onmessage({ data: JSON.parse(globalThis.__job) });")?;

        loop {
            // Run queued promise jobs (async scripts, awaits).
            loop {
                match rt.execute_pending_job() {
                    Ok(true) => continue,
                    Ok(false) => break,
                    Err(_) => {
                        if now_ms() > deadline.load(Ordering::Relaxed) {
                            return Err(timeout_msg);
                        }
                        continue;
                    }
                }
            }
            if now_ms() > deadline.load(Ordering::Relaxed) {
                return Err(timeout_msg);
            }
            let msgs: Vec<String> = outbox.borrow_mut().drain(..).collect();
            let mut progressed = false;
            for m in msgs {
                let v: Value = serde_json::from_str(&m).map_err(|e| e.to_string())?;
                if v.get("t").and_then(Value::as_str) == Some("send") {
                    let res = send(v.get("req").unwrap_or(&Value::Null));
                    // Waiting for the network doesn't count against the script's time limit.
                    deadline.store(now_ms() + self.timeout_ms, Ordering::Relaxed);
                    let reply = json!({ "t": "sendResult", "sid": v.get("sid").cloned().unwrap_or(Value::Null), "res": res });
                    ctx.with(|c| c.globals().set("__msg", serde_json::to_string(&reply).unwrap_or_default())).map_err(|e| e.to_string())?;
                    eval("self.onmessage({ data: JSON.parse(globalThis.__msg) });")?;
                    progressed = true;
                } else if v.get("id").is_some() {
                    // A script stopped by the time limit surfaces as a caught "interrupted" error.
                    if interrupted.load(Ordering::Relaxed) {
                        return Err(timeout_msg);
                    }
                    return Ok(v);
                }
            }
            if progressed {
                continue;
            }
            let next: i64 = ctx.with(|c| c.eval::<f64, _>("__nextTimer()")).map_err(|e| e.to_string())? as i64;
            if next < 0 {
                return Err("Script berhenti sebelum selesai (menunggu sesuatu yang tidak pernah datang).".into());
            }
            let left = deadline.load(Ordering::Relaxed) - now_ms();
            if next > left {
                std::thread::sleep(Duration::from_millis(left.max(0) as u64));
                return Err(timeout_msg);
            }
            std::thread::sleep(Duration::from_millis(next as u64));
            eval("__fireTimers();")?;
        }
    }
}
