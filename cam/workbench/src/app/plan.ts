// The plan as it is made and the clock that plays it. The sim is a player
// of the toolpaths already made: the last simulation keeps playing every
// toolpath a new plan makes again just as it was, and the clock waits at a
// fence on the first toolpath that comes out different (or is not made
// yet) until the new simulation is in.
import { api } from '../api.ts';
import { Timeline, PlaybackRequests } from '../../contracts/timeline.js';
import { loadSimulationManifest, loadSimulationVolume } from '../../sim.js';
import { awaitingChecks, firstChange, pathPrint, planningIsNews, setupsToSimulate, unchangedPrefix } from '../../contracts/replan.js';
import { collisions, hasPlan, restAt, restOn, stopBetween } from '../../contracts/status.js';
import { publishedPlan, rowStates } from '../../contracts/progress.js';
import { S, clockSig, redraw, viewport } from './state.ts';
import { syncPlanes, syncSnaps, targetFaces } from './picking.ts';
import { syncBusy } from './view.ts';
import { syncToolPreview } from './inspect.ts';
import { stored, store } from '../lib/format.ts';
import { MIN_VIEW, runsOf, within, type Run } from '../lib/scope.ts';
import type { Job } from '../types.ts';

// ---------- planning progress ----------

// The planner announces each toolpath as it starts it, in cutting order, so
// the one before it has finished. A new revision or pass starts over.
export function track(event: any) {
  if (event.phase !== 'planning' || typeof event.op !== 'string') return;
  // Progress can arrive after its plan came back with the edit.
  if (!planningIsNews(event.rev, S.published)) return;
  beginGen(event.rev);
  if (!enterPass(event.rev, event.builtStart)) return;
  let p = S.progress;
  if (p && (event.rev < p.rev || event.rev === p.rev && event.pass < p.pass)) return;
  if (!p || p.rev !== event.rev || p.pass !== event.pass) p = S.progress = {rev:event.rev, pass:event.pass, done:new Set()};
  if (p.current && p.current !== event.op) p.done.add(p.current);
  if (p.current !== event.op) p.since = Date.now();
  Object.assign(p, {current:event.op, index:event.done, total:event.total});
  redraw();
  showWorking();
  tickPlanning();
}

// A toolpath the planner has just made is done, before the next one starts.
export function finished(event: any) {
  const p = S.progress;
  if (p?.rev !== event.rev || p.pass !== (event.pass ?? p.pass)) return;
  p.done.add(event.op);
  redraw();
}

// While a toolpath is being made, the pill and its row count the time it
// has taken, so a long one reads as working, not stuck.
let planTicker: number | null = null;
function tickPlanning() {
  if (planTicker) return;
  planTicker = setInterval(() => {
    const plan = planning();
    if (!plan?.current) { clearInterval(planTicker!); planTicker = null; return; }
    redraw();
  }, 1000) as unknown as number;
}

// A toolpath's row while a replan is under way and has not reached it: its
// last planned tool, time and state under its current name and number.
export function keptRow(op: any) {
  // The toolpath a failed plan stopped on carries its error.
  const failed = S.job?.planError;
  if (failed?.op === op.id && !S.job!.planning) return {...op, status:'refused', refusal:{title:failed.message}};
  const last = op.status === 'planning' && S.planned.get(op.id);
  return last ? {...last, id:op.id, n:op.n, name:op.name, enabled:op.enabled, isNew:op.isNew} : op;
}

export interface Planning {state: Map<string, string>, current: string | null, index: number, total: number, since: number | null, loading: boolean}

// Where each toolpath is while the plan is being made: done, current or queued.
export function planning(): Planning | null {
  const job = S.job;
  if (!job || !S.doc) return null;
  // Progress for a newer revision than the snapshot means an edit is being planned.
  const p = S.progress?.rev >= job.rev ? S.progress : null;
  if (!p && hasPlan(job)) return null;
  // A plan that failed is not still being made: its error is shown instead.
  if (job.planError && !job.planning && !(p?.rev > job.rev)) return null;
  const order = [...S.doc.ops.keys()] as string[];
  // Published but not in hand yet: whatever is not made yet is loading.
  const loading = publishedPlan(S.phase, S.ready, job.rev) && !(p?.rev > job.rev);
  const current = loading ? null : p?.current ?? null;
  const at = current ? order.indexOf(current) : -1;
  const made = (id: string) => Boolean(p?.done.has(id) || S.gen?.paths.has(id) || (at >= 0 && order.indexOf(id) < at));
  // Until its new path says otherwise, a toolpath that has a result keeps
  // it on screen: most edits leave most toolpaths as they were.
  const kept = (id: string) => Boolean(S.cut?.prints.has(id) || S.planned.get(id)?.status === 'generated');
  const state = rowStates(order, {current, loading, made, kept, now:S.gen?.prints ?? new Map(), before:S.cut?.prints});
  return {state, current, index:p?.index ?? 0, total:p?.total ?? order.length, since:p?.since ?? null, loading};
}

