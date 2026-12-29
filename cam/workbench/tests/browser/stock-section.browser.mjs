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

test('a picked surface follows the same spot through a facing pass and back to section view', options, async () => {
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, edit, job}) => {
    await edit([{action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}}]);
    await page.reload();
    await page.waitForFunction(() => window.__workbench.S.sims.get('top')?.timeline.verified);
    const original = await (await page.request.get(job)).json();
    const slider = page.getByRole('slider', {name:'Position in the job'});
    await slider.press('Home');
    await page.getByRole('button', {name:'Inspect stock', exact:true}).click();
    const inspector = page.getByRole('region', {name:'Stock inspection'});
    await inspector.getByText('Surface', {exact:true}).click();
    await inspector.getByText(/Click a floor, wall or end/).waitFor();
    assert.equal(await inspector.locator('canvas').count(), 0);

    // Aim at the middle of the model's top face, behind the uncut stock.
    const [x,y] = await page.evaluate(() => {
      const {S,viewport} = window.__workbench;
      const points = S.features.get(viewport.active).filter(f => f.id.startsWith('edge-')).flatMap(f => f.points ?? []);
      const mid = [0,1,2].map(i => {
        const values = points.map(p => p[i]);
        return i === 2 ? Math.max(...values) : (Math.min(...values) + Math.max(...values)) / 2;
      });
      const p = viewport.project(mid), r = viewport.canvas.getBoundingClientRect();
      return [r.left + p.x, r.top + p.y];
    });
    const sample = async action => {
      const [response] = await Promise.all([
        page.waitForResponse(r => r.url().includes('/sim/surface?')), action(),
      ]);
      assert.equal(response.status(), 200);
      await inspector.getByText(/Local grid/).waitFor();
      return response.json();
    };
    const stock = await sample(() => page.mouse.click(x,y));
    const faced = await sample(() => slider.press('End'));
    assert.equal(stock.clock, 0);
    assert.ok(faced.clock > stock.clock);
    // The blank has 1 mm above the cube. This is also the default probe reach.
    assert.ok(stock.state === 'at_limit' || (stock.state === 'estimated' &&
      Math.abs(stock.thicknessMm - 1) <= Math.max(...stock.pitchMm)));
    assert.equal(faced.state, 'none_detected');
    await inspector.getByText('No attached excess detected').waitFor();
    assert.deepEqual(faced.point, stock.point);
    assert.deepEqual(faced.normal, stock.normal);
    assert.ok(stock.normal[2] > .99);
    assert.equal(faced.rev, original.rev);
    assert.equal(faced.setup, 'top');
    await inspector.getByText('Section', {exact:true}).click();
    await inspector.locator('canvas').waitFor();
    assert.equal(await inspector.getByLabel('Local stock remaining').count(), 0);
    assert.equal((await (await page.request.get(job)).json()).rev, original.rev);
  });
});

