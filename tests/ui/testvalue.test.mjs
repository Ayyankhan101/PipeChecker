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
const NOTE = 'Research experiment: neither model passed its quality check. pipechecker why uses neither.';
const CANNOT = 'Cannot read new text here: its learned numbers were not saved.';

const pct = (v) => (v < 0.005 ? '<1%' : `${Math.round(v * 100)}%`);
const student = async (text) =>
  (await fetch(`${srv.url}/api/student`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text }),
  })).json();
function sayFor({ probabilities: p }) {
  const top = p.indexOf(Math.max(...p));
  const guess = `${doc.kinds[top]}, ${pct(p[top])}`;
  return p[top] < doc.student.threshold
    ? `Not sure. Best guess: ${guess}. It answers only at ${pct(doc.student.threshold)} or more.`
    : `Answer: ${guess}. This is the experiment, not pipechecker why.`;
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
// what the slot drawing says it shows: a number only for text that was counted, words for text that was not (n is '–')
const counted = async (page, n, what) => {
  const slots = doc.student.layers[0].toLocaleString('en-US');
  const [line, label] = n === '–' ? ['none counted yet', 'No clues counted yet'] : [`${n} found in your text`, `${n} of ${slots} clue slots filled`];
  assert.equal(await page.textContent('#tryLit'), line, what);
  assert.equal(await page.getAttribute('#trySlots', 'aria-label'), label, what);
};
const attr =(page, selector, name) => page.getAttribute(selector, name);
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

  it('with no text counted, neither the screen nor a screen reader shows a bare dash for the clue count', async () => {
    await openTry(t.page);
    const check = async (what) => {
      assert.equal(await t.page.textContent('#tryLit'), 'none counted yet', what);
      assert.equal(await attr(t.page, '#trySlots', 'aria-label'), 'No clues counted yet', what);
      assert.ok(!(await t.page.$eval('#trySlots', (x) => x.closest('.dnode').textContent)).includes('–'), `${what}: a dash on the screen`);
    };
    await check('before a run');
    await run(t.page, LINES[0]);
    assert.notEqual(await t.page.textContent('#tryLit'), 'none counted yet', 'a counted text must show its count');
    await t.page.focus('#tryText');
    await t.page.keyboard.type('x');
    await check('after an edit');
    // what counts as a clue is the drawing's tooltip: as a line under the count it pushed the big model below the fold
    assert.equal(await t.page.textContent('#trySlots > title'), 'every word, word pair and 3-character piece counts');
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
    assert.ok((await t.page.textContent('#useView')).includes(`${r.features.length} found in your text`));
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
      for (const part of [CANNOT, `${doc.teacher.layers} layers`, `about ${Math.round(doc.teacher.parameters / 1e6)} million learned numbers`])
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
      assert.ok(big.includes(`Recorded answer, average of ${doc.teacher.seeds} runs`), big);
      assert.equal(
        await t.page.textContent('#tryTrained'),
        e.group === 'training' ? 'Both models were trained on this log.' : 'Neither model was trained on this log.',
        e.id,
      );
      assert.ok(!big.includes(CANNOT), e.id);
    }
  });

  it('a recorded log with `nl` lines says they are in the original', async () => {
    await openTry(t.page);
    const note = () => t.page.textContent('#tryNl', { timeout: 3000 });
    const has = (e) => e.excerpt.split('\n').includes('nl');
    assert.ok(doc.examples.some(has) && !doc.examples.every(has), 'both cases must be on offer');
    assert.equal(await note(), '');
    for (const e of doc.examples) {
      await t.page.click(`#tryRecorded [data-rec="${e.id}"]`);
      await settled(t.page);
      assert.equal(await note(), has(e) ? 'nl lines are in the original log.' : '', e.id);
    }
    // edited text is no longer the recorded log
    await t.page.click(`#tryRecorded [data-rec="${doc.examples.find(has).id}"]`);
    await t.page.focus('#tryText');
    await t.page.keyboard.type('x');
    assert.equal(await note(), '', 'after an edit');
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
      await counted(t.page, '–', what);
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
    await counted(t.page, '–', 'before any run');
    await run(t.page, LINES[0]);
    // one character gives the model neither a word nor a three-character group
    await run(t.page, '!');
    assert.equal(await say(t.page), 'No clues found in that text.');
    await assertCleared(t.page, 'nothing to count');
    await counted(t.page, 0, 'nothing to count');

    await run(t.page, 'é'.repeat(4000));
    assert.equal(t.asked, 3, '4,000 characters must be sent');
    assert.equal((await bars(t.page, 'live'))[0].endsWith('%'), true);
    await run(t.page, '😀'.repeat(4001));
    assert.equal(await say(t.page), 'More than 4,000 characters. Shorten the text.');
    assert.equal(t.asked, 3, 'over 4,000 characters must not be sent');
    await assertCleared(t.page, 'too long');
    await counted(t.page, '–', 'too long');

    await run(t.page, LINES[0]);
    await t.page.route('**/api/student', (r) => r.fulfill({ status: 500, json: { error: 'the model fell over' } }));
    await run(t.page, LINES[1]);
    assert.equal(await say(t.page), 'the model fell over');
    await assertCleared(t.page, 'server error');
    await counted(t.page, '–', 'server error');
    t.errors = t.errors.filter((e) => !e.includes('status of 500'));

    await t.page.unroute('**/api/student');
    await run(t.page, LINES[0]);
    await run(t.page, '');
    await counted(t.page, '–', 'an empty box');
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
    assert.match(await say(t.page), /^Not sure\. Best guess: /);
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

  it('reopening after a close in the middle of a replay shows every step', async () => {
    await open(t.page);
    await t.page.click('#dReplay');
    await t.page.keyboard.press('Escape');
    await t.page.waitForSelector('#distill', { state: 'hidden' });
    await open(t.page);
    const left = await t.page.$$eval('#distill [data-stage]', (e) =>
      e.filter((x) => !x.classList.contains('lit') || x.classList.contains('now')).length,
    );
    assert.equal(left, 0, 'stages still dimmed or highlighted');
    assert.equal(await t.page.textContent('#dSay'), 'All 6 steps are shown. Replay or Step walks through them.');
    await t.page.click('#dStep');
    assert.match(await t.page.textContent('#dSay'), /^Step 1 of 6/);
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
    // Safari sends the Enter that ends an IME composition with isComposing false and keyCode 229
    await t.page.$eval('#tryText', (x) => x.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true })));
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

const narrow = async (page, what) => {
  const wide = await page.evaluate(() => {
    const body = document.querySelector('#tryBody');
    const edge = body.getBoundingClientRect().right;
    const out = [...body.querySelectorAll('*')]
      .filter((x) => x.getBoundingClientRect().right > edge + 0.5)
      .map((x) => `${x.tagName}.${x.getAttribute('class')}#${x.id}`);
    return { page: document.documentElement.scrollWidth - innerWidth, body: body.scrollWidth - body.clientWidth, out };
  });
  assert.ok(wide.page <= 0 && wide.body <= 0 && !wide.out.length, `${what}: ${JSON.stringify(wide)}`);
};

group('try it tab, sizes', (t) => {
  it('no horizontal overflow at 390 px; input and answers fit at 1440x900', async () => {
    await openTry(t.page);
    await narrow(t.page, 'before a run');
    for (const e of doc.examples) {
      await t.page.click(`#tryRecorded [data-rec="${e.id}"]`);
      await settled(t.page);
      await narrow(t.page, e.id);
    }
    await chip(t.page, 3);
    await settled(t.page);
    await narrow(t.page, 'unsure');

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

// "Teach it": a toy of the distillation step, all arithmetic in the page. Numbers on screen are either a recorded
// teacher answer from /api/distill or the user's own sliders.
const CAPTION =
  'Training is the only time the big model passes anything to the small one. This is a toy: 8 numbers you can watch ' +
  'stand in for the small model. The mismatch score is the one used in training, without extra weight for rare kinds. ' +
  "First slider: how much the expected answer counts. Second slider: how much the big model's answer is made less certain.";
const NOTHING = 'The big model counts for nothing and there is no expected answer: nothing to learn.';
const ROW = '#teachView [data-kind]';
const FLAT = Array(8).fill(0.125);

const softened = (p, T) => {
  const r = p.map((v) => v ** (1 / T));
  const sum = r.reduce((a, b) => a + b, 0);
  return r.map((v) => v / sum);
};
const softmax = (z) => softened(z.map(Math.exp), 1);
const near = (got, want, within, what) =>
  want.forEach((w, i) => assert.ok(Math.abs(got[i] - w) < within, `${what}, kind ${i}: ${got[i]} is not ${w}`));

const openTeach = async (page) => {
  await openTry(page);
  await page.click('#tryTeach', { timeout: 3000 });
};
const preset = (page, id) => page.click(`#tPresets [data-preset="${id}"]`, { timeout: 3000 });
const slider = (page, i) => page.locator(`${ROW} input`).nth(i);
const setValue = (locator, value) =>
  locator.evaluate((x, v) => {
    x.value = v;
    x.dispatchEvent(new Event('input', { bubbles: true }));
  }, value);
// cell is tsay (big model), tsoft (softened) or ttoy: the percentages shown, and the exact shares the bars are drawn with
const texts = (page, cell) => page.$$eval(`${ROW} .${cell} .tv`, (e) => e.map((x) => x.textContent));
const shares = (page, cell) => page.$$eval(`${ROW} .${cell} i`, (e) => e.map((x) => parseFloat(x.style.width) / 100));
const loss = async (page) => Number(await page.textContent('#tLoss', { timeout: 3000 }));
const teaching = (page) => page.$eval('#teachView', (x) => x.classList.contains('teaching'));
const taught = (page) =>
  page.waitForFunction(() => !document.querySelector('#teachView').classList.contains('teaching'), null, { timeout: 20000 });
const teach = async (page) => {
  await page.click('#tTeach', { timeout: 3000 });
  await taught(page);
};

group('teach it', (t) => {
  it('the view shows the three columns, the controls and the caption', async () => {
    await openTeach(t.page);
    const all = (selector) => t.page.locator(selector).allTextContents();
    assert.deepEqual(await all('#teachView [role=columnheader] b'), ["1 Big model's answer", '2 Made less certain', '3 Practice model']);
    // the practice model does not learn column 2 as it stands: its own answer is softened the same way before the mismatch score compares them
    assert.deepEqual(await all('#teachView [role=columnheader].ttoy small'), ['compared with 2, softened the same way']);
    const arrows = await t.page.$$eval('#teachView .tlink', (e) => e.map((x) => getComputedStyle(x).fill));
    const amber = await t.page.$eval('#teachView', (x) => {
      const probe = x.appendChild(document.createElement('i'));
      probe.style.color = 'var(--warn)';
      const colour = getComputedStyle(probe).color;
      probe.remove();
      return colour;
    });
    assert.deepEqual(arrows, [amber, amber], 'two amber arrows');
    assert.deepEqual(await all(`${ROW} [role=rowheader]`), doc.kinds);
    const sliders = await t.page.$$eval(`${ROW} input`, (e) => e.map((x) => [x.type, x.min, x.max, x.step, x.getAttribute('aria-label')]));
    assert.deepEqual(sliders, doc.kinds.map((k) => ['range', '0', '100', 'any', k]));
    assert.equal(await t.page.textContent('#teachView .tcap'), CAPTION);
    assert.ok((await t.page.textContent('#teachView .tctl')).includes('Expected answer (chosen by an AI in the examples)'));
    assert.deepEqual(await all('#tLabel option'), [...doc.kinds, 'none (a log with no expected answer)']);
    const range = (id) => t.page.$eval(id, (x) => [x.min, x.max, x.step, Number(x.value)]);
    assert.deepEqual(await range('#tA'), ['0', '1', '0.05', doc.student.a]);
    assert.deepEqual(await range('#tT'), ['1', '5', '0.5', doc.student.temperature]);
    assert.ok(await t.page.isVisible('#trySource'), 'the LogChunks credit');

    // the sliders work from the keyboard
    const before = await slider(t.page, 0).inputValue();
    await slider(t.page, 0).press('ArrowRight');
    assert.ok(Number(await slider(t.page, 0).inputValue()) > Number(before));
    assert.equal(await t.page.textContent('#tSource'), 'your numbers');
  });

  it('the practice model column says what it is compared with, and changes at label weight 1', async () => {
    await openTeach(t.page);
    const sub = () => t.page.textContent('#teachView [role=columnheader].ttoy small');
    assert.equal(await sub(), 'compared with 2, softened the same way');
    await t.page.press('#tA', 'ArrowLeft');
    assert.equal(await sub(), 'compared with 2, softened the same way', 'below 1');
    await t.page.press('#tA', 'End');
    assert.equal(await sub(), 'only the expected answer counts now', 'at 1');
    await t.page.press('#tA', 'ArrowLeft');
    assert.equal(await sub(), 'compared with 2, softened the same way', 'back below 1');
    await t.page.press('#tA', 'End');
    await t.page.click('#tReset');
    assert.equal(await sub(), 'only the expected answer counts now', 'Reset keeps the setting');
  });

  it('the label weight slider keeps its width while it is dragged, and shows the number alone', async () => {
    await t.page.setViewportSize({ width: 1440, height: 900 });
    await openTeach(t.page);
    const width = async () => (await t.page.locator('#tA').boundingBox()).width;
    await setValue(t.page.locator('#tA'), 0.85);
    assert.equal(await t.page.textContent('#tAv'), '0.85');
    const at85 = await width();
    await setValue(t.page.locator('#tA'), 0.9);
    assert.equal(await t.page.textContent('#tAv'), '0.9');
    const at90 = await width();
    assert.ok(at85 >= 100, `the slider is only ${at85} px wide`);
    assert.equal(at90, at85, 'the slider changed width when its number did');
    await setValue(t.page.locator('#tT'), 4.5);
    assert.equal(await t.page.textContent('#tTv'), '4.5');
    assert.ok((await t.page.locator('#tT').boundingBox()).width >= 100, 'the softness slider is too narrow');
  });

  it('softened bars follow p^(1/T)', async () => {
    await openTeach(t.page);
    for (const e of doc.examples) {
      near(await t.page.evaluate((p) => tSoft(p, 2), e.teacher), e.soft, 1e-4, `tSoft ${e.id}`);
      await preset(t.page, e.id);
      const want = softened(e.teacher, doc.student.temperature);
      near(await shares(t.page, 'tsoft'), want, 1e-4, e.id);
      assert.deepEqual(await texts(t.page, 'tsoft'), want.map(pct), e.id);
    }
    const raw = [30, 0, 5, 10, 80, 40, 1, 2];
    for (const [i, v] of raw.entries()) await setValue(slider(t.page, i), v);
    const p = raw.map((v) => Math.max(v / 168, 1e-9));
    await t.page.press('#tT', 'Home');
    assert.deepEqual(await texts(t.page, 'tsay'), p.map(pct));
    near(await shares(t.page, 'tsoft'), p, 1e-4, 'T = 1 leaves the shares alone');
    assert.deepEqual(await texts(t.page, 'tsoft'), p.map(pct));
    await t.page.press('#tT', 'End');
    assert.equal(await t.page.inputValue('#tT'), '5');
    near(await shares(t.page, 'tsoft'), softened(p, 5), 1e-4, 'T = 5');
  });

  it('the step follows the loss', async () => {
    await openTeach(t.page);
    const r = await t.page.evaluate(() => {
      const p = tProbs([5, 60, 0, 10, 80, 3, 1, 20]);
      let worst = 0;
      for (const label of [null, 4, 2])
        for (const a of [0, 0.5, 0.8, 1])
          for (const T of [1, 2, 5]) {
            const z = [0.3, -1.2, 0.7, 0, 2, -0.5, 1.1, -2];
            const o = { label, a, T };
            const stepped = tStep(z, p, { ...o, lr: 1 });
            z.forEach((v, i) => {
              const at = (d) => tLoss(z.map((x, k) => (k === i ? x + d : x)), p, o);
              worst = Math.max(worst, Math.abs(v - stepped[i] - (at(1e-5) - at(-1e-5)) / 2e-5));
            });
          }
      return { worst, none: tProbs([0, 0, 0, 0, 0, 0, 0, 0]), one: tProbs([7, 0, 0, 0, 0, 0, 0, 0]) };
    });
    assert.ok(r.worst < 1e-4, `the step is off the gradient by ${r.worst}`);
    assert.deepEqual(r.none, FLAT, 'all zero is uniform');
    assert.deepEqual(r.one, [1, ...Array(7).fill(1e-9)]);
  });

  it('a share of exactly 0 adds nothing to the loss', async () => {
    await openTeach(t.page);
    // with a one-hot answer and a flat toy the loss is ln 8; 0 × log 0 in the other seven terms would make it NaN
    const got = await t.page.evaluate(() => tLoss(Array(8).fill(0), [1, 0, 0, 0, 0, 0, 0, 0], { label: null, a: 0, T: 1 }));
    assert.ok(Math.abs(got - Math.log(8)) < 1e-12, `the loss is ${got}`);
  });

  it('Step takes one step of that loss, with a longer step when there is no label', async () => {
    await openTeach(t.page);
    const e = doc.examples[0];
    const T = doc.student.temperature;
    for (const [label, a, key] of [[doc.kinds.indexOf(e.label), 0.8], [null, 0.8], [null, 0.95, 'ArrowRight']]) {
      await t.page.selectOption('#tLabel', label === null ? '' : String(label));
      for (let i = 0; key && i < 3; i++) await t.page.press('#tA', key);
      await t.page.click('#tReset');
      const want = await t.page.evaluate(
        ([p, o]) => {
          let z = Array(8).fill(0);
          for (let i = 0; i < 2; i++) z = tStep(z, p, o);
          return { z, loss: tLoss(z, p, o) };
        },
        [e.teacher, { label, a, T, lr: label === null ? 1.5 / Math.max(1 - a, 0.05) : 1.5 }],
      );
      await t.page.click('#tStepBtn');
      await t.page.click('#tStepBtn');
      near(await shares(t.page, 'ttoy'), softmax(want.z), 1e-4, `label ${label}, a ${a}`);
      assert.equal(await t.page.textContent('#tLoss'), Math.max(0, want.loss).toFixed(3));
    }
  });

  it('teach lowers the loss; with a = 0 the small model reaches the big model’s answer', async () => {
    await openTeach(t.page);
    await t.page.press('#tA', 'Home');
    assert.deepEqual(await shares(t.page, 'ttoy'), FLAT, 'it starts flat');
    const start = await loss(t.page);
    await t.page.click('#tTeach');
    await t.page.waitForTimeout(250);
    assert.ok(await teaching(t.page), 'it finished at once: the learning cannot be watched');
    const mid = await loss(t.page);
    assert.ok(mid < start, `${mid} is not under ${start}`);
    await taught(t.page);
    assert.ok((await loss(t.page)) < mid);
    near(await shares(t.page, 'ttoy'), doc.examples[0].teacher, 0.01, doc.examples[0].id);
    for (const e of doc.examples.slice(1)) {
      await preset(t.page, e.id);
      await teach(t.page);
      near(await shares(t.page, 'ttoy'), e.teacher, 0.01, e.id);
    }
  });

  it('with a = 1 the small model goes to the label', async () => {
    await openTeach(t.page);
    const faded = () => t.page.$eval('#teachView .tlink.learn', (x) => Number(getComputedStyle(x).opacity) < 0.5);
    assert.equal(await faded(), false);
    await t.page.press('#tA', 'End');
    assert.ok(await faded(), 'the arrow from the teacher does not show that it counts for nothing');
    // a kind the big model did not pick
    const other = doc.kinds.indexOf('network');
    await t.page.selectOption('#tLabel', String(other));
    assert.equal(await t.page.textContent(`${ROW}.is-label [role=rowheader]`), 'network');
    await teach(t.page);
    const toy = await shares(t.page, 'ttoy');
    assert.ok(toy[other] > 0.95, `the label got ${toy[other]}`);
  });

  it('no label and a = 1 says there is nothing to learn', async () => {
    await openTeach(t.page);
    const message = () => t.page.textContent('#tNothing');
    assert.equal(await message(), '');
    await t.page.selectOption('#tLabel', '');
    assert.equal(await message(), '', 'the teacher still counts');
    assert.equal(await t.page.locator(`${ROW}.is-label`).count(), 0);
    await t.page.press('#tA', 'End');
    assert.equal(await message(), NOTHING);
    assert.ok(await t.page.isVisible('#tNothing'));
    assert.equal(await t.page.textContent('#tLoss'), '0.000');
    await teach(t.page);
    await t.page.click('#tStepBtn');
    assert.deepEqual(await shares(t.page, 'ttoy'), FLAT);
    assert.equal(await t.page.locator(`${ROW} .ttoy.best`).count(), 0, 'no bar is the answer of a flat model');
    await t.page.press('#tA', 'ArrowLeft');
    assert.equal(await message(), '');
  });

  it('a preset loads the recorded answer and label; moving a slider marks the numbers as yours and resets the small model', async () => {
    await openTeach(t.page);
    const buttons = t.page.locator('#tPresets [data-preset]');
    assert.deepEqual(
      await buttons.evaluateAll((e) => e.map((x) => [x.dataset.preset, x.textContent])),
      doc.examples.map((e) => [e.id, e.project]),
    );
    const pressed = () => t.page.$$eval('#tPresets [aria-pressed=true]', (e) => e.map((x) => x.dataset.preset));
    const source = () => t.page.textContent('#tSource');
    const recorded = async (e) => {
      assert.deepEqual(await pressed(), [e.id]);
      assert.equal(await source(), `recorded answer of the big model: ${e.project}`);
      assert.equal(await t.page.inputValue('#tLabel'), String(doc.kinds.indexOf(e.label)));
      assert.equal(await t.page.textContent(`${ROW}.is-label [role=rowheader]`), e.label);
      const values = await t.page.$$eval(`${ROW} input`, (x) => x.map((y) => Number(y.value)));
      near(values, e.teacher.map((v) => v * 100), 1e-6, `${e.id} slider`);
      assert.deepEqual(await texts(t.page, 'tsay'), e.teacher.map(pct), e.id);
      assert.deepEqual(await shares(t.page, 'ttoy'), FLAT, e.id);
    };
    await recorded(doc.examples[0]);
    for (const e of doc.examples) {
      await preset(t.page, e.id);
      await recorded(e);
    }

    await t.page.click('#tStepBtn');
    assert.notDeepEqual(await shares(t.page, 'ttoy'), FLAT);
    await slider(t.page, 0).press('End');
    assert.equal(await source(), 'your numbers');
    assert.deepEqual(await pressed(), []);
    assert.deepEqual(await shares(t.page, 'ttoy'), FLAT, 'a slider must reset the small model');
    const raw = await t.page.$$eval(`${ROW} input`, (x) => x.map((y) => Number(y.value)));
    const sum = raw.reduce((a, b) => a + b, 0);
    assert.equal(raw[0], 100);
    assert.deepEqual(await texts(t.page, 'tsay'), raw.map((v) => pct(v / sum)));

    // the label, a and T reset it too, but they do not change whose numbers these are
    const e = doc.examples[1];
    await preset(t.page, e.id);
    for (const change of [
      () => t.page.selectOption('#tLabel', ''),
      () => t.page.press('#tA', 'ArrowLeft'),
      () => t.page.press('#tT', 'ArrowRight'),
    ]) {
      await t.page.click('#tStepBtn');
      assert.notDeepEqual(await shares(t.page, 'ttoy'), FLAT);
      await change();
      assert.deepEqual(await shares(t.page, 'ttoy'), FLAT);
      assert.equal(await source(), `recorded answer of the big model: ${e.project}`);
    }
  });

  it('switching mode or tab stops Teach', async () => {
    await openTeach(t.page);
    const start = async () => {
      await t.page.click('#tReset');
      await t.page.click('#tTeach');
      await t.page.click('#tTeach'); // pressed again: still one timer
      await t.page.waitForTimeout(150);
      assert.ok(await teaching(t.page));
    };
    const stopped = async (what) => {
      await t.page.waitForTimeout(100);
      assert.equal(await teaching(t.page), false, what);
      assert.equal(await mutations(t.page, '#teachView', 500), 0, `${what}: it went on learning`);
    };
    await start();
    await t.page.click('#tryUse');
    await stopped('Run it');
    await t.page.click('#tryTeach');
    await start();
    await t.page.click('#dTabExplain');
    await stopped('Explanation');
    await t.page.click('#dTabTry');
    await start();
    await t.page.keyboard.press('Escape');
    await stopped('closed');
    await openTeach(t.page);
    await start();
    await t.page.click('#tReset');
    await stopped('Reset');
    assert.deepEqual(await shares(t.page, 'ttoy'), FLAT);
    await start();
    await t.page.click('#tStepBtn');
    await stopped('Step');
    await start();
    await setValue(slider(t.page, 0), 50);
    await stopped('a slider');
    assert.deepEqual(await shares(t.page, 'ttoy'), FLAT);
  });
});

group('teach it, reduced motion', (t) => {
  it('reduced motion: Teach jumps to the final state', async () => {
    await openTeach(t.page);
    await t.page.press('#tA', 'Home');
    await t.page.click('#tTeach');
    assert.equal(await teaching(t.page), false);
    near(await shares(t.page, 'ttoy'), doc.examples[0].teacher, 0.01, 'at once');
    assert.equal(await mutations(t.page, '#teachView', 400), 0);
  });

  it('extremes stay finite', async () => {
    await openTeach(t.page);
    const sane = async (what) => {
      assert.doesNotMatch(await t.page.textContent('#teachView'), /NaN|Infinity|undefined|-0\.000/, what);
      assert.ok(Number.isFinite(await loss(t.page)), what);
      for (const cell of ['tsoft', 'ttoy'])
        assert.ok((await shares(t.page, cell)).every((v) => v >= 0 && v <= 1), `${what}: ${cell}`);
    };
    for (const numbers of [Array(8).fill(0), [100, 0, 0, 0, 0, 0, 0, 0]]) {
      for (const [i, v] of numbers.entries()) await setValue(slider(t.page, i), v);
      if (!numbers[0]) assert.deepEqual(await texts(t.page, 'tsay'), FLAT.map(pct));
      for (const T of ['Home', 'End'])
        for (const a of ['Home', 'End'])
          for (const label of ['0', '7', '']) {
            const what = `first slider ${numbers[0]}, T ${T}, a ${a}, label "${label}"`;
            await t.page.press('#tT', T);
            await t.page.press('#tA', a);
            await t.page.selectOption('#tLabel', label);
            await sane(`${what}, flat`);
            await t.page.click('#tStepBtn');
            await sane(`${what}, one step`);
            await t.page.click('#tTeach');
            await sane(`${what}, taught`);
          }
    }
  });
}, { reducedMotion: 'reduce' });

group('teach it, sizes', (t) => {
  it('no horizontal scrolling at 390 px; presets, rows, controls and caption fit at 1440x900', async () => {
    await openTeach(t.page);
    const unclipped = async (what) => {
      await narrow(t.page, what);
      const cut = await t.page.$$eval('#teachView .tv, #teachView b, #teachView small',(e) => e.filter((x) => x.scrollWidth > x.clientWidth + 1 && x.clientWidth).map((x) => x.textContent));
      assert.deepEqual(cut, [], `${what}: cut off`);
    };
    for (const e of doc.examples) {
      await preset(t.page, e.id);
      await unclipped(e.id);
    }
    await teach(t.page);
    await unclipped('taught');
    assert.ok(await t.page.isVisible('#trySource'));

    await t.page.setViewportSize({ width: 1440, height: 900 });
    const fits = async (what) => {
      const low = await t.page.evaluate(() => {
        const body = document.querySelector('#tryBody');
        body.scrollTop = 0;
        const end = body.getBoundingClientRect().bottom;
        const parts = ['#tPresets', '#tSource', '#tLabel', '#tA', '#tT', '#tTeach', '#tStepBtn', '#tReset', '#tLoss', '#teachView .tcap'];
        return [...parts.map((s) => [s, document.querySelector(s)]), ...[...document.querySelectorAll('#teachView [data-kind]')].map((x) => [x.dataset.kind, x])]
          .filter(([, x]) => !x.getBoundingClientRect().height || x.getBoundingClientRect().bottom > end)
          .map(([name, x]) => [name, Math.round(x.getBoundingClientRect().bottom - end)]);
      });
      assert.deepEqual(low, [], `${what}: below the fold by these pixels`);
    };
    for (const e of doc.examples) {
      await preset(t.page, e.id);
      await fits(e.id);
    }
    await setValue(slider(t.page, 0), 50);
    await fits('your numbers');
    await t.page.selectOption('#tLabel', '');
    await t.page.press('#tA', 'End');
    await fits('nothing to learn');
  });
}, { viewport: { width: 390, height: 844 } });
