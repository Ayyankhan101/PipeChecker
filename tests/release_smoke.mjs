import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
if (args[0] === '--pack') {
  const [, packPath, version] = args;
  const [pack] = JSON.parse(readFileSync(packPath, 'utf8'));
  assert.equal(pack.name, 'pipechecker');
  assert.equal(pack.version, version);
  const manifest = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
  const expected = manifest.os.flatMap((platform) => manifest.cpu.map((arch) => (
    platform === 'win32' ? `npm/pipechecker-${arch}.exe` : `npm/pipechecker-${platform}-${arch}`
  ))).sort();
  const binaries = pack.files.filter(({ path }) => path.startsWith('npm/'));
  assert.deepEqual(binaries.map(({ path }) => path).sort(), expected);
  assert.ok(binaries.every(({ mode, size }) => (mode & 0o111) !== 0 && size > 0));
  assert.ok(pack.files.some(({ path }) => path === 'bin/pipechecker.js'));
  console.log(`npm pack v${version}: all ${expected.length} executable targets present`);
} else {
  const [binary, version] = args;
  const entry = resolve(binary);
  const [program, ...prefix] = entry.endsWith('.js') ? [process.execPath, entry] : [entry];
  const run = (...flags) => execFileSync(program, [...prefix, ...flags], { encoding: 'utf8' });
  const fixture = fileURLToPath(new URL('fixtures/github/artifact_trace.yml', import.meta.url));
  assert.equal(run('--version').trim(), `pipechecker ${version}`);
  const report = JSON.parse(run('artifact-trace', fixture, '--format', 'json'));
  assert.equal(report.version, 1);
  assert.equal(report.downloads[0].status, 'possible_intent');
  assert.equal(report.downloads[0].candidates[0].job, 'build-linux');
  const workflow = fileURLToPath(new URL('fixtures/github/valid.yml', import.meta.url));
  assert.ok(Array.isArray(JSON.parse(run(workflow, '--format', 'json')).issues));
  const temp = mkdtempSync(join(tmpdir(), 'pipechecker-timing-release-'));
  try {
    const history = join(temp, 'runs.json');
    const runs = Array.from({ length: 25 }, (_, i) => ({
      workflow_path: '.github/workflows/build.yml',
      event: 'push',
      run_id: i + 1,
      completed_at_unix_seconds: 1_770_000_000 + i * 300,
      attempt: 1,
      status: 'success',
      duration_seconds: i < 20 ? 150 : 180,
    }));
    writeFileSync(history, JSON.stringify({ version: 1, runs }));
    const timing = JSON.parse(run('timing', '--history', history, '--format', 'json'));
    assert.equal(timing.groups[0].state, 'slowdown');
    assert.equal(timing.groups[0].recent_median_seconds, 180);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
  console.log(`pipechecker v${version}: artifact tracing, timing, and existing audit passed`);
}
