// Exercise the shared point picker while switching between two operations.
import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { applyPreview, documentOf, jobWhen, previewStarted, shownPreview } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('Adaptive and Trace point picks stay with their operation after switching and reopening', {
  skip: !url && 'set CHIPWISE_WB_URL', timeout:120000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/dome.step', async ({page, jobId, edit}) => {
    page.setDefaultTimeout(15000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:1, top:0, bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none', origin:{custom:[0,0,13]}}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em4', name:'Prepared roughing',
        params:{heights:{bottom:{from:'stockTop', offset:-3}}, stepdown:2}}},
      {action:'add', body:{kind:'trace', setup:'top', toolId:'em2', name:'Projected mark',
        params:{depthFrom:'surface', traceDepth:0.25}, targets:{faces:[6]}}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em4', name:'Automatic roughing', enabled:false}},
    ]);
    const roughing = 'Prepared roughing', mark = 'Projected mark', automatic = 'Automatic roughing';
    const before = await jobWhen(page, url, jobId, job => job.setups[0].ops.length === 3);
    const [roughId, markId, automaticId] = before.setups[0].ops.map(op => op.id);
    const original = await documentOf(page, url, jobId);
    const editor = page.locator('.op-editor');
    const button = name => editor.getByRole('button', {name, exact:true});
    const open = async (name, tab) => {
      await page.locator('.orow').filter({hasText:name}).dblclick();
      await editor.getByRole('tab', {name:tab}).click();
    };
    const settled = async (preview, opId, check) => {
      const find = job => job.setups[0].ops.find(op => op.id === opId);
      const snapshot = await jobWhen(page, url, preview.jobId, job => check(find(job)), 100);
      await page.waitForFunction(rev => {
        const {S} = window.__workbench;
        return S.job?.rev === rev && !S.job.planning && !S.pending.size;
      }, snapshot.rev);
      return find(snapshot);
    };
    const pickCrown = async (x,y) => {
      await page.waitForFunction(() => !window.__workbench.viewport.tween);
      const [screenX, screenY] = await page.evaluate(([x,y]) => {
        const {viewport} = window.__workbench;
        const p = viewport.project([x,y,Math.sqrt(400-x*x-y*y)-20]);
        const rect = viewport.canvas.getBoundingClientRect();
        return [rect.left+p.x, rect.top+p.y];
      }, [x,y]);
      await page.mouse.click(screenX, screenY);
    };
    const point = [-8,0,13];
    const input = editor.getByLabel('Prepared start', {exact:true});
    await page.reload();
    await open(roughing, 'Linking');
    assert.equal(await input.inputValue(), '');
    await input.fill(point.join(', '));
    await input.press('Enter');
    const roughPreview = await previewStarted(page);
    await settled(roughPreview, roughId, op => !!op.params.preparedStart?.value);
    await applyPreview(page, url, roughPreview);
    const savedStart = await documentOf(page, url, jobId);
    assert.deepEqual(savedStart.ops[roughId].params.preparedStart.point, point);

    await page.reload();
    await open(roughing, 'Linking');
    await button('Replace prepared start').click();
    await page.waitForFunction(() => window.__workbench.S.valuePick?.key === 'preparedStart');
    await open(mark, 'Geometry');
    assert.equal(await page.evaluate(() => window.__workbench.S.valuePick), null);
    const pickState = () => page.evaluate(id => {
      const {S, viewport} = window.__workbench;
      const op = S.doc.ops.get(id);
      const setup = S.job?.setups.find(setup => setup.id === S.doc.opSetup.get(id));
      return {active:viewport.active, geometryTab:S.geometryTab, planning:S.job?.planning,
        edits:S.edits.size, setupFrame:setup?.frame, orientation:op?.orientation,
        selectionFrame:op?.readouts?.selectionFrame, picker:S.valuePick?.key ?? null};
    }, markId);
    const armGuide = async () => {
      await page.waitForFunction(() => {
        const {S} = window.__workbench;
        return S.job && !S.job.planning && !S.edits.size;
      });
      await button('Pick point').click();
      assert.equal((await pickState()).picker, 'traceGuide', JSON.stringify(await pickState()));
    };
    await armGuide();
    await page.keyboard.press('Escape');
    assert.equal((await pickState()).picker, null);
    assert.equal(await shownPreview(page), null);
    assert.deepEqual(await documentOf(page, url, jobId), savedStart);
    await armGuide();
    await pickCrown(-3,-1);
    const markPreview = await previewStarted(page);
    const first = await settled(markPreview, markId, op => op.targets?.traceGuide?.length === 1);
    const [x,y] = first.targets.traceGuide[0];
    assert.ok(Math.hypot(x+3, y+1) < 0.25, JSON.stringify(first.targets.traceGuide));
    await editor.getByLabel('New guide X').fill('4');
    await editor.getByLabel('New guide Y').fill('-1');
    await button('Add point').click();
    const projected = await settled(markPreview, markId, op => op.targets?.traceGuide?.length === 2);
    const guide = [[x,y],[4,-1]];
    assert.deepEqual(projected.targets.traceGuide, guide);
    await applyPreview(page, url, markPreview);

    const saved = await documentOf(page, url, jobId);
    assert.deepEqual(saved.ops[roughId], savedStart.ops[roughId]);
    assert.deepEqual(saved.ops[markId], original.ops[markId]);
    assert.deepEqual(saved.ops[automaticId], original.ops[automaticId]);
    assert.deepEqual(saved.engine.operations.find(op => op.id === automaticId),
      original.engine.operations.find(op => op.id === automaticId));
    assert.deepEqual(saved.engine.operations.find(op => op.id === markId).targets.traceGuide, guide);
    assert.equal(saved.engine.operations.find(op => op.id === roughId).targets?.traceGuide, undefined);
    await page.reload();
    await open(mark, 'Geometry');
    assert.equal(await editor.getByLabel('Depth from', {exact:true}).inputValue(), 'surface');
    assert.equal(await editor.getByLabel('X of guide point 2', {exact:true}).inputValue(), '4');
    const evidence = process.env.CHIPWISE_POINT_PICK_SCREENSHOTS;
    if (evidence) await page.screenshot({path:`${evidence}/trace.png`});
    await open(roughing, 'Linking');
    assert.deepEqual((await input.inputValue()).split(',').map(Number), point);
    assert.equal(await editor.getByRole('checkbox', {name:'Require this start'}).isChecked(), false);
    if (evidence) await page.screenshot({path:`${evidence}/adaptive.png`});
    assert.deepEqual(errors, []);
  });
});
