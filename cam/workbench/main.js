// The viewport workbench. Wires the six contracts (manifest, document,
// proposals, scene, timeline, status) to the panes around one 3D viewport.
import { api, ApiError } from './api.js';
import { $, $$, h, set, template } from './format.js';
import { Manifest } from './contracts/manifest.js';
import { buildDocument, findEntity } from './contracts/document.js';
import { Timeline, loadSimulations } from './contracts/timeline.js';
import { pill, rechecking, subscribe } from './contracts/status.js';
import { changeKind, featureTargets, machineFeature, machinedBy, withTarget, withoutTarget } from './contracts/proposals.js';
import { Viewport } from './view/viewport.js';
import { Tree } from './ui/tree.js';
import { Inspector, featureLabel } from './ui/inspector.js';
import { adderHtml } from './ui/adder.js';
import { itemsAfter } from './ui/items.js';
import { setupSettingsBody } from './contracts/setup.js';
import { Scrubber } from './ui/scrubber.js';
import { Card, OPTION_ICON, optionButton } from './ui/card.js';
import { downloads, issuesMenu, postMenu, setSheetUrl } from './ui/menus.js';
import { Shop } from './ui/shop.js';
import { widgetOf } from './ui/fields.js';
import { compound } from './ui/compound.js';

const SAMPLES = [['bracket','Bracket'],['manifold','Manifold'],['mold','Mold']];
const STORE = 'chipwise.workbench.job';

const S = {
  manifest:null, jobId:null, job:null, doc:null,
  features:new Map(), sims:new Map(), volumes:new Map(),
  timeline:new Timeline(), t:0, playing:false,
  selected:null, current:null, hover:null, card:null,
  sceneKey:null, planKey:null, controller:null,
  phase:null, offline:null, post:{}, firstPlan:true,
  gen:null,     // the revision being planned: {rev, paths:Map(op → path), guess, scale}
  anchor:null,  // where the playhead should be: {op, f}, kept across new timelines
  focus:null,   // the one setup being worked in, or null for the whole job
};

const viewport = new Viewport($('#gl'), $('#cube'));
const tree = new Tree($('#left'), {onSelect:select, onReorder:(setup, order) =>
  enqueue('Reorder toolpaths', (id) => api.reorder(id, {setup, order})),
  onSetup:showSetup,
  onAdd:openAdder,
  onFocus:(id) => setFocus(S.focus === id ? null : id)});
const inspector = new Inspector($('#right'), {onEdit:edit, onAction:action, onFeature:(id) => openFeature(featureById(id))});
const scrubber = new Scrubber($('#bar'), {onSeek:(t) => { S.playing = false; S.firstPlan = false; closeCard(); viewport.undive(); seek(t); }, onPlay:togglePlay});
const card = new Card($('#card'), viewport, {onPick:cardPick});
setSheetUrl((job, params) => api.sheetUrl(job.jobId, 'html', params));

// ---------- toast ----------

function toast(text, bad = false, ms = 4500) {
  const el = $('#toast');
  el.className = 'pane' + (bad ? ' bad' : '');
  el.innerHTML = h(text);
  el.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { el.hidden = true; }, ms);
}

// ---------- opening jobs ----------

async function boot() {
  try {
    S.manifest = await Manifest.load();
    shop = makeShop(S.manifest);
    loadShop();
  } catch (error) {
    S.offline = error.message;
    renderStatus();
    return;
  }
  renderLayers();
  $('#samples').innerHTML = SAMPLES.map(([id, label]) => `<button class="btn" data-sample="${id}">${label}</button>`).join('');
  const fromHash = new URLSearchParams(location.hash.slice(1)).get('job');
  let stored = null;
  try { stored = sessionStorage.getItem(STORE); } catch { /* storage unavailable */ }
  const id = fromHash || stored;
  if (id) {
    try { await attach(id); return; } catch { /* fall through to the start screen */ }
  }
  showStart();
}

function showStart(note = '') {
  $('#start').hidden = false;
  $('#start-note').textContent = note;
  $('#progress').hidden = true;
}

async function create(input) {
  $('#progress').hidden = false;
  $('#progress i').style.width = '15%';
  $('#start-note').textContent = typeof input === 'string' ? 'Opening the sample…' : `Reading ${input.name}…`;
  try {
    const created = await api.create(input);
    await attach(created.jobId);
  } catch (error) {
    showStart(error.message);
  }
}

async function attach(id) {
  const job = await api.job(id);
  S.unsubscribe?.();
  Object.assign(S, {jobId:id, job:null, sceneKey:null, planKey:null, firstPlan:true, selected:null, current:null, t:0, post:{},
    gen:null, anchor:null, focus:null, progress:null});
  S.features.clear(); S.sims.clear(); S.volumes.clear();
  viewport.clearSetups();
  try { sessionStorage.setItem(STORE, id); } catch { /* storage unavailable */ }
  history.replaceState(null, '', `#job=${encodeURIComponent(id)}`);
  $('#start').hidden = true;
  S.unsubscribe = subscribe(api.events(id), onEvent);
  apply(job);
}

let refreshTimer = 0;
function refreshSoon(ms = 120) {
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(refresh, ms);
}

async function refresh() {
  if (!S.jobId) return;
  try {
    apply(await api.job(S.jobId));
    S.offline = null;
  } catch (error) {
    S.offline = error.status ? null : error.message;
    renderStatus();
  }
}

function onEvent(event) {
  if (event.type === 'phase') { S.phase = event; track(event); renderStatus(); }
  if (event.type === 'built') void built(event);
  if (event.type === 'verify' && event.pct >= 100) S.issues = null;
  if (event.type === 'rev' || event.type === 'verify' && event.pct >= 100) refreshSoon();
  if (event.type === 'verify') renderStatus();
}

// ---------- planning progress ----------

// The planner announces each toolpath as it starts it, in cutting order, so
// the one before it has finished. A new revision or pass starts over.
function track(event) {
  if (event.phase !== 'planning' || typeof event.op !== 'string') return;
  let p = S.progress;
  if (!p || p.rev !== event.rev || p.pass !== event.pass) p = S.progress = {rev:event.rev, pass:event.pass, done:new Set()};
  beginGen(event.rev);
  if (p.current && p.current !== event.op) p.done.add(p.current);
  Object.assign(p, {current:event.op, index:event.done, total:event.total});
  renderTree();
  showWorking();
}

// Where each toolpath is while the plan is being made: done, current or queued.
function planning() {
  const job = S.job;
  if (!job) return null;
  // Progress for a newer revision than the snapshot means an edit is being planned.
  const p = S.progress?.rev >= job.rev ? S.progress : null;
  if (!p && job.planRevision === job.rev && !job.planning) return null;
  const order = [...S.doc.ops.keys()];
  const at = p?.current ? order.indexOf(p.current) : -1;
  const state = new Map();
  order.forEach((id, i) => state.set(id, p?.done.has(id) || (at >= 0 && i < at) ? 'built' : id === p?.current ? 'calc' : 'queued'));
  return {state, current:p?.current ?? null, index:p?.index ?? 0, total:p?.total ?? order.length};
}

// ---------- toolpaths as they are made ----------

