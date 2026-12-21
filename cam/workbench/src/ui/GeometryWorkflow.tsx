// Geometry roles share selection actions and rows. Axial sites and swarf
// synchronization retain the controls their input requires.
import { useLayoutEffect } from 'preact/hooks';
import { limitLoops, type LoopRole } from '../lib/loopTargets.ts';
import type { ComponentChildren } from 'preact';
import { compound } from '../../contracts/compound.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { explicitTargets, scopeOf, selectedScope } from '../../contracts/construct.js';
import { compoundChips, cutChips } from '../lib/cuts.ts';
import { addChoices, choiceState, featureModes, itemChosen, itemLabel, modeLabel, modeWidens, selectionMeaning, type GeometryRole } from '../lib/geometryFlow.ts';
import { S, litSig, viewport } from '../app/state.ts';
import { targetSpec } from '../app/inspect.ts';
import { edit, opAction } from '../app/edits.ts';
import { draftOf } from '../app/construct.ts';
import { featureById, geoOf, operationPartBounds, pickMode, showPicks, targetsOf, untarget } from '../app/picking.ts';
import { activeChain } from '../app/chains.ts';
import { boundaryOf, boundaryRequest, observeBoundary, acceptAlignment, canPickWallRun, chooseScope, choosePicking, chooseWallRun, closingRoutes, coplanarPicks, geometryCaps, geometryEditor, geometryFaceDetail, geometryItems, geometryKnown, geometryListHover, geometryLive, geometrySaving,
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
const featuresLive = (op: any) => S.cutLive?.op === op.id;
const drafting = (op: any) => Boolean(geometryEditor(op).draft);

// ---------- shared pieces ----------

function Selection({op, role, inProgress, children}: {op: any, role: GeometryRole, inProgress: boolean, children: ComponentChildren}) {
  const scope = scopeOf(S.manifest, op.kind);
  const targets = targetsOf(op);
  const area = scope.id === 'setup-model' && geometryWorkflow(op).stockOutline;
  const {heading, band} = selectionMeaning(role, op.params);
  const help = role.purpose === 'surface' ? {
    title:heading!, figure:'surfaceSelection',
    text:'Pick faces for cutter contact. The tip can travel beyond a tilted face. Use Edges to keep the cutter inside a closed outline. Use Face Contours to replace previous picks with projected borders.',
  } : role.purpose === 'floor' ? {
    title:heading!, figure:'floorSelection',
    text:'Pick a level face square to the tool, or a pocket for its floor. Pick a rim to use the matching floor, or bound the area with edges. Use Face Contours to replace earlier picks with face borders.',
  } : role.purpose === 'profile' ? {
    title:'Contours', figure:'profileSelection',
    text:'Pick upright walls to profile them. Use Edges for an open or closed chain. Use Face Contours to replace earlier picks with selected face borders.',
  } : band ? {
    title:'Rotary band', figure:'rotarySelection',
    text:'The faces set the extent of the passes. The cutter can run over other faces within that band.' + (role.purpose === 'rotaryFinish' ? ' For selected surface contact and a closed boundary, choose Along the axis and Zig-zag.' : ''),
  } : role.purpose === 'rotaryFinish' ? {
    title:'Rotary surfaces', figure:'rotarySelection',
    text:'Along the axis with Zig-zag follows the selected surfaces. Use a closed contour to trim the passes further. Other layouts use the faces to set a band.',
  } : area ? {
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
    explicit:explicitTargets(targets) && !selectedScope(scope, targets),
    inProgress,
    scope:selectedScope(scope, targets) || scope.whole && !scope.filter && !draftOf(op)
      && Object.keys(targets).every((key) => key === 'stockChains'),
  });
  return <div class="geo-sel">
    {help && <FieldHelp id={helpId!} help={help} />}
    <span class="label">{heading}</span>
    <div class="seg full geo-choice" role="group" aria-label={heading} aria-describedby={helpId}>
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

function ItemChoices({op, role, disabled, section}: {op: any, role: GeometryRole, disabled?: boolean, section?: 'faces' | 'outlines'}) {
  const {draft} = geometryEditor(op);
  const targets = targetsOf(op);
  const busy = Boolean(disabled || draft || geometrySaving(op));
  const linked = typeof targets.chainSource === 'string';
  const choices = addChoices(role).filter(kind => !section || (section === 'faces') === (kind === 'faces'));
  return <>{choices.map((kind) =>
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
  return <GeometryEditor boundary={boundaryOf(op)} faceSources={sets} targets={targetsOf(op)} items={geometryItems(op)} caps={geometryCaps(op)} editor={geometryEditor(op)} known={known}
    sources={chainRoles ? [] : geometrySources(op)} closures={closingRoutes(op)} wallRuns={wallRuns(op)} onWallRun={(run) => chooseWallRun(op.id, run)}
    onWallPicking={canPickWallRun(op) ? (enabled) => setWallPicking(op, enabled) : undefined}
    meaning={selectionMeaning(geometryWorkflow(op).primary, op.params)} faceDetail={(ids) => geometryFaceDetail(op, ids)}
    saving={geometrySaving(op)} picking={geometryLive(op)} chainRoles={chainRoles} chainTitle={chainTitle}
    coplanar={coplanarPicks(op)} seats={seatPicks(op)} ends={wrappedEndPicks(op)} onEditor={(next) => setGeometryEditor(op, next)} onTargets={(e) => geometryTargets(op, e)}
    onLoops={(loops) => setContourLoops(op, loops)} onHover={(hover) => geometryListHover(op, hover)} onResume={() => resumeGeometry(op)} />;
}

export function GeometrySelectionActions({op}: {op: any}) {
  const editor = geometryEditor(op);
  const request = boundaryRequest(op);
  useLayoutEffect(() => observeBoundary(request), [request?.key, request?.draft]);
  if (!editor.draft) return null;
  return <GeometryDraftActions boundary={boundaryOf(op)} editor={editor} targets={targetsOf(op)} items={geometryItems(op)} caps={geometryCaps(op)}
    staleAlignment={Boolean(editor.draft.alignment && editor.draft.alignment.revision !== S.job?.rev)}
    onAlign={editor.draft.alignment?.revision === S.job?.rev && geometryLive(op) ? () => acceptAlignment(op) : undefined}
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

// The operator can draw one additional boundary. A closed loop follows
// the picked trim. A box is axis-aligned in the current tool view. The
// host keeps their inputs separate and only one can be active at a time.
function MachiningLimit({op, fields}: {op: any, fields: any[]}) {
  const active = (field: any) => stateOf(op.params?.[field.key]).value != null;
  const live = (field: any) => S.live?.op === op.id && S.live.key === field.key && !S.live.slot;
  const authored = fields.filter(active);
  const selected = fields.find(live) ?? authored[0] ?? fields.find(f => compound[widgetOf(f)] === compound.boundary) ?? fields[0];
  const c: CompoundCtx = {op, field:selected, state:stateOf(op.params?.[selected.key]), editable:true,
    bounds:operationPartBounds(op), kind:S.manifest!.kind(op.kind),
    onEdit:(f, value, reset) => edit({type:'toolpath', op}, f, value, reset)};
  const box = compound[widgetOf(selected)] === compound.containment;
  const picking = fields.some(live);
  const adjustable = geometryWorkflow(op).primary?.purpose === 'surface';
  const id = `limits-${op.id}`;
  return <div class={cx('pick', picking && 'live')}>
    <div class="phd">
      <span class="label">{box && fields.length === 1 ? 'Tool center box' : adjustable ? 'Additional trim' : 'Machining boundary'}</span>
      {fields.map(f => {
        const envelope = compound[widgetOf(f)] === compound.containment;
        const key = f.key;
        return <span key={key}>
          <button type="button" class="btn small" aria-pressed={live(f)} aria-describedby={`${id}-${key}`}
            onClick={() => opAction(op, 'live-field', {key, stop:live(f)})}>
            {live(f) ? 'Done picking' : envelope ? 'Fit box' : 'Pick loop'}
          </button>
          <FieldHelp id={`${id}-${key}`} help={envelope ? {
            title:'Fit box', figure:'windowLimit', text:'Keep the tool center inside the rectangle around the picked geometry. The box follows the tool direction.',
          } : {
            title:'Pick loop', figure:'loopLimit', text:'Trim the selected area with a closed loop or the outer rim of a face. Set containment and offset in Boundary settings. A new loop keeps those settings.',
          }} />
        </span>;
      })}
    </div>
    {authored.map(f => {
      const widget = widgetOf(f);
      const value = stateOf(op.params[f.key]).value;
      return <div key={f.key} class="chips">{compoundChips(widget, value, geoOf(setupOf(op))).map(chip =>
        <Chip key={chip.op} label={chip.label} onRemove={() => chipAction({...c, field:f, state:stateOf(op.params[f.key])}, widget, chip.op)} />
      )}</div>;
    })}
    {authored.length > 1 && <span class="warn">Remove one of the two limits.</span>}
    <details key={selected.key}><summary>{box ? 'Tool-view XY limits' : 'Boundary settings'}</summary>
      <CompoundControl c={c} widget={widgetOf(selected)} />
    </details>
  </div>;
}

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
  const meaning = selectionMeaning(role, op.params);
  const split = role.purpose === 'surface' || role.purpose === 'floor';
  const primary = faceSets.length > 0 || selectedScope(scopeOf(S.manifest, op.kind), targets);
  return <div class="sec">
    <Selection op={op} role={role} inProgress={drafting(op) || featuresLive(op)}>
      {modes.length > 0 && <SelectChoice op={op} label={modes.length === 1 && modes[0] === 'pockets' ? modeLabel(modes[0]) : 'Select'} pressed={featuresLive(op) || !drafting(op) && Boolean(targets.features?.length || targets.edges?.length)} />}
      <ItemChoices op={op} role={role} section={split ? 'faces' : undefined} disabled={guideInUse && !w.wallsWithGuides} />
    </Selection>
    <Features op={op} />
    {split && <div class="geo-sel">
      <span class="label">{meaning.boundary}</span>
      <div class="seg full geo-choice" role="group" aria-label={meaning.boundary}>
        <ItemChoices op={op} role={role} section="outlines" />
      </div>
    </div>}
    {w.rotaryBoundary && <div class="geo-sel">
      <span class="label">{w.rotaryBoundary.label}</span>
      <div class="seg full geo-choice" role="group" aria-label={w.rotaryBoundary.label}>
        <ItemChoices op={op} role={w.rotaryBoundary} disabled={!primary || !!meaning.boundaryProblem} />
      </div>
      {meaning.boundaryProblem && <span class={chains.length ? 'warn' : 'faint'}>{meaning.boundaryProblem}</span>}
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

export function GeometryWorkflow({op, surfaceSettings}: {op: any, surfaceSettings?: ComponentChildren}) {
  const w = geometryWorkflow(op);
  const {lists} = targetSpec(op);
  const stops = op.readouts?.limitNotes ?? [];
  return <>
    {w.axial ? <HoleSelection op={op} w={w} /> : <PrimarySelection op={op} w={w} />}
    {surfaceSettings}
    <GroupAllowances op={op} />
    {lists.length > 0 && <div class="sec"><MachiningLimit op={op} fields={lists} /></div>}
    {stops.length > 0 && <div class="sec"><details class="stops"><summary class="warn">{stops.length === 1 ? '1 note' : `${stops.length} notes`} on this path</summary>
      {stops.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}</details></div>}
  </>;
}
