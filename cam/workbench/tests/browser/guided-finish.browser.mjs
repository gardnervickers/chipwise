// The two guides must remain separate through the viewport, Apply, save and undo.
import assert from 'node:assert/strict';
import test from 'node:test';
import { writeFile } from 'node:fs/promises';
import { withBlankJob } from './blank.mjs';
import { applyPreview, discardPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
const row = job => job.setups[0].ops.find(op => op.name === 'Ring lay');
const guides = job => row(job)?.targets?.chains?.map(c => c.edges[0]) ?? [];

async function pickRim(page, slot, radius) {
  await page.getByRole('button', {name:'Pick ' + slot + ' guide', exact:true}).click();
  await page.waitForFunction(() => {
    const {S, viewport} = window.__workbench;
    return S.features.get(viewport.active)?.some(f => f.id.startsWith('edge-'));
  });
  // Use the view to aim. Let the regular pointer events qualify each edge.
  const points = await page.evaluate(ring => {
    const {S, viewport} = window.__workbench;
    const r = viewport.canvas.getBoundingClientRect();
    const edges = S.features.get(viewport.active)
      .filter(f => f.id.startsWith('edge-') && f.points?.length > 4)
      .filter(f => f.points.every(([x,y]) => Math.abs(Math.hypot(x-14,y-14)-ring) < 0.01));
    const top = Math.max(...edges.flatMap(e => e.points.map(p => p[2])));
    return edges.filter(e => e.points[0][2] > top - 0.01).flatMap(e =>
      e.points.filter(p => viewport.seen(p)).map(p => {
        const q = viewport.project(p);
        return {id:e.id, x:r.left+q.x, y:r.top+q.y};
      }));
  }, radius);
  for (const p of points.slice(0, 40)) {
    await page.mouse.move(p.x,p.y);
    await page.waitForTimeout(75);
    const path = await page.evaluate(() => window.__workbench.S.geoAim?.plan?.path);
    if (!path?.includes(p.id)) continue;
    await page.mouse.click(p.x,p.y);
    await page.getByRole('group', {name:'Geometry selection',exact:true}).getByRole('button', {name:'Add chain'}).click();
    return p.id;
  }
  assert.fail('No visible match for the ' + slot + ' rim among ' + points.length + ' candidates.');
}

test('pick two rims, change the starting side, apply and reopen the guided finish',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:125000}, async () => {
    await withBlankJob('../../../fixtures/coupons/plain-ring.step', async ({page, jobId, edit}) => {
      page.setDefaultTimeout(12000);
      try {
        await edit([
          {action:'settings', body:{stock:{mode:'offset', sides:0, top:0.02, bottom:0}, workholding:'none'}},
          {action:'add', body:{kind:'guided', setup:'top', toolId:'bm6', name:'Ring lay',
            targets:{faces:['face-1']}, params:{stepover:0.6, scallopHeight:0.02, finishLeads:'none', allowFinishRamps:true}}},
        ]);
        const initial = await jobWhen(page, url, jobId, j => Boolean(row(j)), 120);
        assert.notEqual(row(initial).status,'generated');
        await page.getByRole('button',{name:/Ring lay/}).dblclick({timeout:20000});
        await page.getByRole('tab',{name:/Geometry/}).click();
        const outer = await pickRim(page,'first',14);
        const preview = await previewStarted(page);
        const first = await jobWhen(page, url, preview.jobId, j => guides(j).length===1, 120);
        assert.notEqual(row(first).status, 'generated');
        assert.equal(row(first).readouts.guided, undefined);
        assert.equal(await page.getByRole('button',{name:'Use feature geometry'}).count(),0);
        await page.getByRole('button',{name:'Clear guides',exact:true}).click();
        const cleared = await jobWhen(page,url,preview.jobId,j => guides(j).length===0,120);
        assert.deepEqual(row(cleared).targets.faces,['face-1']);
        assert.equal(await pickRim(page,'first',14), outer);
        await jobWhen(page,url,preview.jobId,j => guides(j)[0]===outer,120);
        const inner = await pickRim(page,'second',3);
        const complete = await jobWhen(page,url,preview.jobId,j => guides(j).length===2,120);
        assert.deepEqual(guides(complete), [outer,inner]);
        assert.equal(row(complete).status,'generated',row(complete).reason);
        assert.ok(row(complete).readouts.guided.maxResidualMm<=0.020001);
        assert.ok(row(complete).readouts.guided.rows>1);
        assert.equal(row(complete).targets.swarf,undefined);
        await page.getByRole('button',{name:'Swap guides',exact:true}).click();
        const swapped = j => guides(j)[0]===inner;
        const changed = await jobWhen(page,url,preview.jobId,swapped,120);
        assert.equal(row(changed).status,'generated',row(changed).reason);
        assert.deepEqual(guides(changed),[inner,outer]);
        if (process.env.CHIPWISE_GUIDED_CAPTURE) {
          await page.waitForFunction(id => window.__workbench.S.job?.setups[0]?.ops
            .some(op => op.targets?.chains?.[0]?.edges?.[0] === id && op.readouts?.guided?.rows > 1), inner);
          const [x, y] = await page.evaluate(() => {
            const {viewport} = window.__workbench;
            const r = viewport.canvas.getBoundingClientRect();
            const center = viewport.project([14,14,-0.02]);
            return [r.left + center.x, r.top + center.y];
          });
          await page.mouse.move(x,y);
          await page.mouse.wheel(0,-1240);
          await page.getByText('Checking toolpaths',{exact:true}).waitFor({state:'hidden'});
          await page.waitForTimeout(250);
          await page.screenshot({path:process.env.CHIPWISE_GUIDED_CAPTURE});
        }
        await applyPreview(page,url,preview);
        const saved = await documentOf(page,url,jobId);
        if (process.env.CHIPWISE_GUIDED_DOCUMENT) {
          await writeFile(process.env.CHIPWISE_GUIDED_DOCUMENT, JSON.stringify(saved));
        }
        const native = saved.engine.operations.find(op => op.id===row(complete).id);
        assert.equal(native.kind,'guided_finish');
        assert.deepEqual(native.targets.chains.map(c => c.edges[0]),[inner,outer]);
        const restored = await expectOk(await page.request.post(new URL('/api/jobs',url).href,{data:{saved}}));
        const checked = await jobWhen(page,url,(await restored.json()).jobId,swapped,120);
        assert.equal(row(checked).status,'generated',row(checked).reason);
        assert.deepEqual(row(checked).readouts.guided,row(changed).readouts.guided);
        await page.locator('.topbar').getByRole('button',{name:/^Undo/}).click();
        const reset = await jobWhen(page,url,jobId,j => guides(j).length===0,120);
        assert.equal(row(reset).readouts.guided, undefined);
      } catch (error) {
        console.error((await page.locator('.pbody').allInnerTexts()).join(' ').slice(-1300));
        console.error(await page.evaluate(() => { const {S,viewport}=window.__workbench;return (S.features.get(viewport.active)??[]).filter(f=>f.id.startsWith('edge-')).slice(0,5).map(e=>[e.id,e.points?.length,e.points?.[0]]);}));
        throw error;
      }
    });
  });

