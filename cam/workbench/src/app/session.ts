// Opening jobs, the server's events, applying snapshots, and the one queue
// every edit goes through.
import { PREVIEW_OPEN, api } from '../api.ts';
import { Manifest } from '../../contracts/manifest.js';
import { buildDocument } from '../../contracts/document.js';
import { hasPlan, subscribe } from '../../contracts/status.js';
import { firstUnzeroed, gateStep } from '../../contracts/route.js';
import { closeInspection } from './stockInspection.ts';
import { S, STORE, clockSig, jobState, lensSig, litSig, redraw, startSig, tagsSig, toast, viewport } from './state.ts';
import { beginGen, built, clearPlayback, collisionStops, finished, prefetchPlayback, loadPlan, pauseForEdit, placeBuilt, rebuildTimeline, showWorking, syncChecks, track } from './plan.ts';
import { openPanel, syncIssues, syncMark } from './select.ts';
import { selectionFaces, syncSnaps } from './picking.ts';
import { loadShop, refreshShop } from './shop.ts';
import { syncView } from './view.ts';
import { dial } from './angle.ts';
import { markTargetEdit, noteTargetRevision, recordTarget } from './machiningTarget.ts';
import { geometryDraftOperations, reconcileGeometryEditors } from './geometry.ts';
import type { Job } from '../types.ts';
import type { EditStep, Preview, QueuedEdit } from './state.ts';

export async function boot() {
  try {
    S.manifest = await Manifest.load();
    loadShop();
  } catch (error: any) {
    S.offline = error.message;
    redraw();
    return;
  }
  redraw();
  window.addEventListener('hashchange', followJobAddress);
  let stored: string | null = null;
  try { stored = sessionStorage.getItem(STORE); } catch { /* storage unavailable */ }
  await openAddress(stored);
}

let addressRequest = 0;
function followJobAddress() { void openAddress(); }

// A fragment change reuses the document. Keep the old editor inert until
// the requested job takes over, including when Back races a slow job read.
export async function openAddress(fallback: string | null = null) {
  const id = new URLSearchParams(location.hash.slice(1)).get('job') || fallback;
  const request = ++opening;
  addressRequest = request;
  const root = document.getElementById('root')!;
  const current = S.preview?.baseId ?? S.jobId;
  root.inert = true;
  try {
    if (!id || current === id) {
      if (!current) showStart();
      return;
    }
    if (S.preview?.applying || S.edits.size) {
      toast('Finish saving before switching jobs.', true);
      return;
    }
    await attach(id, request);
  } catch (error: any) {
    if (request === opening) showStart(error.message);
  } finally {
    if (request === addressRequest) {
      root.inert = false;
      const active = S.preview?.baseId ?? S.jobId;
      if (active && active !== id) history.replaceState(null, '', `#job=${encodeURIComponent(active)}`);
    }
  }
}

// Closing Open or choosing another job invalidates an outstanding read.
let opening = 0, attached = 0;
export function showStart(note = '') {
  opening++;
  startSig.value = {...startSig.value, open:true, note, progress:false, missing:undefined};
  void loadRecent();
}

export function hideStart() {
  opening++;
  startSig.value = {...startSig.value, open:false, progress:false, missing:undefined};
}

// The jobs to go back to, the open one marked. Opening another part leaves
// each of them saved as it was.
export async function loadRecent() {
  let jobs: any[] = [];
  try { jobs = await api.recent(); } catch { /* no workspace list */ }
  startSig.value = {...startSig.value, recent:jobs};
}

