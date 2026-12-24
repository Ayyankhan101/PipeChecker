// The dashboard's colour tokens, in light and in dark: the calm style's accent, and text that stays readable on every
// background it is drawn on (WCAG contrast of at least 4.5:1). The tokens are read from the page, so a change to the
// stylesheet that breaks a pair fails here.
import assert from 'node:assert/strict';
import { after, before, describe, it } from 'node:test';
import { chromium } from 'playwright';
import { startServer } from './harness.mjs';

let browser;
let srv;
before(async () => {
  browser = await chromium.launch();
  srv = await startServer();
});
after(async () => {
  await browser.close();
  await srv.stop();
});

const PAIRS = [
  ['ink', 'bg'],
  ['ink', 'panel'],
  ['muted', 'bg'],
  ['muted', 'panel'],
  ['muted', 'code'],
  ['accent', 'panel'],
  ['on', 'accent'],
  ['bad', 'bad-bg'],
  ['ok', 'ok-bg'],
  ['warn', 'warn-bg'],
];
const ACCENT = { light: '#4338ca', dark: '#a5b4fc' };

const channel = (v) => {
  const s = v / 255;
  return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = (hex) => {
  const [r, g, b] = [1, 3, 5].map((i) => channel(parseInt(hex.slice(i, i + 2), 16)));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a, b) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

const tokens = (page) =>
  page.evaluate((names) => {
    const style = getComputedStyle(document.documentElement);
    return Object.fromEntries(names.map((n) => [n, style.getPropertyValue(`--${n}`).trim().toLowerCase()]));
  }, [...new Set(PAIRS.flat()), 'r']);

// colorScheme is the system setting; `theme` is the page's own switch (the sun/moon button), which beats it
for (const [colorScheme, theme, scheme] of [
  ['light', null, 'light'],
  ['dark', null, 'dark'],
  ['light', 'dark', 'dark'],
  ['dark', 'light', 'light'],
]) {
  describe(`colour tokens, system ${colorScheme}${theme ? `, switched to ${theme}` : ''}`, () => {
    it(`use the ${scheme} accent and keep text readable`, async () => {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme });
      try {
        const page = await ctx.newPage();
        await page.goto(srv.url);
        if (theme) await page.evaluate((t) => document.documentElement.setAttribute('data-theme', t), theme);
        const t = await tokens(page);
        assert.equal(t.accent, ACCENT[scheme]);
        assert.equal(t.r, '14px');
        for (const [fg, bg] of PAIRS) {
          assert.match(t[fg], /^#[0-9a-f]{6}$/, `--${fg} is not a six-digit colour: ${t[fg]}`);
          assert.match(t[bg], /^#[0-9a-f]{6}$/, `--${bg} is not a six-digit colour: ${t[bg]}`);
          const ratio = contrast(t[fg], t[bg]);
          assert.ok(ratio >= 4.5, `${fg} ${t[fg]} on ${bg} ${t[bg]} is ${ratio.toFixed(2)}:1, under 4.5:1`);
        }
      } finally {
        await ctx.close();
      }
    });
  });
}
