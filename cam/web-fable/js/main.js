// Chipwise web-fable: application state, the three steps (Plan, Simulate, Export) and their panels.
import * as THREE from 'three';
import { api, completedPlanProgress } from './api.js';
import { EngagementClient, emptyTrace, recordSample, setupDirection, tracePositions } from './engagement-playback.js';
import { KIND, Playback, Stock, Timeline, toolShape } from './sim.js';
import { choices, clock, duration, h, icon, labelFor, problemTitle, sentence, trim } from './ui.js';
import { View } from './view3d.js';
import { canCompareRoughing, guidedLaunch, guidedOperation, parseForceLimit, peakReplay, refusedForceLimit, RoughingComparison, roughingPanel, supportsForceLimit, supportsRoughingComparison } from './roughing-comparison.js';
import { watchForceProgress } from './roughing-progress.js';
import { adaptiveCoveragePanel, displayedAdaptiveCoverage, editorDock, OperationEditor, operationDraftView, requestedRoughingStrategy, roughingStrategyCaption } from './operation-editor.js';

const app = document.getElementById('app');
const SPEEDS = [1, 5, 20, 100];
const S = {
  screen: 'start', step: 'plan', job: null, libs: null, selected: null, sheet: false,
  verify: null, post: null, postFile: 0, postText: new Map(), busy: null, error: null, toast: null,
  sim: { playing: false, speed: 20, time: 0, compare: false, trail: true, engagement: false, engagementMetric: 'angleDeg' }, allPaths: false, focus: null,
  theme: localStorage.getItem('chipwise-theme') || 'light',
};
let view, stage, overlay, events, timeline, stock, playback, features, kinds;
let live = {};
let engagementRun;
const roughing = new RoughingComparison();
const editor = new OperationEditor((d,patch,signal) => api.previewOp(d.jobId,d.opId,patch,d.rev,signal), editorUpdated);
let editPlayback = null;
let previewedOption = null;
let observedRev = 0;
let openGuidedDemo = false;
let kindsRequest;
const engagementBins = 120;

const themes = {
  light: { part: '#c9ccd1', edge: '#3d4047', stockLine: '#8e8a80', path: '#4a5568', rapid: '#c0563f', accent: '#2b5ce6', warn: '#c27a09', bad: '#d0402f',
    stock: '#b9b3a6', cut: '#dfe2e6', fresh: '#cdd6ec', cutter: '#e9d9a6', shank: '#b8bcc4', holder: '#5a5e66' },
  dark: { part: '#8f949c', edge: '#0f1012', stockLine: '#6f6a60', path: '#a4adbd', rapid: '#e07a65', accent: '#7c9cff', warn: '#e0a440', bad: '#f0705f',
    stock: '#7d786d', cut: '#b9bec6', fresh: '#a9b2c9', cutter: '#d8c98f', shank: '#9a9ea6', holder: '#3c3f45' },
};
const stockColors = () => {
  const t = themes[S.theme];
  return { stock: new THREE.Color(t.stock), cut: new THREE.Color(t.cut), fresh: new THREE.Color(t.fresh) };
};

// ---------- data helpers ----------
const allOps = (job = S.job) => job?.setups.flatMap((setup) => setup.ops.map((op) => ({ ...op, setup }))) || [];
const findOp = (id) => allOps().find((op) => op.id === id);
const nameOf = (list, id) => list.find((item) => item.id === id)?.name || id;
const totalTime = () => S.job.setups.reduce((sum, setup) => sum + (setup.time || 0), 0);
const stockSize = () => stock ? [stock.nx, stock.ny] && view.box.getSize(new THREE.Vector3()) : null;

function toast(message) {
  S.toast = message;
  render();
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { S.toast = null; render(); }, 4200);
}

async function guard(work) {
  try { return await work(); } catch (error) {
    if (error.status === 409) { await refresh(); toast('The job changed underneath that edit. Showing the latest version.'); } else toast(sentence(error.message));
    return undefined;
  }
}

// ---------- loading ----------
function loadKinds() {
  kindsRequest ??= api.library('operation-kinds').then(items => { kinds = items; }).catch(error => {
    kindsRequest = null;
    throw error;
  });
  return kindsRequest;
}

async function open(input, guidedDemo = false, existingJob = null) {
  openGuidedDemo = guidedDemo;
  S.screen = 'loading';
  observedRev = 0;
  S.error = null;
  S.busy = { label: 'Reading the model', pct: 2 };
  S.job = null; S.verify = null; S.post = null; S.selected = null; S.step = 'plan'; S.sheet = false;
  S.sim.time = 0; S.sim.playing = false; S.sim.compare = false;
  timeline = stock = playback = null;
  render();
  try {
    S.libs ??= Object.fromEntries(await Promise.all(['materials', 'machines', 'tools', 'posts'].map(async (name) => [name, await api.library(name)])));
    await loadKinds();
    const job = existingJob ? await api.job(existingJob) : await api.create(input);
    api.setRev(job.rev);
    S.jobId = job.jobId;
    const address = new URL(location.href);
    address.searchParams.delete('sample');
    address.searchParams.set('job', job.jobId);
    if (!guidedDemo) {
      address.searchParams.delete('force');
      address.searchParams.delete('roughing');
    }
    window.history.replaceState(null, '', address);
    listen();
  } catch (error) {
    S.screen = 'start';
    S.error = sentence(error.message);
    render();
  }
}

const phaseLabel = { reading: 'Reading the model', features: 'Finding features', planning: 'Planning toolpaths', feeds: 'Working out feeds and speeds', verifying: 'Checking the result', posting: 'Writing G-code' };

function listen() {
  events?.close();
  const stream = events = api.events(S.jobId);
  let planReady = Promise.resolve();
  stream.onmessage = (message) => {
    const event = JSON.parse(message.data);
    if (event.rev < observedRev || (S.job && event.rev < S.job.rev)) return;
    if (Number.isFinite(event.rev)) observedRev = Math.max(observedRev, event.rev);
    if (completedPlanProgress(event,S.job,S.verify)) return;
    if (event.type === 'phase') {
      if (event.phase === 'posting') return;
      S.busy = { label: phaseLabel[event.phase] || 'Working', pct: event.pct ?? S.busy?.pct ?? 10 };
      S.screen === 'loading' ? render() : paintStatus();
    } else if (event.type === 'rev') {
      if (event.state === 'ready') { paintStatus(); planReady = loadPlan(); }
      else if (event.state === 'planning') { S.busy = { label: 'Planning toolpaths', pct: 20 }; paintStatus(); }
      else if (event.state === 'error') { S.busy = null; refresh(); }
    } else if (event.type === 'verify') {
      // SSE replay can deliver verification while the meshes and operation list are still loading.
      if (event.pct >= 100) planReady.then(() => {
        if (events === stream && S.screen === 'work' && event.rev === S.job?.rev && event.rev === observedRev) loadVerify();
      });
      else if (!S.busy || S.busy.verify) { S.busy = { label: 'Checking the result', pct: event.pct, verify: true }; paintStatus(); }
    }
  };
}

async function refresh() {
  const job = await api.job(S.jobId);
  api.setRev(job.rev);
  S.job = job;
  render();
}

function timelineFor(job, paths, tools) {
  const byId = new Map(paths.map(path=>[path.id,path]));
  const machine = S.libs.machines.find(item=>item.id===job.settings.machine?.profileId);
  const ops = allOps(job).filter(op=>op.enabled && byId.get(op.id)?.segs.length).map(op=>{
    const path = byId.get(op.id), dir = setupDirection(op.setup,job.setups[0]);
    const tool = tools.find(t=>t.id===op.toolId) ?? {id:op.toolId ?? 'none',diameter:6};
    return {id:op.id,n:op.n,name:op.name,segs:path.segs,kinds:path.kinds,feedMmMin:path.feedMmMin,time:op.time,
      feed:+op.params.feed?.value || 0,plunge:+op.params.plunge?.value || 0,dir:dir ?? 1,axisUnsupported:dir===null,
      cutter:dir===null?null:toolShape(tool),setup:op.setup.id,tool,toolName:op.toolDescription,rpm:op.params.rpm?.value,
      stickout:+op.params.stickout?.value || 0};
  });
  return new Timeline(ops,job.settings.machine?.rapid || machine?.rapid || 6000);
}

let planning = 0;
async function loadPlan() {
  const ticket = ++planning;
  try {
    const first = !S.job;
    const [job, paths, stockGlb, fixtureGlb, partGlb, featureList] = await Promise.all([
      api.job(S.jobId), api.paths(S.jobId), api.mesh(S.jobId, 'stock'), api.mesh(S.jobId, 'fixtures'),
      first ? api.mesh(S.jobId, 'part') : null, first ? api.features(S.jobId) : null,
    ]);
    if (ticket !== planning) return;
    api.setRev(job.rev);
    S.job = job;
    S.post = null;
    if (featureList) features = new Map(featureList.map((feature) => [feature.id, feature]));
    ensureView();
    const stockScene = await view.loadGlb(stockGlb);
    const box = new THREE.Box3().setFromObject(stockScene);
    const sameBox = view.box && view.box.equals(box);
    if (!sameBox) view.setStockBox(box);
    if (partGlb) view.setPart(await view.loadGlb(partGlb));
    try { view.setFixtures(await view.loadGlb(fixtureGlb)); } catch { /* no fixtures */ }

    timeline = timelineFor(job,paths,S.libs.tools);
    view.setPaths(timeline);
    stock = new Stock(box, stockColors(), 400);
    view.setSim(stock.group);
    playback = new Playback(timeline, stock);
    S.sim.time = Math.min(S.sim.time, timeline.total);
    if (S.selected && !findOp(S.selected)) S.selected = null;
    S.busy = S.busy?.verify ? S.busy : { label: 'Checking the result', pct: 0, verify: true };
    S.screen = 'work';
    render();
    applyScene();
    stepSim(0, true);
  } catch (error) {
    if (S.screen === 'loading') { S.screen = 'start'; S.error = sentence(error.message); render(); } else toast(sentence(error.message));
  }
}

