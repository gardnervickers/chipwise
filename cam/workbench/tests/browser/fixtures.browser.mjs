import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { jobWhen } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('each of two setups adds, edits and removes its own fixtures', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000},
  () => withBlankJob('../../../samples/bracket.step', async ({page, jobId, edit}) => {
    await page.goto('about:blank');
    await edit([{action:'setup', body:{side:'bottom', fixture:'vise'}}]);
    const settled = (check) => jobWhen(page, url, jobId, check, 125);
    const job = () => jobWhen(page, url, jobId);
    const setups = (await job()).setups.map(s => s.id);
    assert.equal(setups.length, 2);
    await page.goto(url + '#job=' + jobId);
    const openFixture = async (id) => {
      await page.locator('.srow .t').nth(setups.indexOf(id)).click();
      await page.getByRole('tab', {name:'Workholding'}).click();
    };
    const itemsOf = (j, id) => (j.fixtures?.items ?? []).filter((item) => item.setup === id);

    // Each setup's grip depth is its own. Both start in a vise; a toe
    // clamp added below holds its setup instead.
    const grip = async (id, value) => {
      await openFixture(id);
      const input = page.getByLabel('Grip depth', {exact:true});
      await input.fill(String(value));
      await input.press('Enter');
    };
    await grip(setups[1], 4);
    const final = await settled((j) => j.setups[1].setupSettings?.vise?.gripDepth === 4);
    assert.equal(final.setups[0].setupSettings?.vise?.gripDepth, undefined, 'the first setup keeps its own vise');

    for (const [index, id] of setups.entries()) {
      const other = setups[1 - index];
      const before = itemsOf(await job(), other);
      await openFixture(id);
      await page.getByRole('button', {name:/^Toe clamps$/i}).click();
      let current = await settled((j) => itemsOf(j, id).length === 2);
      const [first, second] = itemsOf(current, id);
      assert.deepEqual([first.kind, second.kind], ['clamp', 'clamp']);

      // Make the first clamp 30 mm wide.
      const width = page.getByLabel(first.name + ' Width X', {exact:true});
      await width.fill('30');
      await width.press('Enter');
      await width.blur();
      current = await settled((j) => Math.abs((itemsOf(j, id).find((item) => item.id === first.id)?.size?.[0] ?? 0) - 30) < 1e-6);

      // Remove the second.
      await page.getByRole('button', {name:'Remove ' + second.name, exact:true}).click();
      current = await settled((j) => itemsOf(j, id).length === 1);
      assert.deepEqual(itemsOf(current, other), before, `setup ${other} keeps its fixtures`);
    }
  }));
