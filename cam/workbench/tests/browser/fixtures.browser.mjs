// Browser check for #45: each setup's fixtures are its own. On the Bracket
// example's two setups, add toe clamps, edit one, and remove it, and check
// that the other setup's fixtures do not change.
//
//   chipwise-cam serve --port 8737 &
//   CHIPWISE_WB_URL=http://127.0.0.1:8737/wb/ node cam/workbench/tests/browser/fixtures.browser.mjs
//
// Playwright comes from cam/web-next's dependencies; CHROMIUM_PATH picks the
// browser binary when Playwright's own is not installed.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../web-next/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('each of two setups adds, edits and removes its own fixtures', {skip:!url && 'set CHIPWISE_WB_URL', timeout:1800000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1600, height:1000}});
    // Each edit replans the job, which can take minutes on a loaded machine.
    page.setDefaultTimeout(900000);
    await page.goto(url);
    await page.click('[data-sample=bracket]');
    await page.waitForSelector('[data-route-step][data-step-id=fixture]', {timeout:1800000});
    const jobId = await page.evaluate(() => sessionStorage.getItem('chipwise.workbench.job'));
    const api = new URL(`/api/jobs/${jobId}`, url).href;
    const job = async () => (await page.request.get(api)).json();
    // Wait for every queued edit to reach the job.
    const settled = async (check) => {
      for (let i = 0; i < 600; i++) {
        const current = await job();
        if (check(current)) return current;
        await page.waitForTimeout(500);
      }
      throw new Error('the job never reached the expected fixtures');
    };
    const setups = (await job()).setups.map((s) => s.id);
    // Open a setup's Fixture step: from the toolpath tree's chips, or in
    // the Setup stage through its switcher to the other setup.
    const openStep = async (id, name, ready) => {
      const other = page.locator(`[data-route-setup="${id}"]`);
      if (await other.count()) await other.click();
      const step = page.locator(`[data-step=${name}]`);
      if (await step.count()) {
        if (await step.getAttribute('aria-expanded') !== 'true') await step.click();
      } else await page.locator(`[data-route-step="${id}"][data-step-id=${name}]`).dispatchEvent('click');
      await page.waitForSelector(ready);
    };
    const openFixture = (id) => openStep(id, 'fixture', '[data-item-preset=toe-clamps]');
    assert.equal(setups.length, 2, 'the Bracket example opens with two setups');
    const itemsOf = (j, id) => (j.fixtures?.items ?? []).filter((item) => item.setup === id);

    // Each setup's grip depth is its own. Both start in a vise; a toe
    // clamp added below holds its setup instead.
    const grip = async (id, value) => {
      await openStep(id, 'fixture', `input[data-field="fixture:${id}|gripDepth"]`);
      const input = page.locator(`input[data-field="fixture:${id}|gripDepth"]`);
      await input.fill(String(value));
      await input.press('Enter');
    };
    await grip(setups[1], 4);
    const final = await settled((j) => j.setups[1].setupSettings?.vise?.gripDepth === 4);
    assert.equal(final.setups[0].setupSettings?.vise?.gripDepth, undefined, 'the first setup keeps its own vise');

    for (const [index, id] of setups.entries()) {
      const other = setups[1 - index];
      const before = itemsOf(await job(), other);
      await openFixture(id);
      await page.click('[data-item-op=add][data-item-preset=toe-clamps]');
      let current = await settled((j) => itemsOf(j, id).length === 2);
      const [first, second] = itemsOf(current, id);
      assert.deepEqual([first.kind, second.kind], ['clamp', 'clamp']);

      // Make the first clamp 30 mm wide.
      const width = page.locator(`[data-item="${first.id}"] [data-item-part=w]`);
      await width.fill('30');
      await width.press('Enter');
      await width.blur();
      current = await settled((j) => Math.abs((itemsOf(j, id).find((item) => item.id === first.id)?.size?.[0] ?? 0) - 30) < 1e-6);

      // Remove the second.
      await page.click(`[data-item="${second.id}"] [data-item-op=remove]`);
      current = await settled((j) => itemsOf(j, id).length === 1);
      assert.deepEqual(itemsOf(current, other), before, `setup ${other} keeps its fixtures`);
    }

  } finally {
    await browser.close();
  }
});
