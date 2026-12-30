import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';

const options = {skip:!process.env.CHIPWISE_WB_URL && 'set CHIPWISE_WB_URL', timeout:45000};

test('inspection follows paused playback without changing job accuracy or retaining an old section', options, async () => {
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, job, edit, requests}) => {
    page.setDefaultTimeout(12000);
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    await edit([{action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}}]);
    await page.reload();
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.sims.get('top')?.timeline.verified && S.issues?.rev === S.job.rev;
    });
    const original = await (await page.request.get(job)).json();
    const pitch = page.locator('.stock-accuracy span.num');
    const coarse = await pitch.textContent();
    const button = name => page.getByRole('button', {name, exact:true});
    const slider = page.getByRole('slider', {name:'Position in the job'});
    const inspector = page.getByRole('region', {name:'Stock inspection'});
    const canvas = inspector.locator('canvas');
    const editor = page.locator('.op-editor');
    const legend = page.getByRole('group', {name:'Stock thickness legend'});
    const queries = () => requests.filter(u => u.includes('/sim/section?')).map(u => new URL(u).searchParams);
    assert.equal(queries().length, 0);
    await page.locator('.orow').first().dblclick();
    await editor.waitFor();
    await slider.press('Home');
    await page.waitForFunction(() => {
      const {viewport} = window.__workbench;
      return viewport.hasVolume(viewport.active);
    });
    await button('Display').click();
    const heat = button('By thickness');
    if (await heat.getAttribute('aria-pressed') === 'false') await heat.click();
    await legend.waitFor();
    await button('Display').click();
    assert.equal(await button('Display').getAttribute('aria-expanded'), 'false');
    await legend.waitFor();
    assert.match(await legend.textContent(), /3D grid [\d.]+ mm · Thin stock uncertain/);
    await button('Play the job').click();
    await button('Inspect stock').click();
    await button('Play the job').waitFor();
    await canvas.waitFor();
    assert.match(await inspector.locator('.section-scale').textContent(), /Local grid [\d.]+ mm/);
    await legend.waitFor({state:'hidden'});
    assert.equal(await canvas.getAttribute('aria-label'), 'XZ stock section');
    assert.equal(queries().at(-1).get('rev'), String(original.rev));
    assert.equal(queries().at(-1).get('setup'), 'top');
    assert.equal(+queries().at(-1).get('span'), 12);
    const width = inspector.getByLabel('Section width in mm');
    await width.fill('0.8');
    await width.press('Enter');
    await canvas.waitFor();
    assert.equal(queries().at(-1).get('span'), '0.8');
    await button('Move stock inspector to the right').click();
    await button('Move stock inspector to the left').waitFor();
    const grip = editor.getByRole('button', {name:'Move operation settings'});
    for (let i = 0; i < 7; i++) await grip.press('Shift+ArrowLeft');
    const canvasGetsPointer = () => canvas.evaluate(el => {
      const box = el.getBoundingClientRect();
      return [.125, .625].every(f => document.elementFromPoint(box.x + f * box.width, box.y + box.height / 2) === el);
    });
    assert.ok(await canvasGetsPointer(), 'the docked stock section remains usable over a moved editor');
    const box = await canvas.boundingBox();
    const card = await editor.boundingBox();
    assert.ok(card.x <= box.x + 160 && card.x + card.width >= box.x + 32, 'the drag crosses the editor');
    const count = queries().length;
    await page.mouse.move(box.x + 32, box.y + 128);
    await page.mouse.down();
    await page.mouse.move(box.x + 160, box.y + 128, {steps:3});
    await page.mouse.up();
    const ruler = inspector.getByLabel('Section ruler');
    assert.equal(await ruler.textContent(), '0.4 mm · ΔX 0.4 · ΔZ 0');
    await page.mouse.move(box.x + 32, box.y + 128);
    await page.mouse.down();
    await page.mouse.move(box.x + 35, box.y + 128);
    await page.mouse.up();
    assert.match(await ruler.textContent(), /Cursor span near grid scale/);
    assert.equal(queries().length, count);
    await page.setViewportSize({width:680,height:740});
    await canvas.scrollIntoViewIfNeeded();
    assert.ok(await editor.isVisible() && await canvasGetsPointer(), 'the stock section stays in front on a narrow display');
    await page.setViewportSize({width:1400,height:850});

    // A slow preview must not continue showing the wrong plane or overwrite
    // the newer response. Hold a real request while changing planes again.
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    await page.route('**/sim/section?**', async route => {
      await pending;
      await route.continue();
    }, {times:1});
    const paused = page.waitForRequest(r => r.url().includes('plane=XY'));
    await button('XY').click();
    await paused;
    assert.equal(await canvas.count(), 0);
    assert.equal(await ruler.count(), 0);
    await button('YZ').click();
    await canvas.waitFor();
    release();
    assert.equal(await canvas.getAttribute('aria-label'), 'YZ stock section');
    await canvas.click({position:{x:64, y:64}});
    await canvas.waitFor();
    const [before, after] = queries().slice(-2);
    assert.equal(after.get('plane'), 'YZ');
    assert.equal(before.get('x'), after.get('x'));
    assert.ok(+after.get('y') < +before.get('y') && +after.get('z') > +before.get('z'));
    await slider.press('Home');
    await canvas.waitFor();
    assert.equal(+queries().at(-1).get('clock'), 0);
    await slider.press('End');
    await canvas.waitFor();
    assert.ok(+queries().at(-1).get('clock') > 0);
    const removal = inspector.getByLabel('Highlight stock removed by');
    const first = (await removal.selectOption({index:1}))[0];
    await canvas.waitFor();
    assert.ok(first);
    assert.equal(queries().at(-1).get('op'), first);
    await slider.press('Home');
    await inspector.getByText('None in view').waitFor();
    assert.match(await inspector.locator('.section-totals').textContent(), /Total ≈[\d,.]+ mm³/);
    assert.equal(queries().at(-1).get('op'), first);
    await removal.selectOption({index:0});
    await canvas.waitFor();
    assert.equal(queries().at(-1).has('op'), false);
    await page.keyboard.press('Escape');
    await inspector.waitFor({state:'hidden'});
    assert.equal(await pitch.textContent(), coarse);
    assert.equal((await (await page.request.get(job)).json()).rev, original.rev);
    await button('Inspect stock').click();
    await canvas.waitFor();
    await page.locator('.stock-accuracy').getByRole('button',{name:'Fine',exact:true}).click();
    await inspector.waitFor({state:'hidden'});
    assert.deepEqual(errors, []);
  });
});

