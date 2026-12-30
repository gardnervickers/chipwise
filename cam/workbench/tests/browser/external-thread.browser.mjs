// Apply an edited root to a saved boss, then reimport the document.
import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;
test('an explicit stud keeps the edited external root, pitch, depth and hand', {skip:!url && 'set CHIPWISE_WB_URL',timeout:100000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader','--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1512,height:982}});
  try {
    page.setDefaultTimeout(12000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/plain-ring.step',import.meta.url));
    const file = {name:'plain-ring.step',mimeType:'application/step',buffer};
    const {jobId} = await (await expectOk(await page.request.post(jobs,{multipart:{file}}))).json();
    await jobWhen(page,url,jobId);
    const job = `${jobs}/${jobId}`;
    await expectOk(await page.request.post(`${job}/commands`,{data:{commands:[
      {action:'settings',body:{machine:{profileId:'generic-mill'},workholding:'none',stock:{mode:'cylinder',axis:'z',diameter:28,ends:0}}},
      {action:'setup',body:{side:'top'}},
    ]}}));
    await jobWhen(page,url,jobId,j => j.setups.some(s => s.id === 'top'));
    const params = {pitch:1,threadHand:'left',radialPasses:2,heights:{bottom:{from:'holeTop',offset:-3.5}}};
    await expectOk(await page.request.post(`${job}/ops`,{data:{
      kind:'threadMill',setup:'top',toolId:'tm3',name:'Left stud',targets:{faces:[0]},params,
    }}));
    const ready = await jobWhen(page,url,jobId,j => j.setups[0].ops.length === 1);
    const [op] = ready.setups[0].ops;
    assert.equal(op.status, 'refused');
    assert.match(op.reason, /root diameter/i);
    console.log('Pick before root',op.reason);
    await expectOk(await page.request.patch(`${job}/ops/${op.id}`,{data:{params:{threadMinor:27.6}}}));
    await jobWhen(page,url,jobId,j => j.setups[0].ops[0].status === 'generated');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button',{name:/Left stud/}).dblclick();
    await page.getByRole('tab',{name:'Geometry',exact:true}).click();
    await page.getByText(/For an external thread/).waitFor();
    await page.getByRole('tab',{name:'Passes',exact:true}).click();
    const root = page.getByLabel('External root diameter',{exact:true});
    await root.fill('27.4');
    await root.press('Enter');
    const preview = await previewStarted(page);
    const edited = await jobWhen(page,url,preview.jobId,j => j.setups[0].ops[0].params.threadMinor?.value === 27.4,90);
    const next = edited.setups[0].ops[0];
    console.log('Edited',next.status,next.reason,next.refusal,next.params.threadMinor,next.params.threadMajor);
    if (process.env.CHIPWISE_THREAD_CAPTURE) await page.screenshot({path:process.env.CHIPWISE_THREAD_CAPTURE});
    assert.equal(next.status,'generated',next.reason);
    await applyPreview(page,url,preview);
    await jobWhen(page,url,jobId,j => j.setups[0].ops[0].params.threadMinor?.value === 27.4);
    const raw = await (await expectOk(await page.request.get(`${job}/file`))).text();
    if (process.env.CHIPWISE_THREAD_FILE) await writeFile(process.env.CHIPWISE_THREAD_FILE,raw);
    const saved = JSON.parse(raw);
    assert.equal(saved.ops[op.id].params.threadMinor,27.4);
    const reopened = await (await expectOk(await page.request.post(jobs,{multipart:{file,saved:raw}}))).json();
    const restored = await jobWhen(page,url,reopened.jobId,j => j.setups[0]?.ops.length === 1);
    const thread = restored.setups[0].ops[0];
    assert.equal(thread.status,'generated',thread.reason);
    assert.equal(thread.params.threadMajor.value,28);
    assert.equal(thread.params.threadMinor.value,27.4);
    assert.equal(thread.params.pitch.value,1);
    assert.equal(thread.params.threadHand.value,'left');
    assert.equal(thread.params.radialPasses.value,2);
    assert.deepEqual(thread.targets,op.targets);
    assert.equal(saved.ops[op.id].params.heights.bottom.offset,-3.5);
    await expectOk(await page.request.patch(`${job}/ops/${op.id}`,{data:{params:{threadStarts:2}}}));
    const blocked = await jobWhen(page,url,jobId,j => j.setups[0].ops[0].status === 'refused',65);
    assert.match(blocked.setups[0].ops[0].reason,/single-start/);
  } catch (error) {
    console.log((await page.locator('body').innerText()).slice(-1800));
    throw error;
  } finally { await browser.close(); }
});