async function loadVerify() {
  const jobId = S.jobId;
  try {
    const [verify, job] = await Promise.all([api.verification(jobId), api.job(jobId)]);
    if (jobId !== S.jobId || job.rev !== S.job?.rev || job.rev < observedRev) return;
    S.verify = verify;
    S.job = job;
    S.busy = null;
    view?.setCompare(null);
    S.sim.compare = false;
    if (editor.matches(editorContext())) paintStatus();
    else { render(); applyScene(); }
  } catch { S.busy = null; paintStatus(); }
  if (openGuidedDemo && S.screen === 'work' && S.step === 'plan' && !S.busy) {
    const launch = openGuidedDemo;
    openGuidedDemo = false;
    const force = launch.goal === 'force';
    const target = guidedOperation(allOps(), kinds, force ? 'force' : 'fast');
    if (target && !S.selected && !S.sheet) {
      S.selected = target.id;
      const limit = force ? parseForceLimit(launch.draft) : null;
      if (force && limit === null) openForceInput(launch.draft);
      else compareRoughing(force ? 'force' : 'fast', limit);
      applyScene();
    } else if (force && !target) toast('Force scheduling is unavailable for this plan.');
  }
}

// ---------- scene wiring ----------
function ensureView() {
  if (view) return;
  stage = h('div.stage');
  const viewport = h('div.viewport');
  overlay = h('div.viewport-overlay');
  stage.append(viewport, overlay);
  view = new View(viewport);
  view.setTheme(themes[S.theme]);
  view.hooks.add((dt) => {
    if (editor.draft?.sim && editPlayback && S.step === 'plan') {
      const d = editor.draft;
      if (d.playing) {
        d.fraction = Math.min(1,d.fraction + dt * S.sim.speed / Math.max(0.001,editPlayback.seconds));
        paintEditPlayback();
        if (d.fraction >= 1) { d.playing=false; paintEditorDock(); }
      }
      return;
    }
    if (S.step !== 'sim' || !playback) return;
    if (S.sim.playing) {
      S.sim.time += dt * S.sim.speed;
      if (S.sim.time >= timeline.total) { S.sim.time = timeline.total; S.sim.playing = false; render(); }
      stepSim(dt);
    }
    if (stock.commit()) view.invalidate();
  });
}

function opFaces(op) {
  const faces = new Set(op?.targets?.faces || []);
  for (const id of op?.targets?.features || []) for (const face of features?.get(id)?.faces || []) faces.add(face);
  return faces;
}

function applyScene() {
  if (!view || !timeline) return;
  if (editor.draft && showEditorScene()) return;
  const sim = S.step === 'sim';
  view.restyle({ mode: sim ? 'sim' : 'plan', selected: S.selected, all: S.allPaths, trail: S.sim.trail, compare: sim && S.sim.compare });
  view.showCompare(sim && S.sim.compare);
  view.highlight(sim ? null : opFaces(findOp(S.selected)));
  const pins = [];
  if (sim && S.focus != null) {
    const group = S.verify?.problemGroups?.find((item) => item.id === S.focus);
    for (const location of group?.locations || []) if (location.xyz) pins.push({ xyz: location.xyz, bad: group.severity === 'error' });
  }
  view.setPins(pins);
  if (sim) stepSim(0, true); else view.setFlip(false);
}

let hudTick = 0;
function stepSim(dt, force) {
  if (!playback || S.step !== 'sim' && !force) return;
  playback.seek(S.sim.time);
  const op = timeline.ops[timeline.opOf[playback.i]];
  if (!op) return;
  if (S.step === 'sim') {
    view.setTool(op.tool, op.stickout);
    view.poseTool(playback.tip[0], playback.tip[1], playback.tip[2], op.dir);
    view.trail(op.index, playback.i + 1);
    view.setFlip(op.dir < 0);
  }
  if (force || hudTick++ % 3 === 0) paintSim(op);
}

function paintSim(op) {
  if (S.step !== 'sim' || !live.head) return;
  const fraction = timeline.total ? S.sim.time / timeline.total : 0;
  live.head.style.left = `${fraction * 100}%`;
  live.clock.textContent = `${clock(S.sim.time)} / ${clock(timeline.total)}`;
  if (live.op !== op.index) {
    live.op = op.index;
    live.title.textContent = `${op.n} · ${op.name}`;
    live.tool.textContent = op.toolName || '';
    live.rows?.forEach((row, id) => {
      const index = timeline.ops.findIndex((item) => item.id === id);
      row.classList.toggle('playing', index === op.index);
      if (index === op.index) row.scrollIntoView({ block: 'nearest' });
      row.classList.toggle('done', index >= 0 && index < op.index);
    });
  }
  live.bands.forEach((band, index) => {
    const item = timeline.ops[index];
    band.style.width = `${Math.min(1, Math.max(0, (S.sim.time - item.t0) / Math.max(item.t1 - item.t0, 1e-6))) * 100}%`;
  });
  const feed = timeline.feed[playback.i];
  live.hud.textContent = [
    `X ${playback.tip[0].toFixed(2).padStart(8)}`, `Y ${playback.tip[1].toFixed(2).padStart(8)}`, `Z ${playback.tip[2].toFixed(2).padStart(8)}`,
    `S ${String(op.rpm ?? '–').padStart(8)}`, `F ${(feed ? trim(feed, 2) : 'rapid').padStart(8)}`,
  ].join('\n');
  if (live.engagement) paintEngagement(op);
}

const metricText = (metric, value) => metric === 'angleDeg' ? `${trim(value, 1)}°` : `${trim(value, 3)} mm³/mm`;
const motionText = { lateral: 'Cut', plunge: 'Plunge', retract: 'Retract', ramp: 'Ramp or helix', stationary: 'Stationary' };

function stopEngagement() {
  engagementRun?.controller.abort();
  engagementRun = null;
}

function paintEngagement(op) {
  if (engagementRun?.playback !== playback || engagementRun.op !== op) {
    stopEngagement();
    playback.contact ??= new EngagementClient(stock.box, timeline);
    const run = { playback, op, client: playback.contact, controller: new AbortController(),
      trace: emptyTrace(engagementBins), pending: false, wanted: null, reading: null, error: null };
    const mode = S.job.settings.stock?.mode;
    if (mode === 'body' || mode === 'cylinder') run.unavailable = 'Stock shape unsupported';
    else if (op.axisUnsupported) run.unavailable = 'Tool axis unsupported';
    engagementRun = run;
    if (run.unavailable) run.trace.done = true;
    else scanOperation(run);
  }
  const run = engagementRun;
  const changed = run.wanted?.move !== playback.i || run.wanted.fraction !== playback.f;
  if (changed) {
    run.wanted = { move: playback.i, fraction: playback.f };
    if (!run.pending && !run.error && !run.unavailable) readEngagement(run);
  }
  const fraction = (S.sim.time - op.t0) / (op.t1 - op.t0);
  const position = Math.min(1, Math.max(0, fraction));
  live.engagement.cursor.style.left = `${position * 100}%`;
  live.engagement.range.value = Math.round(position * 1000);
  live.engagement.range.setAttribute('aria-valuetext', clock(S.sim.time - op.t0));
  paintReading(run);
  if (live.engagement.run !== run) {
    live.engagement.run = run;
    paintEngagementTrace(run);
  }
}

async function readEngagement(run) {
  run.pending = true;
  try {
    // At most one live request is in flight. Scrubbing replaces its next target.
    do {
      const position = run.wanted;
      const [result] = await run.client.samples([{ index: position.move, fraction: position.fraction }], run.controller.signal);
      if (run !== engagementRun) return;
      run.reading = { position, result };
      paintReading(run);
      if (position === run.wanted) break;
    } while (!run.controller.signal.aborted);
  } catch (error) {
    if (run === engagementRun) engagementError(run, error);
  } finally {
    run.pending = false;
  }
}

function engagementError(run, error) {
  run.error = error.message;
  run.controller.abort();
  paintReading(run);
  paintEngagementTrace(run);
}

