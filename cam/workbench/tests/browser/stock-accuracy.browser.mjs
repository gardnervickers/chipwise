import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('Stock accuracy follows the replay grid across edits and reloads', {skip:!url && 'set CHIPWISE_WB_URL', timeout:65000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(20000);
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
    const prepare = await page.request.post(`${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top'}},
      {action:'add', body:{kind:'facing', setup:'top', toolId:'em6'}},
    ]}});
    assert.ok(prepare.ok(), await prepare.text());
    const errors=[]; page.on("pageerror", e=>errors.push(e.message));
    await page.goto(`${url}#job=${jobId}`);

    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.sims.get('top')?.timeline.verified && S.issues?.rev === S.job.rev;
    });
    const panel = page.locator('.stock-accuracy');
    const pitch = panel.locator('span.num');
    const choose = name => panel.getByRole('button',{name,exact:true}).click();
    const input = panel.getByRole('spinbutton');
    const waitForPitch = async (min,max) => {
      await page.waitForFunction(([lo,hi]) => {
        const mm = parseFloat(document.querySelector('.stock-accuracy span.num')?.textContent);
        return mm >= lo && mm <= hi;
      }, [min,max]);
    };
    await waitForPitch(0.19,0.2);
    const normal = await pitch.textContent();
    await choose('Fine');
    await waitForPitch(0.13,0.134);
    await choose('Custom');
    await input.fill('0');
    await input.press('Enter');
    assert.equal(await input.evaluate(el => el.validity.valid),false);
    await input.fill('0.08');
    await input.press('Enter');
    await waitForPitch(0.078,0.08);
    const response = page.waitForResponse(r => r.url().includes('/sim/loads?'));
    await page.locator('.toggle-loads').click();
    const report = await (await response).json();
    assert.deepEqual(report.stockPitchMm,await page.evaluate(() => window.__workbench.S.sims.get('top').timeline.stockPitchMm));
    assert.ok(report.samples.some(s => s.force_n > 0));
    await page.reload();
    await waitForPitch(0.078,0.08);
    assert.equal(await input.inputValue(),'0.08');
    assert.equal(await panel.getByRole('button',{name:'Custom'}).getAttribute('aria-pressed'),'true');
    await input.fill('0.03');
    await input.press('Escape');
    assert.equal(await input.inputValue(),'0.08');
    await choose('Normal');
    await waitForPitch(0.19,0.2);
    assert.equal(await pitch.textContent(),normal);
    assert.equal(await input.count(),0);
    assert.deepEqual(errors,[]);
  } finally { await browser.close(); }
});
