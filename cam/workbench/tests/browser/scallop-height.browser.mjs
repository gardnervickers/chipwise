import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { applyPreview, discardPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
const evidence = process.env.CHIPWISE_SCALLOP_EVIDENCE;
const options = {skip:!url && 'set CHIPWISE_WB_URL', timeout:150000};

for (const [kind, value, spacing] of [
  ['parallel', 0.0054, [['Stepover', 'Maximum stepover']]],
  ['waterline', 0.010, [['Flat-area stepover', 'Max flat stepover'], ['Stepdown', 'Maximum stepdown']]],
]) {
  test(`authors and clears Scallop height for ${kind}`, options, async t => {
    await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId, edit}) => {
      page.setDefaultTimeout(20000);
      const name = `Coupon ${kind}`;
      const op = job => job.setups[0].ops.find(op => op.name === name);
      await edit([
        {action:'settings', body:{stock:{mode:'offset', sides:0, top:0.05, bottom:0}, workholding:'none'}},
        {action:'add', body:{kind, setup:'top', toolId:'bm6', name,
          params:{stepover:1, slopeMax:10, finishLeads:'none'}}},
      ]);
      const original = await jobWhen(page, url, jobId, job => Boolean(op(job)), 120);
      t.diagnostic('Fixed-spacing plan published');
      assert.equal(op(original).status, 'generated', op(original).reason);
      const id = op(original).id;
      const passes = page.getByRole('tab', {name:'Passes', exact:true});
      const field = page.getByLabel('Scallop height', {exact:true});
      const select = async () => {
        if (!await passes.isVisible()) {
          await page.locator('.orow').filter({hasText:name}).first().press('Enter');
        }
        if (!await field.isVisible()) await passes.click();
        await field.waitFor();
      };
      await select();
      assert.equal(await field.inputValue(), '');
      for (const [initial] of spacing) await page.getByLabel(initial, {exact:true}).waitFor();
      assert.equal(await page.getByLabel('Scallop height', {exact:true}).evaluate(el => el.disabled), false);

      const changedRequest = page.waitForResponse(response => response.request().method() === 'PATCH'
        && response.request().postDataJSON()?.params?.scallopHeight === value, {timeout:15000});
      await field.fill(String(value));
      await field.press('Enter');
      const preview = await previewStarted(page);
      const editResponse = await expectOk(await changedRequest);
      t.diagnostic(`Height edit accepted at revision ${(await editResponse.json()).rev}`);
      const planned = await jobWhen(page, url, preview.jobId, job => op(job)?.params.scallopHeight?.value === value, 175);
      t.diagnostic('Scallop-height preview published');
      const changed = op(planned);
      assert.equal(changed.status, 'generated', changed.reason);
      assert.equal(changed.params.scallopHeight.source, 'override');
      assert.equal(changed.readouts.scallopHeight.targetMm, value);
      assert.equal(changed.readouts.scallopHeight.planningToleranceMm, value * 0.5);
      await page.locator('[id$="-scallopHeight-result"]').waitFor({state:'visible'});
      for (const [, enabled] of spacing) await page.getByLabel(enabled, {exact:true}).waitFor();
      if (evidence) {
        await mkdir(evidence, {recursive:true});
        await page.screenshot({path:join(evidence, `${kind}.png`)});
      }

      await applyPreview(page, url, preview);
      const saved = await documentOf(page, url, jobId);
      assert.equal(saved.ops[id].params.scallopHeight, value);
      const restored = await expectOk(await page.request.post(new URL('/api/jobs', url).href, {data:{saved}}));
      const {jobId:restoredId} = await restored.json();
      const reopened = await jobWhen(page, url, restoredId, job => op(job)?.params.scallopHeight?.value === value, 175);
      assert.deepEqual(op(reopened).readouts.scallopHeight, changed.readouts.scallopHeight);
      t.diagnostic('Saved height reopened in a separate session');
      await page.reload();
      await select();
      assert.equal(await field.inputValue(), String(value));

      if (kind === 'parallel') {
        // A tiny request is refused without rounding to zero or reusing the
        // last valid measurement. Blur and refocus before discarding it.
        await field.fill('0.0004');
        await field.press('Enter');
        const tiny = await previewStarted(page);
        const refused = await jobWhen(page, url, tiny.jobId, job => op(job)?.params.scallopHeight?.value === 0.0004, 120);
        assert.equal(op(refused).status, 'refused');
        assert.match(op(refused).reason, /supported resolution/);
        assert.equal(op(refused).readouts.scallopHeight, undefined);
        await passes.focus();
        await field.focus();
        assert.equal(await field.inputValue(), '0.0004');
        await discardPreview(page, url, tiny);
        await select();
        assert.equal(await field.inputValue(), String(value));
      }

      const clear = page.locator('.fld').filter({has:field}).getByRole('button', {name:'Back to the plan'});
      await clear.click();
      const reset = await previewStarted(page);
      const fixed = await jobWhen(page, url, reset.jobId, job => op(job)?.params.scallopHeight?.value == null, 120);
      assert.equal(op(fixed).status, 'generated', op(fixed).reason);
      assert.equal(op(fixed).readouts.scallopHeight, undefined);
      for (const [initial] of spacing) await page.getByLabel(initial, {exact:true}).waitFor();
      await applyPreview(page, url, reset);
      const cleared = await documentOf(page, url, jobId);
      assert.equal(cleared.ops[id].params?.scallopHeight, undefined);
      assert.equal(cleared.engine.operations.find(op => op.id === id).overrides.scallop_height_mm, undefined);

      await page.locator('.topbar').getByRole('button', {name:/^Undo/}).click();
      const undone = await jobWhen(page, url, jobId, job => op(job)?.params.scallopHeight?.value === value, 175);
      assert.deepEqual(op(undone).readouts.scallopHeight, changed.readouts.scallopHeight);
    });
  });
}
