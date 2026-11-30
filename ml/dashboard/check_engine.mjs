// Check that the JavaScript engine used by the dashboard agrees with the real Rust code.
//   cargo build --release --example secret_eval && node ml/dashboard/check_engine.mjs
import fs from 'node:fs';
import vm from 'node:vm';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
vm.runInThisContext(fs.readFileSync(path.join(root, 'ml/dashboard/engine.js'), 'utf8'));
const E = globalThis.PipeCheckerEngine;
const model = E.prepareModel(JSON.parse(fs.readFileSync(path.join(root, 'src/ml/secret_model.json'), 'utf8')));

let failures = 0;
const fail = (msg) => { failures++; if (failures <= 10) console.log('FAIL', msg); };

// 1. golden vectors (Python reference, also used by the Rust unit test)
const golden = JSON.parse(fs.readFileSync(path.join(root, 'tests/data/secret_golden.json'), 'utf8'));
let worst = 0;
for (const g of golden) {
  const s = E.score(model, g.key, g.value, g.where);
  worst = Math.max(worst, Math.abs(s - g.score));
  if (Math.abs(s - g.score) > 2e-3) fail(`golden ${JSON.stringify(g.key)}: js ${s} vs ${g.score}`);
}
console.log(`golden vectors: ${golden.length}, largest difference ${worst.toExponential(2)}`);

// 2. thousands of real and generated values against the compiled Rust example
const rows = [];
for (const file of ['real.jsonl', 'dataset.jsonl']) {
  const lines = fs.readFileSync(path.join(root, 'ml/data/secrets', file), 'utf8').trim().split('\n');
  const step = Math.max(Math.floor(lines.length / 2500), 1);
  for (let i = 0; i < lines.length; i += step) rows.push(JSON.parse(lines[i]));
}
const input = rows.map((r) => JSON.stringify({ key: r.key, value: r.value, where: r.where })).join('\n') + '\n';
const out = spawnSync(path.join(root, 'target/release/examples/secret_eval'), { input, maxBuffer: 1 << 28 }).stdout.toString().trim().split('\n').map((l) => JSON.parse(l));
let heur = 0, skip = 0, worstMl = 0;
rows.forEach((r, i) => {
  const rust = out[i];
  if (E.isPotentialSecret(r.key, r.value) !== rust.heuristic) { heur++; fail(`heuristic differs for key=${r.key} len=${r.value.length}`); }
  if ((E.exactReason(r.key, r.value) !== null) !== rust.exact_skip) { skip++; fail(`exact rules differ for key=${r.key} len=${r.value.length}`); }
  const d = Math.abs(E.score(model, r.key, r.value, r.where) - rust.ml);
  worstMl = Math.max(worstMl, d);
  if (d > 2e-3) fail(`score differs for key=${r.key}: ${d}`);
});
console.log(`values compared with Rust: ${rows.length}; heuristic mismatches ${heur}; exact-rule mismatches ${skip}; largest score difference ${worstMl.toExponential(2)}`);

// 3. PC025 mirrors the Rust unit tests
const runs = (sec, n) => Array.from({ length: n }, () => ({ seconds: sec, attempt: 1, conclusion: 'success' }));
const a = E.pc025(runs(540, 30), 360);
if (!(a.flagged && a.suggested === 30)) fail('pc025: 30 runs of 9 min with a 360 min limit should be flagged, suggestion 30');
if (E.pc025(runs(540, 19), 360).flagged) fail('pc025: too few runs');
if (E.pc025(runs(30, 40), 10).flagged) fail('pc025: short limits are never flagged');
if (E.pc025(runs(20 * 60, 30), 60).flagged) fail('pc025: limit close to run times');
if (E.pc025([...runs(120, 40), { seconds: 190 * 60, attempt: 1, conclusion: 'cancelled' }], 360).flagged) fail('pc025: cancelled long run suppresses the flag');
console.log(failures === 0 ? 'ALL CHECKS PASSED' : `${failures} FAILURES`);
process.exit(failures === 0 ? 0 : 1);
