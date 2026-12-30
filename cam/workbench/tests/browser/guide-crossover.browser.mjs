// Discard a partial Slot, then machine a different open S and reopen its
// signed guide. Editing a Trace in the same job must preserve both guides.
import assert from 'node:assert/strict';
import { writeFile } from 'node:fs/promises';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import {
  applyPreview, assertBaseUntouched, discardPreview, documentOf, expectOk,
  jobWhen, previewStarted,
} from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

function nearestCut(path, [x,y]) {
  const segments = Buffer.from(path.segments, 'base64');
  assert.equal(segments.length, path.kinds.length * 24);
  let nearest = Infinity;
  for (const [i, kind] of path.kinds.entries()) {
    if (kind !== 'cut') continue;
    const at = i * 24;
    const [ax,ay,bx,by] = [0,4,12,16].map(offset => segments.readFloatLE(at + offset));
    const dx = bx - ax, dy = by - ay;
    const lengthSquared = dx*dx + dy*dy;
    const fraction = lengthSquared ? ((x-ax)*dx + (y-ay)*dy) / lengthSquared : 0;
    const t = Math.max(0, Math.min(1, fraction));
    nearest = Math.min(nearest, Math.hypot(x-ax-t*dx, y-ay-t*dy));
  }
  return nearest;
}