function paintReading(run) {
  const panel = live.engagement;
  if (!panel) return;
  const reading = run.reading;
  const current = reading && (reading.position === run.wanted || S.sim.playing);
  const sample = current ? reading.result : null;
  let caption = 'Measuring…', motion = '', details = '';
  if (run.unavailable) caption = run.unavailable;
  else if (run.error) caption = 'Engagement unavailable';
  else if (sample?.status === 'transfer') caption = 'Between operations';
  else if (sample?.status === 'unsupported') caption = 'Tool geometry unavailable';
  else if (sample?.status === 'uncertain') caption = 'Remaining stock uncertain';
  else if (sample?.status === 'ok') {
    motion = motionText[sample.motion] || '';
    if (sample.motion === 'lateral' && timeline.kind[reading.position.move] === KIND.lead) motion = 'Lead move';
    if (sample.rapid) {
      caption = sample.rapidContact ? 'Rapid in stock' : 'No rapid contact sampled';
      motion = '';
    } else {
      const inCut = sample.angleDeg > 0 || sample.endContactFraction > 0;
      caption = inCut ? metricText('angleDeg', sample.angleDeg) : 'Air';
      details = `${trim(sample.axialDepthMm, 3)} mm axial · ${trim(sample.endContactFraction * 100, 1)}% end · ${metricText('sweptAreaMm2', sample.sweptAreaMm2)}`;
    }
  }
  panel.value.textContent = caption;
  panel.value.title = run.error || '';
  panel.value.classList.toggle('rapid-contact', Boolean(sample?.rapidContact));
  panel.motion.textContent = motion;
  panel.details.textContent = details;
  panel.details.hidden = !details;
}

async function scanOperation(run) {
  const positions = tracePositions(timeline, run.op.index, run.client.tools[run.op.index]);
  const signal = run.controller.signal;
  try {
    while (!signal.aborted) {
      const batch = [];
      while (batch.length < 32) {
        const next = positions.next();
        if (next.done) break;
        batch.push(next.value);
      }
      if (!batch.length) {
        run.trace.done = true;
        if (live.engagement) paintEngagementTrace(run);
        break;
      }
      const results = await run.client.samples(batch, signal);
      if (run !== engagementRun) break;
      results.forEach((result, i) => recordSample(run.trace, run.op, { result, time: batch[i].time }));
      if (live.engagement) paintEngagementTrace(run);
    }
  } catch (error) {
    if (run === engagementRun) engagementError(run, error);
  }
}

function paintEngagementTrace(run) {
  const panel = live.engagement;
  if (!panel) return;
  const metric = S.sim.engagementMetric;
  const series = run.trace[metric];
  const maximum = metric === 'angleDeg' ? 360 : series.peak?.value || 0;
  panel.scale.textContent = metric === 'angleDeg' ? '360°' : trim(maximum, 2);
  panel.status.textContent = run.unavailable ? 'Trace unavailable' : run.error ? 'Service error' : !run.trace.done ? 'Sampling…'
    : run.trace.uncertain ? 'Some samples unknown' : !series.peak ? 'No cutting samples' : '';
  panel.status.title = run.error || '';
  panel.peak.hidden = !series.peak;
  panel.peak.textContent = series.peak ? `Peak ${metricText(metric, series.peak.value)}` : '';
  panel.rapid.hidden = run.trace.rapidTime === null;
  series.bins.forEach((value, i) => {
    const height = value < 0 ? '0' : `max(1px, ${maximum > 0 ? value / maximum * 100 : 0}%)`;
    const bar = panel.bars[i];
    if (bar.style.height !== height) bar.style.height = height;
  });
}

function seekEngagement(time) {
  S.sim.playing = false;
  live.play.replaceChildren(icon('play'));
  seek(time);
}

function engagementPanel() {
  const value = h('b.num');
  const motion = h('span.faint');
  const details = h('p.engagement-details.num', { title: 'Axial contact depth, projected end contact as a share of the cutter disk, and volume removed per millimetre of tool travel' });
  const status = h('span.faint');
  const peak = h('button.num', {
    title: 'Jump to the highest sampled value for this operation',
    onClick: () => seekEngagement(engagementRun.trace[S.sim.engagementMetric].peak.time),
  });
  const rapid = h('button.rapid-contact', {
    title: 'Jump to the first sampled rapid in stock', onClick: () => seekEngagement(engagementRun.trace.rapidTime),
  }, 'Rapid in stock');
  const controls = select(S.sim.engagementMetric, [['angleDeg', 'Contact angle'], ['sweptAreaMm2', 'Removal (mm³/mm)']], (metric) => {
    S.sim.engagementMetric = metric;
    paintEngagementTrace(engagementRun);
  });
  controls.setAttribute('aria-label', 'Engagement trace metric');
  const bars = Array.from({ length: engagementBins }, () => h('i'));
  const cursor = h('i.engagement-cursor');
  const range = h('input', {
    type: 'range', min: 0, max: 1000, 'aria-label': 'Scrub engagement trace for current operation',
    onInput: (event) => {
      const op = timeline.ops[timeline.opOf[playback.i]];
      const time = op.t0 + (op.t1 - op.t0) * Number(event.target.value) / 1000;
      seekEngagement(Math.max(op.t0 + 1e-6, time));
    },
  });
  const scale = h('span.faint.num');
  live.engagement = { value, motion, details, status, peak, rapid, scale, bars, cursor, range };
  return h('section.card.engagement', { 'aria-label': 'Estimated cutter engagement' },
    h('header', {}, h('h3', {}, 'Cutter engagement'), value),
    details,
    h('div.engagement-controls', {}, controls, motion),
    h('div.engagement-plot', {},
      scale, h('span.faint.num', {}, '0'),
      h('div.engagement-track', {}, h('div.engagement-bars', { 'aria-hidden': 'true' }, bars, cursor), range)),
    h('footer', {}, status, rapid, peak));
}

function setStep(step) {
  if (step === S.step) return;
  S.step = step;
  S.sheet = false;
  S.sim.playing = false;
  if (step === 'export') preparePost();
  render();
  applyScene();
}

function seek(time) {
  S.sim.time = Math.min(Math.max(time, 0), timeline.total);
  if (S.sim.compare) { S.sim.compare = false; render(); applyScene(); }
  stepSim(0, true);
}

async function toggleCompare() {
  if (!S.sim.compare && !view.compare && S.verify?.deviationMesh) {
    await guard(async () => view.setCompare(await view.loadGlb(await api.buffer(S.verify.deviationMesh))));
  }
  S.sim.compare = !S.sim.compare && Boolean(view.compare);
  S.sim.playing = false;
  render();
  applyScene();
}

// ---------- edits ----------
async function mutate(work) {
  const jobId = S.jobId;
  const result = await guard(work);
  if (S.jobId !== jobId) return;
  if (!result) return render();
  const job = result.job || await api.job(jobId);
  if (S.jobId !== jobId || job.rev < S.job?.rev) return;
  api.setRev(job.rev);
  S.job = job;
  S.post = null;
  S.verify = null;
  S.busy = { label: 'Planning toolpaths', pct: 10 };
  if (S.selected && !findOp(S.selected)) S.selected = result.op?.id || null;
  render();
  return result;
}
const editSettings = (body) => mutate(() => api.settings(S.jobId, body));

function editorContext() {
  if (S.screen !== 'work' || S.step !== 'plan' || S.sheet || S.busy || roughing.run || !S.job || S.job.rev < observedRev) return null;
  const op = findOp(S.selected);
  if (!op) return null;
  return {jobId:S.jobId,opId:op.id,rev:S.job.rev,supported:kinds?.find(k=>k.id===op.kind)?.operationPreview === true};
}

function editOperationField(op,key,field) {
  const context = editorContext();
  if (context?.opId === op.id) editor.change(context,findOp(op.id),key,field);
}

function clearEditPlayback() {
  if (!editPlayback) return;
  view.setSim(stock?.group);
  editPlayback.stock.dispose();
  editPlayback = null;
}

function discardEditor() {
  editor.clear();
  clearEditPlayback();
  if (timeline && view?.timeline !== timeline) view.setPaths(timeline);
}

function closeEditor() {
  discardEditor();
  render();
  applyScene();
}

function editorTimeline(d) {
  if (d?.source !== 'edited' || !d.result) return timeline;
  return d.previewTimeline ??= timelineFor(d.result.job,d.result.paths,d.result.tools);
}

function editCut(d,tl) {
  const op = tl?.ops.find(o=>o.id===(d?.opId ?? S.selected));
  if (!op) return null;
  const start = op.first > 0 ? tl.tEnd[op.first-1] : 0;
  const mode = S.job.settings.stock?.mode;
  const supported = mode !== 'body' && mode !== 'cylinder' && tl.ops.slice(0,op.index+1).every(o=>!o.axisUnsupported && o.cutter);
  return {op,start,seconds:op.t1-start,supported};
}

function showEditorScene() {
  const d = editor.draft, tl = editorTimeline(d);
  if (view.timeline !== tl) view.setPaths(tl);
  if (!d.sim) { clearEditPlayback(); return false; }
  const cut = editCut(d,tl);
  if (!cut?.supported) { d.sim=d.playing=false; clearEditPlayback(); return false; }
  if (editPlayback?.timeline !== tl || editPlayback.op.id !== cut.op.id) {
    clearEditPlayback();
    const previewStock = new Stock(stock.box,stockColors(),300);
    editPlayback = {...cut,timeline:tl,stock:previewStock,player:new Playback(tl,previewStock)};
    view.setSim(previewStock.group);
  }
  view.restyle({mode:'sim',selected:d.opId,trail:true,compare:false});
  view.showCompare(false); view.setPins([]);
  paintEditPlayback();
  return true;
}