const inspectionRoute = '**/sim/inspect';
const inspectionRequest = r => r.url().endsWith('/sim/inspect');

async function check(page, button) {
  const [response] = await Promise.all([page.waitForResponse(inspectionRequest), button.click()]);
  assert.equal(response.status(), 200, await response.text());
  return response.json();
}

async function screenshot(page, name) {
  const folder = process.env.CHIPWISE_STOCK_EVIDENCE;
  if (folder) await page.screenshot({path:`${folder}/${name}.png`});
}

test('a fixed surface pick measures a whole trim, outward attachment and the decoded end', options, async () => {
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, edit, job}) => {
    await edit([{action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}}]);
    await page.reload();
    await page.waitForFunction(() => {
      const {S,viewport} = window.__workbench;
      return S.sims.get('top')?.timeline.decodedStockProgram && viewport.setups.get('top')?.part;
    });
    const original = await (await page.request.get(job)).json();
    const slider = page.getByRole('slider', {name:'Position in the job'});
    await slider.press('Home');
    await page.getByRole('button', {name:'Inspect stock', exact:true}).click();
    const inspector = page.getByRole('region', {name:'Stock inspection'});
    const q = name => inspector.getByRole('button', {name, exact:true});
    await q('Surface').click();
    await inspector.getByText(/Pick a floor or wall/).waitFor();
    assert.equal(await q('Check picked point').isDisabled(), true);
    assert.ok(await q('Face').evaluate(el => el.scrollWidth <= el.clientWidth + 1));

    // A target coordinate known from the cube, even beneath the visible blank.
    const [x,y] = await page.evaluate(() => {
      const {S,viewport} = window.__workbench;
      const {min,max} = S.job.setups[0].partBounds;
      const top = [(min[0]+max[0])/2, (min[1]+max[1])/2, max[2]];
      const p = viewport.project(top), r = viewport.canvas.getBoundingClientRect();
      return [r.left + p.x, r.top + p.y];
    });
    await page.mouse.click(x,y);
    const output = inspector.getByLabel('Surface stock result');
    const picked = inspector.getByText(/^Picked /);
    const pointText = await picked.textContent();
    assert.match(pointText, /^Picked X .* Y .* Z .* mm$/);
    const point = await check(page, q('Check picked point'));
    await output.getByText('Modeled material present').waitFor();
    assert.equal(point.result.presence, 'material');
    assert.deepEqual(point.cursor, {source:'planned', index:0, progress:0});
    assert.equal(point.rev, original.rev);
    assert.equal(point.setup, 'top');

    // Move the camera, then measure on the same saved point.
    await page.locator('#cube').getByRole('button', {name:'FRONT',exact:true}).click();
    assert.equal(await picked.textContent(), pointText);
    const fixed = await check(page, q('Check picked point'));
    assert.deepEqual(fixed.result.witness, point.result.witness);

    await q('Thickness').click();
    await inspector.getByRole('spinbutton', {name:'Reach (mm)'}).fill('0.25');
    const normal = await check(page, q('Check thickness'));
    await output.getByText('Open-ended attachment check').waitFor();
    assert.ok(normal.result.censored && normal.result.interval.low > .249);
    assert.ok(normal.result.normal.every((v,i) => Math.abs(v - (i === 2 ? 1 : 0)) < 1e-12));
    assert.match(await output.textContent(), /within 0\.250 mm/);

    await q('Face').click();
    await inspector.getByRole('spinbutton', {name:'Peak limit (mm)'}).fill('0.25');
    const peak = await check(page, q('Check selected face'));
    await output.getByText('Peak above limit').waitFor();
    assert.ok(peak.result.interval.low > .25 && peak.result.interval.high >= .99);
    assert.ok(peak.result.witness?.min[2] > point.result.witness.min[2] + .24);
    await output.getByText(/About 1.000 mm above allowance/).waitFor();
    await screenshot(page, 'peak-witness');
    await output.getByText('Details', {exact:true}).click();
    await output.getByText(/Imported triangle trim/).waitFor();
    await output.getByText(/A stock witness settles/).waitFor();
    await screenshot(page, 'peak-details');
    await output.getByText('Details', {exact:true}).click();

    await inspector.getByRole('spinbutton', {name:'Allowance (mm)'}).fill('1');
    await check(page, q('Check selected face'));
    await output.getByText('Peak within limit').waitFor();

    await slider.press('End');
    const plannedEnd = await check(page, q('Check selected face'));
    assert.equal(plannedEnd.cursor.source, 'planned');
    assert.ok(plannedEnd.cursor.index > 0 && plannedEnd.cursor.progress === 1);
    await slider.press('Home');

    // The decoded end has its own clock even with the planned playhead at Home.
    await inspector.getByRole('combobox', {name:'Stock measurement source'}).selectOption('decodedEnd');
    assert.equal(await output.textContent(), '');
    assert.equal(await picked.textContent(), pointText);
    await inspector.getByRole('spinbutton', {name:'Allowance (mm)'}).fill('0');
    const decoded = await check(page, q('Check selected face'));
    assert.equal(decoded.cursor.source, 'decodedEnd');
    assert.equal(typeof decoded.cursor.program, 'string');
    assert.equal('index' in decoded.cursor, false);
    assert.match(await output.textContent(), /Decoded program at the end/);

    await page.getByRole('button', {name:'Play the job',exact:true}).click();
    await inspector.getByText('Pause playback to measure.').waitFor();
    assert.equal(await q('Check selected face').isDisabled(), true);
    assert.equal(await output.textContent(), '');
    await page.keyboard.press('Escape');
    await inspector.waitFor({state:'hidden'});
    assert.equal((await (await page.request.get(job)).json()).rev, original.rev);
    console.log('stock trim measurement', JSON.stringify({planned:peak.result, decoded:decoded.result}));
  });
});