test('Finish faces offers the ball pattern and leaves an incomplete draft disabled',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:50000}, async () => {
    await withBlankJob('../../../fixtures/coupons/plain-ring.step', async ({page, jobId}) => {
      page.setDefaultTimeout(10000);
      await page.locator('.addrow').first().click();
      await page.locator('.cmdrow .kindpick').filter({hasText:'Finish faces'}).click();
      await page.locator('.method .kindpick').filter({hasText:'Guided finish'}).click();
      const preview = await previewStarted(page);
      const draft = j => j.setups[0].ops.find(o => o.kind === 'guided');
      const pending = await jobWhen(page,url,preview.jobId,j => Boolean(draft(j)),80);
      assert.equal(draft(pending).enabled,false);
      await page.locator('.toolpick').click();
      await page.locator('.drow[data-dpick="bm6"]').waitFor();
      assert.equal(await page.locator('.drow[data-dpick="em6"]').count(),0);
      await page.locator('.drow[data-dpick="bm6"]').dblclick();
      await jobWhen(page,url,preview.jobId,j => draft(j)?.toolId === 'bm6',80);
      await page.getByRole('tab',{name:/Geometry/}).click();
      await page.getByRole('button',{name:'Faces',exact:true}).click();
      const [x,y] = await page.evaluate(() => {
        const {viewport} = window.__workbench;
        const r = viewport.canvas.getBoundingClientRect();
        const point = viewport.project([21,14,-0.02]);
        return [r.left+point.x,r.top+point.y];
      });
      await page.mouse.click(x,y);
      await page.getByRole('button',{name:'Add face set',exact:true}).click();
      const picked = await jobWhen(page,url,preview.jobId,j => draft(j)?.targets?.faces?.length===1,80);
      assert.equal(draft(picked).enabled,false);
      assert.deepEqual(draft(picked).targets.faces,['face-1']);
      await page.getByRole('button',{name:'Pick first guide',exact:true}).waitFor();
      await discardPreview(page,url,preview);
      const base = await jobWhen(page,url,jobId);
      assert.equal(base.setups[0].ops.length,0);
    });
  });
