// Snap points for picking a setup's zero: the corners, edge middles, face
// centres and middle of the stock box and the model box, in the setup's own
// frame. Each snap carries the origin that puts the zero there, said the way
// the setup's origin is written (an end or the middle of each axis, measured
// from the stock or the part), so the zero follows the box if it changes.

const ENDS = ['min', 'center', 'max'];
const Z_WORDS = {max:'top', center:'middle', min:'bottom'};
const Z_ORIGIN = {max:'top', center:'center', min:'bottom'};
const BOX_WORDS = {stock:'Stock', part:'Model'};

// Where on its face a snap sits, in words: "front-left corner", "front edge
// middle", "centre".
function placeWords(x, y) {
  const fb = {min:'front', max:'back'}[y];
  const lr = {min:'left', max:'right'}[x];
  if (fb && lr) return `${fb}-${lr} corner`;
  if (fb || lr) return `${fb ?? lr} edge middle`;
  return 'centre';
}

// The kind of snap a point is: a corner of the box, the middle of one of its
// edges, the centre of one of its faces, or the middle of the box.
function kindOf(ends) {
  const middles = ends.filter((e) => e === 'center').length;
  return ['corner', 'edgeMid', 'faceCentre', 'boxCentre'][middles];
}

// Every snap of one box ({min, max} in the setup frame), measured from `ref`
// ('stock' or 'part'). With `middle` false, the snaps at mid-height are left
// out (for a server that cannot zero there).
export function boxSnaps(box, ref, {middle = true} = {}) {
  if (!box?.min || !box?.max) return [];
  const at = (end, i) => end === 'min' ? box.min[i] : end === 'max' ? box.max[i] : (box.min[i] + box.max[i]) / 2;
  const snaps = [];
  for (const z of ['max', 'min', 'center']) {
    if (z === 'center' && !middle) continue;
    for (const y of ENDS) for (const x of ENDS) {
      const kind = kindOf([x, y, z]);
      const words = kind === 'boxCentre' ? 'middle' : `${Z_WORDS[z]}, ${placeWords(x, y)}`;
      snaps.push({point:[at(x, 0), at(y, 1), at(z, 2)], kind, ref,
        label:`${BOX_WORDS[ref]} · ${words}`,
        origin:{x, y, z:Z_ORIGIN[z], ref}});
    }
  }
  return snaps;
}

// The snaps of a setup: its stock box, then its model box.
export function setupSnaps(setup, options) {
  return [...boxSnaps(setup?.stockBounds, 'stock', options), ...boxSnaps(setup?.partBounds, 'part', options)];
}

// The snap nearest the cursor on screen, within `radius` pixels. `screen`
// holds each snap's projected {x, y, behind}. Ties go to the stronger kind
// (a corner before an edge middle before a centre), then to the stock.
const RANK = {corner:0, edgeMid:1, faceCentre:2, boxCentre:3};
export function nearestSnap(snaps, screen, cursor, radius = 14) {
  let best = null, bestScore = Infinity;
  snaps.forEach((snap, i) => {
    const p = screen[i];
    if (!p || p.behind) return;
    const d = Math.hypot(p.x - cursor.x, p.y - cursor.y);
    if (d > radius) return;
    const score = d + RANK[snap.kind] * 0.5 + (snap.ref === 'stock' ? 0 : 0.25);
    if (score < bestScore) { best = i; bestScore = score; }
  });
  return best;
}

// The setupSettings origin a snap writes. A new point starts with no shift.
export function snapOrigin(snap) {
  return {...snap.origin};
}

// Whether two origins name the same point of the same box.
export function sameOrigin(a, b) {
  if (!a || !b || a.custom || b.custom) return false;
  const z = (o) => ({stockTop:'top', partTop:'top'}[o.z] ?? o.z);
  const ref = (o) => o.ref ?? o.reference ?? (o.z === 'partTop' ? 'part' : 'stock');
  return a.x === b.x && a.y === b.y && z(a) === z(b) && ref(a) === ref(b);
}

// A setup's zero in words, from its origin as the snapshot echoes it:
// "Stock · top, front-left corner", or "Point on the part · X1 Y2 Z3".
export function originWords(origin) {
  if (!origin) return '';
  if (Array.isArray(origin.custom)) {
    const [x, y, z] = origin.custom.map((v) => +Number(v).toFixed(3));
    return `Point on the part · model X${x} Y${y} Z${z}`;
  }
  const ref = origin.ref ?? origin.reference ?? 'stock';
  const zEnd = {stockTop:'max', partTop:'max', top:'max', bottom:'min', center:'center'}[origin.z] ?? 'max';
  // Z from the other box than X and Y: say both.
  const zRef = origin.z === 'stockTop' ? 'stock' : origin.z === 'partTop' ? 'part' : ref;
  const ends = [origin.x ?? 'min', origin.y ?? 'min', zEnd];
  const words = kindOf(ends) === 'boxCentre' ? 'middle' : `${Z_WORDS[zEnd]}, ${placeWords(ends[0], ends[1])}`;
  const head = `${BOX_WORDS[ref] ?? ref} · ${words}`;
  return zRef === ref ? head : `${head}, Z at the ${BOX_WORDS[zRef].toLowerCase()} top`;
}

