// Geometry roles share selection actions and rows. Axial sites and swarf
// synchronization retain the controls their input requires.
import { useId, useLayoutEffect, useState } from 'preact/hooks';
import { limitLoops, withLimitLoops, type LoopRole } from '../lib/loopTargets.ts';
import type { ComponentChildren } from 'preact';
import { compound } from '../../contracts/compound.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { explicitTargets, geometryWords, scopeOf, selectedScope } from '../../contracts/construct.js';
import { compoundChips, cutChips } from '../lib/cuts.ts';
import { emptyContourPick } from '../lib/geometryEdit.ts';
import { addChoices, choiceState, featureModes, itemChosen, itemLabel, modeLabel, modeWidens, selectionMeaning, type GeometryRole } from '../lib/geometryFlow.ts';
import { S, litSig, viewport } from '../app/state.ts';
import { targetSpec } from '../app/inspect.ts';
import { edit, opAction } from '../app/edits.ts';
import { draftOf } from '../app/construct.ts';
import { featureById, geoOf, operationPartBounds, pickBox, pickDone, pickMode, showPicks, targetsOf, untarget } from '../app/picking.ts';
import { activeChain } from '../app/chains.ts';
import { boundaryOf, boundaryRequest, observeBoundary, acceptAlignment, canPickWallRun, chooseContourPick, chooseScope, choosePicking, chooseWallRun, closingRoutes, coplanarPicks, geometryCaps, geometryEditor, geometryFaceDetail, geometryItems, geometryKnown, geometryListHover, geometryLive, geometrySaving,
  geometrySources, geometryTargets, geometryWorkflow, pauseGeometry, resumeGeometry, seatPicks, setContourLoops, setGeometryEditor, setWallPicking, wallRuns, wrappedEndPicks } from '../app/geometry.ts';
import { faceSources } from '../lib/reuseFaces.ts';
import { GeometryDraftActions, GeometryEditor } from './GeometryEditor.tsx';
import { AxialGeometry } from './AxialGeometry.tsx';
import { GroupAllowances } from './GeometryGroups.tsx';
import { TraceGuide, SlotGuides } from './TraceGuide.tsx';
import { SwarfGuides } from './SwarfGeometry.tsx';
import { Required, useConfig } from './Config.tsx';
import { geometryId, boundaryWidget, limitSelection } from './operationConfig.ts';
import { FieldHelp } from './fields/FieldHelp.tsx';
import { ResetButton, type FieldCtx } from './fields/Fields.tsx';
import { Check, cx } from './kit.tsx';
import { CompoundControl, chipAction, type CompoundCtx } from './fields/Compound.tsx';

type Workflow = ReturnType<typeof geometryWorkflow>;

// Pointing at a chip lights its features on the part.
export function light(ids: string[]) {
  showPicks(ids.flatMap((id) => featureById(id)?.faces ?? []));
}

