// Timeline: one job clock across setups. Each setup's simulation has its own
// clock; the job clock lays them end to end, so the scrubber never needs a
// per-setup special case. While a plan is being made, the toolpaths finished
// so far are timed from their paths and the rest wait behind a fence. A
// simulation of an earlier plan keeps playing the toolpaths it still shows
// truly (`same`); the fence stands at the first one it does not.
import { loadSimulationManifest, loadSimulationVolume } from '../sim.js';
import { stopBetween } from './status.js';

// Replay findings that are dangers to the machine or the part.
const DANGERS = new Set(['gouge', 'collision', 'rapid_into_stock']);

// The machine's tool change before a toolpath, in seconds: the clock waits
// that long before the toolpath starts, so its times are machine times and
// the job's total is the server's cycle time. Playback skips it.
const changeBefore = (op) => Number(op?.timeBreakdown?.toolChange) || 0;
const source = (timing) => timing ? {timing} : {};

export class Timeline {
  constructor() {
    this.spans = [];    // [{setup, op, t0, t1, local0, local1, removed}]
    this.setups = [];   // [{id, t0, t1, total, timeline, volume}]
    this.changes = [];  // [{t0, t1}] tool changes on the job clock, in order
    this.total = 0;
    this.measured = false;
    this.fence = null;  // job time where toolpaths still being made start
  }

  // The tool change before a span that starts at t1.
  addChange(seconds, t1) {
    if (seconds > 0) this.changes.push({t0:t1 - seconds, t1});
  }

  // Lay out the clock from the snapshot, then refine from simulations as they
  // arrive. `preview` times the setups still being planned: {seconds(op), pending:Set, guess(op)}.
  // `only` keeps one setup. A simulation with `same` (a Set of toolpath ids)
  // is of an earlier plan, and only those toolpaths of it play.
  static fromDocument(doc, sims = new Map(), {preview = null, only = null} = {}) {
    const clock = new Timeline();
    let offset = 0;
    for (const setup of doc.setups) {
      if (only && setup.id !== only) continue;
      const sim = sims.get(setup.id)?.timeline;
      const same = sims.get(setup.id)?.same;
      const start = offset;
      if (preview && !sim) {
        let local = 0;
        for (const op of setup.ops) {
          if (op.enabled === false) continue;
          const pending = preview.pending.has(op.id);
          const d = pending ? preview.guess(op) : preview.seconds(op.id);
          if (!(d > 0)) continue;
          if (pending && clock.fence == null) clock.fence = offset+local;
          clock.spans.push({setup:setup.id, op:op.id, t0:offset+local, t1:offset+local+d, local0:local, local1:local+d, pending,
            ...source(!pending && preview.timing?.(op.id))});
          local += d;
        }
        offset += local;
      } else if (sim) {
        let wait = 0;
        for (const span of sim.ops) {
          if (!(span.t1 > span.t0)) continue;
          const change = changeBefore(doc.ops.get(span.id));
          wait += change;
          clock.addChange(change, offset+wait+span.t0);
          const pending = Boolean(same) && !same.has(span.id);
          if (pending && clock.fence == null) clock.fence = offset+wait+span.t0;
          clock.spans.push({setup:setup.id, op:span.id, t0:offset+wait+span.t0, t1:offset+wait+span.t1, local0:span.t0, local1:span.t1,
            ...source(sim.timing), ...(pending ? {pending} : {})});
        }
        // A simulation of the toolpaths made so far, or of an earlier plan:
        // the rest follow it, timed from their paths, behind the fence while
        // still being made or simulated.
        let local = sim.total;
        if ((preview && sim.partial) || same) {
          const simulated = new Set(sim.ops.map((span) => span.id));
          for (const op of setup.ops) {
            if (op.enabled === false || simulated.has(op.id)) continue;
            const pending = Boolean(same) || preview.pending.has(op.id);
            const d = !preview ? op.playbackTime ?? 0 : preview.pending.has(op.id) ? preview.guess(op) : preview.seconds(op.id);
            if (!(d > 0)) continue;
            if (pending && clock.fence == null) clock.fence = offset+wait+local;
            clock.spans.push({setup:setup.id, op:op.id, t0:offset+wait+local, t1:offset+wait+local+d, local0:local, local1:local+d, pending,
              ...source(!pending && preview?.timing?.(op.id))});
            local += d;
          }
        }
        offset += local + wait;
      } else {
        let local = 0, wait = 0;
        for (const op of setup.ops) {
          const d = op.enabled === false ? 0 : op.playbackTime ?? 0;
          if (!(d > 0)) continue;
          const change = changeBefore(op);
          wait += change;
          clock.addChange(change, offset+wait+local);
          clock.spans.push({setup:setup.id, op:op.id, t0:offset+wait+local, t1:offset+wait+local+d, local0:local, local1:local+d,
            ...source(op.timing ?? setup.record?.timing)});
          local += d;
        }
        offset += local + wait;
      }
      clock.setups.push({id:setup.id, t0:start, t1:offset, timeline:sim, rev:sims.get(setup.id)?.rev});
    }
    clock.total = offset;
    return clock;
  }

