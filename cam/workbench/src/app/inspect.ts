// The open toolpath's settings as tabs, in the order of the manifest's
// operationRoute (Tool, Geometry, Heights, Passes, Linking). One tab is open
// at a time. Opening a toolpath opens its first tab; a problem marks its tab
// but never moves you.
import { compound } from '../../contracts/compound.js';
import { geometryInput, shownFields, stateOf, widgetOf } from '../../contracts/fields.js';
import { groupSteps, nextNeeding, problemStep } from '../../contracts/opsteps.js';
import { chainRole } from '../../contracts/geometry.js';
import { chainsFor } from '../../contracts/chains.js';
import { S, editingOp, viewport } from './state.ts';
import { onPickStep } from './picking.ts';
import { update } from './view.ts';
import { closeDial } from './angle.ts';
import { template } from '../lib/format.ts';

export const isTool = (f: any) => widgetOf(f) === 'tool';

// Whether the app plans this kind at a fixed rotary index away from the setup's axis.
export const indexes = (kind: any) => kind?.schema?.app_supported?.some((c: any) => c.chart === 'tilted' && c.axis === 'fixed');

export { featureLabel } from '../lib/cuts.ts';

// What a toolpath's targets need: the kinds it picks, whether it must have
// picks, and which pick lists (other than Cuts) it shows.
export function targetSpec(op: any) {
  const manifest = S.manifest!;
  const kind = manifest.kind(op.kind);
  const fields = manifest.fields(op.kind);
  const t = kind?.schema?.targets;
  const boundary = fields.find((f: any) => widgetOf(f) === 'boundary' && f.editable);
  const envelope = fields.find((f: any) => widgetOf(f) === 'containment');
  const authored = (field: any) => field && stateOf(op.params?.[field.key]).value != null;
  const yields = (f: any) => {
    if (envelope?.pickList) {
      return f === envelope && authored(boundary) && !authored(envelope)
        || f === boundary && authored(envelope) && !authored(boundary);
    }
    return f === envelope && Boolean(boundary || chainRole(t)?.chainKinds?.includes('closed'));
  };
  const lists = fields.filter((f: any) => f.editable && compound[widgetOf(f)] && (
    f.pickList && !yields(f) || (f === boundary || f === envelope) && authored(f)
  ));
  return {kind, fields, t, yields, lists};
}

// The tabs of a toolpath: each with the fields it shows.
export function opGroups(op: any) {
  const {fields, yields, lists, t} = targetSpec(op);
  const values: Record<string, any> = {...op.params, toolId:{value:op.toolId, source:op.toolSource}};
  // A new row can arrive before the planner has supplied its settings.
  // Established rows stay editable during ordinary replans.
  const previous = S.planned.get(op.id);
  const initialSettings = op.status === 'planning' && (!previous || previous.status === 'disabled');
  for (const f of fields) {
    const authored = geometryInput(f) || f.family === 'tabs' || f.pick === 'finishPoint';
    if ((authored || f.type === 'bool') && f.editable && !(f.key in values) && f.default != null) {
      values[f.key] = {value:f.default, source:'default'};
    }
    // The plan can omit an inherited choice. Resolve it on the inspector copy
    // before testing visibility, using only a default offered by this strategy.
    if (f.type === 'choice' && f.editable && !(f.key in values) && f.default != null &&
        f.choices?.some((choice: any) => choice.value === f.default)) {
      // Reserve dependent rows on first load without presenting the
      // fallback as a calculated value or writing it to the job.
      values[f.key] = initialSettings && !authored ? {value:undefined, visibilityDefault:f.default} : {value:f.default, source:'default'};
    }
    // A depth linked to a pick reads as the pick until a typed number replaces it.
    const linked = f.pickKey && !S.pendingFields.has(`${op.id}:${f.key}`) ? stateOf(op.params?.[f.pickKey]).value : null;
    if (linked != null) values[f.key] = {...stateOf(values[f.key]), value:linked, source:'override'};
    const state = stateOf(values[f.key]);
    const showsDefaults = compound[widgetOf(f)] === compound.heights;
    if (initialSettings && !authored && !showsDefaults && f.editable && !isTool(f) && state.value == null && state.source !== 'override') {
      values[f.key] = {...state, awaitingInitialValue:true};
    }
  }
  const chains = chainsFor(op);
  const lastContext = op.status === 'planning' && previous?.kind === op.kind ? previous.inspectorContext : undefined;
  const sketches = op.targets?.slotGuides ?? [];
  const isLoop = (rows: number[][]) => rows.length > 2 && rows[0][0] === rows.at(-1)![0] && rows[0][1] === rows.at(-1)![1];
  const context = {...(op.inspectorContext ?? lastContext),
    kind:op.kind, openChain:chains.some((c: any) => !c.closed) || sketches.some((g:number[][]) => !isLoop(g)), closedChain:chains.some((c: any) => c.closed)};
  // A selected guide can be edited before the server classifies the contour.
  if (chainRole(t)?.contourSide && op.targets?.chains?.length && !context.contourMode) {
    context.contourMode = 'profile';
  }
  const visible = shownFields(fields, values, {context}).filter((f: any) => (f.editable || stateOf(values[f.key]).value != null) &&
    !(yields(f) && stateOf(values[f.key]).value == null) && !lists.includes(f));
  // A blank operation side delegates to chains or geometry. A free guide
  // may have no wall to inherit from. Label the control without creating
  // a value or borrowing a previous plan's wall during retargeting.
  const side = visible.findIndex((f: any) => f.inherits === 'contourSide');
  if (side >= 0 && chainRole(t)?.contourSide) {
    const perChain = chains.length && chains.every((chain: any) => chain.side != null);
    const mode = S.pending.has(op.id) ? undefined : op.inspectorContext?.contourMode;
    const unsetLabel = perChain ? 'Per chain' : mode === 'profile' ? 'Choose side'
      : mode === 'wall' || op.targets?.faceContours ? 'Auto per wall' : 'From geometry if available';
    visible[side] = {...visible[side], unsetLabel, required:!S.pending.has(op.id) && !perChain && op.inspectorContext?.needsContourSide === true};
  }
  return {groups:groupSteps(S.manifest!.operationRoute, visible), values, chains, context};
}