export async function create(input: string | File) {
  if (!leavePreview()) return;
  const request = ++opening;
  let saved = typeof input === 'string' ? undefined : startSig.value.missing?.saved;
  startSig.value = {...startSig.value, progress:true, note:typeof input === 'string' ? 'Opening the sample…' : `Reading ${input.name}…`};
  try {
    // Save downloads a job document. The server finds its original STEP by
    // digest, or asks for the matching bytes in a second, multipart request.
    let file: string | File | null = input;
    if (typeof input !== 'string' && /\.json$/i.test(input.name)) {
      const text = await input.text();
      if (request !== opening) return;
      try { saved = JSON.parse(text); }
      catch { throw new Error('Could not read the saved job. Choose a Chipwise JSON file.'); }
      file = null;
    }
    const created = await api.create(file, saved);
    if (request === opening) await attach(created.jobId, request);
  } catch (error: any) {
    if (request !== opening) return;
    const name = error.details?.file?.name;
    if (saved && name && (error.status === 404 || error.status === 422)) {
      startSig.value = {...startSig.value, open:true, progress:false, note:error.message, missing:{saved, name}};
    } else showStart(error.message);
  }
}

export async function attach(id: string, request = ++opening, model?: object) {
  // The job being previewed is the job open.
  if (S.preview && id === S.preview.baseId) { hideStart(); return; }
  if (S.inspection) closeInspection();
  let job;
  try { job = await api.job(id); }
  catch (error) {
    if (request !== opening) return;
    throw error;
  }
  if (request !== opening || (model && S.reimport !== model)) return;
  if (!S.preview && geometryDraftOperations().length && !globalThis.confirm?.('Discard unfinished geometry selections?')) return;
  if (!leavePreview()) return;
  const session = ++attached;
  S.unsubscribe?.();
  clearTimeout(refreshTimer);
  refreshDue = 0;
  reading?.controller.abort();
  reading = null;
  queue = Promise.resolve();
  clearPlayback();
  Object.assign(S, jobState(id));
  clockSig.value = {t:0, playing:false, label:'', motion:null};
  lensSig.value = tagsSig.value = null;
  litSig.value = [];
  viewport.pinned = null;
  viewport.setBodyLook({});
  viewport.clearSetups();
  // Nothing of the last job stays in the view: its tool and its marker.
  viewport.showTool(null);
  viewport.tool.visible = false;
  viewport.setMarker(null);
  try { sessionStorage.setItem(STORE, id); } catch { /* storage unavailable */ }
  history.replaceState(null, '', `#job=${encodeURIComponent(id)}`);
  startSig.value = {...startSig.value, open:false, progress:false, missing:undefined};
  S.unsubscribe = subscribe(api.events(id), (event) => { if (attached === session) onEvent(event); });
  apply(job);
  void loadBodies();
  // A new job has no machine or setups.
  if (!job.settings?.machine?.profileId) openPanel({kind:'machine'});
}

// Events are hints. Keep one pending read, never postponing an earlier
// one, and check back while a plan is outstanding even if the last event
// or its GET is lost. Only the GET times out, never the machining plan.
const pollInterval = 3000;
let refreshTimer = 0, refreshDue = 0;
let reading: {controller:AbortController, again:boolean} | null = null;
export function refreshSoon(ms = 120) {
  const due = Date.now() + ms;
  if (refreshDue && refreshDue <= due) return;
  refreshDue = due;
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(refresh, ms) as unknown as number;
}

export async function refresh() {
  if (!S.jobId) return;
  clearTimeout(refreshTimer);
  refreshDue = 0;
  if (reading) {
    reading.again = true;
    return;
  }
  const controller = new AbortController();
  const read = reading = {controller, again:false};
  const deadline = setTimeout(() => controller.abort(), 15000);
  try {
    const job = await api.job(S.jobId, controller.signal);
    if (reading === read) apply(job);
  } catch (error: any) {
    if (reading !== read) return;
    if (error.status === 404 && S.preview?.jobId === S.jobId) { previewLost(S.preview); return; }
    S.offline = controller.signal.aborted ? 'Reading the job timed out. Retrying…' : error.message;
    redraw();
    if (error.status !== 404) refreshSoon(pollInterval);
  } finally {
    clearTimeout(deadline);
    if (reading === read) {
      reading = null;
      if (read.again) refreshSoon(0);
    }
  }
}

// A tab brought to the front fetches its job, which also moves the job's
// plan ahead of saved jobs that only background tabs resumed.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') refreshSoon(0);
});

