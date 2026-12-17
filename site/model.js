// The PC006 secret scorer in JavaScript: the same featurizer and the same forward pass as
// src/auditors/secret_model.rs, run on the shipped weights (src/ml/secret_model.json).
//
// This is a port, not a second model. tests/ui/site-model.test.mjs checks it against the 35 Python golden vectors
// (tests/data/secret_golden.json) and the Rust-made ones (tests/data/site_golden.json). If the Rust featurizer
// changes, change this file with it.
//
// What it does NOT include: the exact filters that run before the network in the real tool (numbers, versions,
// references, paths, hashes, plain text). The page says so wherever it shows a score.

const V_BUCKETS = 1024;
const S_BUCKETS = 512;
const K_BUCKETS = 256;
const N_SPARSE = V_BUCKETS + S_BUCKETS + K_BUCKETS; // 1792
const N_DENSE = 14;
const MAX_CHARS = 128;

export const DENSE_NAMES = [
  'length', 'variety (entropy)', 'upper-case share', 'lower-case share', 'digit share', 'symbol share',
  'looks like hex', 'looks like base64', 'has ${{ }}', 'has ://', 'has spaces', 'user:pass@ in URL',
  'distinct characters', '32+ characters',
];

const encoder = new TextEncoder();
const FNV_PRIME = 0x100000001b3n;
const MASK64 = (1n << 64n) - 1n;

// FNV-1a over the UTF-8 bytes, 64-bit. BigInt keeps it exact.
function fnv1a(text) {
  let h = 0xcbf29ce484222325n;
  for (const b of encoder.encode(text)) {
    h ^= BigInt(b);
    h = (h * FNV_PRIME) & MASK64;
  }
  return h;
}
const bucket = (text, n) => Number(fnv1a(text) % BigInt(n));

// ASCII-only helpers: the Rust code folds case and tests classes for ASCII only.
const isUpper = (c) => c >= 'A' && c <= 'Z';
const isLower = (c) => c >= 'a' && c <= 'z';
const isDigit = (c) => c >= '0' && c <= '9';
const isAscii = (c) => c.codePointAt(0) < 128;
const isHex = (c) => isDigit(c) || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
const asciiLower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());

function shapeOf(chars) {
  return chars.map((c) => (isUpper(c) ? 'A' : isLower(c) ? 'a' : isDigit(c) ? '0' : isAscii(c) ? c : 'x'));
}

export function keyTokens(key) {
  const words = [];
  let cur = '';
  let prev = '\0';
  for (const c of key) {
    if (!(isUpper(c) || isLower(c) || isDigit(c))) {
      if (cur) {
        words.push(cur);
        cur = '';
      }
    } else {
      if (cur && (isLower(prev) || isDigit(prev)) && isUpper(c)) {
        words.push(cur);
        cur = '';
      }
      cur += c;
    }
    prev = c;
  }
  if (cur) words.push(cur);
  return words.map(asciiLower);
}

function addNgrams(chars, [lo, hi], prefix, offset, buckets, out) {
  const padded = ['^', ...chars, '$'];
  for (let n = lo; n <= hi; n++) {
    if (padded.length < n) continue;
    for (let i = 0; i + n <= padded.length; i++) {
      const gram = padded.slice(i, i + n).join('');
      const idx = offset + bucket(`${prefix}${n}:${gram}`, buckets);
      out.set(idx, (out.get(idx) || 0) + 1);
    }
  }
}

