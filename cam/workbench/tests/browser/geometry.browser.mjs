// The connected geometry picker on a contour of the cube, driven with the
// mouse at the projected middles of two opposite edges of the top face.
// Edges come from the part as the view shows it; no IDs or positions are
// assumed. The route between them runs along the top face, so it is planar.
// Adding the chain previews it in a child job; Apply commits it.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, assertBaseUntouched, expectOk, inputsOf, jobWhen, previewStarted, readJob, shownPreview } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('edges join by their shortest route, and a reversed chain keeps its offset side and extended ends', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1512, height:982}});
    page.setDefaultTimeout(5000);
    page.on('pageerror', (error) => console.error(error));
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/step-units/cube-mm.step', import.meta.url));
    const opened = await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'cube-mm.step', mimeType:'application/step', buffer},
    }}));
    const {jobId} = await opened.json();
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
      {action:'add', body:{kind:'contour', setup:'top', toolId:'em6', name:'Profile'}},
      {action:'add', body:{kind:'facing', setup:'top', toolId:'em6', name:'Face coupon'}},
    ]}}));
    const profileOf = (snapshot) => snapshot.setups.flatMap((s) => s.ops).find((op) => op.name === 'Profile');
    const targets = async (id = jobId) => profileOf(await readJob(page, url, id)).targets ?? null;
    const before = await targets();

    await page.goto(`${url}#job=${jobId}`);
    const profile = page.getByRole('button', {name:/Profile/});
    await profile.dblclick({timeout:20000});
    const tab = page.getByRole('tab', {name:/Geometry/});
    await tab.click();
    const mode = page.getByLabel('Pick mode');
    const start = async () => {
      await page.getByRole('button', {name:'Selection', exact:true}).click();
      await page.locator('.pbody .geo-choice').getByRole('button', {name:'Edges', exact:true}).click();
      await mode.selectOption('open');
    };
    await mode.waitFor();
    assert.equal(await mode.inputValue(), 'closed');
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.some((f) => f.id.startsWith('edge-'));
    });

    // Two edges of the highest face that share no vertex, both in sight
    // at their middles with nothing over the canvas there.
    const [first, far] = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect();
      const edges = S.features.get(viewport.active).filter((f) => f.id.startsWith('edge-') && f.vertices?.length === 2 && f.points?.length > 1);
      const top = Math.max(...edges.flatMap((e) => e.points.map((p) => p[2])));
      const shown = edges.filter((e) => e.points.every((p) => Math.abs(p[2] - top) < 1e-6)).flatMap((e) => {
        const mid = e.points[0].map((v, k) => (v + e.points.at(-1)[k]) / 2);
        const p = viewport.project(mid), x = r.left + p.x, y = r.top + p.y;
        return !p.behind && viewport.seen(mid) && document.elementFromPoint(x, y) === viewport.canvas ? [{id:e.id, vertices:e.vertices, x, y}] : [];
      });
      for (const a of shown) for (const b of shown) if (!a.vertices.some((v) => b.vertices.includes(v))) return [a, b];
      return [];
    });
    assert.ok(first && far, 'two opposite top edges in sight');

    const draft = page.locator('.geo .draft');
    const confirm = page.getByRole('group', {name:'Geometry selection', exact:true});
    // The draft's count and shape, as its heading shows them.
    const tally = draft.locator('.tally');
    const rung = page.locator('.lens .rung');
    const shows = (count, shape) => tally.filter({hasText:new RegExp(`^${count}\\s*${shape}$`)}).waitFor();
    const take = async (edge) => { await page.mouse.move(edge.x, edge.y); await page.mouse.click(edge.x, edge.y); };

    // An empty contour arms a whole loop on opening Geometry. Leaving the
    // tab gives up the viewport, and returning leaves the empty pick usable.
    const picking = () => page.evaluate(() => window.__workbench.viewport.activePicker);
    assert.match(await picking(), /\/geometry$/);
    await page.getByRole('tab', {name:/Heights/}).click();
    assert.equal(await picking(), null);
    await tab.click();
    await page.mouse.move(first.x, first.y);
    await rung.filter({hasText:'Closed chain · 4 edges'}).waitFor();
    await page.mouse.click(first.x, first.y);
    await shows('4 edges', 'Closed');
    const initial = () => page.evaluate(() => {
      const {S} = window.__workbench;
      return S.geometryEditors.get(S.selected).editor.draft.chain;
    });
    const loop = await initial();
    assert.ok(loop.edges.includes(first.id) && loop.edges.includes(far.id));
    await draft.getByRole('button', {name:'Inside', exact:true}).click();
    await draft.getByRole('button', {name:'Reverse chain', exact:true}).click();
    assert.equal((await initial()).side, 'inside');
    assert.notEqual((await initial()).reversed, loop.reversed);
    await take(far);
    await tally.getByText('No edges yet').waitFor();
    await draft.getByRole('button', {name:'Undo pick'}).click();
    await shows('4 edges', 'Closed');
    assert.equal((await initial()).side, 'inside');
    await confirm.getByRole('button', {name:'Cancel'}).click();
    await draft.waitFor({state:'detached'});

    await page.getByRole('button', {name:'Selection', exact:true}).click();
    await page.locator('.pbody .geo-choice').getByRole('button', {name:'Edges', exact:true}).click();
    await mode.selectOption('single');
    await take(first);
    await shows('1 edge', 'Open');
    assert.equal(await draft.getByRole('button', {name:'Auto close'}).count(), 0);
    await take(far);
    await shows('1 edge', 'Open');
    assert.deepEqual((await initial()).edges, [first.id]);
    await confirm.getByRole('button', {name:'Cancel'}).click();
    await draft.waitFor({state:'detached'});

    await start();
    await page.mouse.move(first.x, first.y);
    await rung.filter({hasText:'+1 edge'}).waitFor();
    await page.mouse.click(first.x, first.y);
    await shows('1 edge', 'Open');

    await page.getByRole('button', {name:/Face coupon/}).dblclick();
    await tab.click();
    await draft.waitFor({state:'detached'});
    assert.deepEqual(await targets(), before);
    assert.equal(await shownPreview(page), null);
    await profile.dblclick();
    await tab.click();
    await shows('1 edge', 'Open');

    // Hover proposes the route along the top face and leaves the draft alone.
    await page.mouse.move(far.x, far.y);
    await rung.filter({hasText:'+2 edges'}).waitFor();
    const plan = await page.evaluate(() => window.__workbench.S.geoAim.plan.path);
    assert.ok(plan.includes(far.id) && !plan.includes(first.id));
    await shows('1 edge', 'Open');
    await page.mouse.click(far.x, far.y);
    await shows('3 edges', 'Open');

    // One Undo pick takes the whole route back and Redo pick brings it again,
    // as do the keys; Auto close takes the last top edge.
    await draft.getByRole('button', {name:'Undo pick'}).click();
    await shows('1 edge', 'Open');
    await draft.getByRole('button', {name:'Redo pick'}).click();
    await shows('3 edges', 'Open');
    await page.keyboard.press('Control+z');
    await shows('1 edge', 'Open');
    await page.keyboard.press('Control+Shift+z');
    await shows('3 edges', 'Open');
    await draft.getByRole('button', {name:'Auto close'}).click();
    await shows('4 edges', 'Closed');
    await draft.getByRole('button', {name:'Undo pick'}).click();
    await shows('3 edges', 'Open');

    await confirm.getByRole('button', {name:'Cancel'}).click();
    await draft.waitFor({state:'detached'});
    assert.deepEqual(await targets(), before, 'Cancel saves nothing');
    assert.equal(await shownPreview(page), null, 'Cancel starts no preview');

    // Reversing turns the travel round, so the offset changes sign and the
    // extensions swap: each stays on the same side and the same physical end.
    await start();
    await take(first);
    await shows('1 edge', 'Open');
    await take(far);
    await shows('3 edges', 'Open');
    const left = draft.getByRole('button', {name:'Left', exact:true});
    const right = draft.getByRole('button', {name:'Right', exact:true});
    await left.click();
    await draft.getByRole('button', {name:'Flip cutter side'}).click();
    assert.equal(await right.getAttribute('aria-pressed'), 'true');
    await draft.getByRole('button', {name:'Center', exact:true}).click();
    const offset = draft.getByLabel(/Centerline offset/);
    const startExt = draft.getByLabel('Start extension'), endExt = draft.getByLabel('End extension');
    for (const [input, value] of [[offset, '0.5'], [startExt, '1'], [endExt, '2']]) { await input.fill(value); await input.press('Enter'); }
    await draft.getByRole('button', {name:'Reverse'}).click();
    const values = async () => Promise.all([offset, startExt, endExt].map(async (input) => Number(await input.inputValue())));
    await page.waitForFunction((input) => Number(input.value) === -0.5, await offset.elementHandle());
    assert.deepEqual(await values(), [-0.5, 2, 1]);
    await confirm.getByRole('button', {name:'Add chain'}).click();

    const preview = await previewStarted(page);
    assert.equal(preview.baseId, jobId);
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.doc.ops.get(S.selected)?.targets?.chains?.length === 1 && !S.pending.has(S.selected);
    });
    const base = await assertBaseUntouched(page, url, preview);
    assert.deepEqual(await targets(), before, 'the base keeps its targets until Apply');
    const child = await readJob(page, url, preview.jobId);
    const previewed = profileOf(child).targets;
    assert.deepEqual(inputsOf(child), inputsOf(base).map((op) => op.id === profileOf(base).id ? {...op, targets:previewed} : op), 'the preview changes only the targets');
    const [saved] = previewed.chains;
    assert.deepEqual(new Set(saved.edges), new Set([first.id, ...plan]), 'the saved chain is the first edge and the previewed route');
    assert.equal(saved.closed, false);
    assert.deepEqual([saved.startExtension, saved.endExtension], [2, 1]);
    assert.equal(saved.side, 'on');
    assert.equal(saved.offset, -0.5);
    assert.deepEqual(inputsOf(await applyPreview(page, url, preview)), inputsOf(child), 'Apply commits the previewed chain');

    // Apply closes the editor. Reopen the operation and check the saved chain.
    await tab.waitFor({state:'hidden'});
    await profile.dblclick();
    await page.getByRole('tab', {name:/Heights/}).click();
    await tab.click();
    await page.locator('.geo').getByText(/3 edges/).first().waitFor();
  } finally {
    await browser.close();
  }
});


