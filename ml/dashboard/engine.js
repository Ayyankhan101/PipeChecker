// A JavaScript port of PipeChecker's secret detector, so the dashboard can run the real model in the browser.
// It mirrors src/auditors/secret_model.rs (features + network), src/auditors/secrets.rs (the original heuristic and
// the exact pre-filter) and src/auditors/runtime.rs (PC025). ml/dashboard/check_engine.mjs compares it with the Rust
// code. Hashing uses BigInt on purpose: FNV-1a is a 64-bit hash and plain JS numbers would silently go wrong.
(function (root) {
  'use strict';
  const V = 1024, S = 512, K = 256, N_SPARSE = V + S + K, N_DENSE = 14, MAX_CHARS = 128;
  const encoder = new TextEncoder();
  const hashCache = new Map();

  function fnv1a(text) {
    let h = hashCache.get(text);
    if (h !== undefined) return h;
    h = 0xcbf29ce484222325n;
    for (const b of encoder.encode(text)) {
      h ^= BigInt(b);
      h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
    }
    hashCache.set(text, h);
    return h;
  }
  const bucket = (text, n) => Number(fnv1a(text) % BigInt(n));
  const isUpper = (c) => c >= 'A' && c <= 'Z';
  const isLower = (c) => c >= 'a' && c <= 'z';
  const isDigit = (c) => c >= '0' && c <= '9';
  const asciiLower = (s) => Array.from(s, (c) => (isUpper(c) ? String.fromCharCode(c.charCodeAt(0) + 32) : c)).join('');

  function shapeOf(chars) {
    return chars.map((c) => (isUpper(c) ? 'A' : isLower(c) ? 'a' : isDigit(c) ? '0' : c.codePointAt(0) < 128 ? c : 'x'));
  }

  function keyTokens(key) {
    const words = [];
    let cur = [], prev = '';
    for (const c of key) {
      const alnum = isUpper(c) || isLower(c) || isDigit(c);
      if (!alnum) {
        if (cur.length) { words.push(cur.join('')); cur = []; }
      } else {
        if (cur.length && (isLower(prev) || isDigit(prev)) && isUpper(c)) { words.push(cur.join('')); cur = []; }
        cur.push(c);
      }
      prev = c;
    }
    if (cur.length) words.push(cur.join(''));
    return words.map(asciiLower);
  }

  function addNgrams(chars, lo, hi, prefix, offset, buckets, counts) {
    const padded = ['^', ...chars, '$'];
    for (let n = lo; n <= hi; n++) {
      for (let i = 0; i + n <= padded.length; i++) {
        const gram = padded.slice(i, i + n).join('');
        const idx = offset + bucket(`${prefix}${n}:${gram}`, buckets);
        counts.set(idx, (counts.get(idx) || 0) + 1);
      }
    }
  }

  function denseFeatures(chars) {
    const n = chars.length;
    if (n === 0) return new Array(N_DENSE).fill(0);
    let up = 0, lo = 0, dg = 0;
    const counts = new Map();
    for (const c of chars) {
      if (isUpper(c)) up++; else if (isLower(c)) lo++; else if (isDigit(c)) dg++;
      counts.set(c, (counts.get(c) || 0) + 1);
    }
    const other = n - up - lo - dg;
    let entropy = 0;
    for (const k of counts.values()) { const p = k / n; entropy -= p * Math.log2(p); }
    const text = chars.join('');
    const hex = chars.every((c) => isDigit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F'));
    const b64 = chars.every((c) => isUpper(c) || isLower(c) || isDigit(c) || '+/=_-'.includes(c));
    const scheme = text.includes('://');
    const atInUrl = scheme && text.split('://').slice(1).join('://').includes('@');
    const b = (x) => (x ? 1 : 0);
    return [Math.log(1 + n) / 5, entropy / 6, up / n, lo / n, dg / n, other / n, b(hex && n >= 16), b(b64 && n >= 16),
      b(text.includes('${{')), b(scheme), b(chars.some((c) => c === ' ' || c === '\t' || c === '\n')), b(atInUrl),
      counts.size / n, b(n >= 32)];
  }

  // key, value, where -> sparse bucket counts, dense numbers and the characters used
  function featurize(key, value, where) {
    const chars = Array.from(value).slice(0, MAX_CHARS);
    const counts = new Map();
    addNgrams(chars, 1, 3, 'v', 0, V, counts);
    addNgrams(shapeOf(chars), 2, 4, 's', V, S, counts);
    const base = V + S;
    const hit = (token) => { const idx = base + bucket(token, K); counts.set(idx, (counts.get(idx) || 0) + 1); };
    for (const w of keyTokens(key)) hit(`k:${w}`);
    hit(`kf:${asciiLower(key)}`);
    hit(`w:${where === 'with' ? 'with' : 'env'}`);
    return { counts, dense: denseFeatures(chars), chars };
  }

  function prepareModel(json) {
    return { hidden: json.hidden, w1: Float32Array.from(json.w1), b1: Float32Array.from(json.b1),
      w2: Float32Array.from(json.w2), b2: json.b2, confirm: json.confirm_threshold ?? 0.2, sure: json.sure_threshold ?? 0.5 };
  }

  // forward pass; returns the score and the hidden activations
  function forward(model, feat) {
    const H = model.hidden;
    const h = Float64Array.from(model.b1);
    for (const [i, c] of feat.counts) {
      const w = Math.log1p(c), row = i * H;
      for (let j = 0; j < H; j++) h[j] += w * model.w1[row + j];
    }
    feat.dense.forEach((d, j) => { const row = (N_SPARSE + j) * H; for (let k = 0; k < H; k++) h[k] += d * model.w1[row + k]; });
    let z = model.b2;
    const act = new Float64Array(H);
    for (let j = 0; j < H; j++) { act[j] = Math.max(h[j], 0); z += act[j] * model.w2[j]; }
    return { score: 1 / (1 + Math.exp(-z)), z, act };
  }

  const score = (model, key, value, where) => forward(model, featurize(key, value, where)).score;

  // ---- the original heuristic (secrets.rs::is_potential_secret) ----
  const PATTERNS = ['api_key', 'apikey', 'api-key', 'api_secret', 'apisecret', 'api-secret', 'secret_key', 'secretkey',
    'secret-key', 'access_key', 'accesskey', 'access-key', 'auth_token', 'authtoken', 'auth-token', 'private_key',
    'privatekey', 'private-key', 'password', 'passwd', 'token'];
  const byteLen = (s) => encoder.encode(s).length;
  function isPotentialSecret(key, value) {
    if (value.includes('${{ secrets.') || value.includes('${{secrets.')) return false;
    const lk = key.toLowerCase(), lv = value.toLowerCase();
    if (PATTERNS.some((p) => lk.includes(p))) return value.trim().length > 0;
    if (PATTERNS.some((p) => lv.includes(p))) return true;
    if (byteLen(value) > 20 && /^[\p{L}\p{N}_-]+$/u.test(value)) return true;
    if (byteLen(value) > 40 && /^[A-Za-z0-9+/=]+$/.test(value)) return true;
    return false;
  }

  // ---- the exact pre-filter (secrets.rs::clearly_not_secret); returns the reason or null ----
  const isNumber = (v) => /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(v) || /^[+-]?(inf|infinity|nan)$/i.test(v);
  function isVersion(v) {
    if (v.startsWith('v')) v = v.slice(1);
    const cut = v.search(/[-+]/);
    const core = cut === -1 ? v : v.slice(0, cut), rest = cut === -1 ? '' : v.slice(cut);
    const parts = core.split('.');
    return parts.length >= 2 && parts.every((p) => /^\d+$/.test(p)) && /^[A-Za-z0-9._+-]*$/.test(rest);
  }
  function isDigestUnderDigestKey(key, v) {
    const hashy = key.toLowerCase().split(/[^a-z0-9]+/).some((w) => w.startsWith('sha') || w.startsWith('commit') ||
      w.startsWith('hash') || w.startsWith('digest') || w.startsWith('checksum') || ['ref', 'rev', 'revision', 'tree'].includes(w));
    return hashy && [32, 40, 56, 64, 96, 128].includes(v.length) && /^[0-9a-fA-F]+$/.test(v);
  }
  function exactReason(key, value) {
    const v = value.trim();
    if (v === '') return 'it is empty';
    if (v.includes('${{')) return 'it is a reference to another value, not a value written in the file';
    if (['true', 'false', 'yes', 'no', 'on', 'off', 'null', 'none', '~'].includes(v.toLowerCase())) return 'it is a yes/no or empty word';
    if (isNumber(v)) return 'it is just a number';
    if (isVersion(v)) return 'it looks like a version number';
    if (v.startsWith('./') || v.startsWith('../') || v.startsWith('~/')) return 'it is a file path';
    const header = ['-----BEGIN', 'Basic ', 'Bearer ', 'token '].some((h) => v.startsWith(h));
    if (!header && (/\s/u.test(v) || v.startsWith('-'))) return 'it is ordinary text or a command-line flag, which credentials never are';
    if (isDigestUnderDigestKey(key, v)) return 'it is a fingerprint (hash) stored under a name that says so';
    return null;
  }

  // ---- the whole PC006 decision (secrets.rs::hardcoded_secret_verdict with the learned detector on) ----
  function decide(model, key, value, where) {
    const reason = exactReason(key, value);
    const heuristic = isPotentialSecret(key, value);
    if (reason) return { stage: 'exact', reason, heuristic, flagged: false, score: null, path: 'skipped by exact rules' };
    const feat = featurize(key, value, where);
    const fw = forward(model, feat);
    const confirmed = heuristic && fw.score >= model.confirm;
    const sure = fw.score >= model.sure;
    return { stage: 'brain', reason: null, heuristic, flagged: confirmed || sure, score: fw.score, feat, act: fw.act,
      path: sure ? 'sure' : confirmed ? 'confirmed' : 'passed' };
  }

  // how much each character pushes the score up (+) or down (-): re-score with that character blanked out
  function influence(model, key, value, where) {
    const chars = Array.from(value).slice(0, 64);
    const full = score(model, key, chars.join(''), where);
    return { full, parts: chars.map((c, i) => {
      const blanked = chars.slice(); blanked[i] = 'x';
      return { c, d: full - score(model, key, blanked.join(''), where) };
    }) };
  }

  // ---- PC025 for a single always-running job (runtime.rs) ----
  function pc025(runs, timeoutMinutes) {
    const MIN_RUNS = 20, TRIVIAL = 30, FACTOR = 10, MIN_TIMEOUT = 15, GUARD = 0.5;
    if (runs.length < MIN_RUNS || timeoutMinutes < MIN_TIMEOUT) return { flagged: false };
    const longest = Math.max(...runs.map((r) => r.seconds)) / 60;
    const ordinary = runs.filter((r) => r.attempt === 1 && r.seconds >= TRIVIAL && ['success', 'failure'].includes(r.conclusion))
      .map((r) => r.seconds / 60).sort((a, b) => a - b);
    if (longest >= GUARD * timeoutMinutes) return { flagged: false, reason: 'a run already used half of the limit', longest };
    if (ordinary.length < MIN_RUNS) return { flagged: false };
    const ref = ordinary[Math.max(Math.ceil(0.95 * ordinary.length), 1) - 1];
    if (timeoutMinutes < FACTOR * Math.max(ref, 0.5)) return { flagged: false, ref, longest };
    const roundUp5 = (m) => Math.max(Math.ceil(m / 5), 1) * 5;
    return { flagged: true, ref, longest, suggested: Math.max(roundUp5(Math.max(3 * ref, 1.5 * longest)), 10) };
  }

  root.PipeCheckerEngine = { featurize, prepareModel, forward, score, isPotentialSecret, exactReason, decide, influence, pc025, fnv1a, N_SPARSE };
})(typeof globalThis !== 'undefined' ? globalThis : this);
