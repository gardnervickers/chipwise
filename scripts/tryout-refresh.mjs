import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [web, url, output, mode] = process.argv.slice(2);
process.env.CHIPWISE_WEB_URL = url;
const macChrome = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
if (!process.env.CHROMIUM_PATH && process.platform === 'darwin' && existsSync(macChrome)) {
  process.env.CHROMIUM_PATH = macChrome;
}
const { openWorkbench } = await import(pathToFileURL(resolve(web, 'tests/browser.mjs')));
const { browser, close } = await openWorkbench();
try {
  if (mode !== '--check') {
    const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 2 });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));

    async function capture(path, name, ready) {
      const target = new URL(path, url).href;
      const response = await page.goto(target, { waitUntil: 'networkidle', timeout: 30000 });
      assert.ok(response?.ok(), `${target} returned HTTP ${response?.status()}`);
      if (ready) await ready.waitFor({ timeout: 10000 });
      assert.equal(errors.length, 0, errors.join('\n'));
      const file = resolve(output, `${name}.png`);
      await page.screenshot({ path: file, animations: 'disabled' });
      console.log(`Screenshot ${file}`);
    }

    await capture('/', 'start', page.getByRole('heading', { name: 'Open a STEP file to start' }));
    if (existsSync(resolve(web, 'lab'))) {
      await capture('/lab/', 'lab');
    } else {
      console.log('Lab screenshot skipped (cam/web-next/lab/ is absent).');
    }
  }
} finally {
  await close();
}
