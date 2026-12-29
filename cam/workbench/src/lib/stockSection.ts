// All coordinates here are in the active setup. The inspector has its own
// sampling window and never edits the stock accuracy or the planning job.
export const axes = {XY:[0, 1, 2], XZ:[0, 2, 1], YZ:[1, 2, 0]} as const;
export type Plane = keyof typeof axes;
export interface Window {
  plane: Plane;
  center: number[];
  span: number;
}
export interface Inspection extends Window {
  job: string;
  rev: number;
  setup: string;
  mode: 'section' | 'surface';
  surface: SurfacePick | null;
  reach: number;
}
export interface Section extends Window {
  job: string;
  rev: number;
  setup: string;
  clock: number;
  op?: string;
}
type Point2 = [number, number];
type Point3 = [number, number, number];
interface RegionBounds {min: Point3; max: Point3}
export interface RegionQuery extends RegionBounds {
  job: string;
  rev: number;
  setup: string;
  clock: number;
}
// The region endpoint's unresolved reason codes and their inspector messages.
export const regionUnresolvedText = {
  history: 'Stock history is unavailable for this setup.',
  motion: 'Tool motion or contact leaves this region uncertain.',
  boundary: 'The check could not resolve a stock boundary. Try a smaller rectangle.',
  budget: 'The check reached its work limit. Try a smaller rectangle.',
};
export type RegionReading =
  | {status: 'clear'; reason: 'outsideBlank' | 'covered'; witness: null}
  | {status: 'material'; reason: 'interiorPoint'; witness: Point3}
  | {status: 'unresolved'; reason: keyof typeof regionUnresolvedText; witness: null};
export interface SurfacePick {point: number[]; normal: number[]}
export interface SurfaceQuery extends SurfacePick {
  job: string;
  rev: number;
  setup: string;
  reach: number;
  clock: number;
}
export interface Raster {
  data: Uint8ClampedArray;
  size: number;
  pitch: number[];
  uncertain: boolean;
  emptyLabel: string | null;
  sliceMm2: number;
  wholeCutMm3: number | null;
}

export function gridPitch(pitch?: readonly number[]): number | null {
  return pitch?.length === 3 && pitch.every(n => Number.isFinite(n) && n > 0) ? Math.max(...pitch) : null;
}

export function gridMm(pitch: number): string {
  return `${Number(pitch.toPrecision(4))} mm`;
}

export type StockThickness = number | 'thin';

export function stockReadout(thickness: StockThickness | null, pitch: number | null) {
  if (thickness === 'thin') return {text:'Thin stock detected · thickness unresolved', nearGrid:false};
  if (thickness === null || !Number.isFinite(thickness) || thickness < 0) return null;
  if (thickness === 0) return {
    text:pitch === null ? 'No excess detected in the sample' : `No excess detected on the ${gridMm(pitch)} grid`,
    nearGrid:false,
  };
  if (pitch === null) return {text:'Stock sampled here', nearGrid:false};
  // Use the decimal scale of the grid, even if the ray crosses a much
  // smaller fraction of a cell. This is a display threshold, not an error bound.
  const exponent = Math.max(-12, Math.floor(Math.log10(pitch)));
  const step = 10 ** exponent;
  const rounded = Number((Math.round(thickness / step) * step).toFixed(Math.max(0, -exponent)));
  const amount = thickness < step ? `<${step}` : `≈${rounded}`;
  return {text:`${amount} mm stock estimate`, nearGrid:Math.min(thickness, rounded) <= pitch};
}

export function stockSectionError(message: string, {span, clock}: Pick<Section, 'span' | 'clock'>, surface = false): string {
  // The section endpoint wraps local failures in the same envelope as full
  // playback errors. Match the section diagnostics before narrowing the scope.
  const detail = message.replace(/^Simulation unavailable: /, '');
  const moveBudget = detail === 'Stock inspection exceeds the playback move budget at this time';
  const localBudget = /^Stock inspection exceeds the local (?:grid|sweep) budget(?: for (?:compiled paths|ray work))?$/.test(detail);
  const subdivision = detail.startsWith('Stock inspection could not subdivide this motion within its budget: ');
  if (!moveBudget && !localBudget && !subdivision) return message;

  // A move-prefix limit does not depend on the requested plane or its width.
  const changes: string[] = [];
  if (!moveBudget && span < 100) changes.push(surface ? 'a longer reach' : 'a wider section');
  if (localBudget) changes.push(surface ? 'a different surface point' : 'a different section position');
  if (clock > 0) changes.push('an earlier playhead position');
  const last = changes.pop();
  const retry = last ? ` Try ${changes.length ? changes.join(', ') + ' or ' : ''}${last}.` : '';
  return `${surface ? 'Surface sample' : 'Stock section'} unavailable. ${detail}.${retry}`;
}

