// Remaining stock geometry from the native conservative height-interval display grid (SETUP mm).
// This only draws what the archive returned; it computes no removal.
//
//   solid  every source cell in a display block holds material from the stock floor up to the
//          block's LOWER bound, so that column is drawn opaque.
//   band   material may reach up to the block's UPPER bound; lower..upper is drawn as a
//          translucent band (uncertainty), never as certain material.
//   empty  a block whose upper bound is at the native stock floor produces no geometry.
//
// Grid order is y-major with x fastest (index = y * dx + x); cell extents come from cellEdgesX/Y,
// which need not be equal widths.
export function stockMesh(stock, { epsilon = 1e-6 } = {}) {
  const [dx, dy] = stock.dimensions;
  const floor = stock.min[2];
  const ex = stock.cellEdgesX, ey = stock.cellEdgesY;
  const lower = stock.lowerHeights, upper = stock.heights;
  const empty = (i) => !(upper[i] > floor + epsilon);
  const solidTop = (x, y) => {
    if (x < 0 || y < 0 || x >= dx || y >= dy) return floor;
    const i = y * dx + x;
    return empty(i) ? floor : Math.max(lower[i], floor);
  };
  const bandTop = (x, y) => {
    if (x < 0 || y < 0 || x >= dx || y >= dy) return floor;
    const i = y * dx + x;
    return empty(i) ? floor : upper[i];
  };
  const solid = [], solidNormals = [], band = [], bandNormals = [];
  let emptyColumns = 0, solidColumns = 0, bandColumns = 0;
  const quad = (out, normals, a, b, c, d, n) => {
    out.push(a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2], a[0], a[1], a[2], c[0], c[1], c[2], d[0], d[1], d[2]);
    for (let k = 0; k < 6; k++) normals.push(n[0], n[1], n[2]);
  };
  // Vertical faces where this column rises above its neighbour, from `from(neighbour)` to `top`.
  const sides = (out, normals, x, y, bottom, top, neighbourTop) => {
    const x0 = ex[x], x1 = ex[x + 1], y0 = ey[y], y1 = ey[y + 1];
    for (const [nx, ny, n, a, b] of [
      [x - 1, y, [-1, 0, 0], [x0, y1], [x0, y0]], [x + 1, y, [1, 0, 0], [x1, y0], [x1, y1]],
      [x, y - 1, [0, -1, 0], [x0, y0], [x1, y0]], [x, y + 1, [0, 1, 0], [x1, y1], [x0, y1]],
    ]) {
      const z0 = Math.max(bottom, neighbourTop(nx, ny));
      if (top > z0 + epsilon) quad(out, normals, [a[0], a[1], z0], [b[0], b[1], z0], [b[0], b[1], top], [a[0], a[1], top], n);
    }
  };
  for (let y = 0; y < dy; y++) {
    for (let x = 0; x < dx; x++) {
      const i = y * dx + x;
      if (empty(i)) { emptyColumns++; continue; }
      const lo = Math.max(lower[i], floor), up = upper[i];
      const x0 = ex[x], x1 = ex[x + 1], y0 = ey[y], y1 = ey[y + 1];
      if (lo > floor + epsilon) {
        solidColumns++;
        quad(solid, solidNormals, [x0, y0, lo], [x1, y0, lo], [x1, y1, lo], [x0, y1, lo], [0, 0, 1]);
        sides(solid, solidNormals, x, y, floor, lo, solidTop);
      }
      if (up > lo + epsilon) {
        bandColumns++;
        quad(band, bandNormals, [x0, y0, up], [x1, y0, up], [x1, y1, up], [x0, y1, up], [0, 0, 1]);
        sides(band, bandNormals, x, y, lo, up, bandTop);
      }
    }
  }
  return { solid: new Float32Array(solid), solidNormals: new Float32Array(solidNormals),
    band: new Float32Array(band), bandNormals: new Float32Array(bandNormals),
    emptyColumns, solidColumns, bandColumns, columns: dx * dy, floor };
}