test('separate closed contours survive Apply, reopen, Duplicate, and remove and re-pick', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1512, height:982}});
    page.setDefaultTimeout(8000);
    const jobs = new URL('/api/jobs', url).href;
    const filename = 'drilled-plate.step';
    const buffer = await readFile(new URL(`../../../fixtures/coupons/${filename}`, import.meta.url));
    const opened = await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:filename, mimeType:'application/step', buffer},
    }}));
    const {jobId} = await opened.json();
    for (let i = 0; i < 90; i++) {
      const current = await readJob(page, url, jobId);
      if (current.file?.modelBounds || current.file?.bounds) break;
      assert.ok(!current.readError, current.readError);
      await page.waitForTimeout(100);
    }
    await expectOk(await page.request.post(`${jobs}/${jobId}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top'}},
      {action:'add', body:{kind:'contour', setup:'top', toolId:'em6', name:'Two rims'}},
    ]}}));
    const ops = (job) => job.setups.flatMap((setup) => setup.ops);
    const base = await jobWhen(page, url, jobId, job => ops(job).some(op => op.name === 'Two rims'));
    const id = ops(base).find(op => op.name === 'Two rims').id;
    const chains = (job, op = id) => ops(job).find(o => o.id === op)?.targets?.chains ?? [];
    const waitChains = (job, count, op = id) => jobWhen(page, url, job, snapshot => chains(snapshot, op).length === count);
    await page.goto(`${url}#job=${jobId}`);
    const row = page.locator('.orow').filter({has:page.getByText('Two rims', {exact:true})});
    const tab = page.getByRole('tab', {name:/Geometry/});
    const reopen = async () => { await row.dblclick({timeout:20000}); await tab.click(); };
    await reopen();
    const pick = page.getByLabel('Pick mode');
    assert.equal(await pick.inputValue(), 'closed');
    await page.locator('#cube [data-v=top]').click();

    // Use the two STEP wires from the highest multiply-trimmed face as
    // independent expected edge sets. Take a visible point on each wire.
    const rims = await (await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      const features = S.features.get(viewport.active) ?? [];
      const face = features.filter(f => f.shape === 'plane' && f.normal?.[2] > 0.99 && f.wires?.length >= 2)
        .sort((a, b) => b.planePoint[2] - a.planePoint[2])[0];
      if (!face) return null;
      const rect = viewport.canvas.getBoundingClientRect();
      const visible = (wire) => wire.flatMap(id => {
        const points = features.find(f => f.id === id)?.points ?? [];
        return points.slice(1).flatMap((end, i) => {
          const mid = end.map((x, k) => (x + points[i][k]) / 2);
          const p = viewport.project(mid), x = rect.left + p.x, y = rect.top + p.y;
          return !p.behind && viewport.seen(mid) && document.elementFromPoint(x, y) === viewport.canvas ? [{point:mid, id, wire}] : [];
        });
      })[0];
      const a = visible(face.wires[0]), b = visible(face.wires[1]);
      return a && b ? [a, b] : null;
    })).jsonValue();
    const draft = page.locator('.geo .draft');
    const confirm = page.getByRole('group', {name:'Geometry selection', exact:true});
    const state = () => page.evaluate(() => {
      const {S} = window.__workbench;
      return S.geometryEditors.get(S.selected)?.editor.draft?.chain;
    });
    const edges = page.locator('.pbody .geo-choice').getByRole('button', {name:'Edges', exact:true});
    const take = async ({point, id}, refused = null) => {
      const {x, y, marked} = await page.evaluate(point => {
        const {viewport} = window.__workbench;
        const rect = viewport.canvas.getBoundingClientRect();
        const p = viewport.project(point);
        const x = rect.left + p.x, y = rect.top + p.y;
        return {x, y, marked:viewport.markAt(x, y)};
      }, point);
      await page.mouse.move(x, y);
      // Coincident edges keep the viewport's deliberate depth selection.
      let aim;
      for (let i = 0; i < 6; i++) {
        aim = await page.evaluate(() => window.__workbench.S.geoAim);
        if (refused ? aim?.no === refused : aim?.plan?.path.includes(id)) break;
        await page.keyboard.press('Tab');
      }
      if (refused) {
        assert.equal(aim?.no, refused, JSON.stringify(aim));
        // Findings own direct clicks at their marker. The hover still
        // verifies that the underlying edge cannot be added again.
        if (marked) return;
      } else assert.ok(aim?.plan?.path.includes(id), JSON.stringify(aim));
      await page.mouse.click(x, y);
    };
    const add = async (rim) => {
      await take(rim);
      await draft.locator('.tally-shape').getByText('Closed', {exact:true}).waitFor();
      assert.deepEqual(new Set((await state()).edges), new Set(rim.wire));
      await confirm.getByRole('button', {name:'Add chain'}).click();
      await draft.waitFor({state:'detached'});
    };
    await take(rims[0]);
    await draft.getByRole('button', {name:'Outside', exact:true}).click();
    await draft.getByRole('button', {name:'Reverse chain', exact:true}).click();
    const outside = await state();
    await confirm.getByRole('button', {name:'Add chain'}).click();
    await draft.waitFor({state:'detached'});
    const preview = await previewStarted(page);
    await waitChains(preview.jobId, 1);
    await page.getByRole('button', {name:/^Edit .*Closed chain/}).waitFor();
    await edges.click();
    await take(rims[0], 'In another chain');
    assert.equal(await state(), null);
    assert.ok(await confirm.getByRole('button', {name:'Add chain'}).isDisabled());
    await add(rims[1]);
    const before = chains(await waitChains(preview.jobId, 2));
    assert.deepEqual(new Set(before[0].edges), new Set(rims[0].wire));
    assert.deepEqual({side:before[0].side, reversed:before[0].reversed},
      {side:outside.side, reversed:outside.reversed});
    assert.deepEqual(new Set(before[1].edges), new Set(rims[1].wire));
    assert.deepEqual(chains(await applyPreview(page, url, preview)), before);

    await reopen();
    assert.equal(await draft.count(), 0, 'saved rows are never autoedited');
    await page.getByRole('button', {name:/^Edit .*Closed chain/}).first().click();
    assert.deepEqual(await state(), before[0]);
    await draft.getByRole('button', {name:'Flip cutter side', exact:true}).click();
    await confirm.getByRole('button', {name:'Cancel', exact:true}).click();
    assert.deepEqual(chains(await readJob(page, url, jobId)), before);

    await row.click({button:'right'});
    await page.getByRole('menuitem', {name:'Duplicate', exact:true}).click();
    const copied = await jobWhen(page, url, jobId, job => ops(job).length === 2);
    const copy = ops(copied).find(op => op.id !== id);
    assert.deepEqual(chains(copied, copy.id), before);

    await reopen();
    await page.getByRole('button', {name:/^Remove .*Closed chain/}).first().click();
    const removal = await previewStarted(page);
    assert.deepEqual(chains(await waitChains(removal.jobId, 1)), [before[1]]);
    await edges.click();
    await add(rims[0]);
    assert.deepEqual(chains(await waitChains(removal.jobId, 2)).map(c => new Set(c.edges)),
      [new Set(rims[1].wire), new Set(rims[0].wire)]);
    assert.deepEqual(chains(await readJob(page, url, jobId)), before);
  } finally {
    await browser.close();
  }
});
