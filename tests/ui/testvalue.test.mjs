// The experiment dialog's "Try it" tab: the small model run live by /api/student, next to the big model's recorded
// answers from /api/distill. Every number the test expects comes from one of those two, so the tab cannot drift.
import assert from 'node:assert/strict';
import { after, afterEach, before, beforeEach, describe, it } from 'node:test';
import { chromium } from 'playwright';
import { startServer } from './harness.mjs';

let browser;
let srv;
let doc;
before(async () => {
  browser = await chromium.launch();
  srv = await startServer();
  doc = await (await fetch(`${srv.url}/api/distill`)).json();
});
after(async () => {
  await browser.close();
  await srv.stop();
});

const LINES = [
  'FAILED tests/test_login.py::test_bad_password - assert 200 == 401\n1 failed, 41 passed',
  'error[E0308]: mismatched types\nerror: could not compile `app` due to previous error',
  'npm ERR! 404 Not Found - GET https://registry.npmjs.org/left-pad-x',
  'hello, how are you?',
];
const NOTE = 'Research experiment: both models missed their quality gates. pipechecker why uses neither.';
const CANNOT = 'Cannot read new text here: its fine-tuned weights were not saved.';

const pct = (v) => (v < 0.005 ? '<1%' : `${Math.round(v * 100)}%`);
const student = async (text) =>
  (await fetch(`${srv.url}/api/student`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text }),
  })).json();
function sayFor({ probabilities: p }) {
  const top = p.indexOf(Math.max(...p));
  const guess = `${doc.kinds[top]} ${pct(p[top])}`;
  return p[top] < doc.student.threshold
    ? `Unsure. Best guess ${guess}, under its ${pct(doc.student.threshold)} bar from validation.`
    : `${guess}: the experiment's answer, not pipechecker why's.`;
}

// One fresh page per test. `errors` collects page errors and console errors; `asked` the /api/student requests.
function group(name, fn, { viewport = { width: 1366, height: 768 }, ...options } = {}) {
  describe(name, () => {
    const t = { page: null, errors: [], asked: 0 };
    beforeEach(async () => {
      t.errors = [];
      t.asked = 0;
      const ctx = await browser.newContext({ viewport, ...options });
      t.page = await ctx.newPage();
      t.page.on('pageerror', (e) => t.errors.push(`pageerror: ${e.message}`));
      t.page.on('console', (m) => m.type() === 'error' && t.errors.push(`console: ${m.text()}`));
      t.page.on('request', (r) => r.url().endsWith('/api/student') && t.asked++);
      await t.page.goto(srv.url);
      await t.page.waitForFunction(() => document.querySelector('#prog').hidden && document.querySelector('#sF').textContent !== '0');
    });
    afterEach(async () => {
      await t.page.context().close();
      assert.deepEqual(t.errors, [], 'the page logged errors');
    });
    fn(t);
  });
}

const open = async (page) => {
  await page.click('#distillBtn');
  await page.waitForSelector('#distill[open] [data-ex]');
};
const openTry = async (page) => {
  await open(page);
  await page.click('#dTabTry', { timeout: 3000 });
};
// a run is over when its sentence is shown and every stage is lit
const settled = (page) =>
  page.waitForFunction(
    () =>
      document.querySelector('#trySay').textContent &&
      [...document.querySelectorAll('#useView [data-reveal]')].every((x) => x.classList.contains('lit')),
    null,
    { timeout: 5000 },
  );
const run = async (page, text) => {
  await page.fill('#tryText', text);
  await page.press('#tryText', 'Enter');
  await settled(page);
};
const chip = (page, i) => page.locator('#tryChips button').nth(i).click();
const bars = (page, of) => page.$$eval(`#tryBody [data-bars="${of}"] .dbv`, (e) => e.map((x) => x.textContent));
const widths = (page) => page.$$eval('#tryBody [data-bars="live"] i', (e) => e.map((x) => x.style.width));
const dots = (page) =>
  page.$$eval('#trySlots rect.lit', (e) => e.map((x) => [Number(x.getAttribute('x')), Number(x.getAttribute('y'))]));