// ---------- toolpaths as they are made ----------

// A new plan has started. New paths are drawn as the planner makes them.
export function beginGen(rev: number) {
  if (!S.doc || S.gen?.rev >= rev || !planningIsNews(rev, S.published)) return;
  // Old times keep the clock steady: a toolpath not made yet keeps its old
  // length, and a made one is timed like its old self was.
  const guess = new Map(), scale = new Map();
  for (const span of S.timeline.spans) {
    const d = span.t1 - span.t0;
    guess.set(span.op, d);
    const est = pathSeconds(span.op);
    if (!span.pending && est > 0) scale.set(span.op, d / est);
    else if (S.gen?.scale.has(span.op)) scale.set(span.op, S.gen.scale.get(span.op));
  }
  // Playback that a plan interrupts picks up again once the sim is new.
  S.gen?.reads?.abort();
  S.gen = {rev, reads:new AbortController(), start:1, version:0, paths:new Map(), placed:new Set(), prints:new Map(), guess, scale, playing:S.playing || Boolean(S.gen?.playing)};
  S.planKey = S.planDone = null;
  S.controller?.abort();
  stopSimulatingBuilt();
  rebuildTimeline();
  void builtSoFar(rev);
}

// A retry starts from the blank, even within one revision. Its first
// version orders callbacks, in-flight /built reads and late subscribers.
function enterPass(rev: number, start: number) {
  const gen = S.gen;
  if (gen?.rev !== rev || start < gen.start) return false;
  if (start > gen.start) {
    stopSimulatingBuilt();
    gen.reads.abort();
    gen.reads = new AbortController();
    gen.start = start;
    gen.version = start - 1;
    gen.paths.clear();
    gen.prints.clear();
    gen.placed.clear();
    S.progress = null;
    for (const [id, sim] of S.sims) {
      if (sim.rev !== rev || !sim.partial) continue;
      S.sims.delete(id);
      S.volumes.delete(id);
      viewport.setTimeline(id, null);
    }
    rebuildTimeline();
  }
  return true;
}

// Toolpaths made before this page heard about the plan.
async function builtSoFar(rev: number) {
  try {
    const gen = S.gen;
    const ops = await api.built(S.jobId!, rev, undefined, gen.reads.signal);
    if (S.gen !== gen || !planningIsNews(rev, S.published)) return;
    for (const op of ops) addBuilt(rev, op);
    rebuildTimeline();
    if (ops.length) simulateBuiltSoon(0);
  } catch { /* the plan moved on */ }
}

export async function built(event: any) {
  if (!S.doc || !planningIsNews(event.rev, S.published)) return;
  if (!(S.gen?.rev >= event.rev)) beginGen(event.rev);
  if (!enterPass(event.rev, event.builtStart)) return;
  try {
    const gen = S.gen;
    const [op] = await api.built(S.jobId!, event.rev, event.op, gen.reads.signal);
    if (S.gen !== gen || !planningIsNews(event.rev, S.published)) return;
    if (!op || !addBuilt(event.rev, op)) return;
    rebuildTimeline();
    // The open toolpath shows its new path as soon as it is made, before
    // the rest of the plan, its simulation or its check.
    showMade(op.id);
    if (op.id === S.selected) redraw();
    // A toolpath that came out different plays as soon as it is simulated;
    // ones made again the same only extend what already plays.
    simulateBuiltSoon(S.gen.prints.get(op.id) === S.cut?.prints.get(op.id) ? 600 : 0);
  } catch { /* the plan moved on or was published */ }
}

export function showMade(id: string) {
  const setup = S.doc?.opSetup.get(id);
  if (id === S.selected && !S.playing && setup === viewport.active) viewport.showPath(setup, id);
}

// While the plan is being made, the toolpaths made so far are simulated as
// they come. The published plan's simulations replace these.
const partial = {timer:0, busy:false, again:false, controller:null as AbortController | null};
function simulateBuiltSoon(ms = 600) {
  clearTimeout(partial.timer);
  partial.timer = setTimeout(simulateBuilt, ms) as unknown as number;
}

function stopSimulatingBuilt() {
  clearTimeout(partial.timer);
  partial.controller?.abort();
  partial.again = false;
}