function paintEditPlayback() {
  const p=editPlayback, d=editor.draft;
  if (!p || !d?.sim) return;
  const time = Math.min(p.op.t1,p.start+Math.max(1e-8,d.fraction*p.seconds));
  p.player.seek(time);
  view.setTool(p.op.tool,p.op.stickout);
  view.poseTool(...p.player.tip,p.op.dir);
  view.setFlip(p.op.dir < 0);
  view.trail(p.op.index,p.player.i+1);
  p.stock.commit();
  view.invalidate();
  if (live.editRange) live.editRange.value = Math.round(d.fraction*1000);
  if (live.editClock) live.editClock.textContent = clock(d.fraction*p.seconds);
}

function editorUpdated(why) {
  if (!editor.matches(editorContext())) return;
  const d = editor.draft;
  if (why === 'edit') {
    const sceneChanged = editPlayback || view.timeline !== timeline;
    d.previewTimeline = null;
    clearEditPlayback();
    paintEditorDock();
    if (sceneChanged) applyScene();
    return;
  }
  if (why === 'status') { paintEditorDock(); return; }
  // Keep the user's text cursor and inspector scroll when calculated fields arrive.
  const active = document.activeElement;
  const key = active?.getAttribute('data-edit-key');
  const selection = key && active.tagName === 'INPUT' ? [active.selectionStart,active.selectionEnd] : null;
  const scroll = overlay.querySelector('.inspector .body')?.scrollTop ?? 0;
  render();
  const body = overlay.querySelector('.inspector .body');
  if (body) body.scrollTop=scroll;
  const replacement = key && overlay.querySelector(`[data-edit-key="${CSS.escape(key)}"]`);
  if (replacement) {
    replacement.focus({preventScroll:true});
    if (selection && selection[0] != null) replacement.setSelectionRange(...selection);
  }
}

async function applyEditor() {
  const context = editorContext(), patch = editor.applicable(context);
  if (!patch) return;
  const d = editor.draft, previous = d.phase;
  d.phase='applying'; d.playing=false; render();
  const result = await mutate(()=>api.editOp(context.jobId,context.opId,patch,context.rev));
  if (editor.draft !== d) return;
  if (result) closeEditor();
  else { d.phase=previous; render(); applyScene(); }
}

function paintEditorDock() {
  if (!live.editorDock) return;
  const d=editor.draft, ctx=editorContext(), op=findOp(S.selected);
  if (!op) return;
  if (live.strategyCaption) live.strategyCaption.textContent = roughingStrategyCaption(op,d);
  if (live.strategyCoverage) {
    const coverage = displayedAdaptiveCoverage(op,d);
    if (coverage !== live.coverageSource) {
      live.coverageSource = coverage;
      live.strategyCoverage.hidden = !coverage;
      live.strategyCoverage.replaceChildren(...(coverage ? [adaptiveCoveragePanel(coverage)] : []));
    }
  }
  const tl=editorTimeline(d), cut=editCut(d,tl), dirty=Boolean(d?.fields.size);
  const update = () => { paintEditorDock(); applyScene(); };
  live.editorDock.replaceChildren(editorDock(d,{
    hasCurrent:Boolean(ctx && timeline.ops.some(o=>o.id===op.id)),
    hasEdited:Boolean(d?.result?.op.enabled && d.result.op.status==='generated' && d.result.paths.some(p=>p.id===op.id && p.segs.length)),
    canSim:cut?.supported, seconds:cut?.seconds ?? 0, canApply:Boolean(editor.applicable(ctx)),
    speed:S.sim.speed,cycleSpeed:()=>{S.sim.speed=SPEEDS[(SPEEDS.indexOf(S.sim.speed)+1)%SPEEDS.length];paintEditorDock();},
    start:()=>{const current=editor.open(ctx,op);current.sim=current.playing=Boolean(cut?.supported);update();},
    source:source=>{d.source=source;d.playing=false;update();},
    play:()=>{d.sim=true;d.playing=!d.playing;if(d.fraction>=1)d.fraction=0;update();},
    seek:f=>{d.sim=true;d.playing=false;d.fraction=f;showEditorScene();
      if(live.editShowPath) live.editShowPath.hidden=false;
      if(live.editPlay){live.editPlay.title='Play cut';live.editPlay.setAttribute('aria-label','Play cut');live.editPlay.replaceChildren(icon('play'));}},
    path:()=>{d.sim=d.playing=d.resumeStock=false;update();},discard:closeEditor,retry:()=>editor.request(d),apply:applyEditor,
  }));
  live.editRange=live.editorDock.querySelector('input[type=range]');
  live.editPlay=live.editorDock.querySelector('.op-edit-transport .icon-btn');
  live.editShowPath=live.editorDock.querySelector('.op-show-path');
  live.editClock=live.editorDock.querySelector('.op-edit-transport span.num');
  live.editorDock.closest('.inspector')?.classList.toggle('editing-op',Boolean(d));
  if (live.opActions) live.opActions.hidden=dirty;
  if (live.comparePaths) live.comparePaths.disabled=dirty || !comparisonContext('fast');
  if (live.forceLimit) live.forceLimit.disabled=dirty || !comparisonContext('force');
}
async function history(action) {
  await mutate(() => api.history(S.jobId, action));
}
async function moveOp(op, delta) {
  const order = op.setup.ops.map((item) => item.id);
  const at = order.indexOf(op.id);
  if (at + delta < 0 || at + delta >= order.length) return;
  order.splice(at, 1);
  order.splice(at + delta, 0, op.id);
  await mutate(() => api.reorder(S.jobId, { setup: op.setup.id, order }));
}

// ---------- export ----------
async function preparePost() {
  if (S.post || S.posting) return;
  S.posting = true;
  S.postText = new Map();
  const base = S.job.file.name.replace(/\.[^.]+$/, '');
  const post = S.libs.posts.find((item) => item.id === S.job.settings.post) || S.libs.posts[0];
  const result = await guard(() => api.post(S.jobId, { post: post.id, split: 'perSetup', fileName: base + (post.ext || '.ngc'), options: {} }));
  S.posting = false;
  S.post = result || { failed: true, files: [], checks: [], export: { eligible: false, blockedReasons: [] } };
  S.postFile = 0;
  render();
  showFile(0);
}
async function showFile(index) {
  S.postFile = index;
  const file = S.post?.files?.[index];
  if (file && !S.postText.has(file.url)) S.postText.set(file.url, await guard(() => api.text(file.url)) || '');
  render();
}
async function download() {
  for (const file of S.post.files) {
    const text = S.postText.get(file.url) ?? await api.text(file.url);
    const link = h('a', { href: URL.createObjectURL(new Blob([text], { type: 'text/plain' })), download: file.name });
    link.click();
    URL.revokeObjectURL(link.href);
  }
}

// ---------- views ----------
function status() {
  if (S.busy) return { tone: 'busy', text: `${S.busy.label}…` };
  const readiness = S.job.readiness;
  const groups = S.verify?.problemGroups?.filter((group) => group.blocksPost || group.severity === 'error') || [];
  const count = groups.length || readiness.blockers.length;
  if (readiness.state === 'ready') return { tone: 'ok', text: 'Ready to post' };
  if (readiness.state === 'blocked') return { tone: groups.some((group) => group.severity === 'error') ? 'bad' : 'warn', text: `${count} ${count === 1 ? 'thing' : 'things'} to review` };
  return { tone: 'busy', text: 'Working…' };
}

function paintStatus() {
  if (!live.status || !S.job) return;
  if (editor.draft && !editor.matches(editorContext())) { closeEditor(); return; }
  if (roughing.run && !roughing.matches(comparisonContext())) {
    closeComparison();
    return;
  }
  if (live.comparePaths) live.comparePaths.disabled = Boolean(editor.draft?.fields.size) || !comparisonContext('fast');
  if (live.forceLimit) live.forceLimit.disabled = Boolean(editor.draft?.fields.size) || !comparisonContext('force');
  const { tone, text } = status();
  live.status.replaceChildren(h('span.dot.' + tone), text);
  live.progress.hidden = !S.busy;
  live.progress.firstChild.style.width = `${Math.max(4, S.busy?.pct || 0)}%`;
}

function topBar() {
  live.status = h('button.status', { title: 'Open the review list', onClick: () => { setStep('sim'); } });
  live.progress = h('div.progress', {}, h('i'));
  const step = (id, label) => h('button', { 'aria-current': String(S.step === id), onClick: () => setStep(id) }, label);
  return h('header.bar', {},
    h('div.bar-left', {},
      h('span.mark', {}, 'chip', h('i', {}, 'wise')),
      h('button.file', { title: 'Open another part', onClick: () => { events?.close(); S.screen = 'start'; render(); } },
        h('b', {}, S.job.file.name), h('span.faint', {}, 'Open…')),
    ),
    h('nav.steps', {}, step('plan', 'Plan'), step('sim', 'Simulate'), step('export', 'Export')),
    h('div.bar-right', {},
      live.status,
      h('button.icon-btn', { title: 'Undo', onClick: () => history('undo') }, icon('undo')),
      h('button.icon-btn', { title: 'Redo', onClick: () => history('redo') }, icon('redo')),
      h('button.icon-btn', { title: 'Light or dark', onClick: toggleTheme }, icon('sun')),
    ),
    live.progress,
  );
}

