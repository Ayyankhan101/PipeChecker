// `--format sarif` against the official schema (OASIS SARIF 2.1.0, errata 01, the address our `$schema` names).
// GitHub's code scanning rejects a file that breaks it, and reading the output back as JSON does not show that.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, describe, it } from 'node:test';
import Ajv from 'ajv-draft-04';
import addFormats from 'ajv-formats';
import { WORKFLOWS, bin } from './harness.mjs';

const schema = JSON.parse(readFileSync(new URL('sarif-schema-2.1.0.json', import.meta.url), 'utf8'));
const ajv = new Ajv({ strict: false, allErrors: true });
addFormats(ajv);
const validate = ajv.compile(schema);

const CLEAN = `name: clean
on: [push]
permissions:
  contents: read
concurrency:
  group: \${{ github.workflow }}-\${{ github.ref }}
  cancel-in-progress: true
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v7
      - run: echo hi
`;
const FOUND = WORKFLOWS['missing.yml'];

const folders = [];
after(() => folders.forEach((d) => rmSync(d, { recursive: true, force: true })));

// Check `files` in a folder of their own and return the run, after comparing the document with the schema.
function sarif(files, ...args) {
  const dir = mkdtempSync(join(tmpdir(), 'pc-sarif-'));
  folders.push(dir);
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, name)), { recursive: true });
    writeFileSync(join(dir, name), text);
  }
  const { stdout, stderr } = spawnSync(bin, [...args, '--format', 'sarif'], { cwd: dir, encoding: 'utf8' });
  assert.notEqual(stdout, '', stderr);
  const doc = JSON.parse(stdout);
  assert.ok(validate(doc), JSON.stringify(validate.errors?.slice(0, 5), null, 1));
  assert.equal(doc.$schema, schema.id);
  return doc.runs[0];
}
const uris = (run) => [...new Set(run.results.map((r) => r.locations[0].physicalLocation.artifactLocation.uri))].sort();

describe('SARIF matches the official schema', () => {
  it('for a clean file', () => {
    assert.deepEqual(sarif({ 'ci.yml': CLEAN }, 'ci.yml').results, []);
  });

  it('for a file with findings', () => {
    const run = sarif({ 'ci.yml': FOUND }, 'ci.yml');
    assert.ok(run.results.some((r) => r.ruleId === 'PC004'));
    const known = new Set(run.tool.driver.rules.map((r) => r.id));
    assert.deepEqual(run.results.filter((r) => !known.has(r.ruleId)), []);
  });

  it('for several files', () => {
    const files = { '.github/workflows/a.yml': FOUND, '.github/workflows/b.yml': FOUND, '.github/workflows/c.yml': CLEAN };
    assert.deepEqual(uris(sarif(files, '--all')), ['.github/workflows/a.yml', '.github/workflows/b.yml']);
  });

  it('for an unreadable file among good ones', () => {
    const files = { '.github/workflows/a.yml': FOUND, '.github/workflows/broken.yml': 'jobs: [' };
    const run = sarif(files, '--all');
    assert.deepEqual(uris(run), ['.github/workflows/a.yml']);
    assert.equal(run.invocations[0].toolExecutionNotifications.length, 1);
  });

  it('for a name with a space and an accent', () => {
    assert.deepEqual(uris(sarif({ 'my é.yml': FOUND }, 'my é.yml')), ['my%20%C3%A9.yml']);
  });
});
