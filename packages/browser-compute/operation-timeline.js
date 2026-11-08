// Immediate display poses from the exact retained native source timeline.
// Curve math follows camlib motion::PreparedCurve::position, not posted NC.
import { abortError, ComputeError } from './protocol.js';
const MAX_BYTES = 8 * 1024 * 1024, MAX_FRAMES = 100000;
const planes = { xy: [0, 1, 2], xz: [2, 0, 1], yz: [1, 2, 0] };
const invalid = (message) => { throw new ComputeError(message, 'INVALID_SIMULATION_TIMELINE'); };
const point = (p) => Array.isArray(p) && p.length === 3 && p.every(n => Number.isFinite(n) && Math.abs(n) <= 1e6);
const same = (a, b) => a === b || Boolean(a && b && typeof a === 'object' && typeof b === 'object'
  && Object.keys(a).length === Object.keys(b).length && Object.keys(a).every(key => same(a[key], b[key])));
function freeze(value) { if (value && typeof value === 'object') { for (const child of Object.values(value)) freeze(child); Object.freeze(value); } return value; }
function prepared(curve) {
  if (!curve || !point(curve.start) || !point(curve.end)) invalid('Native timeline has invalid finite endpoints');
  if (curve.kind === 'line') {
    if (Math.hypot(...curve.start.map((n, i) => curve.end[i] - n)) < 1e-9) invalid('Native line has no length');
    return { curve };
  }
  const axes = planes[curve.plane];
  if (!['arc', 'helix'].includes(curve.kind) || !axes || !point(curve.center)
      || !Number.isFinite(curve.sweep_rad) || Math.abs(curve.sweep_rad) < 1e-12 || Math.abs(curve.sweep_rad) > 2000 * Math.PI) invalid('Unsupported native circular motion');
  const [u, v, w] = axes;
  if (curve.center[w] !== curve.start[w] || (curve.kind === 'arc') !== (curve.start[w] === curve.end[w])) invalid('Native circular plane or axial motion disagrees');
  const radius = Math.hypot(curve.start[u] - curve.center[u], curve.start[v] - curve.center[v]);
  if (radius < 1e-6) invalid('Native circle has invalid radius');
  const angle = Math.atan2(curve.start[v] - curve.center[v], curve.start[u] - curve.center[u]);
  const gap = Math.hypot(curve.center[u] + radius * Math.cos(angle + curve.sweep_rad) - curve.end[u],
    curve.center[v] + radius * Math.sin(angle + curve.sweep_rad) - curve.end[v]);
  // Native preparation tolerances never exceed0.1mm. This is an input guard,
  // not an independent geometry or collision certificate.
  if (gap > 0.1) invalid('Native circular endpoint exceeds supported preparation tolerance');
  return { curve, axes, radius, angle };
}
function position(value, fraction) {
  const { curve, axes, radius, angle } = value;
  if (fraction === 0) return [...curve.start];
  if (fraction === 1) return [...curve.end];
  if (curve.kind === 'line') return curve.start.map((n, i) => n + fraction * (curve.end[i] - n));
  const [u, v, w] = axes, result = [...curve.start], at = angle + fraction * curve.sweep_rad;
  result[u] = curve.center[u] + radius * Math.cos(at);
  result[v] = curve.center[v] + radius * Math.sin(at);
  result[w] = curve.start[w] + fraction * (curve.end[w] - curve.start[w]);
  return result;
}

/** This calculates only a display pose; stock and checks always come from the
 * native archive query. Endpoints snap exactly as camlib does. */
export function nativeCurvePosition(curve, fraction) {
  if (!Number.isFinite(fraction) || fraction < 0 || fraction > 1) invalid('Motion fraction must be in[0,1]');
  return position(prepared(curve), fraction);
}