export function onEvent(event: any) {
  if (event.type === 'open' || event.type === 'disconnect') {
    if (S.progress?.targets?.size) { S.progress.targets.clear(); redraw(); }
    if (event.type === 'open') refreshSoon(0);
    return;
  }
  if (event.type === 'target') { recordTarget(event); return; }
  if (event.type === 'phase') {
    if (event.rev < Math.max(S.job?.rev ?? 0, S.phase?.rev ?? 0)) return;
    S.phase = event;
    track(event);
    if (event.phase === 'planning' && event.pct >= 100) noteTargetRevision(event.rev, 'ready');
    if (event.rev > (S.job?.rev ?? 0)) refreshSoon();
    redraw();
  }
  // The plan is published: fetch it now, and say it is loading meanwhile.
  if (event.type === 'rev' && event.state === 'ready') { S.ready = Math.max(S.ready ?? 0, event.rev); redraw(); refreshSoon(0); }
  if (event.type === 'rev' && event.phase !== 'verifying' &&
      (event.state === 'planning' || event.state === 'ready' || event.state === 'error')) noteTargetRevision(event.rev, event.state);
  // The part, its setups and the toolpaths to come are published once the
  // features are found, long before the toolpaths are made.
  if (event.type === 'phase' && event.pct >= 100) refreshSoon();
  if (event.type === 'playback') prefetchPlayback(event);
  if (event.type === 'built') {
    if (event.rev > (S.job?.rev ?? 0)) refreshSoon();
    finished(event);
    void built(event);
  }
  if (event.type === 'verify' && event.pct >= 100) S.issues = null;
  if (event.type === 'rev' && event.state !== 'ready' || event.type === 'verify' && event.pct >= 100) refreshSoon();
  if (event.type === 'verify') redraw();
}

// ---------- applying a snapshot ----------

export function apply(job: Job) {
  if (!job || job.jobId !== S.jobId || (S.job && job.rev < S.job.rev)) return;
  // A snapshot taken while the plan was still being made, arriving after the
  // plan itself: it would start the sim waiting for a plan that is done.
  if (S.published != null && S.published >= job.rev && job.planning) return;
  S.offline = null;
  S.job = job;
  if (job.planning || S.ready > job.rev || S.progress?.rev > job.rev || S.gen?.rev > job.rev) refreshSoon(pollInterval);
  // A STEP that could not be read leaves the job without a part for good:
  // say why where the file was opened, once, instead of a read that never ends.
  if (job.readError && S.readError !== job.jobId) {
    S.readError = job.jobId;
    showStart(job.readError);
  }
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
  const failed = job.planError && !job.planning;
  if ((hasPlan(job) || failed) && !(S.progress?.rev > job.rev)) S.progress = null;
  if (failed && !(S.gen?.rev > job.rev)) {
    // A failed revision has no published paths. Late partial results and
    // delayed planning snapshots must not start it again.
    S.published = job.rev;
    clearPlayback();
    pauseForEdit();
    S.gen = S.cut = S.planKey = S.planDone = null;
    S.current = S.hotError = S.pausedAt = null;
    S.sims.clear();
    S.volumes.clear();
    for (const id of viewport.setups.keys()) {
      viewport.setPaths(id, []);
      viewport.setTimeline(id, null);
    }
  }
  api.setRevision(job.jobId, job.rev);
  S.doc = buildDocument(S.manifest, job);
  reconcileGeometryEditors();
  // Paused on a danger, the rest keeps only what this snapshot still finds.
  collisionStops();
  // What each toolpath was when last planned, shown on its row while a
  // replan has not reached it yet.
  if (hasPlan(job)) S.planned = new Map(S.doc.ops);
  if (S.focus && !job.setups.some((s) => s.id === S.focus)) S.focus = null;
  // A job opens on its toolpaths, with each setup's steps above them: as
  // much as there is to see, as soon as it is there.
  if (!S.stage && job.setups.length) {
    S.stage = 'toolpaths';
    S.routeSetup = firstUnzeroed(job)?.id ?? job.setups[0]?.id ?? null;
    S.step = gateStep(S.manifest);
  }
  if (!job.setups.some((s) => s.id === S.routeSetup)) S.routeSetup = job.setups[0]?.id ?? null;
  if (S.gen && placeBuilt()) rebuildTimeline();
  document.title = `${job.file?.name ?? 'Chipwise'} · Chipwise`;
  if (!S.sims.size) rebuildTimeline();
  refreshShop();
  void loadGeometry(job);
  const planned = hasPlan(job);
  if (planned) void loadPlan(job);
  else if (job.planning) beginGen(job.rev);
  syncMark();
  showWorking();
  syncView();
  redraw();
}

