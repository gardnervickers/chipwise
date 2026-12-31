import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, jobWhen, previewStarted } from './preview.mjs';
import { withBlankJob } from './blank.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('Adaptive offers Model bottom, signed offsets and an unpinned reset', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:90000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/pocket-hole.step', async ({page, job, jobId, edit}) => {
    page.setDefaultTimeout(12000);
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:1, top:0, bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em6', name:'Depth control',
        targets:{whole:true}, params:{stepdown:3, leaveFloors:0.25}}},
    ]);
    const op = result => result.setups[0]?.ops[0];
    const base = await jobWhen(page, url, jobId, result => op(result)?.status === 'generated');
    const before = op(base);
    const modelBottom = before.readouts.heights.levels.modelBottom;
    assert.equal(before.readouts.heights.bottom.defaultFrom, 'modelBottom');
    assert.equal(before.readouts.machiningTarget.exterior.floorZ, modelBottom);
    await page.setViewportSize({width:680, height:740});
    await page.reload();
    const unnamed = await page.evaluate(() => window.__workbench.S.manifest.data.toolpathKinds
      .flatMap(kind => (kind.schema?.heights?.heights ?? [])
        .filter(slot => slot.supported && !slot.defaultFrom && !slot.defaultLabel)
        .map(slot => `${kind.id}.${slot.key}`)));
    assert.deepEqual(unnamed, [], 'each editable height has a named suggested datum');
    await page.locator('.orow').filter({hasText:'Depth control'}).dblclick();
    const editor = page.locator('.op-editor');
    await editor.getByRole('tab', {name:'Passes', exact:true}).click();
    await editor.getByText('Maximum stepdown limits the vertical spacing between cutting levels. Bottom height sets the floor.').waitFor();
    assert.equal(await editor.locator('.adaptive-depth').count(), 0, 'default depth details stay in Heights');
    await editor.getByRole('tab', {name:'Heights', exact:true}).click();
    const banner = editor.locator('.adaptive-depth');
    assert.match(await banner.textContent(), /0.25 mm floor stock/);
    assert.ok(await banner.evaluate(el => el.scrollWidth <= el.clientWidth + 1));
    const bottom = editor.locator('.hrow').filter({has:page.locator('summary b', {hasText:'Bottom height'})});
    const from = bottom.getByLabel('From', {exact:true});
    await from.waitFor();
    assert.equal(await from.inputValue(), 'modelBottom');
    assert.match(await bottom.locator('summary').textContent(), /Default · model bottom/);
    const offset = bottom.getByLabel('Offset', {exact:true});
    await offset.fill('1');
    await offset.press('Enter');
    const preview = await previewStarted(page);
    const isPinned = result => op(result)?.params.heights?.value?.bottom?.offset === 1 && op(result)?.status === 'generated';
    const after = op(await jobWhen(page, url, preview.jobId, isPinned));
    assert.equal(after.readouts.machiningTarget.exterior.requestedFloorZ, modelBottom + 1);
    assert.equal(after.readouts.machiningTarget.exterior.tipZ, modelBottom + 1.25);
    assert.equal(after.params.stepdown.value, before.params.stepdown.value);
    await applyPreview(page, url, preview);
    if (!await editor.count()) {
      await page.locator('.orow').filter({hasText:'Depth control'}).dblclick();
      await editor.getByRole('tab', {name:'Heights', exact:true}).click();
    }
    await from.selectOption('stockBottom');
    const restoring = await previewStarted(page);
    const stockReferenced = result => op(result)?.status === 'generated' &&
      op(result)?.params.heights?.value?.bottom?.from === 'stockBottom';
    const carried = op(await jobWhen(page, url, restoring.jobId, stockReferenced));
    assert.equal(carried.params.heights.value.bottom.offset, 1);
    await bottom.getByRole('button', {name:'Reset bottom height', exact:true}).click();
    const isDefault = result => op(result)?.status === 'generated' && !op(result)?.params.heights?.value?.bottom;
    const reset = op(await jobWhen(page, url, restoring.jobId, isDefault));
    assert.equal(reset.readouts.machiningTarget.exterior.requestedFloorZ, modelBottom);
    await page.waitForFunction(() => {
      const field = document.querySelector('select[id$="bottom.from"]');
      const offset = document.querySelector('input[id$="bottom.offset"]');
      return field?.value === 'modelBottom' && offset?.value === '0';
    });
    await applyPreview(page, url, restoring);
    const saved = await (await page.request.get(`${job}/file`)).json();
    assert.equal(saved.ops[before.id].params.heights?.bottom, undefined);
  });
});

