/** Independent f64 analytic capsule/axis-ray oracle. This models sampled rays,
 * not occupied bounds across finite cells and not a generic milling cutter. */

const dot = (a, b) => a.reduce((sum, x, i) => sum + x * b[i], 0);
const sub = (a, b) => a.map((x, i) => x - b[i]);
const vector = x => Array.isArray(x) && x.length === 3 && x.every(v => typeof v === 'number' && Number.isFinite(v) && Math.abs(v) <= 1024);
const demand = (condition, reason) => { if (!condition) throw new Error(reason); };
export const ENDPOINT_TOLERANCE_MM = 0.001;

export function pointOnRay(ray, t) {
  return ray.axis === 0 ? [t, ray.u, ray.v] : ray.axis === 1 ? [ray.u, t, ray.v] : [ray.u, ray.v, t];
}

export function normalize(intervals) {
  const sorted = intervals.filter(([a, b]) => a < b).map(span => [...span]).sort((a, b) => a[0] - b[0]);
  const result = [];
  for (const span of sorted) {
    const last = result.at(-1);
    if (last && span[0] <= last[1]) last[1] = Math.max(last[1], span[1]);
    else result.push(span);
  }
  return result;
}

function quadraticInterior(a, b, c) {
  // b is the coefficient of t, rather than the half-coefficient used by many
  // ray tracers. Stable q-form roots avoid cancellation at distant endpoints.
  if (Math.abs(a) < 1e-14) {
    if (Math.abs(b) < 1e-14) return c < 0 ? [-Infinity, Infinity] : null;
    return b > 0 ? [-Infinity, -c / b] : [-c / b, Infinity];
  }
  const discriminant = b * b - 4 * a * c;
  if (!(discriminant > 0)) return null; // regularized tangencies have no volume
  const q = -0.5 * (b + (b >= 0 ? 1 : -1) * Math.sqrt(discriminant));
  const roots = [q / a, c / q].sort((x, y) => x - y);
  return roots[0] < roots[1] ? roots : null;
}

function sphereInterval(ray, center, radius) {
  const offset = sub(pointOnRay(ray, 0), center);
  // Eliminate the axial component before computing the discriminant. This is
  // independent of the finite-cylinder calculation and stable at long offsets.
  const transverse2 = offset.reduce((sum, v, i) => sum + (i === ray.axis ? 0 : v * v), 0);
  const gap = radius * radius - transverse2;
  return gap > 0 ? [center[ray.axis] - Math.sqrt(gap), center[ray.axis] + Math.sqrt(gap)] : null;
}

/** Exact geometric decomposition: finite cylinder union two endpoint balls. */
export function capsuleIntervals(ray, cut) {
  const direction = sub(cut.end, cut.start);
  const length = Math.hypot(...direction);
  if (length === 0) return normalize([sphereInterval(ray, cut.start, cut.radius)].filter(Boolean));
  const unit = direction.map(value => value / length);
  const offset = sub(pointOnRay(ray, 0), cut.start);
  const along0 = dot(offset, unit), alongStep = unit[ray.axis];
  const radial0 = offset.map((value, i) => value - along0 * unit[i]);
  const radialStep = unit.map((value, i) => (i === ray.axis ? 1 : 0) - alongStep * value);
  const radial = quadraticInterior(dot(radialStep, radialStep), 2 * dot(radial0, radialStep), dot(radial0, radial0) - cut.radius ** 2);
  let axial = null;
  if (alongStep === 0) { if (along0 >= 0 && along0 <= length) axial = [-Infinity, Infinity]; }
  else axial = [-along0 / alongStep, (length - along0) / alongStep].sort((a, b) => a - b);
  const spans = [sphereInterval(ray, cut.start, cut.radius), sphereInterval(ray, cut.end, cut.radius)].filter(Boolean);
  if (radial && axial) spans.push([Math.max(radial[0], axial[0]), Math.min(radial[1], axial[1])]);
  return normalize(spans);
}

