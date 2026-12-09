// The viewport workbench. Wires the six contracts (manifest, document,
// proposals, scene, timeline, status) to the panes around one 3D viewport.
import { api, ApiError } from './api.js';
import { $, $$, get, h, num, set, swap, template } from './format.js';
import { Manifest } from './contracts/manifest.js';
import { buildDocument, findEntity, valueOf } from './contracts/document.js';
import { STOCK_SCALE, scalePosition } from './view/volume.js';
import { Timeline, loadSimulations } from './contracts/timeline.js';
import { loadSimulationManifest, loadSimulationVolume } from './sim.js';
import { awaitingChecks, firstChanged, pathPrint, planningIsNews, unchangedPrefix } from './contracts/replan.js';
import { collisions, pill, rechecking, stopBetween, subscribe } from './contracts/status.js';
import { jobControlsHtml, jobSummary, summaryHtml } from './ui/jobsum.js';
import { alongAxis, entriesOf, pickAt, picksOf, withoutEntries } from './contracts/picks.js';
import { accepts, aimAt, changeKind, kindChoice, withoutCarriedTargets, cutsFeature, featurePlans, machineFeature, machinedBy, withTarget, withoutTarget } from './contracts/proposals.js';
import { chainEnds, chainPath, chainPreview, chainsFor, overrideChains, rimAt, rimRanges } from './contracts/chains.js';
import { Ladder, RUNG_WORDS, chamferWidth, edgeAngle, faceSlope, nearestOnEdge } from './contracts/ladder.js';
import { Viewport } from './view/viewport.js';
import { Tree } from './ui/tree.js';
import { Inspector, featureLabel, indexes } from './ui/inspector.js';
import { adderHtml, adderModel, fitSentence, kindCardHtml, suggestionSkipped, openWork, opIsExperimental, pickerName } from './ui/adder.js';
import { forSetup, itemsAfter, itemsHtml, toModel, toWork } from './ui/items.js';
import { heightLevels, heightSurface, indexTurn, levelAt, levelText, radial } from './ui/planes.js';
import { setupSettingsBody } from './contracts/setup.js';
import { elapsed, planText, publishedPlan, rowText } from './contracts/progress.js';
import { edgeSnaps, nearestSnap, partSnapsNear, setupSnaps, snapOrigin } from './ui/snaps.js';
import { Scrubber } from './ui/scrubber.js';
import { selectionHtml, suggestedOption } from './ui/options.js';
import { axisBody, firstUnzeroed, gateStep, routeOf, setItemsRenderer, stepCard, zeroBody, zeroOf } from './ui/route.js';
import { downloads, issuesMenu, postMenu, programNumberProblem, setSheetUrl } from './ui/menus.js';
import { Shop } from './ui/shop.js';
import { ToolDrawer } from './ui/drawer.js';
import { stateOf, widgetOf } from './ui/fields.js';
import { compound } from './ui/compound.js';
import { axisMap, setupValueProblem, bodiesHtml, defaultBarAxis, lineAxis, machineHtml, materialHtml, modelAxisOf, modelHtml, panelHtml, relativeRows, relativeStock, roundDiameter, roundStock, stockKind, toModel as setupToModel, toSetup } from './ui/setuppanel.js';

const SAMPLES = [['bracket','Bracket'],['manifold','Manifold'],['mold','Mold'],['shaft','Shaft (4th axis)'],['bearing-block','Bearing block (4th axis)']];
const STORE = 'chipwise.workbench.job';

const S = {
  manifest:null, jobId:null, job:null, doc:null,
  features:new Map(), sims:new Map(), volumes:new Map(),
  timeline:new Timeline(), t:0, playing:false, pausedAt:null,
  selected:null, current:null, hover:null, card:null,
  sceneKey:null, planKey:null, controller:null,
  phase:null, offline:null, post:{}, firstPlan:true,
  gen:null,     // the revision being planned: {rev, paths:Map(op → path), prints:Map(op → print), guess, scale, playing}
  published:null, // the newest revision whose plan this page has loaded (or is loading)
  prints:new Map(), // op → print of its path in that plan, to see what the next plan changed
  cut:null,     // that plan's {order, prints}: what each simulation of it shows
  planned:new Map(), // op → its view in the last published plan, kept on its row during a replan
  anchor:null,  // where the playhead should be: {op, f}, kept across new timelines
  mark:null,    // the issue or refusal marked on the part: {kind, op, title, item}, kept across plans
  focus:null,   // the one setup being worked in, or null for the whole job
  sel:null,     // features picked on the part with nothing open: {setup, ids, options}
  pending:new Map(), // op (or op:field) → value clicked on the part, not yet planned
  pointNames:new Map(), // op:height slot → what a picked height point was clicked on
  typed:new Map(),   // job or setup field key → {value, done}: typed, not yet in a snapshot
  typedStock:null,   // {stock, done}: the stock set from the setup panel, not yet in a snapshot
  typedSetups:new Map(), // setup → {body, done}: panel edits not yet in a snapshot
  live:null,    // {op, key}: the open toolpath's field that clicks on the part feed, when not Cuts
  rung:null,    // {spot, index}: the pick ladder rung chosen with Tab at the spot under the cursor
  made:new Map(), // id → tangent group or chain made by the ladder, so picks of them resolve
  grown:null,   // {op, feature}: the latest pick on the open toolpath, for its grow line
  items:null,   // keep-out items with edits not yet in a snapshot
  stage:null,   // where on the job's route: setup, toolpaths, check or post
  step:null,    // the open step of the Setup stage
  routeSetup:null, // the setup the Setup stage is on
  panel:null,   // the open job panel: {kind:'machine'} | {kind:'bodies', role} | {kind:'setup', id, tab}
  orient:new Map(), // setup → how its axes are picked: model, zx, zy or xy
  armed:null,   // the setup axis the next click on the part sets
  pendingX:null, // X picked first in X + Y, waiting for Y
  bodies:null,  // the file's solids and which is part, stock and fixture
};

const viewport = new Viewport($('#gl'), $('#cube'));
const tree = new Tree($('#left'), {onSelect:select, onReorder:(setup, order) =>
  enqueue('Reorder toolpaths', (id) => api.reorder(id, {setup, order})),
  onSetup:showSetup,
  onOpen:(id) => openPanel({kind:'setup', id, tab:S.panel?.kind === 'setup' ? S.panel.tab : 'wcs'}),
  onAddSetup:() => addSetup(),
  onAdd:openAdder,
  onFocus:(id) => setFocus(S.focus === id ? null : id)});
const inspector = new Inspector($('#right'), {onEdit:edit, onAction:action, onFeature:(id) => viewport.setHighlight(selectionFaces(), featureById(id)?.faces ?? []),
  onToolStep:(op) => {
    const setup = op && S.job?.setups.find((s) => s.ops.some((o) => o.id === op.id));
    viewport.previewTool(setup ? {setup:setup.id, op:op.id} : null);
  },
  onPickStep:(op) => {
    // Opening the Geometry tab switches its Cut box on, as Fusion's first
    // selection box is live when its tab opens; Done or a click elsewhere
    // switches it off, and a click on the box back on.
    const entering = op && S.geometryTab !== op.id;
    S.geometryTab = op?.id ?? null;
    if (entering && !S.cutLive && !S.chain && !S.live) { S.cutLive = op.id; queueMicrotask(renderInspector); }
    // Leaving the Geometry tab ends any picking.
    if (!op && (S.cutLive || S.chain || S.live && !S.live.slot)) { S.cutLive = null; S.chain = null; if (!S.live?.slot) S.live = null; }
    syncPicking();
  }});

// Picking runs while a selection box on the Geometry tab is switched on:
// the Cut box (S.cutLive, on as the tab opens), a chain being drawn in it,
// or another pick list (S.live). Then the view shows the bare part and the chip.
function pickBox(op) {
  if (!op || S.geometryTab !== op.id) return null;
  if (activeChain(op)?.into === 'stock') return 'stock';
  if (S.cutLive === op.id || activeChain(op)) return 'cut';
  return S.live?.op === op.id && !S.live.slot ? S.live.key : null;
}

// The Select type a click on the part takes for this toolpath: the one
// chosen on it, else its first (Edges for a chamfer, as in the Cut box).
function pickMode(op) {
  if (S.pickType?.op === op.id) return S.pickType.value;
  const t = S.manifest.kind(op.kind)?.schema?.targets;
  if (t?.edges?.length && t.featureKinds?.some((k) => /chamfer/.test(k))) return 'edges';
  if (t?.faces?.length && t.featureKinds?.includes('any')) return 'faces';
  return t?.featureKinds?.length ? 'pockets' : t?.faces?.length ? 'faces' : null;
}

function syncPicking() {
  const on = Boolean(pickBox(openOp()));
  if (viewport.picking !== on) {
    viewport.setPicking(on);
    viewport.setHighlight(selectionFaces());
    showChain(displayedChain(openOp()));
  }
  syncPickChip();
}
const scrubber = new Scrubber($('#bar'), {onSeek:(t) => { S.playing = false; S.firstPlan = false; viewport.reveal(); viewport.undive(); seek(t); }, onPlay:togglePlay,
  onMark:(key) => { const stop = collisionStops().find((c) => c.key === key); if (stop) { S.playing = false; S.firstPlan = false; showCollision(stop); } }});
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
  // With a job open, a changed file can come in as a new version of its
  // model instead of a new job.
  const version = $('#start-version');
  version.hidden = !S.job?.file?.name;
  if (S.job?.file?.name) version.textContent = `New version of ${S.job.file.name}`;
  $('#start-note').textContent = note;
  $('#progress').hidden = true;
  showRecent();
}

// The jobs to go back to, the open one marked. Opening another part leaves
// each of them saved as it was.
async function showRecent() {
  let jobs = [];
  try { jobs = await api.recent(); } catch { /* no workspace list */ }
  const list = $('#recent');
  list.hidden = !jobs.length;
  list.innerHTML = jobs.length ? `<div class="label">Recent</div>${jobs.map((j) =>
    `<button class="row${j.jobId === S.jobId ? ' on' : ''}" data-recent="${h(j.jobId)}"><b>${h(j.file ?? 'Job')}</b>
      <small>${j.jobId === S.jobId ? 'Open · ' : ''}${j.toolpaths} toolpath${j.toolpaths === 1 ? '' : 's'} · ${h(ago(j.edited))}</small></button>`).join('')}` : '';
}

function ago(ms) {
  const min = Math.round((Date.now() - ms) / 60000);
  if (min < 1) return 'just now';
  if (min < 60) return `${min} min ago`;
  const hr = Math.round(min / 60);
  if (hr < 24) return `${hr} h ago`;
  return new Date(ms).toLocaleDateString();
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
    gen:null, published:null, anchor:null, mark:null, focus:null, progress:null, phase:null, ready:0, sel:null, items:null, stage:null, step:null, routeSetup:null,
    panel:null, armed:null, pendingX:null, bodies:null, reimport:null});
  S.orient.clear();
  viewport.pinned = null;
  viewport.setBodyRoles({});
  S.prints.clear();
  S.cut = null;
  S.pending.clear();
  S.typed.clear();
  S.typedStock = null;
  S.typedSetups.clear();
  S.chainReview = null;
  S.chainFocus = null;
  S.chain = null;
  S.valuePick = S.live = S.orientPick = null;
  S.features.clear(); S.sims.clear(); S.volumes.clear();
  viewport.clearSetups();
  // Nothing of the last job stays in the view: its tool and its marker.
  viewport.showTool(null);
  viewport.tool.visible = false;
  viewport.setMarker(null);
  try { sessionStorage.setItem(STORE, id); } catch { /* storage unavailable */ }
  history.replaceState(null, '', `#job=${encodeURIComponent(id)}`);
  $('#start').hidden = true;
  S.unsubscribe = subscribe(api.events(id), onEvent);
  apply(job);
  loadBodies();
  // A new job starts with its machine, then its first setup.
  if (!job.settings?.machine?.profileId) openPanel({kind:'machine'});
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

// A tab brought to the front fetches its job, which also moves the job's
// plan ahead of saved jobs that only background tabs resumed.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') refreshSoon(0);
});

function onEvent(event) {
  if (event.type === 'open') { refreshSoon(0); return; }
  if (event.type === 'phase') { S.phase = event; track(event); renderStatus(); }
  // The plan is published: fetch it now, and say it is loading meanwhile.
  if (event.type === 'rev' && event.state === 'ready') { S.ready = Math.max(S.ready ?? 0, event.rev); renderTree(); renderStatus(); refreshSoon(0); }
  // The part, its setups and the toolpaths to come are published once the
  // features are found, long before the toolpaths are made.
  if (event.type === 'phase' && event.pct >= 100 && event.phase !== 'planning') refreshSoon();
  if (event.type === 'built') { finished(event); void built(event); }
  if (event.type === 'verify' && event.pct >= 100) S.issues = null;
  if (event.type === 'rev' || event.type === 'verify' && event.pct >= 100) refreshSoon();
  if (event.type === 'verify') renderStatus();
}

// ---------- planning progress ----------

// The planner announces each toolpath as it starts it, in cutting order, so
// the one before it has finished. A new revision or pass starts over.
function track(event) {
  if (event.phase !== 'planning' || typeof event.op !== 'string') return;
  // Progress can arrive after its plan came back with the edit.
  if (!planningIsNews(event.rev, S.published)) return;
  let p = S.progress;
  if (!p || p.rev !== event.rev || p.pass !== event.pass) p = S.progress = {rev:event.rev, pass:event.pass, done:new Set()};
  beginGen(event.rev);
  if (p.current && p.current !== event.op) p.done.add(p.current);
  if (p.current !== event.op) p.since = Date.now();
  Object.assign(p, {current:event.op, index:event.done, total:event.total});
  renderTree();
  showWorking();
  tickPlanning();
}

// A toolpath the planner has just made is done, before the next one starts.
function finished(event) {
  const p = S.progress;
  if (p?.rev !== event.rev || p.pass !== (event.pass ?? p.pass)) return;
  p.done.add(event.op);
  renderTree();
}

// While a toolpath is being made, the pill and its row count the time it
// has taken, so a long one reads as working, not stuck.
let planTicker = null;
function tickPlanning() {
  if (planTicker) return;
  planTicker = setInterval(() => {
    const plan = planning();
    if (!plan?.current) { clearInterval(planTicker); planTicker = null; return; }
    renderStatus();
    const row = $(`#tree .op.plan-calc[data-select="${CSS.escape(plan.current)}"] small`);
    if (row) row.textContent = rowText('calc', elapsed(plan));
  }, 1000);
}

// A toolpath's row while a replan is under way and has not reached it: its
// last planned tool, time and state under its current name and number.
function keptRow(op) {
  // The toolpath a failed plan stopped on carries its error.
  const failed = S.job?.planError;
  if (failed?.op === op.id && !S.job.planning) return {...op, status:'refused', refusal:{title:failed.message}};
  const last = op.status === 'planning' && S.planned.get(op.id);
  return last ? {...last, id:op.id, n:op.n, name:op.name, enabled:op.enabled, isNew:op.isNew} : op;
}

// Where each toolpath is while the plan is being made: done, current or queued.
function planning() {
  const job = S.job;
  if (!job) return null;
  // Progress for a newer revision than the snapshot means an edit is being planned.
  const p = S.progress?.rev >= job.rev ? S.progress : null;
  if (!p && job.planRevision === job.rev && !job.planning) return null;
  // A plan that failed is not still being made: its error is shown instead.
  if (job.planError && !job.planning && !(p?.rev > job.rev)) return null;
  const order = [...S.doc.ops.keys()];
  // Published but not in hand yet: whatever is not made yet is loading.
  const loading = publishedPlan(S.phase, S.ready, job.rev) && !(p?.rev > job.rev);
  const current = loading ? null : p?.current ?? null;
  const at = current ? order.indexOf(current) : -1;
  const made = (id, i) => p?.done.has(id) || S.gen?.paths.has(id) || (at >= 0 && i < at);
  const state = new Map();
  // A toolpath made again just as it was is not news: its row stays as it was.
  const unchanged = (id) => S.gen?.prints.has(id) && S.gen.prints.get(id) === S.cut?.prints.get(id);
  // Until the planner reaches it, a toolpath that has a result keeps it on
  // screen: most edits leave most toolpaths as they were.
  const kept = (id) => S.cut?.prints.has(id) || S.planned.get(id)?.status === 'generated';
  order.forEach((id, i) => {
    if (made(id, i) && unchanged(id)) return;
    if (!made(id, i) && id !== current && kept(id)) return;
    state.set(id, made(id, i) ? 'built' : loading ? 'loading' : id === current ? 'calc' : 'queued');
  });
  return {state, current, index:p?.index ?? 0, total:p?.total ?? order.length, since:p?.since ?? null, loading};
}

// ---------- toolpaths as they are made ----------

// A new plan has started. The sim is a player of the toolpaths already made:
// the last simulation keeps playing every toolpath the new plan makes again
// just as it was, so playback carries on, and the clock waits at a fence on
// the first toolpath that comes out different (or is not made yet) until the
// new simulation is in. New paths are drawn as the planner makes them.
function beginGen(rev) {
  if (!S.doc || S.gen?.rev >= rev || !planningIsNews(rev, S.published)) return;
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
  // Playback that a plan interrupts picks up again once the sim is new.
  S.gen = {rev, paths:new Map(), placed:new Set(), prints:new Map(), guess, scale, playing:S.playing || Boolean(S.gen?.playing)};
  S.planKey = null;
  S.controller?.abort();
  stopSimulatingBuilt();
  rebuildTimeline();
  void builtSoFar(rev);
}

// Toolpaths made before this page heard about the plan.
async function builtSoFar(rev) {
  try {
    const ops = await api.built(S.jobId, rev);
    for (const op of ops) addBuilt(rev, op);
    rebuildTimeline();
    if (ops.length) simulateBuiltSoon(0);
  } catch { /* the plan moved on */ }
}

async function built(event) {
  if (!S.doc || !planningIsNews(event.rev, S.published)) return;
  if (!(S.gen?.rev >= event.rev)) beginGen(event.rev);
  if (S.gen?.rev !== event.rev) return;
  try {
    const [op] = await api.built(S.jobId, event.rev, event.op);
    if (!op || !addBuilt(event.rev, op)) return;
    rebuildTimeline();
    if (op.id === S.selected) renderInspector();
    // A toolpath that came out different plays as soon as it is simulated;
    // ones made again the same only extend what already plays.
    simulateBuiltSoon(S.gen.prints.get(op.id) === S.cut?.prints.get(op.id) ? 600 : 0);
  } catch { /* the plan moved on or was published */ }
}

// While the plan is being made, the toolpaths made so far are simulated as
// they come, so each one plays with the stock being cut as soon as it is
// done. The published plan's simulations replace these.
const partial = {timer:0, busy:false, again:false, controller:null};
function simulateBuiltSoon(ms = 600) {
  clearTimeout(partial.timer);
  partial.timer = setTimeout(simulateBuilt, ms);
}

function stopSimulatingBuilt() {
  clearTimeout(partial.timer);
  partial.controller?.abort();
  partial.again = false;
}

async function simulateBuilt() {
  const gen = S.gen;
  if (!gen || !S.doc || !gen.paths.size) return;
  if (partial.busy) { partial.again = true; return; }
  partial.busy = true;
  const controller = partial.controller = new AbortController();
  const {signal} = controller;
  const rev = gen.rev, jobId = S.jobId;
  const current = () => !signal.aborted && S.gen === gen && S.jobId === jobId && !(S.published >= rev);
  const setups = [...new Set([...gen.paths.keys()].map((id) => S.doc.opSetup.get(id)).filter(Boolean))];
  try {
    for (const id of setups) {
      if (!current()) break;
      try {
        const url = `${api.simUrl(jobId, rev, id, 192)}&built=0`;
        const result = await loadSimulationManifest(url, {rev, setup:id, timeline:true}, signal);
        if (result.empty || !current()) continue;
        const decoded = result.volume && viewport.canRenderVolume
          ? await loadSimulationVolume(new URL(result.volume.url, url).href, result.volume, signal) : null;
        if (!current()) break;
        result.timeline.partial = true;
        // The stock goes in before the clock, so the two always agree.
        if (decoded) await viewport.setVolume(id, result.volume, decoded, signal);
        if (!current()) break;
        S.sims.set(id, {timeline:result.timeline, rev, partial:true});
        viewport.setTimeline(id, result.timeline);
        rebuildTimeline();
        seek(S.t, S.t > S.timeline.limit, false);
      } catch (error) {
        if (current() && error.status !== 409) console.warn('simulation so far', id, error);
      }
    }
  } finally {
    partial.busy = false;
  }
  if (partial.again && current()) { partial.again = false; simulateBuiltSoon(0); }
}