// A new plan has started: playback stops, the old paths go, and each
// toolpath joins the sim as soon as the planner has it. The rest of the job
// waits behind a fence on the scrubber until it is made.
function beginGen(rev) {
  if (!S.doc || S.gen?.rev >= rev) return;
  // Old times keep the clock steady: a toolpath not made yet keeps its old
  // length, and a made one is timed like its old self was.
  const guess = new Map(), scale = new Map();
  for (const span of S.timeline.spans) {
    const d = span.t1 - span.t0;
    guess.set(span.op, d);
    const est = pathSeconds(span.op);
    if (!span.pending && est > 0) scale.set(span.op, d/est);
    else if (S.gen?.scale.has(span.op)) scale.set(span.op, S.gen.scale.get(span.op));
  }
  S.gen = {rev, paths:new Map(), placed:new Set(), guess, scale};
  S.playing = false;
  S.planKey = null;
  S.controller?.abort();
  for (const id of viewport.setups.keys()) { viewport.setPaths(id, []); viewport.setStale(id); }
  rebuildTimeline();
  void builtSoFar(rev);
}

// Toolpaths made before this page heard about the plan.
async function builtSoFar(rev) {
  try {
    const ops = await api.built(S.jobId, rev);
    for (const op of ops) addBuilt(rev, op);
    rebuildTimeline();
  } catch { /* the plan moved on */ }
}

async function built(event) {
  if (!S.doc) return;
  if (!(S.gen?.rev >= event.rev)) beginGen(event.rev);
  if (S.gen?.rev !== event.rev) return;
  try {
    const [op] = await api.built(S.jobId, event.rev, event.op);
    if (op && addBuilt(event.rev, op)) rebuildTimeline();
  } catch { /* the plan moved on or was published */ }
}

function addBuilt(rev, op) {
  if (S.gen?.rev !== rev) return false;
  S.gen.paths.set(op.id, op);
  S.gen.placed.delete(op.id);
  return placeBuilt();
}

// Puts made toolpaths on their setups. A toolpath the snapshot does not know
// yet (just added) waits for the next snapshot.
function placeBuilt() {
  let any = false;
  for (const [id, op] of S.gen?.paths ?? []) {
    const setup = S.doc?.opSetup.get(id);
    if (S.gen.placed.has(id) || !setup) continue;
    viewport.putPath(setup, op);
    S.gen.placed.add(id);
    any = true;
  }
  return any;
}

function pathSeconds(id) {
  return viewport.setups.get(S.doc?.opSetup.get(id))?.paths.seconds(id) ?? 0;
}

// How the clock times the setups still being planned.
function genPreview() {
  const gen = S.gen, plan = planning();
  const pending = new Set();
  if (plan) for (const [id, state] of plan.state) if (state !== 'built' && !gen.paths.has(id)) pending.add(id);
  return {
    pending,
    seconds:(id) => pathSeconds(id) * (gen.scale.get(id) ?? 1),
    guess:(op) => gen.guess.get(op.id) ?? op.playbackTime ?? 20,
  };
}

function showWorking() {
  const op = S.doc?.ops.get(planning()?.current);
  viewport.setWorking(op && S.doc.opSetup.get(op.id) === viewport.active ? targetFaces(op) : []);
}

// ---------- applying a snapshot ----------

function apply(job) {
  if (!job || (S.job && job.jobId === S.job.jobId && job.rev < S.job.rev)) return;
  S.job = job;
  if (job.planRevision === job.rev && !job.planning && !(S.progress?.rev > job.rev)) S.progress = null;
  api.setRevision(job.jobId, job.rev);
  S.doc = buildDocument(S.manifest, job);
  if (S.focus && !job.setups.some((s) => s.id === S.focus)) { S.focus = null; $('#scope').hidden = true; }
  if (S.gen && placeBuilt()) rebuildTimeline();
  $('#file').textContent = job.file?.name ?? 'Chipwise';
  document.title = `${job.file?.name ?? 'Chipwise'} · Chipwise`;
  $('#undo').disabled = !job.history?.undo;
  $('#redo').disabled = !job.history?.redo;
  $('#undo').title = job.history?.undo ? `Undo ${job.history.undo}` : 'Undo';
  $('#redo').title = job.history?.redo ? `Redo ${job.history.redo}` : 'Redo';
  if (!S.sims.size) rebuildTimeline();
  renderTree();
  renderInspector();
  renderStatus();
  shop?.update(job);
  if (!$('#menu').hidden && S.menu) renderMenu();
  loadGeometry(job);
  const planned = job.planRevision === job.rev && !job.planning;
  if (planned) loadPlan(job);
  else if (job.planning) beginGen(job.rev);
  showWorking();
}

// Part, fixtures and features only change when setups do.
async function loadGeometry(job) {
  const key = JSON.stringify(job.setups.map((s) => [s.id, s.frame, s.stockBounds, s.fixtures, s.wcs]));
  if (key === S.sceneKey) return;
  S.sceneKey = key;
  viewport.clearSetups(job.setups.map((s) => s.id));
  for (const setup of job.setups) viewport.placeSetup(setup.id, setup);
  const rev = job.rev;
  await Promise.all(job.setups.map(async (setup) => {
    try {
      const [part, fixtures, features] = await Promise.all([
        api.mesh(job.jobId, 'part', setup.id), api.mesh(job.jobId, 'fixtures', setup.id).catch(() => null),
        api.features(job.jobId, setup.id)]);
      if (S.job?.jobId !== job.jobId) return;
      await viewport.setPart(setup.id, part);
      if (fixtures) await viewport.setFixtures(setup.id, fixtures);
      S.features.set(setup.id, features);
    } catch (error) {
      if (error.status !== 409 && error.status !== 425) console.warn('geometry', setup.id, error);
    }
  }));
  if (S.firstView !== job.jobId) { S.firstView = job.jobId; viewport.home(false); }
  viewport.layoutMachine();
  if (S.job?.rev === rev) renderInspector();
}

async function loadPlan(job) {
  if (S.gen?.rev > job.rev) return;
  const key = `${job.jobId}:${job.rev}`;
  if (key === S.planKey) return;
  S.planKey = key;
  S.controller?.abort();
  const controller = S.controller = new AbortController();
  const {signal} = controller;
  const setups = job.setups.map((s) => s.id);
  await Promise.all(setups.map(async (id) => {
    try {
      const ops = await api.toolpaths(job.jobId, id, job.rev, signal);
      if (!signal.aborted) viewport.setPaths(id, ops);
    } catch (error) { if (!signal.aborted && error.status !== 409) console.warn('toolpaths', id, error); }
  }));
  if (signal.aborted) return;
  rebuildTimeline();
  const volumes = new Map();
  await loadSimulations(api.simUrl.bind(null, job.jobId), job.rev, setups,
    (id, timeline) => {
      if (signal.aborted) return;
      S.sims.set(id, {timeline, rev:job.rev});
      viewport.setTimeline(id, timeline);
      rebuildTimeline();
    },
    async (id, metadata, decoded) => {
      if (signal.aborted || !viewport.canRenderVolume) return;
      await viewport.setVolume(id, metadata, decoded, signal);
      volumes.set(id, viewport.setups.get(id).volume);
      S.volumes = volumes;
      rebuildTimeline();
    }, signal);
  if (!signal.aborted && S.gen?.rev <= job.rev) {
    S.gen = null;
    // A setup with nothing to simulate has no new timeline to end its wait.
    for (const id of setups) if (!S.sims.has(id) || S.sims.get(id).rev !== job.rev) viewport.setTimeline(id, null);
    rebuildTimeline();
  }
}