test('section point and region distinguish clear and material, and obsolete requests cannot publish', options, async () => {
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, edit, job}) => {
    page.setDefaultTimeout(12000);
    await edit([{action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}}]);
    await page.reload();
    await page.waitForFunction(() => window.__workbench.S.sims.get('top')?.timeline.decodedStockProgram);
    const slider = page.getByRole('slider', {name:'Position in the job'});
    await slider.press('Home');
    await page.getByRole('button', {name:'Inspect stock', exact:true}).click();
    const inspector = page.getByRole('region', {name:'Stock inspection'});
    const button = name => inspector.getByRole('button', {name, exact:true});
    const canvas = inspector.locator('canvas');
    const {partBounds:part, stockBounds:blank} = await page.evaluate(() => window.__workbench.S.job.setups[0]);
    const mid = part.min.map((lo,i) => (part.max[i] + lo) / 2);
    const atHeight = async (axis, value) => {
      const input = inspector.getByRole('textbox', {name:`Section ${axis} in mm`});
      await input.fill(String(value));
      await input.press('Enter');
    };
    await atHeight('X', mid[0]);
    await atHeight('Y', mid[1]);
    const excess = (part.max[2] + blank.max[2]) / 2;
    await atHeight('Z', excess);
    await canvas.waitFor();
    await button('Point').click();
    const point = await check(page, button('Check center point'));
    const pointResult = inspector.getByLabel('Stock point result');
    await pointResult.getByText('Modeled material present').waitFor();
    assert.deepEqual(point.result.witness.local, [mid[0],mid[1],excess]);
    assert.ok(point.result.witness.local.every((v,i) => point.result.witness.min[i] <= v && point.result.witness.max[i] >= v));
    const source = inspector.getByRole('combobox', {name:'Stock measurement source'});
    await source.selectOption('decodedEnd');
    const end = await check(page, button('Check center point'));
    await pointResult.getByText('Modeled clear').waitFor();
    assert.equal(end.result.presence, 'clear');
    assert.match(await pointResult.textContent(), /Decoded program at the end/);

    await source.selectOption('planned');
    await atHeight('Z', blank.max[2]);
    const boundary = await check(page, button('Check center point'));
    await pointResult.getByText('Point unresolved').waitFor();
    assert.equal(boundary.result.presence, 'unknown');
    assert.equal(boundary.result.interval, null);
    assert.match(await pointResult.textContent(), /stock boundary/);
    await page.setViewportSize({width:680,height:740});
    await pointResult.scrollIntoViewIfNeeded();
    const dismiss = inspector.getByRole('button', {name:'Close stock inspection (Esc)'});
    assert.ok(await dismiss.evaluate(el => {
      const {x,y,width,height} = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(x + width / 2, y + height / 2));
    }), 'the close button remains reachable when a mobile result scrolls into view');
    await screenshot(page, 'unresolved-point-mobile');
    await page.setViewportSize({width:1400,height:850});
    await atHeight('Z', excess);

    // The preview starts with the same revision number and pose, but a
    // sibling job must reject a request carrying the original run ID.
    const snapshot = await (await page.request.get(job)).json();
    const made = await page.request.post(job + '/preview', {headers:{'If-Match':String(snapshot.rev)}, data:{}});
    assert.ok(made.ok(), await made.text());
    const child = await made.json();
    assert.equal(child.rev, snapshot.rev);
    const childPath = new URL(child.jobId, job.replace(/[^/]+$/, '')).href;
    const manifest = await (await page.request.get(childPath + '/sim?setup=top')).json();
    assert.notEqual(manifest.stockState, point.state);
    const siblingQuery = {rev:point.rev, state:point.state, setup:point.setup, generation:point.generation + 1,
      cursor:point.cursor, query:{kind:'point', point:point.result.witness.local}};
    const rejected = await page.request.post(childPath + '/sim/inspect', {data:siblingQuery});
    assert.equal(rejected.status(), 409);
    const sibling = await page.request.post(childPath + '/sim/inspect', {data:{...siblingQuery, state:manifest.stockState}});
    assert.ok(sibling.ok(), await sibling.text());
    assert.equal((await sibling.json()).result.presence, 'material');
    await page.request.delete(childPath + '/preview');

    await button('XY').click();
    await button('Check region').click();
    const region = button('Check selected region');
    assert.equal(await region.isDisabled(), true);
    await canvas.scrollIntoViewIfNeeded();
    const box = await canvas.boundingBox();
    await page.mouse.move(box.x + box.width * .4, box.y + box.height * .4);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * .6, box.y + box.height * .6, {steps:3});
    await page.mouse.up();
    await region.waitFor();
    const exactY = Number((await inspector.getByRole('textbox', {name:'Y max (mm)'}).getAttribute('title')).split(' ')[0]);
    const manualX = mid[0] - .175123456789;
    await inspector.getByRole('textbox', {name:'X min (mm)'}).fill(String(manualX));

    let deliver;
    const held = new Promise(resolve => { deliver = resolve; });
    let outstanding, finished;
    const started = new Promise(resolve => { outstanding = resolve; });
    const returned = new Promise(resolve => { finished = resolve; });
    await page.route(inspectionRoute, async route => {
      try {
        const answer = await route.fetch();
        outstanding(route.request().postDataJSON());
        await held;
        const reply = await answer.json();
        await route.fulfill({response:answer, json:{...reply, result:{unsupported:'Retired reply'}}});
      } catch { /* the page canceled the request */ }
      finally { finished(); }
    }, {times:1});
    try {
      await region.click();
      const request = await started;
      const current = inspector.getByLabel('Stock region result');
      assert.equal(request.query.kind, 'region');
      assert.equal(request.query.min[2], excess);
      assert.equal(request.query.max[2], excess);
      assert.equal(request.query.min[0], manualX);
      assert.equal(request.query.max[1], exactY);
      assert.ok(request.query.min[0] < mid[0] && request.query.max[0] > mid[0]);

      // Cancel an active check, then retry the same region before the old
      // response returns. A canceled result cannot replace the newer one.
      const canceled = page.waitForEvent('requestfailed', {predicate:inspectionRequest});
      await button('Cancel check').click();
      await canceled;
      await current.getByText('Check canceled.').waitFor();
      const again = await check(page, region);
      assert.ok(again.generation > request.generation);
      await current.getByText('Modeled material present').waitFor();
      deliver();
      await returned;
      assert.match(await current.textContent(), /Modeled material present/);
      assert.doesNotMatch(await current.textContent(), /Retired reply/);
      await button('YZ').click();
      await canvas.waitFor();
      assert.equal(await current.textContent(), '');
      assert.equal(await region.isDisabled(), true);
    } finally {
      deliver();
    }

    // The edited YZ rectangle can be entered by keyboard at mobile width.
    // The decoded end settles the entire selected region above the faced part.
    await source.selectOption('decodedEnd');
    await page.setViewportSize({width:740,height:720});
    const bounds = {'Y min':mid[1] - .2, 'Y max':mid[1] + .2, 'Z min':excess - .1, 'Z max':excess + .1};
    for (const [axis, value] of Object.entries(bounds)) {
      await inspector.getByRole('textbox', {name:`${axis} (mm)`}).fill(String(value));
    }
    const decodedRegion = page.waitForResponse(inspectionRequest);
    await region.focus();
    await region.press('Enter');
    const clearRegion = await (await decodedRegion).json();
    assert.equal(clearRegion.result.presence, 'clear');
    const regionResult = inspector.getByLabel('Stock region result');
    await regionResult.getByText('Modeled clear').waitFor();
    assert.equal(await region.evaluate(el => document.activeElement === el), true);
    assert.equal(await regionResult.evaluate(el => {
      const bounds = el.getBoundingClientRect();
      const panel = el.closest('.stock-section').getBoundingClientRect();
      return bounds.top >= panel.top - 1 && bounds.bottom <= panel.bottom + 1 && bounds.bottom <= innerHeight + 1;
    }), true);
    await page.setViewportSize({width:1400,height:850});

    // A real operation edit forks a preview. The inspector follows the
    // receiving job's source, and Discard cannot leave a result on the base.
    await page.locator('.orow').first().dblclick();
    const spindle = page.getByLabel('Spindle', {exact:true});
    const priorRpm = snapshot.setups[0].ops[0].params.rpm.value;
    assert.ok(priorRpm > 0);
    await spindle.fill(String(Math.round(priorRpm * .9)));
    await spindle.press('Enter');
    await inspector.waitFor({state:'hidden'});
    await page.waitForFunction(base => {
      const {S} = window.__workbench;
      return S.preview?.jobId && S.jobId === S.preview.jobId && S.jobId !== base &&
        S.preview.steps > 0 && S.job.stockState && S.sims.get('top')?.timeline.stockState === S.job.stockState;
    }, snapshot.jobId);
    await slider.press('Home');
    await page.getByRole('button', {name:'Inspect stock',exact:true}).click();
    await atHeight('X', mid[0]);
    await atHeight('Y', mid[1]);
    await atHeight('Z', excess);
    await button('Point').click();
    const branch = await check(page, button('Check center point'));
    assert.notEqual(branch.job, snapshot.jobId);
    assert.notEqual(branch.state, snapshot.stockState);
    assert.equal(branch.result.presence, 'material');
    await page.getByRole('button', {name:'Discard',exact:true}).click();
    await inspector.waitFor({state:'hidden'});
    await page.waitForFunction(base => {
      const {S} = window.__workbench;
      return S.jobId === base && !S.preview && S.job.stockState === S.sims.get('top')?.timeline.stockState;
    }, snapshot.jobId);

    // A model edit and undo require entirely new source runs.
    const beforeEdit = await (await page.request.get(job)).json();
    await page.getByRole('button', {name:'Inspect stock',exact:true}).click();
    await inspector.waitFor();
    await page.locator('.stock-accuracy').getByRole('button', {name:'Fine',exact:true}).click();
    await inspector.waitFor({state:'hidden'});
    await page.waitForFunction(rev => window.__workbench.S.job.rev > rev, beforeEdit.rev);
    const stale = await page.request.post(job + '/sim/inspect', {data:siblingQuery});
    assert.equal(stale.status(), 409);
    await page.getByRole('button', {name:/^Undo /}).click();
    await page.waitForFunction(state => {
      const {S} = window.__workbench;
      return S.job.stockState && S.job.rev > state.rev && S.job.stockState !== state.stockState &&
        S.sims.get('top')?.timeline.stockState === S.job.stockState;
    }, beforeEdit);
    console.log('stock point controls', JSON.stringify({planned:point.result, decoded:end.result, boundary:boundary.result}));
  });
});

