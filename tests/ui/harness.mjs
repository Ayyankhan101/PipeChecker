// Starts the real `pipechecker gui` on a free port, on a throwaway HOME and a folder of small synthetic workflows.
// Nothing here touches your files or ~/.pipechecker.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
// The page is compiled into the binary (include_str!), so a stale binary tests a stale page. Take the newest build.
const exe = process.platform === 'win32' ? 'pipechecker.exe' : 'pipechecker';
const built = ['debug', 'release'].map((d) => join(root, 'target', d, exe)).filter(existsSync);
export const bin = process.env.PIPECHECKER_BIN
  ? resolve(process.env.PIPECHECKER_BIN)
  : built.sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];

// One file per behaviour. The two password files depend on the shipped model, so re-check them if it is retrained:
//   secrets.yml  DEPLOY_PASSWORD scores 0.97 (flagged, "sure"); the old rule also flags GITHUB_TOKEN and RELEASE_COMMIT.
//   unsure.yml   DEPLOY_PASSWORD scores 0.15 and DB_PASSWORD 0.10, both inside the unsure band (0.048 to 0.320).
// FLAGGED is a made-up password (no provider format). It is built from two pieces so the repo never holds it as one
// literal; the tests also prove it never reaches ~/.pipechecker/feedback.jsonl.
export const FLAGGED = ['Winter', '2024!'].join('');
export const WORKFLOWS = {
  'secrets.yml': `name: Deploy
on: push
env:
  NODE_VERSION: 24
jobs:
  deploy:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    permissions:
      contents: read
    env:
      GITHUB_TOKEN: \${{ github.token }}
      RELEASE_COMMIT: 3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b
      DEPLOY_PASSWORD: ${FLAGGED}
    steps:
      - uses: actions/checkout@v4
      - run: ./deploy.sh
`,
  'unsure.yml': `name: Unsure
on: push
env:
  DEPLOY_PASSWORD: Zx9Qm2LkP7vR
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    permissions:
      contents: read
    env:
      DB_PASSWORD: AbCdEfGh1234
    steps:
      - run: echo hi
`,
  'missing.yml': `name: Missing
on: push
jobs:
  deploy:
    needs: [build, test]
    runs-on: ubuntu-latest
    steps:
      - run: echo deploy
`,
  'circular.yml': readFileSync(join(root, 'tests/fixtures/github/circular.yml'), 'utf8'),
  'clean.yml': `name: Clean
on: pull_request
permissions:
  contents: read
concurrency:
  group: ci-\${{ github.ref }}
  cancel-in-progress: true
jobs:
  test:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    steps:
      - uses: actions/checkout@v4
      - run: npm ci && npm test
`,
};

// `files` is a map of file name to text; the default is the five synthetic workflows above. The live page's build
// (site/build.mjs) passes its own sample pipelines to get the tool's real answers for them.
export async function startServer(files = WORKFLOWS) {
  if (!bin) throw new Error('no pipechecker binary: run `cargo build` first, or set PIPECHECKER_BIN');
  const dir = mkdtempSync(join(tmpdir(), 'pc-ui-'));
  const home = join(dir, 'home');
  const work = join(dir, 'work');
  mkdirSync(home);
  mkdirSync(work);
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(work, name)), { recursive: true });
    writeFileSync(join(work, name), text);
  }
  const child = spawn(bin, ['gui', '--port', '0', '--no-open', '--dir', work], {
    env: { ...process.env, HOME: home, USERPROFILE: home },
  });
  const exited = new Promise((done) => child.on('exit', done));
  const port = await new Promise((resolvePort, reject) => {
    let seen = '';
    const timer = setTimeout(() => reject(new Error(`the server did not start: ${seen}`)), 20000);
    const onData = (chunk) => {
      seen += chunk;
      const m = /http:\/\/127\.0\.0\.1:(\d+)/.exec(seen);
      if (m) {
        clearTimeout(timer);
        resolvePort(Number(m[1]));
      }
    };
    child.stdout.on('data', onData);
    child.stderr.on('data', onData);
    child.on('exit', (code) => {
      clearTimeout(timer);
      reject(new Error(`the server exited early (${code}): ${seen}`));
    });
  });
  return {
    port,
    url: `http://127.0.0.1:${port}`,
    work,
    home,
    feedback: join(home, '.pipechecker', 'feedback.jsonl'),
    stop: async () => {
      child.kill();
      await exited;
      rmSync(dir, { recursive: true, force: true });
    },
  };
}
