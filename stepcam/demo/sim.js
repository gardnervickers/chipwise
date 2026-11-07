// Material-removal simulation: the stock as two height fields over one XY grid in model
// coordinates, a top surface cut by tools pointing down and a bottom surface cut by tools
// pointing up. A column of stock is the span between them, so a top and a bottom setup are
// exact to a grid cell; side setups are left out (and say so).
import * as THREE from "three";

const STOCK = new THREE.Color("#8a96a6");
const TARGET_CELLS = 160000;
// Colours for "what's left" against the finished part.
const ON_SIZE = new THREE.Color("#3fbf6f");
const LEFT_THIN = new THREE.Color("#6fa8dc");
const LEFT_THICK = new THREE.Color("#2251c7");
const GOUGE = new THREE.Color("#ff4d4d");
const SCRAP = new THREE.Color("#5b6472");
// Within this of the part counts as on size; deeper than GOUGE_MM into it is a gouge. The part
// is a tessellation sampled once per cell, so smaller differences are the sampling's, not the
// program's.
export const ON_SIZE_MM = 0.05;
export const GOUGE_MM = 0.1;
const SCALE_MM = 2;

// The height of a tool's cutting surface above its tip, at distance d from its axis, or
// Infinity outside it.
function profileOf(tool) {
  const r = (tool?.diameter || 3) / 2;
  const type = tool?.type || "end_mill";
  if (type === "drill") {
    const half = ((tool.point_angle || 118) / 2) * Math.PI / 180;
    const k = 1 / Math.tan(half);
    return { r, at: (d) => (d > r ? Infinity : d * k) };
  }
  if (type === "chamfer_mill") {
    const half = ((tool.angle || 90) / 2) * Math.PI / 180;
    const tip = (tool.tip_diameter || 0) / 2, k = 1 / Math.tan(half);
    return { r, at: (d) => (d > r ? Infinity : d <= tip ? 0 : (d - tip) * k) };
  }
  if (type === "ball_mill" || tool?.ball) {
    return { r, at: (d) => (d > r ? Infinity : r - Math.sqrt(r * r - d * d)) };
  }
  const cr = Math.min(tool?.corner_radius || 0, r);
  if (cr > 0) {
    const flat = r - cr;
    return { r, at: (d) => (d > r ? Infinity : d <= flat ? 0 : cr - Math.sqrt(cr * cr - (d - flat) ** 2)) };
  }
  return { r, at: (d) => (d > r ? Infinity : 0) };
}

const tmpTop = new THREE.Color(), tmpBot = new THREE.Color();

export class StockSim {
  // box: model-space stock {min:[x,y,z], max:[x,y,z]}; colors: op id -> css colour
  // headless: no mesh, for scanning the whole program away from the view.
  constructor(box, colors, { headless = false } = {}) {
    const [x0, y0, z0] = box.min, [x1, y1, z1] = box.max;
    const area = (x1 - x0) * (y1 - y0);
    this.cell = Math.max(0.08, Math.sqrt(area / TARGET_CELLS));
    this.nx = Math.max(2, Math.ceil((x1 - x0) / this.cell) + 1);
    this.ny = Math.max(2, Math.ceil((y1 - y0) / this.cell) + 1);
    this.cell = Math.max((x1 - x0) / (this.nx - 1), (y1 - y0) / (this.ny - 1));
    this.x0 = x0; this.y0 = y0; this.z0 = z0; this.z1 = z1;
    const n = this.nx * this.ny;
    this.n = n;
    this.top = new Float32Array(n);
    this.bot = new Float32Array(n);
    this.topOp = new Int16Array(n);
    this.botOp = new Int16Array(n);
    this.opColors = [STOCK];
    this.opIndex = new Map();
    for (const [id, css] of colors) {
      this.opIndex.set(id, this.opColors.length);
      // Lift dark op colours so cut faces read against the stock.
      this.opColors.push(new THREE.Color(css).lerp(new THREE.Color("#ffffff"), 0.15));
    }
    this.profiles = new Map();
    this.colorMode = "op";
    this.target = null;
    if (!headless) this.build();
    this.reset();
  }

