// Geometry roles share selection actions and rows. Axial sites and swarf
// synchronization retain the controls their input requires.
import { limitLoops, type LoopRole } from '../lib/loopTargets.ts';
import type { ComponentChildren } from 'preact';
import { compound } from '../../contracts/compound.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { explicitTargets, scopeOf, selectedScope } from '../../contracts/construct.js';
import { compoundChips, cutChips } from '../lib/cuts.ts';
import { addChoices, choiceState, featureModes, itemChosen, itemLabel, modeLabel, modeWidens, type GeometryRole } from '../lib/geometryFlow.ts';
import { S, litSig, viewport } from '../app/state.ts';
import { targetSpec } from '../app/inspect.ts';
import { edit, opAction } from '../app/edits.ts';
import { draftOf } from '../app/construct.ts';
import { featureById, geoOf, pickMode, showPicks, targetsOf, untarget } from '../app/picking.ts';
import { activeChain } from '../app/chains.ts';
import { canPickWallRun, chooseScope, choosePicking, chooseWallRun, closingRoutes, coplanarPicks, geometryCaps, geometryEditor, geometryItems, geometryKnown, geometryListHover, geometryLive, geometrySaving,
  geometrySources, geometryTargets, geometryWorkflow, resumeGeometry, seatPicks, setContourLoops, setGeometryEditor, setWallPicking, wallRuns, wrappedEndPicks } from '../app/geometry.ts';
import { faceSources } from '../lib/reuseFaces.ts';
import { GeometryDraftActions, GeometryEditor } from './GeometryEditor.tsx';
import { AxialGeometry } from './AxialGeometry.tsx';
import { GroupAllowances } from './GeometryGroups.tsx';
import { SwarfGuides } from './SwarfGeometry.tsx';
import { FieldHelp } from './fields/FieldHelp.tsx';
import { Check, cx } from './kit.tsx';
import { CompoundControl, chipAction, type CompoundCtx } from './fields/Compound.tsx';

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

function Selection({op, role, inProgress, children}: {op: any, role: GeometryRole, inProgress: boolean, children: ComponentChildren}) {
  const scope = scopeOf(S.manifest, op.kind);
  const targets = targetsOf(op);
  const area = scope.id === 'setup-model' && geometryWorkflow(op).stockOutline;
  const help = area ? {
    title:'Machining area', figure:'roughingArea',
    text:`Setup model includes reachable pockets and extra stock around the part.${role.featureModes?.includes('pockets') ? ' Pockets selects the floor face when no pocket is recognized.' : ''} Face Contours uses face borders. Stock contours describe the blank. Limit trims the machining area.`,
  } : role.faceCompletion === 'wrappedEnds' ? {
    title:'Cylindrical pocket floor', figure:'wrappedSelection',
    text:'Faces selects a curved floor and optional tangent ends. Closed contour uses edges at one radius, including both rims of a full groove. It limits one face or replaces a multi-face selection. Face Contours traces face borders.',
  } : role.inputs.includes('faceContours') ? {
    title:role.label,
    text:`Use ${itemLabel(role, 'chain')} to join picked edges into a path. Face Contours traces the borders of picked faces.${role.inputs.includes('faces') ? ' Use Faces for the surfaces themselves.' : ''}`,
  } : null;
  const helpId = help ? `selection-${op.id}` : undefined;
  const state = choiceState({
    explicit:explicitTargets(targets),
    inProgress,
    scope:selectedScope(scope, targets) || scope.whole && !scope.filter && !draftOf(op)
      && Object.keys(targets).every((key) => key === 'stockChains'),
  });
  return <div class="geo-sel">
    {help && <FieldHelp id={helpId!} help={help} />}
    <span class="label">{role.label}</span>
    <div class="seg full geo-choice" role="group" aria-label={role.label} aria-describedby={helpId}>
      {children}
      {scope.whole && <button type="button" aria-pressed={state.scope} aria-describedby={helpId} disabled={geometrySaving(op)}
        onClick={() => chooseScope(op)}>{scope.label}</button>}
    </div>
  </div>;
}

const SelectChoice = ({op, pressed, label}: {op: any, pressed: boolean, label: string}) =>
  <button type="button" aria-pressed={pressed} disabled={drafting(op) || geometrySaving(op) || Boolean(targetsOf(op).faceContours)}
    title={targetsOf(op).faceContours ? 'Remove Face Contours before selecting features' : undefined}
    onClick={() => choosePicking(op)}>{label}</button>;