function addBuilt(rev, op) {
  if (S.gen?.rev !== rev) return false;
  S.gen.paths.set(op.id, op);
  S.gen.prints.set(op.id, cutPrint(S.doc?.ops.get(op.id), op));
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

// Toolpath ids in cutting order, across the job's setups.
function cutOrder(job) {
  return job.setups.flatMap((setup) => setup.ops.filter((op) => op.enabled !== false).map((op) => op.id));
}

// A toolpath's print: its path and the tool that cuts it. Two simulations of
// toolpaths with the same prints, cut in the same order, remove the same stock.
function cutPrint(op, path) {
  return `${pathPrint(path)}|${op?.toolId ?? ''}`;
}

// What is known of the newest plan: its cutting order, and the print of each
// toolpath made so far (all of them once it is loaded).
function latestCut() {
  return S.gen ? {order:cutOrder(S.job), prints:S.gen.prints} : S.cut;
}

function pathSeconds(id) {
  return viewport.setups.get(S.doc?.opSetup.get(id))?.paths.seconds(id) ?? 0;
}

// How the clock times the setups still being planned.
function genPreview() {
  const gen = S.gen;
  // A toolpath waits until its path is here, even once the planner says it
  // is made, so the clock never loses a toolpath whose path is on its way.
  const pending = new Set([...S.doc.ops.keys()].filter((id) => !gen.paths.has(id)));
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
  // A snapshot taken while the plan was still being made, arriving after the
  // plan itself: it would start the sim waiting for a plan that is done.
  if (S.job?.jobId === job.jobId && S.published >= job.rev && !(job.planRevision === job.rev && !job.planning)) return;
  S.job = job;
  // Typed values show as the job has them once the server has answered and
  // a plan with them is in: snapshots taken while planning lag behind.
  if (!job.planning) {
    for (const [key, entry] of S.typed) if (entry.done) S.typed.delete(key);
    for (const [key, entry] of S.typedSetups) if (entry.done) S.typedSetups.delete(key);
    if (S.typedStock?.done) S.typedStock = null;
  }
  syncIssues();
  if (S.manifest) syncSnaps();
  void syncChecks();
  if (job.planRevision === job.rev && !job.planning && !(S.progress?.rev > job.rev)) S.progress = null;
  api.setRevision(job.jobId, job.rev);
  S.doc = buildDocument(S.manifest, job);
  // What each toolpath was when last planned, shown on its row while a
  // replan has not reached it yet.
  if (job.planRevision === job.rev && !job.planning) S.planned = new Map(S.doc.ops);
  checkChainReview(job);
  if (S.focus && !job.setups.some((s) => s.id === S.focus)) { S.focus = null; $('#scope').hidden = true; }
  // A job opens on its toolpaths, with each setup's steps above them: as
  // much as there is to see, as soon as it is there. A setup with no zero
  // says so on its row.
  if (!S.stage && job.setups.length) {
    S.stage = 'toolpaths';
    S.routeSetup = firstUnzeroed(job)?.id ?? job.setups[0]?.id ?? null;
    S.step = gateStep(S.manifest);
  }
  if (!job.setups.some((s) => s.id === S.routeSetup)) S.routeSetup = job.setups[0]?.id ?? null;
  if (S.gen && placeBuilt()) rebuildTimeline();
  $('#file').textContent = job.file?.name ?? 'Chipwise';
  document.title = `${job.file?.name ?? 'Chipwise'} · Chipwise`;
  const back = !job.history?.undo && S.swapBack?.from === job.jobId ? S.swapBack : null;
  $('#undo').disabled = !job.history?.undo && !back;
  $('#redo').disabled = !job.history?.redo;
  $('#undo').title = job.history?.undo ? `Undo ${job.history.undo}` : back ? `Undo: back to the job on ${back.name}` : 'Undo';
  $('#redo').title = job.history?.redo ? `Redo ${job.history.redo}` : 'Redo';
  if (!S.sims.size) rebuildTimeline();
  renderTree();
  renderInspector();
  renderStatus();
  shop?.update(job);
  drawer.refresh();
  if (!$('#menu').hidden && S.menu) renderMenu();
  loadGeometry(job);
  const planned = job.planRevision === job.rev && !job.planning;
  if (planned) loadPlan(job);
  else if (job.planning) beginGen(job.rev);
  syncMark();
  showWorking();
}

// Part, fixtures and features only change when setups do.
async function loadGeometry(job) {
  const key = JSON.stringify(job.setups.map((s) => [s.id, s.frame, s.stockBounds, s.fixtures, s.wcs]));
  if (key === S.sceneKey) return;
  S.sceneKey = key;
  viewport.clearSetups(job.setups.map((s) => s.id));
  if (!job.setups.length) { loadModel(job); return; }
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
  // An empty job has nothing to frame yet; its first setup does.
  if (S.firstView !== job.jobId && job.setups.length) { S.firstView = job.jobId; viewport.home(false); }
  viewport.layoutMachine();
  if (S.job?.rev === rev) renderInspector();
}

// A job with no setups yet shows the part as modelled, so the machine and
// the first setup are picked looking at it.
const MODEL_VIEW = '';
async function loadModel(job) {
  // The part is analysed after the job opens; until then the server says
  // it has no part yet, so ask again for a while.
  for (let wait = 400; wait < 8000; wait *= 1.5) {
    if (S.job?.jobId !== job.jobId || S.job.setups.length) return;
    try {
      const bounds = S.job.file?.modelBounds ?? (await api.job(job.jobId)).file?.modelBounds;
      const part = await api.mesh(job.jobId, 'part');
      if (S.job?.jobId !== job.jobId || S.job.setups.length) return;
      if (bounds) viewport.placeSetup(MODEL_VIEW, {partBounds:bounds, frame:{originModel:[0, 0, 0], rotation:[[1, 0, 0], [0, 1, 0], [0, 0, 1]]}});
      // No setup, so no zero to show yet.
      const shown = viewport.setup(MODEL_VIEW);
      if (shown.origin) shown.origin.visible = false;
      await viewport.setPart(MODEL_VIEW, part);
      viewport.activate(MODEL_VIEW, false);
      viewport.home(false);
      return;
    } catch { await new Promise((resolve) => setTimeout(resolve, wait)); }
  }
}

async function loadPlan(job) {
  if (S.gen?.rev > job.rev) return;
  const key = `${job.jobId}:${job.rev}`;
  if (key === S.planKey) return;
  S.planKey = key;
  S.published = Math.max(S.published ?? -1, job.rev);
  stopSimulatingBuilt();
  S.controller?.abort();
  const controller = S.controller = new AbortController();
  const {signal} = controller;
  const setups = job.setups.map((s) => s.id);
  const prints = new Map();
  await Promise.all(setups.map(async (id) => {
    try {
      const ops = await api.toolpaths(job.jobId, id, job.rev, signal);
      for (const op of ops) prints.set(op.id, cutPrint(S.doc?.ops.get(op.id), op));
      if (!signal.aborted) viewport.setPaths(id, ops);
    } catch (error) { if (!signal.aborted && error.status !== 409) console.warn('toolpaths', id, error); }
  }));
  if (signal.aborted) return;
  // This plan is now what is known: the last simulations play on as far as
  // it left them the same.
  const order = cutOrder(job);
  for (const id of order) if (!prints.has(id)) prints.set(id, cutPrint(S.doc?.ops.get(id), null));
  const cut = S.cut = {order, prints};
  if (S.gen?.rev === job.rev) for (const [id, print] of prints) S.gen.prints.set(id, print);
  rebuildTimeline();
  const volumes = new Map();
  await loadSimulations(api.simUrl.bind(null, job.jobId), job.rev, setups,
    async (id, timeline, metadata, decoded) => {
      if (signal.aborted) return;
      // The setup's stock goes in before its clock, so the two always agree.
      if (decoded) {
        await viewport.setVolume(id, metadata, decoded, signal);
        if (signal.aborted) return;
        volumes.set(id, viewport.setups.get(id).volume);
        S.volumes = volumes;
      }
      S.sims.set(id, {timeline, rev:job.rev, cut});
      viewport.setTimeline(id, timeline);
      rebuildTimeline();
    }, signal, viewport.canRenderVolume);
  if (signal.aborted) return;
  const gen = S.gen?.rev <= job.rev ? S.gen : null;
  S.gen = gen ? null : S.gen;
  // A setup with nothing to simulate in this plan has no simulation left:
  // not one of the toolpaths made so far, nor one of an earlier plan.
  for (const id of setups) {
    const sim = S.sims.get(id);
    if (sim?.rev === job.rev && !sim.partial) continue;
    S.sims.delete(id);
    viewport.setTimeline(id, null);
  }
  rebuildTimeline();
  restartAtChange(prints, gen?.playing);
  void syncChecks();
}

// The simulation plays before its plan is checked. Once the check of this
// revision is done, what it found is added to the simulations playing: the
// same motion and stock, now with the check's findings on the clock.
let checking = false;
async function syncChecks() {
  const job = S.job, v = job?.verification;
  if (checking || !(v?.current && v.pct >= 100) || S.planKey !== `${job.jobId}:${job.rev}`) return;
  const signal = S.controller?.signal;
  const waiting = awaitingChecks(S.sims, job.rev);
  if (!signal || !waiting.length) return;
  checking = true;
  try {
    for (const id of waiting) {
      const sim = S.sims.get(id);
      if (!sim) continue;
      sim.asked = true;
      const result = await loadSimulationManifest(api.simUrl(job.jobId, job.rev, id, 192), {rev:job.rev, setup:id, timeline:true}, signal);
      if (signal.aborted) return;
      if (result.empty || !result.timeline.verified || S.sims.get(id) !== sim) continue;
      sim.timeline.problems = result.timeline.problems;
      sim.timeline.verified = true;
      rebuildTimeline();
    }
  } catch (error) {
    if (!signal.aborted && error.status !== 409) console.warn('simulation checks', error);
  } finally {
    checking = false;
  }
  void syncChecks();
}

// The sim starts again at the first toolpath the new plan changed, so what
// plays is the new path, and plays on if a replan stopped it.
function restartAtChange(prints, playing) {
  const order = S.timeline.spans.map((s) => s.op);
  const changed = firstChanged(order, S.prints, prints);
  S.prints = prints;
  const span = changed && S.timeline.span(changed);
  if (!span) {
    if (playing && S.timeline.total) { S.playing = true; seek(S.t, S.t > S.timeline.limit, false); }
    return;
  }
  S.anchor = {op:changed, t:span.t0, f:0};
  if (playing) S.playing = true;
  seek(span.t0, false, false);
}

function rebuildTimeline() {
  const doc = S.doc;
  if (!doc) return;
  // Each setup plays its newest simulation. One of an earlier plan plays
  // only the toolpaths that plan shares with what is known of this one.
  const newest = S.gen?.rev ?? S.job.rev;
  const sims = new Map();
  for (const [id, sim] of S.sims) {
    if (sim.rev === newest) sims.set(id, sim);
    else if (sim.rev < newest && sim.cut) sims.set(id, {...sim, same:unchangedPrefix(sim.cut, latestCut())});
  }
  const preview = S.gen ? genPreview() : null;
  const timeline = Timeline.fromDocument(doc, sims, {preview, only:S.focus});
  if (S.volumes.size && !S.gen) timeline.measure(S.volumes);
  S.timeline = timeline;
  for (const setup of timeline.setups) {
    const layer = viewport.setups.get(setup.id)?.paths;
    layer?.setTimes(new Map(timeline.spans.filter((s) => s.setup === setup.id).map((s) => [s.op, {t0:s.local0, t1:s.local1}])));
  }
  scrubber.build(timeline, doc.ops);
  renderErrors();
  if (S.firstPlan && timeline.total > 0 && sims.size) {
    // Open mid-job, so the first view shows stock, part and a toolpath at once.
    S.firstPlan = false;
    const span = timeline.spans[Math.min(timeline.spans.length-1, Math.floor(timeline.spans.length*.35))];
    S.selected ??= span.op;
    seek(span.t0 + (span.t1-span.t0)*.45);
    if (S.stage === 'setup' && S.routeSetup) { const own = timeline.spans.find((x) => x.setup === S.routeSetup); if (own) seek(own.t0); }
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
  // the clock was laid out again; without time for that toolpath, it goes
  // back to where it was left, not where a half-built clock pushed it.
  const a = S.anchor && timeline.span(S.anchor.op);
  seek(a ? a.t0 + (a.t1-a.t0)*S.anchor.f : Math.min(S.anchor?.t ?? S.t, timeline.total), true, false);
}

// ---------- the clock ----------

// Moves the playhead, never past toolpaths still being made. An open
// toolpath follows the playhead, except when the clock is only laid out
// again (`follow` false), so a replan never swaps what is open. `keep` is for a
// playhead that only follows a new clock: it may wait on a toolpath still
// being made, so the view stays where it was, and the remembered place stays.
function seek(t, keep = false, follow = true) {
  const tl = S.timeline;
  S.t = Math.max(0, Math.min(keep ? tl.total : tl.limit, t));
  if (S.pausedAt?.t !== S.t) S.pausedAt = null;
  const at = tl.at(S.t);
  const previous = S.current;
  if (at) {
    S.current = at.span.op;
    // An open setup panel keeps its setup in view: a setup with no
    // toolpaths yet has no time of its own for the playhead to go to.
    const pinned = S.panel?.kind === 'setup' && S.panel.id !== at.setup && S.job?.setups.some((x) => x.id === S.panel.id);
    if (!pinned) viewport.setPlayhead(at.setup, at.local, at.span.op);
    if (viewport.active !== S.outlined) { S.outlined = viewport.active; syncSnaps(); }
    if (!keep) S.anchor = {op:at.span.op, t:S.t, f:Math.max(0, Math.min(1, (S.t-at.span.t0)/Math.max(1e-9, at.span.t1-at.span.t0)))};
  }
  // The open toolpath stays in sight while it is made again, though the
  // playhead waits before it: its last path until the new one is made.
  const open = S.doc?.ops.has(S.selected) ? tl.span(S.selected) : null;
  if (open?.pending && open.setup === viewport.active) viewport.showPath(open.setup, S.selected);
  syncBusy();
  const op = S.doc?.ops.get(S.current);
  const waiting = at?.span.pending ? at.span : tl.fence != null && S.t >= tl.limit - 1e-3 ? tl.spans.find((s) => s.pending) : null;
  const next = waiting && S.doc?.ops.get(waiting.op);
  // A toolpath already made waits only for its simulation.
  const making = next && S.gen && !S.gen.paths.has(next.id) ? 'Making' : 'Simulating';
  scrubber.sync(S.t, {label:next ? `${making} ${next.n} · ${next.name}…` : op ? `${op.n} · ${op.name}` : '', playing:S.playing,
    motion:at && !waiting ? viewport.motion : null});
  if (S.current !== previous) {
    const selectedIsOp = !S.selected || S.doc?.ops.has(S.selected);
    const moves = follow && selectedIsOp && S.selected && S.selected !== S.current;
    if (moves) S.selected = S.current;
    renderTree();
    if (moves) renderInspector();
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
  if (!S.playing && S.t >= tl.total-1e-6 && !stopBetween(collisionStops(), S.t, tl.total, S.pausedAt)) seek(0);
  S.playing = !S.playing;
  viewport.reveal();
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
  // Between toolpaths (a tool change) the clock runs on in machine time.
  let t = S.t + dt*S.speed;
  // At the fence playback waits for the next toolpath, then carries on.
  if (S.timeline.fence != null) t = Math.min(t, S.timeline.limit);
  else if (t >= S.timeline.total) { t = S.timeline.total; S.playing = false; }
  // Playback stops at each danger, on the move that makes it.
  const stop = stopBetween(collisionStops(), S.t, t, S.pausedAt);
  if (stop) { S.playing = false; showCollision(stop); return; }
  seek(t);
});

// The job's dangers on the current clock, worked out once per clock: the
// toolpaths' own collisions, then the gouges, holder hits and rapids into
// stock the posted-program replay found.
function collisionStops() {
  if (S.stops?.timeline !== S.timeline || S.stops.doc !== S.doc) {
    const own = collisions(S.doc, S.timeline).map((c) => ({...c, key:`${c.op}:${c.index}`}));
    const list = [...own, ...S.timeline.dangers()].sort((a, b) => (a.t ?? Infinity) - (b.t ?? Infinity));
    S.stops = {timeline:S.timeline, doc:S.doc, list};
  }
  return S.stops.list;
}

// Red marks at every danger, in the view and on the timeline, the one being
// looked at larger.
function renderErrors() {
  if (!S.doc) return;
  const marks = new Map((S.job?.setups ?? []).map((s) => [s.id, []]));
  const stops = collisionStops();
  for (const c of stops) {
    if (c.at?.xyz) marks.get(c.setup)?.push({xyz:c.at.xyz, hot:S.hotError === c.key});
  }
  for (const [id, list] of marks) viewport.setErrors(id, list);
  scrubber.setMarks(stops, S.hotError);
}

// Puts the playhead on a danger, opens its toolpath and lights its mark.
function showCollision(stop) {
  S.hotError = stop.key;
  if (stop.setup && stop.setup !== viewport.active) viewport.activate(stop.setup, true);
  if (stop.t != null) {
    seek(stop.t, false, false);
    S.pausedAt = stop;
  }
  if (S.selected !== stop.op) { S.selected = stop.op; renderTree(); }
  renderInspector();
  renderErrors();
}

// ---------- selection ----------

function select(id) {
  S.adding = null;
  S.sel?.abort.abort();
  S.sel = null;
  if (S.live?.op !== id) S.live = null;
  // Selecting a toolpath, even the one open, starts on its Tool tab with
  // nothing armed: picking starts only from a click on a selection box.
  S.cutLive = null;
  if (S.live && !S.live.slot) S.live = null;
  if (S.chain) { S.chain = null; viewport.setLines(); }
  inspector.ostep = null;
  if (S.orientPick !== id) S.orientPick = null;
  if (S.chainFocus?.op !== id) S.chainFocus = null;
  if (S.chainReview?.draft.op !== id) S.chainReview = null;
  if (S.chain?.op !== id) { S.chain = null; viewport.setLines(); }
  if (S.valuePick?.op !== id) S.valuePick = null;
  S.selected = id;
  const op = S.doc.ops.get(id);
  const home = op ? S.doc.opSetup.get(id) : /^(setup|fixture):/.test(id ?? '') ? id.split(':')[1] : null;
  if (S.focus && home && home !== S.focus) setFocus(home);
  if (op) {
    S.playing = false;
    const span = S.timeline.span(id);
    if (span) seek(span.t0);
    else {
      // No time on the clock yet: the playhead goes to it once it has some.
      S.anchor = {op:id, t:S.t, f:0};
      const setup = S.doc.opSetup.get(id);
      if (setup !== viewport.active) viewport.activate(setup, true);
    }
    // The camera stays where it was put: only the user moves it.
    viewport.emphasize();
  } else {
    viewport.undive();
    const entity = findEntity(S.doc, id);
    if (entity?.type === 'fixture' || entity?.type === 'setup') showSetup(id.split(':')[1]);
  }
  renderTree();
  renderInspector();
}

function targetFaces(op) {
  return facesOf(S.doc.opSetup.get(op.id), op.targets ?? {});
}

function renderTree() {
  if (!S.doc) return;
  renderJobHead();
  const done = new Set();
  for (const s of S.timeline.spans) if (s.t1 <= S.t + 1e-6) done.add(s.op);
  // The job line and the outlines of what no toolpath cuts change only with
  // the job or its features, not as playback moves along.
  const features = [...S.features.values()];
  if (S.jobLine?.job !== S.job || S.jobLine.features.some((f, i) => f !== features[i]) || S.jobLine.features.length !== features.length) {
    S.jobLine = {job:S.job, features};
    swap($('#jobsum'), summaryHtml(jobSummary({manifest:S.manifest, job:S.job, features:S.features}), h,
      S.job ? jobControlsHtml(S.manifest, S.job.settings, h) : ''));
    for (const {id} of S.job?.setups ?? []) viewport.setOpen(id, openWork(S.manifest, S.job, S.features.get(id), id).flatMap(({feature}) => feature.faces ?? []));
    renderErrors();
  }
  tree.render(S.doc, {selected:S.selected, current:S.selected && !S.doc.ops.has(S.selected) ? null : S.current, done, total:S.timeline.total,
    // Each setup's time as the job's clock lays it out, so the setups add
    // up to the job's total.
    setupTimes:new Map(S.timeline.setups.map((x) => [x.id, x.t1 - x.t0])),
    planning:planning(), focus:S.focus, experimental:(op) => opIsExperimental(S.manifest, op),
    shown:(op) => keptRow(op),
    open:S.panel?.kind === 'setup' ? S.panel.id : null, sub:setupSub, canAdd:Boolean(S.job?.settings?.machine?.profileId)});
}

// ---------- adding a toolpath ----------

function leaveAdding() {
  if (!S.adding) return false;
  S.adding = null;
  S.suggestion = null;
  // Switching a toolpath's kind and backing out goes back to that toolpath.
  S.selected = S.switching && S.doc?.ops.has(S.switching) ? S.switching : null;
  S.switching = null;
  viewport.setHighlight([]);
  hideKindCard();
  renderTree();
  renderInspector();
  // The filter it was typed in is closed away; keys go back to the view.
  if (document.activeElement?.closest('#right')) viewport.canvas.focus({preventScroll:true});
  return true;
}

// "Add a toolpath" takes over the settings pane for one setup. With a
// toolpath to switch, the same picker changes that toolpath's kind.
function openAdder(setupId, switching = null) {
  S.stage = 'toolpaths';
  if (S.focus && setupId !== S.focus) setFocus(setupId);
  S.sel?.abort.abort();
  S.sel = null;
  pauseChain();
  S.valuePick = S.live = S.orientPick = null;
  S.adding = setupId;
  S.switching = switching;
  S.addFilter = '';
  S.addOpen = new Set();
  S.selected = `add:${setupId}`;
  showSetup(setupId);
  renderTree();
  renderInspector();
  $('#kindfilter')?.focus({preventScroll:true});
  // Switching starts at the kind it is now.
  if (switching) $('#rbody .kindrow.current')?.scrollIntoView({block:'center'});
}

async function loadSuggestion(setup) {
  const job = S.jobId;
  S.suggestion = {setup, rows:null, off:new Set()};
  try {
    const {suggested} = await api.suggestedToolpaths(job, setup);
    if (S.suggestion?.setup !== setup || S.jobId !== job) return;
    S.suggestion.rows = suggested.map((op) => {
      const features = (op.features ?? []).map(featureById).filter(Boolean);
      return {id:op.id, label:op.name || S.manifest.kindLabel(op.kind), why:features.length ? fitSentence(S.manifest, features) : ''};
    });
  } catch (error) {
    if (S.suggestion?.setup !== setup) return;
    S.suggestion.error = error.message;
  }
  if (S.adding === setup) renderAdder();
}

function renderAdder() {
  const setup = S.job.setups.find((x) => x.id === S.adding);
  if (!setup) { S.adding = null; inspector.close(); return; }
  const index = S.job.setups.indexOf(setup);
  inspector.target = {type:'adder', id:S.selected};
  const switching = S.switching && S.doc.ops.get(S.switching);
  inspector.title(switching ? `Change ${switching.name}` : `Add a toolpath · Setup ${index + 1}`);
  hideKindCard();
  // Planning progress re-renders the pane often: an unchanged list is left
  // alone, so a click or a search being typed is not lost under it.
  const html = adderHtml(adderArgs(setup));
  if (html !== S.adderHtml || !$('#kindfilter')) {
    const typing = document.activeElement?.id === 'kindfilter' ? document.activeElement.selectionStart : null;
    S.adderHtml = html;
    inspector.render(html);
    if (typing != null) { const input = $('#kindfilter'); input?.focus({preventScroll:true}); input?.setSelectionRange(typing, typing); }
  }
  inspector.open();
}

// The picker's view (all or only what fits this part) and whether it lists
// experimental toolpaths stay as last chosen.
const ADD_KEY = 'chipwise.wb.adder';
try { Object.assign(S, {addView:'all', addLab:true}, JSON.parse(localStorage.getItem(ADD_KEY) ?? '{}')); } catch { S.addView = 'all'; S.addLab = true; }
function saveAddView() {
  try { localStorage.setItem(ADD_KEY, JSON.stringify({addView:S.addView, addLab:S.addLab})); } catch { /* storage unavailable */ }
}

function adderArgs(setup) {
  const switching = S.switching && S.doc.ops.get(S.switching);
  return {manifest:S.manifest, job:S.job, setup, features:S.features.get(setup.id), filter:S.addFilter, view:S.addView, lab:S.addLab,
    open:S.addOpen ?? new Set(), current:switching ? kindChoice(S.manifest, switching) : null, suggest:!switching,
    suggestion:S.suggestion?.setup === setup.id ? S.suggestion : null};
}

// The card beside the pane for the toolpath row under the pointer or focus.
function showKindCard(row) {
  const card = $('#kindcard');
  const kind = row && S.adding ? S.manifest.kind(row.dataset.kindCard) : null;
  if (!kind) { hideKindCard(); return; }
  const setup = S.job.setups.find((x) => x.id === S.adding);
  const {fits, rank} = adderModel(adderArgs(setup));
  card.innerHTML = kindCardHtml(S.manifest, kind, fits.get(kind.id) ?? [], rank);
  card.hidden = false;
  const pane = $('#right').getBoundingClientRect();
  const at = row.getBoundingClientRect();
  const app = $('#app').getBoundingClientRect();
  card.style.right = `${app.right - pane.left + 12}px`;
  // It stays clear of the timeline along the bottom.
  const floor = ($('#bar')?.getBoundingClientRect().top ?? app.bottom) - app.top - 12;
  const top = Math.min(at.top - app.top - 8, floor - card.offsetHeight);
  card.style.top = `${Math.max(16, top)}px`;
}
function hideKindCard() { const card = $('#kindcard'); if (card) card.hidden = true; }

// Adds a toolpath to the setup: aimed at a feature, or empty, in which case
// it opens and clicks on the part add what it should cut.
// A name no toolpath of the job has yet: the label, then "label 2", ...
function freshName(label) {
  const taken = new Set((S.job?.setups ?? []).flatMap((x) => x.ops.map((op) => op.name)));
  if (!taken.has(label)) return label;
  for (let n = 2; ; n++) if (!taken.has(`${label} ${n}`)) return `${label} ${n}`;
}

function addToSetup(setup, kind, features = []) {
  // One click is one toolpath, however long the queue ahead of it.
  const key = `${setup}|${kind}`;
  S.pendingAdds ??= new Set();
  if (S.pendingAdds.has(key)) return;
  S.pendingAdds.add(key);
  S.adding = null;
  // A preset adds its kind with its settings already chosen.
  const preset = S.manifest.kind(kind)?.create;
  const body = {kind:preset?.kind ?? kind, setup};
  if (preset?.params) body.params = {...preset.params};
  // It is named for the entry picked, so it reads as that in the list.
  if (preset) body.name = freshName(pickerName(S.manifest.kind(kind)));
  // A preset cuts where toolpaths of its kind cut: ahead of the setup's
  // first one planned the same way, so it meets the stock they would.
  if (preset) {
    const planner = (id) => S.manifest.kind(id)?.nativeKind ?? '';
    const ops = S.job.setups.find((x) => x.id === setup)?.ops ?? [];
    const at = ops.findIndex((op) => planner(op.kind) === planner(preset.kind));
    if (at > 0) body.after = ops[at - 1].id;
  }
  // Features it was added for: it starts out cutting them.
  if (features.length) body.targets = features.reduce((t, f) => withTarget(S.manifest, t, f), {});
  // It points the tool the way the setup's last toolpath does, as the next
  // op at a tilted face nearly always cuts that face too.
  const last = (S.job.setups.find((x) => x.id === setup)?.ops ?? []).at(-1);
  const along = last && S.doc.ops.get(last.id)?.orientation;
  if (S.job.rotaryAxes?.length && along && along.kind !== 'setup' && indexes(S.manifest.kind(body.kind))) body.orientation = along;
  toast(`Adding ${S.manifest.kindLabel(kind)}…`);
  enqueue(`Add ${S.manifest.kindLabel(kind)}`, async (id) => {
    const result = await api.commands(id, [{action:'add', body}]);
    const added = result?.op?.id;
    if (added) { S.selected = added; S.fresh = added; }
    return result;
  }).finally(() => S.pendingAdds.delete(key));
}

// The workholding type field the manifest describes.
const fixtureKindField = () => S.manifest.entity('fixture').fields.find((f) => f.write?.path === 'fixture');

// A setup's keep-out items: each change rewrites the job's fixture items.
function changeItems(el, change) {
  const target = inspector.target;
  const setup = target?.type === 'setup' ? target.entity.record : target?.type === 'step' ? S.job.setups.find((x) => x.id === target.setup)
    : target?.type === 'panel' && S.panel?.kind === 'setup' ? setupOf() : null;
  if (!setup) return;
  // Quick edits build on the ones still on their way, not on the last
  // snapshot, so a second edit never puts the first one back (#50).
  const {items, error} = itemsAfter(S.items ?? S.job.fixtures?.items, setup, change);
  if (error) { toast(error, true); el?.focus(); return; }
  const body = {...structuredClone(S.job.fixtures ?? {}), items};
  S.items = items;
  const label = {add:{'toe-clamps':'Add toe clamps', 'fixture-plate':'Add a fixture plate'}[change.preset] ?? 'Add a keep-out block',
    remove:'Remove a fixture block', place:'Place a fixture block'}[change.op] ?? 'Change a fixture block';
  enqueue(label,
    (id) => api.fixtures(id, body)).then(() => { if (S.items === items) S.items = null; });
}
$('#rbody').addEventListener('change', (e) => {
  const part = e.target.dataset.itemPart;
  if (part) changeItems(e.target, {id:e.target.closest('[data-item]').dataset.item, part, value:e.target.value});
});
$('#rbody').addEventListener('click', (e) => {
  const b = e.target.closest('[data-item-op]');
  if (b) changeItems(null, {op:b.dataset.itemOp, preset:b.dataset.itemPreset, id:b.closest('[data-item]')?.dataset.item});
  const at = e.target.closest('[data-item-at]');
  if (at) changeItems(at, {op:'place', id:at.closest('[data-item]').dataset.item, at:at.dataset.itemAt});
});

// The pencil by a toolpath's name reopens the picker to change its kind.
$('#rkind').addEventListener('click', () => {
  const op = S.doc?.ops.get(S.selected);
  if (op) openAdder(S.doc.opSetup.get(op.id), op.id);
});

// Switch off and Delete sit by the name, as Fusion's right-click does on
// the tree; both undo.
const opAct = (name, id = S.selected) => {
  const op = S.doc?.ops.get(id);
  if (op) action({type:'toolpath', op}, name, {});
};
$('#roff').addEventListener('click', () => opAct('toggle'));
$('#rdel').addEventListener('click', () => opAct('delete'));

// Right-click on a toolpath in the tree.
const opMenu = document.createElement('div');
opMenu.className = 'pane opmenu';
opMenu.hidden = true;
opMenu.setAttribute('role', 'menu');
document.body.append(opMenu);
document.addEventListener('contextmenu', (e) => {
  const row = e.target.closest('[data-select][data-type="toolpath"]');
  const op = row && S.doc?.ops.get(row.dataset.select);
  if (!op) { opMenu.hidden = true; return; }
  e.preventDefault();
  opMenu.dataset.op = op.id;
  opMenu.innerHTML = [['toggle', op.enabled === false ? 'Switch on' : 'Switch off'], ['duplicate', 'Duplicate'], ['delete', 'Delete']]
    .map(([name, label]) => `<button role="menuitem" data-opmenu="${name}"${name === 'delete' ? ' class="danger"' : ''}>${label}</button>`).join('');
  opMenu.hidden = false;
  opMenu.style.left = `${Math.min(e.clientX, innerWidth - opMenu.offsetWidth - 8)}px`;
  opMenu.style.top = `${Math.min(e.clientY, innerHeight - opMenu.offsetHeight - 8)}px`;
  opMenu.querySelector('button').focus();
});
opMenu.addEventListener('click', (e) => {
  const b = e.target.closest('[data-opmenu]');
  if (!b) return;
  opMenu.hidden = true;
  opAct(b.dataset.opmenu, opMenu.dataset.op);
});
document.addEventListener('pointerdown', (e) => { if (!opMenu.hidden && !opMenu.contains(e.target)) opMenu.hidden = true; }, true);
opMenu.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.stopPropagation(); opMenu.hidden = true; } });