  reset() {
    this.top.fill(this.z1);
    this.bot.fill(this.z0);
    this.topOp.fill(0);
    this.botOp.fill(0);
    this.applied = 0;
    this.skippedSide = false;
    this.gouge = 0;
    this.gougeCells = 0;
    this.dirty = true;
  }

  // The finished part, from its tessellation (model coordinates, like the stock): per cell the
  // highest and lowest point of the part above it, and whether the part is there at all. Walls
  // are left out; they have no height to give.
  setTarget(positions, indices) {
    const { nx, ny, n, cell, x0, y0 } = this;
    const top = new Float32Array(n).fill(-Infinity), bot = new Float32Array(n).fill(Infinity);
    for (let t = 0; t < indices.length; t += 3) {
      const a = 3 * indices[t], b = 3 * indices[t + 1], c = 3 * indices[t + 2];
      const ax = positions[a], ay = positions[a + 1], az = positions[a + 2];
      const bx = positions[b], by = positions[b + 1], bz = positions[b + 2];
      const cx = positions[c], cy = positions[c + 1], cz = positions[c + 2];
      const area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
      const nlen = Math.hypot(
        (by - ay) * (cz - az) - (bz - az) * (cy - ay),
        (bz - az) * (cx - ax) - (bx - ax) * (cz - az),
        area,
      );
      if (!nlen || Math.abs(area) / nlen < 0.02) continue;
      const i0 = Math.max(0, Math.ceil((Math.min(ax, bx, cx) - x0) / cell - 1e-6));
      const i1 = Math.min(nx - 1, Math.floor((Math.max(ax, bx, cx) - x0) / cell + 1e-6));
      const j0 = Math.max(0, Math.ceil((Math.min(ay, by, cy) - y0) / cell - 1e-6));
      const j1 = Math.min(ny - 1, Math.floor((Math.max(ay, by, cy) - y0) / cell + 1e-6));
      const eps = 1e-6 * Math.abs(area);
      for (let j = j0; j <= j1; j++) {
        const y = y0 + j * cell;
        for (let i = i0; i <= i1; i++) {
          const x = x0 + i * cell;
          // Barycentric weights, signed by the triangle's winding.
          const w0 = ((bx - x) * (cy - y) - (cx - x) * (by - y)) / area;
          const w1 = ((cx - x) * (ay - y) - (ax - x) * (cy - y)) / area;
          const w2 = 1 - w0 - w1;
          if (w0 < -eps || w1 < -eps || w2 < -eps) continue;
          const z = w0 * az + w1 * bz + w2 * cz;
          const k = j * nx + i;
          if (z > top[k]) top[k] = z;
          if (z < bot[k]) bot[k] = z;
        }
      }
    }
    // 0 outside the part, 1 near a wall (uncertain), 2 inside. A wall is where the part ends or
    // steps: its tessellation cuts corners off round walls, so the cells within a few tenths of
    // a mm of one may belong to either side.
    const inside = new Uint8Array(n);
    for (let k = 0; k < n; k++) if (top[k] > -Infinity) inside[k] = 2;
    const step = Math.max(0.5, 3 * cell);
    const wall = new Uint8Array(n);
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        const k = j * nx + i;
        if (!inside[k]) continue;
        if (i === 0 || j === 0 || i === nx - 1 || j === ny - 1) { wall[k] = 1; continue; }
        for (const m of [k - 1, k + 1, k - nx, k + nx]) {
          if (!inside[m] || Math.abs(top[m] - top[k]) > step || Math.abs(bot[m] - bot[k]) > step) { wall[k] = 1; break; }
        }
      }
    }
    const reach = Math.max(2, Math.ceil(0.4 / cell));
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        if (!wall[j * nx + i]) continue;
        for (let jj = Math.max(0, j - reach); jj <= Math.min(ny - 1, j + reach); jj++) {
          for (let ii = Math.max(0, i - reach); ii <= Math.min(nx - 1, i + reach); ii++) {
            const m = jj * nx + ii;
            if (inside[m] === 2) inside[m] = 1;
          }
        }
      }
    }
    this.target = { top, bot, inside };
    this.dirty = true;
  }

  build() {
    const { nx, ny, n } = this;
    // top grid, bottom grid
    const positions = new Float32Array(2 * n * 3);
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        const c = j * nx + i, x = this.x0 + i * this.cell, y = this.y0 + j * this.cell;
        positions.set([x, y, 0], 3 * c);
        positions.set([x, y, 0], 3 * (n + c));
      }
    }
    const quads = (nx - 1) * (ny - 1);
    const edgeQuads = 2 * (nx - 1) + 2 * (ny - 1);
    const index = new Uint32Array((2 * quads + edgeQuads) * 6);
    let k = 0;
    const quad = (a, b, c, d) => { index[k++] = a; index[k++] = b; index[k++] = c; index[k++] = a; index[k++] = c; index[k++] = d; };
    for (let j = 0; j < ny - 1; j++) {
      for (let i = 0; i < nx - 1; i++) {
        const a = j * nx + i, b = a + 1, c = a + nx + 1, d = a + nx;
        quad(a, b, c, d);
        quad(n + a, n + d, n + c, n + b);
      }
    }
    // Skirts: the stock's four sides, between the top and bottom rows of the edge cells.
    for (let i = 0; i < nx - 1; i++) {
      quad(i, n + i, n + i + 1, i + 1);
      const a = (ny - 1) * nx + i;
      quad(a + 1, n + a + 1, n + a, a);
    }
    for (let j = 0; j < ny - 1; j++) {
      const a = j * nx, b = a + nx;
      quad(b, n + b, n + a, a);
      const c = a + nx - 1, d = c + nx;
      quad(c, n + c, n + d, d);
    }
    this.geometry = new THREE.BufferGeometry();
    this.position = new THREE.BufferAttribute(positions, 3);
    this.color = new THREE.BufferAttribute(new Float32Array(2 * n * 4), 4);
    this.geometry.setAttribute("position", this.position);
    this.geometry.setAttribute("color", this.color);
    this.geometry.setIndex(new THREE.BufferAttribute(index, 1));
    this.geometry.boundingSphere = new THREE.Sphere(
      new THREE.Vector3(this.x0 + (nx - 1) * this.cell / 2, this.y0 + (ny - 1) * this.cell / 2, (this.z0 + this.z1) / 2),
      Math.hypot((nx - 1) * this.cell, (ny - 1) * this.cell, this.z1 - this.z0),
    );
    this.mesh = new THREE.Mesh(this.geometry, new THREE.MeshLambertMaterial({
      vertexColors: true, flatShading: true, side: THREE.DoubleSide, alphaTest: 0.5,
    }));
    this.mesh.frustumCulled = false;
  }

  profile(tool) {
    const key = tool || null;
    if (!this.profiles.has(key)) this.profiles.set(key, profileOf(tool));
    return this.profiles.get(key);
  }

  // Cut one straight move a -> b (model coordinates) with the tool pointing along up.
  cut(a, b, tool, up, opId) {
    const s = up[2] > 0.5 ? 1 : up[2] < -0.5 ? -1 : 0;
    if (!s) { this.skippedSide = true; return; }
    const prof = this.profile(tool), R = prof.r;
    const op = this.opIndex.get(opId) || 0;
    const { nx, ny, cell, x0, y0 } = this;
    // Long ramps and helices are split so the tip's height follows the move.
    const dz = b[2] - a[2], lxy = Math.hypot(b[0] - a[0], b[1] - a[1]);
    const pieces = lxy > 1e-9 ? Math.max(1, Math.min(64, Math.ceil(Math.abs(dz) / (0.5 * cell)))) : 1;
    for (let p = 0; p < pieces; p++) {
      const t0 = p / pieces, t1 = (p + 1) / pieces;
      const ax = a[0] + (b[0] - a[0]) * t0, ay = a[1] + (b[1] - a[1]) * t0, az = a[2] + dz * t0;
      const bx = a[0] + (b[0] - a[0]) * t1, by = a[1] + (b[1] - a[1]) * t1, bz = a[2] + dz * t1;
      // Deepest point of this piece, toward the stock.
      const z = s > 0 ? Math.min(az, bz) : Math.max(az, bz);
      if (s > 0 && z >= this.z1) continue;
      if (s < 0 && z <= this.z0) continue;
      const i0 = Math.max(0, Math.floor((Math.min(ax, bx) - R - x0) / cell));
      const i1 = Math.min(nx - 1, Math.ceil((Math.max(ax, bx) + R - x0) / cell));
      const j0 = Math.max(0, Math.floor((Math.min(ay, by) - R - y0) / cell));
      const j1 = Math.min(ny - 1, Math.ceil((Math.max(ay, by) + R - y0) / cell));
      const ex = bx - ax, ey = by - ay, ll = ex * ex + ey * ey;
      const tg = this.target;
      for (let j = j0; j <= j1; j++) {
        const y = y0 + j * cell;
        for (let i = i0; i <= i1; i++) {
          const x = x0 + i * cell;
          let t = ll > 0 ? ((x - ax) * ex + (y - ay) * ey) / ll : 0;
          t = t < 0 ? 0 : t > 1 ? 1 : t;
          const d = Math.hypot(x - ax - ex * t, y - ay - ey * t);
          if (d > R) continue;
          const h = prof.at(d);
          const c = j * nx + i;
          if (s > 0) {
            const zz = z + h;
            if (zz < this.top[c]) {
              this.top[c] = zz; this.topOp[c] = op;
              if (tg && tg.inside[c] === 2 && zz < tg.top[c] - GOUGE_MM) this.gouged(tg.top[c] - zz);
            }
          } else {
            const zz = z - h;
            if (zz > this.bot[c]) {
              this.bot[c] = zz; this.botOp[c] = op;
              if (tg && tg.inside[c] === 2 && zz > tg.bot[c] + GOUGE_MM) this.gouged(zz - tg.bot[c]);
            }
          }
        }
      }
    }
    this.dirty = true;
  }

  gouged(depth) {
    this.gougeCells++;
    if (depth > this.gouge) this.gouge = depth;
  }

  // How deep a rapid a -> b would go into the stock left now, in mm, or 0. The tool is its tip
  // and everything above it along up.
  intrudes(a, b, tool, up) {
    const s = up[2] > 0.5 ? 1 : up[2] < -0.5 ? -1 : 0;
    if (!s) return 0;
    const prof = this.profile(tool), R = prof.r;
    const { nx, ny, cell, x0, y0 } = this;
    const i0 = Math.max(0, Math.floor((Math.min(a[0], b[0]) - R - x0) / cell));
    const i1 = Math.min(nx - 1, Math.ceil((Math.max(a[0], b[0]) + R - x0) / cell));
    const j0 = Math.max(0, Math.floor((Math.min(a[1], b[1]) - R - y0) / cell));
    const j1 = Math.min(ny - 1, Math.ceil((Math.max(a[1], b[1]) + R - y0) / cell));
    const ex = b[0] - a[0], ey = b[1] - a[1], ll = ex * ex + ey * ey;
    const plunge = ll < 1e-12;
    let worst = 0;
    for (let j = j0; j <= j1; j++) {
      const y = y0 + j * cell;
      for (let i = i0; i <= i1; i++) {
        const x = x0 + i * cell;
        let t = ll > 0 ? ((x - a[0]) * ex + (y - a[1]) * ey) / ll : 0;
        t = t < 0 ? 0 : t > 1 ? 1 : t;
        const d = Math.hypot(x - a[0] - ex * t, y - a[1] - ey * t);
        if (d > R) continue;
        const c = j * nx + i;
        if (this.top[c] - this.bot[c] <= 1e-3) continue;
        const z = plunge ? (s > 0 ? Math.min(a[2], b[2]) : Math.max(a[2], b[2])) : a[2] + (b[2] - a[2]) * t;
        const depth = s > 0 ? this.top[c] - (z + prof.at(d)) : (z - prof.at(d)) - this.bot[c];
        if (depth > worst) worst = depth;
      }
    }
    return worst;
  }

  // Bring the stock to segment i, fraction f of the way along it.
  seek(model, i, f) {
    if (i < this.applied) this.reset();
    const p = model.positions;
    const segs = model.segments;
    for (let k = this.applied; k < i; k++) this.cutSegment(segs[k], p, k, 1);
    this.applied = Math.max(this.applied, i);
    if (i >= 0 && i < segs.length && f > 0) this.cutSegment(segs[i], p, i, f);
  }

  cutSegment(s, p, k, f) {
    if (!s || s.rapid) return;
    const at = 6 * k;
    const a = [p[at], p[at + 1], p[at + 2]];
    const b = [a[0] + (p[at + 3] - a[0]) * f, a[1] + (p[at + 4] - a[1]) * f, a[2] + (p[at + 5] - a[2]) * f];
    this.cut(a, b, s.tool, s.setup.rotation[2], s.op);
  }

  // Push the fields to the GPU.
  update() {
    if (!this.dirty) return;
    this.dirty = false;
    const { n } = this, pos = this.position.array, col = this.color.array;
    for (let c = 0; c < n; c++) {
      const alive = this.top[c] - this.bot[c] > 1e-3;
      pos[3 * c + 2] = this.top[c];
      pos[3 * (n + c) + 2] = this.bot[c];
      let ct, cb;
      if (this.colorMode === "left" && this.target) {
        ct = this.leftColor(c, true, tmpTop);
        cb = this.leftColor(c, false, tmpBot);
      } else {
        ct = this.opColors[this.topOp[c]] || STOCK;
        cb = this.opColors[this.botOp[c]] || STOCK;
      }
      const a = alive ? 1 : 0;
      col[4 * c] = ct.r; col[4 * c + 1] = ct.g; col[4 * c + 2] = ct.b; col[4 * c + 3] = a;
      const o = 4 * (n + c);
      col[o] = cb.r; col[o + 1] = cb.g; col[o + 2] = cb.b; col[o + 3] = a;
    }
    this.position.needsUpdate = true;
    this.color.needsUpdate = true;
  }

  // What's left of the stock at a cell's top or bottom against the part: on size, stock left
  // (the more, the deeper the blue), gouged, or stock where no part is (to be cut away).
  leftColor(c, top, out) {
    const tg = this.target, inside = tg.inside[c];
    if (!inside) return out.copy(this.top[c] - this.bot[c] > 1e-3 ? LEFT_THIN : SCRAP).lerp(LEFT_THICK, Math.min(1, (this.top[c] - this.bot[c]) / SCALE_MM));
    const left = top ? this.top[c] - tg.top[c] : tg.bot[c] - this.bot[c];
    if (left < -GOUGE_MM && inside === 2) return out.copy(GOUGE);
    if (left <= ON_SIZE_MM) return out.copy(ON_SIZE);
    return out.copy(LEFT_THIN).lerp(LEFT_THICK, Math.min(1, left / SCALE_MM));
  }

  // Over the part's footprint, for its top and its bottom: the share of cells on size, with
  // stock left and cut into, and the most left and the deepest cut.
  tally() {
    const tg = this.target;
    if (!tg) return null;
    const side = () => ({ size: 0, left: 0, gouged: 0, most: 0, worst: 0 });
    const out = { top: side(), bottom: side() };
    for (let c = 0; c < this.n; c++) {
      if (tg.inside[c] !== 2 || this.top[c] - this.bot[c] <= 1e-3) continue;
      for (const [t, d] of [[out.top, this.top[c] - tg.top[c]], [out.bottom, tg.bot[c] - this.bot[c]]]) {
        if (d < -GOUGE_MM) { t.gouged++; t.worst = Math.max(t.worst, -d); }
        else if (d <= ON_SIZE_MM) t.size++;
        else { t.left++; t.most = Math.max(t.most, d); }
      }
    }
    for (const t of [out.top, out.bottom]) {
      const all = t.size + t.left + t.gouged || 1;
      t.size /= all; t.left /= all; t.gouged /= all;
    }
    return out;
  }

  dispose() {
    if (!this.geometry) return;
    this.geometry.dispose();
    this.mesh.material.dispose();
  }
}