function toggleTheme() {
  S.theme = S.theme === 'light' ? 'dark' : 'light';
  localStorage.setItem('chipwise-theme', S.theme);
  document.documentElement.dataset.theme = S.theme;
  view?.setTheme(themes[S.theme]);
  stock?.setColors(stockColors());
  editPlayback?.stock.setColors(stockColors());
  view && (view.toolKey = null);
  if (S.screen === 'work') { render(); applyScene(); }
}

function sidePanel() {
  const { settings, file } = S.job;
  const size = view.box.getSize(new THREE.Vector3());
  live.rows = new Map();
  const row = (op) => {
    const flag = !op.enabled ? ['', 'off'] : op.status !== 'generated' ? ['warn', sentence(op.status.replace(/([A-Z])/g, ' $1').toLowerCase())]
      : op.edited ? ['edit', 'Edited'] : null;
    const node = h('button.op', {
      class: op.enabled ? '' : 'off', 'aria-selected': String(S.step === 'plan' && S.selected === op.id), title: op.reason || '',
      onClick: () => {
        if (S.step === 'sim') {
          const item = timeline.ops.find((entry) => entry.id === op.id);
          if (item) seek(item.t0 + 0.001);
          return;
        }
        if (S.step === 'export') S.step = 'plan';
        S.selected = S.selected === op.id ? null : op.id;
        S.sheet = false;
        render();
        applyScene();
      },
    },
      h('i.tick'), h('span.name', {}, op.name), h('span.t.num', {}, clock(op.time)),
      h('span.tool', {}, op.toolDescription || 'No tool'),
      flag && flag[1] !== 'off' ? h('span.flag.' + flag[0], {}, flag[1]) : null,
    );
    live.rows.set(op.id, node);
    return node;
  };
  return h('aside.side', {},
    h('button.job', { onClick: () => { S.sheet = !S.sheet; render(); } },
      h('div.row', {}, h('h2', {}, nameOf(S.libs.materials, settings.material)), h('span.edit', {}, 'Job setup')),
      h('p', {}, `Stock ${trim(size.x, 1)} × ${trim(size.y, 1)} × ${trim(size.z, 1)} mm`),
      h('p', {}, `${nameOf(S.libs.machines, settings.machine?.profileId)} · ${settings.wcs}`),
    ),
    h('div.ops', {}, S.job.setups.map((setup, index) => [
      h('div.setup-head', {}, h('h3', {}, `Setup ${index + 1} · ${setup.name}`), h('span.num.faint', {}, clock(setup.time))),
      setup.ops.map((op) => row({ ...op, setup })),
    ])),
    h('div.side-foot', {}, h('span', {}, `${allOps().length} operations`), h('b', {}, duration(totalTime()))),
  );
}

function fieldRow(op, key, param, editable) {
  const kind = kinds.find((item) => item.id === op.kind);
  const roughingStrategy = key === 'strategy' && kind?.nativeKind === 'roughing';
  const label = roughingStrategy ? 'Path strategy' : labelFor(key);
  const options = key === 'strategy' ? kind?.strategies?.map((item) => [item.value, item.label])
    : key === 'finishStrategy' ? ['parallel', 'waterline', 'scallop'].map((value) => [value, sentence(value)])
      : choices[key]?.map((value) => [value, sentence(value.replace(/([A-Z])/g, ' $1').toLowerCase())]);
  const fieldKey=`params.${key}`;
  const pending=editor.draft?.fields.get(fieldKey);
  const commit = (value,raw,error) => editOperationField(op,fieldKey,{value,raw,error});
  const common = {disabled:!editable,'aria-label':label,'data-edit-key':fieldKey};
  const overridden = param.source === 'override';
  let control;
  if (typeof param.value === 'boolean') {
    control = h('select', { ...common, onChange: (event) => commit(event.target.value === 'true') },
      h('option', { value: 'true', selected: param.value }, 'Yes'), h('option', { value: 'false', selected: !param.value }, 'No'));
  } else if (options) {
    const selected = roughingStrategy ? requestedRoughingStrategy(op) : param.value;
    control = h('select', { ...common, 'aria-describedby':roughingStrategy ? 'op-strategy-caption' : null,
      onChange: (event) => commit(event.target.value) },
      options.map(([value, name]) => h('option', { value, selected: value === selected }, name)));
  } else {
    const numeric = typeof param.value === 'number';
    control = [
      h('input', {
        ...common,class: (param.valid === false || pending?.error ? 'invalid ' : '') + (param.unit ? '' : 'nounit'),
        value:pending?.raw ?? (numeric ? trim(param.value, 3) : param.value ?? ''),inputMode: numeric ? 'decimal' : 'text',
        onFocus: () => { S.why = key; paintWhy(op); },
        onInput: (event) => {
          const raw=event.target.value;
          const value = numeric ? Number(raw) : raw;
          const error=numeric && (!raw.trim() || !Number.isFinite(value)) ? `Enter a number for ${labelFor(key)}.` : null;
          event.target.classList.toggle('invalid',Boolean(error));
          commit(value,raw,error);
        },
        onKeydown: (event) => { if (event.key === 'Enter') event.target.blur(); },
      }),
      param.unit ? h('span.unit', {}, param.unit) : null,
    ];
  }
  return h('div.field', {},
    h('label', {}, label, overridden ? h('span.pip', { title: 'You changed this' }) : null,
      overridden ? h('button.reset', { disabled:common.disabled, onClick: () => editOperationField(op,fieldKey,{reset:true}) }, 'Reset') : null),
    h('div.box', {}, control),
    roughingStrategy ? live.strategyCaption = h('p.strategy-caption', {id:'op-strategy-caption','aria-live':'polite'}) : null,
    roughingStrategy ? live.strategyCoverage = h('div.strategy-coverage', {hidden:true}) : null,
  );
}

function paintWhy(op) {
  if (!live.why) return;
  const param = op.params[S.why];
  const text = param?.message || param?.reason || param?.explanations?.[0]?.text
    || (param?.source === 'calc' ? 'Calculated from the tool, material and machine.' : param?.source === 'job' ? 'Follows the job setup.' : '');
  live.why.hidden = !text;
  live.why.className = 'why' + (param?.valid === false ? ' bad' : '');
  live.why.textContent = text ? `${labelFor(S.why)}: ${text}` : '';
}

const PRIMARY = ['rpm', 'feed', 'plunge', 'stepdown', 'stepover'];
const HIDDEN = new Set(['coolant', 'material', 'wcs', 'rigidTap']);

function comparisonContext(goal = roughing.run?.goal ?? 'fast') {
  if (S.screen !== 'work' || S.step !== 'plan' || S.sheet || S.busy || !S.job || S.job.rev < observedRev) return null;
  const op = findOp(S.selected);
  if (!canCompareRoughing(op, kinds?.find(item => item.id === op?.kind), goal)) return null;
  return { jobId: S.jobId, opId: op.id, rev: S.job.rev };
}

function closeComparison() {
  roughing.close();
  render();
  applyScene();
}

function openForceInput(draft = '') {
  const context = comparisonContext('force');
  if (!context) return;
  roughing.editLimit(context, draft);
  render();
  overlay.querySelector('#rough-force-limit')?.focus();
}

async function compareRoughing(goal = 'fast', limit = null) {
  const context = comparisonContext(goal);
  if (!context) return;
  if (roughing.restore(context, goal, limit)) { render(); return; }
  const run = roughing.start(context, goal, limit);
  render();
  const stopProgress = watchForceProgress(run, signal => api.roughingProgress(run.jobId, run.opId, run.rev, signal, limit),
    progress => { if (roughing.run === run) live.paintForceProgress?.(progress); });
  try {
    const result = await api.roughingOptions(run.jobId, run.opId, run.rev, run.abort.signal, limit);
    if (!roughing.matches(comparisonContext()) || roughing.run !== run) return;
    roughing.finish(run, result);
  } catch (error) {
    if (roughing.run !== run || run.abort.signal.aborted) return;
    if (error.status === 409) {
      roughing.close();
      await refresh();
      toast('The plan changed. Compare the paths again on the new revision.');
      return;
    }
    run.phase = 'failed';
    run.error = sentence(error.message);
  } finally {
    stopProgress?.();
  }
  render();
}

async function applyRoughing() {
  const change = roughing.applicable(comparisonContext());
  if (!change) return;
  const run = roughing.run;
  run.phase = 'applying';
  render();
  const result = await mutate(() => api.editOp(change.jobId, change.opId, change.patch, change.rev));
  if (roughing.run === run) {
    if (result) roughing.close();
    else run.phase = 'ready';
    render();
  }
}

