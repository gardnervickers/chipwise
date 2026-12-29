import assert from 'node:assert/strict';
import test from 'node:test';
import { toModel, toWork } from '../../contracts/items.js';
import { withBlankJob } from './blank.mjs';
import { applyPreview, documentOf, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('Adaptive can pick an opening, change its position, require it and return to automatic', {
  skip: !url && 'set CHIPWISE_WB_URL', timeout:120000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/pocket-hole.step', async ({page, jobId, edit}) => {
    page.setDefaultTimeout(12000);
    page.on('pageerror', error => console.error(error));
    await edit([
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em6', name:'Pocket entry'}},
    ]);
    const op = job => job.setups[0].ops[0];
    const base = await jobWhen(page, url, jobId, job => !!op(job));
    const id = op(base).id;
    assert.equal(op(base).status, 'generated');
    await page.reload();
    await page.locator('.orow').filter({hasText:'Pocket entry'}).dblclick();
    const editor = page.locator('.op-editor');
    await editor.getByRole('tab', {name:/Linking/}).click();
    const entry = editor.getByRole('region', {name:'Entry & leads'});
    const transfers = editor.getByRole('region', {name:'Between cuts'});
    const input = entry.getByLabel('Prepared start', {exact:true});
    const must = entry.getByRole('checkbox', {name:'Require this start'});
    await entry.getByRole('checkbox', {name:'Outside entry only'}).waitFor();
    await transfers.getByLabel('Stay down within', {exact:true}).waitFor();
    await transfers.getByLabel('No-engagement feed', {exact:true}).waitFor();
    assert.equal(await input.inputValue(), '');
    assert.equal(await must.count(), 0);
    await editor.getByRole('button', {name:'Pick prepared start', exact:true}).click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return !viewport.tween && S.features.get(viewport.active)?.some(row => row.opening?.center);
    });
    const pick = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const rect = viewport.canvas.getBoundingClientRect();
      for (const row of S.features.get(viewport.active)) {
        const center = row.opening?.center;
        if (!center) continue;
        const point = viewport.project(center);
        const x = rect.left + point.x, y = rect.top + point.y;
        if (!point.behind && document.elementFromPoint(x, y) === viewport.canvas) return {x, y, center};
      }
    });
    assert.ok(pick, 'a hole centre is visible');
    // Aim slightly off centre, as an operator would.
    await page.mouse.click(pick.x + 2, pick.y + 1);
    const preview = await previewStarted(page);
    const wait = async (check) => {
      const result = await jobWhen(page, url, preview.jobId, job => check(op(job)), 100);
      await page.waitForFunction(({rev,id}) => {
        const {S} = window.__workbench;
        return S.job?.rev === rev && !S.job.planning && !S.pending.has(id);
      }, {rev:result.rev, id});
      return op(result);
    };
    const selected = await wait(row => !!row.params.preparedStart?.value?.point);
    // A hole in the model is not a hole in the incoming blank.
    assert.ok(selected.readouts.roughingStart.fallbackReason);
    const point = selected.params.preparedStart.value.point;
    assert.deepEqual((await input.inputValue()).split(',').map(Number), point);
    const expected = toModel(base.setups[0].frame, pick.center).map(x => Math.round(x * 1e4) / 1e4);
    assert.deepEqual(point, expected);
    console.log('centre', expected, 'stored', point, 'resolved', selected.readouts.roughingStart);
    await editor.getByText(/Automatic entry used/).waitFor();
    assert.match(await editor.innerText(), /first cutting level/);
    await editor.getByRole('button', {name:'Replace prepared start'}).click();
    await page.keyboard.press('Escape');
    await input.fill('1.25, -2, 3');
    await input.press('Enter');
    const changed = await wait(row => row.params.preparedStart?.value?.point[0] === 1.25);
    assert.deepEqual(changed.params.preparedStart.value.point, [1.25,-2,3]);
    await must.check();
    const blocked = await wait(row => row.params.requirePreparedStart.value === true);
    assert.equal(blocked.status, 'refused');
    assert.match(blocked.refusal.detail, /Required prepared start blocked/);
    await applyPreview(page, url, preview);
    const stored = (await documentOf(page, url, jobId)).ops[id].params;
    assert.deepEqual(stored.preparedStart.point, [1.25,-2,3]);
    assert.equal(stored.requirePreparedStart, true);
    await page.reload();
    await page.locator('.orow').filter({hasText:'Pocket entry'}).dblclick();
    await editor.getByRole('tab', {name:/Linking/}).click();
    assert.ok(await must.isChecked());
    await editor.getByRole('button', {name:'Clear prepared start'}).click();
    const reset = await previewStarted(page);
    await jobWhen(page, url, reset.jobId, job => op(job).status === 'generated' && !op(job).params.preparedStart?.value,100);
    await applyPreview(page, url, reset);
    const automatic = (await documentOf(page, url, jobId)).ops[id]?.params ?? {};
    assert.equal(automatic.preparedStart, undefined);
    assert.equal(automatic.requirePreparedStart, undefined);
  });
});

