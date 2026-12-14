// One toolpath on the timeline: its moves in real seconds from its start,
// the window of it in view, and the ruler under it. Times are seconds from
// the toolpath's start; the job clock places that start.

// A stretch of touching moves of one type.
export interface Run {t0: number, t1: number, move: string | null}

// The toolpath's moves from its setup's simulation, touching moves of one
// type made one run. `local0` is where the toolpath starts on that clock.
export function runsOf(sim: any, op: string, local0: number): Run[] {
  const k = sim?.ops?.findIndex((o: any) => o.id === op) ?? -1;
  const out: Run[] = [];
  if (k < 0) return out;
  for (let i = 0; i < sim.count; i++) {
    if (sim.op[i] !== k || !(sim.t1[i] > sim.t0[i])) continue;
    const move = sim.moves?.[sim.move?.[i]] ?? null, t0 = sim.t0[i] - local0, t1 = sim.t1[i] - local0;
    const last = out.at(-1);
    if (last && last.move === move && Math.abs(t0 - last.t1) <= 1e-9) last.t1 = t1;
    else out.push({t0, t1, move});
  }
  return out;
}

// The first run ending after t.
function after(runs: Run[], t: number) {
  let lo = 0, hi = runs.length;
  while (lo < hi) { const mid = (lo + hi) >>> 1; if (runs[mid].t1 <= t) lo = mid + 1; else hi = mid; }
  return lo;
}

// The run at time t, or -1 between runs.
export function runAt(runs: Run[], t: number) {
  const k = after(runs, t);
  return k < runs.length && runs[k].t0 <= t ? k : -1;
}

// What the strip draws over [a, b] at `width` pixels: each pixel takes the
// move type that fills most of it, and pixels of one type join. Work grows
// with the runs in view and the width, never more, however dense the moves.
export function bars(runs: Run[], a: number, b: number, width: number) {
  const out: {x0: number, x1: number, move: string | null}[] = [];
  const w = Math.max(0, Math.floor(width));
  if (!(b > a) || !w || !runs.length) return out;
  const px = w / (b - a), types: (string | null)[] = [], cover: Float64Array[] = [];
  for (let i = after(runs, a); i < runs.length && runs[i].t0 < b; i++) {
    const r = runs[i];
    let k = types.indexOf(r.move);
    if (k < 0) { k = types.push(r.move) - 1; cover.push(new Float64Array(w)); }
    const x0 = (Math.max(a, r.t0) - a) * px, x1 = (Math.min(b, r.t1) - a) * px;
    for (let p = Math.floor(x0); p < Math.min(w, Math.ceil(x1)); p++) cover[k][p] += Math.min(x1, p + 1) - Math.max(x0, p);
  }
  for (let p = 0; p < w; p++) {
    let best = -1, most = 0;
    cover.forEach((c, k) => { if (c[p] > most) { most = c[p]; best = k; } });
    if (best < 0) continue;
    const last = out.at(-1);
    if (last && last.x1 === p && last.move === types[best]) last.x1 = p + 1;
    else out.push({x0:p, x1:p + 1, move:types[best]});
  }
  return out;
}

// Time as the ruler writes it, with as many decimals as `step` needs:
// seconds ("2.5s") within the first minute of a toolpath shorter than one,
// else m:ss, and h:mm:ss past an hour.
export function stamp(seconds: number, step = 1, minutes = seconds >= 60) {
  const places = step < 1 ? Math.min(3, Math.ceil(-Math.log10(step) - 1e-9)) : 0;
  const scale = 10 ** places, whole = Math.round(Math.max(0, seconds) * scale);
  const s = Math.floor(whole / scale), frac = places ? '.' + String(whole % scale).padStart(places, '0') : '';
  if (!minutes) return `${s}${frac}s`;
  const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60), sec = String(s % 60).padStart(2, '0');
  return (h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`) + frac;
}

// The clock of a toolpath played alone: time into it over its length, to
// a hundredth of a second under a minute, a tenth over. Zoomed in,
// show milliseconds so fine steps can be read at the playhead.
export function opClock(t: number, d: number, zoomed = false) {
  const minutes = d >= 60, step = zoomed || d <= MIN_VIEW ? .001 : minutes ? .1 : .01;
  const at = stamp(Math.min(t, d), step, minutes), of = stamp(d, step, minutes);
  return minutes ? `${at} / ${of}` : `${at.slice(0, -1)} / ${of.slice(0, -1)} s`;
}

const STEPS = [.001, .002, .005, .01, .02, .05, .1, .2, .5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 18000, 36000];

// Ruler ticks over [a, b] at `width` pixels: the finest step whose labels
// clear each other, at its multiples.
export function ruler(a: number, b: number, width: number, charPx = 6.5) {
  if (!(b > a) || !(width > 0)) return {step:0, ticks:[] as {x: number, t: number, text: string}[]};
  const px = width / (b - a), minutes = b >= 60;
  const step = STEPS.find((s) => s * px >= stamp(b, s, minutes).length * charPx + 14) ?? STEPS.at(-1)!;
  const ticks: {x: number, t: number, text: string}[] = [];
  for (let n = Math.ceil(a / step - 1e-9); n * step <= b + 1e-9; n++) {
    const t = n * step;
    // Seconds drop trailing zeros: 0s, 0.5s, 1s.
    const text = stamp(t, step, minutes);
    ticks.push({x:(t - a) * px, t, text:!minutes && text.includes('.') ? text.replace(/0+s$/, 's').replace('.s', 's') : text});
  }
  return {step, ticks};
}

// The window in view: [a, b] within [0, d], null for the whole toolpath.
export type View = [number, number] | null;
export const MIN_VIEW = .01;

export function within(view: View, d: number): [number, number] {
  if (!view || !(d > 0)) return [0, Math.max(0, d)];
  const w = Math.min(d, Math.max(Math.min(d, MIN_VIEW), view[1] - view[0]));
  const a = Math.max(0, Math.min(d - w, view[0]));
  return [a, a + w];
}

// Zoom by `factor` (under 1 is in) keeping time `focus` where it is.
export function zoomed(view: View, d: number, factor: number, focus: number): View {
  const [a, b] = within(view, d);
  const w = Math.max(Math.min(d, MIN_VIEW), Math.min(d, (b - a) * factor));
  if (w >= d - 1e-12) return null;
  const f = b > a ? Math.max(0, Math.min(1, (focus - a) / (b - a))) : .5;
  return within([focus - f * w, focus - f * w + w], d);
}

// The same width of window around `center`.
export function panned(view: View, d: number, center: number): View {
  if (!view) return null;
  const [a, b] = within(view, d), w = b - a;
  return within([center - w / 2, center + w / 2], d);
}

// The window that keeps a playing playhead in sight: unchanged while t is
// in it, else turned over so t is near its left edge.
export function following(view: View, d: number, t: number): View {
  if (!view) return null;
  const [a, b] = within(view, d), w = b - a;
  if (t >= a && t <= b) return view;
  return within([t - w * .1, t - w * .1 + w], d);
}