// Part, fixtures and features only change when setups or the part do; another
// part of an assembly picked as the part changes its bounds and its bodies.
let geometryLoad: {jobId:string, rev:number, key:string} | null = null;

async function loadGeometry(job: Job) {
  const model = JSON.stringify([job.file?.sha256, job.file?.modelBounds]);
  const key = JSON.stringify([model, job.setups.map((s) => [s.id, s.frame, s.stockBounds, s.fixtures, s.wcs])]);
  const {jobId, rev} = job;
  if (key === S.sceneKey && !geometryLoad) return;
  if (geometryLoad?.jobId === jobId && geometryLoad.rev === rev && geometryLoad.key === key) return;
  if (S.sceneKey && JSON.parse(S.sceneKey)[0] !== model) void loadBodies();
  const loading = job.setups.length ? {jobId, rev, key} : null;
  geometryLoad = loading;
  // The scene key belongs to a completed load. Another snapshot can retry
  // the same geometry after a transient response during a setup edit.
  S.sceneKey = null;
  viewport.clearSetups(job.setups.map((s) => s.id));
  if (!loading) { S.sceneKey = key; void loadModel(job); return; }
  for (const setup of job.setups) viewport.placeSetup(setup.id, setup);
  const session = attached;
  const current = () => session === attached && loading === geometryLoad && S.job?.jobId === jobId && S.job.rev === rev;
  const transient = (error: any) => error.status === 409 || error.status === 425;
  const loaded = await Promise.all(job.setups.map(async (setup) => {
    try {
      const [part, fixtures, features] = await Promise.all([
        api.mesh(jobId, 'part', setup.id, rev),
        api.mesh(jobId, 'fixtures', setup.id, rev).catch((error) => {
          if (transient(error)) throw error;
          return null;
        }),
        api.features(jobId, setup.id, rev)]);
      if (!current()) return false;
      await viewport.setPart(setup.id, part, current);
      if (!current()) return false;
      await viewport.setFixtures(setup.id, fixtures, current);
      if (!current()) return false;
      S.features.set(setup.id, features);
      return true;
    } catch (error: any) {
      if (current()) {
        if (transient(error)) refreshSoon(400);
        else console.warn('geometry', setup.id, error);
      }
      return false;
    }
  }));
  const accepted = current();
  if (geometryLoad === loading) geometryLoad = null;
  if (!accepted || !loaded.every(Boolean)) return;
  S.sceneKey = key;
  // An empty job has nothing to frame yet; its first setup does.
  if (S.firstView !== job.jobId && job.setups.length) { S.firstView = job.jobId; viewport.home(false); }
  viewport.layoutMachine();
  syncView();
  redraw();
}

// A job with no setups yet shows the part as modelled, so the machine and
// the first setup are picked looking at it.
const MODEL_VIEW = '';
async function loadModel(job: Job) {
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
      await viewport.setPart(MODEL_VIEW, part, () => S.job?.jobId === job.jobId && !S.job.setups.length);
      if (S.jobId !== job.jobId || S.job?.setups.length) return;
      viewport.activate(MODEL_VIEW, false);
      viewport.home(false);
      return;
    } catch { await new Promise((resolve) => setTimeout(resolve, wait)); }
  }
}

