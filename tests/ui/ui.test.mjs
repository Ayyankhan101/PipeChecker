// Browser tests of the dashboard (`pipechecker gui`) in headless Chromium: layout, the flow graph, the secret check,
// verdict buttons, the evidence panel and the terminal with its / commands. Each group gets its own real server on a
// throwaway HOME, so verdicts and "open folder" never leak between groups. Waits are on the page, never on sleeps.
import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { after, before, beforeEach, afterEach, describe, it } from 'node:test';
import { chromium } from 'playwright';
import { FLAGGED, WORKFLOWS, startServer } from './harness.mjs';

let browser;
before(async () => {
  browser = await chromium.launch();
});
after(() => browser.close());

// A group of tests on one server and one fresh page each. `errors` collects page errors and console errors.
function group(name, fn, { scheme = 'light', files } = {}) {
  describe(name, () => {
    const t = { srv: null, page: null, errors: [] };
    before(async () => (t.srv = await startServer(files)));
    after(() => t.srv.stop());
    beforeEach(async () => {
      t.errors = [];
      const ctx = await browser.newContext({ viewport: { width: 1366, height: 768 }, colorScheme: scheme });
      t.page = await ctx.newPage();
      t.page.on('pageerror', (e) => t.errors.push(`pageerror: ${e.message}`));
      // the browser logs every 4xx answer as a console error; the page asks for some on purpose
      t.page.on('console', (m) => m.type() === 'error' && !/Failed to load resource/.test(m.text()) && t.errors.push(`console: ${m.text()}`));
      await t.page.goto(t.srv.url);
      await t.page.waitForFunction(() => document.querySelector('#prog').hidden && document.querySelector('#sF').textContent !== '0');
    });
    afterEach(async () => {
      await t.page.context().close();
      assert.deepEqual(t.errors, [], 'the page logged errors');
    });
    fn(t);
  });
}

// ---- helpers -------------------------------------------------------------------------------------------------
const pick = async (page, name) => {
  await page.fill('#q', name);
  await page.click('.frow');
  await page.waitForFunction((n) => document.querySelector('#dName').textContent.includes(n), name.replace('.yml', ''));
};
const flow = (page) =>
  page.waitForFunction(() => document.querySelectorAll('.fn').length > 0).then(() =>
    page.evaluate(() => ({
      nodes: document.querySelectorAll('.fn').length,
      ghost: document.querySelectorAll('.fn.ghost').length,
      error: document.querySelectorAll('.fn.error').length,
      back: document.querySelectorAll('svg .edge.back').length,
      phases: [...document.querySelectorAll('svg .ph')].map((x) => x.textContent),
    })),
  );
const termLines = (page) => page.$$eval('#tb .tl', (e) => e.map((x) => `${x.className.replace('tl ', '')}|${x.textContent}`));
const type = async (page, text) => {
  await page.fill('#tIn', text);
  await page.press('#tIn', 'Enter');
};
// run a terminal line and wait until a line matching `re` appears after it.
// "After it" is decided by marking the lines that exist now, not by counting them: a command started earlier can finish
// while this one runs, and its "running..." line is then removed, which shifts every index and hid the new output
// The flags must travel with the pattern: without them /pipechecker/i was case-sensitive in the page, did not match the
// real output "PipeChecker 0.6.1", and passed only when an unrelated lowercase line (the page's own late auto-run,
// `$ pipechecker missing.yml`) landed after the command. That was the intermittent CI timeout.
const say = async (page, text, re) => {
  await page.evaluate(() => document.querySelectorAll('#tb .tl').forEach((x) => (x.dataset.old = '1')));
  await type(page, text);
  const fresh = (p) => p.$$eval('#tb .tl:not([data-old])', (e) => e.map((x) => `${x.className.replace('tl ', '')}|${x.textContent}`));
  if (re) {
    try {
      await page.waitForFunction(([src, flags]) => [...document.querySelectorAll('#tb .tl:not([data-old])')].some((x) => new RegExp(src, flags).test(x.textContent)), [re.source, re.flags]);
    } catch (e) {
      const state = await page.evaluate(() => ({
        input: document.querySelector('#tIn').value,
        focused: document.activeElement && (document.activeElement.id || document.activeElement.tagName),
        menuHidden: document.querySelector('#tMenu').hidden,
        termHeight: Math.round(document.querySelector('#term').getBoundingClientRect().height),
        lines: [...document.querySelectorAll('#tb .tl')].length,
      }));
      const tail = (await termLines(page)).map((l, i) => `${i}: ${l.slice(0, 110)}`).join('\n');
      throw new Error(`no new line matching ${re} after ${JSON.stringify(text)}; page state ${JSON.stringify(state)}; all lines:\n${tail}\n${e.message}`);
    }
  }
  return fresh(page);
};

