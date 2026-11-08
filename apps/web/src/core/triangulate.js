// Ear clipping for a plane face with holes: the holes are bridged into the outer loop, then
// ears are cut. Quadratic, which is plenty for the few hundred vertices of the fixture part.
import { ccw, cw, segmentsCross } from "./geom2d.js";

const EPS = 1e-9;
const area2 = (a, b, c) => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);

function strictlyInside(p, a, b, c) {
  return area2(a, b, p) > EPS && area2(b, c, p) > EPS && area2(c, a, p) > EPS;
}

// Returns triangles as index triples into points, the outer loop's points first and then each
// hole's in order.
export function triangulate(outer, holes = []) {
  const points = [];
  const loopOf = (loop) => loop.map((p) => { points.push(p); return points.length - 1; });
  let ring = loopOf(ccw(outer));
  const holeRings = holes.map((h) => loopOf(cw(h)));

  // Bridge the holes from the rightmost in, each to the nearest outer vertex it can see.
  const pending = [...holeRings].sort((a, b) => maxX(points, b) - maxX(points, a));
  while (pending.length) {
    const hole = pending.shift();
    const start = hole.reduce((best, i) => (points[i][0] > points[best][0] ? i : best), hole[0]);
    const from = points[start];
    const candidates = ring.map((idx, at) => ({ idx, at, d: Math.hypot(points[idx][0] - from[0], points[idx][1] - from[1]) }))
      .sort((a, b) => a.d - b.d);
    const blocked = (to) => {
      const edges = [ring, ...pending, hole];
      for (const loop of edges) {
        for (let k = 0; k < loop.length; k++) {
          const a = points[loop[k]], b = points[loop[(k + 1) % loop.length]];
          if (segmentsCross(from, to, a, b)) return true;
        }
      }
      return false;
    };
    const target = candidates.find((c) => !blocked(points[c.idx])) || candidates[0];
    const k = hole.indexOf(start);
    const rotated = [...hole.slice(k), ...hole.slice(0, k), start];
    ring = [...ring.slice(0, target.at + 1), ...rotated, target.idx, ...ring.slice(target.at + 1)];
  }

  const tris = [];
  const v = [...ring];
  let guard = v.length * v.length + 10;
  while (v.length > 3 && guard-- > 0) {
    let clipped = false;
    for (let i = 0; i < v.length; i++) {
      const ia = v[(i + v.length - 1) % v.length], ib = v[i], ic = v[(i + 1) % v.length];
      const a = points[ia], b = points[ib], c = points[ic];
      if (area2(a, b, c) <= EPS) continue;
      let ear = true;
      for (const j of v) {
        if (j === ia || j === ib || j === ic) continue;
        const p = points[j];
        if (same(p, a) || same(p, b) || same(p, c)) continue;
        if (strictlyInside(p, a, b, c)) { ear = false; break; }
      }
      if (!ear) continue;
      tris.push([ia, ib, ic]);
      v.splice(i, 1);
      clipped = true;
      break;
    }
    if (!clipped) {
      // Only degenerate (collinear) vertices are left: drop one and carry on.
      const i = v.findIndex((_, k) => Math.abs(area2(points[v[(k + v.length - 1) % v.length]], points[v[k]], points[v[(k + 1) % v.length]])) <= EPS);
      v.splice(i >= 0 ? i : 0, 1);
    }
  }
  if (v.length === 3 && area2(points[v[0]], points[v[1]], points[v[2]]) > EPS) tris.push([v[0], v[1], v[2]]);
  return { points, triangles: tris };
}

const same = (p, q) => Math.abs(p[0] - q[0]) < EPS && Math.abs(p[1] - q[1]) < EPS;
const maxX = (points, loop) => Math.max(...loop.map((i) => points[i][0]));
