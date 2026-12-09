// The open toolpath's settings as tabs, in the order of the manifest's
// operationRoute (Tool, Geometry, Heights, Passes, Linking). One tab is open
// at a time. Opening a toolpath opens its first tab; a problem marks its tab
// but never moves you.
import { compound } from '../../ui/compound.js';
import { stateOf, widgetOf } from '../../ui/fields.js';
import { groupSteps, nextNeeding, problemStep } from '../../ui/opsteps.js';
import { chainsFor } from '../../contracts/chains.js';
import { S, viewport } from './state.ts';
import { onPickStep } from './picking.ts';
import { update } from './view.ts';
import { template } from '../lib/format.ts';

const isTool = (f: any) => widgetOf(f) === 'tool';

// Whether the app plans this kind at a fixed rotary index away from the setup's axis.
export const indexes = (kind: any) => kind?.schema?.app_supported?.some((c: any) => c.chart === 'tilted' && c.axis === 'fixed');

export function featureLabel(manifest: any, feature: any) {
  const kind = manifest.feature(feature.kind);
  return {name:feature.name || kind.label, dims:template(kind.dimensions, feature)};
}

// What a toolpath's targets need: the kinds it picks, whether it must have
// picks, and which pick lists (other than Cuts) it shows.
export function targetSpec(op: any) {
  const manifest = S.manifest!;
  const kind = manifest.kind(op.kind);
  const fields = manifest.fields(op.kind);
  const t = kind?.schema?.targets;
  const hasBoundary = fields.some((f: any) => widgetOf(f) === 'boundary' && f.editable) || Boolean(t?.chainKinds?.includes('closed'));
  // A rectangle to stay inside gives way to a boundary where the kind has one.
  const yields = (f: any) => widgetOf(f) === 'containment' && hasBoundary;
  const lists = fields.filter((f: any) => f.editable && compound[widgetOf(f)]?.chips && !yields(f));
  return {kind, fields, t, yields, lists};
}

// The tabs of a toolpath: each with the fields it shows.
export function opGroups(op: any) {
  const {fields, yields, lists} = targetSpec(op);
  const values = {...op.params, toolId:{value:op.toolId, source:op.toolSource === 'override' ? 'override' : op.toolSource}};
  const visible = fields.filter((f: any) => (f.editable || stateOf(values[f.key]).value != null) &&
    !(yields(f) && stateOf(values[f.key]).value == null) && !lists.includes(f));
  return {groups:groupSteps(S.manifest!.operationRoute, visible), values};
}

// Whether the toolpath must still be told what to cut.
export function needsTargets(op: any, hasPicks: boolean) {
  const {t} = targetSpec(op);
  const pickable = Boolean(t?.featureKinds?.length || t?.faces?.length || t?.edges?.length);
  return Boolean(!hasPicks && !chainsFor(op).length && t && op.status !== 'generated' && (t.minCount > 0 || t.picksTargetFaces || Boolean(op.refusal) && pickable));
}

// The open tab of the open toolpath, kept per toolpath.
export function openStep(op: any, groups: any[]) {
  if (S.ostep?.op !== op.id) S.ostep = {op:op.id, open:groups[0]?.step.id ?? null};
  const ids = groups.map(({step}: any) => step.id);
  // One tab is always open, so the pane never collapses under the cursor.
  if (!ids.includes(S.ostep.open)) S.ostep.open = ids[0] ?? null;
  return S.ostep.open;
}

export function stepOpen(id: string | null | undefined) {
  const op = S.doc?.ops.get(S.selected);
  return Boolean(id && op && !S.panel && !S.adding && S.ostep?.op === op.id && S.ostep.open === id);
}

// The step that takes picks on the part.
export function opPickStep() {
  return S.manifest?.operationRoute.find((step: any) => step.targets)?.id ?? null;
}

export function openTab(id: string) {
  const op = S.doc?.ops.get(S.selected);
  if (!op) return;
  S.ostep = {op:op.id, open:id};
  update();
}

// Keys 1 to 5 jump straight to a tab.
export function openTabAt(index: number) {
  const op = S.doc?.ops.get(S.selected);
  if (!op || S.panel || S.adding) return false;
  const id = opGroups(op).groups[index]?.step.id;
  if (!id) return false;
  openTab(id);
  return true;
}

// Choosing a tool in the library is a finishing act on its tab: the next
// one that still needs something opens; when the rest are fine as planned,
// the tab stays open.
export function toolChosen() {
  const op = S.doc?.ops.get(S.selected);
  if (!op) return;
  const {groups} = opGroups(op);
  const group = groups.find(({core}: any) => core.some(isTool));
  if (!group || S.ostep?.open !== group.step.id) return;
  const problem = problemStep(groups, op, {needsTargets:needsTargets(op, Boolean(op.targets && Object.keys(op.targets).length))});
  const next = nextNeeding(groups, group.step.id, (step: string) => step === problem);
  if (next) openTab(next);
}

// The field that holds the tool, for an edit made outside the pane.
export function toolField(op: any) { return S.manifest!.fields(op.kind).find(isTool); }

// Tells the viewport which toolpath has its Tool tab open, and which has
// the tab that takes picks on the part open, if any.
export function syncToolStep() {
  const op = S.doc?.ops.get(S.selected);
  const shown = op && !S.panel && !S.adding && !S.sel ? op : null;
  let tool = false, picks = false;
  if (shown) {
    const {groups} = opGroups(shown);
    const open = openStep(shown, groups);
    tool = groups.find(({core}: any) => core.some(isTool))?.step.id === open;
    picks = groups.find(({step}: any) => step.targets)?.step.id === open;
  }
  const setup = tool && S.job?.setups.find((s) => s.ops.some((o) => o.id === shown!.id));
  viewport.previewTool(setup ? {setup:setup.id, op:shown!.id} : null);
  onPickStep(picks ? shown : null);
}

// Chip load, surface speed and spindle load: the numbers a machinist checks
// a cut by. [label, value with unit] for those the plan reported.
import { num } from '../lib/format.ts';
const CUT_DATA: [string, string, (r: any) => string][] = [
  ['chipLoad', 'Chip load', (r) => `${num(r.chipLoad, 3)} ${r.chipLoadUnit ?? 'mm/tooth'}`],
  ['surfaceSpeed', 'Surface speed', (r) => `${num(r.surfaceSpeed, 0)} m/min`],
  ['powerPct', 'Spindle load', (r) => `${num(r.powerPct, 0)}%`],
  ['peakPowerPct', 'Peak spindle load', (r) => `${num(r.peakPowerPct, 0)}%`],
  ['swarfMaxTiltDeg', 'Tool tilt', (r) => `up to ${num(r.swarfMaxTiltDeg, 1)}°`],
  ['swarfFlankFaces', 'Flank contact', (r) => `${num(r.swarfFlankFaces, 0)} face${r.swarfFlankFaces === 1 ? '' : 's'}`],
];
export function cutData(readouts: any = {}): [string, string][] {
  const out = CUT_DATA.filter(([key]) => Number.isFinite(readouts?.[key])).map(([, label, text]) => [label, text(readouts)] as [string, string]);
  // A drill's tip travels past the depth its full diameter reaches.
  const drill = readouts?.drillDepths;
  if (Number.isFinite(drill?.tipTravelMm) && Number.isFinite(drill?.fullDiameterMm)) {
    out.push(['Tip travel · full diameter', `${num(drill.tipTravelMm, 2)} · ${num(drill.fullDiameterMm, 2)} mm`]);
  }
  return out;
}
