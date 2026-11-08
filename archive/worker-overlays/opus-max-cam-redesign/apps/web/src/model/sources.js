// One authoritative cursor, {completed, fraction}, over one of two sources:
//
//   native  the retained 267 archive's planned-source timeline (loadOperationTimeline). Bands,
//           nominal time, tool pose and assembly come from the native frames; remaining stock
//           comes from the native seek for the same cursor.
//   posted  the accepted posted paths (recorded result, or a live result without an archive).
//
// `completed` counts committed motions; `fraction` sweeps the NEXT motion; the final cursor has
// fraction 0. At an exact boundary the native sample keeps the previous committed pose and tool
// and names the incoming operation separately; the UI shows that operation as current while the
// tool stays where the archive says it is. Nothing here interpolates a tool change.
import { cursorAt as postedCursorAt, valueAt as postedValueAt, poseAt as postedPoseAt, segmentsDone as postedSegmentsDone } from "./timeline.js";

// p_model = originModel + Rᵀ p_setup, with the transform captured by the archive (applied once).
export function setupToModel(transform, p) {
  const R = transform.rotation, o = transform.originModel;
  return [0, 1, 2].map((k) => o[k] + R[0][k] * p[0] + R[1][k] * p[1] + R[2][k] * p[2]);
}

const PLANES = { xy: [0, 1, 2], xz: [2, 0, 1], yz: [1, 2, 0] };
function curveLength(curve) {
  if (curve.kind === "line") return Math.hypot(...curve.end.map((v, i) => v - curve.start[i]));
  const [u, v, w] = PLANES[curve.plane] ?? [0, 1, 2];
  const r = Math.hypot(curve.start[u] - curve.center[u], curve.start[v] - curve.center[v]);
  return Math.hypot(r * Math.abs(curve.sweep_rad), curve.end[w] - curve.start[w]);
}

// ---------------------------------------------------------------- native

export function nativeSource({ timeline: nt, result, geometry }) {
  const frames = nt.frames;
  const first = nt.availableInterval.firstCompleted;
  const n = frames.length;
  const timed = Number.isFinite(nt.nominalDurationSeconds);
  const cumTime = new Float64Array(n + 1), cumMotion = new Float64Array(n + 1), length = new Float64Array(n);
  for (let i = 0; i < n; i++) {
    cumTime[i] = timed ? frames[i].startSeconds : 0;
    cumMotion[i + 1] = i + 1;
    length[i] = curveLength(frames[i].curve);
  }
  cumTime[n] = timed ? frames[n - 1].endSeconds : 0;
  const outcomes = new Map((result?.operationOutcomes ?? []).map((o) => [o.id, o]));
  const bands = nt.operationRanges.map((r) => ({ opId: r.operationId, start: r.firstCompleted - first, end: r.lastCompleted - first,
    outcome: outcomes.get(r.operationId) ?? null, toolId: r.toolIds[0] ?? null }));
  const ranged = new Set(bands.map((b) => b.opId));
  const stubs = (result?.plan?.setups ?? []).flatMap((s) => s.operations).filter((op) => !ranged.has(op.id))
    .map((op) => ({ opId: op.id, kind: op.kind, outcome: outcomes.get(op.id) ?? null }));
  if (nt.metadata.truncated) stubs.push({ opId: null, kind: "unretained", outcome: null, unretained: true });
  const toolChanges = [];
  for (let i = 0; i < n; i++) if (i === 0 || frames[i].toolId !== frames[i - 1].toolId) toolChanges.push({ motion: i, toolId: frames[i].toolId });
  const timeline = { native: true, n, attributed: true, timeKnown: timed, rapidMmMin: null, length,
    cum: { time: cumTime, motion: cumMotion }, total: { time: cumTime[n], motion: n }, bands, stubs, toolChanges, omissions: [] };

  // Posted paths link to native frames only when attribution is proven one-to-one.
  const program = geometry?.programs?.length === 1 ? geometry.programs[0] : null;
  const linked = Boolean(program && program.operationAttribution === "explicit-source-ranges-one-block-per-motion"
    && geometry.motions.length === n && first === 0
    && frames.every((f, i) => geometry.motions[i].sourceMotionId === f.motionId && geometry.motions[i].operationId === f.operationId));

  const clamp = (c) => {
    const completed = Math.min(Math.max(Math.floor(c?.completed ?? 0), first), first + n);
    return { completed, fraction: completed >= first + n ? 0 : Math.min(Math.max(Number(c?.fraction) || 0, 0), 1) };
  };
  const frameIndex = (c) => (c.fraction > 0 ? c.completed - first : Math.max(c.completed - first - 1, 0));
  return {
    kind: "native", timeline, nativeTimeline: nt, linked, first, n,
    setupTransform: nt.setupTransform,
    clamp,
    end: () => ({ completed: first + n, fraction: 0 }),
    valueAt(basis, cursor) {
      const c = clamp(cursor), i = c.completed - first;
      if (basis === "motion") return i + c.fraction;
      if (i >= n) return cumTime[n];
      return frames[i].startSeconds + c.fraction * frames[i].durationSeconds;
    },
    cursorAt(basis, value) {
      if (basis === "time" && timed) return clamp(nt.cursorForNominalTime(Math.min(Math.max(value, cumTime[0]), cumTime[n])));
      const v = Math.min(Math.max(value, 0), n);
      const k = Math.floor(v);
      return clamp({ completed: first + k, fraction: k >= n ? 0 : v - k });
    },
    pose(cursor) {
      const c = clamp(cursor);
      const s = nt.sample(c);
      const i = frameIndex(c);
      const boundary = c.fraction === 0;
      return { native: true, point: setupToModel(nt.setupTransform, s.tipMm), tipSetup: s.tipMm, assembly: s.assembly, toolId: s.toolId,
        operationId: boundary && s.incomingOperationId ? s.incomingOperationId : s.operationId,
        poseOperationId: s.operationId, incomingOperationId: s.incomingOperationId, boundary,
        kind: frames[i]?.kind ?? null, motionId: s.motionId, motion: i, nominalTimeSeconds: s.nominalTimeSeconds,
        provisional: s.provisional, ncLine: linked ? geometry.motions[i]?.ncLine ?? null : null, unknown: false };
    },
    // Posted segments behind the cursor (whole motions); without a proven link the full path shows.
    doneSegments(cursor) {
      if (!linked) return Infinity;
      const c = clamp(cursor);
      const k = c.completed - first;
      return k < geometry.motions.length ? geometry.motions[k].segmentStart : geometry.moveCodes.length;
    },
    partial: () => null,
    opStart(opId) {
      try { return clamp(nt.cursorForOperation(opId, 0)); } catch { return null; }
    },
    // NC line -> cursor at the end of that line's motion (only with a proven link).
    cursorForNcLine(line) {
      if (!linked) return null;
      let i = geometry.motions.findIndex((m) => m.ncLine >= line);
      if (i < 0) i = n - 1;
      return clamp(geometry.motions[i].ncLine === line ? { completed: first + i + 1, fraction: 0 } : { completed: first + i, fraction: 0 });
    },
  };
}

