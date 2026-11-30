import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';

const screens = fileURLToPath(new URL('./screens/',import.meta.url));
const sessionKey = 'chipwise.cam.open-job.v1';
const button = (page,name) => page.getByRole('button',{name,exact:true});
const closeTo = (a,b,delta = 1e-7) => Math.abs(a-b) < delta;
const distance = (a,b) => Math.hypot(...a.map((value,i) => value-b[i]));
const percentile = (values,p) => [...values].sort((a,b) => a-b)[Math.ceil(p*values.length)-1];
const volumeAt = (page,resolution) => page.waitForFunction((r) => window.playbackWorkbench.viewport.volumeResolution === r,resolution);

async function load(page,url,name) {
  const api = (path) => new URL('/api/jobs'+path,url).href;
  const created = await page.request.post(api(''),{data:{sample:'bracket',simFixture:name}});
  assert.equal(created.status(),202);
  const {jobId} = await created.json();
  let manifestResponse;
  await page.route('**/app.js',async (route) => {
    const response = await route.fetch();
    await route.fulfill({response,body:(await response.text())+'\nwindow.playbackWorkbench = {s,viewport};\n'});
  });
  await page.addInitScript(({sessionKey,jobId}) => {
    sessionStorage.setItem(sessionKey,JSON.stringify({jobId,step:'sim'}));
  },{sessionKey,jobId});
  const isSim = (res) => new URL(res.url()).pathname === `/api/jobs/${jobId}/sim` && res.ok();
  // The SSE-driven stage can enter automatically after restoring the job session.
  const observeManifest = (res) => { if (isSim(res)) manifestResponse = res; };
  page.on('response',observeManifest);
  await page.goto(url);
  await page.locator('#step-sim').click();
  await page.locator('#readiness[data-state=blocked]').waitFor();
  await page.locator('#program-position:enabled').waitFor();
  await volumeAt(page,384);
  page.off('response',observeManifest);
  assert.ok(manifestResponse,'The fixture stage must load its simulation manifest');
  return manifestResponse.json();
}

async function seek(page,time) {
  await page.locator('#program-position').evaluate((slider,target) => {
    slider.value = target;
    slider.dispatchEvent(new Event('input',{bubbles:true}));
  },time);
  await page.waitForFunction((target) => {
    const {s,viewport} = window.playbackWorkbench;
    return Math.abs(s.playhead.time-target) < 1e-8 && Math.abs(viewport.displayedHead?.time-target) < 1e-8 &&
      Math.abs(viewport.volumeMesh?.material.uniforms.playhead.value-target) < 1e-8;
  },time);
}

const tip = (page) => page.evaluate(() => window.playbackWorkbench.viewport.layers.Tool.position.toArray());
const partFrame = (page) => page.evaluate(() => window.playbackWorkbench.viewport.partFrame.matrix.toArray());

function maxTipSpeed({segments,joints}) {
  const columns = ['x','y','z'].map((axis) => joints.indexOf(axis));
  let maximum = 0;
  for (let i = 0; i < segments.count; i++) {
    const from = columns.map((column) => segments.from[joints.length*i+column]);
    const to = columns.map((column) => segments.to[joints.length*i+column]);
    let length = distance(from,to);
    const arc = segments.arc.index.indexOf(i);
    if (arc >= 0) {
      const center = segments.arc.center.slice(3*arc,3*arc+3), normal = segments.arc.normal.slice(3*arc,3*arc+3);
      const offset = from.map((value,j) => value-center[j]);
      const axisOffset = offset.reduce((sum,value,j) => sum+value*normal[j],0);
      const radius = Math.hypot(...offset.map((value,j) => value-axisOffset*normal[j]));
      const rise = to.reduce((sum,value,j) => sum+(value-from[j])*normal[j],0);
      length = Math.hypot(radius*segments.arc.sweep[arc],rise);
    }
    maximum = Math.max(maximum,length/(segments.t1[i]-segments.t0[i]));
  }
  return maximum;
}