test('region checks are explicit, follow the section axes, and discard a pending result after a plane change', options, async () => {
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, edit, requests}) => {
    page.setDefaultTimeout(12000);
    await edit([{action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}}]);
    await page.reload();
    await page.waitForFunction(() => window.__workbench.S.sims.get('top')?.timeline.verified);
    const slider = page.getByRole('slider', {name:'Position in the job'});
    await slider.press('End');
    await page.getByRole('button', {name:'Inspect stock', exact:true}).click();
    const inspector = page.getByRole('region', {name:'Stock inspection'});
    const button = name => inspector.getByRole('button', {name, exact:true});
    const check = button('Check selected region');
    const canvas = inspector.locator('canvas');
    const result = inspector.getByLabel('Stock region result');
    const section = () => new URL(requests.filter(u => u.includes('/sim/section?')).at(-1)).searchParams;
    const regions = () => requests.filter(u => u.includes('/sim/region?')).map(u => new URL(u).searchParams);
    let release;
    const held = new Promise(resolve => { release = resolve; });
    let finish;
    const attempted = new Promise(resolve => { finish = resolve; });
    await page.route('**/sim/region?**', async route => {
      const q = new URL(route.request().url()).searchParams;
      const reply = {
        rev:+q.get('rev'), setup:q.get('setup'), clock:+q.get('clock'), source:'planned',
        min:[...'XYZ'].map(axis => +q.get('min' + axis)),
        max:[...'XYZ'].map(axis => +q.get('max' + axis)),
        status:'clear', reason:'covered', witness:null,
      };
      if (reply.min[1] === reply.max[1]) {
        await held;
        // This request may have been aborted by the time the server replies.
        try {
          await route.fulfill({json:{...reply, status:'material', reason:'interiorPoint', witness:reply.min}});
        } catch { /* aborted request */ }
        finally { finish(); }
      } else {
        await route.fulfill({json:reply});
      }
    });
    try {
      await canvas.waitFor();
      const xz = section();
      assert.equal(xz.get('plane'), 'XZ');
      await button('Check region').click();
      assert.ok(await check.isDisabled());
      await canvas.scrollIntoViewIfNeeded();
      const box = await canvas.boundingBox();
      await page.mouse.move(box.x + box.width / 4, box.y + box.height / 4);
      await page.mouse.down();
      await page.mouse.move(box.x + box.width * .75, box.y + box.height * .75, {steps:3});
      await page.mouse.up();
      assert.equal(regions().length, 0);
      const untouched = inspector.getByRole('textbox', {name:'Z max (mm)'});
      const exactZ = Number((await untouched.getAttribute('title')).split(' ')[0]);
      assert.equal(await untouched.inputValue(), String(Number(exactZ.toFixed(4))));
      const manualX = String(+xz.get('x') - .175123456789);
      const edited = inspector.getByRole('textbox', {name:'X min (mm)'});
      await edited.fill(manualX);
      assert.equal(await edited.inputValue(), manualX);
      await Promise.all([page.waitForRequest(r => r.url().includes('/sim/region?')), check.click()]);
      await button('Cancel check').waitFor();
      const first = regions().at(-1);
      assert.equal(first.get('minY'), xz.get('y'));
      assert.equal(first.get('maxY'), xz.get('y'));
      assert.equal(first.get('clock'), xz.get('clock'));
      assert.equal(first.get('minX'), manualX);
      assert.equal(first.get('maxZ'), String(exactZ));
      assert.ok(+first.get('minX') < +xz.get('x') && +first.get('maxX') > +xz.get('x'));
      assert.ok(+first.get('minZ') < +xz.get('z') && +first.get('maxZ') > +xz.get('z'));

      await button('YZ').click();
      await canvas.waitFor();
      const yz = section();
      assert.equal(yz.get('plane'), 'YZ');
      assert.ok(await check.isDisabled());
      assert.equal(await result.textContent(), '');
      await page.setViewportSize({width:740,height:720});
      const coords = {};
      for (const axis of ['Y','Z']) {
        const c = +yz.get(axis.toLowerCase());
        for (const [direction, bound] of [['min', c - 1], ['max', c + 1]]) {
          coords[direction + axis] = String(bound);
          await inspector.getByRole('textbox', {name:`${axis} ${direction} (mm)`}).fill(String(bound));
        }
      }
      await check.focus();
      await check.press('Enter');
      await result.getByText('Modeled clear').waitFor();
      assert.equal(await check.evaluate(el => document.activeElement === el), true);
      assert.equal(await result.evaluate(el => {
        const bounds = el.getBoundingClientRect();
        const panel = el.closest('.stock-section').getBoundingClientRect();
        return bounds.top >= panel.top - 1 && bounds.bottom <= panel.bottom + 1 && bounds.bottom <= innerHeight + 1;
      }), true);
      const second = regions().at(-1);
      assert.equal(second.get('minX'), yz.get('x'));
      assert.equal(second.get('maxX'), yz.get('x'));
      for (const [name,value] of Object.entries(coords)) assert.equal(second.get(name), value);
      release();
      await attempted;
      assert.match(await result.textContent(), /Modeled clear/);

      await slider.press('Home');
      await canvas.waitFor();
      assert.equal(+section().get('clock'), 0);
      assert.equal(await result.textContent(), '');
      assert.ok(await check.isDisabled());
      assert.equal(regions().length, 2);
    } finally { release(); }
  });
});
