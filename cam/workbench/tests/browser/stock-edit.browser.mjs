import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { jobWhen } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('stock dimensions save valid keyboard edits and restore rejected text',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:30000}, async () => {
    await withBlankJob('../../../fixtures/coupons/small-pocket.step', async ({page, jobId}) => {
      await page.getByRole('tab', {name:'Stock'}).click();
      const allowance = (axis) => page.getByRole('textbox', {name:`${axis} total extra`});
      const enter = async (axis, value, commit = 'Tab') => {
        await allowance(axis).click();
        await page.keyboard.press('ControlOrMeta+a');
        if (value) await page.keyboard.insertText(value);
        else await page.keyboard.press('Backspace');
        await page.keyboard.press(commit);
      };
      assert.deepEqual(await Promise.all(['X', 'Y', 'Z'].map((axis) => allowance(axis).inputValue())), ['4', '4', '2']);

      // Queue the other two axes before the first edit can reach the server.
      const release = Promise.withResolvers();
      await page.route('**/settings', async (route) => {
        await release.promise;
        await route.continue();
      }, {times:1});
      try {
        await Promise.all([page.waitForRequest('**/settings'), enter('X', '0')]);
        await enter('Y', '0', 'Enter');
        await enter('Z', '0');
      } finally {
        release.resolve();
      }
      const zero = await jobWhen(page, url, jobId, ({settings:{stock}}) => stock.extra?.[2] === 0);
      assert.deepEqual(zero.settings.stock.extra, [0, 0, 0]);
      assert.deepEqual(await Promise.all(['X', 'Y', 'Z'].map((axis) => allowance(axis).inputValue())), ['0', '0', '0']);

      await enter('X', '1,25', 'Enter');
      const decimal = await jobWhen(page, url, jobId, ({settings:{stock}}) => stock.extra?.[0] === 1.25);
      assert.deepEqual(decimal.settings.stock.extra, [1.25, 0, 0]);
      await page.waitForFunction((rev) => window.__workbench.S.job?.rev === rev && !window.__workbench.S.job.planning, decimal.rev);
      for (const invalid of ['', '0mm', '0x10', '-0.5', '2e999']) {
        await enter('X', invalid);
        assert.equal(await allowance('X').inputValue(), '1.25', `restore the allowance after ${JSON.stringify(invalid)}`);
      }
      await page.waitForFunction(() => window.__workbench.S.edits.size === 0);
      assert.equal((await jobWhen(page, url, jobId)).rev, decimal.rev);

      await enter('Z', '5');
      const alignment = page.getByRole('group', {name:'Z placement'});
      await alignment.getByRole('button', {name:'+', exact:true}).click();
      const inset = page.getByRole('textbox', {name:'Z placement offset'});
      await inset.fill('1');
      await inset.press('Enter');
      const placed = await jobWhen(page, url, jobId, ({settings:{stock}}) =>
        stock.placement?.[2]?.anchor === 'plus' && stock.placement[2].offset === 1);
      const span = placed.file.modelBounds.max[2] - placed.file.modelBounds.min[2];
      await page.getByRole('button', {name:'Absolute', exact:true}).click();
      const height = page.getByRole('textbox', {name:'Z height'});
      assert.equal(Number(await height.inputValue()), span + 5);
      await height.fill(String(span + 10));
      await height.press('Enter');
      const resized = await jobWhen(page, url, jobId, ({settings:{stock}}) => stock.size?.[2] === span + 10);
      assert.deepEqual(resized.settings.stock.placement[2], {anchor:'plus',offset:1});
      assert.equal(await inset.inputValue(), '1');
    });
  });
