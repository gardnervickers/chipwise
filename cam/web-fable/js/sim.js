// Continuous-time playback: a timeline that maps seconds to a point on the toolpath,
// and a height-field stock that is cut incrementally as time advances.
import * as THREE from 'three';
import { engagementTool, KIND } from './engagement-playback.js';

export { KIND };
const SHAPE = { flat: 0, ball: 1, cone: 2, bull: 3 };

export function toolShape(tool = {}) {
  const geometry = engagementTool(tool);
  if (!geometry || !Object.hasOwn(SHAPE, geometry.shape)) return null;
  const { shape, radius: r, cornerRadius, slope, tipRadius = 0 } = geometry;
  return { r, shape: SHAPE[shape], k: cornerRadius ?? slope ?? 0, tipRadius };
}

/** ops: [{ id, segs:Float32Array, kinds:string[], feedMmMin?, time, feed, plunge, dir, cutter }] in program order. */
export class Timeline {
  constructor(ops, rapidRate = 6000) {
    let count = 0;
    for (const op of ops) count += op.segs.length / 6 + 1;
    this.seg = new Float32Array(count * 6);
    this.kind = new Uint8Array(count);
    this.feed = new Float64Array(count); // mm/min, or zero for a true rapid with no feed command
    this.opOf = new Uint16Array(count);
    this.tEnd = new Float64Array(count);
    this.cutsBefore = new Uint32Array(count + 1);
    this.ops = [];
    let n = 0;
    let t = 0;
    let last = null;
    const push = (a, offset, kind, opIndex, seconds, feed) => {
      this.seg.set(a.subarray(offset, offset + 6), n * 6);
      this.kind[n] = kind;
      this.feed[n] = feed;
      this.opOf[n] = opIndex;
      t += seconds;
      this.tEnd[n] = t;
      n++;
    };
    ops.forEach((op, opIndex) => {
      const segs = op.segs;
      const moves = segs.length / 6;
      const start = n;
      const t0 = t;
      // Travel between operations so the tool never teleports within a setup.
      if (last && last.dir === op.dir && moves) {
        const link = new Float32Array([last.x, last.y, last.z, segs[0], segs[1], segs[2]]);
        const length = Math.hypot(link[3] - link[0], link[4] - link[1], link[5] - link[2]);
        if (length > 0.01) push(link, 0, KIND.rapid, opIndex, length / rapidRate * 60, 0);
      }
      const first = n;
      const beginMoves = t;
      for (let i = 0; i < moves; i++) {
        const o = i * 6;
        const length = Math.hypot(segs[o + 3] - segs[o], segs[o + 4] - segs[o + 1], segs[o + 5] - segs[o + 2]);
        const kind = KIND[op.kinds[i]] ?? KIND.cut;
        const local = op.feedMmMin?.[i];
        const fallback = kind === KIND.plunge ? (op.plunge || op.feed || 300) : (op.feed || 600);
        const feed = Number.isFinite(local) && local > 0 ? local : kind === KIND.rapid ? 0 : fallback;
        push(segs, o, kind, opIndex, Math.max(length, 0.001) / (feed || rapidRate) * 60, feed);
      }
      if (op.time > 0 && t > beginMoves) {
        const scale = op.time / (t - beginMoves);
        for (let i = first; i < n; i++) this.tEnd[i] = beginMoves + (this.tEnd[i] - beginMoves) * scale;
        t = this.tEnd[n - 1];
      }
      if (moves) {
        const o = (moves - 1) * 6;
        last = { x: segs[o + 3], y: segs[o + 4], z: segs[o + 5], dir: op.dir };
      }
      this.ops.push({ ...op, index: opIndex, start, first, end: n, t0, t1: t });
    });
    this.count = n;
    this.total = t;
    for (let i = 0; i < n; i++) this.cutsBefore[i + 1] = this.cutsBefore[i] + (this.kind[i] === KIND.rapid ? 0 : 1);
  }

  /** Returns the move index and fraction for a time in seconds. */
  locate(time, out = {}) {
    const t = Math.min(Math.max(time, 0), this.total);
    let lo = 0;
    let hi = this.count - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.tEnd[mid] < t) lo = mid + 1; else hi = mid;
    }
    const begin = lo ? this.tEnd[lo - 1] : 0;
    const span = this.tEnd[lo] - begin;
    out.i = lo;
    out.f = span > 0 ? (t - begin) / span : 1;
    return out;
  }

  point(i, f, out) {
    const o = i * 6;
    const s = this.seg;
    out[0] = s[o] + (s[o + 3] - s[o]) * f;
    out[1] = s[o + 1] + (s[o + 4] - s[o + 1]) * f;
    out[2] = s[o + 2] + (s[o + 5] - s[o + 2]) * f;
    return out;
  }

  opAt(time) { return this.ops[this.opOf[this.locate(time).i]]; }
}