test('clearing a saved contact limit preserves the cutting floor', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:90000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/deep-pocket.step', async ({page, jobId, edit}) => {
    page.setDefaultTimeout(12000);
    const bottom = {from:'modelBottom', offset:1};
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:0, top:0, bottom:0}, workholding:'none'}},
      {action:'add', body:{kind:'parallel', setup:'top', toolId:'bm6', name:'Separate contact limit',
        params:{height:{top:5, bottom:-5}, heights:{bottom}, stepover:1}}},
    ]);
    const op = snapshot => snapshot.setups[0]?.ops.find(row => row.name === 'Separate contact limit');
    const band = snapshot => op(snapshot)?.readouts?.heights?.contactBand;
    const before = await jobWhen(page, url, jobId, snapshot => band(snapshot)?.bottom === -5);
    assert.equal(band(before).from, 'origin');
    assert.deepEqual(op(before).params.heights.value.bottom, bottom);
    await page.setViewportSize({width:680, height:740});
    await page.reload();
    await page.locator('.orow').filter({hasText:'Separate contact limit'}).dblclick();
    const editor = page.locator('.op-editor');
    await editor.getByRole('tab', {name:'Heights', exact:true}).click();
    const contact = editor.getByRole('region', {name:'Contact selection', exact:true});
    await contact.getByText('Lower contact limit from Origin', {exact:true}).waitFor();
    assert.equal(await contact.getByText('Z -5 mm', {exact:true}).count(), 1);
    assert.ok(await contact.evaluate(el => el.scrollWidth <= el.clientWidth + 1));
    await contact.getByRole('button', {name:'Clear contact limit', exact:true}).click();
    const preview = await previewStarted(page);
    const cleared = await jobWhen(page, url, preview.jobId, snapshot => op(snapshot) && !band(snapshot));
    assert.deepEqual(op(cleared).params.heights.value.bottom, bottom);
    assert.equal(op(cleared).params.heights.value.top.offset, 5);
    await contact.waitFor({state:'detached'});
    await applyPreview(page, url, preview);
  });
});

test('height labels stay beside the part without blocking camera controls', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  await withBlankJob('../../../fixtures/coupons/pocket-hole.step', async ({page, jobId, edit}) => {
    await edit([
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
      {action:'add', body:{kind:'facing', setup:'top', toolId:'em6', name:'Face stock'}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em6', name:'Rough pocket', params:{heights:{
        clearance:{from:'stockTop', offset:15}, retract:{from:'stockTop', offset:5}, feed:{from:'stockTop', offset:3},
      }}}},
    ]);
    await jobWhen(page, url, jobId, job => job.setups[0]?.ops.some(op => op.name === 'Rough pocket' && op.status === 'generated'));
    await page.reload();
    await page.locator('.orow').filter({hasText:'Rough pocket'}).dblclick();
    const editor = page.locator('.op-editor');
    await editor.getByRole('tab', {name:'Heights', exact:true}).click();
    const tags = page.locator('.ptag');
    await tags.first().waitFor();
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.planDone === `${S.jobId}:${S.job.rev}`;
    }, null, {timeout:15000});
    const home = page.getByRole('button', {name:'Home view', exact:true});
    const fit = page.getByRole('button', {name:'Fit selected cuts (F)', exact:true});
    for (const [width, height] of [[1480, 920], [1024, 680], [680, 740]]) {
      await page.setViewportSize({width, height});
      await page.waitForFunction(bottom => {
        const {viewport} = window.__workbench;
        return bottom ? viewport.editorInset?.[1] > 0 : viewport.editorInset?.[0] > 0;
      }, width === 680);
      await home.click();
      await page.waitForFunction(() => !window.__workbench.viewport.tween);
      await fit.click();
      await page.waitForFunction(() => !window.__workbench.viewport.tween);

      // Bring the high planes up against the navigation controls.
      const point = await page.evaluate(() => {
        const {viewport} = window.__workbench;
        const r = viewport.canvas.getBoundingClientRect();
        return {x:r.left + (r.width - viewport.editorInset[0]) / 3,
          y:r.top + (r.height - viewport.editorInset[1]) / 2};
      });
      await page.mouse.move(point.x, point.y);
      await page.mouse.down({button:'right'});
      await page.mouse.move(point.x + 32, point.y - 44, {steps:4});
      await page.mouse.up({button:'right'});
      // Observe the next painted frame so the projected leaders have settled.
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      const result = await tags.evaluateAll(elements => {
        const nav = document.querySelector('.navstack').getBoundingClientRect();
        const editor = document.querySelector('.op-editor').getBoundingClientRect();
        const view = document.querySelector('.view').getBoundingClientRect();
        const overlaps = (a, b) => a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom;
        const rects = elements.map(label => label.getBoundingClientRect());
        return {
          labels:elements.map(label => label.querySelector('b').textContent).sort(),
          navClear:!overlaps(nav, editor) && rects.every(rect => !overlaps(rect, nav)),
          editorClear:rects.every(rect => !overlaps(rect, editor)),
          tagsFit:rects.every((rect, i) => rect.left >= view.left && rect.top >= view.top &&
            rect.right <= view.right && rect.bottom <= view.bottom && rects.slice(i + 1).every(other => !overlaps(rect, other))),
        };
      });
      assert.deepEqual(result, {
        labels:['Bottom height', 'Clearance height', 'Feed height', 'Retract height'],
        navClear:true,
        editorClear:true,
        tagsFit:true,
      }, `${width} × ${height}`);
      await home.click();
    }
  });
});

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
    await page.getByRole('button', {name:/First face/}).dblclick();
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
    // Contour follows stock top until the operator overrides the reference.
    const top = row('Top height');
    await top.locator('summary').click();
    assert.equal(await top.getByLabel('From', {exact:true}).inputValue(), 'stockTop');
    assert.equal(Number(await top.getByLabel('Offset', {exact:true}).inputValue()), 0);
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
    await page.getByRole('button', {name:/Profile/}).first().dblclick();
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