$('#addbtn').addEventListener('click', () => {
  if (S.job) openAdder(S.focus ?? viewport.active ?? S.job.setups[0]?.id);
});

// "N not machined yet" opens Add a toolpath on the first setup with open
// features, showing the toolpaths that fit them.
$('#jobsum').addEventListener('click', (e) => {
  const choice = e.target.closest('[data-job-field]');
  if (choice && S.job) {
    const field = S.manifest.entity('job').fields.find((f) => f.key === choice.dataset.jobField);
    // Shown at once; the plan catches up in the background.
    for (const b of choice.parentElement.querySelectorAll('button')) {
      b.classList.toggle('on', b === choice);
      b.setAttribute('aria-pressed', String(b === choice));
    }
    edit({type:'job'}, field, choice.dataset.value);
    return;
  }
  const b = e.target.closest('[data-unmachined]');
  if (!b || !S.job) return;
  S.addView = 'fits';
  openAdder(b.dataset.unmachined);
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
  if (!S.adding) return;
  const view = e.target.closest('[data-add-view]');
  if (view) { S.addView = view.dataset.addView; saveAddView(); renderAdder(); return; }
  if (e.target.closest('[data-add-lab]')) { S.addLab = !S.addLab; saveAddView(); renderAdder(); return; }
  // The toolpaths the part's features call for on this setup: listed and
  // ticked first, then the ticked ones added at once.
  if (e.target.closest('[data-add-suggest]')) {
    if (S.suggestion?.setup === S.adding) S.suggestion = null;
    else loadSuggestion(S.adding);
    renderAdder();
    return;
  }
  const tick = e.target.closest('[data-sug-id]');
  if (tick && S.suggestion) {
    S.suggestion.off = new Set(S.suggestion.off);
    if (tick.checked) S.suggestion.off.delete(tick.dataset.sugId); else S.suggestion.off.add(tick.dataset.sugId);
    renderAdder();
    return;
  }
  if (e.target.closest('[data-sug-add]') && S.suggestion?.rows) {
    const {setup, off, rows} = S.suggestion, n = S.job.setups.findIndex((x) => x.id === setup) + 1;
    const skip = suggestionSkipped(rows, off, S.addFilter);
    S.suggestion = null;
    leaveAdding();
    enqueue(`Suggested toolpaths for Setup ${n}`, (id) => api.autoToolpaths(id, setup, skip));
    return;
  }
  // A command opens to its methods, or closes again.
  const expand = e.target.closest('[data-add-expand]');
  if (expand) {
    const id = expand.dataset.addExpand;
    S.addOpen = new Set(S.addOpen);
    if (!S.addOpen.delete(id)) S.addOpen.add(id);
    renderAdder();
    $(`#rbody [data-add-expand="${CSS.escape(id)}"]`)?.focus({preventScroll:true});
    return;
  }
  const b = e.target.closest('[data-add-kind]');
  if (!b || b.disabled) return;
  hideKindCard();
  const switching = S.switching && S.doc.ops.get(S.switching);
  if (switching) {
    S.adding = null;
    S.switching = null;
    S.selected = switching.id;
    switchKind(switching, b.dataset.addKind);
    renderTree();
    renderInspector();
    return;
  }
  const fits = (b.dataset.addFits ?? '').split(' ').filter(Boolean).map(featureById).filter(Boolean);
  addToSetup(S.adding, b.dataset.addKind, fits);
});
$('#rbody').addEventListener('pointerover', (e) => {
  if (!S.adding) return;
  const row = e.target.closest('[data-kind-card]');
  if (row) showKindCard(row);
  const chip = e.target.closest('[data-add-fits]');
  viewport.setHighlight(chip ? chip.dataset.addFits.split(' ').flatMap((id) => featureById(id)?.faces ?? []) : []);
});
$('#rbody').addEventListener('focusin', (e) => {
  const row = S.adding && e.target.closest('[data-kind-card]');
  if (row) showKindCard(row);
});
$('#right').addEventListener('pointerleave', hideKindCard);
$('#rbody').addEventListener('scroll', hideKindCard, {passive:true});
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
  if (e.key === 'Enter') $('#rbody .kindpick:not(:disabled)')?.click();
  if (e.key === 'ArrowDown') { e.preventDefault(); $('#rbody .kindpick:not(:disabled)')?.focus(); }
  if (e.key === 'Escape') leaveAdding();
});
// Arrow keys walk the toolpath rows; Up from the first goes back to the filter.
$('#rbody').addEventListener('keydown', (e) => {
  if (!S.adding || !e.target.classList?.contains('kindpick') || !['ArrowDown', 'ArrowUp'].includes(e.key)) return;
  e.preventDefault();
  const rows = [...$('#rbody').querySelectorAll('.kindpick:not(:disabled)')];
  const at = rows.indexOf(e.target) + (e.key === 'ArrowDown' ? 1 : -1);
  if (at < 0) $('#kindfilter')?.focus(); else rows[Math.min(at, rows.length - 1)]?.focus();
});

// The op as the pane shows it: with clicks on the part that are not planned yet.
function withPending(op) {
  // Made in the plan still being made: its new notes, or why it was refused,
  // ahead of the plan. A made path without notes has none.
  let out = op;
  const made = S.gen?.paths.get(op.id)?.result;
  if (made) {
    const refused = Boolean(made.refused);
    out = {...op, errors:[], refusal:null, ...made,
      status:refused ? 'refused' : op.status === 'refused' ? 'generated' : op.status};
  }
  if (S.pending.has(op.id)) out = {...out, targets:targetsOf(op), resolvedTargets:null};
  for (const [key, entry] of S.pending) {
    const [id, field] = key.split(':');
    if (id === op.id && field) out = {...out, params:{...out.params, [field]:{...stateOf(out.params?.[field]), value:entry.value, source:'override'}}};
  }
  return out;
}

// While a toolpath's picks are being made, a chip over the view says what a
// click takes and how many picks it has, with the one way out.
function syncPickChip() {
  let chip = $('#pickchip');
  const op = viewport.picking && openOp();
  if (!op) { if (chip) chip.hidden = true; return; }
  if (!chip) {
    chip = document.createElement('div');
    chip.id = 'pickchip';
    chip.addEventListener('click', (e) => {
      const b = e.target.closest('button');
      if (!b) return;
      // A chain being drawn is closed, added or dropped from here, where the
      // buttons never move as the draft grows.
      const op = openOp();
      if (b.dataset.chain && op) { chainAction(op, b.dataset.chain, {}); return; }
      S.chain = null;
      S.cutLive = null;
      if (!S.live?.slot) S.live = null;
      viewport.setLines();
      renderInspector();
    });
    document.body.append(chip);
  }
  const mode = activeChain(op)?.mode;
  const box = pickBox(op);
  const t = targetsOf(op);
  const field = box !== 'cut' && box !== 'stock' && S.manifest.fields(op.kind).find((f) => f.key === box);
  const count = field ? 0 : picksFor(op).length + (t.chains?.length ?? 0);
  const what = box === 'stock' ? 'Picking stock contours' : field ? `Picking for ${compound[widgetOf(field)]?.title ?? field.label}` : mode === 'loop' ? 'Picking loops' : mode ? 'Picking a chain' : 'Picking features';
  chip.hidden = false;
  const draft = activeChain(op);
  const spec = S.manifest.kind(op.kind)?.schema?.targets;
  const path = draft?.path;
  let state = count ? `${count} picked` : 'Nothing picked';
  let acts = '<button type="button">Done</button>';
  if (draft && draft.mode !== 'loop' && draft.into !== 'stock') {
    // The draft's state and its three actions, in fixed places.
    const edges = path ? `${path.edges.length} edge${path.edges.length === 1 ? '' : 's'}` : 'No edges yet';
    state = draft.message || (path ? `${path.closed ? 'Closed loop' : draft.join ? 'Closed by a line' : 'Open chain'} · ${edges}` : edges);
    const canJoin = path && !path.closed && spec?.chainClosures?.includes('join');
    const valid = path && !draft.saving && !draft.invalid && (draft.join || spec?.chainKinds?.includes(path.closed ? 'closed' : 'open'));
    acts = `<button type="button" class="q" data-chain="chain-join" ${canJoin ? '' : 'disabled'} aria-pressed="${Boolean(draft.join)}">Close</button>` +
      `<button type="button" data-chain="chain-apply" ${valid ? '' : 'disabled'}>${draft.index == null ? 'Add chain' : 'Save chain'}</button>` +
      `<button type="button" class="q" data-chain="chain-cancel">Cancel</button>`;
  } else if (draft?.message) state = draft.message;
  chip.innerHTML = `<b>${h(what)}</b><small>${h(state)}</small>${acts}`;
}

// Whether the open toolpath shows an earlier plan's result: it is being made
// again, or is made and waits for its simulation.
function updating(id) {
  if (!S.doc?.ops.has(id)) return false;
  return Boolean(S.gen && !S.gen.paths.has(id)) || Boolean(S.timeline.span(id)?.pending);
}

// A thin bar under the open toolpath's name while its result is updating;
// its last path and time stay until the new ones arrive.
function syncBusy() {
  const busy = !S.panel && !S.adding && updating(S.selected);
  const bar = $('#rbusy');
  if (bar.hidden === busy) bar.hidden = !busy;
}

function renderInspector() {
  // Choosing or editing a toolpath works on the bare part.
  viewport.setEditing(Boolean(S.doc?.ops.get(S.selected) || S.adding));
  $('#right').classList.toggle('adding', !!S.adding);
  // The layer switches sit under the pane; the picker uses their room.
  $('#layers').classList.toggle('under', !!S.adding || !!S.panel);
  $('#right').classList.toggle('panel', !!S.panel);
  if (!S.adding) hideKindCard();
  renderPane();
  syncBusy();
  syncPlanes();
  syncSnaps();
  syncPicking();
}

function renderPane() {
  if (S.panel && S.doc) return renderPanel();
  if (S.stage === 'setup' && S.doc) return renderStep();
  if (S.adding && S.doc) return renderAdder();
  if (S.sel && S.doc && !S.selected) return renderSelection();
  if (!S.doc || !S.selected) { inspector.close(); return; }
  const op = S.doc.ops.get(S.selected);
  const ctx = {manifest:S.manifest, job:S.job, items:S.items, features:S.features.get(S.doc.opSetup.get(S.selected) ?? viewport.active),
    focus:S.focus, live:S.live?.op === S.selected ? S.live.key : null, liveSlot:S.live?.op === S.selected ? S.live.slot : null, cutLive:S.cutLive === S.selected,
    pickType:op ? pickMode(op) : null, samePlane:S.samePlane,
    chainDraft:op && S.chain?.op === op.id ? S.chain : null, sameDia:S.sameDia, orientPick:S.orientPick, anglesPending:S.anglesPending, axisAngles:op && S.axisAngles?.get(op.id), valuePick:S.valuePick, geo:geoOf(S.doc.opSetup.get(S.selected) ?? viewport.active),
    pointName:(id, slot, point) => { const n = S.pointNames.get(`${id}:${slot}`); return n && n.point.every((v, i) => Math.abs(v - point[i]) < 1e-3) ? n.name : null; }};
  if (op) {
    lookUpAngles(op);
    return inspector.showOp(ctx, withPending(op));
  }
  const entity = findEntity(S.doc, S.selected);
  if (entity) inspector.showEntity(ctx, entity);
  else inspector.close();
}

// ---------- the job's route ----------

// Moves along the route. The Setup stage opens the step that still needs
// something (zero, until it is set) on the setup in view.
function setStage(stage, {setup, step} = {}) {
  if (stage === 'setup') { openPanel({kind:'setup', id:setup ?? S.routeSetup ?? viewport.active ?? S.job?.setups[0]?.id, tab:'wcs'}); return; }
  if (stage === 'check') { setStage('toolpaths'); openMenu('issues'); return; }
  if (stage === 'post') { setStage('toolpaths'); openMenu('post'); return; }
  S.stage = stage;
  if (stage !== 'setup' || setup && setup !== S.zeroPick) S.zeroPick = null;
  if (stage === 'setup') {
    S.adding = null;
    S.sel?.abort.abort();
    S.sel = null;
    S.routeSetup = setup ?? S.routeSetup ?? S.focus ?? viewport.active ?? S.job?.setups[0]?.id;
    const record = S.job?.setups.find((x) => x.id === S.routeSetup);
    S.step = step ?? (zeroOf(record).set ? S.step ?? gateStep(S.manifest) : gateStep(S.manifest));
    if (S.routeSetup) showSetup(S.routeSetup);
    S.selected = null;
    viewport.undive();
  }
  renderTree();
  renderInspector();
  syncAxis();
}

setItemsRenderer((entity, items, editable) => itemsHtml(entity.record, items ?? S.job.fixtures?.items, editable));

function renderStep() {
  syncAxis();
  if (!S.step) { inspector.close(); return; }
  const card = stepCard({manifest:S.manifest, doc:S.doc, job:S.job, setupId:S.routeSetup, step:S.step, items:S.items, pending:S.typed,
    picking:S.axisPick === S.routeSetup, zeroPicking:S.zeroPick === S.routeSetup, snapBox:S.snapBox ?? 'stock'});
  inspector.showStep(card, S.routeSetup, S.step);
}

// In the Setup stage, a setup on a rotary table shows the line its part
// turns about, long enough to run through the whole part.
function syncAxis() {
  const record = S.panel?.kind === 'setup' ? rotaryOf(setupOf()).on && setupOf()
    : S.stage === 'setup' && S.job?.setups.find((x) => x.id === S.routeSetup);
  const axis = record?.rotaryAxis;
  const bounds = S.job?.file?.modelBounds;
  if (!axis?.point || !axis?.direction || !bounds || viewport.active !== record.id) { viewport.setAxis(null); return; }
  const reach = Math.hypot(...bounds.max.map((v, i) => v - bounds.min[i])) * 0.65;
  const end = (sign) => toWork(record.frame, axis.point.map((v, i) => v + sign * reach * axis.direction[i]));
  viewport.setAxis([end(-1), end(1)]);
}

// Sets a setup's rotary axis from what was clicked: an edge near the cursor
// gives its line, otherwise a round face its axis. The server says when a
// pick has no axis.
function pickAxis(setupId, aim) {
  const edge = aim.feature && S.manifest.feature(aim.feature.kind).address === 'edges' ? aim.feature.id : null;
  const body = edge ? {edge} : aim.hit?.face != null ? {face:String(aim.hit.face)} : null;
  if (!body) return;
  S.axisPick = null;
  enqueue('Set the rotary axis', (id) => api.commands(id, [{action:'setupSettings', target:setupId, body:{rotaryAxis:body}}]));
  renderInspector();
}

// Points a toolpath's tool the way a clicked face or edge points: an edge
// near the cursor gives its direction, otherwise the face its normal or, when
// round, its axis. The server orients a line toward setup Z and says whether
// the rotary axes can turn the part that way.
function pickOrientation(opId, aim) {
  const edge = aim.feature && S.manifest.feature(aim.feature.kind).address === 'edges' ? aim.feature.id : null;
  const face = aim.hit?.face != null ? String(aim.hit.face) : null;
  const body = edge ? {edge} : face ? {face:face.startsWith('face-') ? face : `face-${face}`} : null;
  if (!body) return;
  S.orientPick = null;
  orient(opId, body, 'Set the tool direction');
}

// The part edge nearest the cursor, its points in the setup frame.
function edgeAtCursor(detail) {
  const ladder = ladderOf(viewport.active);
  if (!ladder) return null;
  const r = viewport.canvas.getBoundingClientRect();
  return ladder.nearestEdge((p) => viewport.project(p), detail.x - r.left, detail.y - r.top, null, 12, (p) => viewport.seen(p));
}

// The point of an edge nearest the cursor and how far along the edge it is.
function pointOnEdge(points, detail) {
  const r = viewport.canvas.getBoundingClientRect();
  return nearestOnEdge(points, viewport.projectAll(points), detail.x - r.left, detail.y - r.top);
}

// A value read off the part: an angle from a picked edge (an upright edge
// gives none), a place along a picked edge, or a slope from a picked face.
// The face feature a pick on the part landed on.
function faceAt(hit) {
  if (hit?.face == null) return null;
  const id = String(hit.face);
  return featureById(id.startsWith('face-') ? id : `face-${id}`);
}

// What a click would set a field to, read off the part under the cursor as
// Fusion's selections do: the value, the words the lens shows, and what to
// light. A pick that can't give one says why.
function valueAt(pick, detail) {
  if (pick === 'edgeAngle' || pick === 'startPoint') {
    const edge = edgeAtCursor(detail);
    if (!edge) return null;
    if (pick === 'edgeAngle') {
      const angle = edgeAngle(edge.points);
      return angle == null ? {edge, why:'That edge runs straight up the part. Pick one that runs across it.'}
        : {edge, value:angle, text:`${num(angle, 1)}°`};
    }
    // The start is kept as a place along the picked edge, so it follows the
    // part when the model or the setup changes.
    const place = pointOnEdge(edge.points, detail);
    return place && {edge, value:{edge:edge.id, at:Math.round(place.at * 1e4) / 1e4}, text:`${Math.round(place.at * 100)}% along`};
  }
  // Depth below a traced edge: an edge (a place along it) or a face, kept
  // linked so the planner reads its height on every plan.
  if (pick === 'depthBelow') {
    const edge = edgeAtCursor(detail);
    const place = edge && pointOnEdge(edge.points, detail);
    if (place) return {edge, value:{edge:edge.id, at:Math.round(place.at * 1e4) / 1e4}, text:pickName(edge)};
  }
  const hit = viewport.pick(detail.x, detail.y);
  const face = faceAt(hit);
  if (!hit || !face) return null;
  const name = pickName(face);
  if (pick === 'depthBelow') return {face, value:{face:face.id}, text:name};
  // The deepest place the tool reaches: a face (its lowest point), or with
  // Alt the point clicked. Kept linked, so the stickout follows the stock.
  if (pick === 'reachPoint') {
    if (detail.alt) {
      const setup = S.job.setups.find((x) => x.id === S.doc.opSetup.get(openOp()?.id));
      const point = toModel(setup?.frame, hit.point.toArray()).map((v) => Math.round(v * 1e4) / 1e4);
      return {face, value:{point}, text:`Point on ${name}`};
    }
    return {face, value:{face:face.id}, text:name};
  }
  if (pick === 'faceRadius' || pick === 'faceDiameter') {
    if (!(face.radius > 0)) return {face, why:'Not a round face.'};
    const value = pick === 'faceRadius' ? face.radius : 2 * face.radius;
    return {face, value, text:pick === 'faceRadius' ? `R ${num(value, 3)} mm` : `Ø ${num(value, 3)} mm`};
  }
  if (pick === 'chamferFace') {
    const width = chamferWidth(hit.normal.toArray(), viewport.faceVertices(hit.face));
    return width ? {face, value:width, text:`Width ${num(width, 3)} mm`} : {face, why:'Not a chamfer face.'};
  }
  const slope = faceSlope(hit.normal.toArray());
  return {face, value:slope, text:`${num(slope, 1)}°`};
}

function pickValue({op:opId, key, pick}, detail) {
  const at = valueAt(pick, detail);
  if (!at) return;
  if (at.why) { toast(at.why, true); return; }
  S.valuePick = null;
  viewport.setLines();
  viewport.setHighlight(selectionFaces());
  $('#lens').hidden = true;
  const op = S.doc.ops.get(opId);
  const field = op && S.manifest.fields(op.kind).find((f) => f.key === key);
  enqueue(`Change ${field?.label ?? key}`, (id) => api.editOp(id, opId, {params:{[key]:at.value}}));
  renderInspector();
}

// A direction given as an axis reads as the rotary angles it turns to.
// Before the plan says, ask the machine once, outside the edit queue.
function lookUpAngles(op) {
  if (op.orientation?.kind !== 'tool_axis' || op.readouts?.rotaryIndex || !S.job?.rotaryAxes?.length) return;
  S.axisAngles ??= new Map();
  if (S.axisAngles.has(op.id)) return;
  S.axisAngles.set(op.id, {});
  const job = S.jobId;
  api.axisPreview(job, op.id, {orientation:op.orientation}).then((preview) => {
    if (S.jobId !== job || !preview?.inTravel) return;
    S.axisAngles.set(op.id, preview.angles ?? {});
    if (S.selected === op.id) renderPane();
  }).catch(() => {});
}

// Checks a tool direction against the machine's reach, then keeps it. A
// request is a pick ({face} or {edge}) or a whole orientation.
function orient(opId, request, label) {
  const body = request.kind ? {orientation:request} : request;
  enqueue(label, async (id) => {
    const preview = await api.axisPreview(id, opId, body);
    if (!preview.inTravel) {
      const angles = Object.entries(preview.angles ?? {}).map(([axis, v]) => `${axis} ${Math.round(v * 10) / 10}°`).join(', ');
      toast(preview.codes?.includes('rotary_required') ? 'Out of reach: this machine has no rotary axis.'
        : `Out of reach: the nearest is ${Math.round(preview.errorDeg)}° off, at ${angles}.`, true, 8000);
      renderInspector();
      return preview;
    }
    // The angles it turns to show beside the pick, and a picked axis is kept
    // so From part can come back to it after trying Angles.
    S.axisAngles ??= new Map();
    S.axisAngles.set(opId, preview.angles ?? {});
    if (preview.orientation?.kind === 'tool_axis') { S.lastAxis ??= new Map(); S.lastAxis.set(opId, preview.orientation); }
    return api.editOp(id, opId, {orientation:preview.orientation});
  });
  renderInspector();
}

// ---------- picking a zero ----------

// Whether a click in the view picks the open setup's zero.
function zeroPicking() {
  return Boolean(S.zeroPick) && (S.stage === 'setup' || S.panel?.kind === 'setup') && viewport.active === S.zeroPick;
}

// The snaps of the setup being zeroed. Mid-height snaps only when the
// server's Z zero offers a middle.
function zeroSnaps() {
  const setup = S.job?.setups.find((x) => x.id === S.zeroPick);
  if (!setup) return [];
  const box = S.snapBox ?? 'stock';
  if (box === 'point') return S.partNear ?? [];
  const z = S.manifest.entity('setup').fields.find((f) => f.write?.path === 'origin.z');
  return setupSnaps(setup, {middle:Boolean(z?.choices?.some((c) => c.value === 'center'))}).filter((x) => x.ref === box);
}

// The part's edge snaps for a setup (ends, middles, hole and arc centres),
// worked out once per set of features.
const partSnapCache = new WeakMap();
function partSnaps(setupId) {
  const features = S.features.get(setupId);
  if (!features) return [];
  if (!partSnapCache.has(features)) partSnapCache.set(features, edgeSnaps(features.filter((f) => Array.isArray(f.points))));
  return partSnapCache.get(features);
}

// The part snaps to offer with the cursor here: hole centres always, and
// those round the face under it. Kept, so the markers drawn are the ones
// picked from.
function nearPart(setupId, hit) {
  S.partNear = partSnapsNear(partSnaps(setupId), hit?.face ?? null);
  return S.partNear;
}

// While the Bodies panel is open, the body under the pointer or just
// picked is outlined, and so are the stock and fixture bodies in their
// colours, in the frame of what is in view.
function bodyBoxes() {
  if (S.panel?.kind !== 'bodies' || !S.bodies?.bodies) return [];
  const setup = S.job?.setups.find((x) => x.id === viewport.active);
  const inView = (b) => {
    if (!setup) return b;
    const [p, q] = [toWork(setup.frame, b.min), toWork(setup.frame, b.max)];
    return {min:p.map((v, i) => Math.min(v, q[i])), max:p.map((v, i) => Math.max(v, q[i]))};
  };
  const sel = S.bodies.selection ?? {};
  const of = (id) => S.bodies.bodies.find((b) => b.id === id)?.bounds;
  const out = [];
  for (const [role, ref] of [['stock', 'stock'], ['fixture', 'fixture']]) if (sel[role] != null && of(sel[role])) out.push({box:inView(of(sel[role])), ref});
  if (S.bodyHot != null && of(S.bodyHot)) out.push({box:inView(of(S.bodyHot)), ref:'body'});
  return out;
}

