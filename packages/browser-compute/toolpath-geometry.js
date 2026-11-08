// Adapted from upstream demo/app.js parseProgram/arcPoints/toModel, with strict
// accepted-post boundaries, declared error/budget limits and explicit ATC gaps.
import { ComputeError } from './protocol.js';
import { getCurrentLinuxCNCPrograms } from './export.js';

const PLANES = { G17: [0, 1, 2], G18: [2, 0, 1], G19: [1, 2, 0] };
const HEADER = new Set(['G21', 'G90', 'G91.1', 'G94', 'G97', 'G40', 'G80', 'G92.1', 'G61.1']);
const UNKNOWN = 0xffffffff;
const TAU = Math.PI * 2;
const fail = (message) => { throw new ComputeError(message, 'UNSUPPORTED_TOOLPATH_GEOMETRY'); };
const same = (a, b) => a && b && Object.keys(a).length === Object.keys(b).length && Object.keys(a).every((key) => a[key] === b[key]);
const point = (p) => Array.isArray(p) && p.length === 3 && p.every((v) => Number.isFinite(v) && Math.abs(v) <= 1e6);

function frameOf(setup) {
  const rotation = setup.rotation, originModel = setup.origin_model;
  if (!Array.isArray(rotation) || rotation.length !== 3 || !rotation.every(point) || !point(originModel)) fail('Accepted setup has no bounded work/model frame');
  const dot = (a, b) => a.reduce((sum, value, i) => sum + value * b[i], 0);
  for (let a = 0; a < 3; a++) for (let b = 0; b < 3; b++) if (Math.abs(dot(rotation[a], rotation[b]) - (a === b ? 1 : 0)) > 1e-9) fail('Accepted setup frame is not orthonormal');
  const determinant = rotation[0][0] * (rotation[1][1] * rotation[2][2] - rotation[1][2] * rotation[2][1])
    - rotation[0][1] * (rotation[1][0] * rotation[2][2] - rotation[1][2] * rotation[2][0])
    + rotation[0][2] * (rotation[1][0] * rotation[2][1] - rotation[1][1] * rotation[2][0]);
  if (Math.abs(determinant - 1) > 1e-9) fail('Accepted setup frame is not right-handed');
  return { setupId: setup.id, rotation: structuredClone(rotation), originModel: [...originModel] };
}

function toModel(frame, p) {
  return [0, 1, 2].map((axis) => frame.originModel[axis] + frame.rotation[0][axis] * p[0]
    + frame.rotation[1][axis] * p[1] + frame.rotation[2][axis] * p[2]);
}

function wordsOf(line, allowed) {
  const words = {};
  for (const token of line.trim().split(/\s+/).slice(1)) {
    const match = /^([A-Z])([+-]?(?:\d+(?:\.\d*)?|\.\d+))$/.exec(token);
    if (!match || !allowed.includes(match[1]) || Object.hasOwn(words, match[1])) fail(`Unsupported posted word ${token}`);
    const value = Number(match[2]);
    if (!Number.isFinite(value) || Math.abs(value) > 1e9) fail('Posted value is not finite and bounded');
    words[match[1]] = value;
  }
  return words;
}

