// Adapter from the browser's packed display chords to the renderer-independent engagement IR.
export const KIND = { cut: 0, rapid: 1, lead: 2, plunge: 3 };
const names = ['cut', 'rapid', 'lead', 'plunge'];

// The path API expresses every chord in the first setup's frame.
export function setupDirection(setup, displaySetup) {
  const axis = setup.frame?.rotation?.[2], display = displaySetup.frame?.rotation?.[2];
  if (axis && display) {
    const dot = axis.reduce((sum, value, i) => sum + value * display[i], 0);
    return Math.abs(Math.abs(dot) - 1) < 1e-6 ? Math.sign(dot) : null;
  }
  if (setup.side === displaySetup.side) return 1;
  const opposite = { top: 'bottom', bottom: 'top', left: 'right', right: 'left', front: 'back', back: 'front' };
  return setup.side === opposite[displaySetup.side] ? -1 : null;
}

export function engagementTool(tool = {}) {
  const radius = tool.diameter / 2;
  const fluteLength = tool.fluteLength ?? tool.flute_length;
  // The native registry owns the geometry. Preserve provider-specific fields in
  // the request even when the display heightfield cannot draw this cutter.
  const descriptor = tool.engagementGeometry ?? tool.engagement_geometry;
  if (descriptor != null) {
    const dimensions = {};
    if (Number.isFinite(radius) && radius > 0) dimensions.radius = radius;
    if (Number.isFinite(fluteLength) && fluteLength > 0) dimensions.fluteLength = fluteLength;
    return { ...dimensions, ...descriptor };
  }
  if (!Number.isFinite(radius) || radius <= 0 || !Number.isFinite(fluteLength) || fluteLength <= 0) return null;
  const envelope = { radius, fluteLength };
  const kind = tool.kind || tool.type;
  const cornerRadius = tool.cornerRadius ?? tool.corner_radius ?? 0;
  switch (kind) {
    case 'flat': case 'end_mill': case 'face': case 'face_mill': case 'bullnose': case 'bull_mill':
      if (cornerRadius === 0 && kind !== 'bullnose' && kind !== 'bull_mill') return { ...envelope, shape: 'flat' };
      if (cornerRadius > 0 && cornerRadius < radius) return { ...envelope, shape: 'bull', cornerRadius };
      if (cornerRadius === radius) return { ...envelope, shape: 'ball' };
      break;
    case 'ball': case 'ball_mill':
      return { ...envelope, shape: 'ball' };
    case 'drill': case 'spot': case 'spot_drill': case 'chamfer': case 'chamfer_mill': {
      const angle = tool.pointAngle ?? tool.point_angle ?? tool.angle;
      const tipRadius = (tool.tipDiameter ?? tool.tip_diameter ?? 0) / 2;
      if (angle > 0 && angle < 180 && tipRadius >= 0 && tipRadius < radius) {
        return { ...envelope, shape: 'cone', slope: 1 / Math.tan(angle * Math.PI / 360), tipRadius };
      }
      break;
    }
  }
  return { ...envelope, shape: 'unsupported' };
}

/** The simulator adds synthetic display links to interpolate between operations.
 * They retain a timeline index, but are never sent to the engine or diagnosed. */
export class EngagementClient {
  constructor(stock, timeline, request = (url, options) => fetch(url, options), forceModels) {
    this.forceModels = forceModels;
    this.stock = stock;
    this.timeline = timeline;
    this.request = request;
    this.registration = null;
    this.program = null;
    this.tools = timeline.ops.map(op => op.axisUnsupported ? null : engagementTool(op.tool));
  }

