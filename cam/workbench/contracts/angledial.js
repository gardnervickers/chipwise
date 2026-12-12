// Single-A ring geometry in the zero-angle setup frame.
const RAD = Math.PI / 180;
const Z = [0, 0, 1];
const dot = (a, b) => a.reduce((sum, v, i) => sum + v * b[i], 0);
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const sub = (a, b) => a.map((v, i) => v - b[i]);
const scale = (a, k) => a.map((v) => v * k);

export function dialGeometry(physical, bounds, faces) {
  const n = physical.direction;
  const axial = dot(n, Z);
  const radial = sub(Z, scale(n, axial));
  const length = Math.hypot(...radial);
  // An A axis parallel to the spindle cannot change its direction.
  if (length < 1e-6) return null;
  const u = scale(radial, 1 / length);
  const v = scale(cross(n, u), physical.sign * (physical.table ? -1 : 1));
  const middle = bounds.min.map((lo, i) => (lo + bounds.max[i]) / 2);
  const center = physical.point.map((value, i) => value + n[i] * dot(sub(middle, physical.point), n));
  let radius = 0;
  for (const x of [bounds.min[0], bounds.max[0]]) {
    for (const y of [bounds.min[1], bounds.max[1]]) {
      for (const z of [bounds.min[2], bounds.max[2]]) {
        const offset = sub([x, y, z], center);
        radius = Math.max(radius, Math.hypot(dot(offset, u), dot(offset, v)));
      }
    }
  }
  const stops = [0, 90, 180, 270];
  const flats = [];
  for (const {id, normal} of faces) {
    if (normal && Math.abs(Math.hypot(...normal) - 1) < 1e-6 && Math.abs(dot(normal, n) - axial) < 1e-6) {
      const angle = (360 + Math.atan2(dot(normal, v), dot(normal, u)) / RAD) % 360;
      stops.push(angle);
      flats.push({id, angle});
    }
  }
  return {...physical, center, radius:Math.max(5, radius * 1.12), u, v, stops, flats, axial, length};
}

const radialAt = ({u, v}, angle) => u.map((x, i) => x * Math.cos(angle * RAD) + v[i] * Math.sin(angle * RAD));

export function ringPoint(dial, angle, radius = dial.radius) {
  const direction = radialAt(dial, angle);
  return dial.center.map((x, i) => x + radius * direction[i]);
}

export function dialAxis(dial, angle) {
  const radial = radialAt(dial, angle);
  return radial.map((x, i) => dial.length * x + dial.axial * dial.direction[i]);
}

export function ringAngle(dial, point) {
  const d = sub(point, dial.center);
  return Math.atan2(dot(d, dial.v), dot(d, dial.u)) / RAD;
}

export function nearTurn(angle, previous) {
  return angle + 360 * Math.round((previous - angle) / 360);
}

export function snapAngle(dial, angle, free) {
  if (!free) {
    let change = 5;
    let snapped = angle;
    for (const stop of dial.stops) {
      const next = nearTurn(stop, angle);
      if (Math.abs(next - angle) < change) {
        change = Math.abs(next - angle);
        snapped = next;
      }
    }
    if (change < 5) return snapped;
  }
  return Math.round(angle * 10) / 10;
}

export function reachableAt(travel, angle) {
  if (!travel) return true;
  const [min, max] = travel;
  return angle + 360 * Math.ceil((min - angle) / 360) <= max + 1e-8;
}

export function blockedArcs(travel) {
  if (!travel || travel[1] - travel[0] >= 360) return [];
  const end = ((travel[1] % 360) + 360) % 360;
  return [[end, end + 360 - (travel[1] - travel[0])]];
}