export function subtractIntervals(material, removed) {
  let result = material.map(span => [...span]);
  for (const [low, high] of normalize(removed)) {
    result = result.flatMap(([a, b]) => {
      if (high <= a || low >= b) return [[a, b]];
      return [[a, Math.min(b, low)], [Math.max(a, high), b]].filter(([x, y]) => x < y);
    });
  }
  return normalize(result);
}

export function initialIntervals(stock, ray) {
  const p = pointOnRay(ray, stock.min[ray.axis]);
  return p.every((v, i) => i === ray.axis || v >= stock.min[i] && v <= stock.max[i])
    ? [[stock.min[ray.axis], stock.max[ray.axis]]] : [];
}

export function validateRequest(input) {
  demand(input?.version === 1, 'unsupported version');
  demand(vector(input.stock?.min) && vector(input.stock?.max) && input.stock.min.every((v, i) => input.stock.max[i] - v >= 0.001), 'invalid stock');
  demand(Number.isInteger(input.intervalCapacity) && input.intervalCapacity >= 1 && input.intervalCapacity <= 16, 'invalid intervalCapacity');
  demand(Array.isArray(input.rays) && input.rays.length > 0 && input.rays.length <= 65536, 'invalid rays');
  for (const ray of input.rays) demand([0, 1, 2].includes(ray.axis) && [ray.u, ray.v].every(v => typeof v === 'number' && Number.isFinite(v) && Math.abs(v) <= 1024), 'invalid ray');
  demand(Array.isArray(input.batches) && input.batches.length <= 32, 'invalid batches');
  for (const batch of input.batches) {
    demand(Array.isArray(batch) && batch.length <= 64, 'invalid batch');
    for (const cut of batch) {
      demand(vector(cut.start) && vector(cut.end) && typeof cut.radius === 'number' && Number.isFinite(cut.radius) && cut.radius >= 0.001 && cut.radius <= 1024, 'invalid capsule');
      const length = Math.hypot(...sub(cut.end, cut.start));
      demand(length === 0 || length >= 0.0001, 'nonzero capsule axis too short');
    }
  }
}

/** A batch publishes all rays together, or leaves the preceding stock intact. */
export function runOracle(input) {
  validateRequest(input);
  let material = input.rays.map(ray => initialIntervals(input.stock, ray));
  let committedBatches = 0;
  for (let batchIndex = 0; batchIndex < input.batches.length; batchIndex++) {
    const candidate = material.map((spans, i) => {
      let next = spans;
      for (const cut of input.batches[batchIndex]) {
        next = subtractIntervals(next, capsuleIntervals(input.rays[i], cut));
        // Match the fixed-capacity execution contract: transient overflow is
        // refused even if a later cut could erase those intervals.
        if (next.length > input.intervalCapacity) return null;
      }
      return next;
    });
    if (candidate.some(spans => spans === null)) return {
      status: 'refused', reason: 'segment_capacity', committedBatches, failedBatch: batchIndex,
      rays: input.rays.map((ray, i) => ({ ...ray, intervals: material[i] })),
    };
    material = candidate; committedBatches++;
  }
  return { status: 'complete', reason: null, committedBatches, failedBatch: null,
    rays: input.rays.map((ray, i) => ({ ...ray, intervals: material[i] })) };
}

/** Independent point-to-segment predicate, not ray-root arithmetic. */
export function pointInsideCapsule(point, cut) {
  const d = sub(cut.end, cut.start), w = sub(point, cut.start);
  const dd = dot(d, d), s = dd === 0 ? 0 : Math.max(0, Math.min(1, dot(w, d) / dd));
  return Math.hypot(...w.map((value, i) => value - s * d[i])) < cut.radius;
}

export function transformPoint(frame, point) {
  return frame.origin.map((value, i) => value + frame.xAxis[i] * point[0] + frame.yAxis[i] * point[1] + frame.zAxis[i] * point[2]);
}