test('a drill point above an open pocket is pickable before Adaptive, even without a model hole', {
  skip: !url && 'set CHIPWISE_WB_URL', timeout:120000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/deep-boss-pocket.step', async ({page, jobId, edit}) => {
    page.setDefaultTimeout(15000);
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:0, top:0, bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
    ]);
    const {frame} = (await jobWhen(page, url, jobId)).setups[0];
    const points = [-10,10].map(x => ({id:x < 0 ? 'left' : 'right', position:toWork(frame, [x,0,12]),
      bottomZ:toWork(frame, [x,0,4])[2]}));
    await edit([
      {action:'add', body:{kind:'drill', setup:'top', toolId:'drill9', name:'Pilots', targets:{axial:{mode:'points', points}}}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em4', name:'Around boss',
        params:{heights:{bottom:{from:'stockTop', offset:-10}}, stepdown:5, stepover:0.8, leaveWalls:0.3, leaveFloors:0.2}}},
    ]);
    const ops = (await jobWhen(page, url, jobId, job => job.setups[0].ops.length === 2)).setups[0].ops;
    for (const row of ops) assert.equal(row.status, 'generated', row.reason);
    assert.equal(ops[0].resolvedTargets.axialSites.length, 2);
    await page.reload();
    await page.locator('.orow').filter({hasText:'Around boss'}).dblclick();
    const editor = page.locator('.op-editor');
    await editor.getByRole('tab', {name:/Linking/}).click();
    await editor.getByRole('button', {name:'Pick prepared start', exact:true}).click();
    await page.waitForFunction(() => !window.__workbench.viewport.tween);
    const pick = await page.evaluate(position => {
      const {viewport} = window.__workbench;
      const rect = viewport.canvas.getBoundingClientRect();
      const point = viewport.project(position);
      const x = rect.left + point.x, y = rect.top + point.y;
      return {x, y, visible:document.elementFromPoint(x, y) === viewport.canvas};
    }, points[1].position);
    assert.ok(pick.visible);
    await page.mouse.click(pick.x + 1, pick.y + 1);
    const preview = await previewStarted(page);
    const chosen = (await jobWhen(page, url, preview.jobId, job =>
      !!job.setups[0].ops[1].params.preparedStart?.value, 120)).setups[0].ops[1];
    assert.deepEqual(chosen.params.preparedStart.value.point, [10,0,12]);
    assert.equal(chosen.status, 'generated', chosen.reason);
    assert.equal(chosen.readouts.roughingStart.fallbackReason, null);
    await editor.getByText(/Entered at operation/).waitFor();
    await applyPreview(page, url, preview);
    const saved = (await documentOf(page, url, jobId)).ops[chosen.id].params;
    assert.deepEqual(saved.preparedStart.point, [10,0,12]);
  });
});