async function pauseForFineVolume(page) {
  const fineVolume = (url) => url.pathname.endsWith('/sim/volume') && url.searchParams.get('resolution') === '384';
  let release;
  const held = new Promise((resolve) => { release = resolve; });
  const hold = async (route) => { await held; await route.continue(); };
  await page.route(fineVolume,hold);
  try {
    const requested = page.waitForRequest((request) => fineVolume(new URL(request.url())));
    const samples = await page.evaluate(() => {
      window.measurePlayback = false;
      document.querySelector('#play').click();
      return window.playbackMeasurements;
    });
    await requested;
    assert.equal(await page.evaluate(() => window.playbackWorkbench.viewport.volumeResolution),192);
    const status = page.locator('#simulation-status:visible');
    await status.waitFor();
    assert.match(await status.textContent(),/Simulating/);
    release();
    await volumeAt(page,384);
    return samples;
  } finally {
    release();
    await page.unroute(fineVolume,hold);
  }
}

async function checkPlayback(page,manifest,name) {
  const rate = 25, start = name === 'pocket' ? 16 : 36;
  await seek(page,start);
  await page.locator('#speed').selectOption(String(rate));
  const driver = await page.evaluate(() => {
    const {s,viewport} = window.playbackWorkbench;
    const gl = viewport.renderer.getContext();
    const debug = gl.getExtension('WEBGL_debug_renderer_info');
    const draw = viewport.draw.bind(viewport);
    const frame = viewport.onFrame;
    let stamp;
    window.playbackMeasurements = [];
    window.coarseDrawn = false;
    window.measurePlayback = false;
    viewport.onFrame = (now) => { stamp = now; return frame(now); };
    viewport.draw = () => {
      draw();
      const samples = window.playbackMeasurements;
      if (s.playing && viewport.volumeResolution === 192) window.coarseDrawn = true;
      if (window.measurePlayback && s.playing) {
        samples.push({stamp,time:s.playhead.time,tip:viewport.layers.Tool.position.toArray(),resolution:viewport.volumeResolution});
      }
    };
    return gl.getParameter(debug?.UNMASKED_RENDERER_WEBGL ?? gl.RENDERER);
  });
  const coarse = page.waitForRequest((request) => {
    const path = new URL(request.url());
    return path.pathname.endsWith('/sim') && path.searchParams.get('resolution') === '192';
  });
  await button(page,'Play').click();
  await coarse;
  await page.waitForFunction(() => window.coarseDrawn);
  await page.evaluate(() => { window.measurePlayback = true; });
  await page.waitForFunction(() => {
    const samples = window.playbackMeasurements;
    return samples.at(-1)?.stamp-samples[0]?.stamp >= 3000;
  });
  const samples = await pauseForFineVolume(page);
  const end = samples.findIndex(({stamp}) => stamp-samples[0].stamp >= 3000);
  const recorded = samples.slice(0,end+1);
  assert.ok(recorded.length >= 61,'At least 61 drawn frames are needed in three seconds');
  assert.ok(recorded.every(({resolution}) => resolution === 192),'Playback must retain the coarse volume during measurement');
  assert.ok(new Set(recorded.map(({tip}) => tip.join(','))).size > 45,'The drawn tool must move during playback');
  const maxSpeed = maxTipSpeed(manifest)*rate;
  const intervals = [];
  let maxJump = 0, maxMotionRatio = 0;
  for (let i = 1; i < recorded.length; i++) {
    const a = recorded[i-1], b = recorded[i];
    const gap = b.stamp-a.stamp;
    const jump = distance(a.tip,b.tip);
    const budget = maxSpeed*gap/1000;
    intervals.push(gap);
    maxJump = Math.max(maxJump,jump);
    maxMotionRatio = Math.max(maxMotionRatio,jump/budget);
    assert.ok(jump <= budget*1.5+1e-7,`Tool jump ${jump} mm exceeds ${budget*1.5} mm over ${gap} ms`);
  }
  const first = recorded[0], last = recorded.at(-1);
  const stats = {fixture:name,driver,frames:recorded.length,durationMs:last.stamp-first.stamp,
    p50Ms:percentile(intervals,.5),p95Ms:percentile(intervals,.95),maxMs:Math.max(...intervals),
    maxJumpMm:maxJump,maxMotionRatio,observedRate:(last.time-first.time)*1000/(last.stamp-first.stamp)};
  console.log(JSON.stringify(stats));
  assert.ok(stats.maxMs <= 50,`Frame gap ${stats.maxMs} ms exceeded 50 ms (${name})`);
  assert.ok(closeTo(stats.observedRate,rate,.05),`Expected ${rate}× real elapsed time, measured ${stats.observedRate}×`);
  return stats;
}