function comparePanel(op) {
  const run = roughing.run;
  const selected = run.selected;
  const kind = kinds.find(item => item.id === op.kind);
  const selectPath = option => { run.selected = option; render(); };
  return roughingPanel(op, run, {
    forceSupported: canCompareRoughing(op,kind,'force'), regularSupported:canCompareRoughing(op,kind),
    bindProgress: paint => { live.paintForceProgress = paint; },
    close: closeComparison, retry: () => compareRoughing(run.goal, run.maxCuttingForceN), choose: selectPath,
    witness: point => { if (roughing.run === run && run.selected === selected) view?.setRoughingWitness(point); },
    objective: goal => {
      if (goal === run.goal) return;
      if (goal === 'force' && roughing.forceResult) compareRoughing(goal, roughing.forceResult.maxCuttingForceN);
      else if (goal === 'force') openForceInput(String(op.maxCuttingForceN ?? ''));
      else if (run.picks) { roughing.setObjective(goal); render(); }
      else if (run.goal !== 'force' && run.phase === 'loading') { run.goal = goal; render(); }
      else compareRoughing(goal);
    },
    schedule: limit => compareRoughing('force', limit),
    editLimit: (draft, caret) => {
      const context = comparisonContext();
      if (!context || roughing.run !== run) return;
      const alreadyEditing = run.phase === 'input';
      roughing.editLimit(context, draft);
      if (!alreadyEditing) {
        render();
        const input = overlay.querySelector('#rough-force-limit');
        input?.focus();
        if (caret != null) input?.setSelectionRange(caret, caret);
      }
    },
    alternative: option => { run.alternative = option; selectPath(option); },
    apply: applyRoughing, canApply: Boolean(roughing.applicable(comparisonContext())),
  });
}

function inspector(op) {
  op = operationDraftView(op,editor.draft);
  const locked = !editorContext() || editor.draft?.phase === 'applying';
  const kind = kinds.find((item) => item.id === op.kind);
  const comparePaths = canCompareRoughing(op,kind), forceAvailable = canCompareRoughing(op,kind,'force');
  const editable = new Set(kind?.editableParams || PRIMARY);
  const entries = Object.entries(op.params).filter(([key]) => !HIDDEN.has(key));
  const primary = kind?.nativeKind === 'roughing' ? ['strategy', ...PRIMARY] : PRIMARY;
  const main = primary.filter((key) => op.params[key] && editable.has(key));
  const more = entries.filter(([key]) => !primary.includes(key) && editable.has(key));
  const facts = entries.filter(([key]) => !editable.has(key) && !primary.includes(key));
  const read = op.readouts || {};
  live.why = h('p.why', { hidden: true });
  const groups = new Map();
  for (const tool of S.libs.tools) {
    const group = sentence((tool.type || 'tool').replace(/_/g, ' ')) + 's';
    groups.set(group, [...(groups.get(group) || []), tool]);
  }
  const node = h('section.card.inspector', {},
    h('header', {},
      h('input', { value: op.name, 'aria-label': 'Operation name','data-edit-key':'name',disabled:locked,
        onInput: e => editOperationField(op,'name',{value:e.target.value,raw:e.target.value,
          error:!e.target.value.trim() || e.target.value.length>160 ? 'Use a name from 1 to 160 characters.' : null}),
        onKeydown: (event) => { if (event.key === 'Enter') event.target.blur(); } }),
      h('button.icon-btn', { title: 'Close', onClick: () => { S.selected = null; render(); applyScene(); } }, icon('close')),
    ),
    h('div.body', {},
      comparePaths || forceAvailable ? h('div.rough-entry-actions', {}, comparePaths ? live.comparePaths = h('button.btn.compare-paths', {
        disabled: !comparisonContext('fast'), onClick: () => compareRoughing(),
      }, 'Compare roughing paths') : null, forceAvailable ? live.forceLimit = h('button.btn', {
        disabled: !comparisonContext('force'), onClick: () => refusedForceLimit(op) ? compareRoughing('force',op.maxCuttingForceN) : openForceInput(String(op.maxCuttingForceN ?? '')),
      }, refusedForceLimit(op) ? 'Recompare force limit' : op.maxCuttingForceN != null ? 'Edit force limit' : 'Force limit') : null) : null,
      op.maxCuttingForceN != null ? h('div.rough-applied', {},
        h('span', {}, `Force limit · ${op.maxCuttingForceN} N`,
          Number.isFinite(op.forceLimit?.peakN) ? h('small', {}, `Native replay ${trim(op.forceLimit.peakN, 2)} N`) : null),
        h('button.btn.quiet', { disabled:locked, onClick: () => editOperationField(op,'maxCuttingForceN',{value:null}) }, 'Clear limit')) : null,
      op.status !== 'generated' || op.reason ? h('p.why.warn', { style: { marginTop: '12px' } }, sentence(op.reason || `This operation is ${op.status}.`)) : null,
      h('div.sect', {},
        h('h4', {}, 'Tool'),
        h('div.field.wide', { style: { gridTemplateColumns: '1fr' } }, h('select', { disabled:locked, 'aria-label':'Tool','data-edit-key':'toolId',onChange: e=>editOperationField(op,'toolId',{value:e.target.value}) },
          [...groups].map(([group, tools]) => h('optgroup', { label: group },
            tools.map((tool) => h('option', { value: tool.id, selected: tool.id === op.toolId }, `T${tool.number} · ${tool.description || tool.name}`)))))),
      ),
      h('div.sect', {},
        h('h4', {}, 'Cutting'),
        main.map((key) => fieldRow(op, key, op.params[key], !locked)),
        live.why,
        read.chipLoad != null ? h('div.readout', {},
          h('div', {}, h('b', {}, trim(read.chipLoad, 3)), h('span', {}, 'mm/tooth')),
          h('div', {}, h('b', {}, trim(read.surfaceSpeed, 0)), h('span', {}, 'm/min')),
          h('div', {}, h('b', {}, `${trim(read.powerKw, 2)} kW`), h('span', {}, `${trim(read.powerPct, 0)}% load`),
            h('div.load', {}, h('i', { class: read.powerPct > 90 ? 'hot' : '', style: { width: `${Math.min(100, read.powerPct || 0)}%` } }))),
        ) : null,
        op.calculationNotes?.length ? h('p.faint', { style: { marginTop: '8px', fontSize: '12px' } }, op.calculationNotes[0]) : null,
      ),
      more.length || facts.length ? h('details.more', { open: S.moreOpen, onToggle: (event) => { S.moreOpen = event.target.open; } },
        h('summary', {}, `More settings (${more.length})`),
        more.map(([key, param]) => fieldRow(op, key, param, !locked)),
      ) : null,
    ),
    live.editorDock=h('div.op-edit-footer'),
    live.opActions=h('footer', {},
      h('button.btn.quiet', { title: 'Move earlier', onClick: () => moveOp(op, -1) }, '↑'),
      h('button.btn.quiet', { title: 'Move later', onClick: () => moveOp(op, 1) }, '↓'),
      h('span.spacer'),
      h('button.btn.quiet', { disabled:locked,onClick: () => editOperationField(op,'enabled',{value:!op.enabled}) }, op.enabled ? 'Skip' : 'Include'),
      h('button.btn.quiet', { onClick: () => mutate(() => api.duplicateOp(S.jobId, op.id)) }, 'Duplicate'),
      h('button.btn.quiet.danger', { onClick: () => { S.selected = null; mutate(() => api.deleteOp(S.jobId, op.id)); } }, 'Delete'),
    ),
  );
  paintEditorDock();
  return node;
}

function select(value, options, onChange) {
  return h('select', { onChange: (event) => onChange(event.target.value) },
    options.map((option) => {
      const [id, label] = Array.isArray(option) ? option : [option, option];
      return h('option', { value: id, selected: id === value }, label);
    }));
}