// The tool center can sit entirely in the air inside a bore. Give a
// full-width slot half a cutter diameter of context on either side.
export function openingSpan(diameter: number | undefined): number {
  return diameter && Number.isFinite(diameter) ? Math.min(100, Math.max(4, 2 * diameter)) : 4;
}

// Canvas positions increase downwards. Each change of scale keeps the
// material at the cursor in place.
export function moveWindow(w: Window, x: number, y: number, scale?: number): Window {
  const [u,v] = axes[w.plane];
  const center = w.center.slice();
  const span = Math.min(100, Math.max(0.1, w.span * (scale ?? 1)));
  const offset = scale == null ? span : w.span - span;
  center[u] += (x - 0.5) * offset;
  center[v] += (0.5 - y) * offset;
  return {plane:w.plane, center, span};
}

// Setup coordinates at the edges of a cursor-defined rectangle, independent
// of the rendered grid. The vertical screen axis increases downwards.
export function regionEdges(w: Window, a: Point2, b: Point2): number[] {
  const [u,v] = axes[w.plane];
  const lower = moveWindow(w, Math.min(a[0], b[0]), Math.max(a[1], b[1])).center;
  const upper = moveWindow(w, Math.max(a[0], b[0]), Math.min(a[1], b[1])).center;
  return [lower[u], upper[u], lower[v], upper[v]];
}

export function displayRegionCoordinate(n: number): string {
  const rounded = Number(n.toFixed(4));
  return String(rounded === 0 && n !== 0 ? Number(n.toPrecision(4)) : rounded);
}

export function displayRegionEdges(edges: number[]): string[] {
  const displayed = edges.map(displayRegionCoordinate);
  for (const i of [0,2]) {
    if (displayed[i] === displayed[i+1]) {
      // Narrow rectangles still need distinguishable endpoints.
      displayed[i] = String(edges[i]);
      displayed[i+1] = String(edges[i+1]);
    }
  }
  return displayed;
}

export function regionBounds(w: Window, fields: string[]): RegionBounds | null {
  if (fields.length !== 4 || fields.some(text => !text.trim())) return null;
  const values = fields.map(Number);
  const window = regionEdges(w,[0,0],[1,1]);
  if (values.some((value, i) => !Number.isFinite(value) || Math.abs(value) > 1e7 ||
      (i % 2 === 0 ? value < window[i] : value > window[i]))) return null;
  const [uMin,uMax,vMin,vMax] = values;
  if (!(uMax > uMin && vMax > vMin)) return null;
  const [u,v,n] = axes[w.plane];
  const offset = w.center[n];
  if (!Number.isFinite(offset) || Math.abs(offset) > 1e7) return null;
  const min: Point3 = [offset,offset,offset], max: Point3 = [offset,offset,offset];
  min[u] = uMin; min[v] = vMin; max[u] = uMax; max[v] = vMax;
  return {min,max};
}

export function sectionPosition(w: Window, point: Point3): Point2 {
  const [u,v] = axes[w.plane];
  return [.5 + (point[u] - w.center[u]) / w.span, .5 - (point[v] - w.center[v]) / w.span];
}

// Query parameters are parsed and printed as doubles on a round trip.
const same = (a: number, b: number) => Number.isFinite(a) && Math.abs(a - b) <= 4 * Number.EPSILON * Math.max(1, Math.abs(b));
const samePoint = (reply: unknown, point: number[]) => Array.isArray(reply) &&
  reply.length === 3 && point.every((p, i) => same(reply[i], p));

export function regionReading(q: RegionQuery, reply: any): RegionReading {
  // A nearby region or playback position can have a different verdict.
  const exactPoint = (point: unknown, expected: Point3) => Array.isArray(point) &&
    point.length === 3 && expected.every((n,i) => point[i] === n);
  if (reply?.source !== 'planned' || reply.rev !== q.rev || reply.setup !== q.setup ||
      reply.clock !== q.clock || !exactPoint(reply.min, q.min) || !exactPoint(reply.max, q.max)) {
    throw new Error('Region result does not match this selection and playhead.');
  }
  const {status, reason, witness} = reply;
  if (status === 'clear' && witness === null && (reason === 'outsideBlank' || reason === 'covered'))
    return {status, reason, witness};
  if (status === 'unresolved' && witness === null && typeof reason === 'string' &&
      Object.hasOwn(regionUnresolvedText, reason))
    return {status, reason:reason as keyof typeof regionUnresolvedText, witness};
  if (status === 'material' && reason === 'interiorPoint' && Array.isArray(witness) && witness.length === 3 &&
      witness.every((n,i) => Number.isFinite(n) && n >= q.min[i] && n <= q.max[i]))
    return {status, reason, witness: [witness[0],witness[1],witness[2]]};
  throw new Error('Invalid stock region result.');
}

