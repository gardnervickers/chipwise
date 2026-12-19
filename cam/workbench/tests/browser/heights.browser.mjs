import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('scrubbing across toolpaths clears the previous height planes', {skip:!url && 'set CHIPWISE_WB_URL', timeout:35000}, async () => {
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

    for (let i = 0; i < 90; i++) {
      const current = await (await page.request.get(job)).json();
      if (current.file?.modelBounds || current.file?.bounds) break;
      assert.ok(!current.readError, current.readError);
      await page.waitForTimeout(100);
    }
    const added = await page.request.post(`${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top'}},
      {action:'add', body:{kind:'facing', setup:'top', toolId:'em6', name:'First face'}},
      {action:'add', body:{kind:'contour', setup:'top', toolId:'em6', name:'Profile'}},
    ]}});
    assert.ok(added.ok(), await added.text());
    await page.goto(`${url}#job=${jobId}`);
    const track = page.getByRole('slider', {name:'Position in the job'});
    await track.locator('.seg').nth(1).waitFor({state:'attached', timeout:15000});
    await page.getByRole('button', {name:/First face/}).click();
    const heights = page.getByRole('tab', {name:/Heights/});
    await heights.click();
    const tags = page.locator('.ptag');
    await tags.first().waitFor();
    await track.press('Home');
    assert.ok(await tags.count());
    await track.press('End');
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.doc.ops.get(S.selected)?.name === 'Profile';
    });
    assert.deepEqual(await tags.allTextContents(), []);
    await heights.click();
    await tags.first().waitFor();

    const row = (label) => page.locator('.hrow').filter({has:page.locator('summary b', {hasText:label})});
    // An automatic top stays collapsed and has no offset until a reference is chosen.
    const top = row('Top height');
    await top.locator('summary').click();
    assert.equal(await top.getByLabel('From', {exact:true}).inputValue(), '');
    assert.equal(await top.getByLabel('Offset', {exact:true}).count(), 0);
    for (const [label, from, offset] of [['Feed height','contour',5], ['Bottom height','contour',0]]) {
      const datum = row(label).getByLabel('From', {exact:true});
      await datum.waitFor();
      assert.equal(await datum.inputValue(), from);
      assert.equal(Number(await row(label).getByLabel('Offset', {exact:true}).inputValue()), offset);
    }
    const visible = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const paths = viewport.setups.get(viewport.active).paths;
      return {selection:S.selected, ids:[...paths.ops].filter(([,p]) => p.edge.visible && p.core.visible).map(([id]) => id)};
    });
    assert.deepEqual(visible.ids, [visible.selection]);

    // A warning selects its own operation without following the clock.
    // Inject a marker so this UI check needs no failing machining plan.
    // Wait for replay to load its own findings first. That replaces both
    // the timeline and the markers, even when there were no findings.
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.planDone === `${S.jobId}:${S.job.rev}` && S.sims.get(S.timeline.spans[0].setup)?.timeline.verified;
    }, null, {timeout:15000});
    await page.evaluate(() => {
      const {S, redraw} = window.__workbench;
      const {op, setup, t0, t1} = S.timeline.spans[0];
      const marker = {key:'test', text:'First face warning', op, setup, t:(t0 + t1) / 2};
      S.stops = {timeline:S.timeline, doc:S.doc, list:[marker]};
      redraw();
    });
    await track.getByRole('button', {name:'First face warning'}).click();
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.doc.ops.get(S.selected)?.name === 'First face';
    });
    assert.deepEqual(await tags.allTextContents(), []);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      const paths = viewport.setups.get(viewport.active).paths;
      return !S.selected && paths.ops.size === 2 && [...paths.ops.values()].every(p => p.edge.visible && p.core.visible);
    });
    await page.getByRole('button', {name:/Profile/}).first().click();
    await page.getByRole('tab', {name:/Passes/}).click();
    const multiple = page.getByRole('checkbox', {name:/Multiple depths/});
    const step = page.locator('input[id$="-stepdown"]');
    assert.equal(await multiple.isChecked(), false);
    assert.equal(await step.isVisible(), false);
    await multiple.check();
    await step.waitFor();
    await multiple.uncheck();
    await step.waitFor({state:'hidden'});
  } finally {
    await browser.close();
  }
});
