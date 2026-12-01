import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { viewportMenu, withWorkbench } from './browser.mjs';
import { checkCoincidentSurfaces } from './coincident-surfaces.mjs';
import { coincidentRegions, makeSimFixture, tcpFixtureNames } from './fixtures/make-sim-fixture.mjs';

const screens = fileURLToPath(new URL('./screens/',import.meta.url));
const sessionKey = 'chipwise.cam.open-job.v1';
const button = (page,name) => page.getByRole('button',{name,exact:true});
const closeTo = (a,b,delta = 1e-7) => Math.abs(a-b) < delta;
const distance = (a,b) => Math.hypot(...a.map((value,i) => value-b[i]));
const dot = (a,b) => a.reduce((sum,value,i) => sum+value*b[i],0);
const cross = (a,b) => [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
const normalize = (xyz) => {
  const norm = Math.hypot(...xyz);
  return xyz.map((value) => value/norm);
};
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
    sessionStorage.setItem(sessionKey,JSON.stringify({jobId,step:'paths'}));
  },{sessionKey,jobId});
  await page.goto(url);
  await page.locator('#tree-setup-setup-1').click();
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

function maxTipSpeed({segments,joints,kinematics,tools}) {
  const names = joints.map((name) => name.toLowerCase());
  const columns = ['x','y','z'].map((axis) => names.indexOf(axis));
  const rotary = kinematics.rotary.map((joint) => {
    const axis = joint.axis ?? ['x','y','z'].map((name) => Number(name === joint.parallelTo));
    return {...joint, axis:normalize(axis), column:names.indexOf(joint.name.toLowerCase())};
  });
  const table = rotary.filter(({moves}) => moves !== 'head');
  const head = rotary.filter(({moves}) => moves === 'head');
  let maximum = 0;
  const arcSlots = new Map(segments.arc.index.map((index,slot) => [index,slot]));
  for (let i = 0; i < segments.count; i++) {
    const start = i*joints.length;
    const from = columns.map((column) => segments.from[start+column]);
    const to = columns.map((column) => segments.to[start+column]);
    let travel = distance(from,to);
    // The linear or helical command is enclosed by a sphere. Rotary motion
    // adds angular speed times the farthest possible point from each axis.
    let center = from.map((value,j) => (value+to[j])/2);
    let extent = travel/2;
    const arc = arcSlots.get(i);
    if (arc != null) {
      const origin = segments.arc.center.slice(3*arc,3*arc+3);
      const normal = normalize(segments.arc.normal.slice(3*arc,3*arc+3));
      const offset = from.map((value,j) => value-origin[j]);
      const axisOffset = dot(offset,normal);
      const radius = Math.hypot(...offset.map((value,j) => value-axisOffset*normal[j]));
      const rise = dot(to.map((value,j) => value-from[j]),normal);
      travel = Math.hypot(radius*segments.arc.sweep[arc],rise);
      center = origin.map((value,j) => value+(axisOffset+rise/2)*normal[j]);
      extent = Math.hypot(radius,rise/2);
    }
    const tcp = segments.interp?.[i] === 1;
    const rotations = tcp ? table : head;
    if (tcp && table.length) {
      const matrix = kinematics.workFromPart;
      center = [0,4,8].map((row) => dot(matrix.slice(row,row+3),center)+matrix[row+3]);
    } else if (!tcp && head.length) {
      const tool = tools[segments.tool[i]];
      const gauge = tool?.gaugeLength ?? ((tool?.stickout ?? 0)+(tool?.holder ?? []).reduce((sum,{length}) => sum+length,0));
      center = [0,0,-gauge];
      extent = 0;
    }
    for (const {axis,center:pivot,column,sign} of rotations) {
      const a = segments.from[start+column]*sign*Math.PI/180;
      const b = segments.to[start+column]*sign*Math.PI/180;
      const span = Math.abs(b-a);
      const offset = center.map((value,j) => value-pivot[j]);
      const projection = dot(offset,axis);
      const radial = offset.map((value,j) => value-axis[j]*projection);
      const perpendicular = Math.hypot(...radial);
      travel += span*(perpendicular+extent);
      // The rotated sphere center sweeps a circle about the axis. Center the
      // next sphere at the midpoint angle and add the maximum chord length.
      const angle = (a+b)/2, cos = Math.cos(angle), sin = Math.sin(angle);
      const tangent = cross(axis,radial);
      center = pivot.map((value,j) => value+axis[j]*projection+radial[j]*cos+tangent[j]*sin);
      extent += 2*perpendicular*Math.sin(Math.min(Math.PI/2,span/4));
    }
    const duration = segments.t1[i]-segments.t0[i];
    if (duration > 0) maximum = Math.max(maximum,travel/duration);
    else assert.equal(travel,0,`Segment ${i+1} moves in zero time`);
  }
  return maximum;
}

