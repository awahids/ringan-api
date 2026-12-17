// Runs collection scripts (pre-request, post-response, tests, assertions) in a dedicated Worker.
// The server delivers this file with a CSP of connect-src 'none', so scripts have no direct network access,
// no DOM, and no access to the app's storage or session token. pm.sendRequest asks the host (the app or
// the CLI) to send the request through the same transport as normal requests, via postMessage.
'use strict';
class AssertionError extends Error { constructor(m) { super(m); this.name = 'AssertionError'; } }

const typeOf = (v) => (v === null ? 'null' : Array.isArray(v) ? 'array' : typeof v);
const show = (v) => {
  if (typeof v === 'string') return JSON.stringify(v.length > 200 ? v.slice(0, 200) + '…' : v);
  try { const s = JSON.stringify(v); return s === undefined ? String(v) : s.length > 200 ? s.slice(0, 200) + '…' : s; } catch { return String(v); }
};
function deepEq(a, b) {
  if (a === b) return true;
  if (typeof a !== typeof b || a === null || b === null || typeof a !== 'object') return Number.isNaN(a) && Number.isNaN(b);
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const ka = Object.keys(a), kb = Object.keys(b);
  return ka.length === kb.length && ka.every((k) => deepEq(a[k], b[k]));
}
const isEmpty = (v) => v == null || (typeof v === 'string' || Array.isArray(v) ? v.length === 0 : typeof v === 'object' ? Object.keys(v).length === 0 : false);

// ---- minimal chai-style expect
function Assertion(actual, msg) { this._a = actual; this._neg = false; this._deep = false; this._msg = msg; }
const P = Assertion.prototype;
['to', 'be', 'been', 'is', 'that', 'which', 'and', 'has', 'have', 'with', 'at', 'of', 'same', 'but', 'does', 'still', 'also'].forEach((w) =>
  Object.defineProperty(P, w, { get() { return this; } }));
Object.defineProperty(P, 'not', { get() { this._neg = !this._neg; return this; } });
Object.defineProperty(P, 'deep', { get() { this._deep = true; return this; } });
P._assert = function (cond, pos, neg) {
  const ok = this._neg ? !cond : !!cond;
  if (!ok) throw new AssertionError((this._msg ? this._msg + ': ' : '') + (this._neg ? neg || pos.replace(' to ', ' to not ') : pos));
  return this;
};
P.equal = P.equals = P.eq = function (v) {
  return this._assert(this._deep ? deepEq(this._a, v) : this._a === v, `expected ${show(this._a)} to equal ${show(v)}`, `expected ${show(this._a)} to not equal ${show(v)}`);
};
P.eql = function (v) { return this._assert(deepEq(this._a, v), `expected ${show(this._a)} to deeply equal ${show(v)}`, `expected ${show(this._a)} to not deeply equal ${show(v)}`); };
P.a = P.an = function (type) { return this._assert(typeOf(this._a) === String(type).toLowerCase(), `expected ${show(this._a)} to be a ${type}`, `expected ${show(this._a)} not to be a ${type}`); };
P.include = P.includes = P.contain = P.contains = function (v) {
  const a = this._a;
  let c = false;
  if (typeof a === 'string') c = a.includes(v);
  else if (Array.isArray(a)) c = a.some((x) => deepEq(x, v));
  else if (a && typeof a === 'object' && v && typeof v === 'object') c = Object.keys(v).every((k) => deepEq(a[k], v[k]));
  return this._assert(c, `expected ${show(a)} to include ${show(v)}`, `expected ${show(a)} to not include ${show(v)}`);
};
P.property = function (name, val) {
  const a = this._a;
  const has = a != null && name in Object(a);
  if (arguments.length > 1) return this._assert(has && deepEq(a[name], val), `expected ${show(a)} to have property '${name}' of ${show(val)}`, `expected ${show(a)} to not have property '${name}' of ${show(val)}`);
  this._assert(has, `expected ${show(a)} to have property '${name}'`, `expected ${show(a)} to not have property '${name}'`);
  if (!this._neg) this._a = a[name];
  return this;
};
P.lengthOf = P.length = function (n) {
  const l = this._a == null ? undefined : this._a.length ?? this._a.size;
  return this._assert(l === n, `expected length ${l} to equal ${n}`, `expected length to not equal ${n}`);
};
P.above = P.gt = P.greaterThan = function (n) { return this._assert(this._a > n, `expected ${show(this._a)} to be above ${n}`); };
P.least = P.gte = function (n) { return this._assert(this._a >= n, `expected ${show(this._a)} to be at least ${n}`); };
P.below = P.lt = P.lessThan = function (n) { return this._assert(this._a < n, `expected ${show(this._a)} to be below ${n}`); };
P.most = P.lte = function (n) { return this._assert(this._a <= n, `expected ${show(this._a)} to be at most ${n}`); };
P.within = function (lo, hi) { return this._assert(this._a >= lo && this._a <= hi, `expected ${show(this._a)} to be within ${lo}..${hi}`); };
P.oneOf = function (list) { return this._assert(list.some((x) => deepEq(x, this._a)), `expected ${show(this._a)} to be one of ${show(list)}`); };
P.match = P.matches = function (re) { return this._assert(new RegExp(re).test(String(this._a)), `expected ${show(this._a)} to match ${re}`); };
P.string = function (s) { return this._assert(String(this._a).includes(s), `expected ${show(this._a)} to contain ${show(s)}`); };
P.keys = P.key = function (...ks) {
  ks = ks.flat();
  const a = this._a && typeof this._a === 'object' ? Object.keys(this._a) : [];
  return this._assert(ks.every((k) => a.includes(k)), `expected ${show(this._a)} to have keys ${show(ks)}`);
};
P.instanceOf = P.instanceof = function (C) { return this._assert(this._a instanceof C, `expected ${show(this._a)} to be an instance of ${C && C.name}`); };
P.satisfy = P.satisfies = function (fn) { return this._assert(fn(this._a), `expected ${show(this._a)} to satisfy ${fn}`); };
P.status = function (n) { const s = this._a && this._a.status; return this._assert(s === n, `expected status ${s} to equal ${n}`); };
const getterAssert = (name, fn, pos) => Object.defineProperty(P, name, { get() { return this._assert(fn(this._a), `expected ${show(this._a)} ${pos}`); } });
getterAssert('ok', (a) => !!a, 'to be truthy');
getterAssert('true', (a) => a === true, 'to be true');
getterAssert('false', (a) => a === false, 'to be false');
getterAssert('null', (a) => a === null, 'to be null');
getterAssert('undefined', (a) => a === undefined, 'to be undefined');
getterAssert('exist', (a) => a != null, 'to exist');
getterAssert('empty', isEmpty, 'to be empty');
getterAssert('NaN', (a) => Number.isNaN(a), 'to be NaN');
const expect = (v, msg) => new Assertion(v, msg);
expect.fail = (m) => { throw new AssertionError(m || 'expect.fail()'); };

