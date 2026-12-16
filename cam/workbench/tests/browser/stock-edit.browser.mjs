import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { jobWhen } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('stock allowances save valid keyboard edits and restore rejected text',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:30000}, async () => {
    await withBlankJob('../../../fixtures/coupons/small-pocket.step', async ({page, jobId}) => {
      await page.getByRole('tab', {name:'Stock'}).click();
      const allowance = (axis) => page.getByRole('textbox', {name:`${axis} allowance`});
      const enter = async (axis, value, commit = 'Tab') => {
        await allowance(axis).click();
        await page.keyboard.press('ControlOrMeta+a');
        if (value) await page.keyboard.insertText(value);
        else await page.keyboard.press('Backspace');
        await page.keyboard.press(commit);
      };
      assert.deepEqual(await Promise.all(['X', 'Y', 'Z'].map((axis) => allowance(axis).inputValue())), ['2', '2', '1']);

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
      const zero = await jobWhen(page, url, jobId, ({settings:{stock}}) => stock.bottom === 0);
      assert.deepEqual(zero.settings.stock.perSide, {minX:0, maxX:0, minY:0, maxY:0});
      assert.equal(zero.settings.stock.top, 0);
      assert.deepEqual(await Promise.all(['X', 'Y', 'Z'].map((axis) => allowance(axis).inputValue())), ['0', '0', '0']);

      await enter('X', '1,25', 'Enter');
      const decimal = await jobWhen(page, url, jobId, ({settings:{stock}}) => stock.perSide?.minX === 1.25);
      assert.equal(decimal.settings.stock.perSide.maxX, 1.25);
      await page.waitForFunction((rev) => window.__workbench.S.job?.rev === rev && !window.__workbench.S.job.planning, decimal.rev);
      for (const invalid of ['', '0mm', '0x10', '-0.5', '2e999']) {
        await enter('X', invalid);
        assert.equal(await allowance('X').inputValue(), '1.25', `restore the allowance after ${JSON.stringify(invalid)}`);
      }
      await page.waitForFunction(() => window.__workbench.S.edits.size === 0);
      assert.equal((await jobWhen(page, url, jobId)).rev, decimal.rev);
    });
  });