async function simulateBuilt() {
  const gen = S.gen;
  if (!gen || !S.doc || !gen.paths.size || !planningIsNews(gen.rev, S.published)) return;
  // Out-of-order reads can leave holes. A later setup needs every earlier
  // operation, including refusals, before we know what it starts from.
  const version = gen.version;
  if (gen.paths.size !== version - gen.start + 1) {
    // Let concurrent per-operation reads catch up. For a lost event or
    // failed read, fetch the prefix at most once per observed version.
    if (gen.gap !== version) {
      gen.gap = version;
      simulateBuiltSoon(200);
    } else if (gen.recovered !== version) {
      gen.recovered = version;
      void builtSoFar(gen.rev);
    }
    return;
  }
  if (gen.placed.size !== gen.paths.size) return;
  if (partial.busy) { partial.again = true; return; }
  const setups = setupsToSimulate(S.job!.setups.map((s) => s.id), [...gen.paths.keys()], (id: string) => S.doc.opSetup.get(id), played);
  if (!setups.length) return;
  partial.busy = true;
  const controller = partial.controller = new AbortController();
  const {signal} = controller;
  const rev = gen.rev, jobId = S.jobId!;
  const current = () => !signal.aborted && S.gen === gen && S.jobId === jobId && !(S.published! >= rev);
  // What was made when asked: the simulation is of these, so a later plan
  // plays on from it as far as it leaves them the same.
  const order = cutOrder(S.job!), asked = new Map(gen.prints);
  try {
    for (const id of setups) {
      if (!current()) break;
      try {
        const url = `${api.simUrl(jobId, rev, id)}&built=${version}`;
        const result = await loadSimulationManifest(url, {rev, setup:id, timeline:true}, signal);
        if (result.empty || !current() || result.timeline.built !== version) continue;
        const reused = result.volume?.key && viewport.setups.get(id)?.volume?.key === result.volume.key;
        const decoded = !reused && result.volume && viewport.canRenderVolume
          ? await loadSimulationVolume(new URL(result.volume.url, url).href, result.volume, signal) : null;
        if (!current()) break;
        result.timeline.partial = true;
        // The stock goes in before the clock, so the two always agree.
        if (decoded) await viewport.setVolume(id, result.volume, decoded, signal);
        if (!current()) break;
        S.volumes.delete(id);
        S.sims.set(id, {timeline:result.timeline, rev, partial:true, cut:{order, prints:asked}});
        viewport.setTimeline(id, result.timeline, S.job!.toolLibrary);
        rebuildTimeline();
        seek(S.t, S.t > S.timeline.limit, false);
      } catch (error: any) {
        if (current() && error.status !== 409) console.warn('simulation so far', id, error);
      }
    }
  } finally {
    partial.busy = false;
  }
  if (partial.again) { partial.again = false; simulateBuiltSoon(0); }
}

function addBuilt(rev: number, op: any) {
  const {built, builtStart} = op.result;
  if (!enterPass(rev, builtStart) || S.gen.paths.get(op.id)?.result.built >= built) return false;
  S.gen.version = Math.max(S.gen.version, built);
  S.gen.paths.set(op.id, op);
  S.gen.placed.delete(op.id);
  return placeBuilt();
}

// Puts made toolpaths on their setups. A toolpath the snapshot does not know
// yet (just added) waits for the next snapshot.
export function placeBuilt() {
  let any = false;
  for (const [id, op] of S.gen?.paths ?? []) {
    const setup = S.doc?.opSetup.get(id);
    if (S.gen.placed.has(id) || !setup) continue;
    viewport.putPath(setup, op);
    S.gen.prints.set(id, cutPrint(S.doc.ops.get(id), op));
    S.gen.placed.add(id);
    any = true;
  }
  if (any) simulateBuiltSoon(0);
  return any;
}

// Toolpath ids in cutting order, across the job's setups.
function cutOrder(job: Job) {
  return job.setups.flatMap((setup) => setup.ops.filter((op) => op.enabled !== false).map((op) => op.id));
}

// A toolpath's print: its path and the tool that cuts it. Two simulations of
// toolpaths with the same prints, cut in the same order, remove the same stock.
function cutPrint(op: any, path: any) {
  return `${pathPrint(path)}|${op?.toolId ?? ''}`;
}

// What is known of the newest plan: its cutting order, and the print of each
// toolpath made so far (all of them once it is loaded).
function latestCut() {
  return S.gen ? {order:cutOrder(S.job!), prints:S.gen.prints} : S.cut;
}

// The toolpaths a setup's simulation on screen plays truly: all it has of
// the newest plan, as far as an earlier plan's is left the same.
function played(id: string): Set<string> {
  const sim = S.sims.get(id), newest = S.gen?.rev ?? S.job!.rev;
  const ops: string[] = sim?.timeline?.ops?.map((o: any) => o.id) ?? [];
  if (sim?.rev === newest && !sim.partial) return new Set(ops);
  if (!(sim?.rev <= newest) || !sim.cut) return new Set();
  const same = unchangedPrefix(sim.cut, latestCut());
  return new Set(ops.filter((op) => same.has(op)));
}

function pathSeconds(id: string) {
  return viewport.setups.get(S.doc?.opSetup.get(id))?.paths.seconds(id) ?? 0;
}

// Whether a path of the toolpath is drawn: the last one made, while a new
// one is being made.
export const pathShown = (id: string) => pathSeconds(id) > 0;

