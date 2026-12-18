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
    const legend = page.getByRole('group', {name:'Stock thickness legend'});
    const queries = () => requests.filter(u => u.includes('/sim/section?')).map(u => new URL(u).searchParams);
    assert.equal(queries().length, 0);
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
    const box = await canvas.boundingBox();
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