export async function loadBodies() {
  const id = S.jobId;
  for (let wait = 400; wait < 8000; wait *= 1.5) {
    try {
      const bodies = await api.bodies(id!);
      if (S.jobId !== id) return;
      S.bodies = bodies;
      syncView();
      redraw();
      return;
    } catch (error: any) {
      // Not analysed yet; a server without bodies says 404.
      if (error.status === 404 || S.jobId !== id) return;
      await new Promise((resolve) => setTimeout(resolve, wait));
    }
  }
}

// ---------- another job of the same part on screen ----------

// The job shown becomes another one of the same part: a preview of it, or
// the job again after Apply or Discard. The view, selection, playhead and
// open panes stay; what is planned is read again for the job now shown.
// `same` says the new job holds what the shown one held, so the shown plan
// is its plan too; otherwise the shown plan plays as an earlier plan would,
// as far as it is the same as `known`, the new job's plan when the page has
// it. A shown plan loaded whole that is the new job's published plan is not
// read again: its paths, simulations and checks stay as they are.
export function showJob(job: Job, same: boolean, known: any = null) {
  const from = S.job;
  if (S.inspection && job.jobId !== from?.jobId) closeInspection();
  const carry = same && from && S.planDone === `${from.jobId}:${from.rev}` && hasPlan(job);
  S.unsubscribe?.();
  clearTimeout(refreshTimer);
  refreshDue = 0;
  reading?.controller.abort();
  reading = null;
  clearPlayback();
  pauseForEdit();
  // Apply can acknowledge a revision before its inputs have been checked
  // against the preview. Only a published plan can inherit current playback.
  const shift = from ? job.rev - from.rev - (carry ? 0 : 1) : 0;
  for (const sim of S.sims.values()) sim.rev += shift;
  Object.assign(S, {jobId:job.jobId, job:null, phase:null, published:null, ready:0, gen:null, progress:null,
    targetRevision:null, targetEditRev:job.rev, planKey:null, planDone:null, controller:null, issues:null, offline:null, post:{}});
  S.axisAngles.clear();
  if (!same) S.cut = known;
  if (carry) {
    const key = `${job.jobId}:${job.rev}`;
    Object.assign(S, {planKey:key, planDone:key, published:job.rev, controller:new AbortController()});
    // Checks asked for under the job shown are asked again of this one.
    for (const sim of S.sims.values()) {
      // The published plan and pose clock carry across together. Inspection
      // still names the receiving job's verification run.
      if (sim.timeline) sim.timeline.stockState = job.stockState;
      if (sim.timeline?.verified === false) sim.asked = false;
    }
  }
  // The A-axis dial open on a toolpath stays open on it.
  const turning = dial.peek();
  if (turning && turning.job === from?.jobId) dial.value = {...turning, job:job.jobId, previewRev:null};
  const session = attached, id = job.jobId;
  S.unsubscribe = subscribe(api.events(id), (event) => { if (attached === session && S.jobId === id) onEvent(event); });
  apply(job);
  // The clock plays the simulations shown as this job's, or as far as they are.
  rebuildTimeline();
}

// Opening another job drops an open preview, once the operator says so.
export function leavePreview() {
  const p = S.preview;
  if (!p) return true;
  if (p.applying || p.steps && !globalThis.confirm?.('Discard the previewed changes?')) return false;
  if (!p.steps && geometryDraftOperations().length && !globalThis.confirm?.('Discard unfinished geometry selections?')) return false;
  dropPreview(p, false);
  return true;
}

// The job shows again as it was before the preview, and the copy goes once
// the edits already sent to it are answered. `same` when nothing in the
// copy is changed.
export function dropPreview(p: Preview, same: boolean) {
  const shown = p.jobId && S.jobId === p.jobId;
  closePreview(p, 'discarded');
  S.pending.clear();
  // With an empty Apply, any field edits still pending arrived during Apply
  // and will start the next preview.
  if (!same) S.pendingFields.clear();
  for (const [token, edit] of S.edits) if (edit.preview === p) S.edits.delete(token);
  S.geometrySaves.clear();
  S.geometryEditors.clear();
  S.geoAim = S.geoHover = null;
  if (shown) {
    showJob(p.baseJob, same, p.baseCut);
    if (S.selected && !S.doc?.ops.has(S.selected)) S.selected = null;
    refreshSoon(0);
  } else redraw();
  void chain(async () => { if (p.jobId) await api.discardPreview(p.jobId).catch(() => {}); });
}

