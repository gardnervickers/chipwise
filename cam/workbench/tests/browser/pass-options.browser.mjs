import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { applyPreview, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('optional passes expand under their own switches and keep authored values', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:120000,
}, async () => {
  await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId, edit}) => {
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:1, top:0.2, bottom:0}, workholding:'none'}},
      {action:'setupSettings', target:'top', body:{fixture:'none'}},
      {action:'add', body:{kind:'facing', setup:'top', toolId:'em6', name:'Face trial'}},
      {action:'add', body:{kind:'contour', setup:'top', toolId:'em6', name:'Contour trial'}},
    ]);
    const operation = (job, name) => job.setups[0]?.ops.find(op => op.name === name);
    const contour = job => operation(job, 'Contour trial');
    const face = job => operation(job, 'Face trial');
    await jobWhen(page, url, jobId, job => Boolean(contour(job) && face(job)));
    await page.reload();

    const editor = page.locator('.op-editor');
    const passes = name => editor.getByRole('tab', {name, exact:true});
    const open = async name => {
      await page.locator('.orow').filter({hasText:name}).dblclick();
      await passes('Passes').click();
    };
    const mode = name => editor.getByRole('checkbox', {name, exact:true});
    const field = key => editor.locator(`input[id$="-${key}"]`);
    const nested = async (checkbox, key) => {
      await field(key).waitFor();
      const id = await checkbox.getAttribute('id');
      assert.equal(await field(key).evaluate((input, parent) =>
        input.closest('.field-dependents')?.previousElementSibling?.querySelector('input')?.id === parent, id), true);
    };

    await open('Contour trial');
    const depths = mode('Multiple depths');
    const roughing = mode('Roughing passes');
    const finishing = mode('Extra finish passes');
    for (const [checkbox, row] of [[depths, 'stepdown'], [roughing, 'roughingStepover'], [finishing, 'finishPasses']]) {
      assert.equal(await checkbox.isChecked(), false);
      assert.equal(await field(row).count(), 0);
    }
    await depths.check();
    const preview = await previewStarted(page);
    await nested(depths, 'stepdown');
    await field('stepdown').fill('0.7');
    await field('stepdown').press('Enter');
    await jobWhen(page, url, preview.jobId, job => contour(job)?.params.stepdown?.value === 0.7);
    await depths.uncheck();
    await field('stepdown').waitFor({state:'detached'});
    await roughing.check();
    await nested(roughing, 'roughingStepover');
    await nested(roughing, 'roughingFeed');
    assert.equal(await field('roughingStepdown').count(), 0);
    await roughing.uncheck();
    await field('roughingStepover').waitFor({state:'detached'});
    await finishing.check();
    await nested(finishing, 'finishPasses');
    await nested(finishing, 'finishStepover');
    await finishing.uncheck();
    await field('finishPasses').waitFor({state:'detached'});
    await applyPreview(page, url, preview);

    await open('Contour trial');
    await depths.check();
    assert.equal(await field('stepdown').inputValue(), '0.7');

    await open('Face trial');
    const skim = mode('Final skim');
    assert.equal(await skim.isChecked(), false);
    assert.equal(await field('finishSkim').count(), 0);
    await skim.check();
    await nested(skim, 'finishSkim');
    await nested(skim, 'finishSkimFeed');
    await skim.uncheck();
    await field('finishSkim').waitFor({state:'detached'});
  });
});
