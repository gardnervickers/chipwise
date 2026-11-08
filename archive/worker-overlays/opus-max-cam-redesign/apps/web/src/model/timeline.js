// The operation timeline over ACCEPTED posted motion (buildAcceptedToolpathGeometry output).
//
// Two bases:
//   motion  every posted motion has unit width. Always available.
//   time    nominal seconds: feed motions use their posted F word, G0 uses the declared machine
//           rapid rate. Acceleration, dwell and tool-change (ATC) time are not modelled, and the
//           unencoded tool-change travel between operations is NOT drawn or timed: the geometry
//           records those as omissions and the timeline keeps them as zero-length gaps.
// Pure functions; no DOM, no project imports.

const FEED = /(?:^|\s)F([+-]?(?:\d+(?:\.\d*)?|\.\d+))(?=\s|$)/;

export function buildTimeline({ geometry, result, rapidMmMin = result?.machine?.rapid_mm_min ?? null }) {
  const motions = geometry.motions;
  const n = motions.length;
  const pos = geometry.positions;
  const ncLines = (result?.programs ?? []).map((program) => (typeof program.nc === "string" ? program.nc.split("\n") : []));
  const length = new Float64Array(n);
  const seconds = new Float64Array(n);
  const feed = new Float64Array(n);
  let timeKnown = Number.isFinite(rapidMmMin) && rapidMmMin > 0;
  for (let i = 0; i < n; i++) {
    const m = motions[i];
    let total = 0;
    for (let s = m.segmentStart; s < m.segmentStart + m.segmentCount; s++) {
      const o = s * 6;
      total += Math.hypot(pos[o + 3] - pos[o], pos[o + 4] - pos[o + 1], pos[o + 5] - pos[o + 2]);
    }
    length[i] = total;
    let rate = NaN;
    if (m.code === "G0") rate = rapidMmMin;
    else {
      const match = FEED.exec(ncLines[m.programIndex]?.[m.ncLine - 1] ?? "");
      rate = match ? Number(match[1]) : NaN;
    }
    feed[i] = rate;
    if (rate > 0) seconds[i] = (total / rate) * 60;
    else if (total > 0) timeKnown = false;
  }
  const cumTime = new Float64Array(n + 1);
  const cumMotion = new Float64Array(n + 1);
  for (let i = 0; i < n; i++) { cumTime[i + 1] = cumTime[i] + seconds[i]; cumMotion[i + 1] = i + 1; }

  // Operation bands from explicit posted attribution only.
  const ranges = new Map();
  let attributed = n > 0;
  for (let i = 0; i < n; i++) {
    const id = motions[i].operationId;
    if (id == null) { attributed = false; continue; }
    const range = ranges.get(id);
    if (!range) ranges.set(id, { start: i, end: i + 1 });
    else if (range.end === i) range.end = i + 1;
    else attributed = false; // non-contiguous: refuse to draw a band that would misattribute motion
  }
  const planOps = (result?.plan?.setups ?? []).flatMap((setup) => setup.operations.map((op) => ({ id: op.id, setupId: setup.id, kind: op.kind })));
  const outcomes = new Map((result?.operationOutcomes ?? []).map((outcome) => [outcome.id, outcome]));
  let bands = [];
  const stubs = [];
  for (const op of planOps) {
    const range = attributed ? ranges.get(op.id) : null;
    const outcome = outcomes.get(op.id) ?? null;
    if (range) bands.push({ opId: op.id, kind: op.kind, start: range.start, end: range.end, outcome, toolId: motions[range.start]?.toolId ?? null });
    else stubs.push({ opId: op.id, kind: op.kind, outcome });
  }
  if (!attributed && n) {
    bands = [{ opId: null, kind: null, start: 0, end: n, outcome: null, toolId: motions[0]?.toolId ?? null }];
    stubs.length = 0;
  }
  bands.sort((a, b) => a.start - b.start);

  // Tool changes: motions that start a new tool (their approach travel is not encoded in NC).
  const toolChanges = [];
  for (let i = 0; i < n; i++) {
    if (i === 0 || motions[i].toolId !== motions[i - 1].toolId) toolChanges.push({ motion: i, toolId: motions[i].toolId });
  }

  return {
    n, attributed, timeKnown, rapidMmMin,
    length, seconds, feed,
    cum: { time: cumTime, motion: cumMotion },
    total: { time: cumTime[n], motion: n },
    bands, stubs, toolChanges,
    omissions: geometry.omissions ?? [],
  };
}

export const basisOf = (timeline, wanted) => (wanted === "time" && timeline.timeKnown ? "time" : "motion");

// Cursor at a basis value: { motion, fraction } with fraction in [0,1] of that motion.
export function cursorAt(timeline, basis, value) {
  const cum = timeline.cum[basis];
  const n = timeline.n;
  if (!n) return { motion: 0, fraction: 0 };
  const v = Math.min(Math.max(value, 0), cum[n]);
  if (v >= cum[n]) return { motion: n - 1, fraction: 1 };
  let lo = 0, hi = n - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (cum[mid] <= v) lo = mid; else hi = mid - 1;
  }
  const span = cum[lo + 1] - cum[lo];
  return { motion: lo, fraction: span > 0 ? (v - cum[lo]) / span : 0 };
}

export function valueAt(timeline, basis, cursor) {
  const cum = timeline.cum[basis];
  const m = Math.min(Math.max(cursor.motion, 0), Math.max(timeline.n - 1, 0));
  return cum[m] + (cum[m + 1] - cum[m]) * cursor.fraction;
}

export function bandAt(timeline, motion) {
  for (const band of timeline.bands) if (motion >= band.start && motion < band.end) return band;
  return timeline.bands.at(-1) ?? null;
}

