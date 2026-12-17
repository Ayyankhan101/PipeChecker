// HTTP-level tests of `pipechecker gui`: every endpoint the page uses, the error cases, and the security guards.
// One real server on a throwaway HOME and five small workflows (see harness.mjs). No browser needed.
import assert from 'node:assert/strict';
import { readFileSync, statSync } from 'node:fs';
import http from 'node:http';
import { after, before, describe, it } from 'node:test';
import { FLAGGED, WORKFLOWS, startServer } from './harness.mjs';

let srv;
before(async () => {
  srv = await startServer();
});
after(() => srv.stop());

// node:http, not fetch: the tests need to send a foreign Host and Origin on purpose.
function call(method, path, { body, raw, headers = {} } = {}) {
  return new Promise((resolve, reject) => {
    const data = raw ?? (body === undefined ? undefined : JSON.stringify(body));
    const h = { Host: `127.0.0.1:${srv.port}`, ...headers };
    if (data !== undefined && !h['Content-Type']) h['Content-Type'] = 'application/json';
    const req = http.request({ host: '127.0.0.1', port: srv.port, path, method, headers: h }, (res) => {
      let text = '';
      res.on('data', (c) => (text += c));
      res.on('end', () => {
        let json = null;
        try {
          json = JSON.parse(text);
        } catch {}
        resolve({ status: res.statusCode, json, text, headers: res.headers });
      });
    });
    req.on('error', reject);
    req.end(data);
  });
}
const audit = (name) => call('POST', '/api/audit', { body: { name, content: WORKFLOWS[name] } });
const codes = (r) => r.json.issues.map((i) => i.code);

describe('reading', () => {
  it('serves the page with a Content-Security-Policy', async () => {
    const r = await call('GET', '/');
    assert.equal(r.status, 200);
    assert.ok(r.headers['content-security-policy']);
    assert.match(r.text, /PipeChecker/);
  });

  it('reports the version in Cargo.toml', async () => {
    const want = /^version = "([^"]+)"/m.exec(readFileSync(new URL('../../Cargo.toml', import.meta.url), 'utf8'))[1];
    const r = await call('GET', '/api/health');
    assert.equal(r.status, 200);
    assert.equal(r.json.version, want);
  });

  it('lists the five pipelines of the folder', async () => {
    const r = await call('GET', '/api/project');
    assert.deepEqual(
      r.json.files.map((f) => f.path).sort(),
      Object.keys(WORKFLOWS).sort(),
    );
  });

  it('reads one file and refuses a path outside the folder', async () => {
    const ok = await call('GET', '/api/file?path=clean.yml');
    assert.equal(ok.status, 200);
    assert.match(ok.json.content, /name: Clean/);
    assert.equal((await call('GET', '/api/file?path=../../../../etc/passwd')).status, 404);
  });

  it('serves the evidence numbers with the five-seed and tried-and-dropped sections', async () => {
    const r = await call('GET', '/api/proof');
    assert.equal(r.status, 200);
    assert.deepEqual(Object.keys(r.json).sort(), ['evidence', 'exam', 'presets']);
    assert.ok(r.json.evidence.seeds && r.json.evidence.tried);
  });

  it('answers 404 for unknown routes and for the removed library', async () => {
    for (const p of ['/nope', '/api/library', '/api/lib?name=x']) assert.equal((await call('GET', p)).status, 404, p);
  });
});

describe('auditing', () => {
  it('finds nothing in a clean pipeline', async () => {
    const r = await audit('clean.yml');
    assert.equal(r.status, 200);
    assert.deepEqual(codes(r), []);
  });

  it('reports the two missing jobs of missing.yml as PC004', async () => {
    assert.equal(codes(await audit('missing.yml')).filter((c) => c === 'PC004').length, 2);
  });

  it('reports the circular wait of circular.yml as PC005', async () => {
    const r = await audit('circular.yml');
    assert.ok(codes(r).includes('PC005'));
    assert.equal(r.json.jobs.length, 3);
  });

  it('shows old rule vs brain per value: old rule flags 3, the brain only the password', async () => {
    const r = await audit('secrets.yml');
    assert.ok(codes(r).includes('PC006'));
    const by = Object.fromEntries(r.json.values.map((v) => [v.key, v]));
    assert.equal(by.NODE_VERSION.heuristic, false);
    assert.equal(by.GITHUB_TOKEN.heuristic, true);
    assert.equal(by.GITHUB_TOKEN.flagged, false); // an expression, not a value
    assert.equal(by.RELEASE_COMMIT.flagged, false); // a commit hash
    assert.equal(by.DEPLOY_PASSWORD.flagged, true);
    assert.equal(by.DEPLOY_PASSWORD.path, 'sure');
    assert.ok(by.DEPLOY_PASSWORD.score > 0.9);
  });

  it('keeps the values of unsure.yml unflagged and inside the unsure band', async () => {
    const r = await audit('unsure.yml');
    for (const v of r.json.values) {
      assert.equal(v.flagged, false);
      assert.ok(v.unsure && v.score >= 0.048 && v.score <= 0.321, `${v.key} scored ${v.score}`);
    }
    assert.equal(r.json.values.length, 2);
  });

  it('refuses broken input: invalid YAML 422, bad JSON 400, no content 400', async () => {
    assert.equal((await call('POST', '/api/audit', { body: { name: 'x.yml', content: '{{{ not yaml' } })).status, 422);
    assert.equal((await call('POST', '/api/audit', { raw: 'not json' })).status, 400);
    assert.equal((await call('POST', '/api/audit', { body: { name: 'x.yml' } })).status, 400);
  });

  it('returns the 64 neuron votes of the brain for one value', async () => {
    const r = await call('POST', '/api/brain', { body: { key: 'DEPLOY_PASSWORD', value: FLAGGED, place: 'env-job' } });
    assert.equal(r.status, 200);
    assert.equal(r.json.trace.neurons.length, 64);
    assert.equal(r.json.trace.forest_top.length, 5, 'the forest says why too, not only the network');
    assert.ok(Math.abs(r.json.trace.score - 1 / (1 + Math.exp(-(r.json.trace.z + r.json.trace.forest_z) / 2 - r.json.trace.user_shift))) < 1e-6);
    assert.equal((await call('POST', '/api/brain', { body: { value: 'x' } })).status, 400);
  });
});

