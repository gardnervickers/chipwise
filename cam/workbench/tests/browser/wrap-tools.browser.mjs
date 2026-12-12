import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('wrapped engraving offers compatible tools and resets to automatic choice', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(5000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/bar-cross-bore.step', import.meta.url));
    const opened = await page.request.post(jobs, {multipart:{
      file:{name:'bar-cross-bore.step', mimeType:'application/step', buffer},
    }});
    assert.ok(opened.ok(), await opened.text());
    const {jobId} = await opened.json();
    const job = `${jobs}/${jobId}`;
    const settled = async () => {
      for (let i = 0; i < 200; i++) {
        const snap = await (await page.request.get(job)).json();
        if (!snap.planning && (snap.planRevision === snap.rev || !snap.setups?.length && snap.file?.modelBounds)) return snap;
        await page.waitForTimeout(50);
      }
      throw new Error('Plan did not settle');
    };
    let snapshot = await settled();
    const edit = async (method, path, body) => {
      const result = await page.request.fetch(job + path, {method, data:{...body, rev:snapshot.rev}});
      assert.ok(result.ok(), (await result.text()).slice(0, 400));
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
    await page.getByRole('button',{name:/Engrave rim/}).click();
    await page.locator('.toolpick').click();
    await page.locator('.drow').first().waitFor();
    const fits = await page.locator('.drow').evaluateAll(rows => rows.map(row => row.dataset.dpick));
    assert.ok(fits.includes('em3'));
    assert.ok(!fits.includes('bm3'));
    assert.deepEqual(fits, op.readouts.toolFits);
    await page.keyboard.press('Escape');
    const response = page.waitForResponse(r => r.url() === `${job}/ops/${op.id}` && r.request().method() === 'PATCH');
    await page.locator('.ctl').filter({has:page.locator('.toolpick')}).locator('.reset').click();
    const reset = await response;
    assert.deepEqual(reset.request().postDataJSON(), {reset:['toolId']});
    assert.ok(reset.ok(), (await reset.text()).slice(0, 400));
    snapshot = await settled();
    const automatic = snapshot.setups[0].ops[0];
    assert.equal(automatic.toolSource, 'auto');
    assert.equal(automatic.toolId, 'em3');
    assert.equal(automatic.status, 'generated', automatic.reason);
  } finally {
    await browser.close();
  }
});
