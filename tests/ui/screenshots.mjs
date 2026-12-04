// Writes the README's dashboard screenshots (docs/assets/dashboard-*.png, light and dark) from the real dashboard.
// It uses the same harness as the tests: a real `pipechecker gui` on a throwaway HOME and five synthetic workflows,
// so no third-party file and none of your own data ends up in a picture.
//
//   cargo build && cd tests/ui && npm ci && npx playwright install chromium && node screenshots.mjs
import { mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { startServer } from './harness.mjs';

const out = resolve(dirname(fileURLToPath(import.meta.url)), '../../docs/assets');
mkdirSync(out, { recursive: true });

const srv = await startServer();
const browser = await chromium.launch();
try {
  for (const scheme of ['light', 'dark']) {
    const ctx = await browser.newContext({ viewport: { width: 1200, height: 720 }, colorScheme: scheme });
    const page = await ctx.newPage();
    await page.goto(srv.url);
    await page.waitForFunction(() => document.querySelector('#prog').hidden && document.querySelector('#sF').textContent !== '0');
    const pick = async (name) => {
      await page.fill('#q', name);
      await page.click('.frow');
      await page.waitForFunction((n) => document.querySelector('#dName').textContent.includes(n), name.replace('.yml', ''));
    };
    await pick('circular.yml');
    await page.waitForFunction(() => document.querySelectorAll('.fn').length > 0);
    await page.waitForTimeout(1500); // let the flow animation settle
    await page.screenshot({ path: join(out, `dashboard-flow-${scheme}.png`) });

    await pick('secrets.yml');
    await page.click('#tPass');
    await page.waitForSelector('.vr');
    await page.waitForTimeout(2500); // the flow animation plays again for each file
    await page.screenshot({ path: join(out, `dashboard-secrets-${scheme}.png`) });
    await ctx.close();
  }
} finally {
  await browser.close();
  await srv.stop();
}
console.log(`wrote 4 screenshots to ${out}`);
