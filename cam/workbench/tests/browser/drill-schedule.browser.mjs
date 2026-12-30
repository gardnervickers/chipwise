// Enter a partial schedule, repair it and inspect both the workbench and
// native values actually saved with the job.
import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('Peck drill saves reductions, clearing cadence and breakthrough feed', {skip:!url && 'set CHIPWISE_WB_URL',timeout:90000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader','--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1512,height:982}});
  try {
    page.setDefaultTimeout(12000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/holes.step',import.meta.url));
    const {jobId} = await (await expectOk(await page.request.post(jobs,{multipart:{
      file:{name:'holes.step',mimeType:'application/step',buffer},
    }}))).json();
    await jobWhen(page,url,jobId);
    const job = `${jobs}/${jobId}`;
    await expectOk(await page.request.post(`${job}/commands`,{data:{commands:[
      {action:'settings',body:{machine:{profileId:'generic-mill'},workholding:'none'}},
      {action:'setup',body:{side:'top'}},
    ]}}));
    await jobWhen(page,url,jobId,j => j.setups.some(s => s.id === 'top'));
    await expectOk(await page.request.post(`${job}/ops`,{data:{
      kind:'peck',setup:'top',toolId:'drill5',name:'Deep pilots',targets:{features:['holes:6']},
    }}));
    await jobWhen(page,url,jobId,j => j.setups[0].ops.length === 1);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button',{name:/Deep pilots/}).dblclick();
    await page.getByRole('tab',{name:'Passes',exact:true}).click();
    const values = [
      ['Peck','peck','peck_mm',3],
      ['Peck reduction','peckReduction','peck_reduction_mm',0.75],
      ['Minimum peck','minimumPeck','minimum_peck_mm',1.5],
      ['Full retract every (pecks)','fullRetractEvery','full_retract_every',2],
      ['Breakthrough feed length','breakthroughBand','breakthrough_band_mm',2.25],
      ['Breakthrough feed','breakthroughFeed','breakthrough_feed_mm_min',55],
    ];
    let preview;
    for (const [label,key,,value] of values) {
      const field = page.getByLabel(label,{exact:true});
      await field.fill(String(value));
      await field.press('Enter');
      preview ??= await previewStarted(page);
      const child = await jobWhen(page,url,preview.jobId,j => j.setups[0].ops[0].params[key]?.value === value,40);
      const op = child.setups[0].ops[0];
      console.log(key,op.status,op.reason);
      const partial = ['peckReduction', 'breakthroughBand'].includes(key);
      assert.equal(op.status,partial ? 'refused' : 'generated',op.reason);
    }
    if (process.env.CHIPWISE_DRILL_CAPTURE) await page.screenshot({path:process.env.CHIPWISE_DRILL_CAPTURE});
    await applyPreview(page,url,preview);
    await jobWhen(page,url,jobId,j => j.setups[0].ops[0].params.breakthroughFeed?.value === 55);
    const raw = await (await expectOk(await page.request.get(`${job}/file`))).text();
    const saved = JSON.parse(raw);
    const [op] = saved.engine.operations;
    const reopened = await (await expectOk(await page.request.post(jobs,{multipart:{
      file:{name:'holes.step',mimeType:'application/step',buffer},saved:raw,
    }}))).json();
    const restored = await jobWhen(page,url,reopened.jobId,j => j.setups[0]?.ops.length === 1);
    const drill = restored.setups[0].ops[0];
    assert.equal(drill.status,'generated',drill.reason);
    for (const kind of ['drill','peck']) {
      const fields = await page.evaluate(k => window.__workbench.S.manifest.kind(k).schema.fields,kind);
      for (const [,key,native,value] of values) {
        const field = fields.find(f => f.key === key);
        assert.equal(field.native,native);
        assert.ok(field.help.text.length);
        assert.equal(saved.ops[op.id].params[key],value);
        assert.equal(drill.params[key].value,value);
      }
    }
    if (process.env.CHIPWISE_DRILL_FILE) await writeFile(process.env.CHIPWISE_DRILL_FILE,raw);
  } catch (error) {
    console.log((await page.locator('body').innerText()).slice(-1800));
    throw error;
  } finally { await browser.close(); }
});
