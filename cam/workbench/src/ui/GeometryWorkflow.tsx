// The Geometry tab of the open toolpath: the editor its kind names
// (schema.targets.geometry), from the registry at the end. Each heads its
// main selection with its name and one row of choices: how to pick it
// (Select, Faces or Edges) beside the scope the kind runs on with no picks, where
// it has one. The rest are shared pieces: the face-set and chain list
// (GeometryEditor), the features box, stock contours and the kind's other
// pick lists. Nothing takes clicks until a choice or a box is clicked.
import type { ComponentChildren } from 'preact';
import { compound } from '../../contracts/compound.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { explicitTargets, featureScope, scopeOf, scopeSummary, selectionReset } from '../../contracts/construct.js';
import { cutChips } from '../lib/cuts.ts';
import { addsOf, choiceState, featureModes, itemChosen, modeLabel, modeWidens, type EditorName } from '../lib/geometryFlow.ts';
import { S, litSig, viewport } from '../app/state.ts';
import { targetSpec } from '../app/inspect.ts';
import { edit, opAction } from '../app/edits.ts';
import { draftOf } from '../app/construct.ts';
import { featureById, featuresBox, geoOf, pickMode, showPicks, untarget } from '../app/picking.ts';
import { activeChain } from '../app/chains.ts';
import { chooseScope, choosePicking, closingRoutes, coplanarPicks, geometryCaps, geometryEditor, geometryItems, geometryKnown, geometryListHover, geometryLive, geometrySaving,
  geometrySources, geometryTargets, geometryWorkflow, resumeGeometry, seatPicks, setGeometryEditor, splitGeometry } from '../app/geometry.ts';
import { GeometryEditor } from './GeometryEditor.tsx';
import { FieldHelp } from './fields/FieldHelp.tsx';
import { Check, cx } from './kit.tsx';
import { CompoundControl, chipAction, compoundChips, type CompoundCtx } from './fields/Compound.tsx';

type Workflow = ReturnType<typeof geometryWorkflow>;

// Pointing at a chip lights its features on the part.
export function light(ids: string[]) {
  showPicks(ids.flatMap((id) => featureById(id)?.faces ?? []));
}

function Chip({label, ids, onShow, onRemove, removeLabel}: {label: string, ids?: string[], onShow?: () => void, onRemove?: () => void, removeLabel?: string}) {
  const lit = ids?.some((id) => litSig.value.includes(id));
  return <span class={cx('chip', lit && 'lit')} onPointerEnter={ids ? () => light(ids) : undefined} onPointerLeave={ids ? () => light([]) : undefined}>
    <button type="button" tabIndex={onShow ? 0 : -1} onClick={onShow}>{label}</button>
    {onRemove && <button type="button" class="x" onClick={(e) => { e.stopPropagation(); onRemove(); }} aria-label={removeLabel ?? `Remove ${label}`} title={removeLabel ?? `Remove ${label}`}>×</button>}
  </span>;
}

// A click on a box switches its picking on, unless it was on a control in it.
const boxClick = (op: any, key: string) => (e: MouseEvent) => {
  if ((e.target as HTMLElement).closest('button, input, select, label, summary, fieldset')) return;
  opAction(op, 'live-field', {key});
};

const setupOf = (op: any) => S.doc.opSetup.get(op.id) ?? viewport.active;
const boundsOf = (op: any) => S.job!.setups?.find((s) => s.ops?.some((o) => o.id === op.id))?.partBounds;
const featuresLive = (op: any) => S.cutLive?.op === op.id;
const drafting = (op: any) => Boolean(geometryEditor(op).draft);

// ---------- shared pieces ----------

// A main selection's name and its row of choices: `pick` gets whether
// picking reads as chosen. The scope reads as chosen only when it is, and
// never while something is being picked.
function Selection({op, title, inProgress, pick}: {op: any, title: string, inProgress: boolean, pick: (pressed: boolean) => ComponentChildren}) {
  const scope = scopeOf(S.manifest, op.kind);
  const d = draftOf(op);
  const explicit = explicitTargets(op.targets);
  const offered = Boolean(scope.whole && scope.label);
  const state = choiceState({draft:Boolean(d), whole:Boolean(d?.whole), explicit, inProgress, scope:offered,
    saved:scope.filter ? op.targets?.filter === scope.filter : undefined});
  return <div class="geo-sel">
    <span class="label">{title}</span>
    <div class="seg full geo-choice" role="group" aria-label={title}>
      {pick(state.pick)}
      {offered && <button type="button" aria-pressed={state.scope} disabled={explicit && !featureScope(scope, op.targets)}
        onClick={() => chooseScope(op)}>{scope.label}</button>}
    </div>
  </div>;
}

const SelectChoice = ({op, pressed}: {op: any, pressed: boolean}) =>
  <button type="button" aria-pressed={pressed} onClick={() => choosePicking(op)}>Select</button>;