const units = (page) => page.$$eval('#tryHidden circle', (e) => e.map((x) => Number(x.getAttribute('fill-opacity'))));
const say = (page) => page.textContent('#trySay');
const attr = (page, selector, name) => page.getAttribute(selector, name);
const focused = (page) => page.evaluate(() => document.activeElement.id);
const assertCleared = async (page, what) => {
  assert.deepEqual(await dots(page), [], `${what}: slots`);
  assert.deepEqual(await units(page), Array(128).fill(0), `${what}: hidden units`);
  assert.ok((await widths(page)).every((w) => w === '0%'), `${what}: bar fills`);
  assert.ok((await bars(page, 'live')).every((v) => v === '–'), `${what}: bar numbers`);
};
const mutations = (page, selector, ms) =>
  page.evaluate(
    ([selector, ms]) =>
      new Promise((done) => {
        let n = 0;
        const watch = new MutationObserver((m) => (n += m.length));
        watch.observe(document.querySelector(selector), { subtree: true, attributes: true, childList: true, characterData: true });
        setTimeout(() => {
          n += watch.takeRecords().length;
          watch.disconnect();
          done(n);
        }, ms);
      }),
    [selector, ms],
  );

group('try it tab', (t) => {
  it('explanation is the default tab and is unchanged', async () => {
    await open(t.page);
    assert.deepEqual(await t.page.locator('#dTabs [role=tab]').allTextContents(), ['Explanation', 'Try it']);
    const atEnd = () => t.page.$eval('#distill .dx', (x) => x.scrollHeight - x.clientHeight - x.scrollTop <= 1);
    const check = async () => {
      assert.equal(await attr(t.page, '#dTabExplain', 'aria-selected'), 'true');
      assert.equal(await attr(t.page, '#dTabTry', 'aria-selected'), 'false');
      assert.ok(await t.page.isVisible('#distillBody'));
      assert.ok(await t.page.isHidden('#tryBody'));
      assert.ok(await t.page.isVisible('#distill .dflow'));
      assert.ok(await atEnd(), 'the excerpt is not shown at its end');
    };
    await check();
    await t.page.click('#dTabTry');
    assert.ok(await t.page.isHidden('#distillBody'));
    assert.ok(await t.page.isVisible('#tryBody'));
    await t.page.click('#dTabExplain');
    await check();
    await t.page.click('#dTabTry');
    await t.page.keyboard.press('Escape');
    await open(t.page);
    await check();
  });

  it('a typed line runs the small model', async () => {
    await openTry(t.page);
    await run(t.page, LINES[0]);
    const r = await student(LINES[0]);
    assert.deepEqual(await bars(t.page, 'live'), r.probabilities.map(pct));
    assert.deepEqual(await dots(t.page), r.features.map((i) => [i % 128, Math.floor(i / 128)]));
    const shown = await units(t.page);
    assert.equal(shown.length, 128);
    shown.forEach((o, i) => assert.ok(Math.abs(o - Math.min(1, r.hidden[i] / 0.8)) < 1e-6, `unit ${i}: ${o}`));
    assert.equal(await say(t.page), sayFor(r));
    assert.ok((await t.page.textContent('#useView')).includes(`${r.features.length} lit`));
    assert.equal(await attr(t.page, '#trySay', 'aria-live'), 'polite');
    const dot = await t.page.locator('#trySlots rect.lit').first().boundingBox();
    assert.ok(dot.width >= 3 && dot.height >= 3, `dots too small to see: ${JSON.stringify(dot)}`);
  });

  it('changing the value changes the dots and the bars', async () => {
    await openTry(t.page);
    await run(t.page, LINES[0]);
    const before = [await dots(t.page), await units(t.page), await bars(t.page, 'live')];
    await run(t.page, LINES[1]);
    const after = [await dots(t.page), await units(t.page), await bars(t.page, 'live')];
    before.forEach((value, i) => assert.notDeepEqual(after[i], value));
  });

  it('the big model never answers typed text', async () => {
    await openTry(t.page);
    const never = async () => {
      assert.equal(await t.page.locator('#tryBody [data-bars=big]').count(), 0);
      const text = await t.page.textContent('#tryBig');
      for (const part of [CANNOT, `${doc.teacher.layers} layers`, doc.teacher.parameters.toLocaleString('en-US')])
        assert.ok(text.includes(part), `the big model part lacks: ${part}`);
      assert.ok(await t.page.$eval('#tryBig svg', (x) => Number(getComputedStyle(x).opacity) < 0.6), 'not dimmed');
      assert.ok(await t.page.isVisible('#tryNote'));
    };
    await never();
    await run(t.page, 'the build failed with a network timeout');
    await never();
    for (const [i, line] of LINES.entries()) {
      await chip(t.page, i);
      await settled(t.page);
      assert.equal(await t.page.inputValue('#tryText'), line);
      await never();
    }
  });

  it('a recorded log shows the recorded big answer, and the live small answer equals the recorded one', async () => {
    await openTry(t.page);
    const buttons = t.page.locator('#tryRecorded [data-rec]');
    assert.deepEqual(await buttons.evaluateAll((e) => e.map((x) => [x.dataset.rec, x.textContent])), doc.examples.map((e) => [e.id, e.project]));
    for (const e of doc.examples) {
      const sent = t.page.waitForRequest((r) => r.url().endsWith('/api/student'), { timeout: 5000 });
      await t.page.click(`#tryRecorded [data-rec="${e.id}"]`);
      const { text } = (await sent).postDataJSON();
      assert.equal(text, e.excerpt, 'the excerpt must be sent unchanged');
      await settled(t.page);
      assert.equal(await t.page.inputValue('#tryText'), e.excerpt);
      assert.ok(await t.page.$eval('#tryText', (x) => x.scrollHeight - x.clientHeight - x.scrollTop <= 1), 'not at its end');
      const r = await student(text);
      r.probabilities.forEach((p, i) => assert.ok(Math.abs(p - e.student[i]) < 1e-4, `${e.id} ${i}: ${p} ${e.student[i]}`));
      assert.deepEqual(await bars(t.page, 'live'), r.probabilities.map(pct), e.id);
      assert.deepEqual(await bars(t.page, 'big'), e.teacher.map(pct), e.id);
      const big = await t.page.textContent('#tryBig');
      assert.ok(big.includes(`Recorded answer, mean of ${doc.teacher.seeds} runs`), big);
      assert.equal(big.includes('It was trained on this log.'), e.group === 'training', e.id);
      assert.ok(!big.includes(CANNOT), e.id);
    }
  });

  it('editing a recorded log removes the big answer', async () => {
    await openTry(t.page);
    await t.page.click(`#tryRecorded [data-rec="${doc.examples[0].id}"]`);
    await settled(t.page);
    await t.page.focus('#tryText');
    await t.page.keyboard.type('x');
    assert.equal(await t.page.locator('#tryBody [data-bars=big]').count(), 0);
    assert.ok((await t.page.textContent('#tryBig')).includes(CANNOT));
    // the small model has not read the edited text: nothing of its last answer may stay on screen
    const unrun = async (what) => {
      await assertCleared(t.page, what);
      assert.equal(await say(t.page), '', what);
      assert.equal(await t.page.textContent('#tryLit'), '– lit by this text', what);
    };
    await unrun('after an edit');
    await t.page.keyboard.press('Backspace');
    assert.deepEqual(await bars(t.page, 'big'), doc.examples[0].teacher.map(pct));
    // a reply still on its way when the box is edited is not painted
    await t.page.route('**/api/student', async (r) => {
      await new Promise((done) => setTimeout(done, 600));
      await r.continue();
    });
    const late = t.page.waitForResponse((r) => r.url().endsWith('/api/student'));
    await chip(t.page, 0);
    await t.page.focus('#tryText');
    await t.page.keyboard.type('y');
    await late;
    await t.page.waitForTimeout(900);
    await unrun('a late reply');
  });

  it('nothing to count, too long and server errors clear the drawing', async () => {
    await openTry(t.page);
    await run(t.page, LINES[0]);
    // one character gives the model neither a word nor a three-character group
    await run(t.page, '!');
    assert.equal(await say(t.page), 'Nothing to count in that text.');
    await assertCleared(t.page, 'nothing to count');

    await run(t.page, 'é'.repeat(4000));
    assert.equal(t.asked, 3, '4,000 characters must be sent');
    assert.equal((await bars(t.page, 'live'))[0].endsWith('%'), true);
    await run(t.page, '😀'.repeat(4001));
    assert.equal(await say(t.page), 'More than 4,000 characters. Shorten the text.');
    assert.equal(t.asked, 3, 'over 4,000 characters must not be sent');
    await assertCleared(t.page, 'too long');

    await run(t.page, LINES[0]);
    await t.page.route('**/api/student', (r) => r.fulfill({ status: 500, json: { error: 'the model fell over' } }));
    await run(t.page, LINES[1]);
    assert.equal(await say(t.page), 'the model fell over');
    await assertCleared(t.page, 'server error');
    t.errors = t.errors.filter((e) => !e.includes('status of 500'));
  });

  it('HTML in the input stays text', async () => {
    await openTry(t.page);
    const html = '<img src=x onerror="window.pwned=1"><b id=injected>failed</b>';
    const stays = async () => {
      assert.equal(await t.page.locator('#distill img, #injected').count(), 0);
      assert.equal(await t.page.evaluate(() => window.pwned), undefined);
    };
    await run(t.page, html);
    assert.equal(await t.page.inputValue('#tryText'), html);
    await stays();
    await t.page.route('**/api/student', (r) => r.fulfill({ status: 500, json: { error: html } }));
    await run(t.page, html);
    assert.equal(await say(t.page), html);
    await stays();
    t.errors = t.errors.filter((e) => !e.includes('status of 500'));
  });

  it('a second run during the animation leaves no stale stage', async () => {
    await openTry(t.page);
    await chip(t.page, 0);
    await t.page.waitForFunction(() => document.querySelector('#trySlots rect.lit'));
    await chip(t.page, 1);
    await settled(t.page);
    await t.page.waitForTimeout(900);
    const r = await student(LINES[1]);
    assert.deepEqual(await bars(t.page, 'live'), r.probabilities.map(pct));
    assert.equal((await dots(t.page)).length, r.features.length);
    assert.equal(await say(t.page), sayFor(r));
    assert.ok(await t.page.$$eval('#useView [data-reveal]', (e) => e.every((x) => x.classList.contains('lit') && !x.classList.contains('now'))));
  });

  it('a late reply to an older request paints nothing', async () => {
    await openTry(t.page);
    let n = 0;
    await t.page.route('**/api/student', async (r) => {
      if (n++ === 0) await new Promise((done) => setTimeout(done, 1200));
      await r.continue();
    });
    const late = t.page.waitForResponse((r) => r.url().endsWith('/api/student') && r.request().postDataJSON().text === LINES[0]);
    await chip(t.page, 0);
    await chip(t.page, 1);
    await settled(t.page);
    await late;
    await t.page.waitForTimeout(300);
    const r = await student(LINES[1]);
    assert.deepEqual(await bars(t.page, 'live'), r.probabilities.map(pct));
    assert.equal(await say(t.page), sayFor(r));
  });

  it('the gate line is visible in both modes', async () => {
    await openTry(t.page);
    const line = async () => {
      assert.ok(await t.page.isVisible('#tryNote'));
      assert.equal(await t.page.textContent('#tryNote'), NOTE);
    };
    await line();
    assert.equal(await attr(t.page, '#tryUse', 'aria-selected'), 'true');
    assert.ok(await t.page.isVisible('#useView'));
    await t.page.click('#tryTeach');
    await line();
    assert.equal(await attr(t.page, '#tryTeach', 'aria-selected'), 'true');
    assert.ok(await t.page.isHidden('#useView'));
    const credit = await t.page.textContent('#trySource');
    for (const part of [doc.source.title, ...doc.source.creators, doc.source.doi, doc.source.license, doc.source.changes])
      assert.ok(credit.includes(part), part);
    assert.ok(await t.page.isVisible('#trySource'));
  });

  it('a low confidence says unsure', async () => {
    await openTry(t.page);
    await chip(t.page, 3);
    await settled(t.page);
    const r = await student(LINES[3]);
    assert.ok(Math.max(...r.probabilities) < doc.student.threshold, 'this line no longer scores low: pick another');
    assert.equal(await say(t.page), sayFor(r));
    assert.match(await say(t.page), /^Unsure\. Best guess /);
  });

  it('closing the dialog stops the timers', async () => {
    await open(t.page);
    await t.page.click('#dReplay');
    await t.page.keyboard.press('Escape');
    await t.page.waitForSelector('#distill', { state: 'hidden' });
    assert.equal(await mutations(t.page, '#distillBody', 2500), 0, 'the explanation went on replaying');

    await openTry(t.page);
    for (const close of [() => t.page.keyboard.press('Escape'), () => t.page.click('#distill [data-close]')]) {
      if (!(await t.page.isVisible('#distill'))) await openTry(t.page);
      await chip(t.page, 0);
      await t.page.waitForFunction(() => document.querySelector('#trySlots rect.lit') && document.querySelector('#useView [data-reveal]:not(.lit)'));
      await close();
      await t.page.waitForSelector('#distill', { state: 'hidden' });
      await t.page.waitForTimeout(100); // the close event comes after the dialog is hidden
      assert.equal(await mutations(t.page, '#tryBody', 1200), 0, 'the drawing went on animating');
    }
  });

  it('arrow keys switch tabs, Enter runs, Shift+Enter does not', async () => {
    await open(t.page);
    await t.page.focus('#dTabExplain');
    await t.page.keyboard.press('ArrowRight');
    assert.equal(await focused(t.page), 'dTabTry');
    assert.equal(await attr(t.page, '#dTabTry', 'aria-selected'), 'true');
    assert.ok(await t.page.isVisible('#tryBody'));
    await t.page.keyboard.press('ArrowRight');
    assert.equal(await focused(t.page), 'dTabExplain', 'the arrows wrap around');
    await t.page.keyboard.press('ArrowLeft');
    assert.equal(await focused(t.page), 'dTabTry');
    assert.equal(await attr(t.page, '#dTabExplain', 'tabindex'), '-1');

    await t.page.focus('#tryUse');
    await t.page.keyboard.press('ArrowRight');
    assert.equal(await focused(t.page), 'tryTeach');
    assert.ok(await t.page.isHidden('#useView'));
    await t.page.keyboard.press('ArrowLeft');
    assert.equal(await focused(t.page), 'tryUse');
    assert.ok(await t.page.isVisible('#useView'));

    await t.page.focus('#tryText');
    await t.page.keyboard.type('npm ERR!');
    await t.page.keyboard.press('Shift+Enter');
    assert.equal(await t.page.inputValue('#tryText'), 'npm ERR!\n');
    await t.page.$eval('#tryText', (x) => x.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true })));
    await t.page.waitForTimeout(200);
    assert.equal(t.asked, 0);
    await t.page.keyboard.press('Enter');
    await settled(t.page);
    assert.equal(t.asked, 1);
    assert.equal(await t.page.inputValue('#tryText'), 'npm ERR!\n', 'Enter must not add a line');
    await t.page.click('#tryRun');
    await settled(t.page);
    assert.equal(t.asked, 2);
  });
});