// How the clock times the setups still being planned.
function genPreview() {
  const gen = S.gen;
  // A toolpath waits until its path is here, even once the planner says it
  // is made, so the clock never loses a toolpath whose path is on its way.
  const pending = new Set([...S.doc.ops.keys()].filter((id) => !gen.paths.has(id)));
  return {
    pending,
    seconds:(id: string) => pathSeconds(id) * (gen.scale.get(id) ?? 1),
    // A fresh path can precede the simulator's choice of clock.
    timing:(id: string) => gen.paths.get(id)?.result?.timing ?? 'planned',
    guess:(op: any) => gen.guess.get(op.id) ?? op.playbackTime ?? 20,
  };
}

export function showWorking() {
  const op = S.doc?.ops.get(planning()?.current);
  viewport.setWorking(op && S.doc.opSetup.get(op.id) === viewport.active ? targetFaces(op) : []);
}

// ---------- the published plan ----------

let requests: PlaybackRequests | null = null;

export function clearPlayback() {
  S.gen?.reads?.abort();
  stopSimulatingBuilt();
  S.controller?.abort();
  dropRequests();
}

function dropRequests() {
  requests?.controller.abort();
  requests = null;
}

function playbackRequests(jobId: string, rev: number) {
  if (!requests || requests.rev !== rev || requests.controller.signal.aborted) {
    dropRequests();
    requests = new PlaybackRequests(api.simUrl.bind(null, jobId), rev, viewport.canRenderVolume,
      (id: string) => viewport.setups.get(id)?.volume?.key);
  }
  return requests;
}

export function prefetchPlayback({rev, setup}: {rev:number, setup:string}) {
  if (!S.jobId || !Number.isSafeInteger(rev) || typeof setup !== 'string') return;
  if (rev < Math.max(S.job?.rev ?? 0, S.gen?.rev ?? 0, S.ready, requests?.rev ?? 0)) return;
  playbackRequests(S.jobId, rev).request(setup);
}

export async function loadPlan(job: Job) {
  if (S.gen?.rev > job.rev || (requests?.rev ?? 0) > job.rev) return;
  const key = `${job.jobId}:${job.rev}`;
  if (key === S.planKey) return;
  S.planKey = key;
  S.published = Math.max(S.published ?? -1, job.rev);
  S.gen?.reads?.abort();
  stopSimulatingBuilt();
  S.controller?.abort();
  const playback = playbackRequests(job.jobId, job.rev);
  const controller = S.controller = playback.controller;
  const {signal} = controller;
  const setups = job.setups.map((s) => s.id);
  const prints = new Map<string, string>(), paths = new Map<string, any>();
  await Promise.all(setups.map(async (id) => {
    try {
      const ops = await api.toolpaths(job.jobId, id, job.rev, signal);
      for (const op of ops) { prints.set(op.id, cutPrint(S.doc?.ops.get(op.id), op)); paths.set(op.id, op); }
      if (!signal.aborted) viewport.setPaths(id, ops);
    } catch (error: any) {
      if (signal.aborted) return;
      // Never leave the old setup's paths looking like this plan's.
      viewport.setPaths(id, []);
      if (error.status !== 409) console.warn('toolpaths', id, error);
    }
  }));
  if (signal.aborted) return;
  // This plan is now what is known: the last simulations play on as far as
  // it left them the same.
  const order = cutOrder(job);
  for (const id of order) if (!prints.has(id)) prints.set(id, cutPrint(S.doc?.ops.get(id), null));
  const cut = S.cut = {order, prints};
  // Every toolpath of the plan is made and drawn: what is left is to simulate them.
  if (S.gen?.rev === job.rev) {
    S.gen.prints = prints;
    S.gen.paths = paths;
    S.gen.placed = new Set(paths.keys());
  }
  rebuildTimeline();
  const volumes = new Map();
  await playback.load(setups,
    async (id: string, timeline: any, metadata: any, decoded: any) => {
      if (signal.aborted) return;
      // The setup's stock goes in before its clock, so the two always agree.
      if (decoded) {
        await viewport.setVolume(id, metadata, decoded, signal);
        if (signal.aborted) return;
      }
      if (decoded || (metadata?.key && metadata.key === viewport.setups.get(id)?.volume?.key)) {
        volumes.set(id, viewport.setups.get(id).volume);
      }
      S.volumes = volumes;
      S.sims.set(id, {timeline, rev:job.rev, cut});
      viewport.setTimeline(id, timeline, job.toolLibrary);
      rebuildTimeline();
    });
  if (signal.aborted) return;
  const gen = S.gen?.rev <= job.rev ? S.gen : null;
  S.gen = gen ? null : S.gen;
  // A setup with nothing to simulate in this plan has no simulation left:
  // not one of the toolpaths made so far, nor one of an earlier plan.
  for (const id of setups) {
    const sim = S.sims.get(id);
    if (sim?.rev === job.rev && !sim.partial) continue;
    S.sims.delete(id);
    S.volumes.delete(id);
    viewport.setTimeline(id, null);
  }
  rebuildTimeline();
  S.planDone = key;
  restartAtChange(cut, gen?.playing);
  void syncChecks();
}