function ItemChoices({op, adds}: {op: any, adds: ReturnType<typeof addsOf>}) {
  const {draft} = geometryEditor(op);
  const busy = Boolean(draft || geometrySaving(op));
  return <>{adds.map((kind) =>
    <button key={kind} type="button" aria-pressed={itemChosen(kind, op.targets, draft)} disabled={busy}
      onClick={() => choosePicking(op, kind)}>{kind === 'faces' ? 'Faces' : 'Edges'}</button>)}</>;
}

// The face sets and chains. Where Select heads the features box, offer
// the item choices below the list instead.
function Items({op, adds, addHere = true}: {op: any, adds: ReturnType<typeof addsOf>, addHere?: boolean}) {
  return <GeometryEditor resetLabel={selectionReset(S.manifest, op.kind).label} targets={op.targets ?? {}} items={geometryItems(op)} caps={geometryCaps(op)} editor={geometryEditor(op)} known={geometryKnown(op)}
    adds={adds} onAdd={addHere ? (kind) => choosePicking(op, kind) : undefined} sources={geometrySources(op)} closures={closingRoutes(op)} saving={geometrySaving(op)} picking={geometryLive(op)}
    coplanar={coplanarPicks(op)} seats={seatPicks(op)} onEditor={(next) => setGeometryEditor(op, next)} onTargets={(e) => geometryTargets(op, e)}
    onSplit={draftOf(op) ? undefined : (draft) => splitGeometry(op, draft)}
    onHover={(hover) => geometryListHover(op, hover)} onResume={() => resumeGeometry(op)} />;
}

// The recognized features a click takes. Under a selection's head it has
// no name of its own and shows only once it holds picks or takes clicks;
// while it takes clicks it shows what a click selects and the option that
// widens one click in that mode.
function Features({op, label}: {op: any, label?: string}) {
  const {t} = targetSpec(op);
  const setup = setupOf(op);
  // Faces are the list's face sets, so the features box leaves them out.
  const cuts = cutChips(S.manifest, {...op.targets, faces:[]}, S.features.get(setup), geoOf(setup));
  const modes = featureModes(geometryWorkflow(op).spec, t);
  const mode = pickMode(op);
  const live = featuresLive(op);
  const scope = scopeOf(S.manifest, op.kind);
  const summary = scopeSummary(S.manifest, op);
  if (!label && !cuts.length && !live && !summary) return null;
  const widens = live && modeWidens(mode);
  return <div class={cx('pick', live && 'live')} onClick={modes.length ? boxClick(op, '') : undefined}>
    {(label || live) && <div class="phd"><span class="label">{label}</span>{live && <span class="live-hint">Picking</span>}</div>}
    {/* Keep the click mode above the list as selected features wrap. */}
    {live && (modes.length > 1 || widens) && <div class="picktype">
      {modes.length > 1 && <div class="seg full" role="group" aria-label="Select">{modes.map((key) =>
        <button type="button" key={key} aria-pressed={key === mode} onClick={() => opAction(op, 'pick-type', {value:key})}>{modeLabel(key)}</button>)}</div>}
      {widens === 'dia' && <Check checked={S.cutLive?.expand === 'dia'} onChange={(on) => opAction(op, 'same-dia', {value:on})}>Same diameter</Check>}
      {widens === 'plane' && <Check checked={S.cutLive?.expand === 'plane'} onChange={(on) => opAction(op, 'same-plane', {value:on})}>Same plane faces</Check>}
    </div>}
    {(label || cuts.length > 0 || summary) && <div class="chips">
      {summary && <Chip label={summary} onShow={() => light(op.resolvedTargets?.features ?? [])}
        onRemove={() => geometryTargets(op, {targets:null})} removeLabel={`Clear ${scope.label}`} />}
      {cuts.map((c) => <Chip key={c.name} label={c.name} ids={c.ids} onShow={() => light(c.ids)} onRemove={() => untarget(op, c.entries)} removeLabel={`Stop cutting ${c.base}`} />)}
      {!cuts.length && !summary && <span class="empty">None</span>}
    </div>}
  </div>;
}

// The blank's outline, picked as closed loops; with none, the setup's stock.
function StockContours({op}: {op: any}) {
  const geo = geoOf(setupOf(op));
  const chains = op.targets?.stockChains ?? [];
  const live = Boolean(activeChain(op));
  return <div class={cx('pick', live && 'live')} onClick={boxClick(op, '__stock')}>
    <div class="phd"><span class="label">Stock contours</span>{live && <span class="live-hint">Picking loops</span>}</div>
    <div class="chips">{chains.length ? chains.map((c: any, i: number) =>
      <Chip key={i} label={geo?.chainName?.(c) ?? `Loop · ${c.edges.length} edges`} onRemove={() => opAction(op, 'stock-remove', {index:i})} removeLabel="Remove stock contour" />)
      : <span class="empty">Setup stock</span>}</div>
  </div>;
}