function syncSnaps() {
  const boxes = bodyBoxes();
  if (boxes.length || S.panel?.kind === 'bodies') { viewport.setSnaps([], null, boxes); return; }
  const op = heightPicking();
  if (op) { viewport.setSnaps(heightSnaps(op), S.snapHot); return; }
  if (!zeroPicking()) { viewport.setSnaps(stockHandles(), S.stockHot ?? null, stockBox()); return; }
  const setup = S.job.setups.find((x) => x.id === S.zeroPick);
  const box = S.snapBox ?? 'stock';
  viewport.setSnaps(zeroSnaps(), S.snapHot, box === 'point' ? [] : [{box:box === 'stock' ? setup.stockBounds : setup.partBounds, ref:box}]);
}

// What is under the cursor while picking a zero: the nearest snap on screen,
// or else the point on the part.
function zeroAim(detail) {
  const point = (S.snapBox ?? 'stock') === 'point';
  const under = point ? viewport.pick(detail.x, detail.y) : null;
  if (point) nearPart(S.zeroPick, under);
  const snaps = zeroSnaps();
  const r = viewport.canvas.getBoundingClientRect();
  const at = nearestSnap(snaps, viewport.projectAll(snaps.map((s) => s.point)), {x:detail.x - r.left, y:detail.y - r.top});
  if (at != null) return {index:at, snap:snaps[at]};
  return under ? {hit:under} : {};
}

function zeroHover(detail) {
  const aim = zeroAim(detail);
  const hot = aim.index ?? null;
  const shown = (S.snapBox ?? 'stock') === 'point' ? S.partNear : null;
  if (hot !== S.snapHot || shown !== S.partShown) { S.snapHot = hot; S.partShown = shown; syncSnaps(); }
  viewport.setMarker(aim.hit && !aim.snap ? aim.hit.point : null);
  const lens = $('#lens');
  const text = aim.snap ? aim.snap.label : aim.hit ? 'Point on the part' : '';
  lens.hidden = !text;
  S.hover = null;
  viewport.canvas.style.cursor = text ? 'crosshair' : 'grab';
  if (!text) return;
  const r = viewport.canvas.getBoundingClientRect();
  lens.className = '';
  lens.innerHTML = `<div class="what">${h(text)}</div><div>Click to put the zero here</div>`;
  lens.style.left = `${detail.x - r.left + 16}px`;
  lens.style.top = `${detail.y - r.top + 14}px`;
}

// Puts the zero where the click aims: a snap writes its box point, so the
// zero follows the box; a point on the part writes that model point.
function pickZero(detail) {
  const aim = zeroAim(detail);
  const setup = S.job.setups.find((x) => x.id === S.zeroPick);
  if (!setup || !aim.snap && !aim.hit) return;
  const at = aim.snap?.origin ? null : aim.snap ? aim.snap.point : aim.hit.point.toArray();
  const origin = at ? {custom:toModel(setup.frame, at).map((v) => Math.round(v*1e4)/1e4)} : snapOrigin(aim.snap);
  S.zeroPick = null;
  S.snapHot = null;
  viewport.setMarker(null);
  $('#lens').hidden = true;
  const n = S.job.setups.indexOf(setup) + 1;
  enqueue(`Set Setup ${n}'s zero`, (id) => api.commands(id, [{action:'setupSettings', target:setup.id, body:{origin}}]));
  renderInspector();
}

// Sets a setup's zero, then goes on to its toolpaths.
function acceptZero(setupId, {go = true} = {}) {
  const setup = S.job.setups.find((x) => x.id === setupId);
  if (!setup) return;
  const done = () => {
    if (!go) return;
    const next = firstUnzeroed(S.job);
    if (next && next.id !== setupId) setStage('setup', {setup:next.id, step:gateStep(S.manifest)});
    else { setStage('toolpaths'); showSetup(setupId); }
  };
  if (zeroOf(setup).set) { done(); return; }
  enqueue(`Set Setup ${S.job.setups.indexOf(setup) + 1}'s zero`, (id) => api.commands(id, [{action:'setupSettings', target:setupId, body:zeroBody(setup)}])).then(done);
}

document.addEventListener('click', (e) => {
  const b = e.target.closest('[data-stage],[data-step],[data-step-go],[data-route-setup],[data-zero-accept],[data-zero-suggest],[data-zero-goto],[data-zero-pick],[data-snap-box],[data-axis-pick],[data-axis-reset],[data-axis-use],[data-route-step]');
  if (!b || !S.job) return;
  const d = b.dataset;
  if (d.stage) setStage(d.stage);
  else if (d.step) { S.step = S.step === d.step && !e.shiftKey ? null : d.step; renderTree(); renderInspector(); }
  else if (d.stepGo) { S.step = d.stepGo; renderTree(); renderInspector(); }
  else if (d.routeStep) setStage('setup', {setup:d.routeStep, step:d.stepId});
  else if (d.routeSetup) setStage('setup', {setup:d.routeSetup});
  else if (d.zeroAccept) acceptZero(d.zeroAccept);
  else if (d.zeroSuggest) acceptZero(d.zeroSuggest, {go:false});
  else if (d.zeroGoto) setStage('setup', {setup:d.zeroGoto, step:gateStep(S.manifest)});
  else if (d.axisPick) { S.axisPick = S.axisPick === d.axisPick ? null : d.axisPick; S.zeroPick = null; renderInspector(); }
  else if (d.snapBox) { S.snapBox = d.snapBox; S.zeroPick = d.snapSetup; S.snapHot = null; renderInspector(); }
  else if (d.zeroPick) { S.zeroPick = S.zeroPick === d.zeroPick ? null : d.zeroPick; S.axisPick = null; S.snapHot = null; renderInspector(); }
  else if (d.axisUse) {
    const axis = S.job.setups.find((x) => x.id === d.axisUse)?.rotaryAxis;
    if (axis) enqueue('Set the rotary axis', (id) => api.commands(id, [{action:'setupSettings', target:d.axisUse, body:{rotaryAxis:axisBody(axis)}}]));
  }
  else if (d.axisReset) enqueue('Use the suggested rotary axis', (id) => api.commands(id, [{action:'setupSettings', target:d.axisReset, body:{rotaryAxis:null}}]));
});

// ---------- the job and its setups ----------

// The left pane's head: the file, then the job's machine and its bodies.
function renderJobHead() {
  const job = S.job;
  const name = $('#jobname');
  name.textContent = job?.file?.name ?? 'Job';
  name.classList.toggle('on', S.panel?.kind === 'model');
  name.title = 'The model this job is on';
  const id = job?.settings?.machine?.profileId;
  const machine = S.manifest.library('machines').find((m) => m.id === id);
  const many = (S.bodies?.bodies?.length ?? 0) > 1;
  const on = (kind) => S.panel?.kind === kind ? ' on' : '';
  const material = materialRecords().find((r) => r.id === materialChosen());
  $('#jobhead').innerHTML = `<button class="jh${on('machine')}${machine ? '' : ' need'}" data-jp="machine"><small>Machine</small><b>${h(machine?.name ?? 'Pick a machine')}</b></button>
    ${machine ? `<button class="jh${on('material')}" data-jp="material"><small>Material</small><b>${h(material?.name ?? job?.settings?.material ?? '')}</b></button>` : ''}
    ${many ? `<button class="jh${on('bodies')}" data-jp="bodies"><small>Bodies</small><b>${S.bodies.bodies.length}</b></button>` : ''}`;
}

// The job's material, as the Shop's Materials section has it: saved
// materials first, then the library's.
const materialSection = () => S.manifest.data.shop?.find((s) => s.id === 'materials');
function materialRecords() {
  const section = materialSection();
  return section && shop ? shop.records(section) : S.manifest.library('materials');
}
function materialChosen() {
  const section = materialSection();
  if (section && shop && S.job) { shop.job = S.job; return shop.chosen(section)[0]; }
  return S.job?.settings?.material;
}

// A setup row's second line: its work offset and which way is up.
function setupSub(id) {
  const setup = S.job?.setups.find((s) => s.id === id);
  if (!setup) return '';
  const z = setup.frame?.rotation?.[2] ?? setup.axes?.z?.direction ?? [0, 0, 1];
  const k = [0, 1, 2].find((i) => Math.abs(z[i]) > 0.999);
  const up = rotaryOf(setup).on ? 'A axis' : k == null ? 'tilted' : `${z[k] > 0 ? '+' : '−'}${'XYZ'[k]} up`;
  return `${setup.wcs ?? 'G54'} · ${up}`;
}

$('#jobhead').addEventListener('click', (e) => {
  const b = e.target.closest('[data-jp]');
  if (!b) return;
  const kind = b.dataset.jp;
  if (S.panel?.kind === kind) closePanel();
  else openPanel({kind, role:'part'});
});

$('#jobname').addEventListener('click', () => {
  if (!S.job) return;
  if (S.panel?.kind === 'model') closePanel();
  else openPanel({kind:'model'});
});

// A newer version of the model: compared first, then the job moves onto it
// as a new job when the operator says so. The old job stays as it was.
async function compareModel(file) {
  const id = S.jobId;
  if (!id || !file) return;
  if (S.panel?.kind !== 'model') openPanel({kind:'model'});
  S.reimport = {file, name:file.name};
  renderInspector();
  try {
    const result = await api.reimport(id, file, false);
    const {report} = result;
    if (S.jobId !== id || S.reimport?.file !== file) return;
    const {preview} = result;
    S.reimport = {file, name:file.name, report};
    // The faces the new version changes, lit on the part as it is now, and
    // the new version drawn see-through over it.
    viewport.setHighlight(selectionFaces(), [...(report?.faces?.movedIds ?? []), ...(report?.faces?.lostIds ?? [])]);
    if (preview?.model) {
      const setup = viewport.active || undefined;
      api.mesh(id, 'part', setup, undefined, undefined, preview.model)
        .then((bytes) => { if (S.reimport?.file === file) viewport.setModelGhost(viewport.active, bytes); }).catch(() => {});
    }
  } catch (error) {
    if (S.jobId !== id) return;
    S.reimport = {error:error.message};
  }
  renderInspector();
}

async function useModel() {
  const r = S.reimport;
  if (!r?.report || r.applying) return;
  S.reimport = {...r, applying:true};
  renderInspector();
  try {
    const before = {id:S.jobId, name:S.job?.file?.name ?? 'the previous version'};
    const {jobId} = await api.reimport(S.jobId, r.file, true);
    // The toolpaths keep their ids on the new model, so a marked issue is
    // looked for again in its plan.
    const mark = S.mark;
    // The new version is a new job; undo in it goes back to the old one
    // until it has edits of its own.
    S.swapBack = {from:jobId, to:before.id, name:before.name};
    await attach(jobId);
    S.mark = mark;
    syncMark();
    toast(`The job is on ${r.name} now`);
  } catch (error) {
    S.reimport = {error:error.message};
    renderInspector();
  }
}

// The features a re-import can name: not edges, and not a bare face,
// which a count of faces says as well; each with its hover name.
function movedFeatures() {
  return [...S.features.values()].flat()
    .filter((f) => S.manifest.feature(f.kind)?.address !== 'edges' && !/ face$/i.test(f.name ?? ''))
    .map((f) => ({...f, name:pickName(f)}));
}

// What a detached setup or toolpath is called in the job list.
function entityName(kind, id) {
  if (kind === 'setup') {
    const i = S.job?.setups.findIndex((s) => s.id === id) ?? -1;
    return i >= 0 ? `Setup ${i + 1}` : 'A setup';
  }
  return S.doc?.ops.get(id)?.name ?? 'A toolpath';
}

async function loadBodies() {
  const id = S.jobId;
  for (let wait = 400; wait < 8000; wait *= 1.5) {
    try {
      const bodies = await api.bodies(id);
      if (S.jobId !== id) return;
      S.bodies = bodies;
      viewport.setBodyRoles(bodies.selection ?? {});
      renderTree();
      if (S.panel) renderInspector();
      return;
    } catch (error) {
      // Not analysed yet; a server without bodies says 404.
      if (error.status === 404 || S.jobId !== id) return;
      await new Promise((resolve) => setTimeout(resolve, wait));
    }
  }
}

function openPanel(panel) {
  if (!panel || panel.kind === 'setup' && !S.job?.setups.some((s) => s.id === panel.id)) return;
  leaveAdding();
  S.sel?.abort.abort();
  S.sel = null;
  S.selected = null;
  S.panel = panel;
  disarm();
  S.zeroPick = null;
  S.snapHot = null;
  // The setup a panel is open on stays in view whatever the playhead does.
  viewport.pinned = panel.kind === 'setup' ? panel.id : null;
  if (panel.kind === 'setup') showSetup(panel.id);
  renderTree();
  renderInspector();
  syncSnaps();
}

function closePanel() {
  S.panel = null;
  viewport.pinned = null;
  if (S.reimport) viewport.setModelGhost(null, null);
  S.reimport = null;
  disarm();
  S.zeroPick = null;
  S.snapHot = null;
  $('#lens').hidden = true;
  syncSnaps();
  renderTree();
  renderInspector();
}

function disarm() {
  S.armed = null;
  S.pendingX = null;
  viewport.setLines();
  viewport.setHighlight(selectionFaces());
}

function renderPanel() {
  const panel = S.panel;
  if (panel.kind === 'machine') {
    inspector.showPanel('Machine', machineHtml(S.manifest.library('machines'), S.job?.settings?.machine?.profileId, panel.asking ?? null));
    return;
  }
  if (panel.kind === 'material') {
    inspector.showPanel('Material', materialHtml(materialRecords(), materialChosen()));
    return;
  }
  if (panel.kind === 'model') {
    inspector.showPanel(S.job?.file?.name ?? 'Model', modelHtml({features:movedFeatures(), file:S.job?.file?.name ?? 'the model', reimport:S.reimport,
      setups:S.job?.setups.length ?? 0, ops:S.doc?.ops.size ?? 0, names:entityName}));
    return;
  }
  if (panel.kind === 'bodies') {
    inspector.showPanel('Bodies', bodiesHtml(S.bodies, panel.role));
    syncSnaps();
    return;
  }
  const setup = S.job.setups.find((s) => s.id === panel.id);
  if (!setup) { closePanel(); return; }
  const index = S.job.setups.indexOf(setup);
  let fields = [], extra = '';
  if (panel.tab === 'hold' && !rotaryOf(setup).on) {
    const card = stepCard({manifest:S.manifest, doc:S.doc, job:S.job, setupId:setup.id, step:'fixture', items:S.items, nav:false, pending:S.typed, omit:['fixture']});
    fields = card.fields;
    extra = card.html;
  }
  const holdKinds = fixtureKindField()?.choices ?? [];
  const html = panelHtml({shortest:shortestBar(setupNow(setup), stockNow()), holdKinds, tab:panel.tab, job:{...S.job, settings:{...S.job.settings, stock:stockNow()}}, setup:setupNow(setup), index, bodies:S.bodies, fixtureBody:S.bodies?.selection?.fixture ?? null, fields:extra,
    orient:S.orient.get(setup.id) ?? 'zx', armed:S.armed, pendingX:S.pendingX, zeroPick:zeroPicking(), snapBox:S.snapBox ?? 'stock', rotary:rotaryOf(setup)});
  syncAxis();
  inspector.showPanel(`Setup ${index + 1}`, html, fields);
}

// While the Stock tab is open, the stock is drawn round the part, as it
// will be after a handle drag still under way.
// Otherwise the stock of the setup in view stays outlined while
// toolpaths are made, unless the stock layer is off.
function stockBox() {
  const panel = S.panel?.kind === 'setup' && S.panel.tab === 'stock' && setupOf();
  const setup = panel || viewport.layers.stock && S.job?.setups.find((x) => x.id === viewport.active);
  if (!setup?.stockBounds) return [];
  const stock = stockNow();
  const axis = stock.mode === 'cylinder' ? axisMap(setup.frame?.rotation).findIndex(({k}) => k === 'xyz'.indexOf(stock.axis ?? 'z')) : null;
  return [{box:S.stockDrag?.box ?? setup.stockBounds, ref:'stock', axis}];
}

// The handles that size relative stock by dragging, in the setup frame: one
// on each side that has an allowance, or on a round bar its side and ends.
function stockHandles() {
  const setup = S.panel?.kind === 'setup' && S.panel.tab === 'stock' && S.job.setups.indexOf(setupOf()) === 0 && setupOf();
  if (!setup?.stockBounds || zeroPicking()) return [];
  const stock = stockNow();
  const {kind, mode} = stockKind(stock, S.bodies);
  if (mode !== 'rel') return [];
  const box = S.stockDrag?.box ?? setup.stockBounds, rot = setup.frame?.rotation;
  const mid = [0, 1, 2].map((i) => (box.min[i] + box.max[i])/2);
  const at = (i, end) => { const p = [...mid]; p[i] = end; return p; };
  const out = [];
  if (kind === 'round') {
    const axis = axisMap(rot).findIndex(({k}) => k === 'xyz'.indexOf(stock.axis ?? 'z'));
    const side = [0, 1, 2].find((i) => i !== axis);
    out.push({key:'radial', i:side, sign:1, axis, point:at(side, box.max[side]), value:stock.grow ?? 2});
    for (const sign of [-1, 1]) out.push({key:'ends', i:axis, sign, point:at(axis, sign > 0 ? box.max[axis] : box.min[axis]), value:stock.ends ?? 1});
  } else {
    relativeRows(stock, rot).forEach((row, i) => {
      for (const sign of [-1, 1]) {
        if (row.side === (sign > 0 ? 'n' : 'p')) continue;
        out.push({key:`rel.${i}`, i, sign, side:row.side, point:at(i, sign > 0 ? box.max[i] : box.min[i]), value:row.amt});
      }
    });
  }
  return out.map((hnd) => ({...hnd, kind:'corner', ref:'stock', label:'Drag to size the stock'}));
}

// A press on a stock handle starts sizing the stock with it.
viewport.grab = (x, y) => {
  const handles = stockHandles();
  if (!handles.length) return null;
  const r = viewport.canvas.getBoundingClientRect();
  const at = nearestSnap(handles, viewport.projectAll(handles.map((hnd) => hnd.point)), {x:x - r.left, y:y - r.top});
  if (at == null) return null;
  const hnd = handles[at];
  const dir = [0, 0, 0];
  dir[hnd.i] = hnd.sign;
  const [p0, p1] = viewport.projectAll([hnd.point, hnd.point.map((v, k) => v + dir[k]*10)]);
  return {...hnd, x, y, px:[(p1.x - p0.x)/10, (p1.y - p0.y)/10], base:setupOf().stockBounds};
};

viewport.addEventListener('grab', ({detail:{grab, x, y, done}}) => {
  const [px, py] = grab.px, len = px*px + py*py;
  if (len < 1e-6) return;
  const value = Math.max(0, Math.round((grab.value + ((x - grab.x)*px + (y - grab.y)*py)/len)*2)/2);
  const grow = value - grab.value;
  const box = {min:[...grab.base.min], max:[...grab.base.max]};
  if (grab.key === 'radial') {
    // The bar's section grows all round its axis.
    for (const k of [0, 1, 2].filter((k) => k !== grab.axis)) { box.min[k] -= grow; box.max[k] += grow; }
  } else {
    // A centred allowance moves both sides; the ends move together.
    const both = grab.key === 'ends' || grab.side === 'c';
    if (grab.sign > 0 || both) box.max[grab.i] += grow;
    if (grab.sign < 0 || both) box.min[grab.i] -= grow;
  }
  S.stockDrag = done ? null : {box};
  if (done && grow) panelNumber(grab.key, value);
  const input = $(`[data-sp-num="${CSS.escape(grab.key)}"]`, $('#rbody'));
  if (input) input.value = String(value);
  syncSnaps();
});

// A new setup: the first looks down on the part as modelled, the next ones
// from underneath. It opens on its WCS tab.
function addSetup() {
  if (!S.job?.settings?.machine?.profileId) { openPanel({kind:'machine'}); return; }
  const n = S.job.setups.length;
  enqueue('Add a setup', async (id) => {
    const result = await api.addSetup(id, n ? {faceUp:'bottom'} : {});
    const added = result?.setup?.id ?? result?.setupId;
    if (result?.job) apply(result.job);
    if (added) {
      openPanel({kind:'setup', id:added, tab:'wcs'});
      // A turned part on a machine with a rotary starts on the 4th axis: its
      // own round faces (not its bores) give the axis, and its section
      // across that axis is about as wide as it is deep.
      const setup = S.job.setups.find((x) => x.id === added);
      const line = setup?.rotaryAxis, axis = lineAxis(line?.direction);
      if (axis && rotaryOf(setup).machine && ['cylinder', 'bar'].includes(line.suggestedFrom) && roundSection(modelBounds(), axis)) {
        turnOnBar(setup, axis, '4th-axis setup');
      }
    }
    return result;
  });
}

// A round bar's diameter as the server sizes it (the box that holds the
// bar in the setup's axes), else as the panel works it out.
function barDiameterNow(setup, stock, bounds) {
  const along = axisMap(setup.frame?.rotation).findIndex(({k}) => k === 'xyz'.indexOf(stock.axis ?? 'z'));
  return setup.stockSize?.[(along + 1) % 3] ?? roundDiameter(stock, bounds);
}

// A round bar's length as the server sizes it, chuck stick-out included.
function barLengthNow(setup, stock, fallback) {
  const along = axisMap(setup.frame?.rotation).findIndex(({k}) => k === 'xyz'.indexOf(stock.axis ?? 'z'));
  return setup.stockSize?.[along] ?? fallback;
}

// The shortest bar a turning setup can hold: the part, the jaws' grip and
// the stick-out beyond them.
function shortestBar(setup, stock) {
  const b = modelBounds();
  if (!rotaryOf(setup).on || !b || stock.mode !== 'cylinder') return null;
  const k = 'xyz'.indexOf(stock.axis ?? 'z');
  return b.max[k] - b.min[k] + (setup.chuck?.grip ?? 0) + (setup.chuck?.stickOut ?? 0);
}

// Whether a part's section across a model axis is near square, as a part
// turned from bar is.
function roundSection(bounds, axis) {
  if (!bounds) return false;
  const [a, b] = [0, 1, 2].filter((i) => i !== 'xyz'.indexOf(axis)).map((i) => bounds.max[i] - bounds.min[i]);
  return Math.min(a, b) > 0 && Math.max(a, b) / Math.min(a, b) < 1.25;
}

// An edit to the open setup.
function editSetup(label, body) {
  const id = S.panel?.id;
  if (!id) return;
  const entry = {body:{...S.typedSetups.get(id)?.body, ...body}, done:false};
  S.typedSetups.set(id, entry);
  // Turning the setup re-poses the part; the camera stays put (Home fits it).
  return enqueue(label, (job) => api.editSetup(job, id, body)).then(() => { entry.done = true; });
}

// The job's stock: every key written, so one kind's values never linger
// under another's.
const STOCK_KEYS = ['sides', 'perSide', 'top', 'bottom', 'size', 'min', 'max', 'axis', 'diameter', 'ends', 'height', 'grow'];
function setStock(label, stock) {
  const body = Object.fromEntries(STOCK_KEYS.map((k) => [k, null]));
  const entry = {stock:{...body, ...stock}, done:false};
  S.typedStock = entry;
  enqueue(label, (id) => api.settings(id, {stock:entry.stock})).then(() => { entry.done = true; });
}

// The job's stock and a setup as the panel shows them: with the panel's
// edits that wait behind a plan, since snapshots taken meanwhile lag.
const stockNow = () => S.typedStock?.stock ?? S.job?.settings?.stock ?? {};
function setupNow(setup) {
  const body = setup && S.typedSetups.get(setup.id)?.body;
  if (!body) return setup;
  const out = {...setup};
  for (const k of ['wcs', 'chuck', 'rotaryReversed']) if (k in body) out[k] = body[k];
  if (body.origin) {
    const {offset, x} = body.origin;
    out.origin = {...setup.origin, ...(offset ? {offset} : {}), ...(x ? {x} : {})};
  }
  return out;
}

