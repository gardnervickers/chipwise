import assert from 'node:assert/strict';
import { chromium } from 'playwright';

const url = process.env.CHIPWISE_WEB_URL || 'http://127.0.0.1:8737/';
const real = process.env.CHIPWISE_REAL_MANIFOLD === '1';
const singleProcess = process.env.CHROMIUM_SINGLE_PROCESS === '1';
const gpu = process.env.CHIPWISE_PLAYBACK_GPU === '1';
const cdp = process.env.CHIPWISE_CHROMIUM_CDP;
const browser = cdp ? await chromium.connectOverCDP(cdp) : await chromium.launch({
  headless:true, executablePath:process.env.CHROMIUM_PATH,
  args:['--disable-crashpad-for-testing','--enable-unsafe-swiftshader',
    ...(singleProcess ? ['--single-process','--disable-gpu-sandbox'] : []),
    ...(!gpu && singleProcess ? ['--use-gl=angle','--use-angle=swiftshader-webgl'] : [])],
});
const context = await browser.newContext({viewport:{width:1600,height:1000}});
const page = await context.newPage();
page.setDefaultTimeout(real ? 180_000 : 20_000);
const errors = [];
page.on('pageerror',(error) => errors.push(error.message));
const control = (name) => page.getByRole('button',{name,exact:true});

function percentile(values, p) {
  const sorted = [...values].sort((a,b) => a-b);
  return sorted[Math.ceil(p*sorted.length)-1];
}
const seek = async (time) => {
  await page.locator('#program-position').evaluate((input,t) => {
    input.value = t;
    input.dispatchEvent(new Event('input',{bubbles:true}));
  },time);
  await page.waitForFunction((t) => {
    const { s, viewport } = window.playbackWorkbench;
    return viewport.displayedHead === s.playhead && Math.abs(s.playhead.time-t) < 1e-8;
  },time);
};

