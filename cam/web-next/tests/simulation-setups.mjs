import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';
import { makeSimFixture } from './fixtures/make-sim-fixture.mjs';

const topOps = ['op-1','op-2'];
const bottomOps = ['op-3','op-4'];

async function checkFrame(page, {bottom = false, paths = true} = {}) {
  const offset = bottom ? 120 : 0;
  const ops = bottom ? bottomOps : topOps;
  await page.waitForFunction(({offset,ops,paths}) => {
    const {s,viewport} = window.setupWorkbench;
    if (s.step !== (paths ? 'paths' : 'setup')) return false;
    for (const layer of ['Part','Stock','Fixtures']) {
      let min = Infinity, max = -Infinity;
      viewport.layers[layer].traverse((object) => {
        if (!object.isMesh) return;
        object.geometry.computeBoundingBox();
        min = Math.min(min,object.geometry.boundingBox.min.x);
        max = Math.max(max,object.geometry.boundingBox.max.x);
      });
      if (Math.abs((min+max)/2-offset) > 1e-4 || !Number.isFinite(min)) return false;
    }
    const feature = s.features.find(({id}) => id === 'F1');
    if (feature?.z !== (offset ? 2 : -2) || feature.center[0] !== offset-32) return false;
    if (s.paths.map(({id}) => id).join() !== ops.join()) return false;
    if (viewport.pathMaterials.map(({userData}) => userData.op).filter((id,i,ids) => ids.indexOf(id) === i).join() !== ops.join()) return false;
    // There is an X range of 60 mm in the translated starts and endpoints.
    if (!s.paths.every(({moves}) => moves.length && moves.every(({from,xyz}) =>
      Math.abs(from[0]-offset) <= 30 && Math.abs(xyz[0]-offset) <= 30))) return false;
    return !paths || (s.timeline?.ops.map(({id}) => id).join() === ops.join() &&
      viewport.volumeMesh?.material.uniforms.boundsMin.value.x === offset-36);
  },{offset,ops,paths});
}

function checkWitness(page, x) {
  return page.waitForFunction((x) => {
    const {finding} = window.setupWorkbench.viewport;
    return finding.visible && finding.position.x === x;
  },x);
}

function rememberScene(page,key) {
  return page.evaluate((key) => {
    const {s,viewport} = window.setupWorkbench;
    (window.setupWorkbench.scenes ||= {})[key] = {timeline:s.timeline, coarse:viewport.volumeCache.get(viewport.simulationKey).get(192)};
  },key);
}

async function checkSceneReuse(page,key) {
  assert.ok(await page.evaluate((key) => {
    const {s,viewport,scenes} = window.setupWorkbench;
    return s.timeline === scenes[key].timeline && scenes[key].coarse &&
      viewport.volumeCache.get(viewport.simulationKey).get(192) === scenes[key].coarse &&
      [...viewport.volumeCache].every(([id,volumes]) => id === viewport.simulationKey || !volumes.has(384));
  },key),`The ${key} setup reuses its timeline and coarse volume. Only the selected setup keeps fine stock.`);
}