function ItemChoices({op, role, disabled}: {op: any, role: GeometryRole, disabled?: boolean}) {
  const {draft} = geometryEditor(op);
  const targets = targetsOf(op);
  const busy = Boolean(disabled || draft || geometrySaving(op));
  const linked = typeof targets.chainSource === 'string';
  return <>{addChoices(role).map((kind) =>
    <button key={kind} type="button" aria-pressed={!featuresLive(op) && itemChosen(kind, targets, draft)} disabled={busy || kind === 'chain' && linked}
      aria-describedby={role.inputs.includes('faceContours') ? `selection-${op.id}` : undefined}
      title={kind === 'chain' && !role.inputs.includes('faceContours') && role.chainKinds?.length === 1 ? `Pick edges to form ${role.chainKinds[0] === 'closed' ? 'a closed contour' : 'an open chain'}` : undefined}
      onClick={() => choosePicking(op, kind)}>
      {itemLabel(role, kind)}
    </button>)}</>;
}

function Items({op, chainRoles, chainTitle}: {op: any, chainRoles?: readonly string[], chainTitle?: string}) {
  const draft = geometryEditor(op).draft;
  const known = geometryKnown(op);
  const sets = draft && draft.kind !== 'chain' ? faceSources(S.job?.setups ?? [], op.id, known.faces) : [];
  return <GeometryEditor faceSources={sets} targets={targetsOf(op)} items={geometryItems(op)} caps={geometryCaps(op)} editor={geometryEditor(op)} known={known}
    sources={chainRoles ? [] : geometrySources(op)} closures={closingRoutes(op)} wallRuns={wallRuns(op)} onWallRun={(run) => chooseWallRun(op.id, run)}
    onWallPicking={canPickWallRun(op) ? (enabled) => setWallPicking(op, enabled) : undefined}
    saving={geometrySaving(op)} picking={geometryLive(op)} chainRoles={chainRoles} chainTitle={chainTitle}
    coplanar={coplanarPicks(op)} seats={seatPicks(op)} ends={wrappedEndPicks(op)} onEditor={(next) => setGeometryEditor(op, next)} onTargets={(e) => geometryTargets(op, e)}
    onLoops={(loops) => setContourLoops(op, loops)} onHover={(hover) => geometryListHover(op, hover)} onResume={() => resumeGeometry(op)} />;
}

export function GeometrySelectionActions({op}: {op: any}) {
  const editor = geometryEditor(op);
  if (!editor.draft) return null;
  return <GeometryDraftActions editor={editor} targets={targetsOf(op)} items={geometryItems(op)} caps={geometryCaps(op)}
    seats={seatPicks(op)} saving={geometrySaving(op)} onEditor={(next) => setGeometryEditor(op, next)}
    onTargets={(e) => geometryTargets(op, e)} onHover={(hover) => geometryListHover(op, hover)} />;
}

// The recognized features a click takes. Under a selection's head it has
// no name of its own and shows only once it holds picks or takes clicks;
// while it takes clicks it shows what a click selects and the option that
// widens one click in that mode.
function Features({op, label}: {op: any, label?: string}) {
  const setup = setupOf(op);
  // Faces are the list's face sets, so the features box leaves them out.
  const targets = targetsOf(op);
  const cuts = cutChips(S.manifest, {...targets, faces:[]}, S.features.get(setup), geoOf(setup));
  const modes = featureModes(geometryWorkflow(op).spec);
  const mode = pickMode(op);
  const live = featuresLive(op);
  const filter = Array.isArray(targets.filter) ? targets.filter.join(', ') : targets.filter;
  const customFilter = filter && !selectedScope(scopeOf(S.manifest, op.kind), targets) ? filter : null;
  if (!label && !cuts.length && !live && !customFilter) return null;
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
    {(label || cuts.length > 0 || customFilter) && <div class="chips">
      {customFilter && <Chip label={customFilter} onShow={() => light(op.resolvedTargets?.features ?? [])}
        onRemove={() => geometryTargets(op, {targets:null})} removeLabel="Clear geometry filter" />}
      {cuts.map((c) => <Chip key={c.name} label={c.name} ids={c.ids} onShow={() => light(c.ids)} onRemove={() => untarget(op, c.entries)} removeLabel={`Stop cutting ${c.base}`} />)}
      {!cuts.length && !customFilter && <span class="empty">None</span>}
    </div>}
  </div>;
}