function Chip({label, ids, onShow, onLeave, onRemove, removeLabel}: {
  label: string, ids?: string[], onShow?: () => void, onLeave?: () => void, onRemove?: () => void, removeLabel?: string,
}) {
  const lit = ids?.some((id) => litSig.value.includes(id));
  const enter = ids ? () => light(ids) : onShow;
  const leave = ids ? () => light([]) : onLeave;
  return <span class={cx('chip', lit && 'lit')} onPointerEnter={enter} onPointerLeave={leave}>
    {onShow ? <button type="button" onClick={onShow} onFocus={enter} onBlur={leave}>{label}</button> : <span>{label}</span>}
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

function enterPicker(op: any, action: string, options: object) {
  pauseGeometry(op);
  opAction(op, action, options);
}

function leavePicker(op: any) {
  if (geometryLive(op)) pauseGeometry(op);
  else if (pickBox(op)) pickDone();
  else if (S.valuePick?.op === op.id) opAction(op, 'value-pick');
  geometryListHover(op, null);
}

// ---------- shared pieces ----------

const roleIcon = {
  area:'M3 6l9-4 9 4-9 5zM3 11l9 5 9-5M3 16l9 5 9-5',
  stock:'M3 7l9-5 9 5v10l-9 5-9-5zM3 7l9 5 9-5m-9 5v10',
  limit:'M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6M7 7h10v10H7z',
};

function GeometryRoleCard({op, role, title, summary, compact, defaultOpen = false, picking = false, children}: {
  op: any, role: keyof typeof roleIcon, title: string, summary: string, compact?: string, defaultOpen?: boolean, picking?: boolean, children: ComponentChildren,
}) {
  const id = useId();
  const inputs = useConfig();
  const input = role === 'area' ? inputs.get(geometryId(op)) : undefined;
  const [open, setOpen] = useState(defaultOpen);
  const toggle = () => {
    // A draft remains available in its card after another role takes focus.
    if (!open || picking || role === 'area' && S.valuePick?.op === op.id) leavePicker(op);
    setOpen(!open);
  };
  return <section class={cx('geometry-role', `geometry-${role}`, open && 'open', picking && 'picking')}>
    <button type="button" id={input?.id ?? id + '-toggle'} data-missing={input?.missing || undefined} class="geometry-role-head" aria-expanded={open} aria-controls={id}
      aria-label={title} aria-describedby={`${id}-summary`} onClick={toggle}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d={roleIcon[role]} /></svg>
      <strong>{title}<Required field={input} /></strong>
      <span class="geometry-role-value" id={`${id}-summary`} title={summary}
        style={compact ? {whiteSpace:'normal', textAlign:'right', overflowWrap:'anywhere'} : undefined}>{compact || summary}</span>
      <span class="geometry-role-glyph" aria-hidden="true">{open ? '−' : '+'}</span>
    </button>
    <div id={id} data-config-toggle={input?.id ?? id + '-toggle'} class="geometry-role-body" hidden={!open}>{children}</div>
  </section>;
}

function selectionScope(op: any) {
  const scope = scopeOf(S.manifest, op.kind);
  const targets = targetsOf(op);
  const selected = selectedScope(scope, targets);
  return {scope, whole:choiceState({
    explicit:explicitTargets(targets) && !selected,
    inProgress:drafting(op) || featuresLive(op),
    scope:selected || scope.whole && !scope.filter && !draftOf(op) &&
      Object.keys(targets).every((key) => key === 'stockChains'),
  }).scope};
}

function Selection({op, role, showMethods, setShowMethods, children}: {
  op: any, role: GeometryRole, showMethods: boolean, setShowMethods: (show: boolean) => void, children: ComponentChildren,
}) {
  const {scope, whole} = selectionScope(op);
  const area = scope.id === 'setup-model' && geometryWorkflow(op).stockOutline;
  const {heading, band} = selectionMeaning(role, op.params);
  const help = role.purpose === 'slotGuide' ? {
    title:'Slot geometry',
    text:'Choose a keyway outline, a centerline and width, or two matching rims. Use tangent lines and arcs. The first guide sets the end order. Closed channels preserve the island. The opening cut engages the full tool diameter.',
  } : role.purpose === 'traceGuide' ? {
    title:heading!,
    text:stateOf(op.params?.depthFrom).value === 'surface'
      ? 'Pick the receiving faces. Use a chain or draw a guide. Projection stops at openings, folds and hidden faces. Split the guide or change the tool axis to resolve these.'
      : 'Edges follow a directed chain. Faces and Face Contours follow their borders. Choose Project onto faces to engrave a separate guide on a curved surface.',
  } : role.purpose === 'guidedSurface' ? {
    title:'Guided finish',
    text:'Use a ball mill on a continuous surface facing the tool. Pick opposite open edge chains or two nested loops. The rows progress from the first guide to the second. Set the tool axis separately. Split the strip at openings or folds.',
  } : role.purpose === 'surface' ? {
    title:heading!, figure:'surfaceSelection',
    text:'Pick faces for cutter contact. The tip can travel beyond a tilted face. Use Edges to keep the cutter inside a closed outline. Use Face Contours to replace previous picks with projected borders.',
  } : role.purpose === 'floor' ? {
    title:heading!, figure:'floorSelection',
    text:'Pick a level face square to the tool, or a pocket for its floor. Pick a rim to use the matching floor, or bound the area with edges. Use Face Contours to replace earlier picks with face borders.',
  } : role.purpose === 'profile' ? {
    title:'Contours', figure:'profileSelection',
    text:'Pick one edge of a closed contour. Use Pick mode for an open chain or a single edge. Wall faces and Face Contours are also available.',
  } : band ? {
    title:'Rotary band', figure:'rotarySelection',
    text:'The faces set the extent of the passes. The cutter can run over other faces within that band.' + (role.purpose === 'rotaryFinish' ? ' For selected surface contact and a closed boundary, choose Along the axis and Zig-zag.' : ''),
  } : role.purpose === 'rotaryFinish' ? {
    title:'Rotary surfaces', figure:'rotarySelection',
    text:'Along the axis with Zig-zag follows the selected surfaces. Use a closed contour to trim the passes further. Other layouts use the faces to set a band.',
  } : area ? {
    title:'Machining area', figure:'roughingArea',
    text:`Setup model includes reachable pockets and extra stock around the part.${role.featureModes?.includes('pockets') ? ' Pockets selects the floor face when no pocket is recognized.' : ''} Face Contours uses face borders. Stock contours describe the blank. Boundary trims the machining area.`,
  } : role.faceCompletion === 'wrappedEnds' ? {
    title:'Cylindrical pocket floor', figure:'wrappedSelection',
    text:'Faces selects a curved floor and optional tangent ends. Closed contour uses edges at one radius, including both rims of a full groove. It limits one face or replaces a multi-face selection. Face Contours traces face borders.',
  } : role.inputs.includes('faceContours') ? {
    title:role.label,
    text:`Use ${itemLabel(role, 'chain')} to join picked edges into a path. Face Contours traces the borders of picked faces.${role.inputs.includes('faces') ? ' Use Faces for the surfaces themselves.' : ''}`,
  } : null;
  const helpId = help ? `selection-${op.id}` : undefined;
  const scopeId = scope.whole ? `geometry-scope-${op.id}` : undefined;
  const showChoices = showMethods || !whole;
  return <div class="geo-sel">
    {help && <FieldHelp id={helpId!} help={help} control={scopeId} />}
    {scope.whole && <div class="seg full geo-choice geometry-scope" role="group" aria-label="Scope">
      <button id={scopeId} type="button" aria-pressed={whole && !showMethods} aria-describedby={helpId} disabled={geometrySaving(op) || !!targetsOf(op).slotGuides?.length}
        onClick={() => { setShowMethods(false); chooseScope(op); }}>{scope.label}</button>
      <button type="button" aria-pressed={showChoices} aria-describedby={helpId}
        onClick={() => {
          if (!featuresLive(op) && !geometryLive(op)) leavePicker(op);
          setShowMethods(true);
        }}>Selection</button>
    </div>}
    {showChoices && <div class="seg full geo-choice geometry-methods" role="group" aria-label={heading} aria-describedby={helpId}>
      {children}
    </div>}
  </div>;
}

const SelectChoice = ({op, pressed, label}: {op: any, pressed: boolean, label: string}) =>
  <button type="button" aria-pressed={pressed} disabled={drafting(op) || geometrySaving(op) || !!targetsOf(op).slotGuides?.length || Boolean(targetsOf(op).faceContours)}
    title={targetsOf(op).faceContours ? 'Remove Face Contours before selecting features' : undefined}
    onClick={() => choosePicking(op)}>{label}</button>;

function ItemChoices({op, role, disabled, section}: {op: any, role: GeometryRole, disabled?: boolean, section?: 'faces' | 'outlines'}) {
  const {draft} = geometryEditor(op);
  const targets = targetsOf(op);
  const busy = Boolean(disabled || draft && !emptyContourPick(draft) || geometrySaving(op));
  const linked = typeof targets.chainSource === 'string';
  const projected = role.purpose === 'traceGuide' && stateOf(op.params?.depthFrom).value === 'surface';
  const allowed = addChoices(role).filter(k => !projected || k !== 'faceContours');
  const choices = (['faces', 'chain', 'faceContours'] as const)
    .filter(kind => allowed.includes(kind) && (!section || (section === 'faces') === (kind === 'faces')));
  return <>{choices.map((kind) =>
    <button key={kind} type="button" aria-pressed={!featuresLive(op) && itemChosen(kind, targets, draft)} disabled={busy || !!targets.slotGuides?.length || kind === 'chain' && (linked || Boolean(targets.traceGuide?.length))}
      aria-describedby={role.inputs.includes('faceContours') ? `selection-${op.id}` : undefined}
      title={kind === 'chain' && !role.inputs.includes('faceContours') && role.chainKinds?.length === 1 ? `Pick edges to form ${role.chainKinds[0] === 'closed' ? 'a closed contour' : 'an open chain'}` : undefined}
      onClick={() => choosePicking(op, kind)}>
      {projected ? kind === 'faces' ? 'Receiving faces' : 'Guide edges' : itemLabel(role, kind)}
    </button>)}</>;
}

function Items({op, chainRoles, chainTitle}: {op: any, chainRoles?: readonly string[], chainTitle?: string}) {
  const draft = geometryEditor(op).draft;
  const known = geometryKnown(op);
  const sets = draft && draft.kind !== 'chain' ? faceSources(S.job?.setups ?? [], op.id, known.faces) : [];
  return <GeometryEditor boundary={boundaryOf(op)} faceSources={sets} targets={targetsOf(op)} items={geometryItems(op)} caps={geometryCaps(op)} editor={geometryEditor(op)} known={known}
    sources={chainRoles || targetsOf(op).slotGuides?.length || targetsOf(op).traceGuide?.length ? [] : geometrySources(op)} closures={closingRoutes(op)} wallRuns={wallRuns(op)} onWallRun={(run) => chooseWallRun(op.id, run)}
    onWallPicking={canPickWallRun(op) ? (enabled) => setWallPicking(op, enabled) : undefined}
    meaning={selectionMeaning(geometryWorkflow(op).primary, op.params)} faceDetail={(ids) => geometryFaceDetail(op, ids)}
    saving={geometrySaving(op)} picking={geometryLive(op)} chainRoles={chainRoles} chainTitle={chainTitle}
    coplanar={coplanarPicks(op)} seats={seatPicks(op)} ends={wrappedEndPicks(op)} onEditor={(next) => setGeometryEditor(op, next)} onTargets={(e) => geometryTargets(op, e)}
    onContourPick={(mode) => chooseContourPick(op, mode)}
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
  const widens = live && modeWidens(mode);
  const showModes = live && (modes.length > 1 || widens);
  if (!label && !cuts.length && !showModes && !customFilter) return null;
  return <div class={cx('pick', live && 'live')} onClick={modes.length ? boxClick(op, '') : undefined}>
    {label && <span class="label">{label}</span>}
    {/* Keep the click mode above the list as selected features wrap. */}
    {showModes && <div class="picktype">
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
  const picker = activeChain(op);
  const live = picker?.role === role;
  const loopLabel = (chain: typeof chains[number]) => geo?.chainName?.(chain) ?? `Loop · ${chain.edges.length} edges`;
  const chips = chains.map((chain, i) => <Chip key={i} label={loopLabel(chain)}
    onShow={() => geometryListHover(op, {chain, limit:holes ? 'limit' : 'stock'})}
    onLeave={() => geometryListHover(op, null)}
    onRemove={() => {
      geometryListHover(op, null);
      opAction(op, 'loop-remove', {index:i, role});
    }} removeLabel={holes ? 'Remove hole boundary' : 'Remove stock contour'} />);
  if (!holes) {
    const summary = chains.length === 1 ? loopLabel(chains[0]) : chains.length ? `${chains.length} contours`
      : live ? 'Pick outline' : 'Setup stock';
    return <GeometryRoleCard op={op} role="stock" title={label} summary={summary} picking={live}>
      <div class="seg full geo-choice" role="group" aria-label={label}>
        <button type="button" aria-pressed={!chains.length && !live} disabled={picker?.saving}
          onClick={() => {
            leavePicker(op);
            if (chains.length) {
              geometryTargets(op, {targets:withLimitLoops(targetsOf(op), role, [])});
            }
          }}>Setup stock</button>
        <button type="button" aria-pressed={live || chains.length > 0} disabled={picker?.saving}
          onClick={() => live ? pickDone() : enterPicker(op, 'pick-loop', {role})}>{live ? 'Done picking' : 'Pick contour'}</button>
      </div>
      {chains.length > 0 && <div class="chips">{chips}</div>}
    </GeometryRoleCard>;
  }
  return <div class={cx('pick', live && 'live')}>
    <div class="phd">
      <button type="button" class="label" aria-pressed={live} onClick={() => opAction(op, 'pick-loop', {role})}>{label}</button>
      {live && <span class="live-hint">Picking loops</span>}
    </div>
    <div class="chips">{chains.length ? chips : <span class="empty">No boundary</span>}</div>
  </div>;
}

// The operator can draw one additional boundary. A closed loop follows
// the picked trim. A box is axis-aligned in the current tool view. The
// host keeps their inputs separate and only one can be active at a time.
function compoundContext(op: any, field: any): CompoundCtx {
  return {op, field, state:stateOf(op.params?.[field.key]), editable:true, bounds:operationPartBounds(op),
    kind:S.manifest!.kind(op.kind), onEdit:(f, value, reset) => edit({type:'toolpath', op}, f, value, reset)};
}

function MachiningLimit({op, fields}: {op: any, fields: any[]}) {
  const {active, live, authored, selected} = limitSelection(op, fields);
  const pickable = fields.filter(f => f.pickList);
  const c = compoundContext(op, selected);
  const box = compound[widgetOf(selected)] === compound.containment;
  const picking = fields.some(live);
  const id = `limits-${op.id}`;
  const geo = geoOf(setupOf(op));
  const chips = authored.flatMap(field => {
    const value = stateOf(op.params[field.key]).value;
    const edges = value?.source?.edges ?? value?.edges;
    return compoundChips(widgetOf(field), value, geo).map(chip => ({...chip, field, edges}));
  });
  const summary = chips.length === 1 ? chips[0].label : chips.length > 1 ? `${chips.length} limits`
    : picking ? box ? 'Pick geometry for box' : 'Pick closed loop' : 'None';
  const clear = (field: any) => chipAction(compoundContext(op, field), widgetOf(field), 'clear');
  return <GeometryRoleCard op={op} role="limit" title="Boundary" summary={summary} picking={picking}>
    <div class="seg full geo-choice" role="group" aria-label="Boundary method">
      <button type="button" aria-pressed={!picking && !authored.length} onClick={() => {
        leavePicker(op);
        for (const field of fields) clear(field);
      }}>None</button>
      {pickable.map(f => {
        const envelope = compound[widgetOf(f)] === compound.containment;
        const key = f.key;
        return <button key={key} id={`${id}-${key}-picker`} type="button"
          aria-pressed={live(f) || active(f)} aria-describedby={`${id}-${key}`}
          disabled={!live(f) && authored.some(other => other !== f)}
          onClick={() => enterPicker(op, 'live-field', {key, stop:live(f)})}>
          {live(f) ? 'Done picking' : envelope ? 'Fit box' : 'Pick loop'}
        </button>;
      })}
    </div>
    {pickable.map(f => <FieldHelp key={f.key} id={`${id}-${f.key}`} control={`${id}-${f.key}-picker`} help={compound[widgetOf(f)] === compound.containment ? {
      title:'Fit box', figure:'windowLimit', text:'Keep the tool center inside the rectangle around the picked geometry. The box follows the tool direction.',
    } : {
      title:'Pick loop', figure:'loopLimit', text:'Trim the selected area with a closed loop or the outer rim of a face. Set containment and offset in Boundary settings. A new loop keeps those settings.',
    }} />)}
    {chips.length > 0 && <div class="chips">{chips.map(({label, field, edges}) =>
      <Chip key={field.key} label={label}
        onShow={edges?.length ? () => geometryListHover(op, {chain:{edges, closed:true}, limit:'limit'}) : undefined}
        onLeave={() => geometryListHover(op, null)}
        onRemove={() => { geometryListHover(op, null); clear(field); }} />)}</div>}
    {authored.length > 1 && <span class="warn">Remove one of the two limits.</span>}
    <details key={selected.key} open={authored.includes(selected) || Boolean(S.live?.parallel && picking) || undefined}>
      <summary>{box ? 'Tool-view XY limits' : 'Boundary settings'}</summary>
      <CompoundControl c={c} widget={widgetOf(selected)} />
    </details>
  </GeometryRoleCard>;
}

interface EditorProps {op: any, w: Workflow}

function HoleSelection({op, w}: EditorProps) {
  const targets = op.targets;
  return <AxialGeometry key={`${S.preview?.baseId ?? S.jobId}:${op.id}:${targets?.axial?.mode ?? targets?.filter ?? ''}`} op={op} geometry={w.spec}>
    {w.holeCenters && <LoopLimit op={op} role="holeCenters" label={w.holeCenters.label} />}
  </AxialGeometry>;
}

function PrimarySelection({op, w}: EditorProps) {
  const [showMethods, setShowMethods] = useState(false);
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
  const {scope, whole} = selectionScope(op);
  const featureChips = cutChips(S.manifest, {...targets, faces:[]}, S.features.get(setupOf(op)), geoOf(setupOf(op)));
  const featureSummary = featureChips.length === 1 && !faceSets.length && !chains.length ? featureChips[0].name : '';
  const draft = geometryEditor(op).draft;
  const choosing = featuresLive(op) || geometryLive(op);
  const projected = role.purpose === 'traceGuide' && stateOf(op.params?.depthFrom).value === 'surface';
  const linkedChains = projected ? chains.length : 0;
  const compact = projected && !draft && !featureSummary
    ? geometryWords(targets, {compact:true, linkedChains}) : undefined;
  const summary = whole && !showMethods ? scope.label : draft ? 'Selection pending'
    : featureSummary || geometryWords(targets, {linkedChains}) || (Array.isArray(targets.filter) ? targets.filter.join(', ') : targets.filter)
      || 'Pick on model';
  return <GeometryRoleCard op={op} role="area" title={meaning.heading ?? role.label} summary={summary} compact={compact} defaultOpen picking={choosing}>
    <Selection op={op} role={role} showMethods={showMethods} setShowMethods={setShowMethods}>
      {modes.length > 0 && <SelectChoice op={op} label={modes.length === 1 && modes[0] === 'pockets' ? modeLabel(modes[0]) : 'Select'} pressed={featuresLive(op) || !drafting(op) && Boolean(targets.features?.length || targets.edges?.length)} />}
      <ItemChoices op={op} role={role} section={split ? 'faces' : undefined} disabled={guideInUse && !w.wallsWithGuides} />
    </Selection>
    <Features op={op} />
    {split && (showMethods || !whole) && <div class="geo-sel">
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
    {role.purpose === 'slotGuide' && <SlotGuides key={op.id} op={op} disabled={busy} />}
    {role.purpose === 'traceGuide' && <TraceGuide key={op.id} op={op} disabled={busy} />}
    {role.purpose === 'guidedSurface' && <>
      <span class="faint">Pick the surface and two opposite edge chains or nested loops. Cuts follow the guides. Rows advance from the first guide to the second.</span>
      {targets.chains?.length === 2 && !targets.chainSource && <div class="acts">
        <button type="button" class="btn small" disabled={busy}
          onClick={() => geometryTargets(op, {targets:{...targets, chains:[...targets.chains].reverse()}})}>Swap guides</button>
      </div>}
    </>}
    {role.purpose === 'flank' && guides.length > 0 && <SwarfGuides key={op.id} op={op} disabled={busy} />}
  </GeometryRoleCard>;
}

export const isGeometrySwitch = (field: any) =>
  field.step === 'geometry' && field.family === 'geometry' && field.type === 'bool' && field.editable && !field.visibleWhen;

export function GeometryWorkflow({op, surfaceSettings, switches}: {
  op: any, surfaceSettings?: ComponentChildren,
  switches: {field: any, state: any, onEdit: FieldCtx['onEdit']}[],
}) {
  const w = geometryWorkflow(op);
  const {lists} = targetSpec(op);
  const limits = lists.filter(boundaryWidget);
  const stops = op.readouts?.limitNotes ?? [];
  return <>
    <div class="geometry-roles">
      {w.axial ? <HoleSelection op={op} w={w} /> : <PrimarySelection op={op} w={w} />}
      {w.stockOutline && <LoopLimit op={op} role="stockOutline" label={w.stockOutline.label} />}
      {limits.length > 0 && <MachiningLimit op={op} fields={limits} />}
      {switches.map(({field, state, onEdit}) => <div key={field.key} class="geometry-switch">
        <label>
          <span>{field.label}</span>
          <input type="checkbox" checked={state.value === true} disabled={state.awaitingInitialValue}
            onChange={(e) => onEdit(field, e.currentTarget.checked)} />
        </label>
        {state.source === 'override' && <ResetButton field={field} state={state} unit="" onEdit={onEdit} />}
      </div>)}
    </div>
    {surfaceSettings}
    <GroupAllowances op={op} />
    {lists.filter((field: any) => !boundaryWidget(field)).map((field: any) =>
      <div class="sec" key={field.key}>
        <span class="label">{field.label}</span>
        <CompoundControl c={compoundContext(op, field)} widget={widgetOf(field)} />
      </div>)}
    {stops.length > 0 && <div class="sec"><details class="stops"><summary class="warn">{stops.length === 1 ? '1 note' : `${stops.length} notes`} on this path</summary>
      {stops.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}</details></div>}
  </>;
}