export async function checkSimulationSetups(context,url) {
  const page = await context.newPage();
  try {
    await page.setViewportSize({width:1160,height:800});
    const created = await page.request.post(new URL('/api/jobs',url).href,{
      data:{sample:'bracket',simFixture:'two-setup'},
    });
    assert.equal(created.status(),202);
    const {jobId} = await created.json();
    await page.route('**/app.js',async (route) => {
      const response = await route.fetch();
      await route.fulfill({response,body:(await response.text())+'\nwindow.setupWorkbench = {s,viewport,model};\n'});
    });
    await page.addInitScript((id) => {
      sessionStorage.setItem('chipwise.cam.open-job.v1',JSON.stringify({jobId:id,step:'sim'}));
    },jobId);
    const requests = [];
    page.on('request',(request) => {
      const uri = new URL(request.url());
      if (uri.pathname.startsWith(`/api/jobs/${jobId}/`)) requests.push(uri);
    });
    const pocket = makeSimFixture('pocket').manifest;
    const line = pocket.problems[1].line;
    let boxFallback = false;
    await page.route(`**/api/jobs/${jobId}/verify`,async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const response = await route.fetch();
      const report = await response.json();
      report.problems.push({id:15,kind:'fixture',severity:'note',setup:'setup-2',op:'op-4',line,title:'Second witness on the same line'},
        {id:16,kind:'fixture',severity:'note',setup:'setup-2',line,title:'Setup witness',t:pocket.problems[1].t-1});
      if (boxFallback) report.problems.push({id:14,kind:'limit',severity:'note',setup:'setup-2',code:'replay.stock_from_blank',
        text:'This setup starts from its stock box because previous setup stock transfer is unavailable.'});
      await route.fulfill({response,json:report});
    });
    await page.goto(url);
    await page.locator('#step-paths[aria-current="step"]').waitFor();
    const top = page.locator('#tree-setup-setup-1');
    const bottom = page.locator('#tree-setup-setup-2');
    const panel = page.locator('#inspector');
    await top.click();
    await checkFrame(page);
    await rememberScene(page,'top');
    await panel.getByText('Stock box',{exact:true}).waitFor();
    await bottom.click();
    await checkFrame(page,{bottom:true});
    await rememberScene(page,'bottom');
    const resources = new Set(requests.filter(({searchParams}) => searchParams.get('setup') === 'setup-2')
      .map(({pathname,searchParams}) => [pathname.split('/').at(-1),searchParams.get('what')].filter(Boolean).join('/')));
    for (const key of ['mesh/part','mesh/stock','mesh/fixtures','features','toolpaths']) assert.ok(resources.has(key),key);
    await panel.getByText('Result of Setup 1',{exact:true}).waitFor();
    await panel.getByText('Bottom clamp note',{exact:true}).waitFor();
    assert.equal(await panel.getByText('Top pocket gouge',{exact:true}).count(),0);
    await page.getByRole('button',{name:'Setup actions',exact:true}).waitFor();
    const visible = () => page.evaluate(() => [...new Set(window.setupWorkbench.viewport.pathMaterials
      .filter((line) => line.visible).map((line) => line.userData.op))]);
    assert.deepEqual(await visible(),bottomOps);
    await bottom.press('ArrowDown');
    assert.equal(await page.locator('#tree-op-3').getAttribute('aria-selected'),'true');
    assert.deepEqual(await visible(),['op-3']);
    await page.locator('#tree-op-3').press('ArrowUp');
    assert.equal(await bottom.getAttribute('aria-selected'),'true');
    assert.deepEqual(await visible(),bottomOps);

    await panel.locator('button[data-action="problem"][data-value="12"]').click();
    await page.waitForFunction((t) => window.setupWorkbench.s.playhead.time === t,pocket.problems[1].t);
    await checkWitness(page,pocket.problems[1].xyz[0]+120);
    assert.equal(await page.locator('#tree-op-4').getAttribute('aria-selected'),'true');
    assert.deepEqual(await page.locator('.sim-marker').evaluateAll((nodes) => nodes.map((node) => node.dataset.value)),['12']);
    const relativeTime = Number(await page.locator('#program-position').inputValue());
    assert.ok(Math.abs(relativeTime-(pocket.problems[1].t-pocket.ops[1].t0)) < 1e-7);

    // Two witnesses on the same NC line retain their identity on the return trip.
    await panel.locator('[data-action="problem-code"][data-value="15"]').click();
    const preview = page.locator('#post-preview');
    const returnToPaths = preview.locator('[data-action="post-path"][data-value="op-4"]');
    await returnToPaths.click();
    await page.waitForFunction((t) => window.setupWorkbench.s.problem === 15 && window.setupWorkbench.s.playhead.time === t,pocket.ops[1].t0);

    // A setup-only witness must choose its setup's file even when Post last showed the other file.
    await page.locator('#step-post').click();
    await preview.locator('summary').first().click();
    await page.locator('#preview-file').selectOption('0');
    await page.locator('#step-paths').click();
    await bottom.click();
    await panel.locator('[data-action="problem"][data-value="16"]').click();
    await panel.locator('[data-action="problem-code"][data-value="16"]').click();
    assert.equal(await page.locator('#preview-file').inputValue(),'1');
    await returnToPaths.click();
    await page.waitForFunction((t) => {
      const {s} = window.setupWorkbench;
      return s.simSetup === 'setup-2' && !s.op && s.problem === 16 && s.playhead.time === t;
    },pocket.problems[1].t-1);

    await page.locator('#tree-op-2').click();
    await checkFrame(page);
    await checkSceneReuse(page,'top');
    await page.waitForFunction((t) => window.setupWorkbench.s.playhead.time === t,pocket.ops[1].t0);
    // Job-wide readiness navigates to an untimed finding in the other setup.
    await page.getByRole('button',{name:'Readiness details'}).click();
    const readiness = page.getByRole('dialog',{name:'Readiness details'});
    await readiness.getByRole('button',{name:'Show Bottom clamp note',exact:true}).click();
    await checkFrame(page,{bottom:true});
    await checkSceneReuse(page,'bottom');
    await checkWitness(page,123);
    assert.equal(await page.locator('#tree-op-3').getAttribute('aria-selected'),'true');

    // Hold a setup load across a fast second switch and check its cancellation.
    let hold;
    const requested = new Promise((resolve) => { hold = resolve; });
    await page.route(/\/features\?.*setup=setup-1(?:&|$)/,hold,{times:1});
    await top.click();
    const pendingFeature = await requested;
    await page.evaluate(() => { window.oldDisplay = window.setupWorkbench.model.displayController.signal; });
    boxFallback = true;
    await bottom.click();
    assert.ok(await page.evaluate(() => window.oldDisplay.aborted));
    await pendingFeature.continue();
    await checkFrame(page,{bottom:true});
    await panel.getByText('Stock box',{exact:true}).waitFor();
    await panel.getByRole('button',{name:'Edit in Job setup'}).click();
    await checkFrame(page,{paths:false});
    await page.locator('#step-paths').click();
    await bottom.click();
    await panel.locator('[data-action="problem"][data-value="13"]').click();
    await page.waitForFunction(() => window.setupWorkbench.viewport.volumeResolution === 384);
    const stockRequests = [];
    page.on('request',(request) => {
      if (/\/sim(?:\/volume)?$/.test(new URL(request.url()).pathname)) stockRequests.push(request.url());
    });
    await page.locator('.finding-location.sel [data-action="accept"]').click();
    await page.getByRole('button',{name:'Accept note #13',exact:true}).click();
    await page.waitForFunction(() => {
      const {s,viewport} = window.setupWorkbench;
      return s.job.rev === 2 && s.job.planRevision === 1 && s.verified &&
        s.verification.problems.some((p) => p.id === 13 && p.accepted) && viewport.volumeResolution === 384;
    });
    assert.deepEqual(stockRequests,[],'Accepting a note should reuse both stock resolutions and the motion');
    console.log('Chipwise CAM two-setup simulation passed');
  } finally {
    await page.close();
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  await withWorkbench(async ({browser,url,native}) => {
    if (native) throw new Error('The two-setup fixture requires the stub. Unset CHIPWISE_WEB_URL.');
    await checkSimulationSetups(await browser.newContext(),url);
  });
}
