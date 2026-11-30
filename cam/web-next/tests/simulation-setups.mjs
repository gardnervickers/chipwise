import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';
import { makeSimFixture } from './fixtures/make-sim-fixture.mjs';

const topOps = ['op-1','op-2'];
const bottomOps = ['op-3','op-4'];

async function checkFrame(page, {bottom = false, sim = true} = {}) {
  const offset = bottom ? 120 : 0;
  const ops = sim ? (bottom ? bottomOps : topOps) : [...topOps,...bottomOps];
  await page.waitForFunction(({offset,ops,sim}) => {
    const {s,viewport} = window.setupWorkbench;
    if ((s.step === 'sim') !== sim) return false;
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
    return !sim || (s.timeline?.ops.map(({id}) => id).join() === ops.join() &&
      viewport.volumeMesh?.material.uniforms.boundsMin.value.x === offset-36);
  },{offset,ops,sim});
}

async function revealProblem(page, title) {
  const finding = page.locator('.finding-location').filter({hasText:title});
  const family = page.locator('.finding-family').filter({has:finding}).locator('details').first();
  if (await family.getAttribute('open') == null) await family.locator('summary').first().click();
  await finding.locator('button[data-action="problem"]').click();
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
    (window.setupWorkbench.scenes ||= {})[key] = {timeline:s.timeline, volume:viewport.volumeMesh};
  },key);
}

async function checkSceneReuse(page,key) {
  assert.ok(await page.evaluate((key) => {
    const {s,viewport,scenes} = window.setupWorkbench;
    return s.timeline === scenes[key].timeline && viewport.volumeMesh === scenes[key].volume;
  },key),`The ${key} setup reuses its timeline and uploaded volume.`);
}

export async function checkSimulationSetups(browser,url) {
  const context = await browser.newContext({viewport:{width:1160,height:800}});
  try {
    const page = await context.newPage();
    const created = await page.request.post(new URL('/api/jobs',url).href,{
      data:{sample:'bracket',simFixture:'two-setup'},
    });
    assert.equal(created.status(),202);
    const {jobId} = await created.json();
    await page.route('**/app.js',async (route) => {
      const response = await route.fetch();
      await route.fulfill({response,body:(await response.text())+'\nwindow.setupWorkbench = {s,viewport};\n'});
    });
    await page.addInitScript((id) => {
      sessionStorage.setItem('chipwise.cam.open-job.v1',JSON.stringify({jobId:id,step:'sim'}));
    },jobId);
    const requests = [];
    page.on('request',(request) => {
      const uri = new URL(request.url());
      if (uri.pathname.startsWith(`/api/jobs/${jobId}/`)) requests.push(uri);
    });
    await page.goto(url);
    const selector = page.locator('#simulation-setup');
    await selector.waitFor();
    assert.deepEqual((await selector.locator('option').allTextContents()).map((label) => label.trim()),['Top (vise)','Bottom (vise)']);
    assert.equal(await selector.inputValue(),'setup-1');
    await checkFrame(page);
    await rememberScene(page,'top');

    await selector.selectOption('setup-2');
    await checkFrame(page,{bottom:true});
    await rememberScene(page,'bottom');
    const layers = page.locator('#view-layers');
    await layers.locator('summary').click();
    await layers.getByRole('button',{name:'Stock box',exact:true}).click();
    await page.waitForFunction(() => window.setupWorkbench.viewport.layers.Stock.visible);
    await layers.getByRole('button',{name:'Toolpaths',exact:true}).click();
    await page.waitForFunction(() => window.setupWorkbench.viewport.layers.Toolpaths.visible);
    const resources = new Set(requests.filter(({searchParams}) => searchParams.get('setup') === 'setup-2')
      .map(({pathname,searchParams}) => [pathname.split('/').at(-1),searchParams.get('what')].filter(Boolean).join('/')));
    for (const key of ['mesh/part','mesh/stock','mesh/fixtures','features','toolpaths']) assert.ok(resources.has(key),key);

    const playback = page.locator('#playback-details');
    await playback.locator('summary').click();
    await playback.locator('[data-action="lane"][data-value="op-2"]').click();
    assert.equal(await selector.inputValue(),'setup-1');
    await checkFrame(page);
    await checkSceneReuse(page,'top');
    const pocket = makeSimFixture('pocket').manifest;
    await page.waitForFunction((t) => window.setupWorkbench.s.playhead.time === t,pocket.ops[1].t0);

    await revealProblem(page,'Bottom pocket gouge');
    assert.equal(await selector.inputValue(),'setup-2');
    await checkFrame(page,{bottom:true});
    await checkSceneReuse(page,'bottom');
    await page.waitForFunction((t) => window.setupWorkbench.s.playhead.time === t,pocket.problems[1].t);
    await checkWitness(page,pocket.problems[1].xyz[0]+120);
    assert.equal(await page.locator('.sim-marker[aria-pressed="true"]').getAttribute('data-value'),'12');
    assert.deepEqual(await page.locator('.sim-marker').evaluateAll((nodes) => nodes.map((node) => node.dataset.value)),['11','12']);

    await selector.selectOption('setup-1');
    await revealProblem(page,'Bottom clamp note');
    assert.equal(await selector.inputValue(),'setup-2');
    await checkFrame(page,{bottom:true});
    await checkWitness(page,123);

    for (const step of ['setup','paths']) {
      await page.locator(`#step-${step}`).click();
      await selector.waitFor({state:'hidden'});
      await checkFrame(page,{sim:false});
      if (step === 'paths') break;
      await page.locator('#step-sim').click();
      await selector.selectOption('setup-2');
      await checkFrame(page,{bottom:true});
    }
    console.log('Chipwise CAM two-setup simulation passed');
  } finally {
    await context.close();
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  await withWorkbench(async ({browser,url,native}) => {
    if (native) throw new Error('The two-setup fixture requires the stub. Unset CHIPWISE_WEB_URL.');
    await checkSimulationSetups(browser,url);
  });
}