// One of the kind's other pick lists (avoid zones, a boundary, XY limits).
function PickList({op, field}: {op: any, field: any}) {
  const {kind} = targetSpec(op);
  const geo = geoOf(setupOf(op));
  const widget = widgetOf(field);
  const control = compound[widget];
  const c: CompoundCtx = {op, field, state:stateOf(op.params?.[field.key]), editable:true, bounds:boundsOf(op), kind,
    onEdit:(f, value, reset) => edit({type:'toolpath', op}, f, value, reset)};
  const chips = compoundChips(c, widget, geo);
  const live = S.live?.op === op.id && S.live.key === field.key && !S.live.slot;
  return <div class={cx('pick', live && 'live')} onClick={boxClick(op, field.key)}>
    <div class="phd"><span class="label">{control.title}</span>{live && <span class="live-hint">Picking</span>}
      {!live && field.help && <FieldHelp id={`pick-${op.id}-${field.key}-help`} help={field.help} />}
    </div>
    <div class="chips">{chips.length ? chips.map((chip) => <Chip key={chip.op} label={chip.label} onRemove={() => chipAction(c, widget, chip.op)} />) : <span class="empty">None</span>}</div>
    {control.editor && (control === compound.boundary || c.state.value != null) && <details><summary>{control === compound.boundary ? 'Machining boundary' : 'Setup XY limits'}</summary><CompoundControl c={c} widget={widget} /></details>}
  </div>;
}

// ---------- the editors ----------

interface EditorProps {op: any, w: Workflow}

// Holes: Select, then clicks take recognized holes (Same diameter takes
// every hole of that size). It builds no face set or chain; any it holds
// stay listed so they can be removed.
function HoleSelection({op, w}: EditorProps) {
  return <div class="sec">
    <Selection op={op} title={w.spec!.label} inProgress={featuresLive(op)} pick={(on) => <SelectChoice op={op} pressed={on} />} />
    <Features op={op} />
    <Items op={op} adds={[]} />
  </div>;
}

// Edges to break: Select takes edges (or the kind's features, in Pockets)
// in the features box; chains, and the faces beside them where the kind
// takes faces, are added in the list under it.
function EdgeSelection({op, w}: EditorProps) {
  return <div class="sec">
    <Selection op={op} title={w.spec!.label} inProgress={featuresLive(op) || drafting(op)} pick={(on) => <SelectChoice op={op} pressed={on} />} />
    <Features op={op} />
    <Items op={op} adds={addsOf(w.editor, geometryCaps(op))} />
  </div>;
}

// An area: the boundary the cutter works inside, added as loops or faces,
// with the stock contours it starts from beside it; recognized features
// after, where the kind takes them.
function AreaSelection({op, w}: EditorProps) {
  const adds = addsOf(w.editor, geometryCaps(op));
  return <>
    <div class="sec">
      <Selection op={op} title={w.spec!.label} inProgress={drafting(op)} pick={() => <ItemChoices op={op} adds={adds} />} />
      <Items op={op} adds={adds} addHere={false} />
      {w.t?.stockContours && <StockContours op={op} />}
    </div>
    {featuresBox(op) && <div class="sec"><Features op={op} label="Features" /></div>}
  </>;
}

// Contours, curves or wraps: chains followed with the side, offset and
// extensions the kind takes, set on each as it is picked.
function CurveSelection({op, w}: EditorProps) {
  const adds = addsOf(w.editor, geometryCaps(op));
  return <>
    <div class="sec">
      <Selection op={op} title={w.spec!.label} inProgress={drafting(op)} pick={() => <ItemChoices op={op} adds={adds} />} />
      <Items op={op} adds={adds} addHere={false} />
    </div>
    {featuresBox(op) && <div class="sec"><Features op={op} label="Features" /></div>}
  </>;
}

// A kind whose editor this workbench lacks says so; what it holds stays
// listed so it can be removed, and nothing new is offered.
function Unknown({op, w}: EditorProps) {
  return <div class="sec">
    {w.takes && <div class="callout" role="alert">{w.spec ? `No ${w.spec.editor} geometry editor` : 'No geometry editor for this toolpath'}</div>}
    <Items op={op} adds={[]} />
    {featuresBox(op) && <Features op={op} label="Features" />}
    {w.t?.stockContours && <StockContours op={op} />}
  </div>;
}

const EDITORS: Record<EditorName, (p: EditorProps) => any> = {
  holes:HoleSelection, chamfer:EdgeSelection, area:AreaSelection, surface:AreaSelection, contour:CurveSelection, trace:CurveSelection, rotary:CurveSelection,
};

export function GeometryWorkflow({op}: {op: any}) {
  const w = geometryWorkflow(op);
  const {lists} = targetSpec(op);
  const Editor = w.editor ? EDITORS[w.editor] : Unknown;
  const stops = op.readouts?.limitNotes ?? [];
  return <>
    <Editor op={op} w={w} />
    {lists.length > 0 && <div class="sec">{lists.map((f: any) => <PickList key={f.key} op={op} field={f} />)}</div>}
    {stops.length > 0 && <div class="sec"><details class="stops"><summary class="warn">{stops.length === 1 ? '1 note' : `${stops.length} notes`} on this path</summary>
      {stops.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}</details></div>}
  </>;
}