// The setup's X laid along a model direction, which the rotary turns
// about. A direction along the setup's Z, such as a bar standing up, lays
// the part down first: the old Y becomes Z.
function alongX(setup, direction) {
  const rows = setup.frame?.rotation ?? [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  const upright = Math.abs(direction.reduce((sum, v, i) => sum + v * rows[2][i], 0)) > 0.999;
  return {...(upright ? {z:{direction:rows[1]}} : {}), x:{direction}};
}

// The part held on the rotary as a bar along one of its own axes: the A
// axis through the middle of the part, the setup's X along it, a chuck and
// tailstock instead of the vise, and stock a round bar along it (the
// server sticks its chuck end out past the jaws).
function turnOnBar(setup, axis, label) {
  const candidate = setup.rotaryAxis?.candidates?.find((c) => c.axis === axis);
  if (!candidate) return;
  const {point, direction} = candidate;
  const chuck = {...setup.chuck, tailstock:setup.chuck?.tailstock ?? true};
  editSetup(label, {threeAxis:false, ...alongX(setup, direction), rotaryAxis:{point, direction}, fixture:'none', chuck});
  barStock(axis);
}

// Round stock along the bar's axis.
function barStock(axis) {
  const stock = stockNow();
  if (stockKind(stock, S.bodies).kind === 'body') return;
  const ends = stock.ends ?? 1;
  if (stock.mode === 'cylinder' && stock.axis === axis) return;
  const fixed = stock.mode === 'cylinder' && stock.grow == null;
  setStock('Round bar along the A axis', fixed ? roundStock({axis, mode:'fixed', diameter:stock.diameter}, modelBounds())
    : {mode:'cylinder', axis, grow:stock.mode === 'cylinder' ? stock.grow ?? 2 : 2, ends});
}

// The A axis from a picked round face or edge, with the setup's X along
// it (the server lays the part down for a pick along the setup's Z).
async function aFromPick(setup, pick) {
  const rotaryAxis = pick.startsWith('edge-') ? {edge:pick} : {face:pick};
  const chuck = {...setup.chuck, tailstock:setup.chuck?.tailstock ?? true};
  await editSetup('A axis from the part', {threeAxis:false, x:{pick}, rotaryAxis, fixture:'none', chuck});
  // A bar follows its axis when that runs along one of the part's.
  const axis = lineAxis(setupOf()?.rotaryAxis?.direction);
  if (axis) barStock(axis);
}

// The setting for a rotary line as the server shows it: its pick, or the
// line itself.
const axisSetting = (axis) => axis.face != null ? {face:axis.face} : axis.edge != null ? {edge:axis.edge} : {point:axis.point, direction:axis.direction};

// A setup on the job's rotary: whether the machine has one, whether the
// setup turns on it (a set line, or bar stock about its own axis), and the
// line as the server reads it.
function rotaryOf(setup) {
  const id = S.job?.settings?.machine?.profileId;
  const machine = !!S.manifest.library('machines').find((m) => m.id === id)?.rotaryAxes?.length;
  const axis = setup?.rotaryAxis ?? null;
  return {machine:machine && !!axis, on:!setup.threeAxis && !!axis?.zeroOnAxis, sign:S.job?.settings?.rotarySignStatus ?? null, bar:axis?.suggestedFrom === 'bar' && axis.source !== 'set', axis};
}

function setupOf(panel = S.panel) { return S.job?.setups.find((s) => s.id === panel?.id); }
const modelBounds = () => S.job?.file?.modelBounds ?? S.job?.file?.bounds;

// A numeric control in the panel moved to `value`.
function panelNumber(key, value) {
  const setup = setupNow(setupOf());
  if (!setup || !Number.isFinite(value)) return;
  const stock = stockNow();
  const rot = setup.frame?.rotation;
  const [name, at] = key.split('.');
  if (name === 'shift') {
    const offset = [...(setup.origin?.offset ?? [0, 0, 0])];
    offset[+at] = value;
    editSetup('Shift the zero', {origin:{...originOf(setup), offset}});
  } else if (name === 'chuck') {
    editSetup('Chuck size', {chuck:{...setup.chuck, [at]:Math.max(0, value)}});
  } else if (name === 'rel') {
    const rows = relativeRows(stock, rot);
    rows[+at].amt = Math.max(0, value);
    setStock(`Stock ${rows[+at].axis} allowance`, relativeStock(rows, rot));
  } else if (name === 'size') {
    const size = toSetup(stock.size ?? setup.stockSize ?? [0, 0, 0], rot);
    size[+at] = Math.max(1, value);
    setStock('Stock size', {mode:'box', size:setupToModel(size, rot)});
  } else if (['radial', 'ends', 'diameter', 'length'].includes(name)) {
    const mode = stock.grow != null ? 'rel' : 'fixed';
    const round = {axis:stock.axis ?? 'z', mode, radial:stock.grow ?? 2, ends:stock.ends ?? 1, diameter:roundDiameter(stock, modelBounds()), length:stock.height, [name]:Math.max(0, value)};
    setStock(`Stock ${name}`, roundStock(round, modelBounds()));
  }
}

// The origin as the setup has it, to edit one part of it.
function originOf(setup) {
  const o = setup.origin ?? {};
  return Array.isArray(o.custom) ? {custom:o.custom, offset:o.offset} : {x:o.x, y:o.y, z:o.z, ref:o.reference ?? 'stock', offset:o.offset};
}

function panelAction(act, v, b) {
  const panel = S.panel;
  if (act === 'machine-no') { S.panel = {...panel, asking:null}; renderInspector(); return; }
  if (act === 'machine' || act === 'machine-yes') {
    const was = S.job.settings?.machine?.profileId;
    const first = !was;
    if (v === was) { S.panel = {...panel, asking:null}; renderInspector(); return; }
    // A job that has a machine changes it only on a second, deliberate press.
    if (!first && act === 'machine') { S.panel = {...panel, asking:v}; renderInspector(); return; }
    S.panel = {...panel, asking:null};
    const named = (id) => S.manifest.library('machines').find((m) => m.id === id)?.name ?? id;
    enqueue(first ? 'Pick the machine' : `Machine: ${named(v)}`, (id) => api.settings(id, {machine:{profileId:v}})).then(() => {
      if (!first) toast(`Machine changed from ${named(was)} to ${named(v)}. Undo puts it back.`);
      if (!first || S.job?.setups.length) return;
      if ((S.bodies?.bodies?.length ?? 0) > 1) openPanel({kind:'bodies', role:'part'});
      else addSetup();
    });
    return;
  }
  if (act === 'material') {
    const record = materialRecords().find((r) => r.id === v);
    if (record && materialSection()) useRecord(materialSection(), record);
    return;
  }
  if (act === 'pickmodel') { $('[data-sp-file]', $('#rbody'))?.click(); return; }
  if (act === 'notnow') { S.reimport = null; viewport.setHighlight(selectionFaces()); viewport.setModelGhost(null, null); renderInspector(); return; }
  if (act === 'usemodel') { useModel(); return; }
  if (act === 'role') { S.panel = {...panel, role:v}; renderInspector(); return; }
  if (act === 'body' || act === 'unbody') {
    const role = act === 'body' ? panel.role : v;
    const selection = {...(S.bodies?.selection ?? {})};
    for (const r of ['part', 'stock', 'fixture']) if (act === 'body' && selection[r] === +v) selection[r] = null;
    selection[role] = act === 'body' ? +v : null;
    S.bodyHot = act === 'body' ? +v : null;
    enqueue(act === 'body' ? `Body ${+v + 1} is the ${role}` : `No ${role} body`, (id) => api.pickBodies(id, selection)).then(loadBodies);
    syncSnaps();
    return;
  }
  const setup = setupNow(setupOf());
  if (!setup) return;
  const rot = setup.frame?.rotation;
  const stock = stockNow();
  if (act === 'tab') { S.panel = {...panel, tab:v}; disarm(); S.zeroPick = null; renderInspector(); return; }
  if (act === 'done') { closePanel(); return; }
  if (act === 'delete') {
    const n = S.job.setups.findIndex((x) => x.id === setup.id) + 1;
    enqueue(`Delete Setup ${n}`, (id) => api.deleteSetup(id, setup.id, {withOps:true})).then(() => closePanel());
    return;
  }
  if (act === 'orient') {
    S.orient.set(setup.id, v);
    disarm();
    if (v === 'model') editSetup('Orientation as modelled', {faceUp:'top'});
    else { S.armed = AXIS_FIRST[v]; renderInspector(); }
    return;
  }
  if (act === 'arm') { const on = S.armed === v; disarm(); S.armed = on ? null : v; S.zeroPick = null; renderInspector(); return; }
  if (act === 'flip') { editSetup(`Flip ${v.toUpperCase()}`, {flip:v}); return; }
  if (act === 'turn') { editSetup('Turn 90° about Z', {turn:1}); return; }
  if (act === 'reset') { S.orient.set(setup.id, 'model'); disarm(); editSetup('Orientation as modelled', {faceUp:'top'}); return; }
  if (act === 'zero') {
    disarm();
    const same = S.zeroPick === setup.id && (S.snapBox ?? 'stock') === v;
    S.snapBox = v;
    S.zeroPick = same ? null : setup.id;
    S.snapHot = null;
    renderInspector();
    return;
  }
  if (act === 'wcs') { editSetup(`Work offset ${v}`, {wcs:v}); return; }
  if (act === 'axes') {
    disarm();
    // Back in the first workholding the manifest offers, zeroed on the
    // stock's top front-left corner.
    if (v === '3') {
      const fixture = fixtureKindField()?.choices?.[0]?.value ?? null;
      editSetup('3-axis setup', {threeAxis:true, chuck:null, fixture, origin:{x:'min', y:'min', z:'stockTop', ref:'stock'}});
      return;
    }
    turnOnBar(setup, defaultBarAxis(setup.rotaryAxis?.candidates, stock), '4th-axis setup');
    return;
  }
  if (act === 'abar') { disarm(); turnOnBar(setup, v, `A along the part's ${v.toUpperCase()}`); return; }
  if (act === 'arev') { editSetup('Turn the part end for end', {rotaryReversed:!setup.rotaryReversed}); return; }
  if (act === 'asign') {
    enqueue(`A+ turns ${v === '1' ? 'counter-clockwise' : 'clockwise'}`, (id) => api.settings(id, {machine:{...S.job.settings.machine, rotarySign:+v}}));
    return;
  }
  if (act === 'hkind') {
    // Clamps or a plate come with blocks to size and place, unless the
    // setup has some already.
    const label = fixtureKindField()?.choices?.find((c) => c.value === v)?.label ?? v;
    editSetup(`Workholding: ${label}`, {fixture:v});
    const preset = {clamps:'toe-clamps', plate:'fixture-plate'}[v];
    const own = (S.items ?? S.job.fixtures?.items ?? []).filter((item) => forSetup(item, setup.id));
    if (preset && !own.length) changeItems(null, {op:'add', preset});
    return;
  }
  if (act === 'hold') { editSetup(v === 'tail' ? 'Chuck and tailstock' : 'Chuck only', {chuck:{...setup.chuck, tailstock:v === 'tail'}}); return; }
  if (act === 'ax0') { editSetup(`X0 at the ${v === 'center' ? 'middle' : v === 'min' ? 'left end' : 'right end'}`, {origin:{x:v, y:'center', z:'center', ref:'stock', offset:setup.origin?.offset}}); return; }
  if (act === 'step') {
    const input = $(`[data-sp-num="${CSS.escape(b.dataset.key)}"]`, $('#rbody'));
    panelNumber(b.dataset.key, Math.round((parseFloat(input?.value) + parseFloat(b.dataset.d)) * 100) / 100);
    return;
  }
  if (act === 'skind' || act === 'smode') {
    const now = stockKind(stock, S.bodies);
    const kind = act === 'skind' ? v : now.kind, mode = act === 'smode' ? v : now.mode || 'rel';
    if (kind === now.kind && mode === now.mode) return;
    // A bar on the rotary runs along the setup's X, as the A axis does;
    // otherwise along the part's longest side.
    if (kind === 'round') {
      const b = modelBounds();
      const longest = 'xyz'[[0, 1, 2].reduce((k, i) => b.max[i] - b.min[i] > b.max[k] - b.min[k] ? i : k, 2)];
      const {machine, on} = rotaryOf(setup);
      const axis = stock.mode === 'cylinder' ? stock.axis ?? 'z' : on ? modelAxisOf('x', rot) : longest;
      // Between relative and fixed the bar keeps its size.
      const k = 'xyz'.indexOf(axis), extent = b.max[k] - b.min[k];
      const round = stock.mode !== 'cylinder' ? {axis, mode}
        : mode === 'fixed' ? {axis, mode, diameter:Math.ceil(barDiameterNow(setup, stock, b) * 10) / 10, length:Math.ceil(barLengthNow(setup, stock, extent + 2 * (stock.ends ?? 1)))}
        : {axis, mode, ends:Math.max(1, ((stock.height ?? extent) - extent) / 2), radial:Math.max(0, ((stock.diameter ?? 0) - (roundDiameter({axis, grow:0}, b) ?? 0)) / 2) || 2};
      setStock('Round stock', roundStock(round, b));
      // A 3-axis setup stays 3-axis: the bar is held still, not turned.
      if (machine && !on && !setup.threeAxis) editSetup('Hold the bar still', {threeAxis:true});
    }
    else if (mode === 'fixed') setStock('Fixed stock size', {mode:'box', size:(setup.stockSize ?? [0, 0, 0]).map((x) => Math.ceil(x))});
    else setStock('Stock relative to the part', {mode:'offset', sides:2, top:1, bottom:1});
    return;
  }
  if (act === 'raxis') {
    const mode = stock.grow != null ? 'rel' : 'fixed';
    setStock(`Round stock along ${v.toUpperCase()}`, roundStock({axis:modelAxisOf(v, rot), mode, radial:stock.grow ?? 2, ends:stock.ends ?? 1, diameter:roundDiameter(stock, modelBounds())}, modelBounds()));
    return;
  }
  if (act.startsWith('side.')) {
    const rows = relativeRows(stock, rot);
    const i = +act.split('.')[1];
    rows[i].side = v;
    setStock(`Stock ${rows[i].axis} ${v === 'c' ? 'both sides' : v === 'p' ? 'plus side' : 'minus side'}`, relativeStock(rows, rot));
    return;
  }
}

const AXIS_FIRST = {zx:'z', zy:'z', xy:'x'};
const AXIS_NEXT = {zx:{z:'x'}, zy:{z:'y'}, xy:{x:'y'}};

$('#right').addEventListener('click', (e) => {
  const b = e.target.closest('[data-sp]');
  if (!b || !S.panel || b.disabled) return;
  panelAction(b.dataset.sp, b.dataset.v, b);
});
$('#right').addEventListener('pointerover', (e) => {
  if (S.panel?.kind !== 'bodies') return;
  const row = e.target.closest('[data-sp="body"]');
  const hot = row ? +row.dataset.v : null;
  if (hot !== S.bodyHot && (row || !e.target.closest('[data-sp]'))) { S.bodyHot = hot; syncSnaps(); }
});
$('#right').addEventListener('change', (e) => {
  if (e.target.matches?.('[data-sp-file]')) {
    compareModel(e.target.files?.[0]);
    // Cleared, so choosing the same file again (saved over since) is a change.
    e.target.value = '';
    return;
  }
  const key = e.target.dataset?.spNum;
  if (key && S.panel) panelNumber(key, parseFloat(e.target.value));
});
$('#right').addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && e.target.dataset?.spNum) e.target.blur();
});

// Over a stock handle the cursor says it drags, and the handle lights.
function stockHover(detail) {
  const handles = stockHandles();
  if (!handles.length) return false;
  const r = viewport.canvas.getBoundingClientRect();
  const hot = nearestSnap(handles, viewport.projectAll(handles.map((hnd) => hnd.point)), {x:detail.x - r.left, y:detail.y - r.top}) ?? null;
  if (hot !== S.stockHot) { S.stockHot = hot; syncSnaps(); }
  if (hot == null) return false;
  $('#lens').hidden = true;
  viewport.canvas.style.cursor = 'grab';
  return true;
}

// A face or edge clicked while an axis is armed sets that axis. In X + Y
// the X waits for the Y, since together they make Z.
function pickSetupAxis(aim) {
  const edge = aim.feature && S.manifest.feature(aim.feature.kind).address === 'edges' ? String(aim.feature.id) : null;
  const face = aim.hit?.face != null ? String(aim.hit.face) : null;
  const pick = edge ? (edge.startsWith('edge-') ? edge : `edge-${edge}`) : face ? (face.startsWith('face-') ? face : `face-${face}`) : null;
  const setup = setupOf();
  if (!pick || !setup) return;
  if (S.armed === 'a') {
    disarm();
    renderInspector();
    aFromPick(setup, pick);
    return;
  }
  const mode = S.orient.get(setup.id) ?? 'zx';
  const axis = S.armed;
  const next = AXIS_NEXT[mode]?.[axis] ?? null;
  if (mode === 'xy' && axis === 'x') { S.pendingX = pick; S.armed = 'y'; renderInspector(); return; }
  const body = mode === 'xy' && axis === 'y' && S.pendingX ? {x:{pick:S.pendingX}, y:{pick}} : {[axis]:{pick}};
  disarm();
  S.armed = next;
  editSetup(`${axis.toUpperCase()} from the part`, body);
  renderInspector();
}

// While an axis is armed, the edge near the cursor or else the face under
// it lights up: what a click would aim the axis along.
function axisHover(detail) {
  $('#lens').hidden = true;
  S.hover = null;
  const aim = aimAtCursor(detail);
  const edge = aim.feature && S.manifest.feature(aim.feature.kind).address === 'edges';
  viewport.setLines(edge ? edgeLines(aim.feature) : []);
  viewport.setHighlight(selectionFaces(), !edge && aim.hit?.face != null ? [aim.hit.face] : []);
  viewport.canvas.style.cursor = aim.hit || edge ? 'crosshair' : 'grab';
}

// ---------- height planes ----------

// The open toolpath's heights: its control, its value, its readout and the
// frame of the setup it belongs to. Null when it takes no heights.
function heightsOf(op) {
  const field = S.manifest.fields(op.kind).find((f) => compound[widgetOf(f)] === compound.heights);
  if (!field) return null;
  const setup = S.job.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  return {field, block:S.manifest.kind(op.kind)?.schema?.heights, value:stateOf(op.params?.[field.key]).value,
    readout:op.readouts?.[field.key], frame:setup?.frame};
}

// While the step holding the open toolpath's heights is open, its planes cross
// the part: one per height, the hovered or picked one stronger, plus the
// level under the cursor while picking.
function rectanglePlane(op) {
  if (!op || op.orientation || S.doc.opSetup.get(op.id) !== viewport.active) return [];
  const field = S.manifest.fields(op.kind).find(f => compound[widgetOf(f)]?.editor && f.editable);
  if (!field || !inspector.stepOpen(S.manifest.operationRoute.find(step => step.targets)?.id)) return [];
  const rect = stateOf(withPending(op).params?.[field.key]).value;
  if (!rect || ![rect.minX,rect.maxX,rect.minY,rect.maxY].every(Number.isFinite)) return [];
  const setup = S.job.setups.find(s => s.id === viewport.active);
  const z = setup?.partBounds?.max?.[2];
  if (!Number.isFinite(z)) return [];
  const corners = [[rect.minX,rect.minY,z],[rect.maxX,rect.minY,z],[rect.maxX,rect.maxY,z],[rect.minX,rect.maxY,z]];
  return [{corners,triangles:[],color:'#8fd6ff',label:'Cutter-center limits',text:'Setup XY'}];
}

function syncPlanes() {
  const op = S.doc && S.selected && S.doc.ops.get(S.selected);
  const info = op && S.doc.opSetup.get(op.id) === viewport.active && heightsOf(withPending(op));
  const limits = rectanglePlane(op);
  const chart = info && inspector.stepOpen(info.field.step) && info.readout?.chart;
  if (!chart) {
    viewport.setPlanes(limits);
    viewport.setTurn(null);
    S.planeTags = limits;
    placeTags();
    return;
  }
  // A toolpath at a rotary index shows the part turned the way the rotary
  // presents it, so its heights sit above the part as they do on the machine.
  const setup = S.job.setups.find((x) => x.id === S.doc.opSetup.get(op.id));
  const line = setup?.rotaryAxis;
  const angle = line && indexTurn(chart, info.frame?.rotation, line.direction);
  if (angle) {
    const point = toWork(info.frame, line.point);
    const tip = toWork(info.frame, line.point.map((v, i) => v + line.direction[i]));
    viewport.setTurn({point, direction:tip.map((v, i) => v - point[i]), angle});
  } else viewport.setTurn(null);
  const live = S.live?.op === op.id ? S.live.slot : null;
  const work = (points) => points.map((c) => toWork(info.frame, c));
  // A surface in the setup's work frame: planes, cylinders about the rotary
  // or a sphere about the pivot.
  const surface = (row, z) => {
    const s = heightSurface(chart, row, z, info.readout.levels);
    return {corners:work(s.corners), triangles:work(s.triangles), loops:s.loops.map(work), lines:s.lines.map(work)};
  };
  const rows = heightLevels(info.block, info.value, info.readout);
  const planes = rows.filter((row) => row.z != null).map((row) => ({
    ...surface(row, row.z), color:row.color, label:row.label, text:levelText(row),
    strong:S.heightHover === row.key || live === row.key,
  }));
  const ghost = S.heightGhost?.op === op.id && rows.find((row) => row.key === S.heightGhost.key);
  if (ghost) planes.push({...surface({...ghost, surface:null}, S.heightGhost.z), color:ghost.color, ghost:true, strong:true,
    label:ghost.label, text:levelText({z:S.heightGhost.z, radial:radial(chart)})});
  planes.push(...limits);
  viewport.setPlanes(planes);
  S.planeTags = planes;
  placeTags();
}

// Plane labels sit in a column beside the planes, between the side panes,
// stacked so none covers another, each with a leader to its plane.
function placeTags() {
  const box = $('#planetags');
  const tags = S.planeTags ?? [];
  if (!tags.length) { box.hidden = true; box.innerHTML = ''; return; }
  const r = viewport.canvas.getBoundingClientRect();
  const left = $('#left'), right = $('#right');
  const lo = (left && !left.hidden ? left.getBoundingClientRect().right - r.left : 0) + 12;
  const hi = (right && !right.classList.contains('shut') ? right.getBoundingClientRect().left - r.left : r.width) - 12;
  const GAP = 28;
  const anchors = tags.map((tag) => viewport.projectAll(tag.corners).filter((p) => !p.behind)
    .reduce((best, p) => !best || p.x > best.x ? p : best, null));
  const xs = anchors.filter(Boolean).map((p) => p.x);
  if (!xs.length) { box.hidden = true; return; }
  const order = tags.map((tag, i) => ({tag, at:anchors[i]})).filter((t) => t.at).sort((a, b) => a.at.y - b.at.y);
  let y = -Infinity;
  for (const t of order) { t.y = Math.max(t.at.y, y + GAP); y = t.y; }
  const over = y - (r.height - 70);
  if (over > 0) for (const t of order) t.y -= over;
  box.hidden = false;
  // Measure the widest tag so a long label stays clear of the right pane.
  box.innerHTML = order.map((t) => `<div class="ptag"><b>${h(t.tag.label)}</b><span>${h(t.tag.text)}</span></div>`).join('');
  const width = Math.max(150, ...[...box.querySelectorAll('.ptag')].map((tag) => tag.offsetWidth));
  const x = Math.max(lo, Math.min(Math.max(...xs) + 28, hi - width));
  box.innerHTML = `<svg width="${r.width}" height="${r.height}" aria-hidden="true">${order.map((t) =>
    `<line x1="${Math.min(t.at.x, hi).toFixed(1)}" y1="${t.at.y.toFixed(1)}" x2="${x.toFixed(1)}" y2="${t.y.toFixed(1)}" stroke="${t.tag.color}" stroke-width="1.5"/>`).join('')}</svg>` +
    order.map((t) => `<div class="ptag${t.tag.strong ? ' on' : ''}${t.tag.ghost ? ' ghost' : ''}" style="left:${x.toFixed(1)}px;top:${(t.y - 11).toFixed(1)}px;--hc:${t.tag.color}">
      <b>${h(t.tag.label)}</b><span>${h(t.tag.text)}</span></div>`).join('');
}

viewport.addEventListener('render', () => { if (S.planeTags?.length) placeTags(); });

// While a height is being picked, the level under the cursor with the
// height's offset, and what the lens says about it.
function heightHover(op, hit, detail) {
  const info = heightsOf(op);
  const chart = info?.readout?.chart;
  const aim = chart && detail ? heightSnapAt(op, info, detail) : null;
  const hot = aim?.index ?? null;
  if (hot !== S.snapHot || S.partNear !== S.partShown) { S.snapHot = hot; S.partShown = S.partNear; syncSnaps(); }
  if (!chart || !hit && !aim) {
    S.heightGhost = null;
    syncPlanes();
    // Before the plan gives levels, the face under the cursor still lights.
    viewport.setHighlight(selectionFaces(), hit?.face != null ? [hit.face] : []);
    const face = faceAt(hit);
    return face ? pickName(face) : null;
  }
  const key = S.live.slot;
  const draft = inspector.drafts.get(`${op.id}:${info.field.key}`)?.parts?.[`${key}.offset`];
  const offset = Number(draft ?? info.value?.[key]?.offset ?? 0) || 0;
  const {at, what} = aim ?? snapHeight(info, hit);
  viewport.setHighlight(selectionFaces(), !aim && hit?.face != null ? [hit.face] : []);
  S.heightGhost = {op:op.id, key, z:at + offset};
  syncPlanes();
  const row = heightLevels(info.block, info.value, info.readout).find((r) => r.key === key);
  const name = radial(info.readout.chart) ? 'R' : 'Z';
  return `${row?.label ?? 'Height'} · ${what} · ${name} ${levelText({z:at})}${offset ? ` ${offset > 0 ? '+' : '−'} ${levelText({z:Math.abs(offset)})} → ${levelText({z:at + offset})}` : ''} · Click to use`;
}

// While a height is being picked, the corners, top and bottom centres and
// middles of the stock and model boxes snap too.
function heightPicking() {
  const op = S.live?.slot && openOp();
  return op && S.live.op === op.id && heightsOf(op)?.readout?.chart ? op : null;
}

function heightSnaps(op) {
  const setup = S.job.setups.find((x) => x.id === S.doc.opSetup.get(op.id));
  return [...setupSnaps(setup).filter((x) => x.kind === 'corner' || x.kind === 'boxCentre' || x.kind === 'faceCentre' && x.origin.z !== 'center'),
    ...S.partNear ?? []];
}

// The box snap under the cursor, with the level it gives and the named
// reference at that level, when the height can come from one (stock top,
// model bottom...), so the height follows the box.
function heightSnapAt(op, info, detail) {
  nearPart(S.doc.opSetup.get(op.id), viewport.pick(detail.x, detail.y));
  const snaps = heightSnaps(op);
  const r = viewport.canvas.getBoundingClientRect();
  const index = nearestSnap(snaps, viewport.projectAll(snaps.map((x) => x.point)), {x:detail.x - r.left, y:detail.y - r.top});
  if (index == null) return null;
  const snap = snaps[index];
  const model = toModel(info.frame, snap.point);
  const at = levelAt(info.readout.chart, model);
  const slot = info.block?.heights?.find((x) => x.key === S.live.slot);
  const levels = info.readout.levels ?? {};
  const ref = slot?.references.find((x) => levels[x.value] != null && Math.abs(levels[x.value] - at) < 1e-3) ?? null;
  return {index, snap, model, at, ref, what:ref ? ref.label : `${snap.label} (a fixed point)`};
}

