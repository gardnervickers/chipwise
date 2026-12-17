import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { expectOk } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;
const distributorStock = {mode:'cylinder', axis:'x', diameter:42.00000000000002, height:111,
  axialPlacement:{anchor:'plus', offset:0}};

async function withRotaryJob(name, stock, run) {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1500, height:950}});
    page.setDefaultTimeout(15000);
    const buffer = await readFile(new URL(`../../../acceptance/trials/parts/${name}.step`, import.meta.url));
    const opened = await expectOk(await page.request.post(new URL('/api/jobs', url).href, {multipart:{
      file:{name:`${name}.step`, mimeType:'application/step', buffer},
    }}));
    const {jobId} = await opened.json();
    const api = new URL(`/api/jobs/${jobId}`, url).href;
    const snapshot = async () => (await expectOk(await page.request.get(api))).json();
    for (let i = 0; i < 60; i++) {
      const job = await snapshot();
      assert.ok(!job.readError, job.readError);
      if (job.file?.modelBounds) break;
      await page.waitForTimeout(100);
    }
    await expectOk(await page.request.patch(api + '/settings', {data:{machine:{profileId:'xyza-table'}, stock}}));
    await page.goto(`${url}#job=${jobId}`);
    const button = name => page.getByRole('button', {name, exact:true});
    const settled = async (rev) => {
      await page.waitForFunction(minRev => {
        const job = window.__workbench?.S.job;
        return job && job.rev >= minRev && !job.planning;
      }, rev);
      const job = await snapshot();
      assert.ok(!job.planError, job.planError);
      return job;
    };
    await run({page, button, settled, snapshot, api});
  } finally { await browser.close(); }
}

test('Distributor round stock starts still and converts to the chuck without changing its exact dimensions',
  {skip:!url, timeout:60000}, async () => {
    await withRotaryJob('rotary-distributor', distributorStock, async ({page, button, settled, snapshot}) => {
      const initial = await snapshot();
      await button('Setup').click();
      const still = await settled(initial.rev + 1);
      assert.equal(still.setups[0].workholding.value, 'vise');
      assert.equal(still.setups[0].threeAxis, true);
      await button('4th axis (A)').click();
      const turned = await settled(still.rev + 1);
      assert.equal(turned.setups[0].threeAxis, false);
      assert.equal(turned.setups[0].workholding.value, 'none');
      assert.ok(turned.setups[0].fixtures.items.some(item => item.id === 'chuck'));
      assert.equal(turned.setups[0].fixtures.vise, null);
      assert.deepEqual(turned.settings.stock, still.settings.stock);
      // The original diameter does not enclose this part across its Y axis.
      // An incompatible replacement leaves the accepted axis and stock intact.
      const rejected = page.waitForResponse(r => r.request().method() === 'PATCH' && r.url().includes('/setups/'));
      await page.getByRole('button', {name:/^Part Y/}).click();
      assert.equal((await rejected).status(), 422);
      const unchanged = await snapshot();
      assert.equal(unchanged.rev, turned.rev);
      assert.deepEqual(unchanged.setups[0].rotaryAxis, turned.setups[0].rotaryAxis);
      assert.deepEqual(unchanged.settings.stock, still.settings.stock);
      // Adding a second setup does not change the first setup's chuck or
      // infer another rotary setup from the shared round blank.
      await page.locator('select').filter({has:page.locator('option[value="bottom"]')}).selectOption('bottom');
      const second = await settled(turned.rev + 1);
      assert.equal(second.setups.length, 2);
      assert.equal(second.setups[1].threeAxis, true);
      assert.deepEqual(second.setups[0].chuck, turned.setups[0].chuck);
      assert.deepEqual(second.settings.stock, still.settings.stock);
    });
  });