function denseFeatures(chars) {
  const n = chars.length;
  if (n === 0) return new Array(N_DENSE).fill(0);
  let up = 0, lo = 0, dg = 0;
  const counts = new Map();
  for (const c of chars) {
    if (isUpper(c)) up++;
    else if (isLower(c)) lo++;
    else if (isDigit(c)) dg++;
    counts.set(c, (counts.get(c) || 0) + 1);
  }
  const other = n - up - lo - dg;
  // Rust sums in code point order (BTreeMap), so do the same.
  const sorted = [...counts.entries()].sort((a, b) => a[0].codePointAt(0) - b[0].codePointAt(0));
  let entropy = 0;
  for (const [, k] of sorted) {
    const p = k / n;
    entropy -= p * Math.log2(p);
  }
  const text = chars.join('');
  const hex = chars.every(isHex);
  const b64 = chars.every((c) => isUpper(c) || isLower(c) || isDigit(c) || '+/=_-'.includes(c));
  const scheme = text.includes('://');
  const atInUrl = scheme && text.slice(text.indexOf('://') + 3).includes('@');
  const b = (x) => (x ? 1 : 0);
  return [
    Math.log(1 + n) / 5,
    entropy / 6,
    up / n,
    lo / n,
    dg / n,
    other / n,
    b(hex && n >= 16),
    b(b64 && n >= 16),
    b(text.includes('${{')),
    b(scheme),
    b(chars.some((c) => c === ' ' || c === '\t' || c === '\n')),
    b(atInUrl),
    counts.size / n,
    b(n >= 32),
  ];
}

function sparseCounts(key, chars, where) {
  const counts = new Map();
  addNgrams(chars, [1, 3], 'v', 0, V_BUCKETS, counts);
  addNgrams(shapeOf(chars), [2, 4], 's', V_BUCKETS, S_BUCKETS, counts);
  const base = V_BUCKETS + S_BUCKETS;
  const hit = (token) => {
    const idx = base + bucket(token, K_BUCKETS);
    counts.set(idx, (counts.get(idx) || 0) + 1);
  };
  for (const w of keyTokens(key)) hit(`k:${w}`);
  hit(`kf:${asciiLower(key)}`);
  hit(`w:${where === 'with' ? 'with' : 'env'}`);
  return counts;
}

/**
 * Parse the shipped weights (src/ml/secret_model.json) and the forest (src/ml/secret_trees.json). The verdict is the
 * average of the network's and the forest's logits; the policy thresholds are stored with the forest.
 */
export function loadModel(json, forest) {
  const m = {
    hidden: json.hidden,
    threshold: forest.threshold,
    confirm: forest.confirm_threshold,
    sure: forest.sure_threshold,
    unsureLow: forest.unsure_low,
    unsureHigh: forest.unsure_high,
    w1: Float32Array.from(json.w1),
    b1: Float32Array.from(json.b1),
    w2: Float32Array.from(json.w2),
    b2: json.b2,
    trees: forest.trees.map((t) => ({ f: t.f, t: Float32Array.from(t.t), l: t.l, r: t.r, v: Float32Array.from(t.v) })),
  };
  if (m.w1.length !== (N_SPARSE + N_DENSE) * m.hidden) throw new Error('model weights have the wrong size');
  if (forest.n_features !== N_SPARSE + N_DENSE) throw new Error('forest has the wrong number of inputs');
  return m;
}

/** Plain-language name of a forest input, as the Rust trace names it. */
function inputName(i) {
  if (i >= N_SPARSE) return DENSE_NAMES[i - N_SPARSE];
  if (i < 1024) return `character group #${i} of the value`;
  if (i < 1536) return `shape pattern #${i - 1024}`;
  return `key or context word #${i - 1536}`;
}

/** Saabas path attribution: how much each input moved the forest's score, and where it started (same as trees.rs). */
function forestContributions(trees, x) {
  let bias = 0;
  const by = new Map();
  for (const t of trees) {
    bias += t.v[0];
    let n = 0;
    while (t.f[n] >= 0) {
      const f = t.f[n];
      const next = x(f) <= t.t[n] ? t.l[n] : t.r[n];
      by.set(f, (by.get(f) ?? 0) + t.v[next] - t.v[n]);
      n = next;
    }
  }
  const top = [...by].sort((a, b) => Math.abs(b[1]) - Math.abs(a[1])).slice(0, 5).map(([i, push]) => ({ input: inputName(i), push }));
  return { bias, top };
}

