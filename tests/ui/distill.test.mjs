// The experiment dialog ("big model → small model"): the recorded teacher and student run served at /api/distill.
// Every number the test expects is read from that document, so the dialog cannot drift from it.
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

const pct = (v) => (v < 0.005 ? '<1%' : `${Math.round(v * 100)}%`);
const TRAINING_NOTE = 'the big model learned from this very log, so it looks better here than on new logs';
const unseen = () => doc.examples.filter((e) => e.group === 'unseen');
const training = () => doc.examples.filter((e) => e.group === 'training');

// One fresh page per test. `errors` collects page errors and console errors; `asked` the /api/distill requests.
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
      t.page.on('request', (r) => r.url().endsWith('/api/distill') && t.asked++);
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
const choose = (page, id) => page.click(`#distill [data-ex="${id}"]`);
const values = (page, of) => page.$$eval(`#distill [data-bars="${of}"] .dbv`, (e) => e.map((x) => x.textContent));
const stages = (page) =>
  page.$$eval('#distill [data-stage]', (e) => e.map((x) => [Number(x.dataset.stage), x.classList.contains('lit')]));
const allLit = () =>
  [...document.querySelectorAll('#distill [data-stage]')].every((x) => x.classList.contains('lit'));

group('experiment dialog', (t) => {
  it('opens from a header button next to Evidence, and the banner comes first', async () => {
    assert.equal(await t.page.textContent('#distillBtn'), 'Experiment: big model → small model');
    assert.equal(await t.page.evaluate(() => document.querySelector('#distillBtn').previousElementSibling.id), 'evBtn');
    await open(t.page);
    // the title stays on screen at every scroll position, so it must say by itself that `why` does not use this
    assert.equal(await t.page.textContent('#distillT'), 'Experiment, not used by pipechecker why: a big model teaching a small one');
    const banner = t.page.locator('#distillBody > :first-child');
    const text = await banner.textContent();
    for (const part of [
      'Research experiment.',
      'pipechecker why does not use it: it uses fixed rules and simpler models.',
      `This explanation is a recorded run (trained ${doc.recorded.trained}, scored ${doc.recorded.scored}) and nothing in it runs live.`,
      'Neither model passed its quality check.',
      'The big model is not inside this program; the small one is, only so that the Try it tab can run it.',
      'The secret check uses its own 64-neuron network and 200 decision trees and never used this big model.',
    ])
      assert.ok(text.includes(part), `the banner lacks: ${part}`);
    const box = await banner.boundingBox();
    assert.ok(box.y >= 0 && box.y + box.height <= 768, 'the banner is not fully in view on opening');
  });

  it('fetches the run once, and closes with Escape giving focus back', async () => {
    await t.page.focus('#distillBtn');
    await t.page.keyboard.press('Enter');
    await t.page.waitForSelector('#distill[open] [data-ex]');
    await t.page.keyboard.press('Escape');
    await t.page.waitForSelector('#distill', { state: 'hidden' });
    assert.equal(await t.page.evaluate(() => document.activeElement.id), 'distillBtn');
    await open(t.page);
    assert.equal(t.asked, 1);
    assert.equal(await t.page.$$eval('#distill [data-ex]', (e) => e.length), doc.examples.length);
  });

  it('lists every example in two labelled groups and counts the logs it cannot show', async () => {
    await open(t.page);
    for (const [label, list] of [['Logs the small model learned from', training()], ['Logs neither had seen', unseen()]]) {
      const ids = await t.page
        .getByRole('group', { name: label })
        .locator('[data-ex]')
        .evaluateAll((e) => e.map((x) => x.dataset.ex));
      assert.deepEqual(ids, list.map((e) => e.id), label);
    }
    const text = await t.page.textContent('#distillBody');
    assert.ok(text.includes(`${doc.student.unlabelled_logs.toLocaleString('en-US')} more logs had no expected answer, so only the big model could teach them. They are not shown.`));
  });

  it("draws the chosen log's recorded numbers, label and excerpt", async () => {
    await open(t.page);
    for (const e of doc.examples) {
      await choose(t.page, e.id);
      assert.deepEqual(await values(t.page, 'teacher'), e.teacher.map(pct), e.id);
      assert.deepEqual(await values(t.page, 'soft'), e.soft.map(pct), e.id);
      assert.deepEqual(await values(t.page, 'student'), e.student.map(pct), e.id);
      const box = t.page.locator('#distill .dx');
      assert.equal(await box.evaluate((x) => x.childElementCount), 0, 'log text must be plain text');
      assert.equal(await box.textContent(), e.excerpt.replace(/^\n+/, ''));
      const label = await t.page.textContent('#distill .dlabel');
      for (const part of [`Expected answer (label): ${e.label}`, 'Chosen by an AI', 'a different part of this log'])
        assert.ok(label.includes(part), `the label box lacks: ${part}`);
      const note = await t.page.textContent('#distill .dnote');
      assert.equal(note.includes(TRAINING_NOTE), e.group === 'training', e.id);
      const top = doc.kinds[e.student.indexOf(Math.max(...e.student))];
      const verdict = await t.page.textContent('#distill [data-verdict="student"]');
      assert.ok(verdict.includes(top), verdict);
      assert.equal(verdict.includes('does not match'), top !== e.label, verdict);
    }
  });

  it('opens each excerpt at its end, counts the lines shown and explains `nl` lines', async () => {
    await open(t.page);
    const box = t.page.locator('#distill .dx');
    const fromEnd = () => box.evaluate((x) => x.scrollHeight - x.clientHeight - x.scrollTop);
    const atEnd = async (what) => assert.ok((await fromEnd()) <= 1, `${what}: the box is not at the end of the excerpt`);
    await atEnd('on first open');
    await box.evaluate((x) => (x.scrollTop = 0));
    await t.page.keyboard.press('Escape');
    await t.page.waitForSelector('#distill', { state: 'hidden' });
    await open(t.page);
    await atEnd('on opening again');
    for (const e of doc.examples) {
      await choose(t.page, e.id);
      await atEnd(e.id);
      const lines = e.excerpt.replace(/^\n+/, '').replace(/\n$/, '').split('\n');
      assert.match(await t.page.textContent('#distill .dxh'), new RegExp(`\\(${lines.length} lines,`), e.id);
      assert.equal(await t.page.isVisible('#distill .dnl'), lines.includes('nl'), e.id);
    }
    await choose(t.page, doc.examples.find((e) => e.excerpt.split('\n').includes('nl')).id);
    assert.equal(await t.page.textContent('#distill .dnl'), 'nl lines are in the original log.');
  });

  it('feeds the training signal back only for logs the student learned from', async () => {
    await open(t.page);
    const loss = t.page.locator('#distill .dloss');
    const back = t.page.locator('#distill .dadjust');
    await choose(t.page, training()[0].id);
    assert.ok((await loss.textContent()).includes('Mismatch score, used only in training'));
    assert.ok((await loss.textContent()).includes(`${doc.student.a} × match the label`));
    assert.ok((await loss.textContent()).includes("× match the big model's softened answer"));
    assert.ok(await back.isVisible());
    assert.ok((await back.textContent()).includes("changes the small model's numbers"));
    assert.equal(await t.page.$eval('#distill .dadjust', (x) => x.parentElement.classList.contains('drail')), true);
    const label = await back.boundingBox();
    const node = await t.page.locator('#distill .dweights').boundingBox();
    assert.ok(label.x >= node.x + node.width && label.height > 3 * label.width, `not a vertical label beside the network: ${JSON.stringify(label)}`);
    assert.equal(await t.page.$eval('#distill .dflow', (x) => x.classList.contains('broken')), false);
    await choose(t.page, unseen()[0].id);
    assert.ok((await loss.textContent()).includes('training is over: the small model answers alone'));
    assert.equal(await back.count(), 0);
    assert.equal(await t.page.$eval('#distill .dweights', (x) => x.firstElementChild.tagName), 'B', 'an empty band above the title');
    assert.equal(await t.page.$eval('#distill .dflow', (x) => x.classList.contains('broken')), true);
    assert.equal(await t.page.$eval('#distill .dloss', (x) => getComputedStyle(x).borderTopStyle), 'dashed');
  });

  it('draws the two branches side by side, the loss below both', async () => {
    await open(t.page);
    const at = (s) => t.page.locator(`#distill ${s}`).boundingBox();
    const [soft, input, weights, answer, loss] = await Promise.all(
      ['.dsoft', '.dinput', '.dweights', '.danswer', '.dloss'].map(at),
    );
    assert.ok(soft.x + soft.width <= input.x, 'the teacher branch overlaps the student branch');
    assert.ok(input.y < weights.y && weights.y < answer.y, 'student branch order');
    assert.ok(loss.y >= soft.y + soft.height && loss.y >= answer.y + answer.height, 'the loss is not below both');
  });

  it('Replay lights the stages in order and ends with all lit; Step advances one', async () => {
    await open(t.page);
    assert.ok((await stages(t.page)).every(([, lit]) => lit), 'all stages show before anything is pressed');
    await t.page.click('#dReplay');
    assert.ok((await stages(t.page)).some(([, lit]) => !lit), 'Replay starts from the beginning');
    await t.page.waitForFunction(allLit);
    for (const n of [1, 2, 3]) {
      await t.page.click('#dStep');
      for (const [stage, lit] of await stages(t.page)) assert.equal(lit, stage <= n, `step ${n}, stage ${stage}`);
      assert.match(await t.page.textContent('#dSay'), new RegExp(`^Step ${n} of 6`));
    }
  });

  it('walks through the six steps in plain words, for a training log and for a new one', async () => {
    await open(t.page);
    const n = doc.kinds.length;
    const common = [
      'Both models get the same piece of a log.',
      'The big model reads the text itself. The small model only sees clue counts taken from it.',
      `The big model gives ${n} chances, one per kind. The small model feeds its clues into its own network.`,
      "The big model's answer is made less certain. The small model gives its own answer.",
    ];
    const last = {
      training: [
        "While training only: the mismatch score compares the small model's answer with the expected answer and with the big model's softer one.",
        "The mismatch score changes the small model's numbers. The big model's answers are never part of the small model's input.",
      ],
      unseen: ['Neither model trained on this log, so there is no mismatch score.', 'The small model answers alone. Nothing is changed.'],
    };
    for (const [group, e] of [['training', training()[0]], ['unseen', unseen()[0]]]) {
      await choose(t.page, e.id);
      for (const [i, want] of [...common, ...last[group]].entries()) {
        await t.page.click('#dStep');
        assert.equal(await t.page.textContent('#dSay'), `Step ${i + 1} of 6: ${want}`, `${group}, step ${i + 1}`);
      }
    }
  });

  it('shows the training code with its line numbers, and the commands', async () => {
    await open(t.page);
    const blocks = t.page.locator('#distill details');
    assert.equal(await blocks.count(), doc.code.length);
    const loss = blocks.nth(2);
    assert.equal(await loss.locator('.dsrc').isVisible(), false);
    await loss.locator('summary').click();
    assert.ok(await loss.locator('.dsrc').isVisible());
    assert.match(await loss.locator('.dsrc').textContent(), /kl = \(probs/);
    assert.ok((await loss.locator('summary').textContent()).includes(doc.code[2].file));
    assert.equal(await loss.locator('.ln .no').first().textContent(), String(doc.code[2].start));
    const lines = await loss.locator('.ln code').allTextContents();
    assert.equal(lines.join('\n'), doc.code[2].text);
    const commands = await t.page.textContent('#distill .dcmd');
    for (const c of ['train_small.py linear', 'teacher.py', 'train_small.py student', 'train_small.py ablation', 'evaluate.py --ai-audit'])
      assert.ok(commands.includes(`python3 -I ml/why/${c}`), c);
  });

  it('says "learned numbers" and still shows both exact parameter counts', async () => {
    await open(t.page);
    const text = await t.page.textContent('#distillBody');
    const exact = (n) => n.toLocaleString('en-US');
    const big = `about ${Math.round(doc.teacher.parameters / 1e6)} million learned numbers (${exact(doc.teacher.parameters)})`;
    const small = `about ${(doc.student.parameters / 1e6).toFixed(1)} million learned numbers (${exact(doc.student.parameters)})`;
    for (const part of [big, small]) assert.ok(text.includes(part), `the explanation lacks: ${part}`);
  });

  it('reports the five results on both test sets and the whole verdict', async () => {
    await open(t.page);
    const rows = await t.page.$$eval('#distill table tbody tr', (r) => r.map((x) => [...x.cells].map((c) => c.textContent)));
    assert.equal(rows.length, 5);
    assert.deepEqual(
      rows,
      doc.results.map((r) => [r.model, ...[r.github, r.logchunks].flatMap((s) => [s.macro_f1.toFixed(3), s.accuracy.toFixed(3)])]),
    );
    const text = await t.page.textContent('#distill .dverdict');
    for (const part of [
      'below the linear classifier',
      'neither model passed its gate',
      'above the linear classifier',
      'credited under the rule fixed before testing',
      'includes zero',
      'the smallest teacher weight',
      'uncertain',
      doc.test.gain_interval[0].toFixed(3).replace('-', '−'),
      doc.test.gain_interval[1].toFixed(3),
    ])
      assert.ok(text.includes(part), `the verdict lacks: ${part}`);
    assert.ok((await t.page.textContent('#distillBody')).includes(
      'the six kinds with at least 10 GitHub test logs, fixed before testing; timeout and permission are left out',
    ));
    const short = await t.page.locator('#distill table').evaluate((x) => x.previousElementSibling.textContent);
    assert.equal(
      short,
      'In short: the big model\'s help may have made the small model a little better, but that is not certain. Neither model passed its quality check, so pipechecker why uses neither.',
      'the plain summary comes first under "Did it work?"',
    );
    const note = await t.page.textContent('#distill .dseed');
    for (const part of [`seed ${doc.test.seed_shown}`, doc.test.seed_shown_github_macro_f1.toFixed(3), doc.test.seed_shown_logchunks_macro_f1.toFixed(3)])
      assert.ok(note.includes(part), note);
  });

  // The verdict and the banner are fixed sentences. If the run changes, these fail and the words must be rewritten.
  it('serves numbers that bear out the fixed wording', () => {
    const f1 = (model, set) => doc.results.find((r) => r.model === model)[set].macro_f1;
    assert.ok(f1('teacher', 'github') < f1('linear classifier', 'github'), 'the teacher is not below the linear classifier on GitHub');
    assert.ok(f1('teacher', 'logchunks') > f1('linear classifier', 'logchunks'), 'the teacher is not above the linear classifier on LogChunks');
    const [low, high] = doc.test.gain_interval;
    assert.ok(low < 0 && high > 0, 'the interval of the gain does not include zero');
    assert.equal(doc.test.credited, 'yes');
    assert.deepEqual(doc.gates, { teacher: 'FAIL', student: 'FAIL' });
  });

  it('credits LogChunks and says what was changed', async () => {
    await open(t.page);
    const source = t.page.locator('#distill .dsource');
    const text = await source.textContent();
    for (const part of [doc.source.title, ...doc.source.creators, doc.source.doi, doc.source.license, doc.source.changes])
      assert.ok(text.includes(part), part);
    const links = await source.locator('a').evaluateAll((e) => e.map((x) => x.href));
    assert.deepEqual(links, [doc.source.url, doc.source.license_url]);
  });
});

group('experiment dialog, reduced motion', (t) => {
  it('shows every stage at once on Replay', async () => {
    await open(t.page);
    await t.page.click('#dReplay');
    assert.ok(await t.page.evaluate(allLit));
  });
}, { reducedMotion: 'reduce' });

for (const colorScheme of ['light', 'dark']) {
  group(`experiment dialog at 390 px (${colorScheme})`, (t) => {
    it('can be opened, and nothing overflows sideways', async () => {
      const button = await t.page.locator('#distillBtn').boundingBox();
      assert.ok(button.x >= 0 && button.x + button.width <= 390, 'the header button is off screen');
      await open(t.page);
      for (const e of doc.examples) {
        await choose(t.page, e.id);
        const wide = await t.page.evaluate(() => {
          const body = document.querySelector('#distillBody');
          const edge = body.getBoundingClientRect().right;
          // Code scrolls inside its own box; nothing else may reach past the dialog.
          const out = [...body.querySelectorAll('*')]
            .filter((x) => !x.closest('.dsrc') && x.getBoundingClientRect().right > edge + 0.5)
            .map((x) => `${x.tagName}.${x.className}`);
          return { page: document.documentElement.scrollWidth - innerWidth, body: body.scrollWidth - body.clientWidth, out };
        });
        assert.ok(wide.page <= 0 && wide.body <= 0 && !wide.out.length, `${e.id} ${JSON.stringify(wide)}`);
      }
      await t.page.click('#distill details:nth-of-type(1) summary');
      assert.ok(await t.page.evaluate(() => {
        const body = document.querySelector('#distillBody');
        return body.scrollWidth <= body.clientWidth;
      }), 'an open code block widens the dialog');
    });

    it('keeps the arrow label clear of the network box', async () => {
      await open(t.page);
      const label = await t.page.locator('#distill .dadjust').boundingBox();
      const node = await t.page.locator('#distill .dweights').boundingBox();
      assert.ok(label.x >= node.x + node.width && label.x + label.width <= 390, JSON.stringify({ label, node }));
    });

    it('never hides the current step under the controls, also when the walk restarts', async () => {
      await open(t.page);
      for (let n = 1; n <= 8; n++) {
        await t.page.click('#dStep');
        // the scroll to the step is smooth: wait until the current box is clear of the controls and inside the dialog
        await t.page.waitForFunction(() => {
          const bar = document.querySelector('#distill .dctl').getBoundingClientRect().bottom;
          const end = document.querySelector('#distillBody').getBoundingClientRect().bottom;
          return [...document.querySelectorAll('#distill .dnode.now')].every((x) => {
            const box = x.getBoundingClientRect();
            return box.top >= bar - 1 && box.top < end;
          });
        }, null, { timeout: 4000 });
      }
    });
  }, { viewport: { width: 390, height: 844 }, colorScheme });
}