// Tool tip position (model mm) along the posted geometry, with the segment it lies on.
//
// An anchor motion has no segment: it is the first rapid after a tool change (or program start),
// travelling from a pose the NC does not encode. Its target is proven only by the IMMEDIATELY
// following motion of the same program and tool, whose first segment starts there. While the
// anchor is in progress (fraction < 1) the tip position is unknown, so `point` is null; an
// unproven target is also null. Unknown initial/tool-change travel is never invented.
export function poseAt(timeline, geometry, cursor) {
  const motions = geometry.motions;
  const pos = geometry.positions;
  const segCount = geometry.moveCodes.length;
  if (!motions.length || !segCount) return null;
  const m = Math.min(Math.max(cursor.motion, 0), motions.length - 1);
  const motion = motions[m];
  const point = (s, end) => { const o = s * 6 + (end ? 3 : 0); return [pos[o], pos[o + 1], pos[o + 2]]; };
  const base = { motion: m, toolId: motion.toolId, operationId: motion.operationId, code: motion.code, ncLine: motion.ncLine, programIndex: motion.programIndex };
  if (motion.segmentCount === 0) {
    const next = motions[m + 1];
    const proven = Boolean(next) && next.segmentCount > 0 && next.programIndex === motion.programIndex && next.toolId === motion.toolId;
    const arrived = proven && cursor.fraction >= 1;
    return { ...base, point: arrived ? point(next.segmentStart, false) : null, segment: motion.segmentStart, partial: null, segmentDone: false,
      unknown: !arrived, anchor: true };
  }
  const total = timeline.length[m];
  let remaining = total * Math.min(Math.max(cursor.fraction, 0), 1);
  const first = motion.segmentStart, last = first + motion.segmentCount - 1;
  for (let s = first; s <= last; s++) {
    const a = point(s, false), b = point(s, true);
    const len = Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    if (remaining <= len || s === last) {
      const t = len > 0 ? Math.min(remaining / len, 1) : 1;
      const p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
      return { ...base, point: p, segment: s, partial: t > 0 && t < 1 ? { from: a, to: p, rapid: geometry.moveCodes[s] === 0 } : null, segmentDone: t >= 1 };
    }
    remaining -= len;
  }
  return null;
}

// Number of segments fully behind the playhead.
export function segmentsDone(pose) {
  if (!pose) return 0;
  return pose.segment + (pose.segmentDone ? 1 : 0);
}

// ---- track layout: piecewise-linear, every band at least minPx wide, continuous for scrubbing.

export function layoutTrack(timeline, basis, width, { minPx = 14, stubPx = 72, gap = 3 } = {}) {
  const cum = timeline.cum[basis];
  const stubs = timeline.stubs.map((stub) => ({ ...stub }));
  const stubArea = stubs.length ? stubs.length * (stubPx + gap) : 0;
  const area = Math.max(40, width - stubArea);
  const spans = timeline.bands.map((band) => Math.max(cum[band.end] - cum[band.start], 0));
  const widths = allocate(spans, area, Math.min(minPx, area / Math.max(spans.length, 1)));
  let x = 0;
  const bands = timeline.bands.map((band, i) => {
    const out = { ...band, x, w: widths[i], v0: cum[band.start], v1: cum[band.end] };
    x += widths[i];
    return out;
  });
  stubs.forEach((stub, i) => { stub.x = area + gap + i * (stubPx + gap); stub.w = stubPx; });
  const toX = (value) => {
    if (!bands.length) return 0;
    for (const band of bands) {
      if (value <= band.v1 || band === bands.at(-1)) {
        const span = band.v1 - band.v0;
        const t = span > 0 ? (Math.min(Math.max(value, band.v0), band.v1) - band.v0) / span : 0;
        return band.x + t * band.w;
      }
    }
    return area;
  };
  const toValue = (px) => {
    if (!bands.length) return 0;
    const p = Math.min(Math.max(px, 0), area);
    for (const band of bands) {
      if (p <= band.x + band.w || band === bands.at(-1)) {
        const t = band.w > 0 ? (p - band.x) / band.w : 0;
        return band.v0 + Math.min(Math.max(t, 0), 1) * (band.v1 - band.v0);
      }
    }
    return cum[timeline.n];
  };
  return { bands, stubs, area, gap, toX, toValue };
}

function allocate(spans, width, minPx) {
  const total = spans.reduce((a, b) => a + b, 0);
  const out = spans.map(() => minPx);
  if (!spans.length) return out;
  let fixed = new Set();
  for (let pass = 0; pass < spans.length; pass++) {
    const free = width - [...fixed].length * minPx;
    const flexible = spans.reduce((sum, span, i) => (fixed.has(i) ? sum : sum + span), 0);
    let changed = false;
    spans.forEach((span, i) => {
      if (fixed.has(i)) return;
      const w = flexible > 0 ? (span / flexible) * free : free / (spans.length - fixed.size);
      if (w < minPx) { fixed.add(i); changed = true; }
      out[i] = Math.max(w, minPx);
    });
    if (!changed) break;
  }
  if (!total) return spans.map(() => width / spans.length);
  return out;
}

// Ruler ticks with round steps (seconds or motions).
export function rulerTicks(basis, total, approxCount = 8) {
  if (!(total > 0)) return [];
  const steps = basis === "time" ? [5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600] : [10, 25, 50, 100, 250, 500, 1000, 2500, 5000, 10000, 25000];
  const step = steps.find((s) => total / s <= approxCount) ?? steps.at(-1);
  const ticks = [];
  for (let v = 0; v <= total + 1e-9; v += step) ticks.push(v);
  return ticks;
}