function sheet() {
  const s = S.job.settings;
  const number = (value, onChange) => h('input', { value: trim(value, 3), inputMode: 'decimal', onChange: (event) => { const v = Number(event.target.value); if (Number.isFinite(v)) onChange(v); } });
  const field = (label, control) => h('div.field', {}, h('label', {}, label), h('div.box', {}, control));
  const groups = new Map();
  for (const material of S.libs.materials) groups.set(material.group, [...(groups.get(material.group) || []), material]);
  const allowance = typeof s.prefs?.finishAllowance === 'object' ? s.prefs.finishAllowance : { walls: s.prefs?.finishAllowance, floors: s.prefs?.finishAllowance };
  const size = view.box.getSize(new THREE.Vector3());
  return h('section.sheet', {},
    h('header', {}, h('h2', {}, 'Job setup'), h('button.icon-btn', { title: 'Close', onClick: () => { S.sheet = false; render(); } }, icon('close'))),
    h('div.body', {},
      h('div.sect', {}, h('h4', {}, 'Material and machine'),
        field('Material', h('select', { onChange: (event) => editSettings({ material: event.target.value }) },
          [...groups].map(([group, list]) => h('optgroup', { label: group }, list.map((item) => h('option', { value: item.id, selected: item.id === s.material }, item.name)))))),
        field('Machine', select(s.machine?.profileId, S.libs.machines.map((item) => [item.id, item.name]), (value) => editSettings({ machine: { profileId: value } }))),
        field('Coolant', select(s.coolant, [['auto', `Automatic (${s.coolantStatus?.value || 'off'})`], ['flood', 'Flood'], ['mist', 'Mist'], ['air', 'Air'], ['off', 'Off']], (value) => editSettings({ coolant: value }))),
      ),
      h('div.sect', {}, h('h4', {}, 'Stock'),
        s.stock?.mode === 'offset' ? h('div.trio', {},
          h('div', {}, h('label', {}, 'Sides, mm'), number(s.stock.sides, (v) => editSettings({ stock: { sides: v } }))),
          h('div', {}, h('label', {}, 'Top, mm'), number(s.stock.top, (v) => editSettings({ stock: { top: v } }))),
          h('div', {}, h('label', {}, 'Bottom, mm'), number(s.stock.bottom, (v) => editSettings({ stock: { bottom: v } }))),
        ) : h('p.muted', {}, `Stock is set as a ${s.stock?.mode}.`),
        h('p.result', {}, `Extra material around a ${S.job.file.size.map((v) => trim(v, 1)).join(' × ')} mm part gives ${trim(size.x, 1)} × ${trim(size.y, 1)} × ${trim(size.z, 1)} mm stock.`),
      ),
      h('div.sect', {}, h('h4', {}, 'Work zero'),
        field('Offset', select(s.wcs, ['G54', 'G55', 'G56', 'G57', 'G58', 'G59'], (value) => editSettings({ wcs: value }))),
        s.origin?.custom ? null : [
          field('X zero', select(s.origin?.x, [['min', 'Left edge'], ['center', 'Centre'], ['max', 'Right edge']], (value) => editSettings({ origin: { x: value } }))),
          field('Y zero', select(s.origin?.y, [['min', 'Front edge'], ['center', 'Centre'], ['max', 'Back edge']], (value) => editSettings({ origin: { y: value } }))),
          field('Z zero', select(s.origin?.z, [['stockTop', 'Top of stock'], ['partTop', 'Top of part'], ['bottom', 'Bottom']], (value) => editSettings({ origin: { z: value } }))),
        ],
      ),
      h('div.sect', {}, h('h4', {}, 'Finishing'),
        field('Leave on walls', number(allowance.walls, (v) => editSettings({ prefs: { finishAllowance: { ...allowance, walls: v } } }))),
        field('Leave on floors', number(allowance.floors, (v) => editSettings({ prefs: { finishAllowance: { ...allowance, floors: v } } }))),
        field('Direction', select(s.prefs?.cutDirection, [['climb', 'Climb'], ['conventional', 'Conventional']], (value) => editSettings({ prefs: { cutDirection: value } }))),
        field('Deburr edges', select(String(Boolean(s.prefs?.autoChamfer)), [['false', 'No'], ['true', 'Yes']], (value) => editSettings({ prefs: { autoChamfer: value === 'true' } }))),
      ),
    ),
  );
}

function viewBar() {
  const pressed = (on) => String(Boolean(on));
  const sim = S.step === 'sim';
  return h('div.viewbar', { style: sim ? { bottom: '92px' } : null },
    h('div.seg', {}, ['iso', 'top', 'front', 'right'].map((name) => h('button', { onClick: () => view.view(name) }, sentence(name)))),
    sim ? h('div.seg', {},
      h('button', { 'aria-pressed': pressed(S.sim.trail && !S.sim.compare), onClick: () => { S.sim.trail = !S.sim.trail; render(); applyScene(); } }, 'Path'),
      h('button', {
        'aria-pressed': pressed(S.sim.engagement && !S.sim.compare), onClick: () => {
          S.sim.engagement = !S.sim.engagement || S.sim.compare;
          S.sim.compare = false;
          render();
          applyScene();
        },
      }, 'Engagement'),
      S.verify?.deviationMesh ? h('button', { 'aria-pressed': pressed(S.sim.compare), title: 'Colour the finished stock by how far it is from the part', onClick: toggleCompare }, 'Compare to part') : null,
    ) : h('div.seg', {},
      h('button', { 'aria-pressed': pressed(S.allPaths), title: 'Show every operation\'s toolpath at once', onClick: () => { S.allPaths = !S.allPaths; render(); applyScene(); } }, 'All toolpaths')),
  );
}

