// Each toolpath's Geometry tab is the workflow its kind declares
// (schema.targets.geometry), on the drilled coupon. A contour offers faces and edges
// directly under its heading. A hole kind uses its features box only, with
// Same diameter shown only while it picks.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { expectOk, jobWhen } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('a guide and a hole kind each show their own selection', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1512, height:982}});
    page.setDefaultTimeout(5000);
    page.on('pageerror', (error) => console.error(error));
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/holes.step', import.meta.url));
    const {jobId} = await (await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'holes.step', mimeType:'application/step', buffer},
    }}))).json();
    const job = `${jobs}/${jobId}`;
    for (let i = 0; i < 90; i++) {
      const current = await (await page.request.get(job)).json();
      if (current.file?.modelBounds || current.file?.bounds) break;
      assert.ok(!current.readError, current.readError);
      await page.waitForTimeout(100);
    }
    await expectOk(await page.request.post(`${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top'}},
      {action:'add', body:{kind:'contour', setup:'top', toolId:'em6', name:'Guide'}},
      {action:'add', body:{kind:'drill', setup:'top', toolId:'drill6', name:'Holes op'}},
    ]}}));
    // Wait for recognition before referring to a feature in the new setup.
    await jobWhen(page, url, jobId, (snapshot) => snapshot.setups.length === 1);
    await expectOk(await page.request.post(`${job}/ops`, {data:{
      kind:'drill', setup:'top', toolId:'drill5', name:'Separate holes', targets:{features:['holes:6']},
    }}));
    await page.goto(`${url}#job=${jobId}`);
    const spec = (kind) => page.evaluate((k) => window.__workbench.S.manifest.kind(k).schema.targets.geometry, kind);
    const open = async (name) => {
      await page.getByRole('button', {name}).click();
      await page.getByRole('tab', {name:/Geometry/}).click();
    };
    const pane = page.locator('.pbody');

    const pressed = async (row) => row.locator('button[aria-pressed="true"]').allTextContents();

    // Navigation can finish before the job and its manifest arrive.
    await open(/Guide/);
    const guide = await spec('contour');
    assert.ok(guide?.label, 'the contour kind declares its selection');
    const guideRow = pane.getByRole('group', {name:guide.label, exact:true});
    await guideRow.waitFor();
    assert.equal(await pane.getByRole('alert').count(), 0);
    const faces = guideRow.getByRole('button', {name:'Faces', exact:true});
    const edges = guideRow.getByRole('button', {name:'Edges', exact:true});
    const draft = pane.locator('.geo .draft');
    const before = await pressed(guideRow);
    assert.equal(await draft.count(), 0, 'opening Geometry never starts a pick');
    await faces.click();
    await draft.getByText('New face set').waitFor();
    assert.deepEqual(await pressed(guideRow), ['Faces']);
    assert.ok(await edges.isDisabled(), 'a second choice cannot replace an open draft');
    assert.ok(await draft.getByRole('button', {name:'Add face set'}).isDisabled());
    await page.keyboard.press('Escape');
    await draft.waitFor({state:'detached'});
    assert.deepEqual(await pressed(guideRow), before);
    await edges.click();
    await draft.getByText('New chain').waitFor();
    assert.deepEqual(await pressed(guideRow), ['Edges']);
    await draft.getByRole('button', {name:'Cancel'}).click();
    await draft.waitFor({state:'detached'});

    const holes = await spec('drill');
    assert.ok(holes?.label && holes.featureMode === 'holes', 'the drill kind picks holes in its features box');
    await open(/Holes op/);
    const row = pane.getByRole('group', {name:holes.label, exact:true});
    await row.waitFor();
    assert.equal(await pane.getByRole('alert').count(), 0);
    assert.equal(await pane.getByRole('button', {name:/^(Faces|Edges)$/}).count(), 0, 'no chain or face set builder');
    assert.equal(await pane.locator('.geo').count(), 0, 'no empty item list');
    assert.equal(await pane.getByText('Same diameter').count(), 0, 'its option waits until it picks');
    // A saved toolpath with no picks reads as running on its scope, if the kind has one.
    const scope = await page.evaluate(() => {
      const {S} = window.__workbench;
      const t = S.manifest.kind('drill').schema.targets;
      return t.minCount > 0 ? null : t.geometry.scope?.label ?? null;
    });
    assert.deepEqual(await pressed(row), scope ? [scope] : []);
    await row.getByRole('button', {name:'Select', exact:true}).click();
    await pane.locator('.pick.live').waitFor();
    assert.deepEqual(await pressed(row), ['Select'], 'picking reads as chosen, never the scope with it');
    await pane.getByText('Same diameter').waitFor();
    const same = pane.getByRole('checkbox', {name:'Same diameter'});
    await same.check();
    assert.ok(await same.isChecked());
    await open(/Separate holes/);
    await row.getByRole('button', {name:'Select', exact:true}).click();
    await same.waitFor();
    assert.equal(await same.isChecked(), false, 'a new operation starts with one hole per click');
    // The option works before and after a pick. Removing the last selected
    // feature must leave the checkbox at the same position under the pointer.
    const remove = pane.getByRole('button', {name:/^Stop cutting /});
    await remove.waitFor();
    const position = await same.boundingBox();
    await remove.click();
    await remove.waitFor({state:'detached'});
    assert.deepEqual(await same.boundingBox(), position, 'changing the selection must not move the picking controls');
    if (scope) {
      await row.getByRole('button', {name:scope, exact:true}).click();
      await pane.locator('.pick.live').waitFor({state:'detached'});
      assert.deepEqual(await pressed(row), [scope]);
    }
  } finally {
    await browser.close();
  }
});