// A preview is over: Apply made it the job's, Discard or a lost copy dropped
// it. Edits still queued for it go to the job or nowhere (see enqueue).
export function closePreview(p: Preview, state: 'applied' | 'discarded' | 'failed') {
  p.state = state;
  if (state === 'applied') for (const [op, axis] of p.directionHistory ?? []) {
    if (axis) S.lastAxis.set(op, axis);
    else S.lastAxis.delete(op);
  }
  if (S.preview === p && state !== 'applied') S.orientPick = null;
  if (p.jobId) api.previewClosed(p.jobId);
  if (S.preview === p) S.preview = null;
  globalThis.removeEventListener?.('beforeunload', holdPreview);
}

export function holdPreview(e: Event) {
  if (!S.preview?.steps) return;
  e.preventDefault();
  (e as any).returnValue = '';
}

// ---------- edits ----------

// Runs a task in order with every edit, outside of any one job.
export function chain<T>(task: () => Promise<T>): Promise<T | undefined> {
  const run = queue.then(task).catch((error) => { console.warn(error); return undefined; });
  queue = run;
  return run;
}

let queue: Promise<any> = Promise.resolve();
// `step` counts what the edit does to an open preview: one more change, or
// a change of it undone or done again.
export function enqueue(label: string, run: (id: string) => Promise<any>, step: EditStep = 'edit', active?: () => boolean): Promise<any> {
  const p = S.preview, session = attached, shown = S.jobId;
  const historyTarget = p && step !== 'edit' ? availableHistory(p, step) : undefined;
  if (p && step !== 'edit' && !historyTarget) return Promise.resolve();
  pauseForEdit();
  // Include time spent waiting for the preview copy and earlier edits.
  // Discard and reattachment can retire an edit before its reply comes in.
  const edits = S.edits, token = Symbol();
  const pending: QueuedEdit = {preview:p, step, historyTarget};
  edits.set(token, pending);
  markTargetEdit();
  redraw();
  // An edit made while a preview is open is the preview's. It goes to the
  // preview once it is made, to the job once the preview is applied, and
  // nowhere once the preview is discarded.
  const target = () => !p ? shown : p.state === 'open' ? p.jobId : p.state === 'applied' ? p.baseId : null;
  queue = queue.then(async () => {
    const job = target();
    if (!job || attached !== session) return;
    // A rejected edit must not send Undo back to the preceding change.
    if (p && step !== 'edit' && (p.state !== 'open' || historyOf(p)[step].at(-1) !== historyTarget)) return;
    const current = () => attached === session && target() === job && (!active || active());
    try {
      // An edit that aims at features is checked against the last plan with
      // the same setups; while a change to the setups is being planned the
      // server says "too early", so wait for it and send again.
      let result;
      for (let attempt = 0; ; attempt++) {
        if (!current()) return;
        if (job === S.jobId) { markTargetEdit(); redraw(); }
        try { result = await run(job); break; } catch (error: any) {
          if (error.status !== 425 || attempt >= 3) throw error;
          if (!await planSettled(job, current)) throw error;
        }
      }
      if (!current()) return;
      pending.step = null;
      // Some actions first ask for feasibility and return without writing.
      if (p && job === p.jobId && (result?.job || typeof result?.rev === 'number')) {
        const history = historyOf(p);
        advanceHistory(history, step, historyTarget ?? token);
        p.steps = history.undo.length;
        p.undone = history.redo.length;
        if (step === 'edit') p.labels = [...p.labels, label];
      }
      if (result?.job) apply(result.job);
      else if (job === S.jobId) refreshSoon(0);
      return result;
    } catch (error: any) {
      if (!current()) return;
      pending.step = null;
      if (p) redraw();
      if (p && job === p.jobId) p.rejected++;
      if (p && job === p.jobId && error.status === 404) { previewLost(p); return; }
      if (job !== S.jobId) return;
      if (error.status === 409) { await refresh(); if (attached === session) toast('The job changed. Showing the latest version.'); }
      else if (error.status === 425) { refreshSoon(400); toast('Still planning. Try again in a moment.'); }
      else { toast(error.message || `${label} failed`, true); refreshSoon(0); }
    }
  }).finally(() => {
    if (edits.delete(token) && edits === S.edits && (p || !edits.size)) redraw();
  });
  return queue;
}

