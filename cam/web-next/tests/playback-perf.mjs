import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';
import { makeSimFixture } from './fixtures/make-sim-fixture.mjs';

const screens = fileURLToPath(new URL('./screens/',import.meta.url));
const sessionKey = 'chipwise.cam.open-job.v1';
const button = (page,name) => page.getByRole('button',{name,exact:true});
const closeTo = (a,b,delta = 1e-7) => Math.abs(a-b) < delta;
const distance = (a,b) => Math.hypot(...a.map((value,i) => value-b[i]));
const percentile = (values,p) => [...values].sort((a,b) => a-b)[Math.ceil(p*values.length)-1];
const volumeAt = (page,resolution) => page.waitForFunction((r) => window.playbackWorkbench.viewport.volumeResolution === r,resolution);
const softwareRenderer = (driver) => /swiftshader|llvmpipe|softpipe|lavapipe|software rasterizer/i.test(driver);

function rendererName(page) {
  return page.evaluate(() => {
    const gl = window.playbackWorkbench.viewport.renderer.getContext();
    const debug = gl.getExtension('WEBGL_debug_renderer_info');
    return gl.getParameter(debug?.UNMASKED_RENDERER_WEBGL ?? gl.RENDERER);
  });
}

async function load(page,url,name) {
  const api = (path) => new URL('/api/jobs'+path,url).href;
  const created = await page.request.post(api(''),{data:{sample:'bracket',simFixture:name}});
  assert.equal(created.status(),202);
  const {jobId} = await created.json();
  await page.route('**/app.js',async (route) => {
    const response = await route.fetch();
    await route.fulfill({response,body:(await response.text())+'\nwindow.playbackWorkbench = {s,viewport};\n'});
  });
  await page.addInitScript(({sessionKey,jobId}) => {
    sessionStorage.setItem(sessionKey,JSON.stringify({jobId,step:'sim'}));
  },{sessionKey,jobId});
  await page.goto(url);
  await page.locator('#step-sim').click();
  await page.locator('#readiness[data-state=blocked]').waitFor();
  await page.locator('#program-position:enabled').waitFor();
  await volumeAt(page,384);
  const {manifest} = makeSimFixture(name,{jobId,resolution:384});
  assert.equal(await page.evaluate(() => window.playbackWorkbench.s.timeline.count),manifest.segments.count);
  if (name === 'stress') {
    assert.ok(manifest.segments.count >= 200_000);
    assert.ok(manifest.segments.arc.index.length > 0);
    assert.equal(Math.max(...manifest.volume.dims),384);
    assert.ok(Math.min(...manifest.volume.dims) >= 350);
  }
  return manifest;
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
  const arcSlots = new Map(segments.arc.index.map((index,slot) => [index,slot]));
  for (let i = 0; i < segments.count; i++) {
    const from = columns.map((column) => segments.from[joints.length*i+column]);
    const to = columns.map((column) => segments.to[joints.length*i+column]);
    let length = distance(from,to);
    const arc = arcSlots.get(i);
    if (arc != null) {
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

async function checkPlayback(page,manifest,name,rate,driver,cold = true) {
  const start = name === 'pocket' ? 16 : name === 'rotary' ? 36 : 20;
  await seek(page,start);
  await page.locator('#speed').selectOption(String(rate));
  await page.evaluate(() => {
    const {s,viewport} = window.playbackWorkbench;
    const draw = viewport.draw.bind(viewport);
    const frame = viewport.onFrame;
    let stamp, pulse;
    const trace = {raf:[],draws:[],clicks:[]};
    viewport.onFrame = (now) => { stamp = now; return frame(now); };
    viewport.draw = () => {
      draw();
      if (trace.phase) trace.draws.push({
        stamp,finished:performance.now(),phase:trace.phase,time:s.playhead.time,playing:s.playing,
        tip:viewport.layers.Tool.position.toArray(),resolution:viewport.volumeResolution,
      });
    };
    function heartbeat() {
      trace.raf.push(performance.now());
      pulse = requestAnimationFrame(heartbeat);
    }
    window.playbackTrace = trace;
    window.playbackClick = (phase) => {
      trace.phase = phase;
      const now = performance.now();
      if (!pulse) {
        trace.raf.push(now);
        pulse = requestAnimationFrame(heartbeat);
      }
      trace.clicks.push({phase,now});
      document.querySelector('#play').click();
    };
    window.finishPlaybackTrace = () => {
      cancelAnimationFrame(pulse);
      viewport.onFrame = frame;
      viewport.draw = draw;
      return trace;
    };
  });

  const requests = [];
  const observeRequest = (request) => {
    const url = new URL(request.url());
    if (/\/sim(?:\/volume)?$/.test(url.pathname)) requests.push(url);
  };
  const context = page.context();
  context.on('request',observeRequest);
  const click = (phase) => page.evaluate((value) => window.playbackClick(value),phase);
  const waitForDraw = async (phase,resolution) => {
    const result = await page.waitForFunction(({phase,resolution}) => {
      const {s} = window.playbackWorkbench;
      const last = window.playbackTrace.draws.at(-1);
      if (last?.phase === phase && last.resolution === resolution) return {ready:true};
      if (s.simError || s.simFallback || (last && phase !== 'pause' && s.playhead.time >= s.timeline.total)) {
        return {error:s.simError?.message || s.simFallback || 'Playback reached the end before the volume swap'};
      }
    },{phase,resolution});
    const outcome = await result.jsonValue();
    assert.equal(outcome.ready,true,outcome.error);
  };
  let trace, firstRequests;
  try {
    await click('first-play');
    await waitForDraw('first-play',192);
    firstRequests = requests.length;
    assert.equal(requests.filter(({pathname,searchParams}) => pathname.endsWith('/volume') &&
      searchParams.get('resolution') === '192').length,cold ? 1 : 0,'Playback should only fetch coarse stock when cold');

    await click('pause');
    await waitForDraw('pause',384);
    await click('resume');
    await waitForDraw('resume',192);
    await page.waitForFunction(() => {
      const draws = window.playbackTrace.draws;
      const first = draws.find(({phase,playing}) => phase === 'resume' && playing);
      return first && draws.at(-1).playing && draws.at(-1).stamp-first.stamp >= 3000;
    });
    assert.equal(requests.length,firstRequests,'Cached Pause and Play should reuse both GPU volumes');
  } finally {
    context.off('request',observeRequest);
    trace = await page.evaluate(() => window.finishPlaybackTrace());
    const play = button(page,'Pause');
    if (await play.isVisible()) {
      await play.click();
      await volumeAt(page,384);
    }
  }

  const {draws,clicks,raf} = trace;
  const firstDraw = (phase,resolution) => draws.find((entry) => entry.phase === phase && entry.resolution === resolution);
  const phaseLatency = (phase,resolution) => firstDraw(phase,resolution).finished - clicks.find((entry) => entry.phase === phase).now;
  for (const [phase,resolution] of [['pause',384],['resume',192]]) {
    assert.equal(draws.find((entry) => entry.phase === phase)?.resolution,resolution,`Cached ${resolution} stock should appear on the first draw after ${phase}`);
  }
  const beforeCoarse = draws.slice(0,draws.indexOf(firstDraw('first-play',192)));
  if (cold) {
    assert.ok(beforeCoarse.length > 0 && beforeCoarse.every(({resolution}) => resolution === 384),
      'Fine stock should stay displayed until the first coarse upload finishes');
  } else assert.equal(beforeCoarse.length,0,'Cached coarse stock should appear on the first playback frame');

  const firstResume = draws.findIndex(({phase,playing}) => phase === 'resume' && playing);
  const resumed = draws.slice(firstResume);
  const first = resumed[0], last = resumed.find(({stamp}) => stamp-first.stamp >= 3000);
  const steady = resumed.slice(0,resumed.indexOf(last)+1);
  assert.ok(steady.every(({resolution}) => resolution === 192),'Coarse stock must stay visible during steady playback');
  const software = softwareRenderer(driver);
  const gapLimitMs = software ? 250 : 50;
  assert.ok(new Set(steady.map(({tip}) => tip.join(','))).size > (software ? 10 : 45),'The drawn tool must move during playback');
  const maxSpeed = maxTipSpeed(manifest)*rate;
  const intervals = raf.slice(1).map((stamp,i) => stamp-raf[i]);
  const drawIntervals = [];
  let maxJump = 0, maxMotionRatio = 0;
  for (let i = 1; i < draws.length; i++) {
    const a = draws[i-1], b = draws[i];
    const gap = b.stamp-a.stamp;
    if (a.playing && b.playing && a.phase === b.phase) drawIntervals.push(gap);
    const jump = distance(a.tip,b.tip);
    const budget = maxSpeed*gap/1000;
    maxJump = Math.max(maxJump,jump);
    if (budget > 0) maxMotionRatio = Math.max(maxMotionRatio,jump/budget);
    assert.ok(jump <= budget*1.5+1e-7,`Tool jump ${jump} mm exceeds ${budget*1.5} mm over ${gap} ms`);
  }
  const stats = {fixture:name,rate,driver,rendererClass:software ? 'software' : 'hardware',gapLimitMs,cold,
    frames:steady.length,durationMs:last.stamp-first.stamp,
    p50Ms:percentile(intervals,.5),p95Ms:percentile(intervals,.95),maxMs:Math.max(...intervals,...drawIntervals),
    firstCoarseMs:phaseLatency('first-play',192),cachedFineMs:phaseLatency('pause',384),
    cachedCoarseMs:phaseLatency('resume',192),
    maxJumpMm:maxJump,maxMotionRatio,observedRate:(last.time-first.time)*1000/(last.stamp-first.stamp)};
  if (software) console.log(`Software renderer detected. Using a ${gapLimitMs} ms frame-gap limit and the same tool-jump bound.`);
  console.log(JSON.stringify(stats));
  assert.ok(stats.maxMs <= gapLimitMs,`Frame gap ${stats.maxMs} ms exceeded ${gapLimitMs} ms (${name}, ${rate}×)`);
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

export async function checkSimulationFixtures(browser,url,names = ['pocket','rotary','stress']) {
  const timing = [];
  const runs = names.map((name) => ({name,rate:25}));
  for (const {name,rate} of runs) {
    const context = await browser.newContext({viewport:{width:1360,height:900}});
    try {
      const page = await context.newPage();
      if (name === 'stress') page.setDefaultTimeout(90_000);
      const errors = [];
      page.on('pageerror',(error) => errors.push(error.message));
      page.on('console',(message) => {
        if (message.type() === 'error' && /WebGL|shader/i.test(message.text())) errors.push(message.text());
      });
      const manifest = await load(page,url,name);
      const driver = await rendererName(page);
      if (name === 'rotary') await checkRotary(page,manifest);
      timing.push(await checkPlayback(page,manifest,name,rate,driver));
      if (name === 'stress' && rate === 25) {
        if (softwareRenderer(driver)) timing.push(await checkPlayback(page,manifest,name,500,driver,false));
        else runs.push({name,rate:500});
      } else if (name !== 'stress') {
        await checkScreens(page,manifest,name);
        await checkTransport(page,manifest);
      }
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
    await checkSimulationFixtures(browser,url,process.argv.length > 2 ? process.argv.slice(2) : undefined);
  });
}