test('an open Slot discards an incomplete edit and keeps both arc signs across a Trace edit', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:150000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/tall-block.step', async ({page, job, jobId, edit}) => {
    page.setDefaultTimeout(15000);
    await page.setViewportSize({width:1440,height:1000});
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    const slotName = 'Asymmetric channel', traceName = 'Witness line';
    const oldTrace = [[-13,10],[-10,10]];
    await edit([
      {action:'settings', body:{stock:{mode:'offset',sides:0,top:2,bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none',origin:{custom:[0,0,30]}}},
      {action:'add', body:{kind:'slot',setup:'top',toolId:'em2',name:slotName,
        params:{heights:{bottom:{from:'stockTop',offset:-1}},leaveWalls:0,leaveFloors:0}}},
      {action:'add', body:{kind:'trace',setup:'top',toolId:'em2',name:traceName,
        params:{depthFrom:'surface',traceDepth:0.25},targets:{traceGuide:oldTrace}}},
    ]);
    const operation = (snapshot, name) => snapshot.setups[0].ops.find(op => op.name === name);
    const initial = await jobWhen(page,url,jobId,current => operation(current,traceName));
    const slotId = operation(initial,slotName).id;
    const traceId = operation(initial,traceName).id;
    const base = await documentOf(page,url,jobId);
    const savedOperation = (document,id) => document.engine.operations.find(op => op.id === id);
    const open = async name => {
      await page.getByRole('button',{name:new RegExp(name)}).dblclick();
      await page.getByRole('tab',{name:'Geometry',exact:true}).click();
    };
    const field = name => page.getByLabel(name,{exact:true});
    const button = name => page.getByRole('button',{name,exact:true});
    const addPoint = async (x,y) => {
      await field('New guide X').fill(String(x));
      await field('New guide Y').fill(String(y));
      await button('Add point').click();
    };
    const enter = async (key,value) => {
      await field(key).fill(String(value));
      await field(key).press('Enter');
    };
    let preview;
    const settle = async (name, check) => {
      const current = await jobWhen(page,url,preview.jobId,s => check(operation(s,name)),65);
      await page.waitForFunction(({id,rev}) => {
        const {S} = window.__workbench;
        return S.job?.jobId === id && S.job.rev === rev && !S.job.planning && !S.pending.size;
      }, {id:preview.jobId,rev:current.rev});
      return current;
    };
    const startCenterline = async () => {
      await field('Slot geometry').selectOption('centerline');
      preview = await previewStarted(page);
      await settle(slotName, op => op.params?.slotGuideMode?.value === 'centerline');
    };
    const paths = async (id, rev) => {
      const endpoint = new URL(`/api/jobs/${id}/toolpaths?setup=top&rev=${rev}`,url).href;
      return (await expectOk(await page.request.get(endpoint))).json();
    };

    await page.reload();
    await open(slotName);
    await startCenterline();
    await addPoint(-11,-10);
    const partial = await settle(slotName, op => op.targets?.slotGuides?.[0]?.[0]?.[0] === -11);
    assert.notEqual(operation(partial,slotName).status,'generated');
    assert.ok(!(await paths(preview.jobId,partial.rev)).ops.some(path => path.id === slotId));
    await assertBaseUntouched(page,url,preview,base);
    await discardPreview(page,url,preview);
    assert.deepEqual(await documentOf(page,url,jobId),base);

    await open(slotName);
    assert.equal(await field('Slot geometry').inputValue(),'outline');
    await startCenterline();
    assert.equal(await field('X of guide point 1').count(),0);
    await enter('Centerline slot width',2);
    await settle(slotName, op => op.params?.slotWidth?.value === 2);
    const points = [[-6,-6],[0,0],[9,9],[14,9]];
    for (const [i,[x,y]] of points.entries()) {
      await addPoint(x,y);
      await settle(slotName, op => op.targets?.slotGuides?.[0]?.length === i+1);
    }
    const bulge = Math.SQRT2 - 1;
    await enter('Arc degrees from point 1',90);
    await settle(slotName, op => op.targets?.slotGuides?.[0]?.[0]?.[2] > 0.4);
    await enter('Arc degrees from point 2',-90);
    await settle(slotName, op => op.targets?.slotGuides?.[0]?.[1]?.[2] < -0.4);
    await field('Start shape').selectOption('round');
    await settle(slotName, op => op.params?.slotStartEnd?.value === 'round');
    await field('Finish shape').selectOption('square');
    const generated = await settle(slotName, op => op.params?.slotFinishEnd?.value === 'square');
    const groove = operation(generated,slotName);
    assert.equal(groove.status,'generated',groove.reason);
    const [guide] = groove.targets.slotGuides;
    assert.deepEqual(guide.map(point => point.slice(0,2)),points);
    for (const [vertex, expected] of [bulge,-bulge,0,0].entries())
      assert.ok(Math.abs(guide[vertex][2] - expected) < 1e-10,JSON.stringify(guide));

    await applyPreview(page,url,preview);
    const saved = await documentOf(page,url,jobId);
    assert.deepEqual(savedOperation(saved,slotId).targets.slotGuides,[guide]);
    assert.deepEqual(savedOperation(saved,traceId),savedOperation(base,traceId));
    const ready = await jobWhen(page,url,jobId, current => operation(current,slotName).status === 'generated');
    const plannedPath = (await paths(jobId,ready.rev)).ops.find(path => path.id === slotId);
    assert.ok(plannedPath);
    // The two quadrants have radii 6 and 9, with centres at (-6,0)
    // and (9,0). Reflect their midpoints across their respective chords
    // to check for an accidentally flipped XY arc in the delivered path.
    const k = Math.SQRT1_2;
    const onGuide = [[-6+6*k,-6*k],[9-9*k,9*k]];
    const mirrored = [[-6*k,-6+6*k],[9*k,9-9*k]];
    for (const point of onGuide) assert.ok(nearestCut(plannedPath,point) < 0.08,JSON.stringify(point));
    for (const point of mirrored) assert.ok(nearestCut(plannedPath,point) > 1.5,JSON.stringify(point));
    assert.ok(nearestCut(plannedPath,[13,9]) < 0.02,'the square end stops one cutter radius back');
    assert.ok(nearestCut(plannedPath,[14,9]) > 0.95,'the cutter centre stays behind the square end');

    await page.reload();
    await open(slotName);
    assert.equal(await field('Arc degrees from point 1').inputValue(),'90');
    assert.equal(await field('Arc degrees from point 2').inputValue(),'-90');
    assert.equal(await field('Start shape').inputValue(),'round');
    assert.equal(await field('Finish shape').inputValue(),'square');
    if (process.env.CHIPWISE_OPEN_SLOT_CAPTURE) {
      await page.waitForFunction(() => {
        const {S} = window.__workbench;
        return S.sims.get('top')?.rev === S.job?.rev && !S.job?.planning;
      },null,{timeout:30000});
      await page.locator('.es-state').filter({hasText:'Previous path'}).waitFor({state:'hidden'});
      await page.getByRole('img',{name:'Slot guide in operation XY'}).scrollIntoViewIfNeeded();
      await page.screenshot({path:process.env.CHIPWISE_OPEN_SLOT_CAPTURE});
    }

    await open(traceName);
    assert.equal(await field('Slot geometry').count(),0);
    assert.equal(await field('Arc degrees from point 1').count(),0);
    assert.equal(await field('X of guide point 1').inputValue(),'-13');
    await enter('X of guide point 1',-14);
    preview = await previewStarted(page);
    const changed = await settle(traceName, op => op.targets?.traceGuide?.[0]?.[0] === -14);
    const traceGuide = [[-14,10],[-10,10]];
    assert.deepEqual(operation(changed,traceName).targets.traceGuide,traceGuide);
    assert.equal(operation(changed,traceName).targets.slotGuides,undefined);
    await applyPreview(page,url,preview);
    const final = await documentOf(page,url,jobId);
    assert.deepEqual(savedOperation(final,traceId).targets.traceGuide,traceGuide);
    assert.deepEqual(savedOperation(final,slotId),savedOperation(saved,slotId));
    await page.reload();
    await open(traceName);
    assert.equal(await field('X of guide point 1').inputValue(),'-14');
    assert.equal(await field('Arc degrees from point 1').count(),0);
    assert.deepEqual(errors,[]);
    if (process.env.CHIPWISE_OPEN_SLOT_FILE)
      await writeFile(process.env.CHIPWISE_OPEN_SLOT_FILE,await (await expectOk(await page.request.get(`${job}/file`))).body());
  });
});
