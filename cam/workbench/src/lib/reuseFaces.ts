// Reuse authored membership only. Surface action, clearance, allowance and
// operation dependencies belong to the consumer. A resolved whole-model
// result is never an authored selection.
import { faceSetsOf } from '../../contracts/picks.js';
import { faceKey, type FaceId } from './geometryEdit.ts';

export interface FaceSource {label: string, faces: FaceId[]}
interface Operation {
  id: string, name: string, targetsAuthored?: boolean,
  targets?: {faces?: FaceId[], faceSetSizes?: number[], faceContours?: {faces: FaceId[]}},
  groupOverrides?: {selector: {faces: FaceId[]}}[]
}

export function faceSources(setups: {ops: Operation[]}[], receiver: string, eligible?: ReadonlySet<string> | null): FaceSource[] {
  const out: FaceSource[] = [];
  const seen = new Set<string>();
  for (const [setup, entry] of setups.entries()) for (const op of entry.ops) {
    if (op.id === receiver) continue;
    const sets: FaceId[][] = op.targetsAuthored ? faceSetsOf(op.targets) : [];
    if (op.targetsAuthored && op.targets?.faceContours) sets.push(op.targets.faceContours.faces);
    for (const group of op.groupOverrides ?? []) sets.push(group.selector.faces);
    for (const [index, faces] of sets.entries()) {
      const ids = faces.map(faceKey);
      if (!ids.length || new Set(ids).size !== ids.length || eligible && ids.some((id) => !eligible.has(id))) continue;
      const key = ids.sort().join(',');
      if (seen.has(key)) continue;
      seen.add(key);
      const number = sets.length > 1 ? ' · Set ' + (index + 1) : '';
      out.push({label:`Setup ${setup + 1} · ${op.name}${number} · ${faces.length} ${faces.length === 1 ? 'face' : 'faces'}`, faces:[...faces]});
    }
  }
  return out;
}
