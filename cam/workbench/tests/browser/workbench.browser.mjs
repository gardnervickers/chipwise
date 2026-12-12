// An isolated workbench can run this smoke without planning the sample job's
// full toolpath list. CHIPWISE_WB_URL points at that workbench's /wb/ URL.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('workbench keeps typed text through redraws and opens its controls', {skip:!url && 'set CHIPWISE_WB_URL', timeout:35000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(5000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/step-units/cube-mm.step', import.meta.url));
    const opened = await page.request.post(jobs, {multipart:{
      file:{name:'cube-mm.step', mimeType:'application/step', buffer},
    }});
    assert.ok(opened.ok(), await opened.text());
    const {jobId} = await opened.json();
    const job = `${jobs}/${jobId}`;
    const edit = async (commands) => {
      const result = await page.request.post(`${job}/commands`, {data:{commands}});
      assert.ok(result.ok(), await result.text());
      return result.json();
    };

    // A new setup offers a preview without creating toolpaths or a history entry.
    for (let i = 0; i < 90; i++) {
      const current = await (await page.request.get(job)).json();
      if (current.file?.modelBounds || current.file?.bounds) break;
      assert.ok(!current.readError, current.readError);
      await page.waitForTimeout(100);
    }
    const initial = await edit([
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top'}},
    ]);
    await page.goto(`${url}#job=${jobId}`);
    await page.locator('.srow').first().click();
    const restore = page.getByRole('button', {name:'Restore suggested toolpaths'});
    await page.getByText('No toolpaths to restore.', {exact:false}).waitFor();
    assert.equal(await restore.count(), 0);
    const auto = `${job}/setups/top/auto-toolpaths`;
    const preview = page.waitForResponse(`${auto}/preview`);
    await page.getByRole('button', {name:'Suggest a set for this setup'}).click();
    const {suggested} = await (await preview).json();
    await page.locator('.sugrow').first().waitFor();
    assert.equal(await page.locator('.sugrow').count(), suggested.length);
    const current = await (await page.request.get(job)).json();
    assert.equal(current.rev, initial.rev);
    assert.deepEqual(current.setups[0].ops, []);

    // Skipped suggestions are restorable even if the setup has no visible rows.
    const skipped = await page.request.post(auto, {data:{skip:suggested.map(op => op.id)}});
    assert.ok(skipped.ok(), await skipped.text());
    await page.reload();
    await page.locator('.srow').first().click();
    await restore.waitFor({state:'visible'});
    await page.route(`${job}/suggest`, (route) => route.fulfill({json:{}}));
    const restoring = page.waitForRequest(`${job}/suggest`);
    await restore.click();
    assert.deepEqual((await restoring).postDataJSON(), {setup:'top', keepEdited:true});

    await page.goto('about:blank');
    await edit([
      {action:'add', body:{kind:'facing', setup:'top', name:'Facing smoke'}},
    ]);

    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Facing smoke/}).click();
    const spindle = page.getByLabel('Spindle', {exact:true});
    await spindle.fill('1234');
    await page.evaluate(() => window.__workbench.redraw());
    assert.equal(await spindle.inputValue(), '1234');
    assert.equal(await spindle.evaluate((input) => document.activeElement === input), true);
    await spindle.press('Escape');

    await page.locator('.toolpick').click();
    await page.getByRole('dialog', {name:'Tool library'}).waitFor({state:'visible'});
    await page.keyboard.press('Escape');

    await page.locator('.addrow').first().click();
    await page.locator('.kindpick').first().waitFor({state:'visible'});
    await page.locator('.srow').first().click();
    const add = page.getByLabel('Add a setup', {exact:true});
    const adding = page.waitForRequest((request) => request.url() === `${job}/setups` && request.method() === 'POST');
    await add.selectOption('left');
    assert.deepEqual((await adding).postDataJSON(), {side:'left'});

    await page.getByRole('button', {name:'Post', exact:true}).click();
    await page.getByRole('dialog', {name:'Post G-code'}).waitFor({state:'visible'});
    await page.keyboard.press('Escape');
    await page.getByRole('button', {name:'Shop', exact:true}).click();
    await page.getByRole('dialog', {name:'Shop'}).waitFor({state:'visible'});
  } finally {
    await browser.close();
  }
});