function arcPoints(start, end, words, plane, mode, tolerance, maxPerMotion, radiusEndpointTolerance) {
  const [u, v, axis] = plane;
  const offsets = ['I', 'J', 'K'];
  if (!Object.hasOwn(words, offsets[u]) || !Object.hasOwn(words, offsets[v])) fail('Posted arc needs both incremental center offsets');
  if (Object.keys(words).some((key) => 'IJK'.includes(key) && key !== offsets[u] && key !== offsets[v])) fail('Posted arc has an out-of-plane center offset');
  const center = [...start]; center[u] += words[offsets[u]]; center[v] += words[offsets[v]];
  const x = start[u] - center[u], y = start[v] - center[v], ex = end[u] - center[u], ey = end[v] - center[v];
  const radius = Math.hypot(x, y), endRadius = Math.hypot(ex, ey), gap = Math.abs(radius - endRadius);
  if (radius < 1e-6 || !Number.isFinite(radius) || !point(center)
      || !(gap <= 0.00127 || (gap <= 0.127 && gap <= 0.001 * Math.max(radius, endRadius)))
      || gap > radiusEndpointTolerance + 1e-9) fail('Posted arc radius/endpoint differs from the declared decoder model');
  const angle = Math.atan2(x * ey - y * ex, x * ex + y * ey);
  const modulo = (value) => ((value % TAU) + TAU) % TAU;
  let sweep = mode === 3 ? modulo(angle) : -modulo(-angle);
  if (sweep === 0) sweep = mode === 3 ? TAU : -TAU;
  const step = 2 * Math.acos(1 - Math.min(tolerance / radius, 1));
  const count = Math.max(1, Math.ceil(Math.abs(sweep) / Math.max(step, 1e-12)));
  if (count > maxPerMotion) fail('Posted arc exceeds its bounded sampling budget');
  const initialAngle = Math.atan2(y, x), points = [];
  for (let i = 1; i <= count; i++) {
    if (i === count) { points.push([...end]); continue; }
    const fraction = i / count, a = initialAngle + fraction * sweep, p = [...start];
    p[u] = center[u] + radius * Math.cos(a); p[v] = center[v] + radius * Math.sin(a);
    p[axis] = start[axis] + fraction * (end[axis] - start[axis]);
    points.push(p);
  }
  return { points, endpointGapMm: gap, chordErrorMm: radius * (1 - Math.cos(Math.abs(sweep) / (2 * count))) };
}

export function buildCurrentToolpathGeometry(store, options) {
  getCurrentLinuxCNCPrograms(store);
  return buildAcceptedToolpathGeometry(store.generated.outcome.result, options);
}