function rebuildTimeline() {
  const doc = S.doc;
  if (!doc) return;
  const sims = new Map([...S.sims].filter(([, v]) => v.rev === S.job.rev && !(v.rev < S.gen?.rev)));
  const preview = S.gen ? genPreview() : null;
  const timeline = Timeline.fromDocument(doc, sims, {preview, only:S.focus});
  if (S.volumes.size && !S.gen) timeline.measure(S.volumes);
  S.timeline = timeline;
  for (const setup of timeline.setups) {
    const layer = viewport.setups.get(setup.id)?.paths;
    layer?.setTimes(new Map(timeline.spans.filter((s) => s.setup === setup.id).map((s) => [s.op, {t0:s.local0, t1:s.local1}])));
  }
  scrubber.build(timeline, doc.ops);
  if (S.firstPlan && timeline.total > 0 && sims.size) {
    // Open mid-job, so the first view shows stock, part and a toolpath at once.
    S.firstPlan = false;
    const span = timeline.spans[Math.min(timeline.spans.length-1, Math.floor(timeline.spans.length*.35))];
    S.selected ??= span.op;
    seek(span.t0 + (span.t1-span.t0)*.45);
    renderInspector();
    return;
  }
  // A toolpath just added plays from its start once it has time on the clock.
  const fresh = S.fresh && timeline.span(S.fresh);
  if (fresh && !fresh.pending && (sims.size || S.gen)) {
    S.fresh = null;
    seek(fresh.t0 + (fresh.t1-fresh.t0)*.5);
    return;
  }
  // The playhead stays on the same toolpath, the same way through, however
  // the clock was laid out again.
  const a = S.anchor && timeline.span(S.anchor.op);
  seek(a ? a.t0 + (a.t1-a.t0)*S.anchor.f : Math.min(S.t, timeline.total), true);
}

// ---------- the clock ----------

// Moves the playhead, never past toolpaths still being made. `keep` is for a
// playhead that only follows a new clock: it may wait on a toolpath still
// being made, so the view stays where it was, and the remembered place stays.
function seek(t, keep = false) {
  const tl = S.timeline;
  S.t = Math.max(0, Math.min(keep ? tl.total : tl.limit, t));
  const at = tl.at(S.t);
  const previous = S.current;
  if (at) {
    S.current = at.span.op;
    viewport.setPlayhead(at.setup, at.local, at.span.op);
    if (!keep) S.anchor = {op:at.span.op, f:Math.max(0, Math.min(1, (S.t-at.span.t0)/Math.max(1e-9, at.span.t1-at.span.t0)))};
  }
  const op = S.doc?.ops.get(S.current);
  const waiting = at?.span.pending ? at.span : tl.fence != null && S.t >= tl.limit - 1e-3 ? tl.spans.find((s) => s.pending) : null;
  const next = waiting && S.doc?.ops.get(waiting.op);
  scrubber.sync(S.t, {label:next ? `Making ${next.n} · ${next.name}…` : op ? `${op.n} · ${op.name}` : '', playing:S.playing});
  if (S.current !== previous) {
    const selectedIsOp = !S.selected || S.doc?.ops.has(S.selected);
    if (selectedIsOp && S.selected) S.selected = S.current;
    renderTree();
    if (selectedIsOp && S.selected) renderInspector();
  }
}

// Playback speed, a multiple of real machine time: at 1× every move takes as
// long as it will on the machine, from its feed or rapid. Remembered per browser.
const SPEEDS = [.1, .25, .5, 1, 2, 5, 10, 20, 50, 100];
const SPEED_KEY = 'chipwise.workbench.rate';
$('#speed').innerHTML = SPEEDS.map((v) => `<option value="${v}">${v}×</option>`).join('');
function setSpeed(value) {
  S.speed = SPEEDS.includes(value) ? value : 1;
  $('#speed').value = String(S.speed);
  $('#slower').disabled = S.speed === SPEEDS[0];
  $('#faster').disabled = S.speed === SPEEDS.at(-1);
  try { localStorage.setItem(SPEED_KEY, String(S.speed)); } catch { /* storage unavailable */ }
}
function stepSpeed(dir) {
  const k = SPEEDS.indexOf(S.speed);
  setSpeed(SPEEDS[Math.max(0, Math.min(SPEEDS.length-1, k+dir))]);
}
$('#slower').addEventListener('click', () => stepSpeed(-1));
$('#faster').addEventListener('click', () => stepSpeed(1));
$('#speed').addEventListener('change', (e) => { setSpeed(Number(e.target.value)); e.target.blur(); });
try { setSpeed(Number(localStorage.getItem(SPEED_KEY)) || 1); } catch { setSpeed(1); }

function togglePlay() {
  const tl = S.timeline;
  if (!tl.total) return;
  S.firstPlan = false;
  if (!S.playing && S.t >= tl.total-1e-6) seek(0);
  S.playing = !S.playing;
  closeCard();
  viewport.undive();
  seek(S.t, S.t > tl.limit);
}

viewport.addEventListener('tick', ({detail:{dt}}) => {
  if (!S.playing) return;
  // The machine waits while the part turns over to the next setup.
  if (viewport.transition) return;
  const at = S.timeline.at(S.t);
  if (!at) { S.playing = false; return; }
  // Waiting on a toolpath still being made: hold until it is.
  if (S.t > S.timeline.limit) return;
  const span = at.span;
  let t = S.t + dt*S.speed;
  if (t >= span.t1 && at.index < S.timeline.spans.length-1) t = Math.max(t, S.timeline.spans[at.index+1].t0);
  // At the fence playback waits for the next toolpath, then carries on.
  if (S.timeline.fence != null) t = Math.min(t, S.timeline.limit);
  else if (t >= S.timeline.total) { t = S.timeline.total; S.playing = false; }
  seek(t);
});

// ---------- selection ----------

function select(id) {
  closeCard();
  S.adding = null;
  if (S.picking !== id) S.picking = null;
  S.selected = id;
  const op = S.doc.ops.get(id);
  const home = op ? S.doc.opSetup.get(id) : /^(setup|fixture):/.test(id ?? '') ? id.split(':')[1] : null;
  if (S.focus && home && home !== S.focus) setFocus(home);
  if (op) {
    S.playing = false;
    const span = S.timeline.span(id);
    if (span) seek(span.t0);
    else {
      const setup = S.doc.opSetup.get(id);
      if (setup !== viewport.active) viewport.activate(setup, true);
    }
    const faces = targetFaces(op);
    viewport.dive(faces);
  } else {
    viewport.undive();
    const entity = findEntity(S.doc, id);
    if (entity?.type === 'fixture' || entity?.type === 'setup') showSetup(id.split(':')[1]);
  }
  renderTree();
  renderInspector();
}