export function createOperationTimeline({ artifact, metadata, setupTransform, toolAssemblies, frames,
  maxBytes = MAX_BYTES } = {}) {
  if (!artifact || artifact.timelineBasis !== 'planned_source_motion' || !metadata?.binding
      || metadata.binding.taskFingerprint !== artifact.taskFingerprint
      || metadata.binding.resultFingerprint !== artifact.resultFingerprint
      || metadata.binding.postedNcSha256 !== artifact.postedNcSha256
      || metadata.binding.setup !== artifact.setupId || metadata.binding.basis !== 'planned_source_motion'
      || !same(metadata.binding.stamp, artifact.stamp)
      || !Array.isArray(frames) || !frames.length || frames.length > MAX_FRAMES
      || !Array.isArray(toolAssemblies) || !toolAssemblies.length
      || !Number.isSafeInteger(metadata.authoritativeCompleted) || metadata.authoritativeCompleted < 0
      || typeof metadata.provisional !== 'boolean' || typeof metadata.trialHistory !== 'boolean' || typeof metadata.truncated !== 'boolean'
      || !Number.isSafeInteger(maxBytes) || maxBytes < 1 || maxBytes > MAX_BYTES) invalid('Missing exact native timeline artifact or assemblies');
  if (new TextEncoder().encode(JSON.stringify({ artifact, metadata, setupTransform, toolAssemblies, frames })).length > maxBytes) invalid('Native timeline exceeded its display memory budget');
  const range = metadata.availableInterval;
  if (!Number.isSafeInteger(range?.firstCompleted) || range.firstCompleted < 0
      || !Number.isSafeInteger(range.lastCompleted) || range.lastCompleted - range.firstCompleted !== frames.length) invalid('Native timeline does not cover its exact retained interval');
  const copied = freeze(structuredClone({ artifact, metadata, setupTransform, toolAssemblies, frames }));
  const interval = copied.metadata.availableInterval;
  const tools = new Map(copied.toolAssemblies.map(tool => [tool.id, tool]));
  if (tools.size !== copied.toolAssemblies.length || tools.has(undefined)) invalid('Duplicate or unnamed native assemblies');
  const curves = [], operations = [];
  let previousId = -1n, timed = true;
  for (let i = 0; i < copied.frames.length; i++) {
    const frame = copied.frames[i];
    if (frame.completedBefore !== interval.firstCompleted + i || typeof frame.motionId !== 'string'
        || !/^(0|[1-9][0-9]{0,19})$/.test(frame.motionId) || BigInt(frame.motionId) > 0xffffffffffffffffn
        || BigInt(frame.motionId) <= previousId || typeof frame.operationId !== 'string' || !frame.operationId
        || !['rapid', 'cut', 'plunge', 'lead', 'link', 'retract', 'tap', 'shift', 'thread'].includes(frame.kind)
        || !tools.has(frame.toolId)) invalid('Native motion order, operation or tool attribution is invalid');
    previousId = BigInt(frame.motionId); curves.push(prepared(frame.curve));
    const hasTime = [frame.startSeconds, frame.durationSeconds, frame.endSeconds].every(n => Number.isFinite(n) && n >= 0)
      && frame.endSeconds >= frame.startSeconds;
    if (![frame.startSeconds, frame.durationSeconds, frame.endSeconds].every(n => n === null || (Number.isFinite(n) && n >= 0))
        || (hasTime && Math.abs(frame.startSeconds + frame.durationSeconds - frame.endSeconds) > 1e-9 * (1 + frame.endSeconds))) invalid('Native nominal time fields disagree');
    if (hasTime && i && copied.frames[i - 1].endSeconds !== frame.startSeconds) invalid('Native nominal times are discontinuous');
    timed &&= hasTime;
    let operation = operations.at(-1);
    if (!operation || operation.operationId !== frame.operationId) {
      if (operations.some(row => row.operationId === frame.operationId)) invalid('An operation reappears outside its ordered stock interval');
      operation = { operationId: frame.operationId, firstCompleted: frame.completedBefore,
        lastCompleted: frame.completedBefore, motions: 0, toolIds: [], startSeconds: frame.startSeconds, endSeconds: frame.endSeconds };
      operations.push(operation);
    }
    operation.lastCompleted++; operation.motions++; operation.endSeconds = frame.endSeconds;
    if (!operation.toolIds.includes(frame.toolId)) operation.toolIds.push(frame.toolId);
  }
  const cursorOf = (cursor) => {
    if (!Number.isSafeInteger(cursor?.completed) || !Number.isFinite(cursor.fraction) || cursor.fraction < 0 || cursor.fraction > 1
        || cursor.completed < interval.firstCompleted || cursor.completed > interval.lastCompleted
        || (cursor.completed === interval.lastCompleted && cursor.fraction !== 0)) throw new ComputeError('Cursor is outside the retained native interval', 'SIMULATION_UNAVAILABLE');
    return { completed: cursor.completed, fraction: cursor.fraction };
  };
  return Object.freeze({ artifact: copied.artifact, metadata: copied.metadata, setupTransform: copied.setupTransform,
    frames: copied.frames, toolAssemblies: copied.toolAssemblies, operationRanges: freeze(operations),
    availableInterval: copied.metadata.availableInterval, nominalDurationSeconds: timed ? copied.frames.at(-1).endSeconds : null,
    sample(value) {
      const cursor = cursorOf(value), index = cursor.completed - interval.firstCompleted;
      const active = cursor.fraction > 0 ? index : Math.max(0, index - 1);
      const frame = copied.frames[active], fraction = cursor.fraction > 0 ? cursor.fraction : index > 0 ? 1 : 0;
      return { artifact: copied.artifact, cursor, basis: 'planned_source_motion', coordinateSpace: 'setup-mm',
        setupTransform: copied.setupTransform, tipMm: position(curves[active], fraction), assembly: tools.get(frame.toolId),
        motionId: frame.motionId, operationId: frame.operationId, toolId: frame.toolId,
        incomingOperationId: cursor.fraction === 0 && index < copied.frames.length ? copied.frames[index].operationId : null,
        nominalTimeSeconds: fraction === 0 ? frame.startSeconds : fraction === 1 ? frame.endSeconds
          : frame.startSeconds === null || frame.durationSeconds === null ? null : frame.startSeconds + fraction * frame.durationSeconds,
        timeBasis: copied.metadata.timeBasis, provisional: copied.metadata.provisional || cursor.completed + cursor.fraction > copied.metadata.authoritativeCompleted,
        trialHistory: copied.metadata.trialHistory, exportAuthority: false, stockReplayed: false };
    },
    cursorForOperation(operationId, progress = 0) {
      const operation = operations.find(row => row.operationId === operationId);
      if (!operation || !Number.isFinite(progress) || progress < 0 || progress > 1) invalid('Unknown operation or motion progress');
      const ordinal = operation.firstCompleted + progress * operation.motions;
      return { completed: Math.floor(ordinal), fraction: ordinal - Math.floor(ordinal) };
    },
    cursorForNominalTime(seconds) {
      if (!timed) throw new ComputeError('Nominal timing is unavailable; use operation or motion progress', 'SIMULATION_TIME_UNAVAILABLE');
      if (!Number.isFinite(seconds) || seconds < copied.frames[0].startSeconds || seconds > copied.frames.at(-1).endSeconds) invalid('Nominal time exceeds the retained interval');
      let lo = 0, hi = copied.frames.length;
      while (lo < hi) { const mid = (lo + hi) >>> 1; if (copied.frames[mid].endSeconds <= seconds) lo = mid + 1; else hi = mid; }
      if (lo === copied.frames.length) return { completed: interval.lastCompleted, fraction: 0 };
      const frame = copied.frames[lo];
      return { completed: frame.completedBefore, fraction: frame.durationSeconds === 0 ? 0 : Math.max(0, Math.min(1, (seconds - frame.startSeconds) / frame.durationSeconds)) };
    },
  });
}