// The simulation plays before its plan is checked. Once the check of this
// revision is done, what it found is added to the simulations playing: the
// same motion and stock, now with the check's findings on the clock.
let checking: AbortSignal | undefined;
export async function syncChecks() {
  const job = S.job, v = job?.verification;
  if (!(v?.current && v.pct >= 100) || S.planKey !== `${job!.jobId}:${job!.rev}`) return;
  const signal = S.controller?.signal;
  const waiting = awaitingChecks(S.sims, job!.rev);
  if (!signal || signal.aborted || signal === checking || !waiting.length) return;
  checking = signal;
  try {
    for (const id of waiting) {
      const sim = S.sims.get(id);
      if (!sim) continue;
      sim.asked = true;
      const result = await loadSimulationManifest(api.simUrl(job!.jobId, job!.rev, id), {rev:job!.rev, setup:id, timeline:true}, signal);
      if (signal.aborted) return;
      if (result.empty || !result.timeline.verified || S.sims.get(id) !== sim) continue;
      if (sim.timeline.stockState !== result.timeline.stockState) continue;
      sim.timeline.decodedStockProgram = result.timeline.decodedStockProgram;
      sim.timeline.problems = result.timeline.problems;
      sim.timeline.verified = true;
      rebuildTimeline();
    }
  } catch (error: any) {
    if (!signal.aborted && error.status !== 409) console.warn('simulation checks', error);
  } finally {
    if (signal === checking) checking = undefined;
  }
  void syncChecks();
}

// The sim starts again at the first toolpath the new plan changed, or that
// starts from stock it changed, so what plays is the new cut, and plays on
// if a replan stopped it. Playing one toolpath, it starts that toolpath
// again when it or the stock before it changed, and otherwise stays.
function restartAtChange(cut: any, playing: boolean | undefined) {
  const order = S.timeline.spans.map((s: any) => s.op);
  const changed = firstChange(order, S.shownCut, cut);
  S.shownCut = cut;
  const first = changed && S.timeline.span(changed), scope = scoped();
  const span = scope ? (first && first.t0 <= scope.t0 ? scope : null) : first;
  if (!span) {
    if (playing && S.timeline.total) { S.playing = true; seek(S.t, S.t > S.timeline.limit, false); }
    return;
  }
  // A row opened during planning keeps its place, including when an
  // earlier toolpath changed as a consequence of the edit.
  if (!playing && S.selected !== span.op && S.doc?.ops.has(S.selected)) return;
  S.anchor = {op:span.op, t:span.t0, f:0};
  if (playing) S.playing = true;
  seek(span.t0, false, false);
}

export function rebuildTimeline() {
  const doc = S.doc;
  if (!doc) return;
  // Each setup plays its newest simulation. One of an earlier plan plays
  // only the toolpaths that plan shares with what is known of this one.
  const newest = S.gen?.rev ?? S.job!.rev;
  const sims = new Map();
  for (const [id, sim] of S.sims) {
    if (sim.rev === newest && !sim.partial) sims.set(id, sim);
    else if (sim.rev <= newest && sim.cut) sims.set(id, {...sim, same:unchangedPrefix(sim.cut, latestCut())});
  }
  const preview = S.gen ? genPreview() : null;
  const timeline = Timeline.fromDocument(doc, sims, {preview, only:S.focus});
  if (S.volumes.size && !S.gen) timeline.measure(S.volumes);
  S.timeline = timeline;
  // A toolpath played alone stays so while it is in the job, switched on
  // and in the setup worked in; made again, it waits until it plays.
  const kept = S.scope && doc.ops.get(S.scope);
  if (S.scope && !(kept && kept.enabled !== false && (!S.focus || doc.opSetup.get(S.scope) === S.focus))) S.scope = S.scopeView = null;
  for (const setup of timeline.setups) {
    const layer = viewport.setups.get(setup.id)?.paths;
    layer?.setTimes(new Map(timeline.spans.filter((s: any) => s.setup === setup.id).map((s: any) => [s.op, {t0:s.local0, t1:s.local1}])));
  }
  renderErrors();
  redraw();
  if (S.firstPlan && !S.selected && !S.panel && !S.sel && timeline.total > 0 && sims.size) {
    // Open mid-job, so the first view shows stock, part and a toolpath at once.
    S.firstPlan = false;
    const span = timeline.spans[Math.min(timeline.spans.length - 1, Math.floor(timeline.spans.length * .35))];
    S.selected ??= span.op;
    seek(span.t0 + (span.t1 - span.t0) * .45);
    if (S.stage === 'setup' && S.routeSetup) { const own = timeline.spans.find((x: any) => x.setup === S.routeSetup); if (own) seek(own.t0); }
    return;
  }
  // A toolpath just added plays from its start once it has time on the clock.
  const fresh = S.fresh && S.selected === S.fresh && timeline.span(S.fresh);
  if (fresh && !fresh.pending && (sims.size || S.gen)) {
    S.fresh = null;
    seek(fresh.t0 + (fresh.t1 - fresh.t0) * .5, false, false);
    return;
  }
  // Paused on a danger, the playhead stays on it and what was shown there
  // stays shown, however the clock was laid out again.
  collisionStops();
  if (S.pausedAt) {
    seek(S.pausedAt.t, true, false);
    return;
  }
  // The playhead stays on the same toolpath, the same way through, however
  // the clock was laid out again; without time for that toolpath, it goes
  // back to where it was left, not where a half-built clock pushed it.
  const a = S.anchor && timeline.span(S.anchor.op);
  seek(a ? a.t0 + (a.t1 - a.t0) * S.anchor.f : Math.min(S.anchor?.t ?? S.t, timeline.total), true, false);
}

