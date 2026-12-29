// Author a mark in the floating editor, change it from a stroke to a
// closed guide, then inspect the saved operation and reopen it at an index.
import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('a projected mark retains its receiver, XY guide and new index on reload', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {chromium} = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1360,height:840}});
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.setDefaultTimeout(12000);
  try {
    const buffer = await readFile(new URL('../../../fixtures/coupons/dome.step', import.meta.url));
    const jobs = new URL('/api/jobs', url).href;
    const {jobId} = await (await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'dome.step', mimeType:'application/step', buffer},
    }}))).json();
    const job = `${jobs}/${jobId}`;
    await jobWhen(page, url, jobId);
    await expectOk(await page.request.post(`${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'xyza-table'}, workholding:'none'}},
      {action:'setup', body:{side:'top', origin:{custom:[0,0,13]}}},
      {action:'add', body:{kind:'trace', setup:'top', toolId:'em2', name:'Crown mark'}},
    ]}}));
    const op = snapshot => snapshot.setups[0]?.ops?.[0];
    await jobWhen(page,url,jobId,s => op(s)?.name === 'Crown mark');
    await page.goto(`${url}#job=${jobId}`);
    const open = async () => {
      await page.getByRole('button',{name:/Crown mark/}).dblclick();
      await page.getByRole('tab',{name:/Geometry/}).click();
    };
    await open();
    const datum = page.getByLabel('Depth from',{exact:true});
    await datum.selectOption('surface');
    const preview = await previewStarted(page);
    const settle = async check => {
      const snapshot = await jobWhen(page,url,preview.jobId,s => check(op(s)),55);
      await page.waitForFunction(rev => {
        const {S} = window.__workbench;
        return S.job?.rev === rev && !S.job.planning && !S.pending.size;
      },snapshot.rev);
      return op(snapshot);
    };
    await settle(o => o.params?.depthFrom?.value === 'surface');
    await page.getByRole('tab',{name:/Heights/}).click();
    const depth = page.getByLabel('Depth',{exact:true});
    await depth.fill('0.25');
    await depth.press('Enter');
    await settle(o => o.params?.traceDepth?.value === 0.25);
    assert.equal(await page.getByRole('button',{name:'Pick an edge or face as deep as the cut'}).count(),0);
    await page.getByRole('tab',{name:/Geometry/}).click();
    const button = name => page.getByRole('button',{name,exact:true});
    const pick = async (x,y) => {
      const spot = await page.evaluate(([x,y]) => {
        const {viewport} = window.__workbench;
        const p = viewport.project([x,y,Math.sqrt(400-x*x-y*y)-20]);
        const bounds = viewport.canvas.getBoundingClientRect();
        return [bounds.left+p.x,bounds.top+p.y];
      },[x,y]);
      await page.mouse.click(...spot);
    };
    await button('Receiving faces').click();
    await pick(-3,-1);
    await button('Add face set').click();
    await settle(o => o.targets?.faces?.length === 1);
    await button('Pick point').click();
    await pick(-3,0);
    const first = await settle(o => o.targets?.traceGuide?.length === 1);
    assert.ok(Math.abs(first.targets.traceGuide[0][0]+3)<0.2);
    await button('Undo last point').click();
    await settle(o => !o.targets?.traceGuide);
    const points = [[-4,-2],[4,-2],[0,3]];
    for (const [i,[x,y]] of points.entries()) {
      await page.getByLabel('New guide X').fill(String(x));
      await page.getByLabel('New guide Y').fill(String(y));
      await button('Add point').click();
      const saved = await settle(o => o.targets?.traceGuide?.length === i+1);
      if (i === 1) assert.equal(saved.status,'generated',JSON.stringify(saved.refusal));
    }
    await button('Closed').click();
    await settle(o => o.targets?.traceGuide?.length === 4);
    const value = page.getByLabel('X of guide point 1',{exact:true});
    await value.fill('-5');
    await value.press('Enter');
    const mark = [[-5,-2],[4,-2],[0,3],[-5,-2]];
    const closed = await settle(o => o.targets?.traceGuide?.[3]?.[0] === -5);
    assert.deepEqual(closed.targets.traceGuide, mark);
    assert.equal(closed.status,'generated',JSON.stringify(closed.refusal));
    assert.ok(await page.getByRole('img',{name:'Trace guide in operation XY'}).isVisible());
    if (process.env.CHIPWISE_TRACE_SCREENSHOT)
      await page.screenshot({path:process.env.CHIPWISE_TRACE_SCREENSHOT});
    await button('Angles').click();
    const angle = page.locator('#dir-A');
    await angle.fill('12');
    await angle.press('Enter');
    const indexed = await settle(o => o.orientation?.a === 12);
    assert.equal(indexed.status,'generated',JSON.stringify(indexed.refusal));
    assert.deepEqual(indexed.targets.traceGuide,mark);
    assert.ok(Math.abs(indexed.readouts.selectionFrame.rotation[2][1])>0.1);
    await applyPreview(page,url,preview);
    if (process.env.CHIPWISE_TRACE_FILE) {
      const result = await expectOk(await page.request.get(`${job}/file`));
      await writeFile(process.env.CHIPWISE_TRACE_FILE, await result.body());
    }
    const file = await documentOf(page,url,jobId);
    const saved = file.engine.operations[0];
    assert.deepEqual(saved.targets.traceGuide,mark);
    assert.equal(file.ops[saved.id].params.depthFrom,'surface');
    assert.equal(file.ops[saved.id].params.traceDepth,0.25);
    assert.deepEqual(saved.targets.faces,[6]);
    assert.equal(saved.orientation.a,12);
    await page.reload();
    await open();
    assert.equal(await datum.inputValue(),'surface');
    assert.equal(await value.inputValue(),'-5');
    assert.equal(Number(await angle.inputValue()),12);
    assert.equal(await button('Closed').getAttribute('aria-pressed'),'true');
    assert.deepEqual(errors,[]);
  } catch (error) {
    console.error(errors, (await page.locator('body').innerText()).slice(-1800));
    throw error;
  } finally {
    await browser.close();
  }
});