/** Fetch bounded native pages once; subsequent poses are synchronous. The
 * caller can render an immediate pose while separately coalescing stock seeks. */
export async function loadOperationTimeline(client, taskId, { maxBytes = MAX_BYTES, signal } = {}) {
  if (!Number.isSafeInteger(maxBytes) || maxBytes < 1 || maxBytes > MAX_BYTES) invalid('Timeline display bytes must be bounded');
  const capture = client.simulation?.tasks.find(task => task.taskId === taskId && task.available);
  if (!capture) throw new ComputeError('No current retained archive for this operation timeline', 'SIMULATION_UNAVAILABLE');
  const current = () => {
    if (signal?.aborted) throw abortError();
    const now = client.simulation?.tasks.find(task => task.taskId === taskId && task.available);
    if (!now || !same(now.artifact, capture.artifact)) throw abortError('Simulation generation changed');
  };
  let size = 0; const frames = [];
  const last = capture.metadata.availableInterval.lastCompleted;
  for (let start = capture.metadata.availableInterval.firstCompleted; start < last;) {
    current();
    const page = await client.simulationTimeline(taskId, start, Math.min(256, last - start));
    current();
    size += new TextEncoder().encode(JSON.stringify(page)).length;
    if (size > maxBytes || !same(page.binding, capture.metadata.binding) || !Array.isArray(page.frames)
        || page.timeBasis !== capture.metadata.timeBasis || page.availableCompleted !== last || page.truncated !== capture.metadata.truncated
        || page.frames.length < 1 || page.nextCompleted !== start + page.frames.length || page.nextCompleted > last) invalid('Native timeline page identity, range or byte budget differs');
    frames.push(...page.frames); start = page.nextCompleted;
  }
  return createOperationTimeline({ ...capture, frames, maxBytes });
}