// Only offer stock from a completed replay of this revision. A provisional
// path can have a place on the clock before it has any stock to show.
export function stockAfterSpan(id: string) {
  if (S.gen || !S.job || !hasPlan(S.job)) return null;
  const span = S.timeline.span(id);
  if (!span || span.pending || span.t1 > S.timeline.limit) return null;
  const sim = S.sims.get(span.setup);
  const volume = S.volumes.get(span.setup);
  return sim?.rev === S.job.rev && !sim.partial && volume && volume === viewport.setups.get(span.setup)?.volume
    ? span : null;
}

// ---------- the clock ----------

// Moves the playhead, never past toolpaths still being made. An open
// toolpath follows the playhead, except when the clock is only laid out
// again (`follow` false), so a replan never swaps what is open. `keep` is for a
// playhead that only follows a new clock: it may wait on a toolpath still
// being made, so the view stays where it was, and the remembered place stays.
export function seek(t: number, keep = false, follow = true) {
  const tl = S.timeline, scope = scoped();
  // Playing one toolpath, the playhead stays on it, and at its end shows it
  // done, though the next starts at the same instant.
  S.t = scope ? Math.max(scope.t0, Math.min(scope.t1, t)) : Math.max(0, Math.min(keep ? tl.total : tl.limit, t));
  if (S.pausedAt?.t !== S.t) S.pausedAt = null;
  const at = tl.at(S.t, scope ? scope.op : keep && S.anchor?.f === 1 ? S.anchor.op : null);
  const previous = S.current;
  if (at) {
    S.current = at.span.op;
    // A rebuild can place the clock before an unmade toolpath in another
    // setup. Only user playback and scrubbing should follow it there.
    // A toolpath played alone shows in its own setup.
    const pinned = scope ? null : S.panel?.kind === 'setup' ? S.panel.id
      : !follow && !S.playing ? S.adding ?? S.doc?.opSetup.get(S.selected) : null;
    if (pinned && pinned !== at.setup && S.job?.setups.some((x) => x.id === pinned)) {
      if (viewport.active !== pinned) viewport.activate(pinned, true);
    } else viewport.setPlayhead(at.setup, at.local, at.span.op);
    if (viewport.active !== S.outlined) { S.outlined = viewport.active; syncSnaps(); }
    if (!keep) S.anchor = {op:at.span.op, t:S.t, f:Math.max(0, Math.min(1, (S.t - at.span.t0) / Math.max(1e-9, at.span.t1 - at.span.t0)))};
  }
  // The open toolpath stays in sight while it is made again, though the
  // playhead waits before it: its last path until the new one is made.
  const open = S.doc?.ops.has(S.selected) ? tl.span(S.selected) : null;
  if (open?.pending && open.setup === viewport.active) viewport.showPath(open.setup, S.selected);
  syncBusy();
  const op = S.doc?.ops.get(S.current);
  const waiting = scope ? null : at?.span.pending ? at.span : tl.fence != null && S.t >= tl.limit - 1e-3 ? tl.spans.find((s: any) => s.pending) : null;
  const next = waiting && S.doc?.ops.get(waiting.op);
  // A toolpath already made waits only for its simulation.
  const making = next && S.gen && !S.gen.paths.has(next.id) ? 'Making' : 'Simulating';
  clockSig.value = {t:S.t, playing:S.playing, label:next ? `${making} ${next.n} · ${next.name}…` : op ? `${op.n} · ${op.name}` : '',
    motion:at && !waiting ? viewport.motion : null};
  const moves = follow && at && S.doc?.ops.has(S.selected) && S.selected !== S.current;
  if (moves) {
    if (S.browseOp === S.selected) S.browseOp = S.current;
    S.selected = S.current;
    syncToolPreview();
    syncPlanes();
  }
  if (moves || S.current !== previous) redraw();
}

// ---------- one toolpath ----------

// A span that plays as it is: made, simulated, and short of any fence.
// Its time and moves are its setup's simulation's, never a guess from its
// path or the snapshot.
function playable(span: any) {
  return Boolean(span && !span.pending && (S.timeline.fence == null || span.t1 <= S.timeline.fence) && simFor(span));
}