// The shift in words, or '' with none.
export function shiftWords(offset) {
  if (!Array.isArray(offset) || !offset.some((v) => Number(v))) return '';
  return offset.map((v, i) => Number(v) ? `${'XYZ'[i]}${Number(v) > 0 ? '+' : ''}${+Number(v).toFixed(3)}` : '').filter(Boolean).join(' ');
}

// ---------- snaps on the part ----------

const sub = (a, b) => a.map((v, i) => v - b[i]);
const dot = (a, b) => a.reduce((s, v, i) => s + v*b[i], 0);
const cross = (a, b) => [a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0]];
const dist = (a, b) => Math.hypot(...sub(a, b));

// The centre of the circle through three points, or null when they are
// (nearly) in a line.
export function circumcentre(a, b, c) {
  const ab = sub(b, a), ac = sub(c, a);
  const n = cross(ab, ac);
  const nn = dot(n, n);
  if (nn < 1e-9 * dot(ab, ab) * dot(ac, ac)) return null;
  const t = cross(n, ab).map((v) => v * dot(ac, ac));
  const u = cross(ac, n).map((v) => v * dot(ab, ab));
  return a.map((v, i) => v + (t[i] + u[i]) / (2 * nn));
}

// The point halfway along a polyline.
function halfway(points) {
  const lengths = points.slice(1).map((p, i) => dist(p, points[i]));
  let left = lengths.reduce((s, v) => s + v, 0) / 2;
  for (let i = 0; i < lengths.length; i++) {
    if (left <= lengths[i] || i === lengths.length - 1) {
      const t = lengths[i] ? Math.min(1, left / lengths[i]) : 0;
      return points[i].map((v, k) => v + (points[i + 1][k] - v) * t);
    }
    left -= lengths[i];
  }
  return points[0];
}

// An arc's centre when every point of a curved edge sits at one radius from
// it; null for a straight or freeform edge.
function arcCentre(points) {
  if (points.length < 3) return null;
  // A closed loop (a whole hole edge) starts and ends at one point; take
  // three points spread round it instead.
  const n = points.length;
  const closed = dist(points[0], points[n - 1]) < 1e-6;
  const [a, b, c] = closed ? [0, Math.floor(n / 3), Math.floor(2 * n / 3)] : [0, Math.floor(n / 2), n - 1];
  if (closed && n < 4) return null;
  const centre = circumcentre(points[a], points[b], points[c]);
  if (!centre) return null;
  const r = dist(points[0], centre);
  return points.every((p) => Math.abs(dist(p, centre) - r) <= Math.max(0.01, r * 0.01)) ? centre : null;
}

// Snaps from the part's edges (edge features with a polyline in the setup
// frame): each edge's ends and middle, and the centre of each round edge,
// named for its hole when it is one. Points that coincide are one snap,
// carrying every face its edges touch.
export function edgeSnaps(edges) {
  const out = new Map();
  const add = (point, kind, label, faces) => {
    const key = point.map((v) => Math.round(v * 1000)).join(',');
    const had = out.get(key);
    if (had) { for (const f of faces) had.faces.add(f); if (RANK_PART[kind] < RANK_PART[had.kind]) Object.assign(had, {kind, label}); return; }
    out.set(key, {point, kind, label, faces:new Set(faces), ref:'model'});
  };
  for (const edge of edges ?? []) {
    const points = edge.points;
    if (!Array.isArray(points) || points.length < 2) continue;
    const faces = edge.faces ?? [];
    add(points[0], 'corner', 'Edge end', faces);
    add(points[points.length - 1], 'corner', 'Edge end', faces);
    const centre = arcCentre(points);
    if (centre) {
      add(centre, 'boxCentre', edge.dia ? `${holeName(edge)} centre` : 'Arc centre', faces);
      if (!edge.dia) add(halfway(points), 'edgeMid', 'Arc middle', faces);
    } else add(halfway(points), 'edgeMid', 'Edge middle', faces);
  }
  return [...out.values()].map((s) => ({...s, faces:[...s.faces]}));
}
const RANK_PART = {boxCentre:0, corner:1, edgeMid:2};

// "Hole Ø20 top edge @Z-1" names the hole "Hole Ø20 top".
function holeName(edge) {
  return String(edge.name ?? 'Hole').replace(/\s*edge\b.*$/, '').replace(/@.*$/, '').trim() || `Hole Ø${edge.dia}`;
}

// The part snaps worth showing with the cursor on a face: hole and arc
// centres always, and the ends and middles of the edges round that face.
export function partSnapsNear(snaps, face) {
  return snaps.filter((s) => s.kind === 'boxCentre' && s.label !== 'Arc centre' || face != null && s.faces.includes(face));
}