function targetFaces(op) {
  const setup = S.doc.opSetup.get(op.id);
  const features = S.features.get(setup) ?? [];
  const byId = new Map(features.map((f) => [f.id, f]));
  const faces = new Set(op.targets?.faces ?? []);
  for (const id of op.targets?.features ?? []) for (const f of byId.get(id)?.faces ?? []) faces.add(f);
  return [...faces];
}

function renderTree() {
  if (!S.doc) return;
  const done = new Set();
  for (const s of S.timeline.spans) if (s.t1 <= S.t + 1e-6) done.add(s.op);
  tree.render(S.doc, {selected:S.selected, current:S.selected && !S.doc.ops.has(S.selected) ? null : S.current, done, total:S.timeline.total,
    planning:planning(), focus:S.focus});
}

// ---------- adding a toolpath ----------

function leaveAdding() {
  if (S.picking) { S.picking = null; renderInspector(); return true; }
  if (!S.adding) return false;
  S.adding = null;
  S.selected = null;
  viewport.setHighlight([]);
  renderTree();
  renderInspector();
  // The filter it was typed in is closed away; keys go back to the view.
  if (document.activeElement?.closest('#right')) viewport.canvas.focus({preventScroll:true});
  return true;
}

// "Add a toolpath" takes over the settings pane for one setup.
function openAdder(setupId) {
  closeCard();
  if (S.focus && setupId !== S.focus) setFocus(setupId);
  S.picking = null;
  S.adding = setupId;
  S.addFilter = '';
  S.selected = `add:${setupId}`;
  showSetup(setupId);
  renderTree();
  renderInspector();
  $('#kindfilter')?.focus({preventScroll:true});
}

function renderAdder() {
  const setup = S.job.setups.find((x) => x.id === S.adding);
  if (!setup) { S.adding = null; inspector.close(); return; }
  const index = S.job.setups.indexOf(setup);
  inspector.target = {type:'adder', id:S.selected};
  inspector.title(`Add a toolpath · Setup ${index + 1}`);
  inspector.render(adderHtml({manifest:S.manifest, job:S.job, setup, features:S.features.get(setup.id), filter:S.addFilter}));
  inspector.open();
}

// Adds a toolpath to the setup: aimed at a feature, or empty, in which case
// clicks on the part then add what it should cut.
function addToSetup(setup, kind, feature) {
  closeCard();
  S.adding = null;
  const body = {kind, setup};
  if (feature) body.targets = featureTargets(S.manifest, feature);
  enqueue(`Add ${S.manifest.kindLabel(kind)}`, async (id) => {
    const result = await api.commands(id, [{action:'add', body}]);
    const added = result?.op?.id;
    if (added) { S.selected = added; S.fresh = added; S.picking = feature ? null : added; }
    return result;
  });
}

// A setup's keep-out items: each change rewrites the job's fixture items.
function changeItems(el, change) {
  const target = inspector.target;
  if (target?.type !== 'setup') return;
  const setup = target.entity.record;
  const {items, error} = itemsAfter(S.job.fixtures?.items, setup, change);
  if (error) { toast(error, true); el?.focus(); return; }
  const body = {...structuredClone(S.job.fixtures ?? {}), items};
  enqueue(change.op === 'add' ? 'Add a keep-out block' : change.op === 'remove' ? 'Remove a keep-out block' : 'Change a keep-out block',
    (id) => api.fixtures(id, body));
}
$('#rbody').addEventListener('change', (e) => {
  const part = e.target.dataset.itemPart;
  if (part) changeItems(e.target, {id:e.target.closest('[data-item]').dataset.item, part, value:e.target.value});
});
$('#rbody').addEventListener('click', (e) => {
  const b = e.target.closest('[data-item-op]');
  if (b) changeItems(null, {op:b.dataset.itemOp, id:b.closest('[data-item]')?.dataset.item});
});

$('#addbtn').addEventListener('click', () => {
  if (S.job) openAdder(S.focus ?? viewport.active ?? S.job.setups[0]?.id);
});

// ---------- working in one setup ----------

// Locks the workbench onto one setup: only it plays, the add button and the
// part add toolpaths to it, and the tree sets the other setups back.
function setFocus(id) {
  S.focus = id && S.job?.setups.some((s) => s.id === id) ? id : null;
  const setup = S.job?.setups.find((s) => s.id === S.focus);
  $('#scope').hidden = !setup;
  if (setup) $('#scope span').textContent = `Setup ${S.job.setups.indexOf(setup)+1} only`;
  if (S.focus) {
    S.playing = false;
    if (S.adding && S.adding !== S.focus) S.adding = S.focus;
    if (S.anchor && S.doc?.opSetup.get(S.anchor.op) !== S.focus) S.anchor = null;
  }
  rebuildTimeline();
  if (S.focus && !S.anchor) {
    const span = S.timeline.spans[0];
    if (span) seek(span.t0); else viewport.activate(S.focus, true);
  }
  renderTree();
  renderInspector();
}
$('#unscope').addEventListener('click', () => setFocus(null));

$('#rbody').addEventListener('click', (e) => {
  const b = e.target.closest('[data-add-kind]');
  if (!b || !S.adding || b.disabled) return;
  const feature = b.dataset.addFeature ? featureById(b.dataset.addFeature) : null;
  addToSetup(S.adding, b.dataset.addKind, feature);
});
$('#rbody').addEventListener('input', (e) => {
  if (e.target.id !== 'kindfilter' || !S.adding) return;
  S.addFilter = e.target.value;
  const at = e.target.selectionStart;
  renderAdder();
  const input = $('#kindfilter');
  input?.focus({preventScroll:true});
  input?.setSelectionRange(at, at);
});
$('#rbody').addEventListener('keydown', (e) => {
  if (e.target.id !== 'kindfilter') return;
  if (e.key === 'Enter') $('#rbody .kinds [data-add-kind]:not(:disabled)')?.click();
  if (e.key === 'Escape') leaveAdding();
});
// Pointing at a feature row shows that feature on the part.
$('#rbody').addEventListener('pointerover', (e) => {
  if (!S.adding) return;
  const row = e.target.closest('[data-add-feature]');
  viewport.setHighlight(row ? featureById(row.dataset.addFeature)?.faces ?? [] : []);
});

function renderInspector() {
  if (S.adding && S.doc) return renderAdder();
  if (!S.doc || !S.selected) { inspector.close(); return; }
  const op = S.doc.ops.get(S.selected);
  const ctx = {manifest:S.manifest, job:S.job, features:S.features.get(S.doc.opSetup.get(S.selected) ?? viewport.active),
    picking:S.picking === S.selected, focus:S.focus};
  if (op) return inspector.showOp(ctx, op);
  const entity = findEntity(S.doc, S.selected);
  if (entity) inspector.showEntity(ctx, entity);
  else inspector.close();
}

// ---------- status ----------