async function checkPlayback(page,manifest,name,rate,driver) {
  const start = tcpFixtureNames.includes(name) ? 5 : name === 'pocket' ? 16 : name === 'rotary' ? 36 : 20;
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
    assert.equal(firstRequests,0,'Coarse stock should already be uploaded when playback starts');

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
  if (tcpFixtureNames.includes(name)) {
    const {segments} = manifest;
    const arc = segments.arc.index.find((index) => segments.interp[index] === 1);
    assert.ok(draws.some(({time}) => time > segments.t0[arc] && time < segments.t1[arc]),
      'Timed playback should traverse the TCP arc');
    if (name === 'head-table') {
      const boundary = segments.t0[segments.interp.indexOf(1)];
      assert.ok(draws[0].time < boundary && draws.at(-1).time > boundary,
        'Timed playback should cross the joint-to-TCP boundary');
    }
  }
  const firstDraw = (phase,resolution) => draws.find((entry) => entry.phase === phase && entry.resolution === resolution);
  const phaseLatency = (phase,resolution) => firstDraw(phase,resolution).finished - clicks.find((entry) => entry.phase === phase).now;
  for (const [phase,resolution] of [['pause',384],['resume',192]]) {
    assert.equal(draws.find((entry) => entry.phase === phase)?.resolution,resolution,`Cached ${resolution} stock should appear on the first draw after ${phase}`);
  }
  const beforeCoarse = draws.slice(0,draws.indexOf(firstDraw('first-play',192)));
  assert.equal(beforeCoarse.length,0,'Cached coarse stock should appear on the first playback frame');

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
  const stats = {fixture:name,rate,driver,rendererClass:software ? 'software' : 'hardware',gapLimitMs,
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

async function selectView(page,view) {
  const menu = await viewportMenu(page,'camera');
  await button(menu,view === 'machine' ? 'Machine view' : 'Part view').click();
  await menu.locator('summary').click();
}

async function checkScreens(page,manifest,name) {
  await mkdir(screens,{recursive:true});
  for (const view of ['machine','part']) {
    await selectView(page,view);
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
  await selectView(page,'machine');
  const machine = await partFrame(page);
  const machineTip = await tip(page);
  assert.ok(closeTo(machine[5],Math.SQRT1_2) && closeTo(machine[6],Math.SQRT1_2),'Part frame must rotate halfway through indexing A90');
  assert.ok(distance(machineTip,[-24,0,15]) < 1e-7);
  // Aim through the cylinder while the A table is at 45°. Authoring stores setup coordinates.
  const picked = await page.evaluate(async () => {
    const {Vector3} = await import('three');
    const {viewport} = window.playbackWorkbench;
    viewport.draw();
    const rect = viewport.renderer.domElement.getBoundingClientRect();
    const center = new Vector3().project(viewport.camera);
    const screen = [rect.left + (center.x+1)*rect.width/2,rect.top + (1-center.y)*rect.height/2];
    const world = viewport.ray(screen).intersectObject(viewport.layers.Part,true).find((hit) => hit.object.isMesh).point;
    const {xyz} = viewport.hitTest(screen);
    return {xyz,world:world.toArray(),transformed:new Vector3(...xyz).applyMatrix4(viewport.partFrame.matrix).toArray()};
  });
  assert.ok(distance(picked.xyz,picked.world) > 1);
  assert.ok(distance(picked.transformed,picked.world) < 1e-7,'A rotated pick round-trips to its visible surface');
  await selectView(page,'part');
  const part = await partFrame(page);
  const partTip = await tip(page);
  assert.ok(closeTo(part[5],1) && closeTo(part[6],0),'Part frame must stay fixed in part view');
  assert.ok(distance(partTip,[-24,15*Math.SQRT1_2,15*Math.SQRT1_2]) < 1e-7);
  await selectView(page,'machine');
}

async function checkTcpPlayback(page,manifest,name) {
  const {segments} = manifest;
  const arc = segments.arc.index.find((i) => segments.interp[i] === 1);
  assert.ok(arc >= 0,'TCP fixture must include an arc');
  const midpoint = (segments.t0[arc]+segments.t1[arc])/2;
  await page.locator('#view-display > summary').click();
  await button(page,'Toolpath trail').click();
  for (const view of ['machine','part']) {
    await selectView(page,view);
    await seek(page,midpoint);
    assert.match(await page.locator('#tool-position').textContent(),/X -?[\d.]+\s+Y -?[\d.]+\s+Z -?[\d.]+/);
    await checkScenePose(page,view);
    if (name === 'head-table') {
      // At this exact time the tool uses TCP, but the trail ends at the
      // previous joint-mode segment's endpoint.
      const firstTcp = segments.interp.indexOf(1);
      assert.ok(firstTcp > 0);
      await seek(page,segments.t1[firstTcp-1]-.001);
      await checkScenePose(page,view);
      await seek(page,segments.t0[firstTcp]);
      await checkScenePose(page,view);
    }
    await seek(page,midpoint);
    await page.locator('#view-camera > summary').click();
    await button(page,'Fit (F)').click();
    await page.waitForFunction(() => !window.playbackWorkbench.viewport.cameraDirty);
    const clipped = await page.evaluate(async () => {
      const {Vector3} = await import('/vendor/three.module.min.js');
      const {viewport} = window.playbackWorkbench;
      const {Tool} = viewport.layers;
      const tip = Tool.position.clone();
      const length = Tool.children[0].userData.length;
      const base = tip.clone().add(new Vector3(0,0,length).applyQuaternion(Tool.quaternion));
      return [tip,base].some((point) => {
        point.project(viewport.camera);
        return Math.abs(point.x) > 1 || Math.abs(point.y) > 1 || Math.abs(point.z) > 1;
      });
    });
    assert.equal(clipped,false,`Fit should include the ${view}-frame tool assembly`);
  }
  await selectView(page,'machine');
}

async function checkScenePose(page,view) {
  const scene = await page.evaluate(async (view) => {
    const {s,viewport} = window.playbackWorkbench;
    const {Vector3,Matrix4} = await import('/vendor/three.module.min.js');
    const {poseAt,jointsAt} = await import('/simulation.js');
    const {timeline,playhead} = s;
    const axes = jointsAt(timeline,playhead);
    const pose = poseAt(timeline,axes,view,playhead.index);
    const partPose = poseAt(timeline,axes,'part',playhead.index);
    const {Tool,Origin} = viewport.layers;
    const trail = viewport.trail.geometry;
    Origin.updateWorldMatrix(true,false);
    return {
      actualTip:Tool.position.toArray(),
      actualAxis:new Vector3(0,0,1).applyQuaternion(Tool.quaternion).toArray(),
      actualPart:viewport.partFrame.matrix.toArray(),
      actualOrigin:Origin.matrixWorld.toArray(),
      expectedPart:new Matrix4().set(...pose.partMatrix).toArray(),
      expectedOrigin:new Matrix4().set(...pose.originMatrix).toArray(),
      expectedTip:pose.tip,expectedAxis:pose.axis,
      trailTip:[...trail.attributes.position.array.slice(3,6)],
      expectedTrailTip:partPose.tip,trailCount:trail.drawRange.count,
      originVisible:Origin.visible,
    };
  },view);
  for (const key of ['Tip','Axis','Part','Origin']) {
    assert.ok(distance(scene['actual'+key],scene['expected'+key]) < 1e-7,`${key} should match the rendered ${view} pose`);
  }
  assert.ok(scene.originVisible && scene.trailCount >= 2);
  assert.ok(distance(scene.trailTip,scene.expectedTrailTip) < 1e-5,'Trail should reach the tool tip in part coordinates');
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

  const last = manifest.problems.at(-1);
  const marker = page.locator(`.sim-marker[data-value="${last.id}"]`);
  await marker.click();
  assert.equal(await marker.getAttribute('aria-pressed'),'true');
  assert.ok(closeTo(await current(),last.t));
  await page.locator(`#inspector [data-action="problem"][data-value="${last.id}"]`).click();
  const op = manifest.ops.find(({id}) => id === last.op);
  assert.equal(await page.locator(`#tree-${op.id}`).getAttribute('aria-selected'),'true');
  assert.ok(closeTo(await current(),last.t-op.t0));
  const selected = page.locator('#inspector .finding-location.sel');
  assert.match(await selected.textContent(),new RegExp(`Line ${last.line}\\b`));
  await selected.getByRole('button',{name:'Open in G-code',exact:true}).click();
  const line = page.locator(`#post-preview [data-line="${last.line}"]`);
  await line.waitFor();
  assert.match(await line.textContent(),new RegExp(`^\\s*${last.line}\\s*G[0-3]\\b`));
}

export async function checkSimulationFixtures(context,url,names = ['pocket','rotary',...tcpFixtureNames,'stress','coincident']) {
  const timing = [];
  const runs = names.map((name) => ({name,rate:25}));
  for (const {name,rate} of runs) {
    const page = await context.newPage();
    await page.setViewportSize({width:1360,height:900});
    if (name === 'stress') page.setDefaultTimeout(90_000);
    const errors = [];
    page.on('pageerror',(error) => errors.push(error.message));
    page.on('console',(message) => {
      if (message.type() === 'error' && /WebGL|shader/i.test(message.text())) errors.push(message.text());
    });
    const manifest = await load(page,url,name);
    if (name === 'coincident') {
      await seek(page,manifest.total);
      await checkCoincidentSurfaces(page,coincidentRegions,screens);
      assert.deepEqual(errors,[]);
      await page.close();
      continue;
    }
    const driver = await rendererName(page);
    if (name === 'rotary') await checkRotary(page,manifest);
    timing.push(await checkPlayback(page,manifest,name,rate,driver));
    if (name === 'stress' && rate === 25) {
      if (softwareRenderer(driver)) timing.push(await checkPlayback(page,manifest,name,500,driver));
      else runs.push({name,rate:500});
    } else if (name !== 'stress') {
      if (tcpFixtureNames.includes(name)) await checkTcpPlayback(page,manifest,name);
      await checkScreens(page,manifest,name);
      await checkTransport(page,manifest);
    }
    assert.deepEqual(errors,[]);
    await page.close();
  }
  return timing;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  await withWorkbench(async ({browser,url,native}) => {
    if (native) throw new Error('Fixture timing runs against the stub. Unset CHIPWISE_WEB_URL.');
    await checkSimulationFixtures(await browser.newContext(),url,process.argv.length > 2 ? process.argv.slice(2) : undefined);
  });
}