/** Raw forest score for the inputs `x(i)`: the sum of the leaf values reached; a node goes left when x <= threshold. */
function forestZ(trees, x) {
  let z = 0;
  for (const t of trees) {
    let n = 0;
    while (t.f[n] >= 0) n = x(t.f[n]) <= t.t[n] ? t.l[n] : t.r[n];
    z += t.v[n];
  }
  return z;
}

/** Everything the network does for one value: features, the 64 neurons, their votes, the score. */
export function trace(model, key, value, where = 'env-step') {
  const chars = Array.from(value).slice(0, MAX_CHARS);
  const counts = sparseCounts(key, chars, where);
  const h = model.hidden;
  const hidden = Float64Array.from(model.b1);
  const addRow = (i, w) => {
    const off = i * h;
    for (let j = 0; j < h; j++) hidden[j] += w * model.w1[off + j];
  };
  for (const i of [...counts.keys()].sort((a, b) => a - b)) addRow(i, Math.log1p(counts.get(i)));
  const dense = denseFeatures(chars);
  dense.forEach((d, j) => addRow(N_SPARSE + j, d));
  const neurons = Array.from(hidden, (a) => Math.max(a, 0));
  const votes = neurons.map((a, j) => a * model.w2[j]);
  const z = votes.reduce((s, v) => s + v, 0) + model.b2;
  const inputs = new Map([...counts].map(([i, c]) => [i, Math.fround(Math.log1p(c))]));
  dense.forEach((d, j) => inputs.set(N_SPARSE + j, Math.fround(d)));
  const fz = forestZ(model.trees, (i) => inputs.get(i) ?? 0);
  const fc = forestContributions(model.trees, (i) => inputs.get(i) ?? 0);
  return {
    shape: shapeOf(chars).slice(0, 48).join(''),
    keyWords: keyTokens(key),
    pieces: counts.size,
    dense: DENSE_NAMES.map((name, i) => [name, dense[i]]),
    neurons,
    votes,
    bias: model.b2,
    z,
    networkScore: 1 / (1 + Math.exp(-z)),
    forestZ: fz,
    forestBias: fc.bias,
    forestTop: fc.top,
    score: 1 / (1 + Math.exp(-(z + fz) / 2)),
    unsure: isUnsure(model, 1 / (1 + Math.exp(-(z + fz) / 2))),
  };
}

/** Scores the detector cannot place: split conformal prediction at 95% coverage (ml/secrets/conformal.py). */
export const isUnsure = (model, p) => p >= model.unsureLow && p <= model.unsureHigh;

export const score = (model, key, value, where = 'env-step') => trace(model, key, value, where).score;

/**
 * "Why this score?": remove four characters at a time, one step apart, and give each character the mean change over
 * the windows that covered it. A positive delta means it pushes towards "secret". Same method as the dashboard and
 * the terminal view (`explain_positions` in the Rust code).
 */
export function occlude(model, key, value, where = 'env-step') {
  const all = Array.from(value);
  const covered = Math.min(all.length, 128);
  const size = Math.min(4, Math.max(all.length - 1, 1));
  const full = score(model, key, value, where);
  const total = new Array(covered).fill(0);
  const count = new Array(covered).fill(0);
  for (let i = 0; i + size <= covered; i++) {
    const without = all.slice(0, i).concat(all.slice(i + size)).join('');
    const d = full - score(model, key, without, where);
    for (let j = i; j < i + size; j++) {
      total[j] += d;
      count[j] += 1;
    }
  }
  const deltas = total.map((t, i) => t / Math.max(count[i], 1));
  return {
    full,
    all,
    covered,
    size,
    deltas,
    nameEffect: (full - score(model, 'X', value, where)) * 100,
    valueEffect: (full - score(model, key, '', where)) * 100,
  };
}
