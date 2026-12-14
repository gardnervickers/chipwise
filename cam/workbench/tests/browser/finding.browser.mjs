import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('Show seeks to the same cut as the replay marker', {skip:!url && 'set CHIPWISE_WB_URL', timeout:35000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(5000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/step-units/cube-mm.step', import.meta.url));
    const opened = await page.request.post(jobs, {multipart:{
      file:{name:'cube-mm.step', mimeType:'application/step', buffer},
    }});
    assert.ok(opened.ok(), await opened.text());
    const {jobId} = await opened.json();
    const job = `${jobs}/${jobId}`;

    for (let i = 0; i < 90; i++) {
      const current = await (await page.request.get(job)).json();
      if (current.file?.modelBounds || current.file?.bounds) break;
      assert.ok(!current.readError, current.readError);
      await page.waitForTimeout(100);
    }
    const added = await page.request.post(`${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top'}},
      {action:'add', body:{kind:'facing', setup:'top', toolId:'em6', name:'First face'}},
    ]}});
    assert.ok(added.ok(), await added.text());
    await page.goto(`${url}#job=${jobId}`);

    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.sims.get('top')?.timeline.verified && S.issues?.rev === S.job.rev;
    });
    // Two reported locations in the same operation. Pick the later one.
    // Supply only the replay findings, keeping the real setup and job clocks.
    const start = await page.evaluate(() => {
      const {S, redraw} = window.__workbench;
      const span = S.timeline.spans[0];
      const {op, setup, local0, local1} = span;
      S.sims.get(setup).timeline.problems = [0.25, 0.75].map((f, index) => ({
        id:10 + index, op, setup, kind:'gouge', severity:'error',
        t:local0 + f * (local1 - local0), text:'Gouge ' + index,
      }));
      S.stops = null;
      S.issues.issues = [{title:'Later gouge', severity:'blocks-post', target:{op, problem:11}}];
      redraw();
      return span.t0;
    });
    await page.locator('.pill').click();
    await page.getByText('Later gouge').hover();
    await page.getByRole('button', {name:'Show', exact:true}).click();
    const position = () => page.evaluate(() => window.__workbench.S.t);
    const shown = await position();
    await page.locator('.marks button').last().click();
    const marked = await position();
    assert.ok(marked > start);
    assert.equal(shown, marked);

    // An old simulation may still be on screen after an edit.
    await page.evaluate(() => { window.__workbench.S.sims.get('top').rev--; });
    await page.locator('.pill').click();
    await page.getByText('Later gouge').click();
    assert.equal(await position(), start);
  } finally {
    await browser.close();
  }
});
