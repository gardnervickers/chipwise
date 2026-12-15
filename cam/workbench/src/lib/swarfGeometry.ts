import type { Chain } from './geometryEdit.ts';

export type RailPoint = [number, number, number];
export interface StationPair {lower: RailPoint, upper: RailPoint}

// Fractions are an editing convenience. Save the resulting part point so
// a different tessellation, edge split or canonical start can be resolved.
export function pointOnRail(rail: RailPoint[], fraction: number): RailPoint | null {
  if (rail.length < 2 || !Number.isFinite(fraction) || fraction < 0 || fraction > 1) return null;
  const lengths = rail.slice(1).map((b, i) => Math.hypot(...b.map((v, j) => v - rail[i][j])));
  const total = lengths.reduce((sum, len) => sum + len, 0);
  if (!Number.isFinite(total) || total <= 0) return null;
  if (fraction === 1) return rail.at(-1)!;
  let remaining = fraction * total;
  for (const [i, length] of lengths.entries()) {
    if (length > 0 && remaining <= length) {
      return rail[i].map((a, j) => a + (rail[i + 1][j] - a) * remaining / length) as RailPoint;
    }
    remaining -= length;
  }
  return rail.at(-1)!;
}

export function sameSwarfRails(current: Chain[], resolved: Chain[]) {
  return current.length === 2 && resolved.length === 2 && current.every((c, i) => {
    const r = resolved[i];
    return c.closed === r.closed && Boolean(c.reversed) === Boolean(r.reversed)
      && c.edges.length === r.edges.length && c.edges.every((e, n) => e === r.edges[n]);
  });
}

export function swapSwarfRails(targets: any, chains: Chain[]) {
  const next = {...targets, chains:[chains[1], chains[0]]};
  if (next.swarf?.mode === 'manual') {
    next.swarf = {...next.swarf, pairs:next.swarf.pairs.map(({lower, upper}: StationPair) => ({lower:upper, upper:lower}))};
  }
  return next;
}