export function surfaceReading(q: SurfaceQuery, reply: any) {
  if (reply?.source !== 'planned' || reply.rev !== q.rev || reply.setup !== q.setup ||
      !same(reply.clock, q.clock) || !same(reply.reach, q.reach) ||
      !samePoint(reply.point, q.point) || !samePoint(reply.normal, q.normal)) {
    throw new Error('Surface sample does not match this playback.');
  }
  const mesh: number | null = reply.meshDeflectionMm;
  if (mesh !== null && !(mesh > 0 && Number.isFinite(mesh))) throw new Error('Invalid surface mesh scale.');
  if (reply.state === 'unresolved_surface') return {text:'Surface direction unresolved here', grid:null, step:null, mesh, nearGrid:false};

  const grid = gridPitch(reply.pitchMm);
  const step: number = reply.sampleMm;
  if (!grid || !(step > 0 && step <= q.reach)) throw new Error('Invalid surface sample grid.');
  const scale = Math.max(grid, step, mesh ?? 0);
  const estimate = reply.state === 'estimated' && reply.thicknessMm > 0 && reply.thicknessMm <= q.reach
    ? stockReadout(reply.thicknessMm, scale) : null;
  let text: string;
  switch (reply.state) {
    case 'estimated':
      if (!estimate) throw new Error('Invalid stock estimate.');
      text = estimate.nearGrid ? 'Thin stock detected' : estimate.text;
      break;
    case 'none_detected': text = 'No attached excess detected'; break;
    case 'at_limit': text = `Stock reaches the ${gridMm(q.reach)} sample limit`; break;
    case 'target_boundary': text = 'A model boundary interrupts the sample'; break;
    default: throw new Error('Invalid surface sample.');
  }
  return {text, grid, step, mesh, nearGrid:estimate?.nearGrid ?? false};
}

export function raster(q: Section, reply: any): Raster {
  if (reply?.source !== 'planned' || reply.rev !== q.rev || reply.setup !== q.setup ||
      (reply.op ?? undefined) !== q.op || reply.plane !== q.plane || !same(reply.clock, q.clock) || !same(reply.span, q.span) ||
      !samePoint(reply.center, q.center)) {
    throw new Error('Section does not match this playback.');
  }
  const {size, pitchMm:pitch, pixels, wholeCutMm3 = null} = reply;
  if (wholeCutMm3 !== null && (!q.op || !Number.isFinite(wholeCutMm3) || wholeCutMm3 < 0)) {
    throw new Error('Invalid operation volume.');
  }
  if (!Number.isInteger(size) || size < 1 || size > 1024 ||
      !Array.isArray(pitch) || pitch.length !== 3 || !pitch.every(p => Number.isFinite(p) && p > 0) ||
      typeof pixels !== 'string' || pixels.length !== Math.ceil(size * size / 3) * 4) {
    throw new Error('Invalid section grid.');
  }
  const bytes = atob(pixels);
  if (bytes.length !== size * size) throw new Error('Incomplete stock section.');
  const data = new Uint8ClampedArray(size * size * 4);
  let uncertain = false, removedPixels = 0;
  let uniform = bytes.charCodeAt(0);
  // Bit 0 is material, bits 1–2 locate the model, bit 3 is removal by this op.
  // Keep a missing or ambiguous model boundary distinct from air.
  const air = [12, 26, 45], solid = [107, 133, 162], excess = [245, 165, 36];
  const edge = [129, 221, 255], unknown = [191, 158, 221], removed = [66, 210, 154];
  const outside = (k: number) => (bytes.charCodeAt(k) & 6) === 0;
  for (let j = 0; j < size; ++j) for (let i = 0; i < size; ++i) {
    const k = j * size + i;
    const code = bytes.charCodeAt(k);
    if (code !== uniform) uniform = -1;
    const stock = code & 1, model = (code >> 1) & 3, cut = code & 8;
    if (code > 13 || model === 3 || (cut && (!q.op || stock))) throw new Error('Invalid stock sample.');
    if (cut) ++removedPixels;
    let rgb = cut ? removed : stock ? model === 0 ? excess : solid : air;
    if (model === 2) {
      uncertain = true;
      if ((i + j) % 4 < 2) rgb = unknown;
    } else if (model === 1 &&
      ((i > 0 && outside(k-1)) || (i+1 < size && outside(k+1)) ||
       (j > 0 && outside(k-size)) || (j+1 < size && outside(k+size)))) {
      rgb = edge;
    }
    const out = 4 * ((size - j - 1) * size + i);
    data.set(rgb, out);
    data[out+3] = 255;
  }
  const emptyLabel = uniform === 0 ? 'Only air sampled' : uniform === 2 ? 'Only model sampled' : null;
  return {size, data, pitch, uncertain, emptyLabel, sliceMm2:removedPixels * (q.span / size) ** 2, wholeCutMm3};
}