// The simulation the clock plays for a span: its setup's on the clock as
// laid out (never one the clock set aside), when that has the toolpath.
// Which toolpaths a simulation has is worked out once per simulation.
const simOps = new WeakMap<object, Set<string>>();
export function simFor(span: any) {
  const sim = span && S.timeline.setups.find((s: any) => s.id === span.setup)?.timeline;
  if (!sim?.ops) return null;
  if (!simOps.has(sim)) simOps.set(sim, new Set(sim.ops.map((o: any) => o.id)));
  return simOps.get(sim)!.has(span.op) ? sim : null;
}

// Something shown that is not the toolpath played alone (another setup, a
// finding of another toolpath) plays the whole job again. `setup`: one
// shown that may be the toolpath's own, which keeps it.
export function leaveScope(setup?: string | null) {
  if (!S.scope || (setup != null && S.doc?.opSetup.get(S.scope) === setup)) return;
  S.scope = S.scopeView = null;
  redraw();
}

// Opening a toolpath while one plays alone plays it alone when it can, or
// waits for it while it is being made; otherwise the whole job plays.
export function followScope(id: string) {
  if (S.scope === id) return;
  const span = S.timeline.span(id);
  if (playable(span) || span?.pending) { S.scope = id; S.scopeView = null; }
  else leaveScope();
}

// The toolpath played alone, while it can play; null when the whole job
// (or the setup worked in) plays.
export function scoped() {
  const span = S.scope ? S.timeline.span(S.scope) : null;
  return playable(span) ? span : null;
}

// Whether the toolpath at the playhead can be played alone.
export function scopable() {
  return playable(S.current && S.timeline.span(S.current));
}

// Plays the toolpath at the playhead alone, or the whole job again, from
// the same instant: the view, setup, selection and camera stay as they are.
export function setScope(on: boolean) {
  if (on) {
    const span = S.current && S.timeline.span(S.current);
    if (!playable(span) || S.scope === span.op) return;
    S.scope = span.op;
  } else {
    if (!S.scope) return;
    // At the toolpath's end the job shows it done, until it plays on.
    const span = scoped();
    if (span) S.anchor = {op:span.op, t:S.t, f:Math.max(0, Math.min(1, (S.t - span.t0) / Math.max(1e-9, span.t1 - span.t0)))};
    S.scope = null;
  }
  S.scopeView = null;
  seek(S.t, true, false);
  redraw();
}

// The operation strip and its shortcuts use the same timed runs. Only
// explicit Cutting moves identify the transitions, never a guessed feed.
interface Strip {runs: Run[], cuts: {entry: number, exit: number} | null}
const strips = new WeakMap<object, Map<string, Strip>>();
export function scopeStrip(span: any): Strip {
  const sim = simFor(span);
  if (!sim) return {runs:[], cuts:null};
  let byOp = strips.get(sim);
  if (!byOp) strips.set(sim, byOp = new Map());
  const key = `${span.op}@${span.local0}`;
  if (!byOp.has(key)) {
    const runs = runsOf(sim, span.op, span.local0);
    const first = runs.find(r => r.move === 'cut');
    const cuts = first ? {entry:first.t0, exit:runs.findLast(r => r.move === 'cut')!.t1} : null;
    byOp.set(key, {runs, cuts});
  }
  return byOp.get(key)!;
}

// Seek to the actual event. The window shows the surrounding motion and
// may shift at either end, but its edges never determine the tool pose.
// Without Cutting labels use the endpoints of the operation.
export function inspectScope(part: 'entry' | 'exit' | 'fit') {
  const span = scoped();
  if (!span) return;
  if (part === 'fit') {
    S.scopeView = null;
  } else {
    const d = span.t1 - span.t0, half = Math.max(MIN_VIEW, Math.min(5, d / 2)) / 2;
    const at = scopeStrip(span).cuts?.[part] ?? (part === 'entry' ? 0 : d);
    S.scopeView = d <= MIN_VIEW ? null : within([at - half, at + half], d);
    scrubTo(span.t0 + at);
  }
  redraw();
}

// The dangers playback stops at: the toolpath's own, when one plays alone.
let own: {list: any[], op: string, stops: any[]} | null = null;
function playStops() {
  const list = collisionStops(), op = scoped()?.op;
  if (!op) return list;
  if (own?.list !== list || own.op !== op) own = {list, op, stops:list.filter((s) => s.op === op)};
  return own.stops;
}

