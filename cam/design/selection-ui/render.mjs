// Render every mockup at 1440x900 @2x. Needs the Playwright that cam/web-next already pins:
//   PLAYWRIGHT_FROM=<dir containing node_modules>/ CHROMIUM_PATH=<chrome> node render.mjs
import { createRequire } from 'node:module';
import { readdirSync } from 'node:fs';
import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(process.env.PLAYWRIGHT_FROM || here + '/../../web-next/');
const { chromium } = require('playwright');
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH });
const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 });
for (const file of readdirSync(here).filter((f) => f.endsWith('.html')).sort()) {
  await page.goto('file://' + here + '/' + file);
  await page.waitForTimeout(250);
  const clipped = await page.evaluate(() => [...document.querySelectorAll('.pbody,.insp,.lab,.session,.review,.mode,.sel-row b,.refusal,.task-foot,.op .name')]
    .filter((n) => n.scrollHeight > n.clientHeight + 2 || n.scrollWidth > n.clientWidth + 2).map((n) => n.className + ' ' + n.scrollHeight + '/' + n.clientHeight + ' ' + n.scrollWidth + '/' + n.clientWidth));
  const out = await page.evaluate(() => { const v = document.querySelector('.view').getBoundingClientRect(); return [...document.querySelectorAll('.lab,.session,.review')].filter((n) => { const r = n.getBoundingClientRect(); return r.left < v.left || r.right > v.right; }).map((n) => n.textContent); });
  console.log(file, clipped.length ? clipped : 'fits', out.length ? out : '');
  await page.screenshot({ path: `${here}/screens/${file.replace('.html', '.png')}` });
}
await browser.close();
