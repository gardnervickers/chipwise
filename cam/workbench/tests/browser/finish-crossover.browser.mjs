// The two operations remain independent. Only Parallel owns the overlap.
import assert from 'node:assert/strict';
import { writeFile } from 'node:fs/promises';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { applyPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
test('Parallel crossover extends the shared slope split and survives save and undo',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:125000}, async () => {
    await withBlankJob('../../../fixtures/coupons/inflection.step', async ({page, jobId, edit}) => {
      page.setDefaultTimeout(12000);
      const crossoverLimit = operation => operation.readouts.machiningTarget.groups
        .flatMap(group => group.facts).find(fact => fact.label === 'Maximum crossover')?.value;
      const rows = job => job.setups[0].ops.find(op => op.name === 'Floor rows');
      await edit([
        {action:'settings', body:{stock:{mode:'offset', sides:0, top:0.05, bottom:0}, workholding:'none'}},
        {action:'add', body:{kind:'waterline', setup:'top', toolId:'bm6', name:'Walls',
          targets:{faces:['face-0']}, params:{stepdown:0.2, slopeMin:10, finishLeads:'none'}}},
        {action:'add', body:{kind:'parallel', setup:'top', toolId:'bm6', name:'Floor rows',
          targets:{faces:['face-0']}, params:{stepover:0.3, slopeMax:10, finishLeads:'none'}}},
      ]);
      const initial = await jobWhen(page,url,jobId,j => Boolean(rows(j)),140);
      const id = rows(initial).id;
      assert.equal(rows(initial).status,'generated',rows(initial).reason);
      await page.getByRole('button',{name:/Floor rows/}).dblclick({timeout:20000});
      await page.getByRole('tab',{name:/Geometry/}).click();
      const field = page.getByLabel('Crossover',{exact:true});
      await field.waitFor();
      assert.equal(await field.inputValue(),'');
      await field.fill('0.65');
      await field.press('Enter');
      const preview = await previewStarted(page);
      const changed = j => rows(j)?.params.crossover?.value === 0.65;
      const proposed = await jobWhen(page,url,preview.jobId,changed,140);
      assert.equal(rows(proposed).status,'generated',rows(proposed).reason);
      assert.equal(crossoverLimit(rows(proposed)),0.65);
      assert.equal(proposed.setups[0].ops.find(op => op.name === 'Walls').params.crossover,undefined);
      if (process.env.CHIPWISE_CROSSOVER_CAPTURE) {
        await field.scrollIntoViewIfNeeded();
        await page.screenshot({path:process.env.CHIPWISE_CROSSOVER_CAPTURE});
      }
      await applyPreview(page,url,preview);
      const saved = await documentOf(page,url,jobId);
      assert.equal(saved.ops[id].params.crossover,0.65);
      // The native operation is the unchanged template. The workbench
      // reapplies saved.ops when preparing a new plan.
      assert.equal(saved.engine.operations.find(op => op.id === id).overrides.crossover_mm,undefined);
      if (process.env.CHIPWISE_CROSSOVER_FILE) await writeFile(process.env.CHIPWISE_CROSSOVER_FILE,JSON.stringify(saved));
      const response = await expectOk(await page.request.post(new URL('/api/jobs',url).href,{data:{saved}}));
      const restored = await jobWhen(page,url,(await response.json()).jobId,changed,140);
      assert.equal(crossoverLimit(rows(restored)),0.65);
      await page.locator('.topbar').getByRole('button',{name:/^Undo/}).click();
      const reset = await jobWhen(page,url,jobId,j => rows(j)?.params.crossover?.value == null,140);
      assert.equal(crossoverLimit(rows(reset)),undefined);
    });
  });
