// What a toolpath cuts, as the chips of its Cut list. Pure, so the node
// tests can check that every chip can be taken away.
import { picksOf } from '../../contracts/picks.js';
import { template } from './format.ts';

export function featureLabel(manifest: any, feature: any) {
  const kind = manifest.feature(feature.kind);
  return {name:feature.name || kind.label, dims:template(kind.dimensions, feature)};
}

export interface CutChip {name: string, base: string, entries: [string, string][], ids: string[]}

// One chip per pick. Picks of one kind and size share a chip: two Ø6
// holes, not a Ø6 and a Ø20 as "Hole ×2". `entries` are the target entries
// the chip's × takes away (contracts/picks.js withoutEntries).
export function cutChips(manifest: any, targets: any, features: any[] | undefined, geo: any): CutChip[] {
  if (!features) return [];
  const seen = new Map<string, any[]>();
  for (const pick of picksOf(manifest, features, targets, geo)) {
    let name = pick.label;
    if (!name && pick.feature) {
      const {name:base, dims} = featureLabel(manifest, pick.feature);
      name = dims ? `${base} ${dims}` : base;
    }
    name ??= 'Picked face';
    if (!seen.has(name)) seen.set(name, []);
    seen.get(name)!.push(pick);
  }
  return [...seen].slice(0, 12).map(([name, picks]) => ({name:picks.length > 1 ? `${name} ×${picks.length}` : name, base:name,
    entries:picks.flatMap((p: any) => p.entries), ids:picks.map((p: any) => p.first)}));
}