export function compareResult(input, actual, { tolerance = ENDPOINT_TOLERANCE_MM, allowNumericalRefusal = false } = {}) {
  let expected = runOracle(input);
  if (allowNumericalRefusal && actual.status === 'refused' && actual.reason === 'numerical_conditioning') {
    demand(Number.isInteger(actual.committedBatches) && actual.committedBatches >= 0 && actual.committedBatches < input.batches.length && actual.failedBatch === actual.committedBatches, 'invalid numerical refusal prefix');
    expected = runOracle({ ...input, batches: input.batches.slice(0, actual.committedBatches) });
    demand(expected.status === 'complete', 'numerical refusal claims a prefix that already overflowed');
    expected = { ...expected, status: 'refused', reason: 'numerical_conditioning', failedBatch: actual.failedBatch };
  }
  demand(actual.status === expected.status && actual.committedBatches === expected.committedBatches && actual.failedBatch === expected.failedBatch, 'different transaction outcome');
  demand(actual.reason === expected.reason, 'different transaction refusal reason');
  demand(actual.rays?.length === expected.rays.length, 'different ray count');
  let maxEndpointErrorMm = 0, occupancyChecks = 0;
  for (let i = 0; i < expected.rays.length; i++) {
    const want = expected.rays[i], got = actual.rays[i];
    demand(got.axis === want.axis && Math.abs(got.u - want.u) <= tolerance && Math.abs(got.v - want.v) <= tolerance, `ray ${i} identity differs`);
    demand(Array.isArray(got.intervals) && got.intervals.length <= input.intervalCapacity, `ray ${i} exceeds interval capacity`);
    demand(got.intervals.every(span => Array.isArray(span) && span.length === 2), `ray ${i} invalid interval shape`);
    demand(got.intervals.every(([a, b], j, spans) => Number.isFinite(a) && Number.isFinite(b) && a < b && (!j || spans[j - 1][1] < a)), `ray ${i} intervals are not finite sorted disjoint spans`);
    // Topology is allowed to differ only inside endpoint ambiguity bands.
    const endpoints = [...want.intervals.flat(), ...got.intervals.flat()];
    for (const endpoint of got.intervals.flat()) demand(endpoint >= input.stock.min[want.axis] - tolerance && endpoint <= input.stock.max[want.axis] + tolerance, `ray ${i} endpoint outside stock`);
    if (want.intervals.length === got.intervals.length) {
      for (let j = 0; j < want.intervals.length; j++) for (let k = 0; k < 2; k++) maxEndpointErrorMm = Math.max(maxEndpointErrorMm, Math.abs(want.intervals[j][k] - got.intervals[j][k]));
      demand(maxEndpointErrorMm <= tolerance, `ray ${i} endpoint error exceeds tolerance`);
    }
    const inside = (spans, t) => spans.some(([a, b]) => a < t && t < b);
    const ordered = [...new Set(endpoints)].sort((a, b) => a - b);
    const differences = ordered.slice(1).flatMap((b, j) => {
      const a = ordered[j], t = a + (b - a) / 2;
      return inside(want.intervals, t) === inside(got.intervals, t) ? [] : [[a, b]];
    });
    const expectedBands = normalize(want.intervals.flat().map(t => [t - tolerance, t + tolerance]));
    demand(subtractIntervals(differences, expectedBands).length === 0, `ray ${i} occupancy differs outside expected boundary bands`);
    const cuts = input.batches.slice(0, expected.committedBatches).flat();
    for (let sample = 0; sample <= 96; sample++) {
      const low = input.stock.min[want.axis], high = input.stock.max[want.axis];
      const t = low + (sample + 0.371) / 97 * (high - low);
      if (want.intervals.flat().some(endpoint => Math.abs(t - endpoint) <= 2 * tolerance)) continue;
      demand(inside(want.intervals, t) === inside(got.intervals, t), `ray ${i} occupancy differs away from boundary band`);
      const p = pointOnRay(want, t), inStock = p.every((v, axis) => v >= input.stock.min[axis] && v <= input.stock.max[axis]);
      demand(inside(want.intervals, t) === (inStock && !cuts.some(cut => pointInsideCapsule(p, cut))), `ray ${i} analytic interval contradicts independent distance predicate`);
      occupancyChecks++;
    }
  }
  return { maxEndpointErrorMm, occupancyChecks, numericalRefusal: expected.reason === 'numerical_conditioning', expected };
}