describe('the real CLI', () => {
  const run = (...args) => call('POST', '/api/run', { body: { args } });

  it('runs pipechecker for a file and for --explain', async () => {
    const explain = await run('--explain', 'PC006');
    assert.equal(explain.json.code, 0);
    assert.match(explain.json.stdout, /PC006/);
    assert.match((await run('secrets.yml')).json.stdout, /PC006/);
  });

  it('refuses gui, parent paths, absolute paths and --watch', async () => {
    for (const args of [['gui'], ['../x.yml'], ['/etc/passwd'], ['--watch'], ['-w']]) {
      assert.equal((await run(...args)).status, 422, args.join(' '));
    }
  });
});

describe('your verdicts', () => {
  let base;
  it('starts with none', async () => {
    assert.equal((await call('GET', '/api/labels')).json.labelled, 0);
    const v = (await audit('secrets.yml')).json.values.find((x) => x.key === 'DEPLOY_PASSWORD');
    base = { path: 'secrets.yml', job: v.job, key: v.key, place: v.place, occurrence: 0, length: v.length, preview: v.preview };
  });

  it('saves a verdict as features: never the value, mode 600, latest verdict wins', async () => {
    const first = await call('POST', '/api/label', { body: { ...base, label: 'secret' } });
    assert.equal(first.status, 200);
    assert.equal(first.json.labelled, 1);
    const second = await call('POST', '/api/label', { body: { ...base, label: 'not_secret' } });
    assert.equal(second.json.labelled, 1); // same value: replaced, not added
    assert.equal(second.json.not_secret, 1);

    const file = readFileSync(srv.feedback, 'utf8');
    assert.ok(file.includes('"sparse"'), 'the features are stored');
    assert.ok(!file.includes(FLAGGED), 'the value is not stored');
    assert.ok(!file.includes(FLAGGED.slice(0, 6)), 'not even its first characters');
    if (process.platform !== 'win32') assert.equal(statSync(srv.feedback).mode & 0o777, 0o600);

    const listed = await call('GET', '/api/labels');
    assert.equal(listed.json.labelled, 1);
    assert.ok(!listed.text.includes('sparse'), 'the list shows no features either');
  });

  it('refuses a wrong preview, an unknown verdict and a path outside the folder', async () => {
    assert.equal((await call('POST', '/api/label', { body: { ...base, label: 'secret', preview: 'zzzz' } })).status, 422);
    assert.equal((await call('POST', '/api/label', { body: { ...base, label: 'maybe' } })).status, 422);
    assert.equal((await call('POST', '/api/label', { body: { ...base, label: 'secret', path: '../x.yml' } })).status, 422);
    assert.equal((await call('GET', '/api/labels')).json.labelled, 1);
  });
});

describe('guards', () => {
  it('refuses a foreign Host (DNS rebinding)', async () => {
    assert.equal((await call('GET', '/api/health', { headers: { Host: 'evil.example' } })).status, 403);
  });

  it('refuses cross-origin POSTs, including a verdict', async () => {
    const evil = { Origin: 'http://evil.example' };
    assert.equal((await call('POST', '/api/audit', { body: { content: 'on: push' }, headers: evil })).status, 403);
    assert.equal((await call('POST', '/api/label', { body: { path: 'secrets.yml', label: 'secret' }, headers: evil })).status, 403);
  });

  it('refuses a POST that is not JSON', async () => {
    const r = await call('POST', '/api/audit', { raw: '{}', headers: { 'Content-Type': 'text/plain' } });
    assert.equal(r.status, 415);
  });

  it('refuses a body over 1 MB', async () => {
    const r = await call('POST', '/api/audit', { raw: 'x'.repeat(1024 * 1024 + 10) }).catch((e) => ({ status: e.code }));
    assert.ok([400, 413, 'EPIPE', 'ECONNRESET'].includes(r.status), String(r.status));
  });
});

describe('opening a folder', () => {
  it('refuses a missing path (404) and a file that is not YAML (422)', async () => {
    assert.equal((await call('POST', '/api/open', { body: { path: '/definitely/not/here' } })).status, 404);
    assert.equal((await call('POST', '/api/open', { body: { path: new URL('../../README.md', import.meta.url).pathname } })).status, 422);
  });

  it('switches the folder and back', async () => {
    const sub = new URL('../fixtures/github', import.meta.url).pathname;
    const there = await call('POST', '/api/open', { body: { path: sub } });
    assert.equal(there.status, 200);
    assert.ok(there.json.files.length > 5);
    const back = await call('POST', '/api/open', { body: { path: srv.work } });
    assert.equal(back.json.files.length, Object.keys(WORKFLOWS).length);
  });
});