// The level a click on the part sets. A flat face gives its own level. A
// sloped or upright face (a chamfer, a hole wall) spans many levels, so the
// pick snaps to its top or bottom edge, whichever the cursor is nearer,
// rather than to wherever on the slope the cursor happens to be.
function snapHeight(info, hit) {
  const chart = info.readout.chart;
  const level = (p) => levelAt(chart, toModel(info.frame, p));
  const raw = hit.point.toArray();
  const at = level(raw);
  const vertices = hit.face == null ? [] : viewport.faceVertices(hit.face);
  if (!vertices.length) return {point:raw, at, what:'Point'};
  const levels = vertices.map(level);
  const lo = Math.min(...levels), hi = Math.max(...levels);
  if (hi - lo < 1e-4) return {point:raw, at:lo, what:'Flat face'};
  const top = hi - at <= at - lo;
  const z = top ? hi : lo;
  return {point:vertices[levels.indexOf(z)], at:z, what:top ? 'Top edge of this face' : 'Bottom edge of this face'};
}

// ---------- status ----------

function renderStatus() {
  // The issues list, once loaded for this revision, counts what to fix the
  // way its menu heads it.
  const listed = S.issues?.asked === S.job?.rev && !S.issues?.loading && !S.issues?.error
    ? (S.issues.issues ?? []).filter((i) => !i.accepted && i.severity === 'blocks-post') : null;
  const p = pill(S.job, {offline:S.offline, planning:Boolean(planning()), blocking:listed});
  const el = $('#status');
  el.className = p.tone;
  let text = p.text;
  const plan = p.tone === 'busy' && planning();
  if (plan) text = planText(plan, S.phase?.rev === S.job?.rev ? S.phase : null, (id) => S.doc.ops.get(id)?.name);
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
    S.issues = {issues:result.issues, rev:result.rev, asked:rev};
  } catch (error) {
    S.issues = {issues:[], error:error.message, asked:rev};
  }
  if (S.menu === 'issues') renderMenu();
  renderStatus();
  syncIssues();
  syncMark();
}

// The marked place follows the plan on screen: it moves where the new plan
// puts the same issue, hides while that plan's issues are on their way and
// while its toolpath is switched off, and goes once the issue is gone.
function syncMark() {
  const m = S.mark;
  if (!m || !S.doc) return;
  const op = m.op ? S.doc.ops.get(m.op) : null;
  if (m.op && !op) { S.mark = null; viewport.setMarker(null); return; }
  if (op?.enabled === false) { viewport.setMarker(null); return; }
  if (m.kind === 'refusal') {
    const xyz = op.refusal?.at?.xyz;
    if (!xyz) S.mark = null;
    viewport.setMarker(xyz ?? null);
    return;
  }
  if (S.issues?.asked !== S.job.rev || S.issues.loading) { viewport.setMarker(null); return; }
  const issue = S.issues.issues?.find((i) => (i.target?.op ?? i.op?.id ?? null) === m.op && i.title === m.title);
  const at = m.item == null ? issue?.at : issue?.items?.find((x) => x.text === m.item)?.at;
  if (!at?.xyz) S.mark = null;
  viewport.setMarker(at?.xyz ?? null);
}

// ---------- issues ----------

