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
