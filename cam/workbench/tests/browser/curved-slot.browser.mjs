// Edit two concentric rims in the actual workbench, break the spacing,
// repair it, then inspect what Apply saved and what reload displays.
import assert from 'node:assert/strict';
import { readFile, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('Slot measures directed arc rims and refuses changed spacing', {skip:!url && 'set CHIPWISE_WB_URL',timeout:120000}, async () => {
  const {chromium} = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1360,height:840}});
  const errors = [], responses = [], playbackConflicts = [], interruptedFull = [];
  const jobsSeen = new Set(), fullResponses = new Map(), fullOnScreen = new Map();
  page.on('pageerror', error => errors.push(error.message));
  page.on('response', response => {
    const request = new URL(response.url());
    const endpoint = request.pathname.match(/^\/api\/jobs\/([^/]+)\/sim(\/volume)?$/);
    const rev = Number(request.searchParams.get('rev'));
    const topPlayback = response.request().method() === 'GET' && endpoint &&
      Number.isSafeInteger(rev) && rev > 0 && request.searchParams.get('setup') === 'top';
    const key = topPlayback ? `${endpoint[1]}:${rev}` : null;
    const full = key && !endpoint[2] && !request.searchParams.has('built') && response.status() === 200;
    if (!full && response.status() < 400) return;
    responses.push((async () => {
      const playback = key ? {jobId:endpoint[1],key,rev,request:request.href} : null;
      let message;
      try {
        message = await response.text();
      } catch (error) {
        // Chromium can deliver headers before canceling the discarded body.
        if (full) interruptedFull.push(playback);
        else errors.push([response.status(),response.url(),String(error)]);
        return;
      }
      let body;
      try { body = JSON.parse(message); } catch { /* Malformed responses fail below. */ }
      if (full && body?.rev === rev && body.setup === 'top' && body.built === undefined &&
          (body.programEmpty === true || body.ops?.length)) {
        fullResponses.set(key,body.programEmpty === true);
        return;
      }
      if (response.status() === 409 && key) {
        const built = Number(request.searchParams.get('built'));
        if (Number.isSafeInteger(built) && built > 0 &&
            body?.error === 'Partial playback was replaced' && body.details === null) {
          playbackConflicts.push({...playback,partial:true});
          return;
        }
        // New edits can supersede a background read of an older revision.
        const latest = body?.details?.rev;
        const superseded = body?.error === 'Simulation revision was superseded' && body.details === null;
        const advanced = Number.isSafeInteger(latest) && latest > rev &&
          body.error === `Job changed to revision ${latest}. Refresh before editing.`;
        if (superseded || advanced) {
          playbackConflicts.push(playback);
          return;
        }
      }
      errors.push([response.status(),response.url(),message.slice(0,200)]);
    })());
  });
  page.setDefaultTimeout(10000);
  try {
    const buffer = await readFile(new URL('../../../fixtures/coupons/tall-block.step', import.meta.url));
    const jobs = new URL('/api/jobs',url).href;
    const {jobId} = await (await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'tall-block.step', mimeType:'application/step', buffer},
    }}))).json();
    jobsSeen.add(jobId);
    const job = `${jobs}/${jobId}`;
    await jobWhen(page,url,jobId);
    await expectOk(await page.request.post(`${job}/commands`, {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}, stock:{mode:'offset',sides:0,top:2,bottom:0}, workholding:'none'}},
      {action:'setup', body:{side:'top', origin:{custom:[0,0,30]}}},
      {action:'add', body:{kind:'slot', setup:'top', toolId:'em2', name:'Seal groove'}},
    ]}}));
    const op = snapshot => snapshot.setups[0]?.ops?.[0];
    const initial = op(await jobWhen(page,url,jobId,s => op(s)?.name === 'Seal groove'));
    await expectOk(await page.request.patch(`${job}/ops/${initial.id}`, {data:{params:{heights:{bottom:{from:'stockTop',offset:-1}}}}}));
    await page.goto(`${url}#job=${jobId}`);
    const open = async () => {
      await page.getByRole('button',{name:/Seal groove/}).dblclick();
      await page.getByRole('tab',{name:/Geometry/}).click();
    };
    await open();
    const field = name => page.getByLabel(name,{exact:true});
    const button = name => page.getByRole('button',{name,exact:true});
    await field('Slot geometry').selectOption('rims');
    let preview = await previewStarted(page);
    jobsSeen.add(preview.jobId);
    let revision = 0;
    const waitForFullPlayback = async snapshot => {
      const key = `${snapshot.jobId}:${snapshot.rev}`;
      const current = op(snapshot);
      const cut = current.status === 'generated' ? current.id : null;
      await page.waitForFunction(({key,rev,cut}) => {
        const {S} = window.__workbench;
        if (S.planDone !== key || S.job?.rev !== rev || S.job.planning || S.pending.size) return false;
        const playback = S.sims.get('top');
        return cut ? playback?.rev === rev && !playback.partial &&
          playback.timeline.ops.some(operation => operation.id === cut) : !playback;
      },{key,rev:snapshot.rev,cut});
      await Promise.all(responses);
      assert.equal(fullResponses.get(key),!cut,`full response for ${key}`);
      fullOnScreen.set(key,{jobId:snapshot.jobId,rev:snapshot.rev,empty:!cut});
    };
    const settle = async (check = () => true) => {
      const snapshot = await jobWhen(page,url,preview.jobId,s => s.rev > revision && check(op(s)),50);
      revision = snapshot.rev;
      await waitForFullPlayback(snapshot);
      return op(snapshot);
    };
    const number = async (key,value) => {
      await field(key).fill(String(value));
      await field(key).press('Enter');
      return settle();
    };
    await settle(o => o.params?.slotGuideMode?.value === 'rims');
    assert.equal(await field('Centerline slot width').count(),0);
    for (const radius of [10,6]) {
      if (radius === 6) await button('Second rim').click();
      for (const x of [radius,-radius]) {
        await field('New guide X').fill(String(x));
        await field('New guide Y').fill('0');
        await button('Add point').click();
        await settle();
      }
      await button('Closed').click();
      await settle();
      for (const i of [1,2]) await number(`Arc degrees from point ${i}`,180);
    }
    await button('Reverse').click();
    const pair = await settle();
    assert.equal(pair.status,'generated',pair.reason);
    await page.getByText('Measured width 4.000 mm').waitFor();
    const broken = await number('X of guide point 1',5);
    assert.equal(broken.status,'refused');
    assert.match(broken.reason,/spacing|matching rims/i);
    const fixed = await number('X of guide point 1',6);
    assert.equal(fixed.status,'generated',fixed.reason);
    const paths = fixed.targets.slotGuides;
    assert.deepEqual(paths.map(g => g.length),[3,3]);
    assert.ok(paths[0][0][2]>0.99 && paths[1][0][2]<-0.99);
    assert.equal(await page.getByRole('img',{name:'Slot guide in operation XY'}).isVisible(),true);
    const applied = await applyPreview(page,url,preview);
    const saved = await documentOf(page,url,jobId);
    const operation = saved.engine.operations[0];
    assert.deepEqual(operation.targets.slotGuides,paths);
    assert.equal(saved.ops[operation.id].params.slotGuideMode,'rims');
    if (process.env.CHIPWISE_SLOT_FILE) await writeFile(process.env.CHIPWISE_SLOT_FILE,await (await expectOk(await page.request.get(`${job}/file`))).body());
    await page.reload();
    await open();
    assert.equal(await field('Slot geometry').inputValue(),'rims');
    assert.equal(await button('Closed').getAttribute('aria-pressed'),'true');
    assert.equal(await field('Arc degrees from point 1').inputValue(),'180');
    await page.getByText('Measured width 4.000 mm').waitFor();
    await waitForFullPlayback(await jobWhen(page,url,jobId,current => current.rev === applied.rev));
    await page.locator('.es-state').filter({hasText:'Previous path'}).waitFor({state:'hidden'});
    if (process.env.CHIPWISE_SLOT_CAPTURE) {
      await page.getByRole('img',{name:'Slot guide in operation XY'}).scrollIntoViewIfNeeded();
      await page.screenshot({path:process.env.CHIPWISE_SLOT_CAPTURE});
    }
    // Change the interpretation explicitly. A width pin from this edit
    // must not turn a pair into two independent centerline cuts.
    await field('Slot geometry').selectOption('centerline');
    preview = await previewStarted(page);
    jobsSeen.add(preview.jobId);
    revision = 0;
    await settle(o => o.params?.slotGuideMode?.value === 'centerline');
    await button('Second rim').click();
    await button('Remove XY guide').click();
    await settle(o => o.targets?.slotGuides?.length === 1);
    const one = await number('Centerline slot width',4);
    assert.equal(one.status,'generated',JSON.stringify(one.refusal));
    await field('Slot geometry').selectOption('rims');
    await settle(o => o.params?.slotGuideMode?.value === 'rims');
    assert.equal(await field('Centerline slot width').count(),0);
    await button('Clear centerline slot width').click();
    await settle(o => o.params?.slotWidth?.source !== 'override');
    await Promise.all(responses);
    // Pair canceled reads with an installed result. A partial prefix is
    // replaced by the full result of its own revision. A canceled full
    // download may only be abandoned in favor of a newer full revision.
    const newerFull = ({jobId,rev}) => [...fullOnScreen.values()]
      .some(full => full.jobId === jobId && full.rev > rev);
    for (const conflict of playbackConflicts) {
      const {jobId,key,request,partial} = conflict;
      assert.ok(jobsSeen.has(jobId),request);
      assert.ok(partial ? fullOnScreen.has(key) : newerFull(conflict),request);
    }
    for (const interrupted of interruptedFull) {
      const {jobId,key,request} = interrupted;
      assert.ok(jobsSeen.has(jobId) && !fullOnScreen.has(key) && newerFull(interrupted),request);
    }
    const replaced = playbackConflicts.filter(conflict => conflict.partial).length;
    if (replaced) console.log('Confirmed full playback after superseded partial requests:',replaced);
    assert.deepEqual(errors,[]);
  } catch (error) {
    console.error(errors,(await page.locator('body').innerText()).slice(-2200));
    throw error;
  } finally {
    await browser.close();
  }
});