// ---- layout --------------------------------------------------------------------------------------------------
for (const scheme of ['light', 'dark']) {
  group(`layout (${scheme})`, (t) => {
    it('fits the window: terminal about 30%, no page scroll, nothing off to the right', async () => {
      const m = await t.page.evaluate(() => ({
        termPct: Math.round((document.querySelector('#term').getBoundingClientRect().height / innerHeight) * 100),
        scrollY: document.documentElement.scrollHeight - innerHeight,
        scrollX: document.documentElement.scrollWidth - innerWidth,
      }));
      assert.ok(m.termPct >= 27 && m.termPct <= 34, `terminal is ${m.termPct}% of the window`);
      assert.ok(m.scrollY <= 0 && m.scrollX <= 0, JSON.stringify(m));
    });

    it('lists the five pipelines, errors first and the clean one last', async () => {
      assert.equal(await t.page.textContent('#sF'), '5');
      const order = await t.page.$$eval('.frow', (r) => r.map((x) => x.dataset.path));
      assert.equal(order.at(-1), 'clean.yml');
    });
  }, { scheme });
}

// ---- notices above the file list ------------------------------------------------------------------------------
const SMALL = 'on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n';
group('notices', (t) => {
  it('say which files are not shown, which could not be read, and that the settings have a mistake', async () => {
    const note = () => t.page.textContent('#note');
    assert.match(await note(), /The settings file has a mistake, so these results use the default settings: .*PC999/);
    assert.match(await note(), /Showing 400 of 405 YAML files\./);
    assert.match(await note(), /1 file could not be read: broken\.yml \(not valid YAML/);
    await t.page.click('#moreBtn');
    await t.page.waitForFunction(() => document.querySelector('#sF').textContent === '403' && document.querySelector('#prog').hidden);
    assert.doesNotMatch(await note(), /Showing/);
    assert.match(await note(), /1 file could not be read/);
    assert.equal(await t.page.locator('.frow').count(), 403);
    assert.equal(await t.page.locator('.frow', { hasText: 'checking' }).count(), 0, 'the added files are checked too');
  });

  it('do not cost a redraw of the whole list for every checked file', async () => {
    await t.page.addInitScript(() => {
      window.draws = 0;
      const draw = Element.prototype.replaceChildren;
      Element.prototype.replaceChildren = function (...nodes) {
        if (this.id === 'files') window.draws++;
        return draw.apply(this, nodes);
      };
    });
    const start = Date.now();
    await t.page.reload();
    await t.page.waitForFunction(() => document.querySelector('#prog').hidden && document.querySelector('#sF').textContent !== '0');
    const most = 10 + (Date.now() - start) / 250;
    const draws = await t.page.evaluate(() => window.draws);
    assert.ok(draws > 0 && draws <= most, `the list was drawn ${draws} times, at most ${Math.floor(most)} expected`);
  });
}, {
  files: {
    '.pipecheckerrc.yml': 'rules:\n  PC999: error\n',
    'broken.yml': 'on: push\njobs: ]\n',
    ...Object.fromEntries(Array.from({ length: 403 }, (_, i) => [`ci/f${String(i).padStart(3, '0')}.yml`, SMALL])),
  },
});

group('a notice stays', (t) => {
  it('when the last answer is about a file that cannot be read as a pipeline', async () => {
    assert.match(await t.page.textContent('#note'), /The settings file has a mistake/);
  });
}, { files: { '.pipecheckerrc.yml': 'rules:\n  PC999: error\n', 'refused.yml': 'on: push\njobs: [a]\n' } });

group('no notices', (t) => {
  it('for a folder with nothing to say', async () => {
    assert.equal(await t.page.isVisible('#note'), false);
    assert.equal(await t.page.textContent('#note'), '');
  });
});

// ---- folder popup --------------------------------------------------------------------------------------------
group('folder popup', (t) => {
  // under 900 px the header wraps, so the header's bottom is no longer the folder button's bottom
  for (const width of [390, 1440]) {
    it(`opens just under the folder button at ${width} px`, async () => {
      await t.page.setViewportSize({ width, height: 844 });
      await t.page.click('#folderBtn');
      const button = await t.page.locator('#folderBtn').boundingBox();
      const popup = await t.page.locator('#pop').boundingBox();
      const gap = popup.y - (button.y + button.height);
      assert.ok(Math.abs(gap) <= 4, `the popup is ${gap} px from the folder button's bottom`);
    });
  }
});

// ---- flow graph ----------------------------------------------------------------------------------------------
group('flow graph', (t) => {
  it('draws the two jobs that missing.yml waits for as ghosts', async () => {
    await pick(t.page, 'missing.yml');
    const f = await flow(t.page);
    assert.equal(f.ghost, 2);
    assert.ok(f.error >= 1);
    assert.ok(f.phases.some((p) => /missing/i.test(p)), f.phases.join(' | '));
  });

  it('draws the circular wait of circular.yml as one back edge', async () => {
    await pick(t.page, 'circular.yml');
    const f = await flow(t.page);
    assert.equal(f.nodes - 1, 3); // three jobs plus the start node
    assert.equal(f.back, 1);
    assert.ok(f.phases.some((p) => /circular/i.test(p)));
  });

  it('shows a clean pipeline with no problem and no ghost', async () => {
    await pick(t.page, 'clean.yml');
    const f = await flow(t.page);
    assert.equal(f.error, 0);
    assert.equal(f.ghost, 0);
  });

  it('filters the problems to one job on click, and shows all again', async () => {
    await pick(t.page, 'circular.yml');
    await flow(t.page);
    const all = await t.page.$$eval('.fr', (r) => r.length);
    await t.page.click('.fn:not(.start):not(.ghost)');
    await t.page.waitForSelector('#rp .note');
    assert.ok((await t.page.$$eval('.fr', (r) => r.length)) < all);
    await t.page.click('#rp .note button');
    await t.page.waitForFunction((n) => document.querySelectorAll('.fr').length === n, all);
  });

  it('switches between the flow and the code', async () => {
    await pick(t.page, 'clean.yml');
    await t.page.click('#vCode');
    await t.page.waitForSelector('#code:not([hidden])');
    assert.ok(await t.page.$eval('#flow', (e) => e.hidden));
    await t.page.click('#vFlow');
    await t.page.waitForSelector('#flow:not([hidden])');
  });
});

// ---- secret check, verdicts, unsure --------------------------------------------------------------------------
group('secret check and verdicts', (t) => {
  const rows = (page) => page.$$eval('.vr .k b', (e) => e.map((x) => x.textContent));

  it('shows each value the old rule looked at, with two verdict buttons', async () => {
    await pick(t.page, 'secrets.yml');
    await t.page.click('#tPass');
    await t.page.waitForSelector('.vr');
    assert.deepEqual((await rows(t.page)).sort(), ['DEPLOY_PASSWORD', 'GITHUB_TOKEN', 'NODE_VERSION', 'RELEASE_COMMIT']);
    assert.equal(await t.page.$$eval('.vr', (r) => r[0].querySelectorAll('.fbtn').length), 2);
  });

  it('tags the two unsure values of unsure.yml', async () => {
    await pick(t.page, 'unsure.yml');
    await t.page.click('#tPass');
    await t.page.waitForSelector('.vr');
    assert.equal(await t.page.$$eval('.vr .tag.unsure', (e) => e.length), 2);
    const out = await say(t.page, '/unsure', /unsure|DB_PASSWORD/);
    assert.ok(out.join('\n').includes('DB_PASSWORD'));
  });

  it('saves a verdict without the value, lets you change your mind, and untags the value', async () => {
    await pick(t.page, 'unsure.yml');
    await t.page.click('#tPass');
    await t.page.waitForSelector('.vr');
    const keys = await rows(t.page);
    const i = keys.indexOf('DB_PASSWORD');
    const click = async (btn) => {
      await t.page.$$eval('.vr', (r, [row, b]) => r[row].querySelectorAll('.fbtn')[b].click(), [i, btn]);
    };
    await click(1); // "Not a secret"
    await t.page.waitForFunction(() => document.querySelectorAll('.vr .fbtn.on').length === 1);
    let recs = readFileSync(t.srv.feedback, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    assert.equal(recs.length, 1);
    assert.equal(recs[0].label, 'not_secret');
    assert.equal(recs[0].key, 'DB_PASSWORD');
    assert.equal(await t.page.$$eval('.vr .tag.unsure', (e) => e.length), 1, 'a labelled value is no longer "unsure"');

    await click(0); // "Real secret": the latest verdict wins
    await t.page.waitForFunction(() => document.querySelector('.vr .fbtn.on')?.textContent.includes('Real'));
    recs = readFileSync(t.srv.feedback, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    assert.equal(recs.at(-1).label, 'secret');

    const text = readFileSync(t.srv.feedback, 'utf8');
    assert.ok(!text.includes('AbCdEfGh1234') && !text.includes('AbCdEfGh'), 'the value is not stored');
    if (process.platform !== 'win32') assert.equal(statSync(t.srv.feedback).mode & 0o777, 0o600);
    assert.ok(recs[0].sparse.length > 0 && recs[0].dense.length === recs[0].n_dense);
    const shown = await say(t.page, '/labels', /\d+ verdicts? \(/);
    assert.ok(shown.join('\n').includes('1 verdict (1 real secret, 0 not secret)'), shown.join('\n'));
  });
});

// ---- why this score, test a value, evidence --------------------------------------------------------------------
group('the brain panels', (t) => {
  it('explains a score character by character in "Why this score"', async () => {
    await t.page.click('#labBtn');
    await t.page.waitForFunction(() => document.querySelector('#lv').value.length > 0);
    const value = await t.page.$eval('#lv', (e) => e.value);
    await t.page.click('#whyBtn');
    await t.page.waitForSelector('.whychars span');
    assert.equal(await t.page.$$eval('.whychars span', (e) => e.length), value.length);
    assert.ok((await t.page.$$eval('.pts b', (e) => e.length)) >= 1);
  });

  it('says what the forest added, not only the network', async () => {
    await t.page.click('#labBtn');
    await t.page.waitForFunction(() => document.querySelector('#lForest').textContent.includes('forest'));
    const text = await t.page.$eval('#lForest', (e) => e.textContent);
    assert.match(text, /Network \d+% · forest \d+% · together \d+%/);
    assert.ok((await t.page.$$eval('#lForest div', (e) => e.length)) >= 6, 'a summary line and five reasons');
  });

  it('opens the evidence with the five-seed table and what we tried that did not ship', async () => {
    await t.page.click('#evBtn');
    await t.page.waitForSelector('#evBody h3');
    const heads = await t.page.$$eval('#evBody h3', (e) => e.map((x) => x.textContent));
    assert.ok(heads.some((h) => h.startsWith('Is it a lucky run')), heads.join(' | '));
    assert.ok(heads.some((h) => /did not ship/i.test(h)), heads.join(' | '));
    assert.ok((await t.page.$$eval('#evBody table', (e) => e.length)) >= 2);
    await t.page.keyboard.press('Escape');
    await t.page.waitForSelector('#evBody', { state: 'hidden' });
  });
});

// ---- terminal ------------------------------------------------------------------------------------------------
group('terminal', (t) => {
  it('"/" opens the prompt with the command menu; typing narrows it; Tab completes', async () => {
    await t.page.keyboard.press('/');
    assert.equal(await t.page.evaluate(() => document.activeElement.id), 'tIn');
    assert.ok((await t.page.$$eval('#tMenu .mi', (e) => e.length)) >= 10); // the page shows at most 14
    await t.page.keyboard.type('fi');
    assert.deepEqual(await t.page.$$eval('#tMenu .mi .mk', (e) => e.map((x) => x.textContent)).then((a) => a.map((x) => x.trim())), ['/file']);
    await t.page.keyboard.press('Tab');
    assert.equal(await t.page.$eval('#tIn', (e) => e.value), '/file ');
  });

  it('/file selects a pipeline and the terminal really runs pipechecker on it', async () => {
    const out = await say(t.page, '/file circular', /PC005/);
    assert.ok(out.some((l) => /^cmd\|\$ pipechecker circular\.yml/.test(l)), out.join('\n'));
    assert.match(await t.page.textContent('#dName'), /circular/);
  });

  it('runs typed pipechecker arguments for real, and a click on a rule code explains it', async () => {
    await say(t.page, '--explain PC006', /PC006/);
    await say(t.page, 'circular.yml', /PC005/);
    const before = (await termLines(t.page)).length;
    await t.page.click('#tb .tl .tok[title^="Explain"] >> nth=0');
    await t.page.waitForFunction(
      (n) => [...document.querySelectorAll('#tb .tl')].slice(n).some((x) => x.classList.contains('cmd') && /--explain PC0\d\d/.test(x.textContent)),
      before,
    );
  });

  it('refuses commands the page must not run, and asks before writing files', async () => {
    const out = await say(t.page, 'gui', /interactive or starts the server/);
    assert.ok(!out.some((l) => /dashboard: http/i.test(l)), 'the gui command must not start another server');
    let asked = '';
    t.page.once('dialog', (d) => {
      asked = d.message();
      d.dismiss();
    });
    await type(t.page, '--init --template node');
    await new Promise((r) => setTimeout(r, 300)); // give a wrongly-run command time to write; the dialog is synchronous
    assert.match(asked, /writes files/);
    assert.equal(readdirSync(t.srv.work).filter((f) => f.startsWith('.pipechecker')).length, 0);
  });

  it('/test and /why show the 64 neurons and never echo the value you typed', async () => {
    await pick(t.page, 'secrets.yml');
    await say(t.page, `/test DEPLOY_PASSWORD ${FLAGGED}`, /./);
    await t.page.waitForSelector('#tb .nrow');
    await say(t.page, `/why DEPLOY_PASSWORD ${FLAGGED}`, /the name moves/);
    const echoes = (await termLines(t.page)).filter((l) => l.startsWith('cmd slash|'));
    assert.ok(echoes.length >= 2);
    for (const e of echoes) assert.ok(!e.includes(FLAGGED.slice(2)), `echo leaks the value: ${e}`);
  });

  it('/open switches folder, refuses a missing one, and switches back', async () => {
    const fixtures = new URL('../fixtures/github', import.meta.url).pathname;
    await say(t.page, `/open ${fixtures}`, /./);
    await t.page.waitForFunction((n) => document.querySelector('#sF').textContent !== n, '5');
    const bad = await say(t.page, '/open /definitely/not/here', /./);
    assert.ok(bad.some((l) => /not|found|exist/i.test(l)), bad.join('\n'));
    await say(t.page, `/open ${t.srv.work}`, /./);
    await t.page.waitForFunction(() => document.querySelector('#sF').textContent === '5');
  });

  it('/theme, /hide, history, /clear and click-to-recall work', async () => {
    await say(t.page, '/theme dark', /./);
    assert.equal(await t.page.evaluate(() => document.documentElement.dataset.theme), 'dark');
    await say(t.page, '/theme light', /./);
    await type(t.page, '/hide');
    await t.page.waitForFunction(() => document.querySelector('#term').getBoundingClientRect().height < 80);
    await t.page.keyboard.press('Escape');
    await t.page.evaluate(() => document.activeElement.blur());
    await t.page.keyboard.press('/');
    await t.page.waitForFunction(() => document.querySelector('#term').getBoundingClientRect().height > 150);
    await t.page.waitForFunction(() => document.activeElement && document.activeElement.id === 'tIn');
    await say(t.page, '/version', /pipechecker/i);
    await t.page.press('#tIn', 'ArrowUp');
    assert.equal(await t.page.$eval('#tIn', (e) => e.value), '/version');
    await say(t.page, '--explain PC011', /PC011/);
    await t.page.click('#tb .tl.cmd >> nth=-1');
    assert.equal(await t.page.$eval('#tIn', (e) => e.value), '--explain PC011');
    await type(t.page, '/clear');
    await t.page.waitForFunction(() => document.querySelectorAll('#tb .tl').length === 0);
  });
});

group('explain a log', (t) => {
  it('explains a pasted gh log without its colour codes, and /why alone opens the panel', async () => {
    await t.page.click('#logBtn');
    await t.page.fill('#logIn', [
      'Lint\tRun cargo clippy\t2026-12-19T19:52:47Z ^[[1m^[[92m  Downloaded^[[0m thiserror v1.0.69',
      'Lint\tRun cargo clippy\t2026-12-19T19:53:04Z ^[[1m^[[91merror^[[0m: could not compile `demo` due to 1 previous error',
      'Lint\tRun cargo clippy\t2026-12-19T19:53:06Z ##[error]Process completed with exit code 101.',
    ].join('\n'));
    await t.page.click('#logGo');
    await t.page.waitForFunction(() => !document.querySelector('#logOut').hidden);
    const out = await t.page.$eval('#logOut', (e) => e.innerText);
    assert.match(out, /build/);
    assert.match(out, /could not compile `demo`/);
    assert.doesNotMatch(out, /thiserror|\^\[\[/);
    assert.match(out, /Next: /);
    await t.page.keyboard.press('Escape');
    await type(t.page, '/why');
    await t.page.waitForFunction(() => document.querySelector('#logDlg').open);
  });
});

// keep the fixture list honest: the tests above name these five files
it('uses the five fixtures it expects', () => {
  assert.deepEqual(Object.keys(WORKFLOWS).sort(), ['circular.yml', 'clean.yml', 'missing.yml', 'secrets.yml', 'unsure.yml']);
  assert.ok(existsSync(new URL('../fixtures/github/circular.yml', import.meta.url)));
});

// ---- CircleCI ------------------------------------------------------------------------------------------------
const circle = (workflows) => `version: 2.1
jobs:
  a:
    docker: [{image: cimg/base:2026.01}]
    steps: [checkout]
  b:
    docker: [{image: cimg/base:2026.01}]
    steps: [checkout]
workflows:
${workflows}`;

group(
  'CircleCI workflows',
  (t) => {
    it('does not call opposite orders in two workflows a circular wait', async () => {
      await pick(t.page, 'opposite.yml');
      const f = await flow(t.page);
      assert.equal(f.back, 0);
      assert.ok(!f.phases.some((p) => /circular/i.test(p)), f.phases.join(' | '));
      assert.equal(await t.page.$$eval('svg .edge', (e) => e.length), 3); // a to b, b to a, and the start
    });

    it('still draws a circular wait inside one workflow', async () => {
      await pick(t.page, 'loop.yml');
      assert.equal((await flow(t.page)).back, 1);
    });
  },
  {
    files: {
      'opposite.yml': circle('  one:\n    jobs: [a, {b: {requires: [a]}}]\n  two:\n    jobs: [b, {a: {requires: [b]}}]\n'),
      'loop.yml': circle('  one:\n    jobs: [{a: {requires: [b]}}, {b: {requires: [a]}}]\n'),
    },
  },
);
