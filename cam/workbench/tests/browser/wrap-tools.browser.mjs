import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { hasPlan } from '../../contracts/status.js';
import { applyPreview, assertBaseUntouched, expectOk, inputsOf, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('wrapped engraving offers compatible tools and clears the cutter on reset', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(5000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/bar-cross-bore.step', import.meta.url));
    const opened = await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'bar-cross-bore.step', mimeType:'application/step', buffer},
    }}));
    const {jobId} = await opened.json();
    const job = `${jobs}/${jobId}`;
    const settled = async () => {
      for (let i = 0; i < 200; i++) {
        const snap = await (await page.request.get(job)).json();
        if (hasPlan(snap) || (!snap.planning && !snap.setups?.length && snap.file?.modelBounds)) return snap;
        await page.waitForTimeout(50);
      }
      throw new Error('Plan did not settle');
    };
    let snapshot = await settled();
    const edit = async (method, path, body) => {
      await expectOk(await page.request.fetch(job + path, {method, data:{...body, rev:snapshot.rev}}));
      snapshot = await settled();
    };
    await edit('POST','/commands',{commands:[
      {action:'settings', body:{stock:{mode:'cylinder',axis:'x',diameter:12.4,ends:0.5}, machine:{profileId:'xyza-table'}, workholding:'none'}},
      {action:'setup', body:{side:'top', origin:{custom:[0,0,0]}}},
    ]});
    await edit('POST','/ops',{kind:'wrapped_trace',setup:'top',name:'Engrave rim',targets:{edges:['edge-0']},toolId:'em2'});
    const op = snapshot.setups[0].ops[0];
    assert.equal(op.toolSource, 'override');
    assert.equal(op.toolId, 'em2');
    assert.ok(snapshot.toolLibrary.some(t => t.id === 'bm3' && t.type === 'ball_mill'));
    await page.goto(`${url}#job=${jobId}`);
    // Navigation loads the shell before the job. Keep the short interaction
    // timeout for picking a tool once this revision is on screen.
    await page.waitForFunction(({jobId, rev}) => {
      const current = window.__workbench?.S.job;
      return current?.jobId === jobId && current.rev === rev && !current.planning;
    }, {jobId, rev:snapshot.rev}, {timeout:20000});
    await page.getByRole('button',{name:/Engrave rim/}).dblclick();
    await page.locator('.toolpick').click();
    await page.locator('.drow').first().waitFor();
    const fits = await page.locator('.drow').evaluateAll(rows => rows.map(row => row.dataset.dpick));
    assert.ok(fits.includes('em3'));
    assert.ok(!fits.includes('bm3'));
    assert.deepEqual(fits.slice().sort(), op.readouts.toolFits.slice().sort(), 'the library lists exactly the compatible tools');
    await page.keyboard.press('Escape');
    // The reset is previewed in a child job; the base keeps its override until Apply.
    const response = page.waitForResponse(r => new URL(r.url()).pathname.endsWith(`/ops/${op.id}`) && r.request().method() === 'PATCH');
    await page.locator('.ctl').filter({has:page.locator('.toolpick')}).locator('.reset').click();
    const reset = await expectOk(await response);
    assert.deepEqual(reset.request().postDataJSON(), {reset:['toolId']});
    const preview = await previewStarted(page);
    assert.equal(new URL(reset.url()).pathname, `/api/jobs/${preview.jobId}/ops/${op.id}`, 'the reset goes to the preview');
    const unselected = (job) => {
      const engrave = job.setups[0].ops.find(o => o.id === op.id);
      assert.equal(engrave.toolSource, 'unset');
      assert.equal(engrave.toolId, null);
      assert.equal(engrave.recipe, null);
      assert.notEqual(engrave.status, 'generated', engrave.reason);
    };
    const child = await jobWhen(page, url, preview.jobId, j => j.setups[0].ops.find(o => o.id === op.id)?.toolSource === 'unset');
    unselected(child);
    assert.deepEqual(inputsOf(child), inputsOf(snapshot).map(o => o.id === op.id ? {...o, toolSource:'unset', toolId:null} : o), 'the preview changes only the tool');
    const base = await assertBaseUntouched(page, url, preview);
    assert.equal(base.setups[0].ops[0].toolSource, 'override');
    assert.equal(base.setups[0].ops[0].toolId, 'em2');
    await applyPreview(page, url, preview);
    snapshot = await settled();
    unselected(snapshot);
    assert.deepEqual(inputsOf(snapshot), inputsOf(child), 'Apply commits what was previewed');
  } finally {
    await browser.close();
  }
});