// Loads the issues once the check of this revision is done.
function syncIssues() {
  const v = S.job?.verification;
  if (v?.current && v.pct >= 100 && S.issues?.asked !== S.job.rev && !S.issues?.loading) void loadIssues();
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
// `item` names the one place of the issue that was picked.
function showIssue(issue, item = null) {
  closeMenu();
  S.mark = {kind:'issue', op:issue.target?.op ?? issue.op?.id ?? null, title:issue.title, item:item?.text ?? null};
  const t = {...(issue.target ?? {})};
  if (!t.op && issue.op?.id) t.op = issue.op.id;
  if (!t.setup && issue.setup?.id) t.setup = issue.setup.id;
  // An issue a setup step fixes opens that step.
  if (t.setup && t.step && S.manifest.setupRoute.some((s) => s.id === t.step)) { S.mark = null; viewport.setMarker(null); setStage('setup', {setup:t.setup, step:t.step}); return; }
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
      // An edit that aims at features is checked against the last plan with
      // the same setups; while a change to the setups is being planned the
      // server says "too early", so wait for it and send again.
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

// A value typed into a job or setup field shows as typed while the edit
// waits its turn behind a plan, until a settled snapshot after the answer.
function typed(field, clear, value, sent) {
  if (clear) { S.typed.delete(field.key); return; }
  const entry = {value, done:false};
  S.typed.set(field.key, entry);
  sent.then(() => { entry.done = true; });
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
  if (write.route === 'command' && (target.type === 'setup' || target.type === 'fixture')) {
    // The latest record: a plan may have landed since the card was drawn.
    // A setup's workholding writes that setup's own settings.
    const id = target.type === 'fixture' ? target.entity.id.split(':')[1] : target.entity.record.id;
    const setup = S.job.setups.find((x) => x.id === id) ?? target.entity.record;
    // A workholding size out of range stays in its box, marked, and is not sent.
    const bad = !clear && setupValueProblem(setup, write.path, value);
    if (bad) { S.typed.set(field.key, {value, ...bad, done:false}); renderInspector(); return; }
    typed(field, clear, value, enqueue(`Change ${field.label}`, (id) => api.commands(id, [{action:write.action, target:setup.id,
      body:setupSettingsBody(setup, write.path, clear ? null : value)}])));
    return;
  }
  if (write.route === 'settings') {
    typed(field, clear, value, enqueue(`Change ${field.label}`, (id) => api.settings(id, set({}, write.path, clear ? null : value))));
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

// A toolpath becomes another kind, carrying over its tool, what it cuts and
// every setting the new kind takes.
function switchKind(op, kind) {
  if (!kind || kind === kindChoice(S.manifest, op)) return;
  const from = S.manifest.kind(kindChoice(S.manifest, op));
  const to = S.manifest.kind(kind);
  const schema = to?.schema?.targets ?? S.manifest.kind(to?.create?.kind)?.schema?.targets;
  if (chainsFor(withPending(op)).some(chain => !schema?.chainKinds?.includes(chain.closed ? 'closed' : 'open'))) {
    toast('This method cannot use the selected edge chains. Remove them before changing methods.', true);
    renderInspector();
    return;
  }
  // Another method of the same command changes in place.
  if (to?.command && to.command === from?.command) {
    enqueue(`Change to ${to.name}`, async (id) => {
      let result;
      try { result = await api.changeMethod(id, op.id, {command:to.command, method:to.method}); } catch (error) {
        if (error.status !== 404) throw error;
        return replaceKind(op, kind, id);
      }
      const labels = (result?.removed ?? []).map((key) => from.schema?.fields?.find((f) => f.key === key)?.label ?? key);
      toast(`Now ${to.name}.${labels.length ? ` Back to defaults: ${list(labels)}.` : ''}`, false, 9000);
      return result;
    });
    return;
  }
  enqueue(`Change to ${S.manifest.kindLabel(kind)}`, (id) => replaceKind(op, kind, id));
}

// A toolpath replaced by one of another kind: added in its place with what
// they share, then the old one removed, in one batch.
async function replaceKind(op, kind, id) {
  const setup = S.doc.opSetup.get(op.id);
  const {commands, kept, reset, dropped} = changeKind(S.manifest, setup, op, kind, S.features.get(setup));
  const to = S.manifest.kindLabel(kind);
  let result, carried = kept, lost = '';
  try { result = await api.commands(id, commands); } catch (error) {
    // The new kind cannot reach what the old one cut: it keeps the kind
    // and cuts what it would by default, rather than the change failing.
    const bare = error.status === 422 && withoutCarriedTargets(commands);
    if (!bare) throw error;
    result = await api.commands(id, bare);
    carried = kept.filter((k) => !/^what it/.test(k));
    lost = ` It can't cut what ${op.name} cut, so it cuts what it would by default.`;
  }
  const added = result?.op?.id;
  if (added) { S.selected = added; S.fresh = added; }
  // Which way the tool points carries over where the new kind can tilt.
  if (added && op.orientation) {
    try { result = await api.editOp(id, added, {orientation:op.orientation}); carried = [...carried, 'its tool direction']; } catch { /* the new kind stays on setup Z */ }
  }
  toast(`Now ${to}.${lost}${carried.length ? ` Kept ${list(carried)}.` : ''}${dropped.length && !lost ? ` ${to} doesn't cut ${list(dropped)}, so it leaves them out.` : ''}${reset.length ? ` Back to defaults: ${list(reset)}.` : ''}`, false, 9000);
  return result;
}

// An asynchronous plan may refuse a previously accepted edit. Restore that
// exact saved chain as an edit draft only while the same revision is in view.
function checkChainReview(job) {
  const review = S.chainReview;
  if (!review) return;
  if (job.rev === review.rev && (job.planning || job.planRevision !== review.rev)) return;
  S.chainReview = null;
  const op = S.doc.ops.get(review.draft.op);
  if (job.rev !== review.rev || !op?.refusal || S.selected !== op.id || S.chain) return;
  const current = chainsFor(op)[review.index];
  if (!current) return;
  S.chain = {...review.draft, paused:Boolean(S.live || S.valuePick || S.orientPick), index:review.index, path:current, original:JSON.stringify(current),
    message:op.refusal.title || op.reason || 'The planner refused this chain.'};
  if (!S.chain.paused) showChain(S.chain.path);
}

function pauseChain() {
  S.chainFocus = null;
  // Loop picking with nothing in hand just stops; a draft waits to resume.
  if (S.chain?.mode === 'loop' && !S.chain.path && !S.chain.saving) S.chain = null;
  if (S.chain) S.chain.paused = true;
  viewport.setLines();
}

function chainAction(op, name, data) {
  S.chainReview = null;
  const targets = targetsOf(op);
  const chains = [...chainsFor({...op, targets})];
  const index = Number(data.index);
  const spec = S.manifest.kind(op.kind)?.schema?.targets;
  S.chainFocus = null;
  if (name === 'chain-link' || name === 'chain-detach') {
    if (name === 'chain-detach' && !chains.length) return;
    const next = name === 'chain-detach' ? overrideChains(targets, chains) : {...targets, chainSource:data.value};
    if (name === 'chain-link') delete next.chains;
    if (name === 'chain-link' && !data.value) delete next.chainSource;
    S.chain = null;
    viewport.setLines();
    setTargets(op, next);
    return;
  }
  if (name === 'chain-feature' || name === 'chain-clear') {
    const next = {...targets};
    delete next.chains;
    delete next.openClosure;
    delete next.chainSource;
    S.chain = null;
    viewport.setLines();
    if (name === 'chain-clear') enqueue('Restore automatic target selection', id => api.commands(id,[{action:'edit',target:op.id,body:{targets:null}}]));
    else setTargets(op, next);
    return;
  }
  if (name === 'chain-show') {
    pauseChain();
    S.valuePick = S.orientPick = S.live = null;
    const chain = chains[index];
    if (chain) {
      S.chainFocus = {op:op.id, index};
      showChain(chain, [], true);
      renderInspector();
    }
    return;
  }
  if (name === 'chain-remove' || name === 'chain-reverse') {
    if (!chains[index]) return;
    if (name === 'chain-remove') chains.splice(index, 1);
    else {
      chains[index] = {...chains[index], reversed:!chains[index].reversed};
      S.chainFocus = {op:op.id, index};
      showChain(chains[index]);
    }
    setTargets(op, overrideChains(targets, chains));
    return;
  }
  if (name === 'chain-closure' && spec?.chainClosures?.includes(data.value)) {
    setTargets(op, {...targets, openClosure:data.value});
    return;
  }
  if (name === 'chain-extension' && S.chain?.path && !S.chain.path.closed && spec?.chainExtensions) {
    const value = Number(data.value);
    if (!['startExtension','endExtension'].includes(data.key) || !Number.isFinite(value) || value < 0) {
      toast('Enter a finite, nonnegative extension in mm.', true);
      renderInspector();
      return;
    }
    S.chain.path = {...S.chain.path, [data.key]:value};
  } else if (name === 'chain-start' || name === 'chain-edit' || name === 'chain-pick-style') {
    S.valuePick = S.live = S.orientPick = null;
    S.cutLive = op.id;
    const editIndex = name === 'chain-edit' ? index : name === 'chain-pick-style' ? S.chain?.index : undefined;
    const path = name === 'chain-edit' ? chains[editIndex] : null;
    const mode = data.value ?? (spec?.chainKinds?.includes('closed') ? 'loop' : 'manual');
    S.chain = {op:op.id, index:editIndex, mode, path, message:'',
      original:editIndex == null ? null : JSON.stringify(chains[editIndex])};
  } else if (name === 'chain-resume' && S.chain?.op === op.id) {
    S.chain.paused = false;
    S.valuePick = S.live = S.orientPick = null;
  } else if (name === 'chain-cancel') {
    S.chain = null;
  } else if (name === 'chain-join' && S.chain?.path && !S.chain.path.closed) {
    S.chain.join = !S.chain.join;
  } else if (name === 'chain-arc' && S.chain?.ranges?.length > 1) {
    S.chain.invalid = false;
    S.chain.arc = 1 - S.chain.arc;
    setRange(op);
  } else if (name === 'chain-apply' && S.chain?.op === op.id && S.chain.path && S.chain.into === 'stock') {
    // A stock contour: the loop stands in for the stock outline.
    const draft = S.chain;
    if (!draft.path.closed) return;
    const stockChains = [...(targets.stockChains ?? []), draft.path];
    draft.saving = true;
    renderInspector();
    enqueue('Add stock contour', (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets:{...targets, stockChains}}}])).then((result) => {
      if (S.chain !== draft) return;
      S.chain = result ? {op:op.id, mode:'loop', into:'stock', path:null, message:''} : draft;
      draft.saving = false;
      showChain(null);
      renderInspector();
    });
    return;
  } else if (name === 'chain-apply' && S.chain?.op === op.id && S.chain.path) {
    const path = S.chain.path;
    if (S.chain.invalid) return;
    if (!spec?.chainKinds?.includes(path.closed ? 'closed' : 'open')) return;
    if (S.chain.index == null) chains.push(path);
    else {
      if (JSON.stringify(chains[S.chain.index]) !== S.chain.original) {
        toast('This chain changed during the edit. Cancel and pick it again.', true);
        return;
      }
      chains[S.chain.index] = path;
    }
    const draft = S.chain;
    draft.saving = true;
    draft.message = 'Saving chain…';
    const next = overrideChains(targets, chains);
    // Closing an open chain joins its ends with a line.
    if (draft.join && spec.chainClosures?.includes('join')) next.openClosure = 'join';
    renderInspector();
    enqueue('Save edge chain', async id => {
      try { return await api.commands(id,[{action:'edit',target:op.id,body:{targets:next}}]); }
      catch (error) { draft.message = error.message; throw error; }
    }).then(result => {
      if (S.chain !== draft) return;
      draft.saving = false;
      if (result) {
        // The next click starts another loop or chain of the same kind.
        S.chain = draft.mode !== 'range' && draft.index == null ? {op:op.id, mode:draft.mode, path:null, message:''} : null;
        showChain(null);
        S.chainReview = {rev:result.rev, index:draft.index ?? chains.length-1, draft};
        checkChainReview(S.job);
      }
      renderInspector();
    });
    return;
  }
  showChain(S.chain?.path);
  renderInspector();
}

function setRange(op) {
  const draft = S.chain;
  const ids = draft.ranges[draft.arc];
  // Open ranges run from the first picked edge toward the last.
  const canonical = chainPath(ladderOf(S.doc.opSetup.get(op.id)).edges, ids);
  draft.path = withChainExtensions({...canonical, reversed:!canonical.closed && canonical.edges[0] !== ids[0]}, draft.path);
  draft.message = '';
}

// The loop a click takes, and the face it is the rim of. Over a face, an edge of that face gives the rim
// through it; an edge of another face, or none, gives the face's outer rim.
// A rim seen edge-on belongs to whichever of its faces has area in plan:
// a wall's own rim would bound nothing.
function loopAt(ladder, edge, face) {
  const flat = (f) => ladder.box({faces:[f]}) != null;
  const sides = (edge?.faces ?? []).filter((f) => ladder.faceOf.get(f)?.wires && flat(f));
  const level = face != null && flat(face);
  const on = !level ? sides[0] : sides.includes(face) ? face : null;
  if (edge && on != null) return {path:rimAt(ladder.edges, on, edge, ladder.faceOf.get(on).wires), face:on};
  if (face == null) throw Error('Point at a face or an edge of the part.');
  if (!level) throw Error('A wall bounds no area. Point at a floor or a rim edge.');
  const ids = ladder.outline({faces:[face]});
  if (!ids) throw Error('This face has no closed rim.');
  return {path:chainPath(ladder.edges, ids), face};
}

// What a click in loop mode would take here, or null.
function loopPreview(op, edge, face) {
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  try { return ladder && loopAt(ladder, edge, face); } catch { return null; }
}

// The loops a click here could take, nearest first: the one at the cursor,
// then the outer rim of each level face further along the line of sight.
// Tab steps through them, so a floor seen past a rim can still be had.
function loopOptions(op, edge, face, detail) {
  const out = [];
  const add = (option) => {
    if (option && !out.some((o) => o.path.edges.length === option.path.edges.length && o.path.edges.every((id) => option.path.edges.includes(id)))) out.push(option);
  };
  add(loopPreview(op, edge, face));
  for (const behind of viewport.facesAt(detail.x, detail.y)) if (behind !== face) add(loopPreview(op, null, behind));
  return out;
}

// A loop's name: the recognized feature it outlines, else its size in
// plan and, when it lies level, its height.
function loopName(setup, chain) {
  const ladder = ladderOf(setup);
  if (!ladder) return null;
  const named = ladder.loopName(chain.edges);
  if (named && !S.manifest.feature(named.kind).generic) return pickName(named);
  const box = ladder.box({edges:chain.edges});
  if (!box) return null;
  const zs = chain.edges.flatMap((id) => ladder.edges.find((e) => e.id === id)?.points.map((p) => p[2]) ?? []);
  const level = zs.length && Math.max(...zs) - Math.min(...zs) < 1e-3 ? ` at Z ${num(zs[0], 2)}` : '';
  return `Loop ${num(box.maxX - box.minX, 1)} × ${num(box.maxY - box.minY, 1)} mm${level}`;
}

function withChainExtensions(path, previous) {
  if (path.closed || !previous) return path;
  for (const key of ['startExtension','endExtension']) if (previous[key]) path[key] = previous[key];
  return path;
}

function chainPick(op, edge, face, chosen = null) {
  const draft = S.chain;
  if (draft.saving) return;
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  const edges = ladder?.edges ?? [];
  const wires = ladder?.faceOf.get(face)?.wires;
  if (!edge && draft.mode !== 'loop') { draft.invalid = true; draft.message = 'Pick a visible edge.'; renderInspector(); return; }
  try {
    draft.invalid = false;
    if (draft.mode === 'range') {
      if (!draft.rim) {
        draft.rim = rimAt(edges, face, edge, wires).edges;
        draft.first = edge.id;
        draft.message = 'First edge of the range';
      } else {
        draft.ranges = rimRanges(draft.rim, draft.first, edge.id);
        draft.arc = 0;
        setRange(op);
      }
    } else if (draft.mode === 'loop') {
      const path = chosen ?? loopAt(ladder, edge, face).path;
      const saved = chainsFor(withPending(op)).some((c) => c.edges.length === path.edges.length && c.edges.every((id) => path.edges.includes(id)));
      if (saved) { draft.message = 'This loop is already picked.'; renderInspector(); return; }
      draft.path = path;
      draft.message = '';
      // A loop is whole as clicked: it joins the toolpath straight away.
      if (draft.index == null) { chainAction(op, 'chain-apply', {}); return; }
    } else {
      // A picked run leaves again when clicked; otherwise what it adds joins the chain.
      const ids = draft.path?.edges ?? [];
      const run = edge.edges ?? [edge.id];
      const build = (add) => {
        const next = add.every((id) => ids.includes(id)) ? ids.filter((id) => !add.includes(id)) : [...ids, ...add.filter((id) => !ids.includes(id))];
        return next.length ? withChainExtensions({...chainPath(edges, next), reversed:draft.path?.reversed ?? false}, draft.path) : null;
      };
      try { draft.path = build(run); } catch (error) { if (run.length === 1) throw error; draft.path = build([edge.id.replace(/^chain:/, '')]); }
      if (draft.path?.closed) draft.join = false;
      draft.message = '';
    }
  } catch (error) {
    draft.invalid = true;
    draft.message = error.message;
  }
  showChain(draft.path, draft.path ? [] : edgeLines({edges:draft.first ? [draft.first] : []}));
  renderInspector();
}

function action(target, name, data) {
  if (target.type === 'setup') return setupAction(target.entity.record, name, data);
  if (target.type !== 'toolpath') return;
  const op = target.op;
  if (name.startsWith('chain-')) { chainAction(op, name, data); return; }
  if (name === 'value-pick') {
    pauseChain();
    S.live = S.orientPick = S.heightGhost = null;
    S.valuePick = data.key ? {op:op.id, key:data.key, pick:data.pick} : null;
    if (!S.valuePick) { viewport.setLines(); viewport.setHighlight(selectionFaces()); }
    renderInspector();
    return;
  }
  if (name === 'live-field' && data.key === '__stock') {
    // The Stock contours box picks closed loops.
    const was = S.chain?.op === op.id && S.chain.into === 'stock';
    S.valuePick = S.orientPick = S.live = null;
    S.cutLive = null;
    S.chain = was ? null : {op:op.id, mode:'loop', into:'stock', path:null, message:''};
    viewport.setLines();
    renderInspector();
    return;
  }
  if (name === 'stock-remove') {
    const stockChains = [...(targetsOf(op).stockChains ?? [])];
    stockChains.splice(Number(data.index), 1);
    const next = {...targetsOf(op), stockChains};
    if (!stockChains.length) delete next.stockChains;
    setTargets(op, next);
    return;
  }
  if (name === 'live-field') {
    // A click on a selection box switches its picking on, or off again.
    const was = data.key ? S.live?.op === op.id && S.live.key === data.key && (S.live.slot ?? '') === (data.slot ?? '') : S.cutLive === op.id;
    pauseChain();
    S.chain = null;
    S.valuePick = S.orientPick = null;
    S.cutLive = !data.key && !was ? op.id : null;
    S.live = data.key && !was ? {op:op.id, key:data.key, ...(data.slot ? {slot:data.slot} : {})} : null;
    S.heightGhost = null;
    renderInspector();
    return;
  }
  if (name === 'pick-type') {
    // The Cut box's selection type; choosing one switches the box on.
    S.valuePick = S.orientPick = S.live = null;
    S.cutLive = op.id;
    S.pickType = {op:op.id, value:data.value};
    if (data.value === 'loop' || data.value === 'manual') { chainAction(op, 'chain-start', {value:data.value}); return; }
    S.chain = null;
    viewport.setLines();
    renderInspector();
    return;
  }
  if (name === 'same-plane') { S.samePlane = Boolean(data.value); renderInspector(); return; }
  if (name === 'same-dia') { S.sameDia = Boolean(data.value); renderInspector(); return; }
  if (name === 'section') { syncPlanes(); return; }
  if (name === 'height-hover') { S.heightHover = data.key || null; syncPlanes(); return; }
  if (name === 'toggle') enqueue('Switch', (id) => api.editOp(id, op.id, {enabled:op.enabled === false}));
  else if (name === 'duplicate') enqueue('Duplicate', async (id) => {
    const result = await api.duplicateOp(id, op.id);
    if (result?.op) S.selected = result.op.id ?? result.op;
    return result;
  });
  else if (name === 'direction') {
    pauseChain();
    S.valuePick = S.live = S.heightGhost = null;
    const o = op.orientation;
    const kept = S.lastAxis?.get(op.id);
    // From part comes back to the axis picked before; a second click picks anew.
    if (data.value === 'part' && kept && o?.kind !== 'tool_axis') { S.orientPick = null; orient(op.id, kept, 'Use the picked direction'); renderInspector(); return; }
    S.orientPick = data.value === 'part' && S.orientPick !== op.id ? op.id : null;
    // Angles opens straight away, before the edit behind it comes back.
    S.anglesPending = data.value === 'angles' ? op.id : null;
    if (data.value === 'setup' && o) enqueue('Use setup Z', (id) => api.editOp(id, op.id, {orientation:null}));
    // Angles start from where the picked axis or the plan turns the part.
    if (data.value === 'angles' && o?.kind !== 'rotary') {
      const index = {...op.readouts?.rotaryIndex, ...S.axisAngles?.get(op.id)};
      const angles = Object.fromEntries((S.job.rotaryAxes ?? []).map((axis) => [axis.toLowerCase(), Number(index[axis] ?? index[axis.toLowerCase()] ?? 0)]));
      orient(op.id, {kind:'rotary', ...angles}, 'Set rotary angles');
    }
    renderInspector();
  } else if (name === 'direction-flip' && op.orientation?.axis) {
    orient(op.id, {...op.orientation, axis:op.orientation.axis.map((v) => -v + 0)}, 'Flip the tool direction');
  } else if (name === 'direction-angle') {
    const value = Number(String(data.value).replace(',', '.').trim() || 0);
    if (!Number.isFinite(value)) { renderInspector(); return; }
    const was = op.orientation?.kind === 'rotary' ? op.orientation : {kind:'rotary'};
    orient(op.id, {...was, [data.axis.toLowerCase()]:value}, `Set ${data.axis}`);
  } else if (name === 'auto-index') {
    const setup = S.doc.opSetup.get(op.id);
    const faces = facesOf(setup, targetsOf(op)).map((f) => Number(String(f).replace(/^face-/, '')));
    if (!faces.length) { toast('Pick what it cuts first: rotary positions are chosen for those faces.', true); return; }
    // It waits behind any planning under way: say so at once.
    toast('Finding rotary positions…', false, 30000);
    enqueue('Choose rotary positions', async (id) => {
      const plan = await api.suggestIndexes(id, {tool:op.toolId, setup, faces, visits:true, tangentContact:true});
      if (!plan.visits?.length) { toast('No rotary position reaches what it cuts with this tool.', true); return plan; }
      const result = await api.splitIndexes(id, op.id, {visits:plan.visits});
      const n = plan.visits.length;
      const missed = plan.coveredFraction < 0.995 ? ` About ${Math.round(100 * (1 - plan.coveredFraction))}% of it can't be reached at any position.` : '';
      toast(`${n > 1 ? `Split into ${n} toolpaths, ${Math.round(plan.rotaryTravelDeg ?? 0)}° of turning in all.`
        : 'One rotary position reaches it.'}${missed} Undo takes it back.`, Boolean(missed), 8000);
      return result;
    });
  } else if (name === 'delete') {
    S.selected = null;
    enqueue('Delete', (id) => api.deleteOp(id, op.id));
  } else if (name === 'untarget') {
    setTargets(op, withoutEntries(targetsOf(op), entriesOf(data.entries)));
  } else if (name === 'tool-drawer') {
    openDrawer(op);
  } else if (name === 'shop-tool') {
      shop?.update(S.job);
    shop?.show(S.manifest.data.shop?.find((s) => s.rack)?.id, op.toolId);
  } else if (name === 'patch') {
    const action = op.refusal?.actions?.[Number(data.index)];
    // A fix is an edit to the toolpath, or to its setup (such as the chuck).
    if (action?.patch) enqueue(action.label, (id) => api.editOp(id, op.id, action.patch));
    else if (action?.setup) enqueue(action.label, (id) => api.editSetup(id, action.setup.id, action.setup.patch));
  } else if (name === 'collision') {
    const stop = collisionStops().find((c) => c.op === op.id && c.index === Number(data.index));
    if (stop) { S.playing = false; showCollision(stop); }
  } else if (name === 'refusal-where') {
    const at = op.refusal?.at;
    const setup = at?.setup ?? S.doc.opSetup.get(op.id);
    if (setup && setup !== viewport.active) viewport.activate(setup, true);
    S.mark = {kind:'refusal', op:op.id};
    if (at?.xyz) viewport.setMarker(at.xyz);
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

$('#undo').addEventListener('click', async () => {
  // Undoing a new version of the model opens the job as it was.
  const back = S.swapBack;
  if (!S.job?.history?.undo && back?.from === S.jobId) {
    S.swapBack = null;
    try { await attach(back.to); toast(`Back on ${back.name}`); } catch (error) { toast(error.message, true); }
    return;
  }
  enqueue('Undo', (id) => api.history(id, 'undo'));
});
$('#redo').addEventListener('click', () => enqueue('Redo', (id) => api.history(id, 'redo')));
$('#rfold').addEventListener('click', () => {
  const folded = $('#right').classList.toggle('fold');
  $('#rfold').setAttribute('aria-expanded', String(!folded));
});

// ---------- the part: one live selection ----------
//
// What a click on the part means depends only on what is open, and the tag
// at the cursor says it before the click. With a toolpath open, a click adds
// a feature to what it cuts, or takes a picked one away. With nothing open,
// clicks build a selection whose toolpath suggestions fill the settings pane.

// The pick ladder for a setup, built once per feature list.
function ladderOf(setup) {
  const features = S.features.get(setup);
  if (!features) return null;
  if (S.ladder?.features !== features) S.ladder = new Ladder(S.manifest, features);
  return S.ladder;
}

// What a click at the cursor would take: the current rung of the ladder at
// that spot, among the rungs the open toolpath takes. Near an edge its chain
// and the edge join the ladder; Alt goes straight to the smallest rung.
function activeChain(op) {
  return op && S.chain?.op === op.id && !S.chain.paused ? S.chain : null;
}

function displayedChain(op) {
  if (activeChain(op)) return S.chain.path;
  return op && S.chainFocus?.op === op.id ? chainsFor(withPending(op))[S.chainFocus.index] : null;
}

function aimAtCursor(detail) {
  const hit = viewport.pick(detail.x, detail.y);
  const ladder = ladderOf(viewport.active);
  if (!ladder) return {hit};
  const op = openOp();
  const edgesOnly = op && !S.live && (pickMode(op) === 'edges' || ['features', 'faces'].every((k) => !S.manifest.kind(op.kind)?.schema?.targets?.[k]?.length));
  const r = viewport.canvas.getBoundingClientRect();
  const edge = ladder.nearestEdge((p) => viewport.project(p), detail.x - r.left, detail.y - r.top, hit?.face, edgesOnly || activeChain(op) ? 12 : 6, (p) => viewport.seen(p));
  if (activeChain(op)) {
    // In loop mode the cursor names the whole loop a click would take.
    // A click takes the edge's tangent chain, as Fusion's does; Alt takes the edge alone.
    if (S.chain.mode !== 'loop') {
      const chain = S.chain.mode === 'manual' && edge && !detail.alt ? ladder.chain(edge) : null;
      return {hit, feature:chain ?? edge, rung:chain ? 'chain' : 'oneEdge', rungs:[]};
    }
    const rungs = loopOptions(op, edge, hit?.face, detail);
    const spot = `loop|${rungs.map((o) => o.face).join()}|${op.id}`;
    if (S.rung?.spot !== spot) S.rung = {spot, index:0};
    const index = Math.min(S.rung.index, Math.max(0, rungs.length - 1));
    const {path:loop, face:rim} = rungs[index] ?? {};
    return {hit, feature:edge, rung:'oneEdge', rungs, index, loop, rim};
  }
  const all = ladder.rungs(hit?.face, edge);
  if (!all.length) return {hit};
  let {rungs, start} = op && !S.live ? ladder.options(all, op.kind, targetsOf(op)) : {rungs:all, start:0};
  // Faces takes single faces, Pockets the whole feature.
  // Faces takes the one face; Tab steps out to its smooth region.
  if (op && !S.live && pickMode(op) === 'faces') { const faces = rungs.filter((r) => r.rung === 'oneFace' || r.rung === 'group'); if (faces.length) { rungs = faces; start = Math.max(0, faces.findIndex((r) => r.rung === 'oneFace')); } }
  // Edges takes the tangent chain at the cursor; Tab steps to the one edge.
  if (op && !S.live && pickMode(op) === 'edges') { rungs = all.filter((r) => r.rung === 'chain' || r.rung === 'oneEdge'); start = 0; if (!rungs.length) return {hit}; }
  const spot = `${hit?.face}|${edge?.id}|${op?.id}`;
  if (S.rung?.spot !== spot) S.rung = {spot, index:start};
  if (detail.alt) S.rung.index = rungs.length - 1;
  const index = rungs.length ? Math.min(S.rung.index, rungs.length - 1) : -1;
  const at = rungs[index] ?? {rung:all[0].rung, feature:all[0].feature};
  for (const r of all) if (r.feature.synthetic) S.made.set(r.feature.id, r.feature);
  return {hit, feature:at.feature, rung:at.rung, rungs, index};
}

// Tab steps the ladder at the cursor; Shift-Tab steps back.
function stepRung(back) {
  const aim = S.lastHover && aimAtCursor(S.lastHover);
  if (!aim?.rungs || aim.rungs.length < 2) return false;
  S.rung.index = (aim.index + (back ? aim.rungs.length - 1 : 1)) % aim.rungs.length;
  S.hover = null;
  hover(S.lastHover);
  return true;
}

// What pick lists need from the part: a pick's outline loop and plan-view
// box, the region a face belongs to, and names for them.
function geoOf(setup) {
  const ladder = setup && ladderOf(setup);
  if (!ladder) return null;
  // Feature points are already in the setup's frame.
  return {
    outline:(f) => ladder.outline(f), box:(f) => ladder.box(f), loopName:(ids) => ladder.loopName(ids),
    region:(face) => ladder.group(face), label:(f) => pickName(f), chainName:(chain) => chain.closed ? loopName(setup, chain) : null,
  };
}

// A pick's name as the tag and chips show it.
function pickName(feature) {
  const {name, dims} = featureLabel(S.manifest, feature);
  return feature.count ? `${name} ×${feature.count}` : dims ? `${name} ${dims}` : name;
}

function featureById(id) {
  if (S.made.has(id)) return S.made.get(id);
  for (const list of S.features.values()) {
    const f = list.find((x) => x.id === id);
    if (f) return f;
  }
  return null;
}

function setupOfFeature(feature) {
  return [...S.features].find(([, list]) => list.includes(feature))?.[0] ?? viewport.active;
}

// The toolpath whose picks a click changes: the open one, on the setup in view.
function openOp() {
  const op = S.doc?.ops.get(S.selected);
  return op && !S.adding && S.doc.opSetup.get(op.id) === viewport.active ? op : null;
}

// A toolpath's targets, including picks still on their way to the server.
function targetsOf(op) { return S.pending.get(op.id)?.targets ?? op.targets ?? {}; }

// The open toolpath's picks, one per thing clicked (contracts/picks.js).
function picksFor(op) {
  const setup = S.doc.opSetup.get(op.id);
  return picksOf(S.manifest, S.features.get(setup), targetsOf(op), geoOf(setup));
}

// The way the tool points for this toolpath, in the model frame: its picked
// direction, else its setup's Z.
function toolDirection(op) {
  if (op.orientation?.kind === 'tool_axis' && op.orientation.axis) return op.orientation.axis;
  const setup = S.job.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  return setup?.frame?.rotation?.[2] ?? [0, 0, 1];
}

// Whether a click can add this to what the toolpath cuts: a kind it takes,
// and for a hole, one the tool runs along.
function takes(op, feature) {
  return accepts(S.manifest, op.kind, feature) && (feature.dia == null || alongAxis(feature, toolDirection(op)));
}

function facesOf(setup, targets) {
  const byId = new Map((S.features.get(setup) ?? []).map((f) => [f.id, f]));
  const faces = new Set(targets.faces ?? []);
  for (const id of [...targets.features ?? [], ...targets.edges ?? [], ...(targets.chains ?? []).flatMap(c => c.edges)]) for (const f of byId.get(id)?.faces ?? []) faces.add(f);
  return [...faces];
}

// The faces lit as picked: the free selection, or while a toolpath's picks
// are being made, what it cuts (its chains are drawn as lines instead).
function selectionFaces() {
  if (S.sel) return S.sel.ids.flatMap((id) => featureById(id)?.faces ?? []);
  const op = viewport.picking && openOp();
  return op ? facesOf(S.doc.opSetup.get(op.id), {...targetsOf(op), chains:[]}) : [];
}

// The words at the cursor: what a click takes (its name and rung), and
// whether the open toolpath can take it. State only, no instructions.
function tagFor(feature, rung, loop) {
  const op = openOp();
  if (loop) return {text:loopName(S.doc.opSetup.get(op.id), loop) ?? 'Loop', word:`${loop.edges.length} edge${loop.edges.length === 1 ? '' : 's'}`, light:true};
  if (activeChain(op)) return {text:pickName(feature), word:rung === 'chain' ? '' : RUNG_WORDS.oneEdge, light:true};
  const live = op && liveField(op);
  if (live?.control.pick) return {text:'', light:true};
  const word = RUNG_WORDS[rung] ?? '';
  if (op && !live && !takes(op, feature) && !pickAt(picksFor(op), feature)) {
    const off = accepts(S.manifest, op.kind, feature) ? 'Not along the tool direction' : `Not for ${S.manifest.kindLabel(op.kind)}`;
    return {text:pickName(feature), word, no:off, light:false};
  }
  const on = op ? (live ? live.control.has(live.state, feature, geoOf(S.doc.opSetup.get(op.id))) : Boolean(pickAt(picksFor(op), feature)))
    : S.sel?.ids.includes(feature.id);
  return {text:pickName(feature), word, on, light:true};
}

function showTag(detail, aim) {
  const {feature, hit} = aim;
  const lens = $('#lens');
  const live = openOp() && liveField(openOp());
  const tag = (feature || aim.loop) && !live?.control.pick ? tagFor(feature, aim.rung, aim.loop) : null;
  // Where it sits on the ladder, when Tab has somewhere to go.
  const step = aim.rungs?.length > 1 ? `${aim.index + 1}/${aim.rungs.length}` : '';
  const left = hit && viewport.layers.lens && viewport.layers.stock && !viewport.picking ? viewport.stockLeft(hit.point, hit.normal) : null;
  if (!tag && left == null) { lens.hidden = true; return feature ? {light:true} : null; }
  const r = viewport.canvas.getBoundingClientRect();
  lens.hidden = false;
  lens.className = '';
  lens.innerHTML = (tag ? `<div class="what${tag.on ? ' on' : ''}"><b>${h(tag.text)}</b>${tag.word ? ` <span class="rung">${h(tag.word)}${step ? ` ${step}` : ''}</span>` : ''}${tag.no ? `<span class="no">${h(tag.no)}</span>` : ''}</div>` : '') +
    (left == null ? '' : left > .05 ? `<div class="left"><b>${left.toFixed(1)} mm</b> of stock left</div>` : '<div>Finished surface</div>');
  lens.style.left = `${detail.x - r.left + 16}px`;
  lens.style.top = `${detail.y - r.top + 14}px`;
  return tag;
}

// The chip of whatever is under the cursor lights up too, and the other way round.
function lightChips(ids) {
  for (const chip of $$('#rbody .chip[data-ids]')) chip.classList.toggle('lit', chip.dataset.ids.split(' ').some((id) => ids.includes(id)));
}

viewport.addEventListener('hover', ({detail}) => hover(detail));

function hover(detail) {
  S.lastHover = detail;
  if (!detail) {
    $('#lens').hidden = true;
    if (S.heightGhost) { S.heightGhost = null; syncPlanes(); }
    if (S.hover) { S.hover = null; viewport.setHighlight(selectionFaces()); showChain(displayedChain(openOp())); lightChips([]); viewport.canvas.style.cursor = 'grab'; }
    return;
  }
  // Picking a value off the part: the edge or face it would come from
  // lights up.
  if (S.valuePick && S.valuePick.op === openOp()?.id && S.stage !== 'setup') {
    S.hover = null;
    // What a click takes lights, and the lens reads the value it gives.
    const at = valueAt(S.valuePick.pick, detail);
    viewport.setLines(at?.edge ? [at.edge.points] : []);
    viewport.setHighlight(selectionFaces(), !at?.edge && at?.face ? at.face.faces : []);
    const lens = $('#lens');
    const text = at?.why ?? at?.text;
    lens.hidden = !text;
    if (text) {
      const r = viewport.canvas.getBoundingClientRect();
      lens.className = '';
      lens.innerHTML = at.why ? `<span class="no">${h(text)}</span>` : `<div class="what">${h(text)}</div>`;
      lens.style.left = `${detail.x - r.left + 16}px`;
      lens.style.top = `${detail.y - r.top + 14}px`;
    }
    viewport.canvas.style.cursor = 'crosshair';
    return;
  }
  // Picking a rotary axis: any face or edge will do, so no feature tags.
  if (S.axisPick && S.stage === 'setup' || S.orientPick && S.stage !== 'setup') { $('#lens').hidden = true; S.hover = null; viewport.canvas.style.cursor = 'crosshair'; return; }
  if (S.armed && S.panel?.kind === 'setup') { axisHover(detail); return; }
  if (stockHover(detail)) return;
  if (zeroPicking()) { zeroHover(detail); return; }
  const open = S.live?.slot && openOp();
  if (open && S.live.op === open.id) {
    const hit = viewport.pick(detail.x, detail.y);
    const text = heightHover(open, hit, detail);
    const lens = $('#lens');
    lens.hidden = !text;
    if (text) {
      const r = viewport.canvas.getBoundingClientRect();
      lens.className = '';
      lens.innerHTML = `<div class="what">${h(text)}</div>`;
      lens.style.left = `${detail.x - r.left + 16}px`;
      lens.style.top = `${detail.y - r.top + 14}px`;
    }
    S.hover = null;
    viewport.canvas.style.cursor = text ? 'crosshair' : 'grab';
    return;
  }
  const idle = openOp();
  if (idle && !pickBox(idle)) {
    // Nothing to pick into: no tags, nothing lit.
    $('#lens').hidden = true;
    if (S.hover) { S.hover = null; viewport.setHighlight(selectionFaces()); showChain(displayedChain(idle)); lightChips([]); }
    viewport.canvas.style.cursor = 'grab';
    return;
  }
  const aim = aimAtCursor(detail);
  const {feature} = aim;
  const tag = showTag(detail, aim);
  const op = openOp();
  const chain = activeChain(op);
  const loop = aim.loop;
  const key = `${feature?.id}:${tag?.light}:${chain?.mode ?? ''}:${loop?.edges.join() ?? ''}`;
  if (key !== S.hover?.key) {
    S.hover = feature || loop ? {id:feature?.id, key} : null;
    const edge = feature && S.manifest.feature(feature.kind).address === 'edges';
    viewport.setHighlight(selectionFaces(), loop ? [aim.rim] : tag?.light && !edge && !chain ? feature.faces ?? [] : []);
    showChain(displayedChain(op), loop ? edgeLines(loop) : tag?.light && edge ? edgeLines(feature) : []);
    viewport.canvas.style.cursor = tag?.light || loop ? 'pointer' : feature ? 'not-allowed' : 'grab';
    lightChips(feature ? feature.edges ?? [feature.id] : []);
  }
}

// An edge, or each edge of a chain, as a polyline in the setup frame.
function showChain(path, hoverLines = [], focus = false) {
  const op = openOp();
  const saved = pickedLines(op);
  if (!path) { viewport.setLines([...saved, ...hoverLines]); return; }
  const spec = op && S.manifest.kind(op.kind)?.schema?.targets;
  // When the operation has its own chart, setup XY alone cannot identify
  // its physical left side. The planner owns the chart projection.
  const area = Boolean(spec?.chainClosures?.length);
  const edges = ladderOf(viewport.active)?.edges ?? [];
  const joined = !path.closed && (S.chain?.path === path ? S.chain.join : targetsOf(op ?? {}).openClosure === 'join');
  const {lines, labels} = chainPreview(edges, path, !op?.orientation && area && !joined, !area);
  const join = joined ? chainEnds(edges, path) : null;
  // A chain closed by a line bounds an area: no start, end or stock side to name.
  viewport.setLines([...saved,...lines,...(join ? [join] : []),...hoverLines], joined ? [] : labels);
  if (focus) viewport.dive([],lines.flat());
}

// While its picks are being made, a toolpath's saved chains stay drawn.
// The picked open chain whose direction arrow is under the cursor, by index.
function arrowAt(op, detail) {
  const edges = ladderOf(viewport.active)?.edges ?? [];
  if (targetsOf(op).openClosure === 'join') return null;
  const r = viewport.canvas.getBoundingClientRect();
  const chains = chainsFor(withPending(op));
  for (let i = 0; i < chains.length; i++) {
    if (chains[i].closed) continue;
    const arrow = chainPreview(edges, chains[i], false, false).lines.slice(chains[i].edges.length).find((l) => l.length === 3);
    if (!arrow) continue;
    const tip = viewport.project(arrow[1]);
    if (Math.hypot(tip.x - (detail.x - r.left), tip.y - (detail.y - r.top)) < 14) return i;
  }
  return null;
}

function pickedLines(op) {
  if (!op || !viewport.picking) return [];
  const edges = ladderOf(viewport.active)?.edges ?? [];
  const joined = targetsOf(op).openClosure === 'join';
  return [...chainsFor(withPending(op)), ...(targetsOf(op).stockChains ?? [])].flatMap((chain) => {
    const ends = joined && !chain.closed ? chainEnds(edges, chain) : null;
    return [...chainPreview(edges, chain, false, false).lines, ...(ends ? [ends] : [])];
  });
}

function edgeLines(feature) {
  const edges = new Set(feature.edges ?? [feature.id]);
  const available = ladderOf(viewport.active)?.edges ?? [];
  return available.filter(edge => edges.has(edge.id)).map(edge => edge.points);
}

viewport.addEventListener('click', ({detail}) => {
  click(detail);
  // What a click does next has changed: say so without waiting for the mouse to move.
  S.hover = null;
  hover(detail);
});

function click(detail) {
  if (S.armed && S.panel?.kind === 'setup') { pickSetupAxis(aimAtCursor(detail)); return; }
  if (S.valuePick && S.valuePick.op === openOp()?.id && S.stage !== 'setup') { pickValue(S.valuePick, detail); return; }
  if (S.axisPick && S.stage === 'setup') { pickAxis(S.axisPick, aimAtCursor(detail)); return; }
  if (S.orientPick && S.stage !== 'setup') { pickOrientation(S.orientPick, aimAtCursor(detail)); return; }
  if (zeroPicking()) { pickZero(detail); return; }
  // With a toolpath open, the part takes clicks only while one of its
  // selection boxes is switched on.
  const open = openOp();
  if (open && !pickBox(open) && !S.live?.slot) return;
  if (viewport.markAt(detail.x, detail.y)) return;
  const at = aimAtCursor(detail);
  const {hit, feature} = at;
  const op = openOp();
  // The arrow on a picked open chain flips the side it cuts, as Fusion's red arrow does.
  const flip = op && pickBox(op) === 'cut' ? arrowAt(op, detail) : null;
  if (flip != null) { chainAction(op, 'chain-reverse', {index:flip}); return; }
  if (activeChain(op)) { chainPick(op, feature, hit?.face, at.loop); return; }
  const live = op && liveField(op);
  const info = live?.control.pick && S.live?.slot && heightsOf(op);
  const aim = info?.readout?.chart ? heightSnapAt(op, info, detail) : null;
  if (aim) {
    if (aim.ref) pickFrom(op, live, aim.ref.value);
    else pickPoint(op, live, aim.snap.point);
    S.snapHot = null;
    return;
  }
  if (live?.control.pick && hit) {
    const snap = info?.readout?.chart ? snapHeight(info, hit) : null;
    const face = faceAt(hit);
    const name = [face ? pickName(face) : null, snap && snap.what !== 'Point' ? snap.what : null].filter(Boolean).join(' · ') || null;
    pickPoint(op, live, snap ? snap.point : hit.point.toArray(), name);
    return;
  }
  if (live && feature) { toggleLive(op, live, feature); return; }
  if (op) {
    if (!feature) return;
    // What the open toolpath can't cut closes it and is selected on the
    // part, unless its picks are being made: then the tag has said why not.
    if (!takes(op, feature) && !pickAt(picksFor(op), feature)) {
      if (viewport.picking) return;
      select(null);
      pickFree(feature, false);
      return;
    }
    togglePick(op, feature, detail.alt);
    return;
  }
  if (feature) pickFree(feature, detail.shift);
  else if (S.sel && !detail.shift) setSelection(null);
  viewport.undive();
}

// A click on the open toolpath: the feature joins what it cuts, or leaves.
// Clicks made while an edit is waiting fold into it, so a run of clicks is
// one plan, not one per click.
function togglePick(op, feature, single = false) {
  const before = targetsOf(op);
  // A click on what is picked takes that pick off, however it was picked.
  const picked = pickAt(picksFor(op), feature);
  if (picked) { setTargets(op, withoutEntries(before, picked.entries)); return; }
  let next = withTarget(S.manifest, before, feature);
  // Same diameter: every other hole of its size along the tool, as Fusion's
  // Select same diameter. Off, a click takes the one hole under it.
  if (S.sameDia && !single) {
    const offers = ladderOf(S.doc.opSetup.get(op.id))?.grow(op.kind, before, feature) ?? [];
    for (const other of (offers[0]?.features ?? []).filter((f) => takes(op, f))) next = withTarget(S.manifest, next, other);
  }
  // Same plane faces: the pockets whose floors share this one's height come too.
  if (S.samePlane && pickMode(op) !== 'faces') {
    const setup = S.doc.opSetup.get(op.id);
    for (const other of samePlane(op, feature)) {
      if (!pickAt(picksOf(S.manifest, S.features.get(setup), next, geoOf(setup)), other)) next = withTarget(S.manifest, next, other);
    }
  }
  setTargets(op, next);
}

// The lowest height a feature reaches: a pocket's floor.
function floorZ(feature) {
  const zs = (feature.faces ?? []).flatMap((f) => viewport.faceVertices(f).map((v) => v[2]));
  return zs.length ? Math.min(...zs) : null;
}

function samePlane(op, feature) {
  const z = floorZ(feature);
  if (z == null) return [];
  const list = S.features.get(S.doc.opSetup.get(op.id)) ?? [];
  return list.filter((f) => f !== feature && f.kind === feature.kind && accepts(S.manifest, op.kind, f) && Math.abs((floorZ(f) ?? Infinity) - z) < 1e-2);
}


function setTargets(op, next) {
  const entry = S.pending.get(op.id);
  if (entry && !entry.sent) { entry.targets = next; refreshPicks(op); return; }
  const pending = {targets:next, sent:false};
  S.pending.set(op.id, pending);
  refreshPicks(op);
  enqueue(`Change what ${op.name} cuts`, (id) => {
    pending.sent = true;
    return api.commands(id, [{action:'edit', target:op.id, body:{targets:pending.targets}}]);
  }).then(() => {
    if (S.pending.get(op.id) === pending) S.pending.delete(op.id);
    const now = S.doc.ops.get(op.id);
    if (now) refreshPicks(now);
  });
}

// The open toolpath's live compound field, when it is not Cuts: its control,
// and its value including clicks not yet planned.
function liveField(op) {
  if (S.live?.op !== op.id) return null;
  const field = S.manifest.fields(op.kind).find((f) => f.key === S.live.key);
  const control = field && compound[widgetOf(field)];
  if (!control?.toggle && !control?.pick) return null;
  const pending = S.pending.get(`${op.id}:${field.key}`);
  return {field, control, state:pending ? {value:pending.value} : stateOf(op.params?.[field.key])};
}

// A point picked for the heights set from the selection (work frame array), saved in the model frame.
function pickPoint(op, live, point, name = null) {
  const setup = S.job.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  const model = toModel(setup?.frame, point).map((v) => Math.round(v*1e4)/1e4);
  const draft = `${op.id}:${live.field.key}`;
  const ctx = {kind:S.manifest.kind(op.kind), readouts:op.readouts};
  const parts = inspector.drafts.get(draft)?.parts ?? live.control.parts(live.state, ctx);
  const result = live.control.pick(parts, live.state, ctx, model, S.live?.slot);
  if (!result.value) { if (result.error) toast(result.error, true); return; }
  if (name) S.pointNames.set(`${op.id}:${S.live?.slot}`, {point:model, name});
  inspector.drafts.delete(draft);
  S.live = null;
  S.heightGhost = null;
  viewport.setHighlight(selectionFaces());
  enqueue(`Change ${live.field.label}`, (id) => api.editOp(id, op.id, {params:{[live.field.key]:result.value}}));
}

// A height set from a named reference at the picked level, keeping its offset.
function pickFrom(op, live, from) {
  const draft = `${op.id}:${live.field.key}`;
  const ctx = {kind:S.manifest.kind(op.kind), readouts:op.readouts};
  const parts = inspector.drafts.get(draft)?.parts ?? live.control.parts(live.state, ctx);
  const result = live.control.pickFrom(parts, live.state, ctx, from, S.live?.slot);
  inspector.drafts.delete(draft);
  S.live = null;
  S.heightGhost = null;
  if (result.same) { renderInspector(); return; }
  if (!result.value) { if (result.error) toast(result.error, true); return; }
  enqueue(`Change ${live.field.label}`, (id) => api.editOp(id, op.id, {params:{[live.field.key]:result.value}}));
}

function toggleLive(op, live, feature) {
  const value = live.control.toggle(live.state, feature, pickName(feature), geoOf(S.doc.opSetup.get(op.id)));
  // A pick the list can't use (a stay-inside pick with no closed outline).
  if (value === undefined) return;
  const key = `${op.id}:${live.field.key}`;
  const entry = S.pending.get(key);
  if (entry && !entry.sent) { entry.value = value; renderInspector(); return; }
  const pending = {value, sent:false};
  S.pending.set(key, pending);
  renderInspector();
  enqueue(`Change ${live.field.label}`, (id) => {
    pending.sent = true;
    return api.editOp(id, op.id, pending.value == null ? {reset:[live.field.key]} : {params:{[live.field.key]:pending.value}});
  }).then(() => {
    if (S.pending.get(key) === pending) S.pending.delete(key);
    renderInspector();
  });
}

// The camera stays where it is: what was clicked is already in view.
function refreshPicks(op) {
  viewport.setHighlight(selectionFaces(), viewport.lit?.[1] ?? []);
  if (S.selected === op.id) renderInspector();
}

// The selection made with nothing open.
function pickFree(feature, add) {
  const setup = setupOfFeature(feature);
  let ids = add && S.sel?.setup === setup ? [...S.sel.ids] : [];
  if (add && ids.includes(feature.id)) ids = ids.filter((id) => id !== feature.id);
  else if (!ids.includes(feature.id)) ids.push(feature.id);
  if (setup !== viewport.active) viewport.activate(setup, true);
  setSelection(setup, ids);
}

function setSelection(setup, ids = []) {
  S.sel?.abort.abort();
  if (!ids.length) {
    S.sel = null;
    viewport.setHighlight([]);
    renderInspector();
    return;
  }
  const lead = featureById(ids.at(-1));
  const features = S.features.get(setup) ?? [];
  const local = machineFeature(S.manifest, S.job, features, lead, setup);
  const plans = featurePlans(S.manifest, S.job, features, lead, setup);
  const sel = S.sel = {setup, ids, lead:lead.id, options:[...plans, ...local.suggested, ...local.others], checking:true, abort:new AbortController()};
  S.selected = null;
  S.adding = null;
  viewport.setHighlight(selectionFaces());
  renderTree();
  renderInspector();
  // The server knows which toolpaths really fit; its answer replaces the local guess.
  const rev = S.job.rev;
  api.proposals(S.job.jobId, {setup, feature:lead.id, rev}, sel.abort.signal).then(async (result) => {
    if (S.sel !== sel) return;
    sel.options = result.proposals;
    sel.checking = false;
    sel.timing = true;
    renderInspector();
    // Each suggested option is planned on its own, so its time shows as
    // soon as it is ready. While the job plans, the option waits its turn.
    for (const option of sel.options.filter(suggestedOption)) {
      for (let tries = 0; tries < 60 && S.sel === sel; tries++) {
        const timed = await api.optionTime(S.job.jobId, {rev, commands:option.commands}, sel.abort.signal);
        if (!timed.busy) { option.seconds = timed.seconds; break; }
        await new Promise((done) => setTimeout(done, 1000));
      }
      if (S.sel !== sel) return;
      renderInspector();
    }
  }).catch(() => {}).finally(() => {
    if (S.sel !== sel) return;
    sel.checking = false;
    sel.timing = false;
    renderInspector();
  });
}

function renderSelection() {
  const picked = S.sel.ids.map(featureById).filter(Boolean);
  const by = [...new Map(picked.flatMap((f) => machinedBy(S.job, f)).map(({op}) => [op.id, S.doc.ops.get(op.id) ?? op])).values()];
  const names = picked.map((f) => featureLabel(S.manifest, f));
  const first = names.at(-1);
  inspector.target = {type:'selection', id:'selection'};
  inspector.title(`${first ? `${first.name}${first.dims ? ` ${first.dims}` : ''}` : 'Selection'}${names.length > 1 ? ` + ${names.length - 1} more` : ''}`);
  inspector.render(selectionHtml({picked:picked.map((f, k) => ({id:f.id, name:names[k].name})), by, options:S.sel.options, checking:S.sel.checking, timing:S.sel.timing}));
  inspector.open();
}

$('#rbody').addEventListener('click', (e) => {
  const b = e.target.closest('[data-pick],[data-unpick]');
  if (!b || b.disabled) return;
  if (b.dataset.unpick) { setSelection(S.sel?.setup, S.sel?.ids.filter((id) => id !== b.dataset.unpick)); return; }
  if (b.dataset.pick === 'go') { setSelection(null); select(b.dataset.op); return; }
  if (b.dataset.pick === 'add' && S.sel) {
    const proposal = S.sel.options.find((p) => p.id === b.dataset.id);
    if (!proposal) return;
    const commands = aimAt(S.manifest, proposal, S.sel.ids.map(featureById).filter(Boolean));
    setSelection(null);
    enqueue(`Add ${proposal.label}`, async (id) => {
      const result = await api.commands(id, commands);
      const added = result?.op?.id;
      if (added) { S.selected = added; S.fresh = added; }
      return result;
    });
  }
});

// Pointing at a chip lights its features on the part.
$('#rbody').addEventListener('pointerover', (e) => {
  if (S.adding) return;
  const chip = e.target.closest('.chip[data-ids]');
  const faces = chip ? chip.dataset.ids.split(' ').flatMap((id) => featureById(id)?.faces ?? []) : [];
  if (chip || S.chipLit) viewport.setHighlight(selectionFaces(), faces);
  S.chipLit = Boolean(chip);
});

// ---------- layers, views, keys ----------

function renderLayers() {
  $('#layers').innerHTML = S.manifest.layers.filter((l) => l.id !== 'part').map((l) =>
    `<button data-layer="${h(l.id)}" aria-pressed="${viewport.layers[l.id] !== false}" class="${l.accent === 'amber' ? 'amber' : ''}"><i></i>${h(l.label)}</button>${
      l.id === 'stock' ? `<button id="heat" class="sub" aria-pressed="${viewport.heat}" title="Colour the stock by how thick it stands over the part"><i></i>By thickness</button>${stockScaleHtml()}` : ''}`).join('');
  syncScale();
}

// The thickness switch and its colours show only with the stock.
function syncScale() {
  const stock = viewport.layers.stock !== false;
  $('#heat')?.toggleAttribute('hidden', !stock);
  $('#scale')?.toggleAttribute('hidden', !(stock && viewport.heat));
}

// Stock coloured by thickness is a choice the browser remembers.
const HEAT_KEY = 'chipwise.workbench.heat';
try { viewport.setHeat(localStorage.getItem(HEAT_KEY) === '1'); } catch { /* storage unavailable */ }

// The stock-left colours, under their layer switch: how thick the stock
// stands over the part, in mm.
function stockScaleHtml() {
  const stops = STOCK_SCALE.map(({mm, color}) => `${color} ${(scalePosition(mm)*100).toFixed(1)}%`).join(',');
  const ticks = STOCK_SCALE.map(({mm, unlabelled}, k) => unlabelled ? '' :
    `<span style="left:${(scalePosition(mm)*100).toFixed(1)}%">${k === STOCK_SCALE.length-1 ? `${mm}+` : mm}</span>`).join('');
  return `<div id="scale" title="Stock left over the part, measured along the surface normal. Values below about one voxel of the simulation read as on the part.">
    <div class="ramp" style="background:linear-gradient(90deg,${stops})"></div><div class="ticks num">${ticks}</div><small>mm of stock left</small></div>`;
}

$('#layers').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.id === 'heat') {
    viewport.setHeat(!viewport.heat);
    b.setAttribute('aria-pressed', String(viewport.heat));
    try { localStorage.setItem(HEAT_KEY, viewport.heat ? '1' : '0'); } catch { /* storage unavailable */ }
    syncScale();
    return;
  }
  const on = b.getAttribute('aria-pressed') !== 'true';
  b.setAttribute('aria-pressed', String(on));
  viewport.setLayer(b.dataset.layer, on);
  if (b.dataset.layer === 'stock') syncScale();
  if (!on && b.dataset.layer === 'lens') $('#lens').hidden = true;
  if (b.dataset.layer === 'stock') syncSnaps();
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
  if (e.key === 'Escape' && drawer.open) { closeDrawer(); return; }
  if (e.target.closest('input,select,textarea,#track')) return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); saveJob(); return; }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') { e.preventDefault(); $(e.shiftKey ? '#redo' : '#undo').click(); return; }
  if (e.key === 'Tab' && !e.ctrlKey && !e.metaKey && !e.altKey && S.lastHover && stepRung(e.shiftKey)) { e.preventDefault(); return; }
  if (e.key === ']') { stepSpeed(1); return; }
  if (e.key === '[') { stepSpeed(-1); return; }
  // Esc steps back one thing at a time: the add pane, a menu, the
  // selection, the open toolpath, then working in one setup.
  // In the Setup stage, keys 1 to 5 open a step and Esc closes it.
  if (S.stage === 'setup' && /^[1-9]$/.test(e.key)) {
    const step = routeOf(S.manifest, S.job?.setups.find((x) => x.id === S.routeSetup))[e.key - 1];
    if (step) { S.step = step.id; renderTree(); renderInspector(); return; }
  }
  // On an open toolpath, keys 1 to 5 jump to its steps.
  if (S.stage !== 'setup' && /^[1-9]$/.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey && inspector.openStepAt(e.key - 1)) return;
  if (e.key === 'Escape' && S.armed) { disarm(); renderInspector(); return; }
  if (e.key === 'Escape' && S.axisPick) { S.axisPick = null; renderInspector(); return; }
  if (e.key === 'Escape' && S.orientPick) { S.orientPick = null; renderInspector(); return; }
  if (e.key === 'Escape' && S.valuePick) { S.valuePick = null; viewport.setLines(); viewport.setHighlight(selectionFaces()); renderInspector(); return; }
  if (e.key === 'Escape' && S.zeroPick) { S.zeroPick = null; S.snapHot = null; $('#lens').hidden = true; renderInspector(); return; }
  if (e.key === 'Escape' && S.panel && $('#menu').hidden) { closePanel(); return; }
  if (e.key === 'Escape' && S.stage === 'setup' && S.step && $('#menu').hidden) { S.step = null; renderTree(); renderInspector(); return; }
  if (e.key === 'Escape') {
    if (leaveAdding()) return;
    if (S.chain && !S.chain.paused) { S.chain = null; viewport.setLines(); renderInspector(); return; }
    if (S.live) { S.live = null; S.heightGhost = null; viewport.setHighlight(selectionFaces()); renderInspector(); return; }
    if (!$('#menu').hidden) closeMenu();
    else if (S.sel) setSelection(null);
    else if (S.doc?.ops.has(S.selected)) { S.selected = null; viewport.undive(); renderTree(); renderInspector(); }
    else if (S.focus) setFocus(null);
    return;
  }
  if ((e.key === 'Delete' || e.key === 'Backspace') && S.doc?.ops.has(S.selected) && !S.sel) { e.preventDefault(); opAct('delete'); return; }
  if (e.key === 'a' && !e.ctrlKey && !e.metaKey && S.job) { e.preventDefault(); openAdder(S.focus ?? viewport.active ?? S.job.setups[0]?.id); return; }
  if (e.target.closest('button')) return;
  // Enter takes the selection's first plan or toolpath.
  if (e.key === 'Enter' && S.sel && !S.selected) { $('#rbody .opt[data-pick="add"]:not(:disabled)')?.click(); return; }
  if (e.key === ' ') { e.preventDefault(); togglePlay(); }
  else if (e.key === 'f') viewport.fit();
});

