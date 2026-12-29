import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {withBlankJob} from './blank.mjs';
import {documentOf, jobWhen} from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
const part = '../../../fixtures/coupons/blind-hole.step';

test('re-export preserves a linked reach and a missing edge leaves the original job intact',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:80000},
  () => withBlankJob(part, async ({page, jobId, edit}) => {
    page.setDefaultTimeout(15000);
    await edit([{action:'add', body:{kind:'facing', setup:'top', name:'Linked reach',
      toolId:'em6', params:{stickout:{edge:'edge-0', at:0.25}}}}]);
    const current = await jobWhen(page, url, jobId, j => j.setups[0].ops.length === 1);
    const id = current.setups[0].ops[0].id;
    const before = await documentOf(page, url, jobId);
    const reach = doc => doc.ops[id].params.stickoutReach;
    assert.deepEqual(reach(before), {edge:'edge-0', at:0.25});
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Linked reach/}).waitFor();
    const compare = async (name, buffer) => {
      await page.locator('.filebtn').click();
      const [input] = await Promise.all([page.waitForEvent('filechooser'),
        page.getByRole('menuitem', {name:'New version of the model'}).click()]);
      await input.setFiles({name, mimeType:'application/step', buffer});
      const use = page.getByRole('button', {name:'Use this version'});
      await use.waitFor();
      return use;
    };
    const other = await readFile(new URL('../../../fixtures/step-units/cube-mm.step', import.meta.url));
    const blocked = await compare('different.step', other);
    assert.ok(await blocked.isDisabled());
    await page.getByText(/Linked reach.*Reselect.*edge-0/).waitFor();
    await page.getByRole('button', {name:'Not now'}).click();
    assert.deepEqual(await documentOf(page, url, jobId), before);

    // A different exporter can enumerate the same faces in reverse order.
    const source = await readFile(new URL(part, import.meta.url), 'utf8');
    const reversed = source.replace(/CLOSED_SHELL\('',\((#[\d,#]+)\)\)/,
      (_, faces) => `CLOSED_SHELL('',(${faces.split(',').reverse().join(',')}))`);
    assert.notEqual(reversed, source);
    const accept = await compare('reordered.step', Buffer.from(reversed));
    await accept.click();
    await page.waitForFunction(old => window.__workbench.S.jobId !== old && window.__workbench.S.jobId, jobId);
    const next = await page.evaluate(() => window.__workbench.S.jobId);
    await jobWhen(page, url, next, j => j.setups[0].ops.length === 1);
    const changed = await documentOf(page, url, next);
    assert.notEqual(reach(changed).edge, reach(before).edge);
    assert.equal(reach(changed).at, 0.25);
    assert.deepEqual(await documentOf(page, url, jobId), before);
  }));

