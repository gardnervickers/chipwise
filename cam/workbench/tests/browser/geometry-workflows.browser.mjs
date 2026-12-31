// Each toolpath's Geometry tab is the workflow its kind declares
// (schema.targets.geometry), on the drilled coupon. A contour offers faces and edges
// directly under its heading. Drill keeps seed references and an authored
// diameter query, and can pick a point in the operation frame.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('a guide and a hole kind each show their own selection', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1512, height:982}});
    page.setDefaultTimeout(30000);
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
      await page.getByRole('button', {name}).dblclick();
      await page.getByRole('tab', {name:/Geometry/}).click();
    };
    const pane = page.locator('.pbody');

    const pressed = async (row) => row.locator('button[aria-pressed="true"]').allTextContents();

    // Navigation can finish before the job and its manifest arrive.
    await open(/Guide/);
    await pane.getByRole('button', {name:'Selection', exact:true}).click();
    const guide = await spec('contour');
    assert.ok(guide?.label, 'the contour kind declares its selection');
    const guideRow = pane.getByRole('group', {name:guide.label, exact:true});
    await guideRow.waitFor();
    assert.equal(await pane.getByRole('alert').count(), 0);
    const faces = guideRow.getByRole('button', {name:'Wall faces', exact:true});
    const edges = guideRow.getByRole('button', {name:'Edges', exact:true});
    const draft = pane.locator('.geo .draft');
    const confirm = page.getByRole('group', {name:'Geometry selection', exact:true});
    assert.equal(await draft.getByLabel('Pick mode').inputValue(), 'closed');
    assert.deepEqual(await pressed(guideRow), ['Edges']);
    await faces.click();
    await draft.getByText('Wall', {exact:true}).waitFor();
    await draft.getByText('No faces yet').waitFor();
    assert.deepEqual(await pressed(guideRow), ['Wall faces']);
    assert.ok(await edges.isDisabled(), 'a second choice cannot replace an open draft');
    assert.ok(await confirm.getByRole('button', {name:'Add face set'}).isDisabled());
    await page.keyboard.press('Escape');
    await draft.waitFor({state:'detached'});
    assert.deepEqual(await pressed(guideRow), []);
    await edges.click();
    await draft.getByText('Follow contour', {exact:true}).waitFor();
    await draft.getByText('No edges yet').waitFor();
    assert.deepEqual(await pressed(guideRow), ['Edges']);
    await confirm.getByRole('button', {name:'Cancel'}).click();
    await draft.waitFor({state:'detached'});

    const holes = await spec('drill');
    const axial = holes?.roles.find((role) => role.id === 'axial');
    assert.ok(axial?.inputs.includes('axialSites'), 'the drill kind declares axial site selection');
    const bore = (await spec('bore'))?.roles.find((role) => role.id === 'axial');
    assert.ok(bore?.rimEdges && bore.modes.includes('all') && !bore.modes.includes('points'));
    const spot = (await spec('spot'))?.roles.find((role) => role.id === 'axial');
    assert.ok(spot?.conicalFaces && !spot.heightReferences);
    await open(/Holes op/);
    assert.ok(axial.modes.includes('points'), 'Drill advertises point selection');
    const mode = pane.getByLabel('Selection Mode');
    await mode.waitFor();
    assert.equal(await pane.locator('.geo .draft').count(), 0, 'opening Geometry does not start a pick');
    assert.equal(await pane.getByRole('button', {name:/^(Faces|Edges)$/}).count(), 0);

    await open(/Separate holes/);
    await mode.selectOption('faces');
    await pane.getByRole('button', {name:'Pick rims', exact:true}).waitFor();
    const operation = (snapshot) => snapshot.setups.flatMap((setup) => setup.ops).find((op) => op.name === 'Separate holes');
    const sites = pane.locator('.axial-sites details');
    const summary = sites.locator('summary');
    await summary.click();
    const disclosure = await sites.elementHandle();
    const stillOpen = () => disclosure.evaluate((element) => element.isConnected && element.open);
    await pane.getByRole('checkbox', {name:'Reverse Order'}).check();
    const preview = await previewStarted(page);
    const planned = async (check) => {
      const snapshot = await jobWhen(page, url, preview.jobId, (job) => check(operation(job)));
      await page.waitForFunction(({rev, op}) => {
        const {S} = window.__workbench;
        return S.job?.rev === rev && !S.job.planning && !S.pending.has(op);
      }, {rev:snapshot.rev, op:operation(snapshot).id});
      return snapshot;
    };
    await planned((op) => op?.targets.axial?.reverse === true);
    assert.ok(await stillOpen(), 'a control edit keeps the same disclosure through a preview fork');

    const same = pane.getByRole('checkbox', {name:'Select Same Diameter'});
    await same.check();
    let snapshot = await planned((op) => op?.targets.axial?.mode === 'sameDiameter');
    assert.deepEqual(operation(snapshot).targets.features, ['holes:6'], 'expansion preserves exactly the authored seed');
    await pane.getByRole('checkbox', {name:'Only Same Z Top Height'}).check();
    snapshot = await planned((op) => op?.targets.axial?.sameTop === true);
    assert.equal(Boolean(operation(snapshot).targets.axial.sameDepth), false);

    // Keep the request in flight so the pending render cannot race this check.
    await summary.click();
    const opened = await sites.elementHandle();
    const exclude = sites.getByRole('button', {name:/^Exclude /});
    const count = await exclude.count();
    assert.ok(count > 0);
    const sent = Promise.withResolvers();
    const release = Promise.withResolvers();
    await page.route('**/commands', async (route) => {
      sent.resolve();
      await release.promise;
      await route.continue();
    }, {times:1});
    try {
      await exclude.last().click();
      await sent.promise;
      assert.ok(await opened.evaluate((element) => element.isConnected && element.open));
      assert.equal(await exclude.count(), count);
      assert.ok(await exclude.last().isDisabled(), 'pending rows cannot issue another edit');
      const clear = pane.getByRole('button', {name:'Clear 1 exclusion'});
      assert.ok(await clear.isDisabled());
      const [clearBox, excludeBox] = await Promise.all([clear.boundingBox(), exclude.last().boundingBox()]);
      assert.ok(clearBox.y + clearBox.height <= excludeBox.y, 'clear stays above the site rows');
    } finally {
      release.resolve();
    }
    await planned((op) => op?.targets.axial?.exclude?.length === 1);
    assert.ok(await opened.evaluate((element) => element.isConnected && element.open));
    assert.equal(await exclude.count(), count - 1);

    await mode.selectOption('diameterRange');
    const minimum = pane.getByLabel('Minimum diameter (mm)');
    const range = pane.locator('form').filter({has:page.getByRole('button', {name:'Apply diameter range'})});
    const missing = form => form.locator('.fld[data-missing] input:required').count();
    assert.equal(await missing(range), 2);
    await minimum.fill('0');
    assert.equal(await missing(range), 1, 'zero is a supplied diameter');
    await range.getByRole('button', {name:'Cancel'}).click();
    assert.equal(await minimum.count(), 0, 'an unfinished range can be cancelled');
    await mode.selectOption('diameterRange');
    await minimum.fill('6');
    await pane.getByLabel('Maximum diameter (mm)').fill('6');
    await pane.getByRole('button', {name:'Apply diameter range'}).click();
    snapshot = await jobWhen(page, url, preview.jobId, (job) => operation(job)?.targets.axial?.mode === 'diameterRange');
    assert.deepEqual(operation(snapshot).targets.axial.range, {min:6, max:6});
    assert.deepEqual(operation(snapshot).targets.features ?? [], []);
    await page.waitForFunction(({rev, op}) => {
      const {S} = window.__workbench;
      return S.job?.rev === rev && !S.job.planning && !S.pending.has(op);
    }, {rev:snapshot.rev, op:operation(snapshot).id});

    assert.equal(await missing(range), 0, 'saved diameter bounds are complete');
    await mode.selectOption('points');
    const pointEditor = pane.getByRole('form', {name:'Hole point in operation coordinates'});
    assert.equal(await missing(pointEditor), 4);
    assert.equal(await minimum.count(), 0);
    const start = pane.getByRole('button', {name:'Pick start point'});
    await start.click();
    await pane.getByRole('button', {name:'Pick start point', pressed:true}).waitFor();
    const screenPoint = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const rect = viewport.canvas.getBoundingClientRect();
      for (const row of S.features.get(viewport.active) ?? []) {
        const point = row.opening?.center ?? row.centroid;
        if (!point) continue;
        const projected = viewport.project(point);
        const x = rect.left + projected.x, y = rect.top + projected.y;
        if (!projected.behind && document.elementFromPoint(x, y) === viewport.canvas && viewport.pick(x, y)) return {x, y};
      }
      return null;
    });
    assert.ok(screenPoint, 'the drilled coupon has a visible pick point');
    await page.mouse.click(screenPoint.x, screenPoint.y);
    await page.waitForFunction(() => document.querySelector('input[name="Start Z"]')?.value !== '');
    const coordinates = await Promise.all(['X', 'Y', 'Start Z'].map((axis) => pane.getByLabel(`${axis} (mm)`, {exact:true}).inputValue()));
    assert.ok(coordinates.every((value) => value !== '' && Number.isFinite(Number(value))));
    assert.equal(await missing(pointEditor), 1, 'a start pick supplies three coordinates');
    const bottom = Number(coordinates[2]) - 1;
    await pane.getByLabel('Tip bottom Z (mm)').fill(String(bottom));
    await pane.getByRole('button', {name:'Add point', exact:true}).click();
    snapshot = await jobWhen(page, url, preview.jobId, (job) => operation(job)?.targets.axial?.points?.length === 1);
    assert.deepEqual(operation(snapshot).targets.axial.points[0].position, coordinates.map(Number));
    assert.equal(operation(snapshot).targets.axial.points[0].bottomZ, bottom);
    const saved = await applyPreview(page, url, preview);
    assert.deepEqual(operation(saved).targets.axial.points, operation(snapshot).targets.axial.points);
  } finally {
    await browser.close();
  }
});