// ---------- the shop ----------

let shop = null;
function makeShop(manifest) {
  return new Shop($('#shop'), {
    manifest,
    onClose: () => {
      shop.hide();
      if (drawer.open) { drawer.refresh(); $('#dsearch')?.focus(); } else viewport.canvas.focus();
    },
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
        rereadShop();
        shop.sel[section.id] = section.store.base ? record[section.store.base] : undefined;
        shop.render();
      } catch (error) { toast(error.message); }
    },
    onSave: (section, record, patch) => {
      if (!S.job || !record || section.write?.route !== 'tool') return;
      enqueue(`Edit ${record.name ?? 'the tool'}`, (id) => api.saveTool(id, record.id, patch));
    },
    onCreate: (section, record) => createTool(section, record),
    onShopOnly: (on) => {
      if (!S.job) return;
      enqueue(on ? 'Only my shop tools' : 'Every tool in the catalog', (id) => api.settings(id, {tools:{shopOnly:on}})).then(() => shop.render());
    },
  });
}

// A new tool in the job's library: a copy of a record, or a plain one.
function createTool(section, record, then) {
  if (!S.job || section?.write?.route !== 'tool') return;
  const toolId = `tool-${Date.now().toString(36)}`;
  enqueue(section.new ?? 'New', async (id) => {
    const result = await api.saveTool(id, toolId, record ? {copyFrom:record.id} : {name:'New tool', type:'end_mill', diameter:6});
    shop.sel[section.id] = toolId;
    then?.(toolId, result?.job ?? S.job);
    return result;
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

// A job that takes only shop tools reads the shop again at its next edit;
// a change to the shop is that edit.
function rereadShop() {
  if (S.job?.settings?.tools?.shopOnly) enqueue('Shop tools', (id) => api.settings(id, {tools:{shopOnly:true}}));
}

async function saveToShop(section, id, body, {select, reapply} = {}) {
  try {
    const store = await api.shopSave(section.store.route.replace('{id}', encodeURIComponent(id)), body);
    if (select) shop.sel[section.id] = id;
    shop.setStore(store);
    rereadShop();
    const record = shop.records(section).find((r) => r.id === id);
    if (reapply && record) useRecord(section, record);
  } catch (error) { toast(error.message); shop.render(); }
}

async function loadShop() {
  try { shop?.setStore(await api.shop()); } catch { /* the shop store is optional */ }
  drawer.refresh();
}

// ---------- the tool drawer ----------

const rack = () => S.manifest.data.shop?.find((s) => s.rack);
const drawer = new ToolDrawer($('#drawer'), {
  onClose: closeDrawer,
  onUse: (record, same) => {
    const target = inspector.target;
    const field = inspector.toolField();
    if (!same && target?.type === 'toolpath' && field) {
      const section = rack();
      if (record.mine && section.store) {
        // A tool kept in the shop joins the job's library first.
        const id = `tool-${Date.now().toString(36)}`;
        const body = {};
        for (const f of section.store.fields) if (record[f] != null && record[f] !== '') body[f] = record[f];
        enqueue(section.store.add, (job) => api.saveTool(job, id, body));
        edit(target, field, id);
      } else edit(target, field, record.id);
    }
    closeDrawer();
    inspector.toolChosen();
  },
  // A new tool starts as a copy of the one in view, then opens in the Shop
  // form with its drawing.
  onNew: () => {
    const from = drawer.record();
    createTool(rack(), from && !from.mine ? from : null, (id, job) => {
      drawer.current = id;
      shop.update(job);
      shop.show(rack().id, id);
    });
  },
  onShop: (record) => {
    shop?.update(S.job);
    shop?.show(rack()?.id, record?.id);
  },
});

function openDrawer(op) {
  const section = rack();
  if (!section || !shop) return;
  shop.update(S.job);
  S.drawerOp = op.id;
  $('#left').classList.add('under');
  const fits = () => S.doc?.ops.get(op.id)?.readouts?.toolFits ?? [];
  drawer.show(() => ({section, records:shop.records(section), used:new Set(shop.inJob(section)), fits:fits()}),
    {current:op.toolId, label:`${op.n ?? ''} ${op.name}`.trim(), types:S.manifest.kind(op.kind)?.schema?.toolTypes ?? []});
  loadShop();
}

function closeDrawer() {
  if (!drawer.open) return;
  drawer.hide();
  S.drawerOp = null;
  $('#left').classList.remove('under');
  $('#right').querySelector('.toolpick')?.focus({preventScroll:true});
}

$('#shopbtn').addEventListener('click', () => { closeMenu(); shop?.update(S.job); shop?.show(); loadShop(); });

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
  if (S.menu === 'post' && S.job) $('#menu').innerHTML = postMenu({manifest:S.manifest, job:S.job, ...S.post, program:programNumber(), programError:S.programError ?? '', comment:programComment()});
  if (S.menu === 'issues') {
    $('#menu').innerHTML = issuesMenu({...S.issues ?? {loading:true}, state:S.job?.readiness?.state});
    if (S.issues?.rev !== S.job?.rev && !S.issues?.loading) void loadIssues();
  }
}

$('#postbtn').addEventListener('click', () => S.menu === 'post' ? closeMenu() : openMenu('post'));
// A press on another control while a menu is open only closes the menu, so
// a menu that shrank never hands its click to what lay under it. The view
// stays live under the menu.
document.addEventListener('pointerdown', (e) => {
  if ($('#menu').hidden || e.button !== 0) return;
  const t = e.target;
  if (t.closest('#menu, #postbtn, #status, #gl, #toast')) return;
  // The top strip's own buttons still act; the menu only covers the panes.
  if (t.closest('#top') || !t.closest('button, input, select, label, a, [data-select], [data-jp], [role="button"]')) { closeMenu(); return; }
  e.preventDefault();
  e.stopPropagation();
  closeMenu();
  const swallow = (c) => { c.preventDefault(); c.stopPropagation(); };
  addEventListener('click', swallow, {capture:true, once:true});
  setTimeout(() => removeEventListener('click', swallow, {capture:true}), 600);
}, true);
$('#openbtn').addEventListener('click', () => { closeMenu(); showStart(); });
// The job's program number, kept for the job between posts, so two jobs
// need not both post as O1001.
const PROGRAM_KEY = 'chipwise.wb.program.';
function programNumber() {
  try { return localStorage.getItem(PROGRAM_KEY + S.jobId) || 'O1001'; } catch { return 'O1001'; }
}
const COMMENT_KEY = 'chipwise.wb.comment.';
function programComment() {
  try { return localStorage.getItem(COMMENT_KEY + S.jobId) ?? ''; } catch { return ''; }
}
$('#menu').addEventListener('input', (e) => {
  if ('menuComment' in e.target.dataset) {
    try { localStorage.setItem(COMMENT_KEY + S.jobId, e.target.value); } catch { /* storage unavailable */ }
    return;
  }
  if (!('menuProgram' in e.target.dataset)) return;
  const text = e.target.value.trim().toUpperCase();
  S.programError = programNumberProblem(text);
  if (!S.programError) { try { localStorage.setItem(PROGRAM_KEY + S.jobId, text); } catch { /* storage unavailable */ } }
  const box = e.target.closest('.fld');
  box.classList.toggle('invalid', Boolean(S.programError));
  box.querySelector('.msg')?.remove();
  if (S.programError) box.insertAdjacentHTML('beforeend', `<div class="msg">${h(S.programError)}</div>`);
});
$('#menu').addEventListener('change', (e) => {
  if (e.target.dataset.menu === 'post') enqueue('Change post', (id) => api.settings(id, {post:e.target.value}));
});
$('#menu').addEventListener('click', async (e) => {
  const b = e.target.closest('[data-menu]');
  if (!b) return;
  if (b.dataset.menu === 'to-post') { openMenu('post'); return; }
  if (b.dataset.menu === 'to-issues') { openMenu('issues'); return; }
  if (b.dataset.menu === 'held') {
    const exp = S.post.result.export;
    const issue = b.dataset.held != null ? exp.held[Number(b.dataset.held)].heldBy : exp.heldBy?.[0];
    if (issue) showIssue(issue);
    return;
  }
  if (b.dataset.menu === 'issue') { showIssue(S.issues.issues[Number(b.dataset.index)]); return; }
  if (b.dataset.menu === 'issue-item') {
    const issue = S.issues.issues[Number(b.dataset.index)];
    const item = issue.items[Number(b.dataset.item)];
    showIssue({...issue, target:{...issue.target, ...item.target}, at:item.at ?? null}, item);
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
    if (S.programError) { $('#post-program')?.focus(); return; }
    const job = S.job;
    S.post = {busy:true};
    renderMenu();
    try {
      // No post options: the server posts with the job's own, the ones the
      // replay checked, so the post never refuses or holds what the job's
      // readiness called postable.
      const result = await api.post(job.jobId, {programNumber:programNumber(), comment:programComment() || null, fileName:job.file.name.replace(/\.(step|stp)$/i, ''),
        split:'perSetup', post:job.settings.post});
      S.post = {result};
      if (result?.export?.eligible !== false) { download(downloads(job, result)); result.downloaded = true; }
    } catch (error) {
      S.post = {error:error.message};
    }
    renderMenu();
  } else if (b.dataset.menu === 'save') {
    await saveJob();
  }
});

// The job as a file in the downloads, to open again later.
async function saveJob() {
  if (!S.jobId || !S.job) return;
  try {
    const text = await api.saveFile(S.jobId);
    const href = URL.createObjectURL(new Blob([text], {type:'application/json'}));
    download([{name:`${S.job.file.name.replace(/\.(step|stp)$/i, '')}.chipwise.json`, url:href}]);
    setTimeout(() => URL.revokeObjectURL(href), 1000);
    toast('Job saved to your downloads.');
  } catch (error) { toast(error.message, true); }
}
$('#savebtn').addEventListener('click', saveJob);

// ---------- start screen ----------

$('#start-version').addEventListener('click', () => {
  $('#start').hidden = true;
  openPanel({kind:'model'});
  $('[data-sp-file]', $('#rbody'))?.click();
});
$('#samples').addEventListener('click', (e) => {
  const b = e.target.closest('[data-sample]');
  if (b) create(b.dataset.sample);
});
$('#recent').addEventListener('click', (e) => {
  const b = e.target.closest('[data-recent]');
  if (!b) return;
  if (b.dataset.recent === S.jobId) $('#start').hidden = true;
  else attach(b.dataset.recent).catch((error) => showStart(error.message));
});
$('#pick').addEventListener('click', () => $('#file-input').click());
$('#file-input').addEventListener('change', (e) => {
  const f = e.target.files?.[0];
  // Cleared, so the same file can be chosen again.
  e.target.value = '';
  if (f) create(f);
});
const drop = $('#drop');
drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('over'); });
drop.addEventListener('dragleave', () => drop.classList.remove('over'));
drop.addEventListener('drop', (e) => {
  e.preventDefault();
  drop.classList.remove('over');
  const f = e.dataTransfer.files?.[0];
  if (f) create(f);
});
// A STEP dropped on an open job is a newer version of its model.
const app = $('#app');
const isStep = (f) => /\.(step|stp)$/i.test(f?.name ?? '');
app.addEventListener('dragover', (e) => {
  if (!S.job || !$('#start').hidden || !e.dataTransfer?.types.includes('Files')) return;
  e.preventDefault();
  app.classList.add('dropping');
});
app.addEventListener('dragleave', (e) => { if (!e.relatedTarget || !app.contains(e.relatedTarget)) app.classList.remove('dropping'); });
app.addEventListener('drop', (e) => {
  app.classList.remove('dropping');
  if (!S.job || !$('#start').hidden) return;
  e.preventDefault();
  const f = e.dataTransfer.files?.[0];
  if (isStep(f)) compareModel(f);
  else if (f) toast('Drop a .step file to bring in a new version of the model');
});
$('#start').addEventListener('click', (e) => { if (e.target.id === 'start' && S.job) $('#start').hidden = true; });

if (innerWidth < 760) { $('#left').classList.add('fold'); $('#lfold').setAttribute('aria-expanded','false'); }
window.__workbench = {S, viewport, select, seek, pickFree, featureById, onEvent, apply, arrowAt};
boot();