// Resolves once the server has published a plan for the job's revision.
async function planSettled(id: string, current: () => boolean, limit = 180000) {
  const until = Date.now() + limit;
  while (current() && Date.now() < until) {
    await new Promise((resolve) => setTimeout(resolve, 400));
    if (!current()) return false;
    const job = await api.job(id, AbortSignal.timeout(15000)).catch(() => null);
    if (!current()) return false;
    if (job) apply(job);
    if (job?.planError) throw new Error(job.planError.message);
    if (hasPlan(job)) return true;
  }
  return false;
}

// The preview's copy is gone, as after a server restart: the job shows
// again as it was, and the operator is told the changes were not applied.
function previewLost(p: Preview) {
  if (p.state !== 'open') return;
  dropPreview(p, false);
  toast('The preview ended. Its changes were not applied.', true, 9000);
}

// Use the same entry identities in the queued projection and the confirmed history.
type EditHistory = {undo: symbol[], redo: symbol[]};
const histories = new WeakMap<Preview, EditHistory>();

function historyOf(p: Preview) {
  let history = histories.get(p);
  if (!history) {
    history = {undo:[], redo:[]};
    histories.set(p, history);
  }
  return history;
}

function advanceHistory(history: EditHistory, step: EditStep, entry: symbol) {
  if (step === 'edit') { history.undo.push(entry); history.redo.length = 0; }
  else if (history[step].at(-1) === entry) {
    history[step].pop();
    history[step === 'undo' ? 'redo' : 'undo'].push(entry);
  }
}

function availableHistory(p: Preview, step: 'undo' | 'redo') {
  if (p.applying) return undefined;
  const history = historyOf(p);
  const projected = {undo:[...history.undo], redo:[...history.redo]};
  for (const [token, edit] of S.edits) {
    if (edit.preview === p && edit.step) advanceHistory(projected, edit.step, edit.historyTarget ?? token);
  }
  return projected[step].at(-1);
}

export const canUndo = () => Boolean(S.preview ? availableHistory(S.preview, 'undo') : S.job?.history?.undo);
export const canRedo = () => Boolean(S.preview ? availableHistory(S.preview, 'redo') : S.job?.history?.redo);

export async function undo() {
  if (S.preview) {
    await enqueue('Undo', (id) => api.history(id, 'undo'), 'undo');
    return;
  }
  // Undoing a new version of the model opens the job as it was.
  const back = S.swapBack;
  if (!S.job?.history?.undo && back?.from === S.jobId) {
    S.swapBack = null;
    try { await attach(back.to); toast(`Back on ${back.name}`); } catch (error: any) { toast(error.message, true); }
    return;
  }
  void enqueue('Undo', (id) => api.history(id, 'undo'));
}
export function redo() {
  if (S.preview) return enqueue('Redo', (id) => api.history(id, 'redo'), 'redo');
  return enqueue('Redo', (id) => api.history(id, 'redo'));
}

// Starts downloads from links that live outside any menu.
export function download(files: {name: string, url: string}[]) {
  files.forEach((f, i) => setTimeout(() => {
    const a = document.createElement('a');
    a.href = f.url;
    a.download = f.name;
    a.hidden = true;
    document.body.append(a);
    a.click();
    a.remove();
  }, i * 250));
}