/** Capture once from the accepted result; never retransform it with edited intent. */
export function buildAcceptedToolpathGeometry(result, { maxChordErrorMm = 0.05,
  maxFloat32ErrorMm = 0.01, maxSegments = 100000, maxSegmentsPerMotion = 4096, maxNcBytes = 8 * 1024 * 1024 } = {}) {
  if (!Number.isFinite(maxChordErrorMm) || maxChordErrorMm < 0.001 || maxChordErrorMm > 1
      || !Number.isFinite(maxFloat32ErrorMm) || maxFloat32ErrorMm <= 0 || maxFloat32ErrorMm > 0.1
      || !Number.isSafeInteger(maxSegments) || maxSegments < 1 || maxSegments > 250000
      || !Number.isSafeInteger(maxSegmentsPerMotion) || maxSegmentsPerMotion < 1 || maxSegmentsPerMotion > 16384
      || !Number.isSafeInteger(maxNcBytes) || maxNcBytes < 1 || maxNcBytes > 32 * 1024 * 1024) fail('Invalid bounded toolpath display options');
  if (!result?.stamp || !Array.isArray(result.programs) || !result.programs.length || !Array.isArray(result.plan?.setups)
      || result.programs.length > 128 || !Array.isArray(result.tools)) fail('No accepted program/source/tool context');
  if (result.programs.reduce((sum, p) => sum + (typeof p.nc === 'string' ? p.nc.length : maxNcBytes + 1), 0) > maxNcBytes) fail('Posted text exceeds the display byte budget');
  const operations = result.plan.setups.flatMap((setup) => setup.operations.map((operation) => ({
    id: operation.id, setupId: setup.id, kind: operation.kind, featureIds: [...(operation.featureIds ?? operation.features ?? [])],
  })));
  const operationById = new Map(operations.map((operation, index) => [operation.id, index]));
  const tools = result.tools.map((tool) => ({ id: tool.id, number: tool.number, name: tool.name ?? tool.id }));
  const toolByNumber = new Map();
  tools.forEach((tool, index) => { if (toolByNumber.has(tool.number)) toolByNumber.set(tool.number, UNKNOWN); else toolByNumber.set(tool.number, index); });
  const positions = [], operationIndices = [], toolIndices = [], motionIndices = [], moveCodes = [], motions = [], frames = [], programs = [], omissions = [];
  let maxEndpointRoundingMm = 0, maxAnalyticEndpointGapMm = 0, maxSampleChordErrorMm = 0;
  const min = [Infinity, Infinity, Infinity], max = [-Infinity, -Infinity, -Infinity];
  function append(frame, from, to, op, tool, motion, mode) {
    if (moveCodes.length >= maxSegments) fail('Toolpath exceeds the total segment display budget');
    for (const p of [from, to]) {
      const mapped = toModel(frame, p);
      if (!point(mapped)) fail('Toolpath leaves supported model coordinates');
      const rounded = mapped.map(Math.fround), rounding = Math.hypot(...mapped.map((value, axis) => value - rounded[axis]));
      if (!rounded.every(Number.isFinite) || rounding > maxFloat32ErrorMm) fail('Toolpath Float32 rounding exceeds the declared display tolerance');
      maxEndpointRoundingMm = Math.max(maxEndpointRoundingMm, rounding);
      for (let axis = 0; axis < 3; axis++) { min[axis] = Math.min(min[axis], rounded[axis]); max[axis] = Math.max(max[axis], rounded[axis]); }
      positions.push(...rounded);
    }
    operationIndices.push(op); toolIndices.push(tool); motionIndices.push(motion); moveCodes.push(mode);
  }
  for (const program of result.programs) {
    if (!same(program.stamp, result.stamp) || program.checks?.motion_readback !== 'passed'
        || program.checks?.restricted_linuxcnc_modal_readback !== 'passed') fail('Program is not bound to accepted motion/modal readback');
    const setup = result.plan.setups.find((candidate) => candidate.id === program.setup);
    if (!setup || !Array.isArray(program.operations)) fail('Program has no accepted setup/operation ranges');
    const frame = frameOf(setup), programIndex = programs.length;
    frames.push(frame);
    const lines = program.nc.split('\n');
    const postedMotionCount = lines.filter((line) => /^G[0123](?:\s|$)/.test(line.trim())).length;
    let end = 0;
    const sourceRangesValid = program.operations.every((range) => Number.isSafeInteger(range.start) && Number.isSafeInteger(range.end)
      && range.start === end && range.end >= range.start && operationById.has(range.id) && (end = range.end) >= 0);
    // This emitted post writes at least one block per source motion. Equality
    // proves one-to-one ranges; lowered multi-block motions disable attribution.
    const oneToOne = sourceRangesValid && end === program.motions && postedMotionCount === program.motions;
    const record = { setupId: setup.id, stamp: structuredClone(program.stamp), taskFingerprint: program.taskFingerprint,
      postedMotionCount, sourceMotionCount: program.motions, operationAttribution: oneToOne ? 'explicit-source-ranges-one-block-per-motion' : 'unavailable-post-lowering',
      segmentStart: moveCodes.length, segmentCount: 0 };
    programs.push(record);
    const header = new Set();
    let plane = null, pos = null, selected = null, tool = null, length = false, offset = false, ended = false, motionOrdinal = 0;
    let spindle = false;
    for (let lineIndex = 0; lineIndex < lines.length; lineIndex++) {
      const text = lines[lineIndex].trim(); if (!text) continue;
      if (ended) fail('Commands after posted M2 are unsupported');
      const code = text.split(/\s+/)[0];
      if (HEADER.has(code)) { wordsOf(text, ''); header.add(code); continue; }
      if (PLANES[code]) { wordsOf(text, ''); plane = PLANES[code]; continue; }
      if (/^T[1-9][0-9]*$/.test(code)) { wordsOf(text, ''); selected = Number(code.slice(1)); if (!Number.isSafeInteger(selected)) fail('Invalid tool number'); continue; }
      if (code === 'M6') {
        wordsOf(text, ''); const index = toolByNumber.get(selected);
        if (index === undefined || index === UNKNOWN) fail('Posted tool selection has no unique accepted tool');
        tool = index; pos = null; length = false;
        continue;
      }
      if (code === 'G43') { const w = wordsOf(text, 'H'); if (!Number.isInteger(w.H) || w.H < 1 || tool === null) fail('Invalid posted length selection'); length = true; continue; }
      if (code === 'G49') { wordsOf(text, ''); length = false; continue; }
      if (/^G5[4-9]$/.test(code)) { wordsOf(text, ''); offset = true; continue; }
      if (code === 'M3' || code === 'M4') { const w = wordsOf(text, 'S'); if (!(w.S > 0)) fail('Invalid posted spindle speed'); spindle = true; continue; }
      if (['M5', 'M7', 'M8', 'M9'].includes(code)) { wordsOf(text, ''); if (code === 'M5') spindle = false; continue; }
      if (code === 'M2') { wordsOf(text, ''); ended = true; continue; }
      if (!['G0', 'G1', 'G2', 'G3'].includes(code)) fail(`Unsupported posted command ${code}`);
      if (header.size !== HEADER.size || !plane || tool === null || !length || !offset) fail('Posted motion precedes its required modal setup');
      const mode = Number(code[1]), words = wordsOf(text, 'XYZIJKF');
      if (mode !== 0 && (!(words.F > 0) || !spindle)) fail('Posted feed motion lacks explicit feed/spindle');
      if (mode <= 1 && Object.keys(words).some((key) => 'IJK'.includes(key))) fail('Posted line contains arc offsets');
      const target = ['X', 'Y', 'Z'].map((key, axis) => words[key] ?? pos?.[axis]);
      if (!point(target)) fail('Posted motion has no finite absolute XYZ anchor');
      const range = oneToOne ? program.operations.find((r) => motionOrdinal >= r.start && motionOrdinal < r.end) : null;
      const operationIndex = range ? operationById.get(range.id) : UNKNOWN;
      const motion = { id: `${setup.id}:nc-line-${lineIndex + 1}`, programIndex, ncLine: lineIndex + 1,
        postedMotionIndex: motionOrdinal, sourceMotionId: oneToOne ? String(motionOrdinal + 1) : null,
        operationId: range?.id ?? null, toolId: tools[tool].id, code, sourceMoveKind: null,
        segmentStart: moveCodes.length, segmentCount: 0 };
      const motionIndex = motions.length; motions.push(motion); motionOrdinal++;
      if (pos) {
        const sampled = mode >= 2 ? arcPoints(pos, target, words, plane, mode, maxChordErrorMm, maxSegmentsPerMotion, result.machine?.tolerance_mm ?? 0.01)
          : { points: [target], endpointGapMm: 0, chordErrorMm: 0 };
        maxAnalyticEndpointGapMm = Math.max(maxAnalyticEndpointGapMm, sampled.endpointGapMm);
        maxSampleChordErrorMm = Math.max(maxSampleChordErrorMm, sampled.chordErrorMm);
        let from = pos;
        for (const to of sampled.points) { append(frame, from, to, operationIndex, tool, motionIndex, mode); from = to; }
        motion.segmentCount = moveCodes.length - motion.segmentStart;
      } else {
        if (mode !== 0) fail('The first motion after tool change is not a complete rapid anchor');
        omissions.push({ setupId: setup.id, ncLine: lineIndex + 1, reason: 'Tool-change/initial start pose is not encoded in NC; no connecting segment was invented' });
      }
      pos = target;
    }
    if (!ended) fail('Posted program has no M2 end');
    record.segmentCount = moveCodes.length - record.segmentStart;
  }
  return { basis: 'accepted-restricted-linuxcnc-nc', coordinateSpace: 'model-mm',
    stamp: structuredClone(result.stamp), source: structuredClone(result.plan.source),
    generationStatus: result.status ?? null, exportEligible: result.export?.eligible === true,
    diagnosticOnly: result.status !== 'complete' || result.export?.eligible !== true,
    positions: new Float32Array(positions), operationIndices: new Uint32Array(operationIndices),
    toolIndices: new Uint32Array(toolIndices), motionIndices: new Uint32Array(motionIndices), moveCodes: new Uint8Array(moveCodes),
    operations, tools, motions, programs, frames, bounds: moveCodes.length ? { min, max } : null,
    maxSampleChordErrorMm, maxAnalyticEndpointGapMm, maxEndpointRoundingMm, omissions,
    sourceMoveKindsAvailable: false,
    limitations: ['Posted G0 is rapid; posted feed lines/arcs do not reveal source cut/link/plunge intent.',
      'Unencoded initial/tool-change start poses are omitted; controller ATC trajectories are not displayed.',
      'This is path display data, not remaining-stock simulation or an additional machining-safety check.'] };
}