// Playback speed, a multiple of real machine time: at 1× every move takes as
// long as it will on the machine, from its feed or rapid, and every dwell as
// long as it waits. Tool changes are skipped. Remembered per browser.
export const SPEEDS = [.1, .25, .5, 1, 2, 5, 10, 20, 50, 100];
const SPEED_KEY = 'chipwise.workbench.rate';
S.speed = SPEEDS.includes(Number(stored(SPEED_KEY))) ? Number(stored(SPEED_KEY)) : 1;
export function setSpeed(value: number) {
  S.speed = SPEEDS.includes(value) ? value : 1;
  store(SPEED_KEY, String(S.speed));
  redraw();
}
export function stepSpeed(dir: number) {
  const k = SPEEDS.indexOf(S.speed);
  setSpeed(SPEEDS[Math.max(0, Math.min(SPEEDS.length - 1, k + dir))]);
}

// An edit stops playback where it is: the new plan does not start it
// again, and the playhead stays put.
export function pauseForEdit() {
  if (S.gen) S.gen.playing = false;
  if (!S.playing) return;
  S.playing = false;
  clockSig.value = {...clockSig.value, playing:false};
}

export function togglePlay() {
  const tl = S.timeline, scope = scoped();
  if (!tl.total || (S.scope && !scope)) return;
  if (viewport.setModelOnly?.(false)) redraw();
  S.firstPlan = false;
  // Play at the end starts over: the toolpath's own start when it plays
  // alone, with the stock left before it.
  const [start, end] = scope ? [scope.t0, scope.t1] : [0, tl.total];
  if (!S.playing && S.t >= end - 1e-6 && !stopBetween(playStops(), S.t, end, S.pausedAt)) seek(start);
  S.playing = !S.playing;
  viewport.reveal();
  viewport.undive();
  seek(S.t, S.t > tl.limit);
}

// A drag or click on the timeline.
export function scrubTo(t: number) {
  if (viewport.setModelOnly?.(false)) redraw();
  S.playing = false;
  S.firstPlan = false;
  viewport.reveal();
  viewport.undive();
  seek(t);
}

export function onTick(dt: number) {
  if (!S.playing) return;
  // The machine waits while the part turns over to the next setup.
  if (viewport.transition) return;
  const at = S.timeline.at(S.t), scope = scoped();
  if (!at || (S.scope && !scope)) { S.playing = false; seek(S.t); return; }
  // Waiting on a toolpath still being made: hold until it is.
  if (!scope && S.t > S.timeline.limit) return;
  // Moves and dwells play in machine time; tool changes are skipped.
  const {t, playing, stop} = S.timeline.step(S.t, dt, S.speed, playStops(), S.pausedAt, scope?.t1);
  S.playing = playing;
  if (stop) { showCollision(stop); return; }
  seek(t);
}

// The job's dangers on the current clock, worked out once per clock: the
// toolpaths' own collisions, then the gouges, holder hits and rapids into
// stock the posted-program replay found.
export function collisionStops(): any[] {
  if (!S.doc) return [];
  if (S.stops?.timeline !== S.timeline || S.stops.doc !== S.doc) {
    const own = collisions(S.doc, S.timeline).map((c: any) => ({...c, key:`${c.op}:${c.index}`, rev:S.job?.planRevision}));
    const list = [...own, ...S.timeline.dangers()].sort((a, b) => (a.t ?? Infinity) - (b.t ?? Infinity));
    S.stops = {timeline:S.timeline, doc:S.doc, list};
    // A rest goes with every new list: on to the stops it showed still
    // there, or gone with them, so a finding that comes back is new.
    S.pausedAt = S.pausedAt?.t === S.t ? restOn(list, S.pausedAt) : null;
  }
  return S.stops.list;
}

// Red marks at every danger in the view, the one being looked at larger.
// The timeline draws its own from collisionStops().
export function renderErrors() {
  if (!S.doc) return;
  const marks = new Map<string, any[]>((S.job?.setups ?? []).map((s) => [s.id, []]));
  for (const c of collisionStops()) {
    if (c.at?.xyz) marks.get(c.setup)?.push({xyz:c.at.xyz, hot:S.hotError === c.key});
  }
  for (const [id, list] of marks) viewport.setErrors(id, list);
}

// Puts the playhead on a danger, opens its toolpath and lights its mark.
export function showCollision(stop: any) {
  if (stop.op !== S.scope) leaveScope();
  S.hotError = stop.key;
  S.selected = stop.op;
  S.browseOp = null;
  if (stop.setup && stop.setup !== viewport.active) viewport.activate(stop.setup, true);
  if (stop.t != null) {
    seek(stop.t, false, false);
    S.pausedAt = restAt(S.pausedAt, stop);
  }
  syncToolPreview();
  syncPlanes();
  renderErrors();
  redraw();
}

// A mark on the timeline was clicked.
export function showMark(key: string) {
  const stop = collisionStops().find((c) => c.key === key);
  if (stop) { S.playing = false; S.firstPlan = false; showCollision(stop); }
}

// Whether the open toolpath shows an earlier plan's result: it is being made
// again, or is made and waits for its simulation.
export function updating(id: string | null) {
  if (!id || !S.doc?.ops.has(id)) return false;
  return Boolean(S.gen && !S.gen.paths.has(id)) || Boolean(S.timeline.span(id)?.pending);
}