// The job as a file in the downloads, to open again later.
export async function saveJob() {
  if (!S.jobId || !S.job) return;
  if (S.preview) { toast(PREVIEW_OPEN, true); return; }
  try {
    const text = await api.saveFile(S.jobId);
    const href = URL.createObjectURL(new Blob([text], {type:'application/json'}));
    download([{name:`${S.job.file.name.replace(/\.(step|stp)$/i, '')}.chipwise.json`, url:href}]);
    setTimeout(() => URL.revokeObjectURL(href), 1000);
    toast('Job saved to your downloads.');
  } catch (error: any) { toast(error.message, true); }
}

// A newer version of the model: compared first, then the job moves onto it
// as a new job when the operator says so. The old job stays as it was.
export async function compareModel(file: File | undefined) {
  if (file) await compare({file, name:file.name});
}

// Another product of the job's STEP picked as the part is a new model too.
// A job with no setup, toolpath or body picks to keep moves at once.
export async function pickProduct(product: number, name: string) {
  const picks = S.bodies?.selection;
  if (S.job?.setups.length || S.doc?.ops.size || picks?.part || picks?.stock || picks?.fixture) {
    await compare({product, name});
    return;
  }
  S.reimport = {product, name, report:{}};
  if (!await useModel()) {
    if (S.reimport?.error) { toast(S.reimport.error, true); S.reimport = null; redraw(); }
    return;
  }
  if (S.job?.settings?.machine?.profileId) openPanel({kind:'bodies', role:'part'});
}

export async function compareMeshLimit(meshLimitMm: number | null) {
  await compare({meshLimitMm, name:S.job?.file?.name ?? 'the model'});
}

async function compare(model: {file?: File, product?: number, meshLimitMm?: number | null, name: string}) {
  const id = S.jobId;
  if (!id) return;
  if (S.panel?.kind !== 'model') openPanel({kind:'model'});
  // The same product can be picked twice with another request in between.
  // Only the currently open comparison owns its highlights and report.
  const request = S.reimport = {...model};
  redraw();
  const current = () => S.reimport === request;
  try {
    const result = await api.reimport(id, model, false);
    const {report, preview} = result;
    if (!current()) return;
    Object.assign(request, {report});
    // The faces the new version changes, lit on the part as it is now, and
    // the new version drawn see-through over it.
    viewport.setHighlight(selectionFaces(), [...(report?.faces?.movedIds ?? []), ...(report?.faces?.resizedIds ?? []), ...(report?.faces?.lostIds ?? [])]);
    if (preview?.model) {
      const setup = viewport.active;
      api.mesh(id, 'part', setup || undefined, undefined, undefined, preview.model)
        .then((bytes) => { if (current() && viewport.active === setup) viewport.setModelGhost(setup, bytes); }).catch(() => {});
    }
  } catch (error: any) {
    if (!current()) return;
    S.reimport = {error:error.message};
  }
  redraw();
}

export async function useModel() {
  const r = S.reimport;
  if (!r?.report || r.applying) return false;
  const pending = S.reimport = {...r, applying:true};
  let request = opening;
  redraw();
  try {
    const before = {id:S.jobId, name:S.job?.file?.name ?? 'the previous version'};
    const {jobId} = await api.reimport(S.jobId!, {file:r.file, product:r.product, meshLimitMm:r.meshLimitMm}, true);
    if (request !== opening || pending !== S.reimport) return false;
    // The toolpaths keep their ids on the new model, so a marked issue is
    // looked for again in its plan.
    const mark = S.mark;
    // The new version is a new job; undo in it goes back to the old one
    // until it has edits of its own.
    request = ++opening;
    await attach(jobId, request, pending);
    if (request !== opening || S.jobId !== jobId) return false;
    S.swapBack = {from:jobId, to:before.id, name:before.name};
    S.mark = mark;
    syncMark();
    toast(r.meshLimitMm !== undefined ? 'Model mesh resolution updated' : `The job is on ${r.name} now`);
    return true;
  } catch (error: any) {
    if (request !== opening || pending !== S.reimport) return false;
    S.reimport = {error:error.message};
    redraw();
    return false;
  }
}
