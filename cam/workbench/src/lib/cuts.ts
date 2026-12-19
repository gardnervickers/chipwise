// What a toolpath cuts, as the chips of its Cut list. Pure, so the node
// tests can check that every chip can be taken away.
import { picksOf } from '../../contracts/picks.js';
import { compound } from '../../contracts/compound.js';
import { num, template } from './format.ts';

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

// The chips of a pick list (stay inside, stay off): one per pick, each with
// its × when it can change.
export function compoundChips(widget: string, v: any, geo?: any): {label: string, op: string}[] {
  const control = (compound as any)[widget];
  if (control === compound.boundary) {
    const source = v?.source;
    if (!source) return [];
    const named = source.kind === 'edgeLoop' ? geo?.loopName(source.edges ?? []) : null;
    const label = named ? geo.label(named) : source.kind === 'edgeLoop' ? `Edge loop · ${source.edges?.length ?? 0} edges`
      : source.kind === 'rectangle' ? `Box · ${num(source.maxX - source.minX, 1)} × ${num(source.maxY - source.minY, 1)} mm`
      : source.kind === 'parallelLimits' ? 'Between two limits' : 'Silhouette of the part';
    return [{label, op:'clear'}];
  }
  if (control === compound.containment) {
    if (!v) return [];
    const label = v.edges?.length ? `Picked box · ${v.edges.length} edges`
      : `Box · ${num(v.maxX - v.minX, 1)} × ${num(v.maxY - v.minY, 1)} mm`;
    return [{label, op:'clear'}];
  }
  if (control === compound.avoid) return (Array.isArray(v) ? v : []).map((z: any, i: number) => ({label:z.name || `Zone ${i + 1}`, op:`remove.${i}`}));
  return [];
}