async function checkScreens(page,manifest,name) {
  await mkdir(screens,{recursive:true});
  for (const view of ['machine','part']) {
    await button(page,view === 'machine' ? 'Machine view' : 'Part view').click();
    for (const [label,t] of [['start',0],['mid',manifest.total/2],['end',manifest.total]]) {
      await seek(page,t);
      await page.screenshot({path:resolve(screens,`${name}-${view}-${label}.png`)});
    }
  }
}

async function checkRotary(page,manifest) {
  const index = 1;
  const middle = (manifest.segments.t0[index]+manifest.segments.t1[index])/2;
  await seek(page,middle);
  await button(page,'Machine view').click();
  const machine = await partFrame(page);
  const machineTip = await tip(page);
  assert.ok(closeTo(machine[5],Math.SQRT1_2) && closeTo(machine[6],Math.SQRT1_2),'Part frame must rotate halfway through indexing A90');
  assert.ok(distance(machineTip,[-24,0,15]) < 1e-7);
  await button(page,'Part view').click();
  const part = await partFrame(page);
  const partTip = await tip(page);
  assert.ok(closeTo(part[5],1) && closeTo(part[6],0),'Part frame must stay fixed in part view');
  assert.ok(distance(partTip,[-24,15*Math.SQRT1_2,15*Math.SQRT1_2]) < 1e-7);
  await button(page,'Machine view').click();
}

async function checkTransport(page,manifest) {
  const slider = page.locator('#program-position');
  const current = () => slider.evaluate((node) => node.valueAsNumber);
  const keyboard = page.locator('#view');
  assert.equal(await page.locator('.op-bands > span').count(),manifest.ops.length);
  assert.equal(await page.locator('.sim-marker').count(),manifest.problems.length);
  await seek(page,0);
  await keyboard.press('ArrowRight');
  assert.ok(closeTo(await current(),manifest.segments.t1[0]));
  await keyboard.press('ArrowLeft');
  assert.equal(await current(),0);
  await keyboard.press('Shift+ArrowRight');
  assert.ok(closeTo(await current(),manifest.ops[1].t0));
  await keyboard.press('Shift+ArrowLeft');
  assert.equal(await current(),0);
  await keyboard.press('Space');
  await button(page,'Pause').waitFor();
  await keyboard.press('Space');
  await button(page,'Play').waitFor();
  await seek(page,0);

  const [first,last] = manifest.problems;
  await button(page,'Next problem').click();
  assert.ok(closeTo(await current(),first.t));
  await button(page,'Next problem').click();
  assert.ok(closeTo(await current(),last.t));
  await button(page,'Previous problem').click();
  assert.ok(closeTo(await current(),first.t));
  const marker = page.locator(`.sim-marker[data-value="${last.id}"]`);
  await marker.click();
  assert.equal(await marker.getAttribute('aria-pressed'),'true');
  assert.ok(closeTo(await current(),last.t));
  const selected = page.locator('#inspector .finding-location.sel');
  assert.match(await selected.textContent(),new RegExp(`Line ${last.line}\\b`));
  await selected.getByRole('button',{name:'Open in G-code',exact:true}).click();
  const line = page.locator(`#post-preview [data-line="${last.line}"]`);
  await line.waitFor();
  assert.match(await line.textContent(),new RegExp(`^\\s*${last.line}\\s*G[0-3]\\b`));
}

export async function checkSimulationFixtures(browser,url) {
  const timing = [];
  for (const name of ['pocket','rotary']) {
    const context = await browser.newContext({viewport:{width:1360,height:900}});
    try {
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror',(error) => errors.push(error.message));
      page.on('console',(message) => {
        if (message.type() === 'error' && /WebGL|shader/i.test(message.text())) errors.push(message.text());
      });
      const manifest = await load(page,url,name);
      if (name === 'rotary') await checkRotary(page,manifest);
      timing.push(await checkPlayback(page,manifest,name));
      await checkScreens(page,manifest,name);
      await checkTransport(page,manifest);
      assert.deepEqual(errors,[]);
    } finally {
      await context.close();
    }
  }
  return timing;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  await withWorkbench(async ({browser,url,native}) => {
    if (native) throw new Error('Fixture timing runs against the stub. Unset CHIPWISE_WEB_URL.');
    await checkSimulationFixtures(browser,url);
  });
}
