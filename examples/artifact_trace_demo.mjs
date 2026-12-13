import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const binary = process.env.PIPECHECKER_BIN ?? join(root, 'target', 'debug', `pipechecker${process.platform === 'win32' ? '.exe' : ''}`);
const fixtures = [
  { label: 'Name mismatch', request: 'app-linux-zip', needs: ['build-linux', 'build-windows'], status: 'possible_intent' },
  { label: 'Exact match', request: 'app-linux', needs: ['build-linux', 'build-windows'], status: 'exact' },
  { label: 'Missing dependency', request: 'app-linux', needs: ['build-windows'], status: 'unresolved' },
  { label: 'Separate run', request: 'app-linux', needs: ['build-linux', 'build-windows'], runId: 42, status: 'unsupported' },
];
const producers = [
  { id: 'build-linux', artifact: 'app-linux', runner: 'ubuntu-latest' },
  { id: 'build-windows', artifact: 'release-windows', runner: 'windows-latest' },
];

function workflow(fixture) {
  const jobs = Object.fromEntries(producers.map(({ id, artifact, runner }) => [id, {
    'runs-on': runner,
    steps: [{ uses: 'actions/upload-artifact@v4', with: { name: artifact, path: `dist/${artifact}.zip` } }],
  }]));
  const source = fixture.runId ? { 'run-id': fixture.runId, 'github-token': '${{ github.token }}' } : {};
  jobs.test = {
    'runs-on': 'ubuntu-latest',
    needs: fixture.needs,
    steps: [{ uses: 'actions/download-artifact@v4', with: { name: fixture.request, ...source } }],
  };
  return { name: fixture.label, on: 'push', jobs };
}

const output = resolve(process.argv[2] ?? join(root, 'target', 'artifact-trace-demo.html'));
const benchmarkFile = process.argv[3] ?? join(root, 'ml', 'results', 'artifact_ranker.json');
const scratch = await mkdtemp(join(tmpdir(), 'pipechecker-artifact-demo-'));
try {
  const examples = [];
  for (const fixture of fixtures) {
    const file = join(scratch, 'workflow.yml');
    await writeFile(file, JSON.stringify(workflow(fixture), null, 2));
    const report = JSON.parse(execFileSync(binary, ['artifact-trace', file, '--format', 'json'], { encoding: 'utf8' }));
    const status = report.downloads[0]?.status;
    if (report.version !== 1 || report.downloads.length !== 1 || status !== fixture.status) {
      throw new Error(`Unexpected artifact trace for ${fixture.label}: ${status}`);
    }
    examples.push({ label: fixture.label, needs: fixture.needs, request: fixture.request, report });
  }
  const benchmark = JSON.parse(await readFile(benchmarkFile, 'utf8'));
  const template = await readFile(new URL('artifact_trace_demo.html', import.meta.url), 'utf8');
  const data = JSON.stringify({ producers, examples, benchmark }).replaceAll('<', '\\u003c');
  await mkdir(dirname(output), { recursive: true });
  await writeFile(output, template.replace('__ARTIFACT_TRACE_DATA__', () => data));
  console.log(pathToFileURL(output).href);
} finally {
  await rm(scratch, { recursive: true, force: true });
}
