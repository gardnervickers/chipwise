// Plane geometry used by the fixture part, the demo checks and the illustrative previews.
// Loops are arrays of [x, y] in millimetres. Outer loops run counter-clockwise.

export const TAU = Math.PI * 2;
const EPS = 1e-9;

export function signedArea(loop) {
  let a = 0;
  for (let i = 0, n = loop.length; i < n; i++) {
    const [x0, y0] = loop[i], [x1, y1] = loop[(i + 1) % n];
    a += x0 * y1 - x1 * y0;
  }
  return a / 2;
}

export const ccw = (loop) => (signedArea(loop) < 0 ? [...loop].reverse() : loop);
export const cw = (loop) => (signedArea(loop) > 0 ? [...loop].reverse() : loop);

export function circle(cx, cy, r, n = 40) {
  const out = [];
  for (let i = 0; i < n; i++) out.push([cx + r * Math.cos((i / n) * TAU), cy + r * Math.sin((i / n) * TAU)]);
  return out;
}

// A rectangle of w × h centred on (cx, cy) with corner radius r, counter-clockwise.
export function roundedRect(cx, cy, w, h, r, perCorner = 8) {
  const out = [];
  const hx = w / 2 - r, hy = h / 2 - r;
  const corners = [[hx, -hy, -Math.PI / 2], [hx, hy, 0], [-hx, hy, Math.PI / 2], [-hx, -hy, Math.PI]];
  for (const [ox, oy, start] of corners) {
    if (r <= EPS) { out.push([cx + ox, cy + oy]); continue; }
    for (let i = 0; i <= perCorner; i++) {
      const a = start + (i / perCorner) * (Math.PI / 2);
      out.push([cx + ox + r * Math.cos(a), cy + oy + r * Math.sin(a)]);
    }
  }
  return out;
}

// A slot of overall length and width, its long axis at angle (radians), counter-clockwise.
export function stadium(cx, cy, length, width, angle = 0, perEnd = 12) {
  const r = width / 2, half = length / 2 - r;
  const local = [];
  for (let i = 0; i <= perEnd; i++) {
    const a = -Math.PI / 2 + (i / perEnd) * Math.PI;
    local.push([half + r * Math.cos(a), r * Math.sin(a)]);
  }
  for (let i = 0; i <= perEnd; i++) {
    const a = Math.PI / 2 + (i / perEnd) * Math.PI;
    local.push([-half + r * Math.cos(a), r * Math.sin(a)]);
  }
  const c = Math.cos(angle), s = Math.sin(angle);
  return local.map(([x, y]) => [cx + x * c - y * s, cy + x * s + y * c]);
}

export function bounds(loop) {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const [x, y] of loop) {
    if (x < x0) x0 = x; if (y < y0) y0 = y; if (x > x1) x1 = x; if (y > y1) y1 = y;
  }
  return { min: [x0, y0], max: [x1, y1] };
}

export function centroid(loop) {
  const a = signedArea(loop);
  if (Math.abs(a) < EPS) {
    const n = loop.length || 1;
    return [loop.reduce((s, p) => s + p[0], 0) / n, loop.reduce((s, p) => s + p[1], 0) / n];
  }
  let cx = 0, cy = 0;
  for (let i = 0, n = loop.length; i < n; i++) {
    const [x0, y0] = loop[i], [x1, y1] = loop[(i + 1) % n];
    const f = x0 * y1 - x1 * y0;
    cx += (x0 + x1) * f; cy += (y0 + y1) * f;
  }
  return [cx / (6 * a), cy / (6 * a)];
}

export function perimeter(loop) {
  let p = 0;
  for (let i = 0, n = loop.length; i < n; i++) {
    const [x0, y0] = loop[i], [x1, y1] = loop[(i + 1) % n];
    p += Math.hypot(x1 - x0, y1 - y0);
  }
  return p;
}

export function pointInPolygon([x, y], loop) {
  let inside = false;
  for (let i = 0, j = loop.length - 1; i < loop.length; j = i++) {
    const [xi, yi] = loop[i], [xj, yj] = loop[j];
    if ((yi > y) !== (yj > y) && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

const cross = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);

// Proper crossings only: segments that share an endpoint or merely touch do not count.
export function segmentsCross(a, b, c, d) {
  const d1 = cross(c, d, a), d2 = cross(c, d, b), d3 = cross(a, b, c), d4 = cross(a, b, d);
  return ((d1 > EPS && d2 < -EPS) || (d1 < -EPS && d2 > EPS)) && ((d3 > EPS && d4 < -EPS) || (d3 < -EPS && d4 > EPS));
}

// Pairs of non-adjacent edges [i, j] that cross, edge i running from vertex i to i + 1.
export function selfIntersections(loop) {
  const n = loop.length, out = [];
  for (let i = 0; i < n; i++) {
    for (let j = i + 2; j < n; j++) {
      if (i === 0 && j === n - 1) continue;
      if (segmentsCross(loop[i], loop[(i + 1) % n], loop[j], loop[(j + 1) % n])) out.push([i, j]);
    }
  }
  return out;
}

export function polygonsOverlap(a, b) {
  if (a.some((p) => pointInPolygon(p, b)) || b.some((p) => pointInPolygon(p, a))) return true;
  for (let i = 0; i < a.length; i++) {
    for (let j = 0; j < b.length; j++) {
      if (segmentsCross(a[i], a[(i + 1) % a.length], b[j], b[(j + 1) % b.length])) return true;
    }
  }
  return false;
}

export function distanceToSegment(p, a, b) {
  const dx = b[0] - a[0], dy = b[1] - a[1];
  const len2 = dx * dx + dy * dy;
  const t = len2 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2)) : 0;
  return Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy);
}

// The x intervals where the horizontal line at y is inside the loops (even-odd rule).
export function scanIntervals(loops, y) {
  const xs = [];
  for (const loop of loops) {
    for (let i = 0, n = loop.length; i < n; i++) {
      const [x0, y0] = loop[i], [x1, y1] = loop[(i + 1) % n];
      if ((y0 > y) !== (y1 > y)) xs.push(x0 + ((y - y0) / (y1 - y0)) * (x1 - x0));
    }
  }
  xs.sort((p, q) => p - q);
  const out = [];
  for (let i = 0; i + 1 < xs.length; i += 2) out.push([xs[i], xs[i + 1]]);
  return out;
}

export function subtractIntervals(intervals, cuts) {
  let out = intervals;
  for (const [c0, c1] of cuts) {
    const next = [];
    for (const [a, b] of out) {
      if (c1 <= a || c0 >= b) { next.push([a, b]); continue; }
      if (c0 > a) next.push([a, c0]);
      if (c1 < b) next.push([c1, b]);
    }
    out = next;
  }
  return out;
}

// The widest circle that fits a loop, estimated on a grid: enough to compare a tool with a
// region drawn by hand. Returns its diameter.
export function inscribedDiameter(loop, samples = 48) {
  const { min, max } = bounds(loop);
  let best = 0;
  for (let i = 1; i < samples; i++) {
    for (let j = 1; j < samples; j++) {
      const p = [min[0] + ((max[0] - min[0]) * i) / samples, min[1] + ((max[1] - min[1]) * j) / samples];
      if (!pointInPolygon(p, loop)) continue;
      let d = Infinity;
      for (let k = 0; k < loop.length; k++) d = Math.min(d, distanceToSegment(p, loop[k], loop[(k + 1) % loop.length]));
      best = Math.max(best, d);
    }
  }
  return 2 * best;
}

export const round = (v, step = 0.001) => Math.round(v / step) * step;