  // The latest time that can be shown: just short of the fence.
  get limit() {
    return this.fence == null ? this.total : Math.max(0, this.fence - 1e-6);
  }

  // Stock removed per span, from each setup's volume, in mm³.
  measure(volumes) {
    let all = true;
    for (const setup of this.setups) {
      const volume = volumes.get(setup.id);
      const spans = this.spans.filter((s) => s.setup === setup.id);
      if (!volume) { all = false; continue; }
      const removed = volume.removedBetween(spans.map((s) => [s.local0, s.local1]));
      spans.forEach((s, k) => { s.removed = removed[k]; });
      setup.remaining = volume.remaining();
    }
    this.measured = all && this.setups.length > 0;
    const last = this.setups.at(-1);
    this.left = this.measured ? last.remaining ?? 0 : 0;
    this.toRemove = this.spans.reduce((a, s) => a + (s.removed ?? 0), 0);
  }

  index(t) {
    const spans = this.spans;
    if (!spans.length) return -1;
    let lo = 0, hi = spans.length-1;
    while (lo < hi) { const mid = (lo+hi+1)>>1; if (spans[mid].t0 <= t) lo = mid; else hi = mid-1; }
    return lo;
  }

  // A paused view of the stock after an operation belongs to that side
  // of the boundary even if the next operation or setup starts at t.
  at(t, ending = null) {
    if (ending != null) {
      const index = this.spans.findIndex(s => s.op === ending && s.t1 === t);
      if (index >= 0) {
        const span = this.spans[index];
        return {span, index, setup:span.setup, local:span.local1};
      }
    }
    const k = this.index(t);
    if (k < 0) return null;
    const span = this.spans[k];
    const setup = this.setups.find((s) => s.id === span.setup);
    // The setup's own clock leaves out the tool changes before this span,
    // and stands still through the change before the next one. Measured
    // from the span's own start, so its exact start is exactly local0.
    let local = Math.max(0, span.local0 + (Math.min(t, setup.t1) - span.t0));
    const next = this.spans[k+1];
    if (next?.setup === span.setup) local = Math.min(local, next.local0);
    return {span, index:k, setup:span.setup, local};
  }

  span(op) { return this.spans.find((s) => s.op === op); }

  // The job time `wall` seconds of playback after t at `speed`. Moves and
  // dwells play in machine time; a tool change, where nothing moves, takes
  // none: the playhead goes from its start straight to its end.
  play(t, wall, speed) {
    const changes = this.changes;
    let k = 0, hi = changes.length;
    while (k < hi) { const mid = (k+hi)>>1; if (changes[mid].t1 <= t) k = mid+1; else hi = mid; }
    for (; k < changes.length; k++) {
      const c = changes[k];
      if (t < c.t0) {
        if (t + wall*speed < c.t0) break;
        wall = Math.max(0, wall - (c.t0 - t)/speed);
      }
      t = c.t1;
    }
    return t + wall*speed;
  }

  // One frame of playback from t: where the playhead goes, whether it plays
  // on, and the danger it stops at instead, on the move that makes it.
  // With an `end` (one toolpath's), playback stops exactly there.
  step(t, wall, speed, stops = [], pausedAt = null, end = null) {
    let next = this.play(t, wall, speed), playing = true;
    if (end != null && next >= end) { next = end; playing = false; }
    // At the fence playback waits for the next toolpath, then carries on.
    else if (this.fence != null) next = Math.min(next, this.limit);
    else if (next >= this.total) { next = this.total; playing = false; }
    const stop = stopBetween(stops, t, next, pausedAt);
    return stop ? {t, playing:false, stop} : {t:next, playing, stop:null};
  }

