import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
if (args[0] === '--pack') {
  const [, packPath, version] = args;
  const [pack] = JSON.parse(readFileSync(packPath, 'utf8'));
  assert.equal(pack.name, 'pipechecker');
  assert.equal(pack.version, version);
  const expected = [
    'npm/pipechecker-darwin-arm64',
    'npm/pipechecker-darwin-x64',
    'npm/pipechecker-linux-arm64',
    'npm/pipechecker-linux-x64',
    'npm/pipechecker-x64.exe',
  ];
  const binaries = pack.files.filter(({ path }) => path.startsWith('npm/'));
  assert.deepEqual(binaries.map(({ path }) => path).sort(), expected);
  assert.ok(binaries.every(({ mode, size }) => (mode & 0o111) !== 0 && size > 0));
  assert.ok(pack.files.some(({ path }) => path === 'bin/pipechecker.js'));
  console.log(`npm pack v${version}: all five executable targets present`);
} else {
  const [binary, version] = args;
  const run = (...flags) => execFileSync(resolve(binary), flags, { encoding: 'utf8' });
  const fixture = fileURLToPath(new URL('fixtures/github/artifact_trace.yml', import.meta.url));
  assert.equal(run('--version').trim(), `pipechecker ${version}`);
  const report = JSON.parse(run('artifact-trace', fixture, '--format', 'json'));
  assert.equal(report.version, 1);
  assert.equal(report.downloads[0].status, 'possible_intent');
  assert.equal(report.downloads[0].candidates[0].job, 'build-linux');
  const workflow = fileURLToPath(new URL('fixtures/github/valid.yml', import.meta.url));
  assert.ok(Array.isArray(JSON.parse(run(workflow, '--format', 'json')).issues));
  console.log(`pipechecker v${version}: artifact tracing and existing audit passed`);
}
