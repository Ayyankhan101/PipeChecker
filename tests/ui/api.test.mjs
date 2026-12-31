// HTTP-level tests of `pipechecker gui`: every endpoint the page uses, the error cases, and the security guards.
// One real server on a throwaway HOME and five small workflows (see harness.mjs). No browser needed.
import assert from 'node:assert/strict';
import { existsSync, readFileSync, statSync, utimesSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import { join } from 'node:path';
import { after, before, describe, it } from 'node:test';
import { FLAGGED, WORKFLOWS, startServer } from './harness.mjs';

let srv;
before(async () => {
  srv = await startServer();
});
after(() => srv.stop());

// node:http, not fetch: the tests need to send a foreign Host and Origin on purpose.
function call(method, path, { body, raw, headers = {}, port = srv.port } = {}) {
  return new Promise((resolve, reject) => {
    const data = raw ?? (body === undefined ? undefined : JSON.stringify(body));
    const h = { Host: `127.0.0.1:${port}`, ...headers };
    if (data !== undefined && !h['Content-Type']) h['Content-Type'] = 'application/json';
    const req = http.request({ host: '127.0.0.1', port, path, method, headers: h }, (res) => {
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

// A group with its own folder: `files` is what is on disk before the server starts.
function folder(name, files, fn) {
  describe(name, () => {
    const t = {};
    before(async () => (t.srv = await startServer(files)));
    after(() => t.srv.stop());
    t.call = (method, path, options = {}) => call(method, path, { port: t.srv.port, ...options });
    fn(t);
  });
}
const SMALL = 'on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n';
const numbered = (n) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`ci/f${String(i).padStart(3, '0')}.yml`, SMALL]));

folder('a folder with more files than one page', numbered(405), (t) => {
  it('gives 400 files, then the other 5, with none missing and none twice', async () => {
    const first = (await t.call('GET', '/api/project')).json;
    assert.equal(first.files.length, 400);
    assert.equal(first.total, 405);
    assert.equal(first.truncated, null);
    assert.equal(first.next, 'ci/f399.yml');
    const second = (await t.call('GET', `/api/project?after=${encodeURIComponent(first.next)}`)).json;
    assert.equal(second.files.length, 5);
    assert.equal(second.total, 405);
    assert.equal(second.next, null);
    const paths = [...first.files, ...second.files].map((f) => f.path).sort();
    assert.deepEqual(paths, Object.keys(numbered(405)));
  });

  it('opens and checks a file of the second page', async () => {
    const r = await t.call('GET', '/api/file?path=ci/f404.yml');
    assert.equal(r.status, 200);
    assert.equal(r.json.content, SMALL);
    const checked = await t.call('POST', '/api/audit', { body: { name: 'f404.yml', path: 'ci/f404.yml', content: SMALL } });
    assert.equal(checked.status, 200);
  });
});

folder(
  'files that cannot be read',
  {
    'ci.yml': SMALL,
    'broken.yml': 'on: push\njobs: ]\n',
    'huge.yml': `# ${'x'.repeat(300 * 1024)}\n${SMALL}`,
    'k8s.yml': 'kind: Service\n---\nkind: Deployment\n',
    'settings.yml': 'just: a setting\n',
    // a Helm template is no YAML until Helm fills it in; a folder that is only called templates is no reason to be quiet
    'charts/app/Chart.yaml': 'name: app\n',
    'charts/app/templates/web/deployment.yaml': '{{- if .Values.on }}\nkind: Deployment\n{{- end }}\n',
    'templates/ci.yml': 'on: push\njobs: ]\n',
    '.gitlab-ci.yml': 'spec:\n  inputs: {}\n---\nbuild:\n  script: make\n',
  },
  (t) => {
    it('are named with the reason; other YAML is not', async () => {
      const r = (await t.call('GET', '/api/project')).json;
      const why = Object.fromEntries(r.unreadable.map((u) => [u.path, u.reason]));
      assert.deepEqual(Object.keys(why).sort(), ['.gitlab-ci.yml', 'broken.yml', 'huge.yml', 'templates/ci.yml']);
      assert.match(why['broken.yml'], /not valid YAML: .*line 2/);
      assert.match(why['huge.yml'], /256 KB/);
      assert.match(why['.gitlab-ci.yml'], /more than one YAML document/);
      assert.equal(r.files.length, 9, 'they stay in the list of files');
    });
  },
);

folder('settings with a mistake', { 'ci.yml': SMALL, '.pipecheckerrc.yml': 'rules:\n  PC999: error\n' }, (t) => {
  it('are reported also for a file that cannot be read as a pipeline', async () => {
    const r = await t.call('POST', '/api/audit', { body: { name: 'x.yml', content: 'on: push\njobs: [a]\n' } });
    assert.equal(r.status, 422);
    assert.match(r.json.config_error, /PC999/);
  });

  it('are reported with the project and with every check', async () => {
    assert.match((await t.call('GET', '/api/project')).json.config_error, /PC999/);
    const r = await t.call('POST', '/api/audit', { body: { name: 'ci.yml', content: SMALL } });
    assert.equal(r.status, 200);
    assert.match(r.json.config_error, /PC999/);
    assert.ok(r.json.issues.length > 0, 'the default settings are used');
  });

  it('are not written over', async () => {
    const r = await t.call('POST', '/api/config', { body: { ignore: [], rules: {} } });
    assert.equal(r.status, 422);
    assert.match(r.json.error, /PC999/);
    assert.equal(readFileSync(join(t.srv.work, '.pipecheckerrc.yml'), 'utf8'), 'rules:\n  PC999: error\n');
  });
});

folder(
  'settings at the root of the repository, opened from a folder inside it',
  { '.git/HEAD': '', '.pipecheckerrc.yml': 'rules:\n  PC011: info\n', 'app/ci.yml': SMALL },
  (t) => {
    it('apply, and a save goes back to the same file', async () => {
      const app = join(t.srv.work, 'app');
      assert.equal((await t.call('POST', '/api/open', { body: { path: app } })).json.config.rules.PC011, 'info');
      const checked = await t.call('POST', '/api/audit', { body: { name: 'ci.yml', content: SMALL } });
      assert.equal(checked.json.config_error, null);
      assert.equal(checked.json.issues.find((i) => i.code === 'PC011').severity, 'info');

      const saved = await t.call('POST', '/api/config', { body: { ignore: ['old-*.yml'], rules: { timeout_validation: false } } });
      assert.equal(saved.status, 200, saved.text);
      const text = readFileSync(join(t.srv.work, '.pipecheckerrc.yml'), 'utf8');
      assert.match(text, /old-\*\.yml/);
      assert.match(text, /PC011: info/);
      assert.ok(!existsSync(join(app, '.pipecheckerrc.yml')), 'no second settings file');
    });
  },
);

folder(
  'includes',
  {
    'svc/.gitlab-ci.yml': 'include:\n  - local: ./shared.yml\nbuild:\n  script: make\n',
    'svc/shared.yml': 'x: 1\n',
    'root.yml': 'x: 1\n',
    'node_modules/pkg/ci.yml': SMALL,
  },
  (t) => {
    const missing = (r) => r.json.issues.filter((i) => i.code === 'PC028').map((i) => i.message);
    const include = (path) => `include:\n  - local: ${path}\nbuild:\n  script: make\n`;
    it('are looked up beside the file that was opened', async () => {
      const r = await t.call('POST', '/api/audit', { body: { name: 'ci', path: 'svc/.gitlab-ci.yml', content: include('./shared.yml') } });
      assert.equal(r.status, 200, r.text);
      assert.deepEqual(missing(r), []);
    });

    it('of pasted text are looked up in the chosen folder', async () => {
      const found = await t.call('POST', '/api/audit', { body: { content: include('./root.yml') } });
      assert.deepEqual(missing(found), []);
      const not = await t.call('POST', '/api/audit', { body: { content: include('./shared.yml') } });
      assert.equal(missing(not).length, 1);
    });

    it('need a file of the project: another path is refused', async () => {
      for (const path of ['../x.yml', '/etc/hosts', 'svc', 'nope.yml', 'node_modules/pkg/ci.yml']) {
        const r = await t.call('POST', '/api/audit', { body: { path, content: SMALL } });
        assert.equal(r.status, 404, path);
        assert.equal((await t.call('GET', `/api/file?path=${encodeURIComponent(path)}`)).status, 404, path);
      }
    });
  },
);

folder('saving a file', { 'ci.yml': SMALL }, (t) => {
  it('is refused when the file changed since the page read it', async () => {
    const file = join(t.srv.work, 'ci.yml');
    const { mtime } = (await t.call('GET', '/api/project')).json.files[0];
    const save = (body) => t.call('POST', '/api/save', { body: { path: 'ci.yml', ...body } });
    writeFileSync(file, `${SMALL}# by hand\n`);
    utimesSync(file, mtime + 60, mtime + 60);

    const stale = await save({ content: 'on: push\n', mtime });
    assert.equal(stale.status, 422);
    assert.match(stale.json.error, /changed/);
    assert.equal((await save({ content: 'on: push\n', mtime: 'yesterday' })).status, 400);
    assert.equal(readFileSync(file, 'utf8'), `${SMALL}# by hand\n`);

    assert.equal((await save({ content: `${SMALL}# two\n`, mtime: mtime + 60 })).status, 200);
    assert.equal((await save({ content: `${SMALL}# three\n` })).status, 200, 'without a time it works as before');
    assert.equal(readFileSync(file, 'utf8'), `${SMALL}# three\n`);
  });
});
