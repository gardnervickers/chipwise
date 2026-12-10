// A 3+2 roughing cuts from several angles, one visit each, so it has no
// single tool direction: it reads as its angles, in cutting order.
import { stateOf } from '../../contracts/fields.js';
import { num } from './format.ts';

const angleOf = (index: Record<string, number>) => Object.entries(index).map(([axis, v]) => `${axis.toUpperCase()}${num(v, 1)}`).join(' ');

// "Automatic: A0 A90 A180 A270" for chosen angles, "A0 A180" for picked
// ones; null for a toolpath with one direction.
export function visitLine(op: any): string | null {
  const set = stateOf(op.params?.orientations).value;
  const visits = op.readouts?.visits ?? [];
  const auto = set === 'auto';
  if (!auto && !(Array.isArray(set) && set.length) && visits.length < 2) return null;
  const angles = visits.length
    ? visits.map((v: any) => v.rotaryIndex ? angleOf(v.rotaryIndex) : v.orientation?.kind === 'rotary' ? angleOf(Object.fromEntries(Object.entries(v.orientation).filter(([k]) => k !== 'kind')) as any) : '').filter(Boolean)
    : Array.isArray(set) ? set.map((o: any) => o?.kind === 'rotary' ? angleOf(Object.fromEntries(Object.entries(o).filter(([k]) => k !== 'kind')) as any) : '').filter(Boolean) : [];
  const words = angles.join(' ') || (auto ? 'chosen when planned' : '');
  return auto ? `Automatic: ${words}` : words;
}