test('round stock reports a rejected length while valid dimensions and placement queue',
  {skip:!url, timeout:60000}, async () => {
    const box = {mode:'offset', sides:2, top:1, bottom:1};
    await withRotaryJob('rotary-distributor', box, async ({page, button, settled, snapshot}) => {
      const initial = await snapshot();
      await button('Setup').click();
      const still = await settled(initial.rev + 1);
      await button('4th axis (A)').click();
      const turned = await settled(still.rev + 1);
      await page.getByRole('tab', {name:'Stock', exact:true}).click();
      await button('Round').click();
      await button('Absolute').click();
      const round = await settled(turned.rev + 2);
      assert.equal(round.settings.stock.height, 113);
      const field = name => page.getByRole('textbox', {name, exact:true});
      const enter = async (name, value, commit = 'Tab') => {
        await field(name).fill(String(value));
        await field(name).press(commit);
      };
      const right = page.getByRole('group', {name:'X placement'}).getByRole('button', {name:'+', exact:true});

      // Let the first edit reach the server while withholding its reply.
      const release = Promise.withResolvers();
      const stockEdits = [];
      page.on('request', request => {
        if (request.method() === 'PATCH' && request.url().endsWith('/settings')) {
          stockEdits.push(request.postDataJSON().stock);
        }
      });
      await page.route('**/settings', async (route) => {
        const result = await route.fetch();
        await release.promise;
        await route.fulfill({response:result});
      }, {times:1});
      try {
        await Promise.all([page.waitForRequest('**/settings'), enter('Diameter', 42)]);
        await enter('Length', 101);
        await page.getByRole('status').filter({hasText:'Length must be at least 111 mm with the current placement, chuck grip and stick-out.'}).waitFor();
        assert.equal(await field('Length').inputValue(), '113');
        await right.click();
        await enter('Length', 111);
        assert.equal(await field('Diameter').inputValue(), '42');
        assert.equal(await field('Length').inputValue(), '111');
        assert.equal(await right.getAttribute('aria-pressed'), 'true');
      } finally {
        release.resolve();
      }
      const placed = await settled(round.rev + 3);
      assert.equal(stockEdits.length, 3);
      assert.equal(placed.settings.stock.diameter, 42);
      assert.equal(placed.settings.stock.height, 111);
      assert.deepEqual(placed.settings.stock.axialPlacement, {anchor:'plus', offset:0});

      await enter('Diameter', 0, 'Enter');
      await page.getByRole('status').filter({hasText:'Diameter must be at least 0.0001 mm.'}).waitFor();
      assert.equal(await field('Diameter').inputValue(), '42');
      assert.equal(stockEdits.length, 3);

      await page.getByRole('tab', {name:'Workholding', exact:true}).click();
      await enter('Stick-out', 15, 'Enter');
      const shorterStickOut = await settled(placed.rev + 1);
      assert.equal(shorterStickOut.setups[0].chuck.stickOut, 15);
      assert.equal(shorterStickOut.setups[0].chuck.grip, 10);
      await page.getByRole('tab', {name:'Stock', exact:true}).click();
      await enter('Length', 101);
      const resized = await settled(shorterStickOut.rev + 1);
      assert.equal(resized.settings.stock.height, 101);
      assert.deepEqual(resized.settings.stock.axialPlacement, {anchor:'plus', offset:0});
    });
  });

test('Mount chuck replaces the vise on a stock-derived rotary setup in one edit',
  {skip:!url, timeout:60000}, async () => {
    await withRotaryJob('rotary-distributor', distributorStock, async ({page, button, settled, snapshot, api}) => {
      const initial = await snapshot();
      // A saved setup can predate explicit mode selection in the workbench.
      await expectOk(await page.request.post(api + '/setups', {data:{side:'top'}}));
      const legacy = await settled(initial.rev + 1);
      assert.equal(legacy.setups[0].workholding.value, 'vise');
      assert.equal(legacy.setups[0].rotaryAxis.source, 'stock');
      assert.equal(legacy.setups[0].chuck, null);
      await page.locator('.srow').first().click();
      await page.getByRole('tab', {name:'Workholding', exact:true}).click();
      await button('Mount chuck').click();
      const mounted = await settled(legacy.rev + 1);
      assert.equal(mounted.rev, legacy.rev + 1);
      assert.equal(mounted.setups[0].fixtures.vise, null);
      assert.ok(mounted.setups[0].fixtures.items.some(item => item.id === 'chuck'));
      assert.deepEqual(mounted.settings.stock, legacy.settings.stock);
    });
  });

test('Bridge retains its square stock and retries a transient geometry response during rotary setup conversion',
  {skip:!url, timeout:60000}, async () => {
    const stock = {mode:'box', size:[127,32,32], placement:[{anchor:'plus', offset:0}, {anchor:'center', offset:0}, {anchor:'center', offset:0}]};
    await withRotaryJob('rotary-bridge', stock, async ({page, button, settled, snapshot}) => {
      const initial = await snapshot();
      // Lose the first features reply while the new setup has no loaded
      // part. All later requests use the real server.
      let failed = false;
      await page.route('**/features?**', async route => {
        if (failed) return route.continue();
        failed = true;
        await route.fulfill({status:425, json:{error:'The setup is still being planned'}});
      });
      await button('Setup').click();
      const before = await settled(initial.rev + 1);
      await page.waitForFunction(() => {
        const {S, viewport} = window.__workbench;
        const setup = S.job.setups[0];
        return S.sceneKey && viewport.setups.get(setup.id)?.part?.children.length && S.features.has(setup.id);
      });
      assert.ok(failed);
      await page.evaluate(() => {
        const {S, viewport} = window.__workbench;
        window.stillPart = viewport.setups.get(S.job.setups[0].id).part;
      });
      failed = false;
      await button('4th axis (A)').click();
      const turned = await settled(before.rev + 1);
      await page.waitForFunction(() => {
        const {S, viewport} = window.__workbench;
        const setup = S.job.setups[0];
        const part = viewport.setups.get(setup.id)?.part;
        return S.sceneKey && setup.chuck && part !== window.stillPart && part?.children.length && S.features.has(setup.id);
      });
      assert.ok(failed);
      assert.deepEqual(turned.settings.stock, before.settings.stock);
      assert.ok(turned.setups[0].fixtures.items.some(item => item.id === 'chuck'));
      await button('3-axis').click();
      const back = await settled(turned.rev + 1);
      assert.equal(back.setups[0].chuck, null);
      assert.deepEqual(back.settings.stock, before.settings.stock);
    });
  });