// ---------------------------------------------------------------- posted

export function postedSource({ timeline: tl, geometry }) {
  const n = tl.n;
  const toOld = (c) => (c.completed >= n ? { motion: n - 1, fraction: 1 } : { motion: c.completed, fraction: c.fraction });
  const fromOld = (o) => (o.motion >= n - 1 && o.fraction >= 1 ? { completed: n, fraction: 0 } : { completed: o.motion, fraction: o.fraction });
  const clamp = (c) => {
    const completed = Math.min(Math.max(Math.floor(c?.completed ?? 0), 0), n);
    return { completed, fraction: completed >= n ? 0 : Math.min(Math.max(Number(c?.fraction) || 0, 0), 1) };
  };
  return {
    kind: "posted", timeline: tl, linked: true, first: 0, n,
    clamp,
    end: () => ({ completed: n, fraction: 0 }),
    valueAt: (basis, cursor) => postedValueAt(tl, basis, toOld(clamp(cursor))),
    cursorAt: (basis, value) => fromOld(postedCursorAt(tl, basis, value)),
    pose(cursor) {
      const p = postedPoseAt(tl, geometry, toOld(clamp(cursor)));
      if (!p) return null;
      return { native: false, point: p.point, toolId: p.toolId, operationId: p.operationId, incomingOperationId: null, boundary: false,
        kind: p.code, code: p.code, motion: p.motion, ncLine: p.ncLine, unknown: Boolean(p.unknown), anchor: Boolean(p.anchor),
        segment: p.segment, segmentDone: p.segmentDone, partial: p.partial };
    },
    doneSegments(cursor) { const p = postedPoseAt(tl, geometry, toOld(clamp(cursor))); return postedSegmentsDone(p); },
    partial(cursor) { return postedPoseAt(tl, geometry, toOld(clamp(cursor)))?.partial ?? null; },
    // The first proven tool position of an operation: past its tool-change anchor if it has one.
    opStart(opId) {
      const band = tl.bands.find((b) => b.opId === opId);
      if (!band) return null;
      const motion = geometry.motions[band.start];
      return motion?.segmentCount === 0 ? clamp({ completed: band.start + 1, fraction: 0 }) : clamp({ completed: band.start, fraction: 0 });
    },
    cursorForNcLine(line) {
      let i = geometry.motions.findIndex((m) => m.ncLine >= line);
      if (i < 0) i = n - 1;
      return clamp(geometry.motions[i].ncLine === line ? { completed: i + 1, fraction: 0 } : { completed: i, fraction: 0 });
    },
  };
}