function LoopLimit({op, role, label}: {op: any, role: LoopRole, label: string}) {
  const holes = role === 'holeCenters';
  const geo = geoOf(setupOf(op));
  const chains = limitLoops(targetsOf(op), role);
  const live = activeChain(op)?.role === role;
  return <div class={cx('pick', live && 'live')}>
    <div class="phd">
      <button type="button" class="label" aria-pressed={live} onClick={() => opAction(op, 'pick-loop', {role})}>{label}</button>
      {live && <span class="live-hint">Picking loops</span>}
    </div>
    <div class="chips">{chains.length ? chains.map((c: any, i: number) =>
      <Chip key={i} label={geo?.chainName?.(c) ?? `Loop · ${c.edges.length} edges`} onRemove={() => opAction(op, 'loop-remove', {index:i, role})} removeLabel={holes ? 'Remove hole boundary' : 'Remove stock contour'} />)
      : <span class="empty">{holes ? 'No boundary' : 'Setup stock'}</span>}</div>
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
  const chips = compoundChips(widget, c.state.value, geo);
  const live = S.live?.op === op.id && S.live.key === field.key && !S.live.slot;
  return <div class={cx('pick', live && 'live')} onClick={boxClick(op, field.key)}>
    <div class="phd"><span class="label">{control.title}</span>{live && <span class="live-hint">Picking</span>}
      {!live && field.help && <FieldHelp id={`pick-${op.id}-${field.key}-help`} help={field.help} />}
    </div>
    <div class="chips">{chips.length ? chips.map((chip) => <Chip key={chip.op} label={chip.label} onRemove={() => chipAction(c, widget, chip.op)} />) : <span class="empty">None</span>}</div>
    {control.editor && (control === compound.boundary || c.state.value != null) && <details><summary>{control === compound.boundary ? 'Tool containment' : 'Setup XY limits'}</summary><CompoundControl c={c} widget={widget} /></details>}
  </div>;
}

// ---------- the editors ----------

interface EditorProps {op: any, w: Workflow}

function HoleSelection({op, w}: EditorProps) {
  const targets = op.targets;
  return <AxialGeometry key={`${S.preview?.baseId ?? S.jobId}:${op.id}:${targets?.axial?.mode ?? targets?.filter ?? ''}`} op={op} geometry={w.spec}>
    {w.holeCenters && <LoopLimit op={op} role="holeCenters" label={w.holeCenters.label} />}
  </AxialGeometry>;
}

function PrimarySelection({op, w}: EditorProps) {
  const role = w.primary;
  if (!role) return null;
  const guides = w.guides.map(({label}) => label);
  const {chains, faceSets} = geometryItems(op);
  const targets = targetsOf(op);
  const guideInUse = guides.length > 0 && chains.length > 0;
  const busy = drafting(op) || geometrySaving(op);
  const modes = featureModes(w.spec);
  return <div class="sec">
    <Selection op={op} role={role} inProgress={drafting(op) || featuresLive(op)}>
      {modes.length > 0 && <SelectChoice op={op} label={modes.length === 1 && modes[0] === 'pockets' ? modeLabel(modes[0]) : 'Select'} pressed={featuresLive(op) || !drafting(op) && Boolean(targets.features?.length || targets.edges?.length)} />}
      <ItemChoices op={op} role={role} disabled={guideInUse && !w.wallsWithGuides} />
    </Selection>
    <Features op={op} />
    {w.rotaryBoundary && <div class="geo-sel">
      <span class="label">{w.rotaryBoundary.label}</span>
      <div class="seg full geo-choice" role="group" aria-label={w.rotaryBoundary.label}>
        <ItemChoices op={op} role={w.rotaryBoundary} disabled={!faceSets.length} />
      </div>
    </div>}
    {guides.length > 0 && chains.length < guides.length && <div class="acts">
      <button type="button" class="btn small" disabled={busy || faceSets.length > 0 && !w.wallsWithGuides}
        onClick={() => choosePicking(op, 'chain')}>Pick {guides[chains.length].toLowerCase()}</button>
    </div>}
    <Items op={op} chainRoles={guides.length ? guides : undefined} chainTitle={w.rotaryBoundary?.label} />
    {guides.length > 0 && <SwarfGuides key={op.id} op={op} disabled={busy} />}
    {w.stockOutline && <LoopLimit op={op} role="stockOutline" label={w.stockOutline.label} />}
  </div>;
}

export function GeometryWorkflow({op}: {op: any}) {
  const w = geometryWorkflow(op);
  const {lists} = targetSpec(op);
  const stops = op.readouts?.limitNotes ?? [];
  return <>
    {w.axial ? <HoleSelection op={op} w={w} /> : <PrimarySelection op={op} w={w} />}
    <GroupAllowances op={op} />
    {lists.length > 0 && <div class="sec">{lists.map((f: any) => <PickList key={f.key} op={op} field={f} />)}</div>}
    {stops.length > 0 && <div class="sec"><details class="stops"><summary class="warn">{stops.length === 1 ? '1 note' : `${stops.length} notes`} on this path</summary>
      {stops.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}</details></div>}
  </>;
}