  // The dangerous findings of each setup's posted-program replay on the job
  // clock: gouges into the part, holder and shank hits, rapids into stock.
  // Warnings (an apparent gouge within the mesh deflection) and accepted
  // findings stay off; stock left is not a danger. Each keeps its own time
  // on the replay (`local`) and the replay's revision.
  dangers() {
    const out = [];
    for (const setup of this.setups) {
      const spans = this.spans.filter((s) => s.setup === setup.id && !s.pending);
      (setup.timeline?.problems ?? []).forEach((problem, index) => {
        if (!DANGERS.has(problem.kind) || problem.severity !== 'error' || problem.accepted || !(problem.t >= 0)) return;
        // A finding during a tool change sits at the start of the next
        // toolpath; one just past a toolpath's end, at its end.
        const span = spans.find((s) => problem.t <= s.local1 + 1e-9);
        if (!span) return;
        out.push({key:`sim:${setup.id}:${index}`, rev:setup.rev, setup:setup.id, op:problem.op ?? span.op, kind:problem.kind, problem:problem.id,
          t:Math.min(span.t1, span.t0 + Math.max(0, problem.t - span.local0)), local:problem.t,
          at:problem.xyz ? {xyz:problem.xyz} : null, text:problem.text ?? ''});
      });
    }
    return out.sort((a, b) => a.t - b.t);
  }

  // Fraction of the job's removal still ahead of time t.
  stillToGo(t) {
    if (!this.measured || !this.toRemove) return null;
    let after = 0;
    for (const s of this.spans) {
      if (s.t1 <= t) continue;
      const f = s.t0 >= t ? 1 : (s.t1-t)/(s.t1-s.t0);
      after += (s.removed ?? 0)*f;
    }
    return after/this.toRemove;
  }
}

// One revision's fetches. An announcement can beat both the job snapshot
// and a slow first setup. Start its download immediately, but only install
// it when loadPlan has the paths and the clock for that same revision.
export class PlaybackRequests {
  constructor(urlFor, rev, withVolume, installed = () => null, manifest = loadSimulationManifest, volume = loadSimulationVolume) {
    Object.assign(this, {urlFor, rev, withVolume, installed, manifest, volume});
    this.controller = new AbortController();
    this.pending = new Map();
    this.installs = new Map();
  }

  request(id) {
    const {signal} = this.controller;
    if (signal.aborted || (this.setups && !this.setups.has(id))) return;
    if (!this.pending.has(id) && !this.installs.has(id)) {
      this.pending.set(id, this.fetch(id, signal).catch(error => ({error})));
    }
    if (this.install && !this.installs.has(id)) {
      const download = this.pending.get(id);
      this.pending.delete(id);
      this.installs.set(id, download.then(async result => {
        if (signal.aborted || result.empty) return;
        if (result.error) throw result.error;
        // A partial preview can replace the on-screen volume between
        // prefetch and installation. Recheck before adopting its clock.
        if (result.reused && this.installed(id) !== result.volume.key) {
          result.decoded = await this.volume(result.address, result.volume, signal);
        }
        if (!signal.aborted) await this.install(id, result.timeline, result.volume, result.decoded);
      }).catch(error => {
        if (!signal.aborted) console.warn('simulation', id, error);
      }));
    }
    return this.installs.get(id);
  }

  async fetch(id, signal) {
    const url = this.urlFor(this.rev, id);
    const result = await this.manifest(url, {rev:this.rev, setup:id, timeline:true}, signal);
    if (result.volume && this.withVolume) {
      result.address = new URL(result.volume.url, url).href;
      result.reused = result.volume.key && this.installed(id) === result.volume.key;
      if (!result.reused) result.decoded = await this.volume(result.address, result.volume, signal);
    }
    return result;
  }

  async load(setups, install) {
    this.setups = new Set(setups);
    this.install = install;
    for (const id of this.pending.keys()) this.request(id);
    // SSE can be missed on reconnect. Finish in machining order while
    // still letting a newly announced setup install independently.
    for (const id of setups) await this.request(id);
    this.pending.clear();
    this.install = null;
  }
}