test('model mesh precision compares, reapplies, reopens and undoes on a trimmed model',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:100000},
  () => withBlankJob(part, async ({page, job, jobId, edit}) => {
    page.setDefaultTimeout(15000);
    await edit([{action:'add', body:{kind:'facing', setup:'top', name:'Linked reach',
      toolId:'em6', params:{stickout:{edge:'edge-0', at:0.25}}}}]);
    const original = await jobWhen(page, url, jobId, j => j.setups[0].ops.length === 1);
    const id = original.setups[0].ops[0].id;
    const before = await documentOf(page, url, jobId);
    assert.equal(before.engine.step.mesh_limit_mm, undefined);
    const precision = page.getByLabel('Mesh deflection limit (mm)', {exact:true});
    const model = page.locator('.jobhead').getByRole('button', {name:/Model.*blind-hole\.step/});
    await model.click();
    await precision.fill('0.00001');
    await page.getByRole('button', {name:'Compare resolution'}).click();
    await page.getByText(/Enter a mesh deflection limit from/).waitFor();
    assert.deepEqual(await documentOf(page, url, jobId), before);

    const compare = async (value, modelJob = job) => {
      await precision.fill(value);
      const expected = page.waitForResponse(r => r.url() === modelJob + '/model' && r.request().method() === 'POST');
      await page.getByRole('button', {name:'Compare resolution'}).click();
      const response = await expected;
      assert.ok(response.ok(), await response.text());
      return response.json();
    };
    const proposed = await compare('0.002');
    assert.equal(proposed.report.canApply, true);
    assert.equal(proposed.report.meshLimitMm, 0.002);
    assert.ok(proposed.report.meshDeflectionMm <= 0.002);
    assert.deepEqual(await documentOf(page, url, jobId), before);
    const ghost = await page.request.get(`${job}/mesh?model=${encodeURIComponent(proposed.preview.model)}`);
    assert.ok(ghost.ok(), await ghost.text());

    await page.getByRole('button', {name:'Use this resolution'}).click();
    await page.waitForFunction(old => window.__workbench.S.jobId !== old && window.__workbench.S.jobId, jobId);
    const refinedId = await page.evaluate(() => window.__workbench.S.jobId);
    const refined = await jobWhen(page, url, refinedId, j => j.setups[0].ops.length === 1);
    assert.equal(refined.file.meshLimitMm, 0.002);
    assert.ok(refined.file.meshDeflectionMm <= 0.002);
    assert.equal(refined.file.sha256, original.file.sha256);
    assert.deepEqual(refined.setups[0].ops[0].id, id);
    const saved = await documentOf(page, url, refinedId);
    assert.equal(saved.engine.step.mesh_limit_mm, 0.002);
    assert.equal(saved.engine.step.product, before.engine.step.product);
    assert.deepEqual(saved.ops[id].params.stickoutReach, before.ops[id].params.stickoutReach);
    assert.equal(saved.engine.finish_tolerance_mm, before.engine.finish_tolerance_mm);

    const reopened = await page.request.post(new URL('/api/jobs', url).href, {data:{saved}});
    assert.ok(reopened.ok(), await reopened.text());
    const {jobId:reopenedId} = await reopened.json();
    const opened = await jobWhen(page, url, reopenedId, j => j.setups[0].ops.length === 1);
    assert.equal(opened.file.meshLimitMm, refined.file.meshLimitMm);
    assert.equal(opened.file.meshDeflectionMm, refined.file.meshDeflectionMm);
    assert.deepEqual(await documentOf(page, url, reopenedId), saved);

    await page.locator('.topbar').getByRole('button', {name:/^Undo/}).click();
    await page.waitForFunction(id => window.__workbench.S.jobId === id, jobId);
    assert.deepEqual(await documentOf(page, url, jobId), before);

    const reopenedJob = new URL(`/api/jobs/${reopenedId}`, url).href;
    const rename = await page.request.patch(`${reopenedJob}/ops/${id}`, {data:{name:'Keep the linked reach'}});
    assert.ok(rename.ok(), await rename.text());
    const renamed = await jobWhen(page, url, reopenedId, j => j.setups[0].ops[0]?.name === 'Keep the linked reach');
    assert.equal(renamed.file.meshLimitMm, 0.002);
    assert.equal((await documentOf(page, url, reopenedId)).engine.step.mesh_limit_mm, 0.002);

    await page.goto(`${url}#job=${reopenedId}`);
    await model.click();
    assert.equal(await precision.inputValue(), '0.002');
    const standard = await compare('', reopenedJob);
    assert.equal(standard.report.meshLimitMm, null);
    assert.equal(standard.report.meshDeflectionMm, original.file.meshDeflectionMm);
    assert.notEqual(standard.preview.model, proposed.preview.model);
    await page.getByRole('button', {name:'Use this resolution'}).click();
    await page.waitForFunction(old => window.__workbench.S.jobId !== old && window.__workbench.S.jobId, reopenedId);
    const clearedId = await page.evaluate(() => window.__workbench.S.jobId);
    const cleared = await jobWhen(page, url, clearedId, j => j.setups[0].ops.length === 1);
    assert.equal(cleared.file.meshLimitMm, null);
    const clearedFile = await documentOf(page, url, clearedId);
    assert.equal(clearedFile.engine.step.mesh_limit_mm, undefined);
    assert.deepEqual(clearedFile.ops[id].params.stickoutReach, before.ops[id].params.stickoutReach);
  }));