export class Stock {
  constructor(box, colors, resolution = 340, { headless = false } = {}) {
    this.box = box;
    this.resolution = resolution;
    const sx = box.max.x - box.min.x;
    const sy = box.max.y - box.min.y;
    const cell = Math.max(sx, sy) / resolution;
    this.nx = Math.max(2, Math.round(sx / cell) + 1);
    this.ny = Math.max(2, Math.round(sy / cell) + 1);
    this.dx = sx / (this.nx - 1);
    this.dy = sy / (this.ny - 1);
    this.x0 = box.min.x; this.y0 = box.min.y;
    this.zTop = box.max.z; this.zBot = box.min.z;
    const n = this.nx * this.ny;
    // Both fields store "height along the tool axis": top holds z, bottom holds -z.
    this.field = [new Float32Array(n), new Float32Array(n)];
    this.by = [new Uint16Array(n), new Uint16Array(n)];
    this.snapshots = new Map();
    this.colors = colors;
    this.currentOp = -1;
    this.dirty = null;
    if (!headless) this.#build();
    this.reset();
  }

  #build() {
    const { nx, ny } = this;
    const n = nx * ny;
    const index = new Uint32Array((nx - 1) * (ny - 1) * 6);
    let k = 0;
    for (let j = 0; j < ny - 1; j++) for (let i = 0; i < nx - 1; i++) {
      const a = j * nx + i;
      index[k++] = a; index[k++] = a + 1; index[k++] = a + nx + 1;
      index[k++] = a; index[k++] = a + nx + 1; index[k++] = a + nx;
    }
    this.group = new THREE.Group();
    this.surfaces = [0, 1].map(() => {
      const position = new Float32Array(n * 3);
      for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
        position[(j * nx + i) * 3] = this.x0 + i * this.dx;
        position[(j * nx + i) * 3 + 1] = this.y0 + j * this.dy;
      }
      const geometry = new THREE.BufferGeometry();
      geometry.setIndex(new THREE.BufferAttribute(index, 1));
      geometry.setAttribute('position', new THREE.BufferAttribute(position, 3).setUsage(THREE.DynamicDrawUsage));
      geometry.setAttribute('color', new THREE.BufferAttribute(new Float32Array(n * 4), 4).setUsage(THREE.DynamicDrawUsage));
      const mesh = new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({
        vertexColors: true, flatShading: true, metalness: 0.15, roughness: 0.6, alphaTest: 0.5, side: THREE.DoubleSide,
      }));
      mesh.frustumCulled = false;
      this.group.add(mesh);
      return geometry;
    });
    // Side walls follow the outer row of both surfaces.
    this.rim = [];
    for (let i = 0; i < nx; i++) this.rim.push(i);
    for (let j = 1; j < ny; j++) this.rim.push(j * nx + nx - 1);
    for (let i = nx - 2; i >= 0; i--) this.rim.push((ny - 1) * nx + i);
    for (let j = ny - 2; j >= 1; j--) this.rim.push(j * nx);
    const p = this.rim.length;
    const wall = new Uint32Array(p * 6);
    for (let i = 0; i < p; i++) {
      const next = (i + 1) % p;
      wall.set([i, next, p + next, i, p + next, p + i], i * 6);
    }
    this.wall = new THREE.BufferGeometry();
    this.wall.setIndex(new THREE.BufferAttribute(wall, 1));
    this.wall.setAttribute('position', new THREE.BufferAttribute(new Float32Array(p * 6), 3).setUsage(THREE.DynamicDrawUsage));
    this.wallMaterial = new THREE.MeshStandardMaterial({ color: this.colors.stock, flatShading: true, metalness: 0.15, roughness: 0.6, side: THREE.DoubleSide });
    const mesh = new THREE.Mesh(this.wall, this.wallMaterial);
    mesh.frustumCulled = false;
    this.group.add(mesh);
  }

  setColors(colors) {
    this.colors = colors;
    this.wallMaterial.color.set(colors.stock);
    this.#touchAll();
  }

  dispose() {
    this.group?.traverse(node => { node.geometry?.dispose(); node.material?.dispose(); });
    this.snapshots.clear();
  }

  reset() {
    this.field[0].fill(this.zTop);
    this.field[1].fill(-this.zBot);
    this.by[0].fill(0xffff);
    this.by[1].fill(0xffff);
    this.snapshots.clear();
    this.#touchAll();
  }

  #touchAll() { this.dirty = [0, 0, this.nx - 1, this.ny - 1]; }

  save(opIndex) {
    if (this.snapshots.has(opIndex)) return;
    this.snapshots.set(opIndex, { field: this.field.map((a) => a.slice()), by: this.by.map((a) => a.slice()) });
  }

  newest(opIndex) {
    let best = -1;
    for (const key of this.snapshots.keys()) if (key <= opIndex && key > best) best = key;
    return best;
  }

  /** Restores the newest snapshot at or before opIndex and returns its op index, or -1 after a reset. */
  restore(opIndex) {
    const best = this.newest(opIndex);
    if (best < 0) {
      const keep = this.snapshots;
      this.reset();
      this.snapshots = keep;
      return -1;
    }
    const shot = this.snapshots.get(best);
    for (const side of [0, 1]) { this.field[side].set(shot.field[side]); this.by[side].set(shot.by[side]); }
    this.#touchAll();
    return best;
  }

  /** Sweeps a cutter along one segment. dir +1 cuts from above, -1 from below. */
  cut(ax, ay, az, bx, by, bz, cutter, dir, opIndex) {
    if (!cutter) return;
    const { nx, ny, dx, dy, x0, y0 } = this;
    const side = dir > 0 ? 0 : 1;
    const field = this.field[side];
    const owner = this.by[side];
    const { r, shape, k } = cutter;
    const i0 = Math.max(0, Math.ceil((Math.min(ax, bx) - r - x0) / dx));
    const i1 = Math.min(nx - 1, Math.floor((Math.max(ax, bx) + r - x0) / dx));
    const j0 = Math.max(0, Math.ceil((Math.min(ay, by) - r - y0) / dy));
    const j1 = Math.min(ny - 1, Math.floor((Math.max(ay, by) + r - y0) / dy));
    if (i0 > i1 || j0 > j1) return;
    const sa = az * dir;
    const sb = bz * dir;
    const ux = bx - ax;
    const uy = by - ay;
    const len2 = ux * ux + uy * uy;
    const r2 = r * r;
    const flat = r - k;
    const dz = sb - sa;
    const flatRamp = shape === SHAPE.flat && len2 > 0 && dz !== 0;
    let hit = false;
    for (let j = j0; j <= j1; j++) {
      const py = y0 + j * dy - ay;
      for (let i = i0; i <= i1; i++) {
        const px = x0 + i * dx - ax;
        const projection = len2 > 0 ? (px * ux + py * uy) / len2 : (dz < 0 ? 1 : 0);
        let t = Math.min(1, Math.max(0, projection));
        const ex = px - ux * t;
        const ey = py - uy * t;
        const d2 = ex * ex + ey * ey;
        if (d2 > r2) continue;
        if (flatRamp) {
          // Use the deepest point in the interval where the disk covers this
          // cell. Sweeping a ramp in pieces then removes the same material.
          const perpendicular2 = d2 - (projection - t) ** 2 * len2;
          const halfInterval = Math.sqrt(Math.max(0, (r2 - perpendicular2) / len2));
          t = dz < 0 ? Math.min(1, projection + halfInterval) : Math.max(0, projection - halfInterval);
        }
        let h = sa + dz * t;
        if (shape === 1) h += r - Math.sqrt(r2 - d2);
        else if (shape === 2) h += Math.max(0, Math.sqrt(d2) - cutter.tipRadius) * k;
        else if (shape === 3) {
          const d = Math.sqrt(d2) - flat;
          if (d > 0) h += k - Math.sqrt(k * k - d * d);
        }
        const at = j * nx + i;
        if (h < field[at]) { field[at] = h; owner[at] = opIndex; hit = true; }
      }
    }
    if (!hit) return;
    const d = this.dirty;
    if (!d) this.dirty = [i0, j0, i1, j1];
    else { d[0] = Math.min(d[0], i0); d[1] = Math.min(d[1], j0); d[2] = Math.max(d[2], i1); d[3] = Math.max(d[3], j1); }
  }

  setCurrentOp(opIndex) {
    if (opIndex === this.currentOp) return;
    this.currentOp = opIndex;
    this.#touchAll();
  }

  /** Pushes pending changes to the GPU buffers. Call once per rendered frame. */
  commit() {
    if (!this.dirty) return false;
    const { nx, ny } = this;
    const i0 = Math.max(0, this.dirty[0] - 1);
    const j0 = Math.max(0, this.dirty[1] - 1);
    const i1 = Math.min(nx - 1, this.dirty[2] + 1);
    const j1 = Math.min(ny - 1, this.dirty[3] + 1);
    this.dirty = null;
    const [top, bottom] = this.field;
    const through = (at) => top[at] + bottom[at] <= 0.02;
    const open = (i, j) => i < 0 || j < 0 || i >= nx || j >= ny || through(j * nx + i);
    const { stock, cut, fresh } = this.colors;
    for (const side of [0, 1]) {
      const geometry = this.surfaces[side];
      const position = geometry.attributes.position;
      const color = geometry.attributes.color;
      const field = this.field[side];
      const other = this.field[1 - side];
      const owner = this.by[side];
      const sign = side ? -1 : 1;
      for (let j = j0; j <= j1; j++) for (let i = i0; i <= i1; i++) {
        const at = j * nx + i;
        // Where the two sides have met, both surfaces share the mid plane so walls stay closed.
        position.array[at * 3 + 2] = through(at) ? (top[at] - bottom[at]) / 2 : sign * field[at];
        const ink = owner[at] === 0xffff ? stock : owner[at] === this.currentOp ? fresh : cut;
        const gone = through(at) && open(i - 1, j) && open(i + 1, j) && open(i, j - 1) && open(i, j + 1)
          && open(i - 1, j - 1) && open(i + 1, j - 1) && open(i - 1, j + 1) && open(i + 1, j + 1);
        const c = at * 4;
        color.array[c] = ink.r; color.array[c + 1] = ink.g; color.array[c + 2] = ink.b; color.array[c + 3] = gone ? 0 : 1;
      }
      const from = j0 * nx;
      const count = (j1 - j0 + 1) * nx;
      position.addUpdateRange(from * 3, count * 3);
      color.addUpdateRange(from * 4, count * 4);
      position.needsUpdate = true;
      color.needsUpdate = true;
    }
    const wall = this.wall.attributes.position;
    const p = this.rim.length;
    const source = this.surfaces[0].attributes.position.array;
    const under = this.surfaces[1].attributes.position.array;
    for (let i = 0; i < p; i++) {
      const at = this.rim[i] * 3;
      const a = i * 3;
      const b = (p + i) * 3;
      wall.array[a] = wall.array[b] = source[at];
      wall.array[a + 1] = wall.array[b + 1] = source[at + 1];
      wall.array[a + 2] = source[at + 2];
      wall.array[b + 2] = under[at + 2];
    }
    wall.needsUpdate = true;
    return true;
  }
}

