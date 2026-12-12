// Typed text read back into field values, and the cut's numbers in words.
// Pure, so the node tests can run them.
import { stateOf } from '../../contracts/fields.js';
import { num } from './format.ts';

// Typed text back into a value for its field. An empty number hands it
// back to the plan.
export function readText(field: any, raw: string): any {
  const text = raw.trim();
  if (field.type === 'number') {
    if (text === '') return {source:'calc'};
    const n = Number(text.replace(',', '.'));
    return Number.isFinite(n) ? n : text;
  }
  if (field.type === 'compound') {
    if (text === '') return null;
    try { return JSON.parse(text); } catch { return text; }
  }
  return text;
}

// Some operations place a positive upper bound on a numeric setting.
export function positiveLimitProblem(value: unknown, max: number, unit: string): string | null {
  if (!Number.isFinite(max) || (value as any)?.source === 'calc') return null;
  if (typeof value === 'number' && value > 0 && value <= max) return null;
  return `Enter a number greater than zero and at most ${max}${unit ? ' ' + unit : ''}.`;
}

// A feed typed as a share such as "50%" becomes mm/min: a share of the row
// the server names in shareOf (ramp and plunge take a share of cutting), or
// else of the row's own automatic value. Nothing to take a share of leaves
// it as typed, so the server says why.
export function readFeed(field: any, raw: string, params: Record<string, any> = {}): any {
  const share = /^(\d+(?:[.,]\d+)?)\s*%$/.exec(raw.trim());
  if (!share) return readText(field, raw);
  const pct = Number(share[1].replace(',', '.')) / 100;
  const own = stateOf(params[field.key]);
  const base = field.shareOf ? stateOf(params[field.shareOf]).value : own.calc ?? (own.source === 'override' ? null : own.value);
  if (!(base > 0) || !(pct > 0)) return raw;
  return Math.round(base * pct * 10) / 10;
}

// Chip load, surface speed and spindle load: the numbers a machinist checks
// a cut by. [label, value with unit] for those the plan reported.
export function programmedFeeds(passes: any, rpm: number, flutes: number): [string, string][] {
  if (!passes || !(rpm > 0)) return [];
  const result: [string, string][] = [['Spindle', `${num(rpm, 2)} rpm`]];
  for (const [pass, label] of [[passes.finishing, 'Finish'], [passes.roughing, 'Roughing'], [passes.slotting, 'Slotting'],
    [passes.boring, 'Bore'], [passes.ramp, 'Ramp']]) {
    const feed = pass?.feedMmMin;
    if (!(feed > 0)) continue;
    const perTooth = flutes > 0 ? ` · ${num(feed / (rpm * flutes), passes.boring ? 4 : 3)} mm/tooth` : '';
    result.push([`${label} feed`, `${num(feed, 2)} mm/min${perTooth}`]);
  }
  return result;
}

const CUT_DATA: [string, string, (r: any) => string][] = [
  ['chipLoad', 'Chip load', (r) => `${num(r.chipLoad, 3)} ${r.chipLoadUnit ?? 'mm/tooth'}`],
  ['surfaceSpeed', 'Surface speed', (r) => `${num(r.surfaceSpeed, 0)} m/min`],
  ['powerPct', 'Spindle load', (r) => `${num(r.powerPct, 0)}%`],
  ['peakPowerPct', 'Peak spindle load', (r) => `${num(r.peakPowerPct, 0)}%`],
  ['swarfMaxTiltDeg', 'Tool tilt', (r) => `up to ${num(r.swarfMaxTiltDeg, 1)}°`],
  ['swarfFlankFaces', 'Flank contact', (r) => `${num(r.swarfFlankFaces, 0)} face${r.swarfFlankFaces === 1 ? '' : 's'}`],
];
export function cutData(readouts: any = {}, programmed = false): [string, string][] {
  const out = CUT_DATA.filter(([key]) => Number.isFinite(readouts?.[key])).map(([, label, text]) => [
    programmed && ['Chip load', 'Surface speed', 'Spindle load', 'Peak spindle load'].includes(label) ? `Modeled ${label.toLowerCase()}` : label,
    text(readouts),
  ] as [string, string]);
  // A drill's tip travels past the depth its full diameter reaches.
  const drill = readouts?.drillDepths;
  if (Number.isFinite(drill?.tipTravelMm) && Number.isFinite(drill?.fullDiameterMm)) {
    out.push(['Tip travel · full diameter', `${num(drill.tipTravelMm, 2)} · ${num(drill.fullDiameterMm, 2)} mm`]);
  }
  return out;
}
