// Builds site/dist, the folder GitHub Pages serves. Nothing in dist is committed.
//
//   cargo build --release && node site/build.mjs        (PIPECHECKER_BIN=path/to/pipechecker to pick a binary)
//
// The page shows the tool's real answers, so the build runs the real `pipechecker gui` over the sample pipelines in
// site/samples and records what /api/audit says (findings, jobs, the secret check with the model's scores). The
// weights and the evidence numbers are copied from the repo, never kept as a second copy, so the page cannot drift
// from the binary.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { bin, startServer } from '../tests/ui/harness.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..');
const dist = join(here, 'dist');

const SAMPLES = [
  ['fine.yml', 'A fine pipeline', 'Build, then test, then deploy. The order is valid and every job has a time limit.'],
  ['loop.yml', 'A loop', 'build waits for deploy, deploy for test, test for build. None of them can ever start (PC005).'],
  ['missing.yml', 'A missing job', 'lint needs a job called setup and test needs one called build. Neither exists (PC004).'],
  ['risky.yml', 'A risky deploy', 'Passwords in plain text, an old action version and no permissions block. The secret check below shows which values the network looks at.'],
];

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });

const files = Object.fromEntries(SAMPLES.map(([f]) => [f, readFileSync(join(here, 'samples', f), 'utf8')]));
const srv = await startServer(files);
let version;
const samples = [];
try {
  const post = async (path, body) => {
    const r = await fetch(srv.url + path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(`${path} answered ${r.status}`);
    return r.json();
  };
  version = (await (await fetch(`${srv.url}/api/health`)).json()).version;
  for (const [file, title, blurb] of SAMPLES) {
    const audit = await post('/api/audit', { name: file, content: files[file] });
    delete audit.elapsed_ms; // changes on every run; the page has no use for it
    samples.push({ id: file, title, blurb, content: files[file], audit });
  }
} finally {
  await srv.stop();
}
writeFileSync(join(dist, 'samples.json'), JSON.stringify({ version, samples }));

for (const f of ['index.html', 'style.css', 'app.js', 'model.js']) copyFileSync(join(here, f), join(dist, f));
copyFileSync(join(root, 'src/ml/secret_model.json'), join(dist, 'secret_model.json'));
copyFileSync(join(root, 'src/ml/secret_trees.json'), join(dist, 'secret_trees.json'));
copyFileSync(join(root, 'src/gui/proof.json'), join(dist, 'proof.json'));
execFileSync(process.execPath, [join(root, 'examples', 'artifact_trace_demo.mjs'), join(dist, 'artifact-trace.html')], {
  env: { ...process.env, PIPECHECKER_BIN: bin },
  stdio: 'inherit',
});
console.log(`site/dist built with pipechecker ${version}: ${samples.length} samples`);