function renderStatus() {
  const p = pill(S.job, {offline:S.offline, planning:Boolean(planning())});
  const el = $('#status');
  el.className = p.tone;
  let text = p.text;
  const plan = p.tone === 'busy' && planning();
  if (plan?.current) text = `Planning ${Math.min(plan.index + 1, plan.total)} of ${plan.total} · ${S.doc.ops.get(plan.current)?.name ?? 'toolpath'}`;
  else if (p.tone === 'busy' && S.phase?.rev === S.job?.rev && S.phase.pct != null) text += ` · ${Math.round(S.phase.pct)}%`;
  el.lastElementChild.textContent = text;
  S.pill = p;
  $('#recheck').hidden = !rechecking(S.job);
}

$('#status').addEventListener('click', () => {
  const p = S.pill;
  if (!p) return;
  if (p.retry) { void api.verify(S.jobId).then(refreshSoon); return; }
  if (!S.job) { showStart(); return; }
  S.menu === 'issues' ? closeMenu() : openMenu('issues');
});

async function loadIssues() {
  if (!S.jobId) return;
  const rev = S.job?.rev;
  S.issues = {...S.issues, loading:true};
  try {
    const result = await api.issues(S.jobId);
    if (S.job?.rev !== rev) return;
    S.issues = {issues:result.issues, rev:result.rev};
  } catch (error) {
    S.issues = {issues:[], error:error.message};
  }
  if (S.menu === 'issues') renderMenu();
}

// Turns the view to a setup: the playhead moves to its first toolpath, so
// playback does not turn the view straight back.
function showSetup(setupId) {
  if (viewport.active === setupId) return;
  const span = S.timeline.spans.find((s) => s.setup === setupId);
  if (span) seek(span.t0);
  else viewport.activate(setupId, true);
}

// Selects what an issue is about and marks where it is on the part.
function showIssue(issue) {
  closeMenu();
  const t = {...(issue.target ?? {})};
  if (!t.op && issue.op?.id) t.op = issue.op.id;
  if (!t.setup && issue.setup?.id) t.setup = issue.setup.id;
  if (t.op && S.doc.ops.has(t.op)) select(t.op);
  else if (t.entity) select(t.entity);
  else if (t.setup) select(`setup:${t.setup}`);
  const at = issue.at;
  if (at?.xyz) {
    if (at.setup && at.setup !== viewport.active) viewport.activate(at.setup, true);
    viewport.setMarker(at.xyz);
  } else viewport.setMarker(null);
}

// ---------- edits ----------

let queue = Promise.resolve();
function enqueue(label, run) {
  queue = queue.then(async () => {
    try {
      // An edit that aims at features needs the last plan; while one is being
      // made the server says "too early", so wait for it and send again.
      let result;
      for (let attempt = 0; ; attempt++) {
        try { result = await run(S.jobId); break; } catch (error) {
          if (error.status !== 425 || attempt >= 3) throw error;
          await planSettled();
        }
      }
      if (result?.job) apply(result.job);
      else refreshSoon(0);
      return result;
    } catch (error) {
      if (error.status === 409) { await refresh(); toast('The job changed. Showing the latest version.'); }
      else if (error.status === 425) { refreshSoon(400); toast('Still planning. Try again in a moment.'); }
      else { toast(error.message || `${label} failed`, true); refreshSoon(0); }
    }
  });
  return queue;
}

// Resolves once the server has published a plan for the job's revision.
async function planSettled(limit = 180000) {
  const until = Date.now() + limit;
  while (Date.now() < until) {
    await new Promise((resolve) => setTimeout(resolve, 400));
    const job = await api.job(S.jobId).catch(() => null);
    if (job) apply(job);
    if (job && job.planRevision === job.rev && !job.planning) return;
  }
}

function edit(target, field, value, reset) {
  if (!field) return;
  if (target.type === 'toolpath') {
    const op = target.op;
    let body;
    if (widgetOf(field) === 'tool') body = {toolId:value};
    else if (reset || value?.source === 'calc') body = {reset:[field.key]};
    else body = {params:{[field.key]:value}};
    enqueue(`Change ${field.label}`, (id) => api.editOp(id, op.id, body));
    return;
  }
  const write = field.write;
  if (!write) return;
  const clear = reset || value?.source === 'calc';
  if (write.route === 'command' && target.type === 'setup') {
    const setup = target.entity.record;
    enqueue(`Change ${field.label}`, (id) => api.commands(id, [{action:write.action, target:setup.id,
      body:setupSettingsBody(setup, write.path, clear ? null : value)}]));
    return;
  }
  if (write.route === 'settings') {
    enqueue(`Change ${field.label}`, (id) => api.settings(id, set({}, write.path, clear ? null : value)));
  } else if (write.route === 'fixtures') {
    const body = structuredClone(S.job.fixtures ?? {items:[]});
    if (clear) {
      const keys = write.path.split('.');
      const parent = keys.slice(0,-1).reduce((o, k) => o?.[k], body);
      if (parent) delete parent[keys.at(-1)];
    } else set(body, write.path, value);
    enqueue(`Change ${field.label}`, (id) => api.fixtures(id, body));
  }
}

