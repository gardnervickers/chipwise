import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { applyPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('Adaptive refines slope cuts independently of main stepdown and restores automatic on reset', {
  skip: !url && 'set CHIPWISE_WB_URL', timeout: 240000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/ramp.step', async ({page, job, jobId, edit}) => {
    page.setDefaultTimeout(12000);
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:1, top:0.5, bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em4', name:'Ramp cleanup',
        params:{heights:{bottom:{from:'stockTop',offset:-3.7}},
          stepdown:3, stepover:0.9, leaveWalls:0.3, leaveFloors:0.2}}},
    ]);
    const op = j => j.setups[0]?.ops[0];
    const base = await jobWhen(page,url,jobId,j => !!op(j));
    assert.equal(op(base).status,'generated',op(base).reason);
    const id = op(base).id;
    const cutHash = async (id, rev) => {
      const response = await expectOk(await page.request.get(new URL(`/api/jobs/${id}/toolpaths?rev=${rev}`,url).href));
      const {ops} = await response.json();
      assert.equal(ops.length,1);
      assert.ok(ops[0].kinds.includes('cut'));
      return createHash('sha256').update(ops[0].segments).update(JSON.stringify(ops[0].kinds)).digest('hex');
    };
    const before = await cutHash(jobId,base.rev);
    await page.reload();
    await page.getByRole('button',{name:/Ramp cleanup/}).dblclick();
    const editor = page.locator('.op-editor');
    await editor.getByRole('tab',{name:'Passes',exact:true}).click();
    const field = editor.locator('.fld').filter({has:page.getByLabel('Fine step-up spacing',{exact:true})});
    const number = field.getByLabel('Fine step-up spacing',{exact:true});
    await number.waitFor();
    assert.equal(await number.inputValue(),'');
    assert.equal(await number.getAttribute('placeholder'),'Automatic');
    await field.hover();
    await page.getByRole('tooltip').filter({hasText:'trim stairs left on slopes'}).locator('svg').waitFor();
    const schema = await page.evaluate(() => {
      const fields = k => window.__workbench.S.manifest.kind(k).schema.fields;
      return {adaptive:fields('adaptive').find(f => f.key === 'fineStepdown'),
        parallel:fields('parallel').some(f => f.key === 'fineStepdown')};
    });
    assert.equal(schema.adaptive.native,'fine_stepdown_mm');
    assert.equal(schema.adaptive.unit,'mm');
    assert.equal(schema.parallel,false);

    await number.fill('0.6');
    await number.press('Enter');
    const preview = await previewStarted(page);
    const isFine = j => op(j)?.params.fineStepdown?.value === 0.6;
    const refined = await jobWhen(page,url,preview.jobId,isFine);
    assert.equal(op(refined).status,'generated',op(refined).reason);
    assert.equal(op(refined).params.stepdown.value,3);
    assert.ok(op(refined).readouts.roughingFineStepUpLevels > 0);
    await field.getByText(/fine step-up levels? cut/).waitFor();
    const finePath = await cutHash(preview.jobId,refined.rev);
    assert.notEqual(finePath,before);
    assert.equal(await cutHash(jobId,base.rev),before);
    const applied = await applyPreview(page,url,preview);
    assert.equal(await cutHash(jobId,applied.rev),finePath);
    const saved = await documentOf(page,url,jobId);
    assert.equal(saved.ops[id].params.fineStepdown,0.6);
    const copy = await (await expectOk(await page.request.post(new URL('/api/jobs',url).href,{data:{saved}}))).json();
    const reopened = await jobWhen(page,url,copy.jobId,isFine);
    assert.equal(await cutHash(copy.jobId,reopened.rev),finePath);

    if (await editor.count() === 0) {
      await page.getByRole('button',{name:/Ramp cleanup/}).dblclick();
    }
    await editor.getByRole('tab',{name:'Passes',exact:true}).click();
    assert.equal(await number.inputValue(),'0.6');
    await field.getByRole('button',{name:'Back to the plan'}).click();
    const restoring = await previewStarted(page);
    const isAutomatic = j => op(j)?.params.fineStepdown?.value == null;
    const reset = await jobWhen(page,url,restoring.jobId,isAutomatic);
    assert.equal(await cutHash(restoring.jobId,reset.rev),before);
    await applyPreview(page,url,restoring);
    assert.equal((await documentOf(page,url,jobId)).ops[id].params.fineStepdown,undefined);
    await page.locator('.topbar').getByRole('button',{name:/^Undo/}).click();
    const undone = await jobWhen(page,url,jobId,isFine);
    assert.equal(await cutHash(jobId,undone.rev),finePath);
  });
});

test('Adaptive identifies when fine spacing contributes no cut', {
  skip: !url && 'set CHIPWISE_WB_URL', timeout: 90000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/small-pocket.step', async ({page, jobId, edit}) => {
    page.setDefaultTimeout(12000);
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:0, top:0, bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em4', name:'Vertical walls',
        params:{stepdown:3, fineStepdown:0.6, stepover:0.9, leaveWalls:0.3, leaveFloors:0.2}}},
    ]);
    const op = j => j.setups[0]?.ops[0];
    const result = await jobWhen(page,url,jobId,j => !!op(j));
    assert.equal(op(result).status,'generated',op(result).reason);
    assert.equal(op(result).readouts.roughingFineStepUpLevels,0);
    await page.reload();
    await page.getByRole('button',{name:/Vertical walls/}).dblclick();
    await page.locator('.op-editor').getByRole('tab',{name:'Passes',exact:true}).click();
    await page.getByText('No cuts at fine step-up levels.',{exact:true}).waitFor();
  });
});