test('copied contours resolve in their current setup and keep authored height picks', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/open-steps.step', import.meta.url));
    const request = async (method, endpoint, options) => {
      const response = await page.request.fetch(endpoint, {method, ...options});
      assert.ok(response.ok(), await response.text());
      return response.json();
    };
    const get = endpoint => request('GET', endpoint);
    const upload = async saved => {
      const {jobId} = await request('POST', jobs, {multipart:{
        file:{name:'open-steps.step', mimeType:'application/step', buffer},
        ...(saved ? {saved:JSON.stringify(saved)} : {}),
      }});
      const job = `${jobs}/${jobId}`;
      await jobWhen(page, url, jobId, snapshot => snapshot.file?.modelBounds);
      return job;
    };
    const init = job => request('POST', `${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top', fixture:'none'}},
    ]}});
    const add = async (job, operation) => (await request('POST', `${job}/ops`, {data:{setup:'top', ...operation}})).op;
    const ops = job => `${job}/ops`;
    const edit = async (job, id, data) => (await request('PATCH', `${ops(job)}/${id}`, {data})).op;
    const orient = (job, data) => request('PATCH', `${job}/setups/top`, {data});
    const operation = async (job, id) => (await get(job)).setups[0].ops.find(op => op.id === id);
    const at = (op, slot) => op?.readouts?.heights?.[slot]?.z;
    const levels = (op, bottom, feed) => {
      assert.equal(at(op, 'bottom'), bottom, JSON.stringify(op.readouts?.heights));
      assert.equal(at(op, 'feed'), feed);
    };
    const motion = async (job, op) => {
      const {ops} = await get(`${job}/toolpaths?ops=${op.n}`);
      assert.equal(ops.length, 1);
      const {segments, kinds, motions, toolAxis} = ops[0];
      assert.ok(Buffer.from(segments, 'base64').length > 0);
      return {segments, kinds, motions, toolAxis};
    };

    const job = await upload();
    await init(job);
    // Edges 13 and 10 of the open-steps coupon bound the two shelves.
    const ledge = edge => ({chains:[{edges:[`edge-${edge}`], closed:false, side:'outside'}]});
    const contour = {kind:'contour', toolId:'em4', name:'Upper ledge', targets:ledge(13)};
    const upper = await add(job, contour);
    assert.equal(upper.status, 'generated', upper.reason);
    levels(upper, -5.3, -0.3);
    const duplicate = await request('POST', `${ops(job)}/${upper.id}/duplicate`, {data:{}});
    const id = duplicate.op.id;
    await edit(job, upper.id, {enabled:false});
    const lowerSpec = {...contour, name:'Lower ledge', targets:ledge(10)};
    const lower = await edit(job, id, {name:lowerSpec.name, targets:lowerSpec.targets});
    assert.equal(lower.status, 'generated', lower.reason);
    levels(lower, -8.75, -3.75);

    await orient(job, {faceUp:'bottom'});
    const flipped = await operation(job, id);
    levels(flipped, -7.25, -2.25);
    assert.equal(flipped.status, 'refused');
    assert.match(flipped.reason, /cannot be certified clear of the part/i);

    const bottom = {from:'selection', point:[0,-18,6.25], offset:0.25};
    const explicit = await edit(job, id, {params:{heights:{bottom}}});
    levels(explicit, -7, -2.25);
    await orient(job, {faceUp:'top', turn:1});
    const turned = await operation(job, id);
    assert.equal(turned.status, 'generated', turned.reason);
    levels(turned, -8.5, -3.75);

    const facingSpec = {kind:'facing', name:'Face stock', toolId:'em6'};
    const automaticFacing = await add(job, facingSpec);
    assert.equal(automaticFacing.status, 'generated', automaticFacing.reason);
    const automaticFacingMotion = await motion(job, automaticFacing);
    const heights = {clearance:{from:'stockTop', offset:15}, retract:{from:'stockTop', offset:4}};
    const facing = await edit(job, automaticFacing.id, {params:{heights}});
    assert.equal(facing.status, 'generated', facing.reason);
    assert.equal(at(facing, 'clearance') - facing.readouts.heights.levels.stockTop, 15);
    assert.equal(at(facing, 'retract') - facing.readouts.heights.levels.stockTop, 4);
    assert.notDeepEqual(await motion(job, facing), automaticFacingMotion);

    const saved = await get(`${job}/file`);
    assert.deepEqual(saved.ops[id].params.heights, {bottom});
    assert.deepEqual(saved.ops[facing.id].params.heights, heights);
    assert.ok(saved.engine.setups.every(setup => !Object.hasOwn(setup, 'heights')));
    const reopened = await upload(saved);
    await jobWhen(page, url, reopened.split('/').at(-1), snap => snap.setups[0]?.ops.some(op => op.id === id && op.status === 'generated'));
    const fresh = await upload();
    await init(fresh);
    await orient(fresh, {faceUp:'top', turn:1});
    const fromScratch = await add(fresh, {...lowerSpec, params:{heights:{bottom}}});
    const freshFacing = await add(fresh, {...facingSpec, params:{heights}});
    assert.equal(fromScratch.status, 'generated', fromScratch.reason);
    assert.equal(freshFacing.status, 'generated', freshFacing.reason);
    for (const [actual, freshOp] of [[turned, fromScratch], [facing, freshFacing]]) {
      const expected = await motion(job, actual);
      assert.deepEqual(await motion(reopened, await operation(reopened, actual.id)), expected);
      assert.deepEqual(await motion(fresh, freshOp), expected);
    }

    await page.goto(`${url}#job=${reopened.split('/').at(-1)}`);
    await page.getByRole('button', {name:/Lower ledge/}).dblclick();
    await page.getByRole('tab', {name:/Heights/}).click();
    const row = label => page.locator('.hrow').filter({has:page.locator('summary b', {hasText:label})});
    await row('Bottom height').getByLabel('From', {exact:true}).waitFor();
    assert.equal(await row('Bottom height').getByLabel('From', {exact:true}).inputValue(), 'selection');
    const offset = row('Bottom height').getByLabel('Offset', {exact:true});
    assert.equal(Number(await offset.inputValue()), 0.25);
    assert.equal(await row('Feed height').getByLabel('From', {exact:true}).inputValue(), 'contour');
    await offset.fill('0.5');
    await offset.press('Enter');
    const preview = await previewStarted(page);
    await jobWhen(page, url, preview.jobId, snap => at(snap.setups[0]?.ops.find(op => op.id === id), 'bottom') === -8.25);
    await applyPreview(page, url, preview);
    const edited = await get(`${reopened}/file`);
    assert.deepEqual(edited.ops[id].params.heights, {bottom:{...bottom, offset:0.5}});
  } finally {
    await browser.close();
  }
});