function action(target, name, data) {
  if (target.type === 'setup') return setupAction(target.entity.record, name, data);
  if (target.type !== 'toolpath') return;
  const op = target.op;
  if (name === 'pick-done') { S.picking = null; renderInspector(); return; }
  if (name === 'change-kind') {
    if (!data.kind || data.kind === op.kind) return;
    const setup = S.doc.opSetup.get(op.id);
    const {commands, kept, reset, dropped} = changeKind(S.manifest, setup, op, data.kind, S.features.get(setup));
    const to = S.manifest.kindLabel(data.kind);
    enqueue(`Change to ${to}`, async (id) => {
      const result = await api.commands(id, commands);
      const added = result?.op?.id;
      if (added) { S.selected = added; S.fresh = added; }
      toast(`Now ${to}.${kept.length ? ` Kept ${list(kept)}.` : ''}${dropped.length ? ` ${to} doesn't cut ${list(dropped)}, so it leaves them out.` : ''}${reset.length ? ` Back to defaults: ${list(reset)}.` : ''} Undo takes it back.`, false, 8000);
      return result;
    });
    return;
  }
  if (name === 'toggle') enqueue('Switch', (id) => api.editOp(id, op.id, {enabled:op.enabled === false}));
  else if (name === 'duplicate') enqueue('Duplicate', async (id) => {
    const result = await api.duplicateOp(id, op.id);
    if (result?.op) S.selected = result.op.id ?? result.op;
    return result;
  });
  else if (name === 'delete') {
    S.selected = null;
    enqueue('Delete', (id) => api.deleteOp(id, op.id));
  } else if (name === 'untarget') {
    let targets = op.targets;
    for (const fid of data.ids.split(' ')) {
      const feature = featureById(fid);
      if (feature) targets = withoutTarget(S.manifest, targets, feature);
    }
    enqueue('Change what it cuts', (id) => api.editOp(id, op.id, {targets}));
  } else if (name === 'shop-tool') {
    closeCard();
    shop?.update(S.job);
    shop?.show(S.manifest.data.shop?.find((s) => s.rack)?.id, op.toolId);
  } else if (name === 'patch') {
    const patch = op.refusal?.actions?.[Number(data.index)]?.patch;
    if (patch) enqueue(op.refusal.actions[Number(data.index)].label, (id) => api.editOp(id, op.id, patch));
  }
}

const list = (items) => items.length > 1 ? `${items.slice(0, -1).join(', ')} and ${items.at(-1)}` : items[0];

function setupAction(setup, name, data) {
  if (name === 'open-adder') { openAdder(setup.id); return; }
  if (name === 'focus') { setFocus(S.focus === setup.id ? null : setup.id); return; }
  if (name === 'add-kind') {
    enqueue(`Add ${S.manifest.kindLabel(data.kind)}`, async (id) => {
      const result = await api.commands(id, [{action:'add', body:{kind:data.kind, setup:setup.id}}]);
      if (result?.op?.id) { S.selected = result.op.id; S.fresh = result.op.id; }
      return result;
    });
  } else if (name === 'restore') {
    enqueue('Restore suggested toolpaths', (id) => api.suggest(id, {setup:setup.id, keepEdited:true}));
  } else if (name === 'add-setup') {
    enqueue('Add a setup', async (id) => {
      const create = S.manifest.entity('setup').create;
      const result = await api.commands(id, [{action:create.route, body:{[create.field]:data.value}}]);
      const added = result?.results?.[0]?.setupId ?? result?.setup?.id;
      if (added) S.selected = `setup:${added}`;
      return result;
    });
  }
}

$('#undo').addEventListener('click', () => enqueue('Undo', (id) => api.history(id, 'undo')));
$('#redo').addEventListener('click', () => enqueue('Redo', (id) => api.history(id, 'redo')));
$('#rfold').addEventListener('click', () => {
  const folded = $('#right').classList.toggle('fold');
  $('#rfold').setAttribute('aria-expanded', String(!folded));
});

// ---------- the part: hover, lens and the feature card ----------

function featureAt(hit) {
  const features = S.features.get(viewport.active) ?? [];
  if (!hit?.face) return null;
  const owners = features.filter((f) => f.faces?.includes(hit.face));
  const generic = (f) => S.manifest.feature(f.kind)?.generic ? 1 : 0;
  owners.sort((a, b) => generic(a) - generic(b) || (a.faces.length - b.faces.length));
  return owners[0] ?? null;
}

function featureById(id) {
  for (const list of S.features.values()) {
    const f = list.find((x) => x.id === id);
    if (f) return f;
  }
  return null;
}

viewport.addEventListener('hover', ({detail}) => {
  const lens = $('#lens');
  if (!detail || card.open) {
    lens.hidden = true;
    if (S.hover) { S.hover = null; viewport.setHighlight(S.card?.faces ?? []); }
    return;
  }
  const hit = viewport.pick(detail.x, detail.y);
  const feature = featureAt(hit);
  if (feature?.id !== S.hover?.id) {
    S.hover = feature;
    viewport.setHighlight(S.card?.faces ?? [], viewport.layers.lens ? [] : feature?.faces ?? []);
    viewport.canvas.style.cursor = feature ? 'pointer' : 'grab';
  }
  const left = hit && viewport.layers.lens && viewport.layers.stock ? viewport.stockLeft(hit.point, hit.normal) : null;
  if (left == null) { lens.hidden = true; return; }
  const r = viewport.canvas.getBoundingClientRect();
  lens.hidden = false;
  lens.className = left > .05 ? 'left' : '';
  lens.innerHTML = left > .05 ? `<b>${left.toFixed(1)} mm</b> of stock left` : 'Finished surface';
  lens.style.left = `${detail.x - r.left + 16}px`;
  lens.style.top = `${detail.y - r.top + 14}px`;
});

viewport.addEventListener('click', ({detail}) => {
  const hit = viewport.pick(detail.x, detail.y);
  const feature = featureAt(hit);
  const picking = S.picking && S.doc.ops.get(S.picking);
  if (feature && picking) { aim(picking, feature); return; }
  if (feature) openFeature(feature, hit.point);
  else { closeCard(); viewport.undive(); }
});

// Pick mode: each feature clicked joins the new toolpath's targets.
function aim(op, feature) {
  const targets = withTarget(S.manifest, op.targets, feature);
  if (JSON.stringify(targets) === JSON.stringify(op.targets ?? {})) return;
  viewport.dive([...new Set([...targetFaces(op), ...feature.faces ?? []])]);
  enqueue(`Add to ${op.name}`, (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets}}]));
}

function featureCentre(feature) {
  const s = viewport.setups.get(viewport.active);
  const box = {min:null, max:null};
  for (const id of feature.faces ?? []) {
    const m = viewport.faceMesh(s, id);
    if (!m) continue;
    m.geometry.computeBoundingBox();
    const b = m.geometry.boundingBox;
    box.min = box.min ? box.min.min(b.min.clone()) : b.min.clone();
    box.max = box.max ? box.max.max(b.max.clone()) : b.max.clone();
  }
  return box.min ? box.min.clone().add(box.max).multiplyScalar(.5) : null;
}

function openFeature(feature, point) {
  if (!feature) return;
  const setupId = [...S.features].find(([, list]) => list.includes(feature))?.[0] ?? viewport.active;
  if (setupId !== viewport.active) viewport.activate(setupId, true);
  const anchor = point ?? featureCentre(feature);
  if (!anchor) return;
  // Local ranking draws the card at once; the server's proposals, which say
  // which options actually fit this feature, replace it when they arrive.
  const local = machineFeature(S.manifest, S.job, S.features.get(setupId) ?? [], feature, setupId);
  S.card?.abort?.abort();
  S.card = {feature, faces:feature.faces ?? [], options:[...local.suggested, ...local.others], setup:setupId,
    anchor, checking:true, abort:new AbortController()};
  renderCard();
  viewport.setHighlight(S.card.faces);
  $('#lens').hidden = true;
  const current = S.card;
  api.proposals(S.job.jobId, {setup:setupId, feature:feature.id, rev:S.job.rev}, current.abort.signal).then((result) => {
    if (S.card !== current || !card.open) return;
    current.options = result.proposals;
    current.checking = false;
    renderCard();
  }).catch(() => {
    if (S.card !== current || !card.open) return;
    current.checking = false;
    renderCard();
  });
}

