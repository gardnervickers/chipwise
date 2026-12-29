import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { discardPreview, expectOk, previewStarted, readJob } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;
const options = {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000};

async function cube(page) {
  const jobs = new URL('/api/jobs', url).href;
  const buffer = await readFile(new URL('../../../fixtures/step-units/cube-mm.step', import.meta.url));
  const opened = await expectOk(await page.request.post(jobs, {multipart:{
    file:{name:'cube-mm.step', mimeType:'application/step', buffer},
  }}));
  const {jobId} = await opened.json();
  for (let i = 0; i < 90; i++) {
    const job = await readJob(page, url, jobId);
    if (job.file?.modelBounds || job.file?.bounds) break;
    assert.ok(!job.readError, job.readError);
    await page.waitForTimeout(100);
  }
  await expectOk(await page.request.post(`${jobs}/${jobId}/commands`, {data:{commands:[
    {action:'settings', body:{machine:{profileId:'generic-mill'}}},
    {action:'setup', body:{side:'top'}},
    ...['First face', 'Second face'].map(name => ({action:'add',
      body:{kind:'facing', name, setup:'top', toolId:'em6', params:{stepover:1.5}}})),
  ]}}));
  await page.goto(`${url}#job=${jobId}`);
}

test('a pending preview keeps the typed value, flags old playback and preserves a row click', options, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(20000);
    await cube(page);
    await page.waitForFunction(() => window.__workbench?.S.planDone, null, {timeout:45000});
    const first = page.locator('.orow').filter({hasText:'First face'});
    const second = page.locator('.orow').filter({hasText:'Second face'});
    const pitch = page.locator('.stock-accuracy span.num');
    await pitch.waitFor();
    await first.dblclick();
    await page.getByRole('tab', {name:'Passes', exact:true}).click();
    const step = page.getByLabel('Stepover', {exact:true});
    assert.equal(await step.inputValue(), '1.5');
    // Aim near the bottom of the row before the pitch disappears. A locator
    // click would re-aim at the row after layout shifts and mask a lost click.
    const before = await first.boundingBox();
    const x = before.x + before.width / 2, y = before.y + before.height - 1;
    const patch = Promise.withResolvers(), replay = Promise.withResolvers();
    await page.route('**/ops/*', async route => {
      if (route.request().method() === 'PATCH') await patch.promise;
      await route.continue();
    });
    await page.route('**/sim?**', async route => {
      await replay.promise;
      await route.continue();
    });
    try {
      await step.fill('0.9');
      await step.press('Enter');
      const preview = await previewStarted(page);
      const typed = await step.inputValue();
      assert.match(await page.locator('.es-state').textContent(), /Previous path/);
      await page.getByRole('tab', {name:'Tool', exact:true}).click();
      await second.dblclick();
      patch.resolve();
      await page.waitForFunction(() => {
        const {S} = window.__workbench;
        return S.preview?.steps === 1 && S.sims.get('top')?.rev !== S.job.rev;
      });
      await pitch.waitFor({state:'hidden'});
      const during = await first.boundingBox();
      await page.mouse.click(x, y);
      const clicked = await page.locator('.orow.on .t b').textContent();
      replay.resolve();
      await pitch.waitFor();
      await page.waitForFunction(() => window.__workbench.S.planDone);
      const settled = await page.locator('.orow.on .t b').textContent();
      await discardPreview(page, url, preview);
      assert.deepEqual({typed, clicked, settled, y:during.y},
        {typed:'0.9', clicked:'First face', settled:'First face', y:before.y});
    } finally {
      patch.resolve();
      replay.resolve();
    }
  } finally {
    await browser.close();
  }
});

test('choosing a cutter keeps spindle and feed inputs at their original coordinates', options, async () => {
  const {withBlankJob} = await import('./blank.mjs');
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page}) => {
    await page.locator('.addrow').first().click();
    await page.getByRole('searchbox', {name:'Search toolpaths'}).fill('Adaptive Roughing');
    await page.locator('.method .kindpick').filter({hasText:'Adaptive Roughing'}).click();
    const positions = () => Promise.all(['Spindle', 'Cutting', 'Ramp', 'Plunge'].map(async name => {
      const {x, y} = await page.getByLabel(name, {exact:true}).boundingBox();
      return {x,y};
    }));
    await page.locator('.toolpick').waitFor();
    const before = await positions();
    await page.locator('.toolpick').click();
    await page.locator('.drow[data-dpick="em6"]').dblclick();
    await page.getByRole('tab', {name:'Tool', exact:true}).click();
    await page.getByRole('button', {name:'Edit this tool in the Shop'}).waitFor();
    assert.deepEqual(await positions(), before);
  });
});
