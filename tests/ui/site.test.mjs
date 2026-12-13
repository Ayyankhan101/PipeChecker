// Browser tests of the live page (site/): built from the real tool's output by site/build.mjs, served from a
// throwaway static server, and driven in headless Chromium. The page has no backend, so these also prove that it
// works as plain files, the way GitHub Pages serves it.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { after, before, describe, it } from 'node:test';
import { chromium } from 'playwright';

const root = resolve(fileURLToPath(new URL('../..', import.meta.url)));
const dist = join(root, 'site', 'dist');
const mount = '/PipeChecker/';
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json' };

let server, base, browser;
before(async () => {
  const built = spawnSync(process.execPath, [join(root, 'site', 'build.mjs')], { encoding: 'utf8' });
  assert.equal(built.status, 0, built.stderr || built.stdout);
  server = createServer((req, res) => {
    const pathname = new URL(req.url, 'http://x').pathname;
    if (!pathname.startsWith(mount)) {
      res.writeHead(404).end('not found');
      return;
    }
    const path = normalize(decodeURIComponent(`/${pathname.slice(mount.length)}`)).replace(/^\/+/, '') || 'index.html';
    try {
      const body = readFileSync(join(dist, path));
      res.writeHead(200, { 'Content-Type': MIME[extname(path)] ?? 'application/octet-stream' }).end(body);
    } catch {
      res.writeHead(404).end('not found');
    }
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  base = `http://127.0.0.1:${server.address().port}${mount}`;
  browser = await chromium.launch();
});
after(async () => {
  await browser?.close();
  server?.close();
});

async function open(viewport = { width: 1200, height: 900 }) {
  const errors = [];
  const ctx = await browser.newContext({ viewport, colorScheme: 'light' });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => m.type() === 'error' && errors.push(`console: ${m.text()}`));
  await page.goto(base);
  await page.waitForSelector('#graph .node');
  return { page, errors, close: () => ctx.close() };
}
const pick = (page, id) => page.click(`[data-sample="${id}"]`).then(() => page.waitForSelector('#graph .node'));

describe('live page', () => {
  it('loads with four samples and no errors', async () => {
    const { page, errors, close } = await open();
    assert.equal(await page.$$eval('#tabs .tab', (t) => t.length), 4);
    assert.match(await page.textContent('#ver'), /^v\d+\.\d+\.\d+/);
    assert.deepEqual(errors, []);
    await close();
  });

  it('draws the loop: one back edge and every job in the loop marked', async () => {
    const { page, close } = await open();
    await pick(page, 'loop.yml');
    assert.equal(await page.$$eval('#graph .edge.back', (e) => e.length), 1);
    const nodes = await page.$$eval('#graph .node', (n) => n.map((x) => x.textContent));
    assert.equal(nodes.length, 3);
    assert.ok(nodes.every((t) => t.includes('in the loop')), nodes.join(' | '));
    assert.match(await page.textContent('#problems'), /PC005/);
    await close();
  });

  it('draws the jobs that do not exist as dashed ghost nodes', async () => {
    const { page, close } = await open();
    await pick(page, 'missing.yml');
    const ghosts = await page.$$eval('#graph .node.ghost', (n) => n.map((x) => x.textContent));
    assert.equal(ghosts.length, 2);
    assert.ok(ghosts.every((t) => t.includes('missing')));
    assert.equal(await page.$$eval('#problems .pill', (p) => p.filter((x) => x.textContent === 'PC004').length), 2);
    await close();
  });

  it('shows a clean pipeline with nothing to report', async () => {
    const { page, close } = await open();
    await pick(page, 'fine.yml');
    assert.match(await page.textContent('#problems'), /Nothing found/);
    assert.equal(await page.$$eval('#graph .node', (n) => n.length), 3);
    await close();
  });

  it('filters the problems to one job on click and shows all again', async () => {
    const { page, close } = await open();
    await pick(page, 'missing.yml');
    const all = await page.$$eval('#problems li', (l) => l.length);
    await page.click('#graph .node:not(.ghost)');
    await page.waitForFunction((n) => document.querySelectorAll('#problems li').length < n, all);
    assert.equal(await page.isVisible('#clearJob'), true);
    await page.click('#clearJob');
    await page.waitForFunction((n) => document.querySelectorAll('#problems li').length === n, all);
    await close();
  });

  it('jumps to the source line of a problem', async () => {
    const { page, close } = await open();
    await pick(page, 'missing.yml');
    await page.click('#problems li:has(.pill:text("PC004"))');
    const on = await page.$$eval('#source .on', (r) => r.map((x) => x.dataset.line));
    assert.equal(on.length, 1);
    assert.match(await page.textContent(`#source [data-line="${on[0]}"]`), /needs:/);
    await close();
  });

  it('lists the values of the risky pipeline with the real tool scores, and the browser scorer agrees', async () => {
    const { page, close } = await open();
    await pick(page, 'risky.yml');
    const rows = await page.$$eval('#valueTable tbody tr', (r) => r.map((x) => x.textContent));
    assert.ok(rows.some((t) => t.includes('GITHUB_TOKEN') && t.includes('skipped: a reference')));
    const row = rows.find((t) => t.startsWith('DEPLOY_PASSWORD'));
    const fromTool = /(\d\.\d\d)\s*(alarm|quiet)/.exec(row)?.[1];
    assert.ok(fromTool, row);
    // the same value typed into the browser scorer (the preset is the value in risky.yml)
    await page.click('#presets .preset:text("Random-looking")');
    assert.equal(await page.textContent('#scoreNum'), fromTool);
    await close();
  });

  it('scores what you type, draws 64 neurons and explains the score', async () => {
    const { page, close } = await open();
    await page.fill('#lk', 'PASSWORD');
    await page.fill('#lv', 'hunter2');
    const before = await page.textContent('#scoreNum');
    await page.fill('#lv', 'Zx9Qm2LkP7vR4tYw8NcB3hJf');
    assert.notEqual(await page.textContent('#scoreNum'), before);
    assert.equal(await page.$$eval('#neurons rect', (r) => r.length), 64);
    assert.match(await page.textContent('#verdict'), /Alarm|Borderline|Quiet/);
    await page.click('#whyBtn');
    await page.waitForSelector('#whyBox .chars span');
    assert.equal(await page.$$eval('#whyBox .chars span', (s) => s.length), 24);
    assert.ok((await page.$$eval('#whyBox .chars span[style*="background"]', (s) => s.length)) > 0);
    await close();
  });

  it('switches the metric of the held-out chart and shows a tooltip on hover', async () => {
    const { page, close } = await open();
    const first = await page.$$eval('#chartPolicies text', (t) => t.map((x) => x.textContent).join('|'));
    await page.click('#metricChips .chip:text("False alarms per 1,000")');
    const second = await page.$$eval('#chartPolicies text', (t) => t.map((x) => x.textContent).join('|'));
    assert.notEqual(first, second);
    assert.match(second, /457\.7/);
    await page.hover('#chartPolicies rect >> nth=3');
    await page.waitForSelector('#tip:not([hidden])');
    assert.match(await page.textContent('#tip'), /Shipped model: False alarms per 1,000 35\.2/);
    await close();
  });

  it('has a hover readout on the training curve and the calibration points', async () => {
    const { page, close } = await open();
    await page.locator('#chartTrain').scrollIntoViewIfNeeded(); // the mouse only reaches what is on screen
    const box = await page.locator('#chartTrain rect[fill="transparent"]').boundingBox();
    await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.5);
    await page.waitForSelector('#tip:not([hidden])');
    assert.match(await page.textContent('#tip'), /epoch \d+ · stage 1/);
    await page.hover('#chartCal circle >> nth=9');
    assert.match(await page.textContent('#tip'), /really were secrets/);
    await close();
  });
});