function renderCard() {
  const {feature, options, checking} = S.card;
  const {name, dims} = featureLabel(S.manifest, feature);
  const by = machinedBy(S.job, feature);
  let html = `<h3>${h(name)}</h3><div class="dim">${h(dims || ' ')}</div>`;
  // The selected toolpath can take this feature on, or let it go.
  const sel = S.doc.ops.get(S.selected);
  if (sel && S.doc.opSetup.get(sel.id) === S.card.setup) {
    const has = by.some(({op}) => op.id === sel.id);
    html += `<button class="opt" data-pick="${has ? 'release' : 'extend'}" data-op="${h(sel.id)}">${OPTION_ICON}<span><b>${has ? 'Remove from' : 'Add to'} ${h(sel.name)}</b><small>${h(has ? 'It stops cutting this feature' : 'The selected toolpath cuts this too')}</small></span></button>`;
    if (!has && avoidField(sel) && feature.faces?.length) {
      html += `<button class="opt" data-pick="keep-away" data-op="${h(sel.id)}">${OPTION_ICON}<span><b>Keep ${h(sel.name)} away from this</b><small>Adds an avoid zone around its faces</small></span></button>`;
    }
  }
  if (by.length) {
    html += `<span class="label">Machined by</span>` + by.map(({op}) => `<button class="opt" data-pick="go" data-op="${h(op.id)}">
      <span class="n">${h(op.n)}</span><span><b>${h(op.name)}</b><small>${h(op.toolDescription ?? '')}</small></span></button>`).join('');
  } else html += `<div class="none">Not machined yet. Pick a way to cut it:</div>`;
  const suggested = options.filter((o) => o.available && o.score > 0);
  const fits = options.filter((o) => o.available && !(o.score > 0));
  const unfit = options.filter((o) => !o.available);
  if (suggested.length) html += (by.length ? '<span class="label">Add a toolpath</span>' : '') + suggested.map(optionButton).join('');
  const open = suggested.length || by.length ? '' : ' open';
  if (fits.length) html += `<details${open}><summary>${suggested.length ? 'Other toolpaths' : 'Choose a toolpath'}</summary>${fits.map(optionButton).join('')}</details>`;
  if (unfit.length && !checking) html += `<details><summary>Won't fit this feature (${unfit.length})</summary>${unfit.map(optionButton).join('')}</details>`;
  html += `<div class="foot">${checking ? 'Checking which toolpaths fit…' : 'Adding plans it right away. Undo takes it back.'}</div>`;
  const keep = card.open ? [...card.el.querySelectorAll('details')].map((d) => d.open) : null;
  card.show(S.card.anchor, html, {refresh:Boolean(keep)});
  if (keep) card.el.querySelectorAll('details').forEach((d, k) => { if (keep[k] != null) d.open = keep[k]; });
}

const avoidField = (op) => S.manifest.fields(op.kind).find((f) => widgetOf(f) === 'avoid' && f.editable);

function closeCard() {
  S.card?.abort?.abort();
  const shut = card.close();
  if (shut) { S.card = null; viewport.setHighlight([]); }
  return shut;
}

function cardPick(kind, data) {
  if (kind === 'go') { closeCard(); select(data.op); return; }
  if (kind === 'extend' || kind === 'release') {
    const op = S.doc.ops.get(data.op);
    const feature = S.card.feature;
    if (!op) return;
    const targets = (kind === 'extend' ? withTarget : withoutTarget)(S.manifest, op.targets, feature);
    closeCard();
    enqueue(kind === 'extend' ? `Add to ${op.name}` : `Remove from ${op.name}`,
      (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets}}]));
    return;
  }
  if (kind === 'keep-away') {
    const op = S.doc.ops.get(data.op);
    const field = op && avoidField(op);
    if (!field) return;
    const zones = compound.avoid.add(op.params?.[field.key], S.card.feature, featureLabel(S.manifest, S.card.feature).name);
    closeCard();
    enqueue(`Keep ${op.name} away`, (id) => api.editOp(id, op.id, {params:{[field.key]:zones}}));
    return;
  }
  if (kind === 'add') {
    const proposal = S.card.options.find((p) => p.id === data.id);
    if (!proposal) return;
    closeCard();
    enqueue(`Add ${proposal.label}`, async (id) => {
      const result = await api.commands(id, proposal.commands);
      const added = result?.op?.id;
      if (added) { S.selected = added; S.fresh = added; }
      return result;
    });
  }
}

// ---------- layers, views, keys ----------

function renderLayers() {
  $('#layers').innerHTML = S.manifest.layers.filter((l) => l.id !== 'part').map((l) =>
    `<button data-layer="${h(l.id)}" aria-pressed="${viewport.layers[l.id] !== false}" class="${l.accent === 'amber' ? 'amber' : ''}"><i></i>${h(l.label)}</button>`).join('');
}

$('#layers').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  const on = b.getAttribute('aria-pressed') !== 'true';
  b.setAttribute('aria-pressed', String(on));
  viewport.setLayer(b.dataset.layer, on);
  if (!on && b.dataset.layer === 'lens') $('#lens').hidden = true;
});

$('#viewsw').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  $$('#viewsw button').forEach((x) => x.setAttribute('aria-pressed', String(x === b)));
  viewport.undive();
  viewport.setView(b.dataset.view);
});

$('#locksw').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  $$('#locksw button').forEach((x) => x.setAttribute('aria-pressed', String(x === b)));
  viewport.setLock(b.dataset.lock);
});

$('#home').addEventListener('click', () => viewport.home());
$('#fit').addEventListener('click', () => viewport.fit());

window.addEventListener('keydown', (e) => {
  if (shop?.open) return;
  if (e.target.closest('input,select,textarea,#track')) return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') { e.preventDefault(); $(e.shiftKey ? '#redo' : '#undo').click(); return; }
  if (e.key === ']') { stepSpeed(1); return; }
  if (e.key === '[') { stepSpeed(-1); return; }
  if (e.key === 'Escape') {
    if (closeCard() || leaveAdding()) return;
    if (!$('#menu').hidden) closeMenu();
    else if (S.focus) setFocus(null);
    return;
  }
  if (e.key === 'a' && !e.ctrlKey && !e.metaKey && S.job) { openAdder(S.focus ?? viewport.active ?? S.job.setups[0]?.id); return; }
  if (e.target.closest('button')) return;
  if (e.key === ' ') { e.preventDefault(); togglePlay(); }
  else if (e.key === 'f') viewport.fit();
});

// ---------- the shop ----------

let shop = null;
function makeShop(manifest) {
  return new Shop($('#shop'), {
    manifest,
    onClose: () => { shop.hide(); viewport.canvas.focus(); },
    onUse: (section, record) => useRecord(section, record),
    onStore: (section, record, patch) => {
      const {store} = section;
      const body = store.base ? {[store.base]:record[store.base]} : {};
      for (const f of store.fields) body[f] = record[f] ?? null;
      saveToShop(section, record.id, {...body, ...patch}, {reapply:shop.inJob(section).includes(record.id)});
    },
    onCopy: (section, record) => {
      const {store} = section;
      const id = `my-${Date.now().toString(36)}`;
      const body = {};
      if (store.base) Object.assign(body, {name:`${record.name} (mine)`, [store.base]:record.id});
      else for (const f of store.fields) if (record[f] != null && record[f] !== '') body[f] = record[f];
      saveToShop(section, id, body, {select:true});
    },
    onAdd: (section, record) => {
      if (!S.job || section.write?.route !== 'tool') return;
      const toolId = `tool-${Date.now().toString(36)}`;
      const body = {};
      for (const f of section.store.fields) if (record[f] != null && record[f] !== '') body[f] = record[f];
      enqueue(section.store.add, async (id) => {
        const result = await api.saveTool(id, toolId, body);
        shop.sel[section.id] = toolId;
        return result;
      });
    },
    onRemove: async (section, record) => {
      try {
        shop.setStore(await api.shopRemove(section.store.route.replace('{id}', encodeURIComponent(record.id))));
        shop.sel[section.id] = section.store.base ? record[section.store.base] : undefined;
        shop.render();
      } catch (error) { toast(error.message); }
    },
    onSave: (section, record, patch) => {
      if (!S.job || !record || section.write?.route !== 'tool') return;
      enqueue(`Edit ${record.name ?? 'the tool'}`, (id) => api.saveTool(id, record.id, patch));
    },
    onCreate: (section, record) => {
      if (!S.job || section.write?.route !== 'tool') return;
      const toolId = `tool-${Date.now().toString(36)}`;
      enqueue(section.new ?? 'New', async (id) => {
        const result = await api.saveTool(id, toolId, record ? {copyFrom:record.id} : {name:'New tool', type:'end_mill', diameter:6});
        shop.sel[section.id] = toolId;
        return result;
      });
    },
  });
}