function review() {
  const groups = S.verify?.problemGroups || [];
  const setupName = (id) => S.job.setups.find((setup) => setup.id === id)?.name.replace(/\s*\(.*/, '') || id;
  const extra = S.job.readiness.blockers.filter((blocker) => blocker.target?.problem == null);
  const notes = S.job.readiness.notes || [];
  const clear = !groups.length && !extra.length;
  return h('section.card.review', {},
    h('header', {}, h('h3', {}, S.busy ? 'Checking…' : clear ? 'Nothing to review' : 'To review'),
      !S.busy && !clear ? h('span.faint', {}, `${groups.length + extra.length}`) : null),
    h('div.body', {},
      clear && !S.busy ? h('p.allclear', {}, 'The simulated part matches the model with no collisions or gouges.') : null,
      groups.map((group) => {
        const first = group.locations?.[0] || {};
        const blocking = group.blocksPost || group.severity === 'error';
        return h('button.finding', {
          onClick: () => { S.focus = S.focus === group.id ? null : group.id; applyScene(); if (S.focus != null && first.xyz) view.lookAt(first.xyz); },
        },
          h('span.dot.' + (group.severity === 'error' ? 'bad' : blocking ? 'warn' : '')),
          h('b', {}, problemTitle[group.kind] || sentence(group.kind)), h('span.n', {}, group.count === 1 ? '1 spot' : `${group.count} spots`),
          h('p', {}, `${setupName(group.setup)} setup${first.nearestOp ? `, near “${first.nearestOp.name}”` : ''}`),
          group.kind === 'left' && blocking ? h('p', {}, h('a', {
            href: '#', onClick: (event) => { event.preventDefault(); event.stopPropagation(); mutateAccept(first.problem); },
          }, 'Accept as intended')) : null,
        );
      }),
      extra.map((blocker) => h('button.finding', { onClick: () => { if (blocker.target?.op) { S.step = 'plan'; S.selected = blocker.target.op; render(); applyScene(); } } },
        h('span.dot.warn'), h('b', {}, sentence(blocker.kind)), h('span.n'), h('p', {}, blocker.text))),
      notes.length ? h('details.more', { style: { padding: '0 8px' } },
        h('summary', {}, `${notes.reduce((sum, note) => sum + (note.count || 1), 0)} notes`),
        notes.flatMap((note) => note.targets?.some((target) => target.text) ? note.targets.map((target) => target.text) : [note.detail || note.text])
          .map((text) => h('p.muted', { style: { padding: '4px 0', fontSize: '12px' } }, text))) : null,
    ),
  );
}

async function mutateAccept(problem) {
  const result = await guard(() => api.accept(S.jobId, problem));
  if (!result) return;
  S.job = result.job || S.job;
  api.setRev(S.job.rev);
  S.verify = await api.verification(S.jobId);
  S.post = null;
  render();
}

function transport() {
  const total = timeline.total || 1;
  live.head = h('i.head');
  live.clock = h('span.clock.num');
  live.title = h('b');
  live.tool = h('span.faint');
  live.op = -1;
  live.bands = [];
  const bands = timeline.ops.map((op, index) => {
    const fill = h('u');
    live.bands.push(fill);
    const flipGap = index > 0 && timeline.ops[index - 1].dir !== op.dir ? 3 : 0;
    return h('i', { title: `${op.n} · ${op.name}`, style: { position: 'absolute', left: `calc(${op.t0 / total * 100}% + ${flipGap}px)`, width: `max(1px, calc(${(op.t1 - op.t0) / total * 100}% - ${1 + flipGap}px))` } }, fill);
  });
  const track = h('div.track', {}, h('div.bands', {}, bands), live.head);
  const at = (event) => {
    const rect = track.getBoundingClientRect();
    seek((event.clientX - rect.left) / rect.width * total);
  };
  track.addEventListener('pointerdown', (event) => { track.setPointerCapture(event.pointerId); S.sim.playing = false; live.play.replaceChildren(icon('play')); at(event); });
  track.addEventListener('pointermove', (event) => { if (track.hasPointerCapture(event.pointerId)) at(event); });
  live.play = h('button.play', { title: 'Play or pause (space)', onClick: togglePlay }, icon(S.sim.playing ? 'pause' : 'play'));
  return h('section.card.transport', {},
    live.play,
    h('div.now', {}, live.title, live.tool, h('span.spacer'), live.clock),
    h('div.seg.speed', {}, SPEEDS.map((speed) => h('button', { 'aria-pressed': String(S.sim.speed === speed), onClick: () => { S.sim.speed = speed; render(); } }, `${speed}×`))),
    track,
  );
}

function togglePlay() {
  if (!timeline) return;
  if (S.sim.compare) { S.sim.compare = false; applyScene(); }
  if (!S.sim.playing && S.sim.time >= timeline.total - 0.01) S.sim.time = 0;
  S.sim.playing = !S.sim.playing;
  render();
}

function exportPage() {
  const post = S.post;
  const waiting = !post || (S.busy && !S.busy.verify);
  const eligible = post?.export?.eligible;
  const file = post?.files?.[S.postFile];
  const text = file ? S.postText.get(file.url) : null;
  const sections = (post?.sections || []).filter((section) => !file || section.file === file.name);
  const starts = new Map(sections.map((section) => [section.startLine, findOp(section.op)]));
  const reasons = [...new Set(post?.export?.blockedReasons || [])];
  const passes = [...new Map((post?.checks || []).map((check) => [check.text.replace(/\d+/g, '#') + check.status, check])).values()];
  const check = (state, title, detail) => h('div.check.' + state, {}, icon(state === 'pass' ? 'check' : state === 'fail' ? 'alert' : 'info'), h('div', {}, title, detail ? h('small', {}, detail) : null));
  let code;
  if (text) {
    const lines = text.split('\n');
    code = h('pre', {}, lines.map((line, index) => h('span', { class: starts.has(index + 1) ? 'sec' : line.trimStart().startsWith('(') || line.trimStart().startsWith(';') ? 'c' : '' }, line || ' ')));
  }
  return h('section.export', {},
    h('div.left', {},
      h('h2', {}, waiting ? 'Preparing the program…' : eligible ? 'Ready to run' : 'Not ready to run yet'),
      h('p.lede', {}, waiting ? 'Planning and checks need to finish first.'
        : `${post.files.length} ${post.files.length === 1 ? 'program' : 'programs'}, ${allOps().filter((op) => op.enabled).length} operations, about ${duration(totalTime())} of cutting.`),
      waiting ? null : h('div.checks', {},
        reasons.map((reason) => {
          const group = S.verify?.problemGroups?.find((item) => item.text === reason);
          const where = S.job.setups.find((setup) => setup.id === group?.setup)?.name.replace(/\s*\(.*/, '').toLowerCase();
          return check('fail', group ? `${problemTitle[group.kind] || sentence(group.kind)}${where ? `, ${where} setup` : ''}` : reason, 'Open Simulate to look at it, then fix or accept it.');
        }),
        S.job.readiness.blockers.filter((blocker) => !reasons.includes(blocker.text)).map((blocker) => check('fail', blocker.text)),
        passes.map((item) => check(item.status, item.text.replace(/\d+ motion blocks/, 'every motion block'))),
        (post.export?.limitations || []).map((item) => check('info', 'Before you press cycle start', item)),
      ),
      waiting ? null : h('div.actions', {},
        h('button.btn.primary.big', { disabled: !eligible, onClick: download }, post.files.length > 1 ? `Download ${post.files.length} programs` : 'Download G-code'),
        h('a.btn.big', { href: api.sheetUrl(S.jobId, 'html'), target: '_blank', style: { display: 'inline-flex', alignItems: 'center', textDecoration: 'none' } }, 'Setup sheet'),
        !eligible && reasons.length ? h('button.btn.big.quiet', { onClick: () => setStep('sim') }, 'Review in Simulate') : null,
      ),
    ),
    h('div.code', {},
      h('header', {},
        post?.files?.length ? h('div.seg', {}, post.files.map((item, index) => h('button', { 'aria-pressed': String(index === S.postFile), onClick: () => showFile(index) }, item.name))) : h('span.muted', {}, 'G-code'),
        h('span.spacer'), file ? h('span.faint.num', {}, `${file.lines.toLocaleString()} lines`) : null),
      code || h('pre', {}, h('span.c', {}, waiting ? 'Waiting for the plan…' : 'Loading…')),
    ),
  );
}

function startScreen() {
  const input = h('input', { type: 'file', accept: '.step,.stp', hidden: true, onChange: (event) => event.target.files[0] && open(event.target.files[0]) });
  const drop = h('button.drop', {
    onClick: () => input.click(),
    onDragover: (event) => { event.preventDefault(); drop.classList.add('over'); },
    onDragleave: () => drop.classList.remove('over'),
    onDrop: (event) => { event.preventDefault(); const file = event.dataTransfer.files[0]; if (file) open(file); },
  }, h('b', {}, 'Drop a STEP file here'), h('span.muted', {}, 'or click to choose one. Chipwise plans the toolpaths, you review and adjust.'));
  const sample = (id, title, text) => h('button.sample', { onClick: () => open(id) }, h('b', {}, title), h('span', {}, text));
  return h('main.start', {}, h('div.start-inner', {},
    h('h1', {}, 'chip', h('i', {}, 'wise')),
    h('p.lede', {}, 'From a STEP file to checked G-code.'),
    drop, input,
    h('div.samples', {},
      sample('bracket', 'Bracket', 'Shoulders, a slot and tapped holes'),
      sample('manifold', 'Manifold', 'Pockets and ports, two setups'),
      sample('mold', 'Mold', 'Sculpted 3D cavity')),
    kinds?.some(supportsRoughingComparison)
      ? h('p.guided-demo-link', {}, h('a', { href: '?sample=bracket&roughing=1' }, 'Try guided roughing'),
        kinds.some(supportsForceLimit) ? h('a', { href: '?sample=bracket&force=250' }, 'Try a force limit') : null) : null,
    S.error ? h('p.err', {}, S.error) : null,
    S.job ? h('p', { style: { marginTop: '14px' } }, h('a', { href: '#', onClick: (event) => { event.preventDefault(); S.screen = 'work'; listen(); render(); } }, `Back to ${S.job.file.name}`)) : null,
  ));
}

function render() {
  document.documentElement.dataset.theme = S.theme;
  live = { rows: live.rows };
  if (editor.draft && !editor.matches(editorContext())) discardEditor();
  if (roughing.run && !roughing.matches(comparisonContext())) roughing.close();
  const option = roughing.run?.selected ?? null;
  if (previewedOption !== option) {
    const run = roughing.run;
    const point = run?.goal === 'force'
      ? (option?.forceLimit?.limitN === run.maxCuttingForceN ? peakReplay(option.forceLimit)?.peakPoint : null)
      : option?.score?.peakPoint;
    view?.setRoughingPreview(option?.preview ?? null, point ?? option?.slotting?.longestPoint);
    previewedOption = option;
  } else if (roughing.run?.goal === 'force') view?.setRoughingWitness();
  const showEngagement = S.screen === 'work' && S.step === 'sim' && S.sim.engagement && !S.sim.compare && playback;
  if (!showEngagement) stopEngagement();
  if (S.screen === 'start') return app.replaceChildren(startScreen());
  if (S.screen === 'loading') {
    return app.replaceChildren(h('main.start', {}, h('div.loading', {},
      h('b', {}, `${S.busy?.label || 'Working'}…`), h('div.rail', {}, h('i', { style: { width: `${Math.max(4, S.busy?.pct || 0)}%` } })))));
  }
  const op = S.step === 'plan' ? findOp(S.selected) : null;
  overlay.replaceChildren(...[
    viewBar(),
    S.step === 'plan' && op ? (roughing.run ? comparePanel(op) : inspector(op)) : null,
    S.step === 'plan' && !op && !S.sheet ? h('p.hint', {}, 'Pick an operation to see its toolpath and settings.') : null,
    S.step === 'sim' ? [h('pre.hud.num', {}, ''), review(), transport()] : null,
    showEngagement ? engagementPanel() : null,
    S.step === 'sim' && S.sim.compare ? h('p.legend', {}, h('i'), 'Blue is material still on the part after every operation.') : null,
  ].flat().filter(Boolean));
  if (S.step === 'sim') live.hud = overlay.querySelector('.hud');
  const work = h('div.work', {}, sidePanel(), stage, S.sheet ? sheet() : null, S.step === 'export' ? exportPage() : null,
    S.toast ? h('div.toast', {}, S.toast) : null);
  app.replaceChildren(topBar(), work);
  paintStatus();
  if (S.step === 'sim' && playback) stepSim(0, true);
  if (editor.draft) applyScene();
  view.invalidate();
}

addEventListener('keydown', (event) => {
  if (S.screen === 'work' && editor.draft && editor.draft.phase !== 'applying') {
    if (event.key === 'Escape') {event.preventDefault();closeEditor();return;}
    if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {event.preventDefault();applyEditor();return;}
    if (editor.draft.fields.size && (event.ctrlKey || event.metaKey) && event.key==='z' && !/INPUT|TEXTAREA/.test(event.target.tagName)) {
      event.preventDefault(); return;
    }
  }
  if (S.screen !== 'work' || /INPUT|SELECT|TEXTAREA/.test(event.target.tagName)) return;
  if (event.key === 'Escape' && roughing.run) { closeComparison(); return; }
  if (event.key === 'Escape') { S.sheet = false; S.selected = null; render(); applyScene(); }
  if ((event.metaKey || event.ctrlKey) && event.key === 'z') { event.preventDefault(); history(event.shiftKey ? 'redo' : 'undo'); }
  if (S.step !== 'sim') return;
  if (event.key === ' ' && !event.target.closest('.engagement button')) { event.preventDefault(); togglePlay(); }
  if (event.key === 'ArrowRight') seek(S.sim.time + timeline.total / 200);
  if (event.key === 'ArrowLeft') seek(S.sim.time - timeline.total / 200);
});

window.chipwise = { S, open, setStep, seek, get view() { return view; }, get timeline() { return timeline; } };
render();
const launch = new URLSearchParams(location.search);
if (launch.get('job')) open(null, guidedLaunch(launch), launch.get('job'));
else if (launch.get('sample')) open(launch.get('sample'), guidedLaunch(launch));
else loadKinds().then(() => { if (S.screen === 'start') render(); }).catch(() => {});