describe('artifact tracing on Pages', () => {
  it('follows the launch link and displays the real CLI results for every example', async () => {
    const { page, errors, close } = await open();
    try {
      await page.getByRole('link', { name: 'Artifacts' }).click();
      await page.waitForURL(`${base}artifact-trace.html`);
      await page.getByRole('button', { name: 'Name mismatch' }).waitFor();
      const result = page.locator('.status');
      const candidates = page.getByRole('list', { name: 'Ranked producer jobs' }).locator('button');
      const job = (id) => page.locator(`.producers [data-job="${id}"]`);

      assert.equal(await result.getAttribute('data-status'), 'possible_intent');
      assert.match(await candidates.first().textContent(), /build-linux.*artifact name.*producer job.*upload path/);
      await job('build-windows').click();
      assert.equal(await job('build-windows').getAttribute('aria-pressed'), 'true');
      assert.equal(await candidates.nth(1).getAttribute('aria-pressed'), 'true');

      await page.getByRole('button', { name: 'Exact match' }).click();
      assert.equal(await result.getAttribute('data-status'), 'exact');
      assert.equal(await candidates.count(), 1);
      assert.equal(await job('build-linux').getAttribute('aria-pressed'), 'true');

      await page.getByRole('button', { name: 'Missing dependency' }).click();
      assert.equal(await result.getAttribute('data-status'), 'unresolved');
      assert.equal(await candidates.count(), 0);
      assert.equal(await job('build-linux').getAttribute('data-detached'), 'true');
      assert.equal(await page.locator('#selection-key').isVisible(), false);

      await page.getByRole('button', { name: 'Separate run' }).click();
      assert.equal(await result.getAttribute('data-status'), 'unsupported');
      await page.getByText('View CLI JSON', { exact: true }).click();
      assert.equal(await page.locator('#raw-output').isVisible(), true);
      const raw = JSON.parse(await page.locator('#raw-output').textContent());
      assert.equal(raw.version, 1);
      assert.equal(raw.downloads[0].status, 'unsupported');
      assert.deepEqual(raw.downloads[0].candidates, []);
      assert.deepEqual(errors, []);
    } finally {
      await close();
    }
  });

  it('fits a phone viewport and charts the exact stored benchmark totals', async () => {
    const { page, errors, close } = await open({ width: 390, height: 844 });
    try {
      await page.getByRole('link', { name: 'Artifacts' }).click();
      await page.getByRole('heading', { name: 'Did the neural ranker help?' }).waitFor();
      await page.waitForFunction(() => document.querySelectorAll('.metric').length === 2);
      const { lexical_evidence_only: score } = JSON.parse(readFileSync(join(root, 'ml/results/artifact_ranker.json'), 'utf8'));
      assert.deepEqual(await page.locator('.metric p span:last-child').allTextContents(),
        [score.top1.lexical, score.top1.mlp].map((ratio) => `${Math.round(ratio * score.queries)} / ${score.queries}`));
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 390);
      await page.waitForFunction(() => {
        const canvas = document.querySelector('canvas');
        return canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some((alpha, index) => index % 4 === 3 && alpha > 0);
      });
      assert.deepEqual(errors, []);
    } finally {
      await close();
    }
  });
});