// Choosing a record for the job. A saved record with overrides writes its
// base and every override; a library record clears the overrides.
function useRecord(section, record) {
  if (!S.job || !record) return;
  const {route, path, overrides, base} = section.use;
  if (route !== 'settings') return;
  const patch = set({}, path, record.mine && base ? record[base] : record.id);
  if (overrides) for (const f of overrides.fields) set(patch, `${overrides.path}.${f}`, record.mine ? record[f] ?? null : null);
  enqueue(section.use.label ?? 'Use for this job', (id) => api.settings(id, patch));
}

async function saveToShop(section, id, body, {select, reapply} = {}) {
  try {
    const store = await api.shopSave(section.store.route.replace('{id}', encodeURIComponent(id)), body);
    if (select) shop.sel[section.id] = id;
    shop.setStore(store);
    const record = shop.records(section).find((r) => r.id === id);
    if (reapply && record) useRecord(section, record);
  } catch (error) { toast(error.message); shop.render(); }
}

async function loadShop() {
  try { shop?.setStore(await api.shop()); } catch { /* the shop store is optional */ }
}

$('#shopbtn').addEventListener('click', () => { closeMenu(); closeCard(); shop?.update(S.job); shop?.show(); loadShop(); });

// ---------- menus ----------

function openMenu(name) {
  S.menu = name;
  $('#menu').hidden = false;
  renderMenu();
}
// Starts downloads from links that live outside the menu, so the menu stays open.
function download(files) {
  files.forEach((f, i) => setTimeout(() => {
    const a = document.createElement('a');
    a.href = f.url;
    a.download = f.name;
    a.hidden = true;
    document.body.append(a);
    a.click();
    a.remove();
  }, i*250));
}

function closeMenu() { $('#menu').hidden = true; S.menu = null; }

function renderMenu() {
  if (S.menu === 'post' && S.job) $('#menu').innerHTML = postMenu({manifest:S.manifest, job:S.job, ...S.post});
  if (S.menu === 'issues') {
    $('#menu').innerHTML = issuesMenu({...S.issues ?? {loading:true}, state:S.job?.readiness?.state});
    if (S.issues?.rev !== S.job?.rev && !S.issues?.loading) void loadIssues();
  }
}

$('#postbtn').addEventListener('click', () => S.menu === 'post' ? closeMenu() : openMenu('post'));
$('#openbtn').addEventListener('click', () => { closeMenu(); showStart(); });
$('#menu').addEventListener('change', (e) => {
  if (e.target.dataset.menu === 'post') enqueue('Change post', (id) => api.settings(id, {post:e.target.value}));
});
$('#menu').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-menu]');
  if (!b) return;
  if (b.dataset.menu === 'to-post') { openMenu('post'); return; }
  if (b.dataset.menu === 'issue') { showIssue(S.issues.issues[Number(b.dataset.index)]); return; }
  if (b.dataset.menu === 'issue-item') {
    const issue = S.issues.issues[Number(b.dataset.index)];
    const item = issue.items[Number(b.dataset.item)];
    showIssue({...issue, target:{...issue.target, ...item.target}, at:item.at ?? null});
    return;
  }
  if (b.dataset.menu === 'fix' || b.dataset.menu === 'item-fix') {
    const issue = S.issues.issues[Number(b.dataset.index)];
    const fix = b.dataset.menu === 'fix' ? issue.fixes[Number(b.dataset.fix)] : issue.items[Number(b.dataset.item)].fixes[0];
    if (fix.commands) { closeMenu(); enqueue(fix.label, (id) => api.commands(id, fix.commands)); return; }
    showIssue(issue);
    if (fix.field) setTimeout(() => document.querySelector(`#right [data-field="${CSS.escape(fix.field)}"]`)?.focus(), 60);
    return;
  }
  if (b.dataset.menu === 'item-accept') {
    const item = S.issues.issues[Number(b.dataset.index)].items[Number(b.dataset.item)];
    enqueue('Accept finding', (id) => api.accept(id, item.accept));
    return;
  }
  if (b.dataset.menu === 'accept') {
    const issue = S.issues.issues[Number(b.dataset.index)];
    enqueue('Accept finding', (id) => api.accept(id, issue.accept));
    return;
  }
  if (b.dataset.menu === 'run-post') {
    const job = S.job;
    const entry = S.manifest.library('posts').find((p) => p.id === job.settings.post);
    const defaults = Object.fromEntries(Object.entries(entry?.optionsSchema?.properties ?? {})
      .filter(([, p]) => p.default !== undefined).map(([k, p]) => [k, p.default]));
    S.post = {busy:true};
    renderMenu();
    try {
      const result = await api.post(job.jobId, {programNumber:'O1001', fileName:job.file.name.replace(/\.(step|stp)$/i, ''),
        split:'perSetup', post:job.settings.post, options:defaults});
      S.post = {result};
      if (result?.export?.eligible !== false) { download(downloads(job, result)); result.downloaded = true; }
    } catch (error) {
      S.post = {error:error.message};
    }
    renderMenu();
  } else if (b.dataset.menu === 'save') {
    const text = await api.saveFile(S.jobId);
    const href = URL.createObjectURL(new Blob([text], {type:'application/json'}));
    download([{name:`${S.job.file.name.replace(/\.(step|stp)$/i, '')}.chipwise.json`, url:href}]);
    setTimeout(() => URL.revokeObjectURL(href), 1000);
    toast('Job saved to your downloads.');
  }
});

// ---------- start screen ----------

$('#samples').addEventListener('click', (e) => {
  const b = e.target.closest('[data-sample]');
  if (b) create(b.dataset.sample);
});
$('#pick').addEventListener('click', () => $('#file-input').click());
$('#file-input').addEventListener('change', (e) => { const f = e.target.files?.[0]; if (f) create(f); });
const drop = $('#drop');
drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('over'); });
drop.addEventListener('dragleave', () => drop.classList.remove('over'));
drop.addEventListener('drop', (e) => {
  e.preventDefault();
  drop.classList.remove('over');
  const f = e.dataTransfer.files?.[0];
  if (f) create(f);
});
$('#start').addEventListener('click', (e) => { if (e.target.id === 'start' && S.job) $('#start').hidden = true; });

if (innerWidth < 760) { $('#left').classList.add('fold'); $('#lfold').setAttribute('aria-expanded','false'); }
window.__workbench = {S, viewport, select, seek, openFeature, featureById};
boot();