group('try it tab, reduced motion', (t) => {
  it('reduced motion shows every stage at once', async () => {
    await openTry(t.page);
    await t.page.evaluate(() => {
      window.dimmed = 0;
      new MutationObserver(() => (window.dimmed += document.querySelectorAll('#useView [data-reveal]:not(.lit)').length)).observe(
        document.querySelector('#useView'),
        { subtree: true, attributes: true, childList: true },
      );
    });
    await chip(t.page, 0);
    await settled(t.page);
    assert.equal(await t.page.evaluate(() => window.dimmed), 0);
  });
}, { reducedMotion: 'reduce' });

group('try it tab, sizes', (t) => {
  it('no horizontal overflow at 390 px; input and answers fit at 1440x900', async () => {
    await openTry(t.page);
    const overflow = () =>
      t.page.evaluate(() => {
        const body = document.querySelector('#tryBody');
        const edge = body.getBoundingClientRect().right;
        const out = [...body.querySelectorAll('*')]
          .filter((x) => x.getBoundingClientRect().right > edge + 0.5)
          .map((x) => `${x.tagName}.${x.getAttribute('class')}#${x.id}`);
        return { page: document.documentElement.scrollWidth - innerWidth, body: body.scrollWidth - body.clientWidth, out };
      });
    const narrow = async (what) => {
      const wide = await overflow();
      assert.ok(wide.page <= 0 && wide.body <= 0 && !wide.out.length, `${what}: ${JSON.stringify(wide)}`);
    };
    await narrow('before a run');
    for (const e of doc.examples) {
      await t.page.click(`#tryRecorded [data-rec="${e.id}"]`);
      await settled(t.page);
      await narrow(e.id);
    }
    await chip(t.page, 3);
    await settled(t.page);
    await narrow('unsure');

    await t.page.setViewportSize({ width: 1440, height: 900 });
    const fits = async (what) => {
      const low = await t.page.evaluate(() => {
        const body = document.querySelector('#tryBody');
        body.scrollTop = 0;
        const end = body.getBoundingClientRect().bottom;
        return ['#tryText', '#trySlots', '#tryHidden', '#tryAnswer', '#trySay', '#tryBig']
          .map((s) => [s, Math.round(document.querySelector(s).getBoundingClientRect().bottom - end)])
          .filter(([, over]) => over > 0);
      });
      assert.deepEqual(low, [], `${what}: below the fold by these pixels`);
    };
    await fits('a typed line');
    for (const e of doc.examples) {
      await t.page.click(`#tryRecorded [data-rec="${e.id}"]`);
      await settled(t.page);
      await fits(e.id);
    }
  });
}, { viewport: { width: 390, height: 844 } });