test('a cylindrical hole wall refuses a whole-face height check in the Workbench', options, async () => {
  await withBlankJob('../../../fixtures/coupons/holes.step', async ({page, edit}) => {
    await edit([{action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}}]);
    await page.reload();
    await page.waitForFunction(() => {
      const {S,viewport} = window.__workbench;
      return S.sims.get('top')?.timeline.stockState && viewport.setups.get('top')?.part;
    });
    await page.getByRole('slider', {name:'Position in the job'}).press('Home');
    await page.getByRole('button', {name:'Inspect stock',exact:true}).click();
    const inspector = page.getByRole('region', {name:'Stock inspection'});
    await inspector.getByRole('button', {name:'Surface',exact:true}).click();
    await inspector.getByRole('button', {name:'Face',exact:true}).click();

    // Find a visible interior triangle on the cylinder of an imported bore.
    // Use the rendering mesh for the click just as the operator does.
    const pick = await page.evaluate(() => {
      const {S,viewport} = window.__workbench;
      const scene = viewport.setups.get(viewport.active);
      const curved = new Set(S.features.get(viewport.active).filter(f => f.shape === 'cylinder').map(f => f.id));
      const rect = viewport.canvas.getBoundingClientRect();
      const inspector = document.querySelector('.stock-section').getBoundingClientRect();
      for (const mesh of scene.part.children) {
        if (!mesh.geometry?.index) continue;
        const {index, attributes:{position}} = mesh.geometry;
        const ids = mesh.userData.faceIds ?? [];
        for (const [i,face] of ids.entries()) {
          if (!curved.has(face)) continue;
          const corners = [0,1,2].map(j => index.getX(i*3 + j));
          const point = ['getX','getY','getZ'].map(axis => corners.reduce((n,j) => n + position[axis](j)/3, 0));
          const p = viewport.project(point);
          const x = rect.left + p.x, y = rect.top + p.y;
          if (x >= inspector.left && x <= inspector.right && y >= inspector.top && y <= inspector.bottom) continue;
          if (!p.behind && viewport.pick(x,y)?.face === face) return [x,y];
        }
      }
      return null;
    });
    assert.ok(pick, 'the part view exposes a curved hole wall');
    await page.mouse.click(...pick);
    const reading = await check(page, inspector.getByRole('button', {name:'Check selected face',exact:true}));
    assert.match(reading.result.unsupported, /Choose a flat face/);
    const output = inspector.getByLabel('Surface stock result');
    await output.getByText('Measurement unavailable').waitFor();
    assert.match(await output.textContent(), /Curved or overhanging faces/);
    assert.doesNotMatch(await output.textContent(), /Peak within limit|0–0/);
    await screenshot(page, 'curved-face-refusal');
  });
});
