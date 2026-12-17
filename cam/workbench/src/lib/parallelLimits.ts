import { toModel, toWork } from '../../contracts/items.js';

type Point = [number, number, number];
type XY = [number, number];
type Frame = {rotation: Point[]; originModel: Point};
type Stock = {min: Point; max: Point};
type Line = {point: XY; normal: XY};

const dot = ([a, b]: XY, [x, y]: XY) => a * x + b * y;
const unit = ([x, y]: XY): XY => {
  const length = Math.hypot(x, y);
  return [x / length, y / length];
};

// Catalog features use the setup frame even when this toolpath is indexed.
export function limitLine(feature: any, setup: Frame, chart: Frame): Line | string {
  const point = (p: Point): Point => toWork(chart, toModel(setup, p));
  const vec = (v: Point): Point => toWork({rotation:chart.rotation}, toModel({rotation:setup.rotation}, v));
  if (feature?.shape === 'plane' && feature.planePoint && feature.normal) {
    const [x, y, z] = vec(feature.normal);
    if (Math.abs(z) > 1e-6) return 'Pick a face parallel to the tool axis at this index.';
    const [u, v] = point(feature.planePoint);
    return {point:[u, v], normal:unit([x, y])};
  }
  if (feature?.points?.length > 1) {
    const [a, b, c] = feature.points[0];
    const [x, y, z] = feature.points.at(-1);
    const [dx, dy, dz] = [x - a, y - b, z - c];
    const length = Math.hypot(dx, dy, dz);
    if (length <= 1e-6 || feature.points.some(([i, j, k]: Point) =>
      Math.hypot((j - b) * dz - (k - c) * dy, (k - c) * dx - (i - a) * dz, (i - a) * dy - (j - b) * dx) / length > 0.0002)) {
      return 'Pick a straight edge for the limit.';
    }
    const [u, v] = vec([dx / length, dy / length, dz / length]);
    if (Math.hypot(u, v) <= 1e-6) return 'This edge projects to a point at this index.';
    const [px, py] = point([a, b, c]);
    return {point:[px, py], normal:unit([-v, u])};
  }
  return 'Pick a planar face or a straight edge.';
}

export function limitPair(first: Line, second: Line): [number, number] | string {
  const [x, y] = first.normal;
  const [u, v] = second.normal;
  if (Math.abs(x * v - y * u) > 1e-6) return 'The two limits must be parallel in the operation plane.';
  const sides = [dot(first.normal, first.point), dot(first.normal, second.point)].sort((a, b) => a - b);
  if (sides[1] - sides[0] <= 1e-6) return 'The two limits lie on the same line.';
  return [sides[0], sides[1]];
}

// Draw the authored lines and the legal cutter-center band across stock.
// The planner extends the ends into air, so the overlay leaves them open.
export function limitOverlay(first: Line, second: Line | null, stock: Stock,
  mode: string, offset: number, radius: number) {
  const [nx, ny] = first.normal;
  const tangent: XY = [-ny, nx];
  const ends = [stock.min[0], stock.max[0]].flatMap(x =>
    [stock.min[1], stock.max[1]].map(y => dot(tangent, [x, y])));
  const end = (value: number, t: number): Point => [nx * value - ny * t, ny * value + nx * t, stock.max[2]];
  const line = (value: number) => [end(value, Math.min(...ends)), end(value, Math.max(...ends))];
  const sides = second ? limitPair(first, second) : [dot(first.normal, first.point)];
  if (typeof sides === 'string') return null;
  const lines = sides.map(line);
  const delta = mode === 'inside' ? -radius - offset : mode === 'overhang' ? radius + offset : offset;
  const centers = sides.length === 2 && sides[0] - delta < sides[1] + delta
    ? [line(sides[0] - delta), line(sides[1] + delta)] : [];
  const corners = centers.length ? [centers[0][0], centers[0][1], centers[1][1], centers[1][0]] : [];
  return {lines, centers, corners};
}
