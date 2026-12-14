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