try {
  // Expose workbench internals only to the test, including the rendered tool transform.
  await page.route('**/app.js',async (route) => {
    const response = await route.fetch();
    await route.fulfill({response,body:(await response.text())+'\nwindow.playbackWorkbench = { s, viewport };\n'});
  });
  await page.goto(url);
  await control('Try a sample: Manifold').click();
  await page.locator('#step-paths[aria-current="step"]').waitFor();
  await page.locator('#step-sim').click();
  await page.locator('#readiness[data-state=ready]').waitFor();
  await page.waitForFunction(() => {
    const { s, viewport } = window.playbackWorkbench;
    return s.timeline.moves.length && viewport.playback && viewport.fitted;
  });
  await page.locator('#view-camera > summary').click();
  await control('Top').click();
  await page.waitForFunction(() => window.playbackWorkbench.viewport.camera.up.y === 1);

  const program = await page.evaluate((real) => {
    const { s, viewport } = window.playbackWorkbench;
    if (!viewport.renderer) throw new Error('WebGL is required for the playback benchmark');
    const { moves, total } = s.timeline;
    const line = real ? moves.reduce((best,move,i) =>
      !move.curve && move.kind !== 'rapid' && move.duration > (moves[best]?.duration ?? 0) ? i : best,-1) :
      moves.findIndex((move) => move.op === 'op-2');
    const arc = moves.findIndex((move) => move.curve && move.duration > .1);
    window.playbackMeasurements = [];
    const tick = viewport.onFrame;
    let start;
    viewport.onFrame = (now) => {
      start = performance.now();
      return tick(now);
    };
    const draw = viewport.draw.bind(viewport);
    viewport.draw = function () {
      draw();
      if (s.playing) window.playbackMeasurements.push({
        frame:document.timeline.currentTime, work:performance.now()-start, ...s.playhead,
        xyz:viewport.layers.Tool.position.toArray(),
      });
    };
    const gl = viewport.renderer.getContext();
    const debug = gl.getExtension('WEBGL_debug_renderer_info');
    const camera = () => ({
      center:viewport.center.toArray(), span:viewport.span, position:viewport.camera.position.toArray(),
      quaternion:viewport.camera.quaternion.toArray(),
    });
    window.playbackCamera = camera;
    return {
      total, count:moves.length, line, arc, camera:camera(),
      driver:gl.getParameter(debug?.UNMASKED_RENDERER_WEBGL ?? gl.RENDERER),
      moves:moves.map(({from,xyz,start,end,length,op}) => ({from,xyz,start,end,length,op})),
    };
  }, real);
  assert.ok(program.count >= (real ? 10_000 : 15_000), `Only ${program.count} moves in the manifold workload`);
  assert.ok(program.line >= 0, 'No long line for the continuity check');
  const line = program.moves[program.line];

  // Seek between programmed endpoints, then verify the single-move step controls.
  const middle = (line.start+line.end)/2;
  await seek(middle);
  const tip = () => page.evaluate(() => window.playbackWorkbench.viewport.layers.Tool.position.toArray());
  const xyz = await tip();
  line.from.forEach((value,i) => assert.ok(Math.abs(xyz[i]-(value+line.xyz[i])/2) < 1e-6));
  await control('Next move').click();
  await page.waitForFunction((t) => Math.abs(Number(document.querySelector('#program-position').value)-t) < 1e-8,line.end);
  await control('Previous move').click();
  await page.waitForFunction((t) => Math.abs(Number(document.querySelector('#program-position').value)-t) < 1e-8,line.start);
  if (!real) {
    const arc = program.moves[program.arc];
    await seek((arc.start+arc.end)/2);
    const arcTip = await tip();
    assert.deepEqual(arcTip.map((value) => Math.round(value*1e6)/1e6),[42,-28,-3]);
    const versions = () => page.evaluate(() => window.playbackWorkbench.viewport.playback.tiles
      .map(({geometry}) => geometry.attributes.position.version));
    await seek(middle);
    const before = await versions();
    await seek(middle+.3);
    const after = await versions();
    const touched = after.filter((version,i) => version > before[i]).length;
    assert.ok(touched > 0 && touched < after.length,'A partial sweep must update only affected stock tiles');

    const slider = page.locator('#program-position');
    const box = await slider.boundingBox();
    const original = await slider.elementHandle();
    await control('Play').click();
    await page.mouse.move(box.x+box.width*.12,box.y+box.height/2);
    await page.mouse.down();
    await page.mouse.move(box.x+box.width*.14,box.y+box.height/2,{steps:4});
    await page.mouse.up();
    assert.equal(await original.evaluate((input) => input === document.querySelector('#program-position')),true);
    await control('Play').waitFor();
    assert.ok(Number(await slider.inputValue()) > program.total*.12,'Scrubbing must continue after pausing playback');
  }

  async function run(rate, start, frames, limitMs = Infinity) {
    await seek(start);
    await page.locator('#speed').selectOption(String(rate));
    await page.evaluate(() => { window.playbackMeasurements.length = 0; });
    await control('Play').click();
    await page.waitForFunction(({n,limitMs}) => {
      const samples = window.playbackMeasurements;
      const elapsed = samples.at(-1)?.frame-samples[0]?.frame;
      const measured = samples.length >= n && (!Number.isFinite(limitMs) || elapsed >= 2500);
      return measured || elapsed >= limitMs ||
        document.querySelector('#play')?.ariaLabel === 'Play';
    },{n:frames,limitMs}).catch(async (error) => {
      const progress = await page.evaluate(() => {
        const frames = window.playbackMeasurements;
        return {count:frames.length, first:frames[0], last:frames.at(-1)};
      });
      throw new Error(`Playback timeout at ${rate}× (${JSON.stringify(progress)}). Page errors: ${errors.join(', ')}`,{cause:error});
    });
    await page.evaluate(() => {
      const play = document.querySelector('#play');
      if (play.ariaLabel === 'Pause') play.click();
    });
    const samples = await page.evaluate(() => window.playbackMeasurements);
    if (!Number.isFinite(limitMs)) assert.ok(samples.length >= frames,`Only ${samples.length} frames at ${rate}×`);
    return Number.isFinite(limitMs) ? samples : samples.slice(0,frames);
  }

  const slow = await run(1,line.start+(line.end-line.start)*.1,30);
  assert.ok(slow.every(({index}) => index === program.line));
  assert.ok(new Set(slow.map(({xyz}) => xyz.join(','))).size >= 25,'The tool must move within a single programmed line');
  if (!real) {
    const arc = program.moves[program.arc];
    const curve = await run(1,arc.start+0.02,Math.min(12,Math.floor((arc.end-arc.start)*35)));
    assert.ok(curve.every(({index}) => index === program.arc));
    assert.ok(new Set(curve.map(({xyz}) => xyz.join(','))).size >= 6);
    for (const {xyz:[x,y]} of curve) assert.ok(Math.abs(Math.hypot(x-40,y+28)-2) < 1e-6);
  }

  const fastStart = real ? program.moves.find(({start}) => start > 60).start : line.start+.05;
  const fast = await run(100,fastStart,150,12_000);
  assert.ok(fast.length >= 2,'No frames during dense playback');
  const distance = (a,b) => Math.hypot(...a.map((value,i) => value-b[i]));
  let breaks = 0;
  function checkMotion(frames, rate) {
    for (let i = 1; i < frames.length; i++) {
      const a = frames[i-1], b = frames[i];
      const dt = (b.frame-a.frame)/1000;
      assert.ok(b.time >= a.time && b.time-a.time <= dt*rate+.002*rate,'Playback exceeded elapsed program time');
      let length = 0;
      for (let j = a.index; j <= b.index; j++) {
        const move = program.moves[j];
        length += move.length*((b.index === j ? b.fraction : 1)-(a.index === j ? a.fraction : 0));
        if (j > a.index) {
          const offset = distance(program.moves[j-1].xyz,move.from);
          if (!real && move.op === line.op && program.moves[j-1].op === line.op) assert.ok(offset < 1e-5);
          if (offset > 1e-5) breaks++;
          length += offset;
        }
      }
      assert.ok(distance(a.xyz,b.xyz) <= length+1e-5,`Unexpected tool jump at move ${b.index+1}`);
    }
  }
  checkMotion(slow,1);
  checkMotion(fast,100);
  const timings = fast.slice(1).map(({frame},i) => frame-fast[i].frame);
  const stats = {
    source:real ? 'release manifold' : 'mock manifold', renderer:program.driver, moves:program.count, frames:timings.length,
    movesPlayed:fast.at(-1).index-fast[0].index, programmedDiscontinuities:breaks,
    p50Ms:percentile(timings,.5), p95Ms:percentile(timings,.95), maxMs:Math.max(...timings),
    frameWorkP95Ms:percentile(fast.map(({work}) => work),.95),
    observedSpeed:(fast.at(-1).time-fast[0].time)/((fast.at(-1).frame-fast[0].frame)/1000),
  };
  console.log(JSON.stringify(stats,null,2));
  await seek(middle);
  assert.deepEqual(await page.evaluate(() => window.playbackCamera()),program.camera);
  if (!real) {
    await page.locator('#step-setup').click();
    await page.locator('#setup-origin > summary').click();
    await page.locator('#origin-x').selectOption('min');
    await page.waitForFunction(() => {
      const { s, viewport } = window.playbackWorkbench;
      return s.job.settings.origin.x === 'min' && s.verified && viewport.bounds?.min.x >= -1;
    });
    assert.deepEqual(await page.evaluate(() => window.playbackCamera()),program.camera);
  }
  assert.deepEqual(errors,[]);
  assert.ok(stats.p95Ms < 20,`Frame p95 ${stats.p95Ms.toFixed(2)} ms exceeded the 20 ms budget`);
  assert.ok(fast.length >= 150 && stats.movesPlayed >= 1000,'The benchmark must play through dense toolpaths');
  assert.ok(stats.observedSpeed >= 90,'Playback fell behind the selected speed');
} finally {
  await context.close();
  await browser.close();
}