function sweep(stock, timeline, op, move, from, to) {
  const seg = timeline.seg;
  const o = move * 6;
  const ux = seg[o + 3] - seg[o];
  const uy = seg[o + 4] - seg[o + 1];
  const uz = seg[o + 5] - seg[o + 2];
  stock.cut(
    seg[o] + ux * from, seg[o + 1] + uy * from, seg[o + 2] + uz * from,
    seg[o] + ux * to, seg[o + 1] + uy * to, seg[o + 2] + uz * to,
    op.cutter, op.dir, op.index,
  );
}

/** Drives a Stock from a Timeline: seek anywhere, play forward, never recompute more than one operation. */
export class Playback {
  constructor(timeline, stock) {
    this.timeline = timeline;
    this.stock = stock;
    this.time = 0;
    this.i = 0;
    this.f = 0;
    this.at = { i: 0, f: 0 };
    this.tip = [0, 0, 0];
    stock.save(0);
    this.seek(0);
  }

  seek(time) {
    const tl = this.timeline;
    const target = tl.locate(time, this.at);
    const behind = target.i < this.i || (target.i === this.i && target.f < this.f);
    const targetOp = tl.opOf[target.i];
    const currentOp = tl.opOf[Math.min(this.i, tl.count - 1)];
    if (behind || this.stock.newest(targetOp) > currentOp) {
      const from = this.stock.restore(targetOp);
      const op = tl.ops[Math.max(from, 0)];
      this.i = op.start;
      this.f = 0;
    }
    this.#advance(target.i, target.f);
    this.time = Math.min(Math.max(time, 0), tl.total);
    tl.point(this.i, this.f, this.tip);
    this.stock.setCurrentOp(tl.opOf[this.i]);
  }

  #advance(i, f) {
    const tl = this.timeline;
    const { kind, opOf } = tl;
    const piece = (index, from, to) => {
      if (kind[index] === KIND.rapid || to <= from) return;
      sweep(this.stock, tl, tl.ops[opOf[index]], index, from, to);
    };
    while (this.i < i) {
      piece(this.i, this.f, 1);
      this.i++;
      this.f = 0;
      if (opOf[this.i] !== opOf[this.i - 1]) this.stock.save(opOf[this.i]);
    }
    piece(this.i, this.f, f);
    this.f = f;
  }
}
