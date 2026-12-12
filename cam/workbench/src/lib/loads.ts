// Samples use setup-local seconds. The job clock inserts tool changes and
// gives short operations extra screen space. Always project per span.
export interface LoadSample {
  start_s: number;
  end_s: number;
  spindle_pct: number | null;
  force_n: number | null;
  partial?: boolean;
  thrust_n?: number | null;
  reason?: string | null;
}

interface Span {
  setup: string;
  local0: number;
  local1: number;
  t0: number;
  t1: number;
  pending?: boolean;
}

interface Target {job: string; rev: number; setup: string; built?: number}
export interface Series {samples?: LoadSample[]; error?: string}
type FetchLoads = (job: string, rev: number, setup: string, built: number | undefined, signal: AbortSignal) => Promise<any>;

export function targets(job: string | null, rev: number, setups: {id: string, timeline?: any}[], sims: Map<string, any>) {
  const out: Target[] = [];
  if (!job) return out;
  for (const {id, timeline} of setups) {
    const sim = sims.get(id);
    if (!timeline || sim?.timeline !== timeline || sim.rev !== rev) continue;
    if (sim.partial && !Number.isSafeInteger(timeline.built)) continue;
    out.push({job, rev, setup:id, built:sim.partial ? timeline.built : undefined});
  }
  return out;
}

function validate({setup, rev, built}: Target, data: any): LoadSample[] {
  if (data?.setup !== setup || data.rev !== rev || (data.built ?? undefined) !== built || !Array.isArray(data.samples))
    throw new Error('Loads do not match this simulation.');
  let end = 0;
  const valid = (n: number | null) => n === null || (Number.isFinite(n) && n >= 0);
  for (const s of data.samples) {
    if (!(s?.start_s >= end && Number.isFinite(s.start_s) && s.end_s > s.start_s && Number.isFinite(s.end_s)
      && valid(s.spindle_pct) && valid(s.force_n) && valid(s.thrust_n ?? null)
      && (s.partial === undefined || typeof s.partial === 'boolean')
      && (s.reason == null || typeof s.reason === 'string'))) throw new Error('Invalid load samples.');
    end = s.end_s;
  }
  return data.samples;
}

// Retain an in-flight request as other setups arrive. Abort only superseded
// setups. A response already decoding at cancellation cannot become visible.
export class LoadRequests {
  private active = new Map<string, {target: Target, controller: AbortController, series: Series}>();

  private snapshot() {
    return new Map([...this.active].map(([setup, entry]) => [setup, entry.series]));
  }

  clear() {
    for (const request of this.active.values()) request.controller.abort();
    this.active.clear();
  }

  sync(wanted: Target[], fetchLoads: FetchLoads, changed: (series: Map<string, Series>) => void) {
    const next = new Map(wanted.map(t => [t.setup, t]));
    for (const [key, request] of this.active) {
      const t = next.get(key), prev = request.target;
      if (t && t.job === prev.job && t.rev === prev.rev && t.built === prev.built) continue;
      request.controller.abort();
      this.active.delete(key);
    }
    for (const target of wanted) {
      const {job, rev, setup, built} = target;
      if (this.active.has(setup)) continue;
      const controller = new AbortController(), series: Series = {};
      this.active.set(setup, {target, controller, series});
      const {signal} = controller;
      void fetchLoads(job, rev, setup, built, signal).then(data => {
        if (!signal.aborted) series.samples = validate(target, data);
      }).catch(error => {
        if (!signal.aborted) series.error = error.message || 'Loads unavailable';
      }).finally(() => { if (!signal.aborted) changed(this.snapshot()); });
    }
    return this.snapshot();
  }
}

// Find the first interval ending after local time, including the left-hand
// value at an operation's final frame.
function first(samples: LoadSample[], local: number, ending = false) {
  let lo = 0, hi = samples.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (samples[mid].end_s < local || (!ending && samples[mid].end_s === local)) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

export function reading(samples: LoadSample[] | undefined, span: Span, t: number) {
  if (!samples || span.pending || t < span.t0 || t > span.t1) return;
  const ending = t === span.t1;
  const local = ending ? span.local1 : span.local0 + (t - span.t0);
  const s = samples[first(samples, local, ending)];
  if (s && s.start_s <= local && s.start_s < span.local1) return s;
}

const thrustNumber = new Intl.NumberFormat('en-US', {maximumFractionDigits:1});
export function thrustText(sample?: LoadSample) {
  const thrust = sample?.thrust_n;
  if (thrust == null || thrust === 0) return null;
  return (thrust < 0.1 ? '<0.1' : thrustNumber.format(thrust)) + ' N';
}

// The two traces use independent scales. Keep peaks, including those much
// shorter than a pixel, and leave unavailable intervals blank. `units` is
// the drawn width in the units of `x` (by default, where the last span ends).
export function bins(spans: Span[], x: [number, number][], series: Map<string, Series>, width: number, units = x.at(-1)?.[1] || 1) {
  const spindle = new Float64Array(width).fill(-1), force = new Float64Array(width).fill(-1);
  const scale = width / units;
  let maxPct = 100, maxN = 0;
  spans.forEach((span, k) => {
    const samples = series.get(span.setup)?.samples;
    if (span.pending || !samples?.length) return;
    const [left, right] = x[k];
    const px = (t: number) => scale * (left + (right-left) * (t-span.local0)/(span.local1-span.local0));
    for (let i = first(samples, span.local0); i < samples.length && samples[i].start_s < span.local1; ++i) {
      const s = samples[i], p = s.spindle_pct ?? -1, f = s.force_n ?? -1;
      maxPct = Math.max(maxPct, p);
      maxN = Math.max(maxN, f);
      const a = Math.max(0, Math.floor(px(Math.max(s.start_s, span.local0))));
      const b = Math.min(width, Math.ceil(px(Math.min(s.end_s, span.local1))));
      for (let j = a; j < b; ++j) {
        spindle[j] = Math.max(spindle[j], p);
        force[j] = Math.max(force[j], f);
      }
    }
  });
  return {spindle, force, maxPct, maxN};
}

// Draw one horizontal step per pixel. Restart after each gap so unsupported
// moves stay blank and an isolated peak still has a visible width.
export function trace(values: Float64Array, max: number) {
  let path = '', previous = -1;
  values.forEach((v, i) => {
    if (v < 0) { previous = -1; return; }
    const y = 25 - Math.round(22*v/(max || 1));
    if (previous < 0) path += `M${i} ${y}`;
    else if (previous !== y) path += `V${y}`;
    path += 'h1';
    previous = y;
  });
  return path;
}