  async post(path, body, signal) {
    const response = await this.request(`/engagement/${path}`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body), signal,
    });
    if (!response.ok) {
      const body = await response.text();
      let message = body;
      try { message = JSON.parse(body).error || body; } catch { /* plain text response */ }
      const error = new Error(message || `Engagement service returned HTTP ${response.status}`);
      error.status = response.status;
      throw error;
    }
    return response.json();
  }

  register() {
    if (this.registration) return this.registration;
    if (!this.program) {
      const { count, seg, kind, opOf, ops } = this.timeline;
      const moves = [];
      this.indices = new Int32Array(count).fill(-1);
      for (let i = 0; i < count; i++) {
        const op = ops[opOf[i]];
        if (i < op.first) continue;
        const offset = i * 6;
        this.indices[i] = moves.length;
        moves.push({
          from: [seg[offset], seg[offset + 1], seg[offset + 2]],
          to: [seg[offset + 3], seg[offset + 4], seg[offset + 5]],
          dir: op.dir, tool: this.tools[opOf[i]], kind: names[kind[i]],
        });
      }
      this.program = { stock: this.stock, moves, forceModels: this.forceModels };
    }
    this.registration = this.post('program', this.program).catch(error => {
      this.registration = null;
      throw error;
    });
    return this.registration;
  }

  async samples(positions, signal) {
    // Filter the animation's tool-change transfers. A straight interpolation across
    // stock cannot establish where the machine actually travels between operations.
    const real = positions.filter(({ index }) => index >= this.timeline.ops[this.timeline.opOf[index]].first);
    let results = [];
    if (real.length) {
      const registration = this.register();
      const { id } = await registration;
      const samples = real.map(({ index, fraction, detail, force }) => (
        { index: this.indices[index], fraction, detail, force }
      ));
      try {
        ({ results } = await this.post('sample', { id, samples }, signal));
      } catch (error) {
        if (error.status !== 404) throw error;
        if (this.registration === registration) this.registration = null;
        const replacement = await this.register();
        ({ results } = await this.post('sample', { id: replacement.id, samples }, signal));
      }
      if (!Array.isArray(results) || results.length !== real.length) throw new Error('Incomplete engagement samples');
    }
    let next = 0;
    return positions.map(({ index }) => index < this.timeline.ops[this.timeline.opOf[index]].first
      ? { status: 'transfer' } : results[next++]);
  }
}

/** Sample all programmed chords, including plunges and rapids. Midpoints make each
 * trace sample unambiguous on the playback timeline at shared motion endpoints. */
export function* tracePositions(timeline, opIndex, tool) {
  const op = timeline.ops[opIndex];
  if (!tool || tool.shape === 'unsupported') return;
  const spacing = tool.radius > 0 ? Math.min(1, tool.radius / 3) : 1;
  for (let i = op.first; i < op.end; i++) {
    const s = timeline.seg, o = i * 6;
    const length = Math.hypot(s[o + 3] - s[o], s[o + 4] - s[o + 1], s[o + 5] - s[o + 2]);
    const count = Math.max(1, Math.ceil(length / spacing));
    const start = i === 0 ? 0 : timeline.tEnd[i - 1];
    for (let k = 0; k < count; k++) {
      const fraction = (k + 0.5) / count;
      const time = start + (timeline.tEnd[i] - start) * fraction;
      yield { index: i, fraction, time };
    }
  }
}

export function emptyTrace(binCount) {
  return { angleDeg: { bins: new Float64Array(binCount).fill(-1), peak: null },
    sweptAreaMm2: { bins: new Float64Array(binCount).fill(-1), peak: null },
    rapidTime: null, uncertain: false, done: false };
}

export function recordSample(trace, op, { result, time }) {
  if (result.status !== 'ok') {
    trace.uncertain = true;
    return;
  }
  if (result.rapid) {
    if (result.rapidContact && trace.rapidTime === null) trace.rapidTime = time;
    return;
  }
  const progress = (time - op.t0) / (op.t1 - op.t0);
  for (const key of ['angleDeg', 'sweptAreaMm2']) {
    const value = result[key];
    if (!Number.isFinite(value)) continue;
    const series = trace[key];
    const bin = Math.max(0, Math.min(series.bins.length - 1, Math.floor(progress * series.bins.length)));
    series.bins[bin] = Math.max(series.bins[bin], value);
    if (!series.peak || value > series.peak.value) series.peak = { value, time };
  }
}
