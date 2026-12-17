import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';

const url = process.env.CHIPWISE_WB_URL;
test('same-tab job links and history switch the active document even for identical models',
  {skip:!url, timeout:45000}, async () => {
    await withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, job, jobId}) => {
      const saved = await (await page.request.get(job + '/file')).json();
      const copy = await page.request.post(new URL('/api/jobs', url).href, {data:{saved}});
      assert.ok(copy.ok(), await copy.text());
      const second = (await copy.json()).jobId;
      assert.notEqual(second, jobId);
      const opened = id => page.waitForFunction(expected => {
        const {S} = window.__workbench;
        return S.jobId === expected && S.job?.jobId === expected && !document.querySelector('#root').inert;
      }, id);
      await page.goto(url + '#job=' + second);
      await opened(second);
      await page.goBack();
      await opened(jobId);
      await page.goForward();
      await opened(second);
    });
  });