function getPath(obj, path) {
  if (path == null || path === '') return obj;
  const parts = [];
  String(path).replace(/\[(\d+|"[^"]*"|'[^']*')\]|[^.[\]]+/g, (m, br) => { parts.push(br != null ? (/^\d+$/.test(br) ? Number(br) : br.slice(1, -1)) : m); return m; });
  let cur = obj;
  for (const p of parts) { if (cur == null) return undefined; cur = cur[p]; }
  return cur;
}

// ---- Bruno-style declarative assertions: "res.status: eq 200"
const OPS = new Set(['eq', 'neq', 'gt', 'gte', 'lt', 'lte', 'in', 'notIn', 'contains', 'notContains', 'length', 'matches', 'notMatches', 'startsWith', 'endsWith', 'between', 'isEmpty', 'isNotEmpty', 'isNull', 'isUndefined', 'isDefined', 'isTruthy', 'isFalsy', 'isJson', 'isNumber', 'isString', 'isBoolean', 'isArray']);
function parseRhs(s) {
  s = String(s ?? '').trim();
  if (s === '') return '';
  if ((s[0] === '"' && s.endsWith('"')) || (s[0] === "'" && s.endsWith("'"))) return s.slice(1, -1);
  if (s === 'true') return true;
  if (s === 'false') return false;
  if (s === 'null') return null;
  if (s === 'undefined') return undefined;
  if (/^-?\d+(\.\d+)?([eE][+-]?\d+)?$/.test(s)) return Number(s);
  if (/^[[{]/.test(s)) { try { return JSON.parse(s); } catch {} }
  return s;
}
const listRhs = (s) => { const v = parseRhs(s); return Array.isArray(v) ? v : String(s).split(',').map((x) => parseRhs(x)); };
function looseEq(a, b) {
  if (a === b) return true;
  if (typeof a === 'number' || typeof b === 'number') return a !== '' && b !== '' && a !== null && b !== null && Number(a) === Number(b);
  if (a && b && typeof a === 'object' && typeof b === 'object') return deepEq(a, b);
  if (typeof a === 'boolean' || typeof b === 'boolean') return String(a) === String(b);
  return a != null && b != null && String(a) === String(b);
}

// ---- response validation against OpenAPI / JSON Schema
function resolveRef(root, s, seen = 0) {
  while (s && typeof s.$ref === 'string' && seen < 30) {
    const ref = s.$ref;
    let target;
    if (ref.startsWith('#/components/schemas/')) target = (root.components && root.components.schemas || {})[decodeURIComponent(ref.slice(21)).replace(/~1/g, '/').replace(/~0/g, '~')];
    else if (ref.startsWith('#/definitions/')) target = (root.definitions || {})[decodeURIComponent(ref.slice(14)).replace(/~1/g, '/').replace(/~0/g, '~')];
    if (!target) throw new Error(`$ref tidak ditemukan: ${ref}`);
    s = target;
    seen++;
  }
  return s;
}
const typeMatches = (t, v) => {
  switch (t) {
    case 'integer': return Number.isInteger(v);
    case 'number': return typeof v === 'number' && Number.isFinite(v);
    case 'string': return typeof v === 'string';
    case 'boolean': return typeof v === 'boolean';
    case 'array': return Array.isArray(v);
    case 'object': return v !== null && typeof v === 'object' && !Array.isArray(v);
    case 'null': return v === null;
    default: return true;
  }
};
const FORMATS = {
  'date-time': (v) => !Number.isNaN(Date.parse(v)) && /\d{4}-\d{2}-\d{2}T/.test(v),
  date: (v) => /^\d{4}-\d{2}-\d{2}$/.test(v),
  email: (v) => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v),
  uuid: (v) => /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(v),
  uri: (v) => /^[a-z][a-z0-9+.-]*:/i.test(v),
};
function validateSchema(root, schema, value, at, errs, depth) {
  if (errs.length >= 25 || depth > 60) return;
  schema = resolveRef(root, schema);
  if (!schema || schema === true || typeof schema !== 'object') return;
  const types = schema.type === undefined ? [] : [].concat(schema.type);
  if (value === null && (schema.nullable || types.includes('null'))) return;
  if (schema.allOf) for (const s of schema.allOf) validateSchema(root, s, value, at, errs, depth + 1);
  const alts = schema.oneOf || schema.anyOf;
  if (alts) {
    const ok = alts.some((s) => { const e = []; validateSchema(root, s, value, at, e, depth + 1); return !e.length; });
    if (!ok) errs.push(`${at}: tidak cocok dengan pilihan ${schema.oneOf ? 'oneOf' : 'anyOf'} mana pun`);
  }
  if (schema.enum && !schema.enum.some((x) => deepEq(x, value))) errs.push(`${at}: harus salah satu dari ${show(schema.enum)}, dapat ${show(value)}`);
  if (schema.const !== undefined && !deepEq(schema.const, value)) errs.push(`${at}: harus ${show(schema.const)}`);
  if (types.length && !types.some((t) => typeMatches(t, value))) {
    errs.push(`${at}: harus bertipe ${types.join('|')}, dapat ${typeOf(value)}${value === null ? '' : ' ' + show(value)}`);
    return;
  }
  const isObj = value !== null && typeof value === 'object' && !Array.isArray(value);
  if (isObj && (schema.properties || schema.required || schema.additionalProperties !== undefined)) {
    for (const k of schema.required || []) if (!(k in value)) errs.push(`${at}: field wajib "${k}" tidak ada`);
    const props = schema.properties || {};
    for (const [k, v] of Object.entries(value)) {
      const p = `${at}.${k}`;
      if (props[k]) validateSchema(root, props[k], v, p, errs, depth + 1);
      else if (schema.additionalProperties === false) errs.push(`${p}: field tidak dikenal (additionalProperties: false)`);
      else if (schema.additionalProperties && typeof schema.additionalProperties === 'object') validateSchema(root, schema.additionalProperties, v, p, errs, depth + 1);
    }
  }
  if (Array.isArray(value)) {
    if (schema.minItems != null && value.length < schema.minItems) errs.push(`${at}: minimal ${schema.minItems} item, dapat ${value.length}`);
    if (schema.maxItems != null && value.length > schema.maxItems) errs.push(`${at}: maksimal ${schema.maxItems} item, dapat ${value.length}`);
    if (schema.items) value.slice(0, 1000).forEach((v, i) => validateSchema(root, schema.items, v, `${at}[${i}]`, errs, depth + 1));
  }
  if (typeof value === 'string') {
    if (schema.minLength != null && value.length < schema.minLength) errs.push(`${at}: panjang minimal ${schema.minLength}`);
    if (schema.maxLength != null && value.length > schema.maxLength) errs.push(`${at}: panjang maksimal ${schema.maxLength}`);
    if (schema.pattern) { try { if (!new RegExp(schema.pattern).test(value)) errs.push(`${at}: tidak cocok dengan pola ${schema.pattern}`); } catch {} }
    if (schema.format && FORMATS[schema.format] && !FORMATS[schema.format](value)) errs.push(`${at}: format ${schema.format} tidak valid (${show(value)})`);
  }
  if (typeof value === 'number') {
    if (schema.minimum != null && (schema.exclusiveMinimum === true ? value <= schema.minimum : value < schema.minimum)) errs.push(`${at}: minimal ${schema.minimum}`);
    if (schema.maximum != null && (schema.exclusiveMaximum === true ? value >= schema.maximum : value > schema.maximum)) errs.push(`${at}: maksimal ${schema.maximum}`);
    if (typeof schema.exclusiveMinimum === 'number' && value <= schema.exclusiveMinimum) errs.push(`${at}: harus > ${schema.exclusiveMinimum}`);
    if (typeof schema.exclusiveMaximum === 'number' && value >= schema.exclusiveMaximum) errs.push(`${at}: harus < ${schema.exclusiveMaximum}`);
  }
}
function evalSchema(job, RS) {
  const map = job.schemas || {};
  const code = String(RS.status);
  const key = map[code] ? code : map[code[0] + 'XX'] ? code[0] + 'XX' : map[code[0] + 'xx'] ? code[0] + 'xx' : map.default ? 'default' : null;
  const entry = { name: `Response sesuai schema (status ${code})`, passed: false, kind: 'schema' };
  if (!key) { entry.error = `Status ${code} tidak didefinisikan di spec (tersedia: ${Object.keys(map).join(', ')})`; return entry; }
  entry.name = `Response sesuai schema (${key === code ? code : key + ' untuk ' + code})`;
  try {
    const errs = [];
    validateSchema({ components: job.components || {}, definitions: job.definitions || {} }, map[key], RS.body, '$', errs, 0);
    if (errs.length) entry.error = errs.slice(0, 10).join('\n') + (errs.length > 10 ? `\n… dan ${errs.length - 10} lagi` : '');
    else entry.passed = true;
  } catch (err) { entry.error = (err && err.message) || String(err); }
  return entry;
}

// ---- minimal CryptoJS (the subset Postman scripts use most: hashes, HMAC, encoders)
const CryptoJS = (() => {
  const utf8 = (x) => new TextEncoder().encode(String(x));
  const wa = (bytes) => ({
    bytes, sigBytes: bytes.length,
    toString(enc) { return (enc || Hex).stringify(this); },
    concat(o) { const b = new Uint8Array(this.bytes.length + o.bytes.length); b.set(this.bytes); b.set(o.bytes, this.bytes.length); this.bytes = b; this.sigBytes = b.length; return this; },
    clone() { return wa(this.bytes.slice()); },
  });
  const toBytes = (m) => (m && m.bytes instanceof Uint8Array ? m.bytes : utf8(m ?? ''));
  const Hex = {
    stringify: (w) => Array.from(w.bytes, (b) => b.toString(16).padStart(2, '0')).join(''),
    parse: (x) => { x = String(x); const b = new Uint8Array(x.length >> 1); for (let i = 0; i < b.length; i++) b[i] = parseInt(x.substr(i * 2, 2), 16); return wa(b); },
  };
  const Latin1 = {
    stringify: (w) => { let o = ''; for (const b of w.bytes) o += String.fromCharCode(b); return o; },
    parse: (x) => { x = String(x); const b = new Uint8Array(x.length); for (let i = 0; i < x.length; i++) b[i] = x.charCodeAt(i) & 255; return wa(b); },
  };
  const Base64 = { stringify: (w) => btoa(Latin1.stringify(w)), parse: (x) => Latin1.parse(atob(String(x))) };
  const Utf8 = { stringify: (w) => new TextDecoder().decode(w.bytes), parse: (x) => wa(utf8(x)) };
  const rotl = (x, n) => (x << n) | (x >>> (32 - n));
  const pad = (bytes, little) => {
    const len = bytes.length;
    const total = ((len + 9 + 63) >> 6) << 6;
    const p = new Uint8Array(total);
    p.set(bytes);
    p[len] = 0x80;
    const dv = new DataView(p.buffer);
    const bits = len * 8;
    const hi = Math.floor(bits / 4294967296), lo = bits >>> 0;
    if (little) { dv.setUint32(total - 8, lo, true); dv.setUint32(total - 4, hi, true); } else { dv.setUint32(total - 8, hi); dv.setUint32(total - 4, lo); }
    return dv;
  };
  const words = (arr, little) => { const out = new Uint8Array(arr.length * 4); const dv = new DataView(out.buffer); arr.forEach((v, i) => dv.setUint32(i * 4, v >>> 0, little)); return out; };
  const primes = [];
  for (let n = 2; primes.length < 64; n++) if (primes.every((q) => n % q)) primes.push(n);
  const frac = (x) => ((x - Math.floor(x)) * 4294967296) >>> 0;
  const K256 = primes.map((q) => frac(Math.cbrt(q)));
  const H256 = primes.slice(0, 8).map((q) => frac(Math.sqrt(q)));
  function sha256(bytes) {
    const dv = pad(bytes, false);
    const H = H256.slice();
    const w = new Int32Array(64);
    for (let o = 0; o < dv.byteLength; o += 64) {
      for (let i = 0; i < 16; i++) w[i] = dv.getInt32(o + i * 4);
      for (let i = 16; i < 64; i++) {
        const a = w[i - 15], b = w[i - 2];
        const s0 = ((a >>> 7) | (a << 25)) ^ ((a >>> 18) | (a << 14)) ^ (a >>> 3);
        const s1 = ((b >>> 17) | (b << 15)) ^ ((b >>> 19) | (b << 13)) ^ (b >>> 10);
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
      }
      let [a, b, c, d, e, f, g, h] = H;
      for (let i = 0; i < 64; i++) {
        const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
        const t1 = (h + S1 + ((e & f) ^ (~e & g)) + K256[i] + w[i]) | 0;
        const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
        const t2 = (S0 + ((a & b) ^ (a & c) ^ (b & c))) | 0;
        h = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
      }
      [a, b, c, d, e, f, g, h].forEach((v, i) => { H[i] = (H[i] + v) | 0; });
    }
    return words(H, false);
  }
  function sha1(bytes) {
    const dv = pad(bytes, false);
    const H = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    const w = new Int32Array(80);
    for (let o = 0; o < dv.byteLength; o += 64) {
      for (let i = 0; i < 16; i++) w[i] = dv.getInt32(o + i * 4);
      for (let i = 16; i < 80; i++) w[i] = rotl(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
      let [a, b, c, d, e] = H;
      for (let i = 0; i < 80; i++) {
        const f = i < 20 ? (b & c) | (~b & d) : i < 40 ? b ^ c ^ d : i < 60 ? (b & c) | (b & d) | (c & d) : b ^ c ^ d;
        const k = i < 20 ? 0x5a827999 : i < 40 ? 0x6ed9eba1 : i < 60 ? 0x8f1bbcdc : 0xca62c1d6;
        const t = (rotl(a, 5) + f + e + k + w[i]) | 0;
        e = d; d = c; c = rotl(b, 30); b = a; a = t;
      }
      [a, b, c, d, e].forEach((v, i) => { H[i] = (H[i] + v) | 0; });
    }
    return words(H, false);
  }
  const MS = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
  const MK = Array.from({ length: 64 }, (_, i) => Math.floor(Math.abs(Math.sin(i + 1)) * 4294967296) >>> 0);
  function md5(bytes) {
    const dv = pad(bytes, true);
    const H = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
    const M = new Int32Array(16);
    for (let o = 0; o < dv.byteLength; o += 64) {
      for (let i = 0; i < 16; i++) M[i] = dv.getInt32(o + i * 4, true);
      let [A, B, C, D] = H;
      for (let i = 0; i < 64; i++) {
        let F, g;
        if (i < 16) { F = (B & C) | (~B & D); g = i; } else if (i < 32) { F = (D & B) | (~D & C); g = (5 * i + 1) % 16; } else if (i < 48) { F = B ^ C ^ D; g = (3 * i + 5) % 16; } else { F = C ^ (B | ~D); g = (7 * i) % 16; }
        F = (F + A + MK[i] + M[g]) | 0;
        A = D; D = C; C = B;
        B = (B + rotl(F, MS[(i >> 4) * 4 + (i % 4)])) | 0;
      }
      [A, B, C, D].forEach((v, i) => { H[i] = (H[i] + v) | 0; });
    }
    return words(H, true);
  }
  const hmac = (hash, msg, key) => {
    let k = toBytes(key);
    if (k.length > 64) k = hash(k);
    const kb = new Uint8Array(64);
    kb.set(k);
    const m = toBytes(msg);
    const inner = new Uint8Array(64 + m.length);
    const outer = new Uint8Array(64 + 32 + 32);
    for (let i = 0; i < 64; i++) { inner[i] = kb[i] ^ 0x36; outer[i] = kb[i] ^ 0x5c; }
    inner.set(m, 64);
    const ih = hash(inner);
    const o = new Uint8Array(64 + ih.length);
    o.set(outer.subarray(0, 64));
    o.set(ih, 64);
    return wa(hash(o));
  };
  return {
    SHA256: (m) => wa(sha256(toBytes(m))), SHA1: (m) => wa(sha1(toBytes(m))), MD5: (m) => wa(md5(toBytes(m))),
    HmacSHA256: (m, k) => hmac(sha256, m, k), HmacSHA1: (m, k) => hmac(sha1, m, k), HmacMD5: (m, k) => hmac(md5, m, k),
    enc: { Hex, Base64, Utf8, Latin1 },
    lib: { WordArray: { create: (arr) => wa(arr instanceof Uint8Array ? arr : new Uint8Array(arr || [])) } },
  };
})();

// ---- pm.sendRequest bridge: the host sends the request and posts the response back
const hostWait = new Map();
let hostSeq = 0;
function hostSend(jobId, req) {
  const sid = ++hostSeq;
  return new Promise((resolve) => { hostWait.set(sid, resolve); self.postMessage({ id: jobId, t: 'send', sid, req }); });
}

self.onmessage = async (e) => {
  const job = e.data;
  if (job && job.t === 'sendResult') {
    const done = hostWait.get(job.sid);
    if (done) { hostWait.delete(job.sid); done(job.res || { error: 'Tidak ada response dari host.' }); }
    return;
  }
  const out = { id: job.id, logs: [], tests: [], error: null };
  const V = job.vars || { env: null, collection: {}, request: {}, runtime: {} };
  V.runtime = V.runtime || {};
  const envSet = {}, envUnset = [], colSet = {};
  const fmt = (a) => a.map((x) => (typeof x === 'string' ? x : (() => { try { return JSON.stringify(x, null, 2); } catch { return String(x); } })())).join(' ');
  const log = (level) => (...a) => out.logs.push({ level, msg: fmt(a) });
  const con = { log: log('log'), info: log('info'), warn: log('warn'), error: log('error'), debug: log('debug') };
  const allVars = () => Object.assign({}, V.collection, V.env || {}, V.request, V.runtime);
  const interp = (s) => String(s ?? '').replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (m, n) => { const a = allVars(); return n in a ? (typeof a[n] === 'object' ? JSON.stringify(a[n]) : String(a[n])) : m; });

  // Hints shown with a script error when a variable lookup came back empty-handed.
  const hints = [];
  const hint = (msg) => { if (!hints.includes(msg)) { hints.push(msg); con.warn(msg); } };
  const getEnv = (k) => {
    if (!V.env) { hint(`Tidak ada environment aktif, jadi pm.environment.get("${k}") kosong. Pilih environment di kanan atas.`); return undefined; }
    if (!(k in V.env)) {
      const elsewhere = k in (V.collection || {}) ? ' Variabel itu ada di variabel koleksi: pakai pm.variables.get atau pm.collectionVariables.get.' : '';
      hint(`Variabel "${k}" tidak ada di environment "${V.envName || ''}".${elsewhere}`);
    }
    return V.env[k];
  };

  const bru = {
    getEnvVar: getEnv,
    setEnvVar: (k, v) => {
      if (!V.env) { V.runtime[k] = v; con.warn(`bru.setEnvVar("${k}"): tidak ada environment aktif, disimpan sebagai runtime var.`); return; }
      V.env[k] = v; envSet[k] = v;
    },
    deleteEnvVar: (k) => { if (V.env) { delete V.env[k]; envUnset.push(k); } },
    hasEnvVar: (k) => !!V.env && k in V.env,
    getEnvName: () => V.envName || null,
    getVar: (k) => V.runtime[k],
    setVar: (k, v) => { V.runtime[k] = v; },
    deleteVar: (k) => { delete V.runtime[k]; },
    deleteAllVars: () => { for (const k of Object.keys(V.runtime)) delete V.runtime[k]; },
    hasVar: (k) => k in V.runtime,
    getCollectionVar: (k) => V.collection[k],
    getRequestVar: (k) => V.request[k],
    getFolderVar: () => undefined,
    getGlobalEnvVar: (k) => V.runtime[k],
    setGlobalEnvVar: (k, v) => { V.runtime[k] = v; },
    getProcessEnv: () => undefined,
    interpolate: interp,
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    setNextRequest: (name) => { out.nextRequest = name; },
    runner: { setNextRequest: (n) => { out.nextRequest = n; }, skipRequest: () => { out.skip = true; }, stopExecution: () => { out.nextRequest = null; } },
  };

  const R = job.req ? JSON.parse(JSON.stringify(job.req)) : null;
  if (R) R.headers = R.headers || {};
  const findH = (obj, n) => Object.keys(obj).find((k) => k.toLowerCase() === String(n).toLowerCase());
  const req = R && {
    get url() { return R.url; }, set url(v) { R.url = v; },
    get method() { return R.method; }, set method(v) { R.method = v; },
    get headers() { return R.headers; },
    get body() { return R.body; }, set body(v) { R.body = v; },
    getUrl: () => R.url, setUrl: (u) => { R.url = String(u); },
    getMethod: () => R.method, setMethod: (m) => { R.method = String(m).toUpperCase(); },
    getHeader: (n) => { const k = findH(R.headers, n); return k ? R.headers[k] : undefined; },
    getHeaders: () => R.headers,
    setHeader: (n, v) => { const k = findH(R.headers, n); if (k) delete R.headers[k]; R.headers[n] = String(v); },
    setHeaders: (o) => { R.headers = Object.assign({}, o); },
    deleteHeader: (n) => { const k = findH(R.headers, n); if (k) delete R.headers[k]; },
    getBody: () => R.body, setBody: (b) => { R.body = b; },
    getName: () => job.reqName, setTimeout: () => {}, setMaxRedirects: () => {},
  };

  let res;
  const RS = job.res;
  if (RS) {
    const getH = (n) => { const k = findH(RS.headers || {}, n); return k ? RS.headers[k] : undefined; };
    res = function (path) { return getPath(RS.body, path); };
    Object.assign(res, {
      status: RS.status, statusText: RS.statusText, headers: RS.headers, body: RS.body, responseTime: RS.responseTime, size: RS.size, url: RS.url,
      getStatus: () => RS.status, getStatusText: () => RS.statusText, getHeader: getH, getHeaders: () => RS.headers,
      getBody: () => RS.body, setBody: (b) => { RS.body = b; res.body = b; },
      getResponseTime: () => RS.responseTime, getSize: () => ({ body: RS.size, header: 0, total: RS.size }), getUrl: () => RS.url,
    });
  }

  const pending = [];
  const test = (name, fn) => {
    const entry = { name: String(name), passed: false, kind: 'test' };
    out.tests.push(entry);
    const p = (async () => {
      try { await fn(); entry.passed = true; } catch (err) { entry.error = (err && err.message) || String(err); }
    })();
    pending.push(p);
    return p;
  };

  const findHeader = (obj, n) => { const k = findH(obj || {}, n); return k ? obj[k] : undefined; };
  /** Postman-style response object (pm.response and pm.sendRequest results). */
  const pmResp = (src) => {
    const text = () => (src.bodyText != null ? src.bodyText : typeof src.body === 'string' ? src.body : src.body === undefined ? '' : JSON.stringify(src.body));
    const json = () => {
      if (src.body !== undefined && typeof src.body !== 'string') return src.body;
      const t = text();
      try { return JSON.parse(t); } catch {
        const peek = t.trim().split('\n')[0].slice(0, 80);
        throw new Error(`response bukan JSON (status ${src.status}${src.statusText ? ' ' + src.statusText : ''}): ${peek ? JSON.stringify(peek) : '(body kosong)'}. Cek status dulu, mis. if (pm.response.code === 200) { ... }`);
      }
    };
    const getH = (n) => findHeader(src.headers, n);
    const range = (lo, hi, what) => { expect(src.status >= lo && src.status <= hi, `status ${src.status} adalah ${what}`).to.be.true; return true; };
    const isStatus = (n, what) => { expect(src.status, `status (${what})`).to.equal(n); return true; };
    const headers = {
      get: getH, has: (n) => getH(n) !== undefined,
      toObject: () => Object.assign({}, src.headers),
      all: () => Object.entries(src.headers || {}).map(([key, value]) => ({ key, value })),
      each: (fn) => Object.entries(src.headers || {}).forEach(([key, value]) => fn({ key, value })),
    };
    return {
      code: src.status, status: src.statusText, responseTime: src.responseTime, responseSize: src.size,
      reason: () => src.statusText, headers, json, text,
      get body() { return text(); },
      to: {
        have: {
          status: (n) => (typeof n === 'number' ? expect(src.status, 'status').to.equal(n) : expect(src.statusText, 'status').to.equal(n)),
          header: (n, v) => { expect(getH(n) !== undefined, `header "${n}" ada`).to.be.true; if (v !== undefined) expect(getH(n), `header "${n}"`).to.equal(v); return true; },
          body: (v) => (v === undefined ? expect(text().length > 0, 'body tidak kosong').to.be.true : v instanceof RegExp ? expect(text(), 'body').to.match(v) : expect(text(), 'body').to.equal(String(v))),
          jsonBody: (path, v) => {
            let j;
            try { j = json(); } catch { throw new AssertionError('body bukan JSON'); }
            if (path === undefined) return true;
            if (typeof path === 'object') return expect(j, 'body').to.deep.include(path);
            const got = getPath(j, path);
            if (v === undefined) return expect(got !== undefined, `body punya "${path}"`).to.be.true;
            return expect(got, path).to.eql(v);
          },
          responseTime: { below: (ms) => expect(src.responseTime, 'responseTime').to.be.below(ms), above: (ms) => expect(src.responseTime, 'responseTime').to.be.above(ms) },
        },
        be: {
          get ok() { return range(200, 299, '2xx'); },
          get success() { return range(200, 299, '2xx'); },
          get info() { return range(100, 199, '1xx'); },
          get redirection() { return range(300, 399, '3xx'); },
          get error() { return range(400, 599, '4xx/5xx'); },
          get clientError() { return range(400, 499, '4xx'); },
          get serverError() { return range(500, 599, '5xx'); },
          get badRequest() { return isStatus(400, 'badRequest'); },
          get unauthorized() { return isStatus(401, 'unauthorized'); },
          get forbidden() { return isStatus(403, 'forbidden'); },
          get notFound() { return isStatus(404, 'notFound'); },
          get rateLimited() { return isStatus(429, 'rateLimited'); },
          get accepted() { return isStatus(202, 'accepted'); },
          get json() { try { json(); } catch { throw new AssertionError('body bukan JSON'); } return true; },
        },
      },
    };
  };
  const pmResponse = RS && pmResp(RS);

  // pm.sendRequest: Postman request spec -> wire request for the host.
  const toWire = (spec) => {
    if (typeof spec === 'string') spec = { url: spec };
    spec = spec || {};
    let url = spec.url;
    if (url && typeof url === 'object') url = url.raw || String(url);
    url = interp(url || '').trim();
    if (!url) throw new Error('pm.sendRequest: URL kosong.');
    const headers = [];
    const addH = (k, v) => { if (k) headers.push([interp(k).trim(), interp(v ?? '')]); };
    const line = (x) => { const i = String(x).indexOf(':'); if (i > 0) addH(String(x).slice(0, i), String(x).slice(i + 1).trim()); };
    const hd = spec.header !== undefined ? spec.header : spec.headers;
    if (Array.isArray(hd)) hd.forEach((x) => { if (typeof x === 'string') line(x); else if (x && !x.disabled) addH(x.key, x.value); });
    else if (typeof hd === 'string') hd.split(/\r?\n/).forEach(line);
    else if (hd && typeof hd === 'object') Object.entries(hd).forEach(([k, v]) => addH(k, v));
    const has = (n) => headers.some(([k]) => k.toLowerCase() === n);
    const ct = (v) => { if (!has('content-type')) headers.push(['Content-Type', v]); };
    const list = (x) => (Array.isArray(x) ? x : Object.entries(x || {}).map(([key, value]) => ({ key, value }))).filter((f) => f && !f.disabled && f.key);
    const b = spec.body;
    let body = { type: 'none' };
    if (typeof b === 'string') body = { type: 'text', text: interp(b) };
    else if (b && b.mode === 'raw') {
      body = { type: 'text', text: interp(typeof b.raw === 'string' ? b.raw : JSON.stringify(b.raw ?? '')) };
      const lang = b.options && b.options.raw && b.options.raw.language;
      if (lang === 'json' || (!lang && typeof b.raw !== 'string')) ct('application/json');
    } else if (b && b.mode === 'urlencoded') {
      body = { type: 'text', text: list(b.urlencoded).map((f) => encodeURIComponent(interp(f.key)) + '=' + encodeURIComponent(interp(f.value ?? ''))).join('&') };
      ct('application/x-www-form-urlencoded');
    } else if (b && b.mode === 'formdata') {
      body = { type: 'multipart', parts: list(b.formdata).map((f) => ({ name: interp(f.key), value: interp(f.value ?? '') })) };
    } else if (b && b.mode === 'graphql') {
      body = { type: 'text', text: JSON.stringify({ query: (b.graphql && b.graphql.query) || '', variables: (b.graphql && b.graphql.variables) || {} }) };
      ct('application/json');
    } else if (b && typeof b === 'object') {
      body = { type: 'text', text: JSON.stringify(b) };
      ct('application/json');
    }
    return { method: String(spec.method || 'GET').toUpperCase(), url, headers, body };
  };
  const cbErrors = [];
  const sendRequest = (spec, cb) => {
    let p;
    try { p = hostSend(job.id, toWire(spec)); } catch (err) { p = Promise.resolve({ error: err.message }); }
    const call = p.then((raw) => {
      if (!raw || raw.error) throw new Error((raw && raw.error) || 'Request gagal.');
      let parsed;
      if (raw.bodyText != null) { try { parsed = JSON.parse(raw.bodyText); } catch {} }
      return pmResp({ status: raw.status, statusText: raw.statusText, headers: raw.headers || {}, bodyText: raw.bodyText, body: parsed, responseTime: raw.timeMs, size: raw.size });
    });
    if (typeof cb === 'function') {
      const done = call.then((r) => cb(null, r), (err) => cb(err, null)).catch((err) => { cbErrors.push(err); });
      pending.push(done);
      return done.then(() => undefined);
    }
    pending.push(call.catch(() => {}));
    return call;
  };

  // pm.request.url: string-like object with query helpers (keeps {{vars}} untouched).
  const splitQ = () => { const u = String(R.url || ''); const hi = u.indexOf('#'); const base = hi >= 0 ? u.slice(0, hi) : u; const hash = hi >= 0 ? u.slice(hi) : ''; const qi = base.indexOf('?'); return { path: qi >= 0 ? base.slice(0, qi) : base, q: qi >= 0 ? base.slice(qi + 1) : '', hash }; };
  const qPairs = () => splitQ().q.split('&').filter(Boolean).map((x) => { const i = x.indexOf('='); return i >= 0 ? [x.slice(0, i), x.slice(i + 1)] : [x, null]; });
  const qWrite = (pairs) => { const p = splitQ(); const q = pairs.map(([k, v]) => (v === null ? k : `${k}=${v}`)).join('&'); R.url = p.path + (q ? '?' + q : '') + p.hash; };
  const urlObj = R && {
    toString: () => R.url, valueOf: () => R.url, toJSON: () => R.url,
    get raw() { return R.url; },
    update: (u) => { R.url = String(u); },
    getHost: () => { try { return new URL(interp(R.url)).host; } catch { return ''; } },
    getPath: () => { try { return new URL(interp(R.url)).pathname; } catch { return splitQ().path; } },
    getQueryString: () => splitQ().q,
    query: {
      get: (k) => { const x = qPairs().find(([n]) => n === k); return x ? x[1] : undefined; },
      has: (k) => qPairs().some(([n]) => n === k),
      add: (x) => { const [k, v] = typeof x === 'string' ? (x.includes('=') ? [x.slice(0, x.indexOf('=')), x.slice(x.indexOf('=') + 1)] : [x, null]) : [x.key, x.value ?? null]; qWrite([...qPairs(), [k, v === null ? null : String(v)]]); },
      upsert: (x) => { const rest = qPairs().filter(([n]) => n !== x.key); qWrite([...rest, [x.key, x.value == null ? null : String(x.value)]]); },
      remove: (k) => qWrite(qPairs().filter(([n]) => n !== (typeof k === 'object' ? k.key : k))),
      toObject: () => Object.fromEntries(qPairs()),
      all: () => qPairs().map(([key, value]) => ({ key, value })),
      each: (fn) => qPairs().forEach(([key, value]) => fn({ key, value })),
    },
  };
  const bodyObj = R && {
    get mode() { return typeof R.body === 'string' ? 'raw' : R.body === undefined ? undefined : 'raw'; },
    get raw() { return typeof R.body === 'string' ? R.body : R.body === undefined ? '' : JSON.stringify(R.body); },
    update: (v) => { R.body = v && typeof v === 'object' && v.mode === 'raw' ? v.raw : v; },
    toString() { return this.raw; },
    toJSON() { return this.raw; },
  };
  const cookieJar = () => {
    const raw = RS ? findHeader(RS.headers, 'set-cookie') : undefined;
    const list = Array.isArray(raw) ? raw : raw ? String(raw).split(/,(?=\s*[^;=\s]+=)/) : [];
    const o = {};
    for (const c of list) { const pair = String(c).split(';')[0]; const i = pair.indexOf('='); if (i > 0) o[pair.slice(0, i).trim()] = pair.slice(i + 1).trim(); }
    return o;
  };
  const pm = {
    test, expect,
    environment: {
      get: bru.getEnvVar, set: bru.setEnvVar, unset: bru.deleteEnvVar, has: bru.hasEnvVar, replaceIn: interp,
      get name() { return V.envName || null; },
      toObject: () => Object.assign({}, V.env || {}),
    },
    variables: { get: (k) => allVars()[k], set: bru.setVar, unset: bru.deleteVar, has: (k) => k in allVars(), replaceIn: interp, toObject: allVars },
    collectionVariables: {
      get: (k) => V.collection[k], set: (k, v) => { V.collection[k] = v; colSet[k] = v; }, unset: (k) => { delete V.collection[k]; }, has: (k) => k in V.collection,
      replaceIn: interp, toObject: () => Object.assign({}, V.collection),
    },
    globals: { get: bru.getVar, set: bru.setVar, unset: bru.deleteVar, has: bru.hasVar, replaceIn: interp, toObject: () => Object.assign({}, V.runtime) },
    iterationData: { get: () => undefined, has: () => false, toObject: () => ({}), toJSON: () => ({}) },
    request: req && {
      get url() { return urlObj; }, set url(v) { R.url = String(v); },
      get method() { return R.method; }, set method(v) { R.method = String(v).toUpperCase(); },
      get name() { return job.reqName; },
      get body() { return bodyObj; }, set body(v) { bodyObj.update(v); },
      headers: {
        add: (x) => req.setHeader(x.key, x.value), upsert: (x) => req.setHeader(x.key, x.value),
        remove: (k) => req.deleteHeader(typeof k === 'object' ? k.key : k),
        get: (k) => req.getHeader(k), has: (k) => req.getHeader(k) !== undefined,
        toObject: () => Object.assign({}, R.headers),
        all: () => Object.entries(R.headers).map(([key, value]) => ({ key, value })),
        each: (fn) => Object.entries(R.headers).forEach(([key, value]) => fn({ key, value })),
      },
    },
    response: pmResponse,
    cookies: { get: (n) => cookieJar()[n], has: (n) => n in cookieJar(), toObject: cookieJar },
    info: { requestName: job.reqName, requestId: job.reqName, eventName: job.phase === 'pre' ? 'prerequest' : 'test', iteration: 0, iterationCount: 1 },
    execution: { setNextRequest: bru.setNextRequest, skipRequest: () => { out.skip = true; }, location: [job.reqName] },
    setNextRequest: bru.setNextRequest,
    sendRequest,
    require: (m) => requireStub(m),
  };

  // Legacy Postman API (postman.*, tests["..."], responseBody, ...).
  const legacyTests = {};
  const flushLegacyTests = () => {
    for (const [k, v] of Object.entries(legacyTests)) {
      out.tests.push(v ? { name: k, passed: true, kind: 'test' } : { name: k, passed: false, kind: 'test', error: `tests["${k}"] bernilai ${show(v)}` });
      delete legacyTests[k];
    }
  };
  const postman = {
    setEnvironmentVariable: (k, v) => bru.setEnvVar(k, v), getEnvironmentVariable: bru.getEnvVar, clearEnvironmentVariable: bru.deleteEnvVar,
    setGlobalVariable: bru.setVar, getGlobalVariable: bru.getVar, clearGlobalVariable: bru.deleteVar,
    setNextRequest: bru.setNextRequest,
    getResponseHeader: (n) => (RS ? findHeader(RS.headers, n) : undefined),
    getResponseCookie: (n) => { const c = cookieJar(); return n in c ? { name: n, value: c[n] } : undefined; },
  };
  const legacy = () => ({
    responseBody: RS ? pmResponse.text() : undefined,
    responseCode: RS ? { code: RS.status, name: RS.statusText, detail: RS.statusText } : undefined,
    responseHeaders: RS ? Object.assign({}, RS.headers) : undefined,
    responseTime: RS ? RS.responseTime : undefined,
    environment: Object.assign({}, V.env || {}),
    globals: Object.assign({}, V.runtime),
    request: R ? { url: R.url, method: R.method, headers: Object.assign({}, R.headers), data: R.body, name: job.reqName } : undefined,
  });
  const requireStub = (m) => {
    if (m === 'crypto-js') return CryptoJS;
    throw new Error(`require("${m}") tidak didukung di Ringan API (yang tersedia: crypto-js).`);
  };

  const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
  const run = async (code, label) => {
    if (!code || !String(code).trim()) return;
    try {
      const L = legacy();
      await new AsyncFunction('bru', 'req', 'res', 'test', 'expect', 'pm', 'console', 'require', 'CryptoJS', 'postman', 'tests',
        'responseBody', 'responseCode', 'responseHeaders', 'responseTime', 'environment', 'globals', 'request', code)(
        bru, req, res, test, expect, pm, con, requireStub, CryptoJS, postman, legacyTests,
        L.responseBody, L.responseCode, L.responseHeaders, L.responseTime, L.environment, L.globals, L.request);
    } catch (err) {
      throw new Error(`${label}: ${(err && err.message) || err}`);
    } finally {
      flushLegacyTests();
    }
  };

  const lhs = (key) => {
    key = String(key).trim();
    const h = /^res\.headers\.(.+)$/.exec(key);
    if (h && RS) return res.getHeader(h[1].replace(/^\[["']|["']\]$/g, ''));
    if (/^res(\.|\[|$)/.test(key) && /^[\w$.[\]"' -]+$/.test(key)) {
      return getPath({ status: RS.status, statusText: RS.statusText, headers: RS.headers, body: RS.body, responseTime: RS.responseTime, size: RS.size, url: RS.url }, key.replace(/^res\.?/, ''));
    }
    return new Function('res', 'bru', 'req', `return (${key});`)(res, bru, req);
  };
  const evalAssert = (a) => {
    const entry = { name: `${a.key}: ${a.value}`, passed: false, kind: 'assert' };
    try {
      const actual = lhs(a.key);
      const m = /^\s*(\w+)\s*([\s\S]*)$/.exec(a.value || '');
      let op = m ? m[1] : 'eq';
      let raw = m ? m[2] : '';
      if (!OPS.has(op)) { op = 'eq'; raw = a.value; }
      const rhs = parseRhs(raw);
      const e = expect(actual, a.key);
      const s = actual == null ? '' : String(actual);
      switch (op) {
        case 'eq': e._assert(looseEq(actual, rhs), `expected ${show(actual)} to equal ${show(rhs)}`); break;
        case 'neq': e._assert(!looseEq(actual, rhs), `expected ${show(actual)} to not equal ${show(rhs)}`); break;
        case 'gt': e._assert(Number(actual) > Number(rhs), `expected ${show(actual)} > ${show(rhs)}`); break;
        case 'gte': e._assert(Number(actual) >= Number(rhs), `expected ${show(actual)} >= ${show(rhs)}`); break;
        case 'lt': e._assert(Number(actual) < Number(rhs), `expected ${show(actual)} < ${show(rhs)}`); break;
        case 'lte': e._assert(Number(actual) <= Number(rhs), `expected ${show(actual)} <= ${show(rhs)}`); break;
        case 'in': e._assert(listRhs(raw).some((x) => looseEq(actual, x)), `expected ${show(actual)} to be in ${raw}`); break;
        case 'notIn': e._assert(!listRhs(raw).some((x) => looseEq(actual, x)), `expected ${show(actual)} to not be in ${raw}`); break;
        case 'contains': e._assert(Array.isArray(actual) ? actual.some((x) => looseEq(x, rhs)) : s.includes(String(rhs)), `expected ${show(actual)} to contain ${show(rhs)}`); break;
        case 'notContains': e._assert(!(Array.isArray(actual) ? actual.some((x) => looseEq(x, rhs)) : s.includes(String(rhs))), `expected ${show(actual)} to not contain ${show(rhs)}`); break;
        case 'length': e._assert(actual != null && actual.length === Number(rhs), `expected length ${actual == null ? actual : actual.length} to equal ${rhs}`); break;
        case 'matches': e._assert(new RegExp(raw.trim()).test(s), `expected ${show(actual)} to match ${raw}`); break;
        case 'notMatches': e._assert(!new RegExp(raw.trim()).test(s), `expected ${show(actual)} to not match ${raw}`); break;
        case 'startsWith': e._assert(s.startsWith(String(rhs)), `expected ${show(actual)} to start with ${show(rhs)}`); break;
        case 'endsWith': e._assert(s.endsWith(String(rhs)), `expected ${show(actual)} to end with ${show(rhs)}`); break;
        case 'between': { const [lo, hi] = listRhs(raw).map(Number); e._assert(Number(actual) >= lo && Number(actual) <= hi, `expected ${show(actual)} to be between ${lo} and ${hi}`); break; }
        case 'isEmpty': e._assert(isEmpty(actual), `expected ${show(actual)} to be empty`); break;
        case 'isNotEmpty': e._assert(!isEmpty(actual), `expected ${show(actual)} to not be empty`); break;
        case 'isNull': e._assert(actual === null, `expected ${show(actual)} to be null`); break;
        case 'isUndefined': e._assert(actual === undefined, `expected ${show(actual)} to be undefined`); break;
        case 'isDefined': e._assert(actual !== undefined, `expected value to be defined`); break;
        case 'isTruthy': e._assert(!!actual, `expected ${show(actual)} to be truthy`); break;
        case 'isFalsy': e._assert(!actual, `expected ${show(actual)} to be falsy`); break;
        case 'isJson': e._assert(actual !== null && typeof actual === 'object', `expected ${show(actual)} to be JSON object/array`); break;
        case 'isNumber': e._assert(typeof actual === 'number', `expected ${show(actual)} to be a number`); break;
        case 'isString': e._assert(typeof actual === 'string', `expected ${show(actual)} to be a string`); break;
        case 'isBoolean': e._assert(typeof actual === 'boolean', `expected ${show(actual)} to be a boolean`); break;
        case 'isArray': e._assert(Array.isArray(actual), `expected ${show(actual)} to be an array`); break;
      }
      entry.passed = true;
    } catch (err) {
      entry.error = (err && err.message) || String(err);
    }
    return entry;
  };

  try {
    for (const s of job.scripts || []) await run(s.code, s.label);
    for (const a of job.asserts || []) out.tests.push(evalAssert(a));
    if (job.schema && RS) out.tests.push(evalSchema(job.schema, RS));
    for (const s of job.tests || []) await run(s.code, s.label);
    // pending grows while it drains (pm.test inside a pm.sendRequest callback), so walk it by index.
    for (let i = 0; i < pending.length; i++) await pending[i];
    if (cbErrors.length) out.error = `Callback pm.sendRequest: ${(cbErrors[0] && cbErrors[0].message) || cbErrors[0]}`;
  } catch (err) {
    out.error = err.message + (hints.length ? `\nPetunjuk: ${hints.join(' ')}` : '');
    for (let i = 0; i < pending.length; i++) await Promise.allSettled([pending[i]]);
  }
  out.req = R;
  out.vars = { envSet, envUnset, colSet, runtime: V.runtime };
  let payload;
  try { payload = JSON.parse(JSON.stringify(out)); } catch (err) {
    payload = { id: job.id, logs: out.logs, tests: out.tests, error: 'Hasil script tidak bisa diserialisasi: ' + err.message };
  }
  self.postMessage(payload);
};
