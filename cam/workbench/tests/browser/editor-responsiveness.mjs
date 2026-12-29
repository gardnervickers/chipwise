// Run from the checkout root against an isolated workbench workspace:
// CHIPWISE_WB_URL=http://127.0.0.1:8874 node cam/workbench/tests/browser/editor-responsiveness.mjs OUT_DIR
// CHIPWISE_BENCH_CASE selects another saved pair. CHIPWISE_BENCH_JOB and
// CHIPWISE_BENCH_STEP override the two filenames. CHIPWISE_BENCH_LOW/HIGH set
// the stepover endpoints, and CHIPWISE_BENCH_SCENARIO=low|high runs one seed.
// CHIPWISE_BENCH_PHASES=first limits the run to one first-direction edit.
// Each seed has a fresh browser context. Start a fresh server workspace for
// cold-cache results. The restore and burst phases use the existing preview.
// PLAYWRIGHT_MODULE and CHROMIUM_PATH select another installation. The browser
// uses SwiftShader, so correlate the results with a hardware-GPU run as needed.
import assert from 'node:assert/strict';
import {mkdir, readFile, writeFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {join, resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {documentOf, previewFoot, readJob} from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const {chromium} = require(process.env.PLAYWRIGHT_MODULE ?? 'playwright');
assert.ok(process.env.CHIPWISE_WB_URL && process.argv[2],
  'set CHIPWISE_WB_URL and supply an output directory');
const base = new URL(process.env.CHIPWISE_WB_URL);
const out = resolve(process.argv[2]);
const fixture = resolve(process.env.CHIPWISE_BENCH_CASE ?? 'docs/trials/fixtures/switchback');
const stepFile = resolve(process.env.CHIPWISE_BENCH_STEP ?? join(fixture, 'part.step'));
const low = Number(process.env.CHIPWISE_BENCH_LOW ?? 0.9);
const high = Number(process.env.CHIPWISE_BENCH_HIGH ?? 1.5);
assert.ok(Number.isFinite(low) && Number.isFinite(high) && low > 0 && high > low,
  'set distinct positive stepover limits with CHIPWISE_BENCH_LOW < CHIPWISE_BENCH_HIGH');
const firstOnly = process.env.CHIPWISE_BENCH_PHASES === 'first';
const timeout = Number(process.env.CHIPWISE_BENCH_TIMEOUT ?? 180_000);
const jobFile = resolve(process.env.CHIPWISE_BENCH_JOB ?? join(fixture, 'job.chipwise.json'));
const src = JSON.parse(await readFile(jobFile, 'utf8'));
const activeIds = src.engine.operations.filter(op => src.ops[op.id]?.kind === 'adaptive').map(op => op.id);
assert.ok(activeIds.length > 0, 'expected a saved Adaptive Roughing operation');
const variations = (document, value) => JSON.stringify({...document,
  ops:Object.fromEntries(Object.entries(document.ops).map(([id, op]) => [id,
    activeIds.includes(id) ? {...op, params:{...op.params, stepover:value}} : op]))});

await mkdir(out, {recursive:true});
const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
  args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
const report = {jobFile, stepFile, browser:browser.version(), url:base.href, variants:{low, high}, firstOnly, runs:[], failures:[]};
const persist = () => writeFile(join(out, 'report.json'), JSON.stringify(report, null, 2));
const elapsed = () => Number(process.hrtime.bigint()) / 1e6;

function installObserver() {
  const frames = [], events = [], tasks = [], timing = [], marks = [], samples = [];
  // Three's first use of a shader and drawing-buffer resizes can both
  // synchronize with the GPU. Record them separately from idle rAFs.
  const graphics = [];
  const observe = (owner, name) => {
    const call = owner[name];
    owner[name] = function (...args) {
      const t = performance.now();
      try { return call.apply(this, args); }
      finally { graphics.push({name, t, ms:performance.now() - t}); }
    };
  };
  observe(WebGL2RenderingContext.prototype, 'getProgramInfoLog');
  let renderer;
  let lastFrame, lastState = '';
  const name = el => el?.getAttribute('aria-label') ?? el?.labels?.[0]?.textContent?.trim() ?? el?.querySelector('.t b')?.textContent ??
    el?.textContent?.trim().slice(0, 80) ?? null;
  const hit = el => el?.closest('input, button, canvas, [role="tab"]');
  for (const type of ['pointerdown', 'pointerup', 'click', 'keydown', 'input']) {
    addEventListener(type, event => {
      if (!event.isTrusted) return;
      const start = performance.now();
      const target = hit(event.target);
      const item = {type, timestamp:event.timeStamp, dispatch:start, delay:start - event.timeStamp,
        target:name(target), value:target?.value, key:event.key, x:event.clientX, y:event.clientY};
      events.push(item);
      requestAnimationFrame(() => requestAnimationFrame(() => { item.nextPaint = performance.now(); }));
    }, true);
  }
  for (const [type, sink] of [['longtask', tasks], ['event', timing]]) {
    if (!PerformanceObserver.supportedEntryTypes.includes(type)) continue;
    new PerformanceObserver(list => sink.push(...list.getEntries().map(e => e.toJSON())))
      .observe({type, buffered:true, durationThreshold:16});
  }
  function state() {
    const {S, viewport} = window.__workbench ?? {};
    const job = S?.job;
    const rig = viewport?.camera;
    return {id:job?.jobId, rev:job?.rev, plan:job?.planRevision, planning:job?.planning, error:job?.planError,
      base:S?.preview?.baseId ?? null, steps:S?.preview?.steps ?? 0, selected:S?.selected,
      values:job?.setups.flatMap(s => s.ops).map(op => [op.id, op.params?.stepover?.value]),
      verification:job?.verification?.current && job.verification.pct >= 100,
      verifyError:job?.verification?.error, gen:S?.gen?.rev, posed:[...S?.gen?.placed ?? []],
      planDone:S?.planDone, shown:[...S?.sims ?? []].map(([id, sim]) => [id, sim.rev, sim.timeline?.verified]),
      tab:document.querySelector('[role=tab][aria-selected=true]')?.textContent?.trim(),
      camera:rig?.position?.toArray(), pill:document.querySelector('.pill')?.textContent?.trim()};
  }
  function check() {
    const t = performance.now();
    if (lastFrame != null) frames.push([t, t - lastFrame]);
    lastFrame = t;
    const current = window.__workbench?.viewport?.renderer;
    if (current && renderer !== current) {
      renderer = current;
      observe(renderer, 'render');
      observe(renderer, 'setSize');
    }
    const s = state();
    const key = JSON.stringify(s);
    if (key !== lastState) { samples.push({t, ...s}); lastState = key; }
    requestAnimationFrame(check);
  }
  requestAnimationFrame(check);
  window.editorBench = {graphics, state, frames, events, tasks, timing, marks, samples,
    mark(label) { const t = performance.now(); marks.push({label, t}); return t; }};
}

function measure(run, start, end) {
  const gaps = run.frames.filter(([t]) => t >= start && t <= end).map(([, gap]) => gap).sort((a,b) => a-b);
  const events = run.events.filter(e => e.dispatch >= start && e.dispatch <= end);
  const tasks = run.tasks.filter(e => e.startTime + e.duration >= start && e.startTime <= end);
  return {frames:gaps.length, p95FrameGapMs:gaps[Math.floor(gaps.length * 0.95)], maxFrameGapMs:gaps.at(-1),
    frameGapsOver50Ms:gaps.filter(gap => gap > 50).length,
    maxDispatchDelayMs:Math.max(0, ...events.map(e => e.delay)),
    maxInputToPaintUpperBoundMs:Math.max(0, ...events.filter(e => e.nextPaint).map(e => e.nextPaint - e.timestamp)),
    longTaskCount:tasks.length, maxLongTaskMs:Math.max(0, ...tasks.map(e => e.duration))};
}

async function session(label) {
  const context = await browser.newContext({viewport:{width:1400,height:850}, acceptDownloads:true});
  const page = await context.newPage();
  page.setDefaultTimeout(15_000);
  await page.addInitScript(installObserver);
  const run = {label, requests:[], actions:[], phases:[], errors:[], screenshots:[], clicks:[]};
  report.runs.push(run);
  const requests = new Map();
  page.on('pageerror', error => run.errors.push(String(error)));
  page.on('request', req => {
    const path = new URL(req.url());
    if (!path.pathname.startsWith('/api/')) return;
    const method = req.method();
    const keepBody = method === 'PATCH' || /\/(undo|redo|commands|preview\/apply)$/.test(path.pathname);
    const x = {method, path:path.pathname + path.search,
      body:keepBody ? req.postData() : undefined, sentEpochMs:Date.now()};
    requests.set(req, x);
    run.requests.push(x);
  });
  page.on('response', async res => {
    const x = requests.get(res.request());
    if (!x) return;
    x.status = res.status();
    x.headersEpochMs = Date.now();
    x.serverTiming = (await res.allHeaders().catch(() => ({})))['server-timing'];
  });
  page.on('requestfinished', req => {
    const x = requests.get(req);
    if (!x) return;
    x.finishedEpochMs = Date.now();
    x.timing = req.timing();
    void req.sizes().then(s => { x.responseBytes = s.responseBodySize; }, () => {});
  });
  page.on('requestfailed', req => {
    const x = requests.get(req);
    if (x) x.failure = req.failure()?.errorText;
  });
  await page.goto(base.href, {waitUntil:'domcontentloaded'});
  run.timeOrigin = await page.evaluate(() => performance.timeOrigin);
  const mark = label => page.evaluate(label => window.editorBench.mark(label), label);
  const state = () => page.evaluate(() => window.editorBench.state());
  const wait = async (label, predicate, arg, ms = timeout) => {
    try {
      const handle = await page.waitForFunction(predicate, arg, {timeout:ms, polling:50});
      return await handle.jsonValue();
    } catch (error) {
      throw new Error(label + ': ' + JSON.stringify(await state().catch(() => null)), {cause:error});
    }
  };
  async function open(file, previous) {
    const dialog = page.getByRole('dialog', {name:'Open a part'});
    const input = dialog.locator('input[type=file]').first();
    await input.setInputFiles(file);
    const outcome = () => wait('load saved pair', () => {
      const dialog = document.querySelector('.start [role=dialog]');
      if (!dialog) return {done:true};
      const message = dialog.querySelector('[role=alert]');
      if (!message) return false;
      const prompt = dialog.querySelector('.drop')?.textContent?.trim() ?? '';
      return {missing:prompt.startsWith('Drop ') && !prompt.startsWith('Drop a .step'), error:message.textContent};
    });
    let result = await outcome();
    if (result.missing) {
      await input.setInputFiles(stepFile);
      result = await outcome();
    }
    assert.ok(result.done, result.error);
    const opened = await wait('open job', previous => {
      const {id} = window.editorBench.state();
      return id && id !== previous && id;
    }, previous);
    await plan();
    await wait('initial playback ready', () => {
      const s = window.editorBench.state();
      return s.planDone === `${s.id}:${s.rev}`;
    });
    return opened;
  }
  const find = (job, id) => job.setups.flatMap(s => s.ops).find(op => op.id === id);
  const tab = name => page.getByRole('tab', {name, exact:true});
  const row = name => page.locator('.orow').filter({has:page.getByText(name,{exact:true})});
  const step = page.getByLabel('Stepover', {exact:true});
  const select = async (op) => {
    if ((await state()).selected === op.id) return;
    await row(op.name).dblclick();
    if ((await state()).selected !== op.id) {
      await wait('selected operation', id => window.editorBench.state().selected === id, op.id, 20000);
    }
  };
  async function plan(id, value, after, steps) {
    await wait('authoritative plan and verification', ({id, value, after, steps}) => {
      const s = window.editorBench.state();
      const matches = s.values?.find(([key]) => key === id)?.[1] === value;
      if (s.error || s.verifyError) throw new Error(JSON.stringify(s.error ?? s.verifyError));
      return (steps == null || s.steps >= steps) && (after != null ? s.rev > after : true) && (value == null || matches) &&
        s.rev === s.plan && !s.planning && !s.error && s.verification && s.id;
    }, {id, value, after, steps});
    const result = await state();
    return result;
  }
  async function change(value, label) {
    const start = await mark(label);
    await step.focus();
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.insertText(String(value));
    const shown = await step.inputValue();
    assert.equal(Number(shown), value, 'the numeric input displays the typed value');
    const issued = elapsed();
    await page.keyboard.press('Enter');
    run.actions.push({label, value, start, keyDriverMs:elapsed() - issued});
    return start;
  }
  async function aim(label, control, point, succeeds, arg) {
    const before = await state();
    const start = await mark(label);
    const priorBox = point ?? await control.boundingBox();
    assert.ok(priorBox, label + ' visible before click');
    await page.mouse.click(priorBox.x + priorBox.width / 2, priorBox.y + priorBox.height / 2);
    const accepted = await wait(label, succeeds, arg, 15000).then(() => true, () => false);
    const box = await control.boundingBox().catch(() => null);
    const end = await mark(label + ' observed');
    run.clicks.push({label, start, end, accepted, priorBox, box, before:{rev:before.rev, planning:before.planning, pill:before.pill}});
    if (!accepted) report.failures.push(label + ': click at captured coordinates missed');
  }
  function screenshot(label) {
    const t = elapsed(), epochMs = Date.now();
    return page.screenshot({path:join(out, run.label + '-' + label + '.png'), timeout:30000}).then(
      () => run.screenshots.push({label, epochMs, ms:elapsed() - t}),
      error => run.screenshots.push({label, epochMs, ms:elapsed() - t, error:String(error)}));
  }
  const materials = async () => {
    Object.assign(run, await page.evaluate(() => {
      const b = window.editorBench;
      return {graphics:b.graphics, frames:b.frames, events:b.events, timing:b.timing, tasks:b.tasks,
        marks:b.marks, samples:b.samples};
    }));
    for (const p of run.phases) {
      if (!p.end) continue;
      p.responsiveness = measure(run, p.start, p.end);
      // Playback can arrive after the browser has displayed verified completion.
      const next = run.phases[run.phases.indexOf(p) + 1];
      const matching = run.samples.filter(s => s.t >= p.start && (!next || s.t < next.start) &&
        s.id === p.id && s.rev >= p.rev);
      const published = matching.find(s => s.plan === p.rev && s.rev === p.rev && !s.planning);
      p.publishedMs = published ? published.t - p.start : null;
      const draws = run.graphics.filter(g => g.t >= p.start && g.t < p.end);
      p.renderCalls = draws.filter(g => g.name === 'render').length;
      p.maxRenderMs = Math.max(0, ...draws.filter(g => g.name === 'render').map(g => g.ms));
      const links = draws.filter(g => g.name === 'getProgramInfoLog');
      p.shaderQueries = links.length;
      p.shaderWaitMs = links.reduce((total, g) => total + g.ms, 0);
      const built = matching.find(s => s.gen === p.rev && s.posed.includes(p.op));
      const playable = matching.find(s => s.shown.some(([, rev]) => rev === p.rev));
      p.firstBuiltMs = built ? built.t - p.start : null;
      // A fast cache hit can publish without intermediate events.
      const ready = built ?? matching.find(s => s.planDone === p.id + ':' + p.rev);
      p.firstAvailableMs = ready ? ready.t - p.start : null;
      p.firstPlayableMs = playable ? playable.t - p.start : null;
      const sinceOrigin = x => (x.timing?.startTime ?? x.sentEpochMs) - run.timeOrigin;
      const requests = run.requests.filter(x => sinceOrigin(x) >= p.start && sinceOrigin(x) <= p.end);
      const writes = requests.filter(x => (x.method === 'POST' && /\/(preview|commands|ops|undo|redo)\b/.test(x.path)) ||
        x.method === 'PATCH');
      p.firstWriteMs = writes[0] ? sinceOrigin(writes[0]) - p.start : null;
      const commit = run.events.find(e => e.dispatch >= p.start && e.dispatch <= p.end &&
        e.type === 'keydown' && e.key === 'Enter');
      if (commit) {
        p.commit = {timestampMs:commit.timestamp, dispatchDelayMs:commit.delay,
          nextPaintUpperBoundMs:commit.nextPaint == null ? null : commit.nextPaint - commit.timestamp,
          verifiedMs:p.end - commit.timestamp};
      }
      const edit = writes.find(x => x.method === 'PATCH' && x.path.endsWith('/ops/' + p.op));
      p.firstEditRequestMs = edit ? sinceOrigin(edit) - p.start : null;
      if (p.commit) p.commit.requestMs = edit ? sinceOrigin(edit) - commit.timestamp : null;
      p.firstEditHeadersMs = edit?.timing?.responseStart >= 0
        ? sinceOrigin(edit) + edit.timing.responseStart - p.start : null;
      p.responseBytes = requests.reduce((total, x) => total + (x.responseBytes ?? 0), 0);
    }
  };
  return {context, page, run, mark, state, wait, open, plan, find, tab, row, step, select,
    change, aim, screenshot, materials};
}

async function scenario(label, initial, first) {
  const s = await session(label);
  const {page, run} = s;
  const screenshot = [];
  try {
    const seeded = {name:'benchmark.chipwise.json', mimeType:'application/json', buffer:Buffer.from(variations(src, initial))};
    const load = await s.mark('open saved seed');
    const standard = await s.open(seeded);
    run.openMs = await s.mark('seed verified and playable') - load;
    run.jobId = standard;
    const start = await readJob(page, base, standard);
    const ops = start.setups.flatMap(setup => setup.ops);
    const rough = activeIds.map(id => s.find(start, id));
    assert.ok(rough.every(op => op?.params.stepover.value === initial), 'saved pair reopened with exact seed recipe');
    const other = rough[1] ?? ops.find(op => op.id !== rough[0].id);
    const editOp = async (op, value, label, withInteraction) => {
      await s.select(op);
      await s.tab('Passes').click();
      const prior = await s.state();
      const tool = await s.tab('Tool').boundingBox();
      const otherRow = other && op.id !== other.id ? await s.row(other.name).boundingBox() : null;
      const start = await s.change(value, label);
      const phase = {label, start, id:null, rev:prior.base ? prior.rev + 1 : 2, op:op.id, value};
      run.phases.push(phase);
      if (withInteraction) {
        await s.aim(label + ' tab', s.tab('Tool'), tool, () => window.editorBench.state().tab === 'Tool');
        if (otherRow) await s.aim(label + ' operation', s.row(other.name), otherRow,
          id => window.editorBench.state().selected === id, other.id);
        screenshot.push(s.screenshot(label));
        const canvas = page.locator('canvas').first();
        const box = await canvas.boundingBox();
        if (box) {
          const a = await s.state();
          const start = await s.mark(label + ' camera');
          const x = box.x + box.width * 0.47, y = box.y + box.height * 0.42;
          await page.mouse.move(x, y);
          await page.mouse.down();
          await page.mouse.move(x + 42, y + 38, {steps:4});
          await page.mouse.up();
          const b = await s.state();
          const end = await s.mark(label + ' camera observed');
          run.actions.push({label:'camera', start, end, durationMs:end - start, before:a.camera, after:b.camera});
        }
      }
      const completed = await s.plan(op.id, value, prior.base ? prior.rev : null);
      assert.ok(completed.base === standard, 'verified edit belongs to the child of the open job');
      phase.id = completed.id;
      phase.rev = completed.rev;
      phase.end = await s.mark(label + ' verified');
      console.log(label, Math.round(phase.end-phase.start) + ' ms', completed.id, completed.rev);
      await s.materials();
      await persist();
      return completed;
    };

    for (const [index, op] of rough.entries()) {
      await editOp(op, first, 'first-direction-' + index, index === 0);
      if (firstOnly) return;
    }
    for (const [index, op] of rough.entries()) await editOp(op, initial, 'restore-' + index, false);

    const op = rough[0];
    await s.select(op);
    await s.tab('Passes').click();
    const old = await s.state();
    const intermediate = fraction => Number((initial + (first - initial) * fraction).toFixed(3));
    const startBurst = await s.change(intermediate(0.25), 'burst-1');
    await s.change(intermediate(0.75), 'burst-2');
    await s.change(first, 'burst-3');
    await s.materials();
    await persist();
    const latest = await s.plan(op.id, first, old.rev, old.steps + 3);
    assert.ok(latest.steps >= old.steps + 3, 'all burst writes recorded');
    run.phases.push({label:'burst', start:startBurst, end:await s.mark('burst verified'), id:latest.id, rev:latest.rev, op:op.id, value:first});
    const actionHistory = async (name, value, after) => {
      const target = page.locator('.topbar').getByRole('button', {name:new RegExp('^' + name)});
      const start = await s.mark(name + ' start');
      await s.aim(name, target, null, ({after}) => window.editorBench.state().rev > after, {after});
      const completed = await s.plan(op.id, value, after);
      const end = await s.mark(name + ' verified');
      run.phases.push({label:name, start, end, id:completed.id, rev:completed.rev, op:op.id, value});
      return completed;
    };
    const undone = await actionHistory('Undo', intermediate(0.75), latest.rev);
    await actionHistory('Redo', first, undone.rev);
    const applying = await s.mark('apply start');
    await previewFoot(page).getByRole('button', {name:'Apply', exact:true}).click();
    await s.wait('applied preview', id => {
      const s = window.editorBench.state();
      return !s.base && s.id === id;
    }, standard);
    await s.plan(op.id, first);
    run.applyMs = await s.mark('apply verified') - applying;
    const original = await documentOf(page, base, standard);
    const appliedJob = await readJob(page, base, standard);
    const expected = rough.map((r, index) => [r.id, index === 0 ? first : initial]);
    for (const [id, value] of expected) assert.equal(original.ops[id].params.stepover, value);
    const saving = await s.mark('save start');
    const downloaded = page.waitForEvent('download');
    await page.getByRole('button', {name:/^Save the job/}).click();
    const download = await downloaded;
    const saved = join(out, label + '-saved.chipwise.json');
    await download.saveAs(saved);
    run.saveMs = await s.mark('saved to disk') - saving;
    const reopening = await s.mark('reopen start');
    await page.locator('.filebtn').click();
    await page.getByRole('menuitem', {name:/^Open/}).click();
    run.reopened = await s.open(saved, standard);
    run.reopenMs = await s.mark('reopened verified and playable') - reopening;
    const reopened = await documentOf(page, base, run.reopened);
    assert.deepEqual(reopened.ops, original.ops, 'reopening preserves authored operation values');
    assert.deepEqual(reopened.engine.operations, original.engine.operations, 'reopening preserves authored machining targets');
    const reopenedJob = await readJob(page, base, run.reopened);
    const outcomes = job => job.setups.flatMap(setup => setup.ops).map(o =>
      ({name:o.name, status:o.status, stepover:o.params?.stepover?.value, seconds:o.time ?? null, playbackSeconds:o.playbackTime ?? null}));
    run.outcome = outcomes(reopenedJob);
    assert.deepEqual(run.outcome, outcomes(appliedJob), 'fresh replay and edited job have the same operation outcomes');
    await delay(125);
    assert.ok(run.actions.filter(a => a.label === 'camera').some(a =>
      JSON.stringify(a.before) !== JSON.stringify(a.after)), 'drag changes camera orientation');
  } catch (error) {
    report.failures.push(label + ': ' + error.message);
    console.error(error);
    screenshot.push(s.screenshot('failure'));
  } finally {
    await Promise.all(screenshot);
    await s.materials().catch(error => run.errors.push(String(error)));
    await persist();
    await s.context.close().catch(error => run.errors.push(String(error)));
  }
}

try {
  const scenarioMode = process.env.CHIPWISE_BENCH_SCENARIO ?? 'both';
  if (scenarioMode !== 'low') await scenario('high-seed', high, low);
  if (scenarioMode !== 'high') await scenario('low-seed', low, high);
} finally {
  await browser.close();
  await persist();
}
if (report.failures.length) process.exitCode = 1;
