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
}
export interface Section extends Inspection {clock: number; op?: string}
export interface Raster {
  data: Uint8ClampedArray;
  size: number;
  pitch: number[];
  uncertain: boolean;
  emptyLabel: string | null;
  sliceMm2: number;
  wholeCutMm3: number | null;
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

// Query parameters are parsed and printed as doubles on a round trip.
const same = (a: number, b: number) => Number.isFinite(a) && Math.abs(a - b) <= 4 * Number.EPSILON * Math.max(1, Math.abs(b));

export function raster(q: Section, reply: any): Raster {
  if (reply?.source !== 'planned' || reply.rev !== q.rev || reply.setup !== q.setup ||
      (reply.op ?? undefined) !== q.op || reply.plane !== q.plane || !same(reply.clock, q.clock) || !same(reply.span, q.span) ||
      !Array.isArray(reply.center) || reply.center.length !== 3 ||
      q.center.some((c, i) => !same(reply.center[i], c))) {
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
  const emptyLabel = uniform === 0 ? 'Air in this section' : uniform === 2 ? 'Model only in this section' : null;
  return {size, data, pitch, uncertain, emptyLabel, sliceMm2:removedPixels * (q.span / size) ** 2, wholeCutMm3};
}
