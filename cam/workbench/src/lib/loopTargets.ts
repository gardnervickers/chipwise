// A closed loop has a specific job. Changing that limit never changes the
// toolpath's drive geometry or the other selection rules.
import type { Chain } from './geometryEdit.ts';

export type LoopRole = 'stockOutline' | 'holeCenters';

export function limitLoops(t: any, role: LoopRole): Chain[] {
  return (role === 'holeCenters' ? t.axial?.containment : t.stockChains) ?? [];
}

export function withLimitLoops(t: any, role: LoopRole, loops: Chain[]) {
  if (role === 'holeCenters') {
    if (!t.axial || t.axial.mode === 'points') throw Error('Select a hole face or diameter range first.');
    const axial = {...t.axial};
    if (loops.length) axial.containment = loops;
    else delete axial.containment;
    return {...t, axial};
  }
  const next = {...t};
  if (loops.length) next.stockChains = loops;
  else delete next.stockChains;
  return next;
}