export function toolpathFieldWarnings(fields: any[], values: Record<string, any>) {
  return fields.flatMap((field) => {
    const state = stateOf(values[field.key]);
    return state.valid !== false && state.warning ? [{field, text:state.warning}] : [];
  });
}

// Whether the toolpath must still be told what to cut.
export function needsTargets(op: any, hasPicks: boolean) {
  const {t} = targetSpec(op);
  const pickable = Boolean(t?.featureKinds?.length || t?.faces?.length || t?.edges?.length);
  return Boolean(!hasPicks && !op.targets?.slotGuides?.length && !chainsFor(op).length && t && op.status !== 'generated' && (t.minCount > 0 || t.picksTargetFaces || Boolean(op.refusal) && pickable));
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
  const op = editingOp();
  return Boolean(id && op && S.ostep?.op === op.id && S.ostep.open === id);
}

// The step that takes picks on the part.
export function opPickStep() {
  return S.manifest?.operationRoute.find((step: any) => step.targets)?.id ?? null;
}

export function openTab(id: string) {
  const op = S.doc?.ops.get(S.selected);
  if (!op) return;
  closeDial();
  S.orientPick = null;
  S.ostep = {op:op.id, open:id};
  update();
  holdTool();
}

// Keys 1 to 5 jump straight to a tab.
export function openTabAt(index: number) {
  const op = editingOp();
  if (!op) return false;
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
  holdTool();
  const problem = problemStep(groups, op, {needsTargets:needsTargets(op, Boolean(op.targets && Object.keys(op.targets).length))});
  const next = nextNeeding(groups, group.step.id, (step: string) => step === problem);
  if (next) openTab(next);
}

// The field that holds the tool, for an edit made outside the pane.
export function toolField(op: any) { return S.manifest!.fields(op.kind).find(isTool); }

// Tells the viewport which toolpath has its Tool tab open, and which has
// the tab that takes picks on the part open, if any.
export function syncToolStep() {
  const shown = shownOp();
  let picks = false;
  if (shown) {
    const {groups} = opGroups(shown);
    picks = groups.find(({step}: any) => step.targets)?.step.id === openStep(shown, groups);
  }
  const toolTab = syncToolPreview();
  onPickStep(picks ? shown : null);
  return toolTab;
}

// The viewport holds the tool at the first cut of the toolpath whose Tool
// tab is open. Playback moves the open toolpath along with the playhead, and
// the held tool must move with it: one held at a later toolpath would stand
// still while the stock before it is cut.
export function syncToolPreview() {
  const shown = shownOp();
  let tool = false;
  if (shown) {
    const {groups} = opGroups(shown);
    tool = groups.find(({core}: any) => core.some(isTool))?.step.id === openStep(shown, groups);
  }
  const setup = tool && S.job?.setups.find((s) => s.ops.some((o) => o.id === shown!.id));
  const selected = S.browseOp === S.selected && S.doc?.ops.has(S.selected) ? S.selected : null;
  viewport.previewTool(setup ? {setup:setup.id, op:shown!.id} : null, S.adding ? S.selected : shown?.id ?? selected);
  return Boolean(setup);
}

// Opening a toolpath, its Tool tab or a tool for it while paused stands the
// tool at the first cut to judge its reach. While playing, the tool stays
// where the machine has it.
export function holdTool() {
  if (!S.playing) viewport.holdTool();
}

function shownOp() {
  return editingOp();
}

export { cutData } from '../lib/values.ts';
