// The open toolpath's properties, as Fusion's operation dialog: its tabs in
// the manifest's order (Tool, Geometry, Heights, Passes, Linking), one open
// at a time, each tab's fields drawn from the kind's schema. What went wrong
// sits under the tab, where it can grow without moving the fields under the
// cursor. Every edit applies at once and undoes.
import { chainsFor } from '../../contracts/chains.js';
import { kindChoice } from '../../contracts/proposals.js';
import { cutChips } from '../lib/cuts.ts';
import { compound } from '../../contracts/compound.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { changedFrom, problemStep, stepLine } from '../../contracts/opsteps.js';
import { depthLine } from '../../contracts/planes.js';
import { S, litSig, version, viewport } from '../app/state.ts';
import { updating } from '../app/plan.ts';
import { activeDial, closeDial, commitAngle, dial, toggleDialTurn } from '../app/angle.ts';
import { cutData, indexes, needsTargets, openStep, openTab, targetSpec, opGroups } from '../app/inspect.ts';
import { chooseWhole, draftNeedsOf, draftOf } from '../app/construct.ts';
import { explicitTargets, geometryWords, needsLine, scopeOf } from '../../contracts/construct.js';
import { edit, lookUpAngles, opAction, withPending } from '../app/edits.ts';
import { changeKindOf, deselect } from '../app/select.ts';
import { featureById, featuresBox, geoOf, pickMode, showPicks, untarget } from '../app/picking.ts';
import { activeChain } from '../app/chains.ts';
import { closingRoute, geometryCaps, geometryEditor, geometryItems, geometryKnown, geometryListHover, geometryLive, geometrySaving, geometrySources,
  geometryTargets, resumeGeometry, setGeometryEditor } from '../app/geometry.ts';
import { GeometryEditor } from './GeometryEditor.tsx';
import { clock, num, rotaryDirection, sentence } from '../lib/format.ts';
import { programmedFeeds } from '../lib/values.ts';
import { Check, IconButton, Input, cx } from './kit.tsx';
import { FeedTable, Fields, type FieldCtx } from './fields/Fields.tsx';
import { CompoundControl, chipAction, compoundChips, type CompoundCtx } from './fields/Compound.tsx';

const isTool = (f: any) => widgetOf(f) === 'tool';
const isHeights = (f: any) => compound[widgetOf(f)] === compound.heights;
const inFeedTable = (f: any) => f.table === 'feeds';

// Pointing at a chip lights its features on the part.
function light(ids: string[]) {
  showPicks(ids.flatMap((id) => featureById(id)?.faces ?? []));
}

function Chip({label, ids, onShow, onRemove, removeLabel}: {label: string, ids?: string[], onShow?: () => void, onRemove?: () => void, removeLabel?: string}) {
  const lit = ids?.some((id) => litSig.value.includes(id));
  return <span class={cx('chip', lit && 'lit')} onPointerEnter={ids ? () => light(ids) : undefined} onPointerLeave={ids ? () => light([]) : undefined}>
    <button type="button" tabIndex={onShow ? 0 : -1} onClick={onShow}>{label}</button>
    {onRemove && <button type="button" class="x" onClick={(e) => { e.stopPropagation(); onRemove(); }} aria-label={removeLabel ?? `Remove ${label}`} title={removeLabel ?? `Remove ${label}`}>×</button>}
  </span>;
}

// The Geometry tab: the face sets and edge chains the toolpath cuts, each
// picked in its own draft (GeometryEditor); the features box, whose clicks
// take recognized features; the stock contours box; and the other pick
// lists. A box takes clicks once it is clicked; nothing does as the tab opens.
function Targets({op}: {op: any}) {
  const {kind, t, lists} = targetSpec(op);
  const setup = S.doc.opSetup.get(op.id);
  const features = S.features.get(setup ?? viewport.active);
  const geo = geoOf(setup ?? viewport.active);
  const items = geometryItems(op);
  const caps = geometryCaps(op);
  // Faces are the list's face sets, so the features box leaves them out.
  const cuts = cutChips(S.manifest, {...op.targets, faces:[]}, features, geo);
  const listed = items.faceSets.length > 0 || items.origin === 'own' || items.origin === 'linked' || items.origin === 'auto';
  const needs = needsTargets(op, cuts.length > 0 || items.faceSets.length > 0);
  // Holes only: a click takes the one hole, or with Same diameter every
  // hole of its size along the tool, as Fusion's Select same diameter.
  const holeOnly = Boolean(t?.featureKinds?.length && t.featureKinds.every((k: string) => S.manifest!.feature(k).dimensions?.includes('{dia}')));
  const takesFeatures = featuresBox(op);
  const what = holeOnly ? 'Holes' : t?.featureKinds?.length ? 'Features' : 'Edges';
  // What a click on the part takes, named as Fusion names its selection types.
  const edgeFirst = Boolean(t?.edges?.length && t.featureKinds?.some((k: string) => /chamfer/.test(k)));
  const modes: [string, string][] = [
    ...(edgeFirst ? [['edges', 'Edges']] as [string, string][] : []),
    ...(t?.featureKinds?.length ? [['pockets', holeOnly ? 'Holes' : 'Pockets']] as [string, string][] : []),
  ];
  const current = modes.some(([key]) => key === pickMode(op)) ? pickMode(op) : modes[0]?.[0];
  const cutLive = S.cutLive === op.id;
  const stockChains = op.targets?.stockChains ?? [];
  const stockLive = Boolean(activeChain(op));
  const stops = op.readouts?.limitNotes ?? [];
  const editor = geometryEditor(op);
  // A click on a list switches its picking on, unless it was on a control in it.
  const box = (key: string) => (e: MouseEvent) => {
    if ((e.target as HTMLElement).closest('button, input, select, label, summary, fieldset')) return;
    opAction(op, 'live-field', {key});
  };
  return <>
    {(caps.faces || caps.chains.length > 0 || listed) && <div class="sec">
      <GeometryEditor targets={op.targets ?? {}} items={items} caps={caps} editor={editor} known={geometryKnown(op)}
        sources={geometrySources(op)} closing={closingRoute(op)} saving={geometrySaving(op)} picking={geometryLive(op)}
        onEditor={(next) => setGeometryEditor(op, next)} onTargets={(edit) => geometryTargets(op, edit)}
        onHover={(hover) => geometryListHover(op, hover)} onResume={() => resumeGeometry(op)} />
    </div>}
    {(takesFeatures || t?.stockContours || lists.length > 0) && <div class="sec">
      {takesFeatures && <div class={cx('pick', cutLive && 'live')} onClick={box('')}>
        <div class="phd"><span class="label">{what}</span>{cutLive && <span class="live-hint">Picking</span>}</div>
        <div class="chips">
          {cuts.map((c) => <Chip key={c.name} label={c.name} ids={c.ids} onShow={() => light(c.ids)} onRemove={() => untarget(op, c.entries)} removeLabel={`Stop cutting ${c.base}`} />)}
          {!cuts.length && <span class={cx('empty', needs && 'warn')}>{needs ? `No ${what.toLowerCase()} picked` : listed ? 'None' : 'Auto'}</span>}
        </div>
        {modes.length > 1 && <div class="picktype">
          <div class="seg full" role="group" aria-label="Select">{modes.map(([key, label]) =>
            <button type="button" key={key} aria-pressed={key === current} onClick={() => opAction(op, 'pick-type', {value:key})}>{label}</button>)}</div>
          {current === 'pockets' && !holeOnly && <Check checked={Boolean(S.samePlane)} onChange={(on) => opAction(op, 'same-plane', {value:on})}>Same plane faces</Check>}
        </div>}
        {holeOnly && <Check checked={Boolean(S.sameDia)} onChange={(on) => opAction(op, 'same-dia', {value:on})}>Same diameter</Check>}
      </div>}
      {t?.stockContours && <div class={cx('pick', stockLive && 'live')} onClick={box('__stock')}>
        <div class="phd"><span class="label">Stock contours</span>{stockLive && <span class="live-hint">Picking loops</span>}</div>
        <div class="chips">{stockChains.length ? stockChains.map((c: any, i: number) =>
          <Chip key={i} label={geo?.chainName?.(c) ?? `Loop · ${c.edges.length} edges`} onRemove={() => opAction(op, 'stock-remove', {index:i})} removeLabel="Remove stock contour" />)
          : <span class="empty">Setup stock</span>}</div>
      </div>}
      {lists.map((f: any) => {
        const widget = widgetOf(f);
        const control = compound[widget];
        const c: CompoundCtx = {op, field:f, state:stateOf(op.params?.[f.key]), editable:true, bounds:boundsOf(op), kind, onEdit:(field, value, reset) => edit({type:'toolpath', op}, field, value, reset)};
        const chips = compoundChips(c, widget, geo);
        const live = S.live?.op === op.id && S.live.key === f.key && !S.live.slot;
        return <div key={f.key} class={cx('pick', live && 'live')} onClick={box(f.key)}>
          <div class="phd"><span class="label">{control.title}</span>{live && <span class="live-hint">Picking</span>}</div>
          <div class="chips">{chips.length ? chips.map((chip) => <Chip key={chip.op} label={chip.label} onRemove={() => chipAction(c, widget, chip.op)} />) : <span class="empty">None</span>}</div>
          {control.editor && (control === compound.boundary || c.state.value != null) && <details><summary>{control === compound.boundary ? 'Machining boundary' : 'Setup XY limits'}</summary><CompoundControl c={c} widget={widget} /></details>}
        </div>;
      })}
    </div>}
    {stops.length > 0 && <div class="sec"><details class="stops"><summary class="warn">{stops.length === 1 ? '1 note' : `${stops.length} notes`} on this path</summary>
      {stops.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}</details></div>}
  </>;
}

const boundsOf = (op: any) => S.job!.setups?.find((s) => s.ops?.some((o) => o.id === op.id))?.partBounds;

// Which way the tool points while this toolpath cuts: setup Z, along a face
// or edge picked on the part (kept linked to it, and flippable), or typed
// rotary angles. Under it, the rotary position the plan used.
function Direction({op}: {op: any}) {
  dial.value;
  const current = activeDial();
  const ring = current?.op === op.id ? current : null;
  const o = op.orientation;
  const picking = S.orientPick === op.id;
  const pending = S.anglesPending === op.id;
  const picked = S.axisAngles?.get(op.id);
  const mode = picking ? 'part' : pending || o?.kind === 'rotary' ? 'angles' : !o ? 'setup' : 'part';
  const index = op.readouts?.rotaryIndex ?? (picked && Object.keys(picked).length ? picked : null);
  const angles = index ? Object.entries(index).map(([axis, v]) => `${axis.toUpperCase()} ${rotaryDirection(Number(v))}°`).join(' · ') : '';
  let at = angles;
  let detail: any = null;
  if (picking) detail = <div class="chips"><span class="empty faint">Pick a face or an edge on the part</span></div>;
  else if (mode === 'part') {
    const [what, id] = Object.entries(o.from ?? {})[0] ?? [];
    const label = what ? `${sentence(what)} ${id}` : angles || `Along ${o.axis.map((v: number) => num(v, 3)).join(', ')}`;
    if (!what && angles) at = '';
    // Pointing at the chip lights the face or edge it came from.
    const source = what ? `${what}-${String(id).replace(/^\D+-/, '')}` : '';
    detail = <div class="chips"><span class="chip" onPointerEnter={source ? () => light([source]) : undefined} onPointerLeave={source ? () => light([]) : undefined}>
      <button tabIndex={-1}>{label}</button><button class="x" onClick={() => opAction(op, 'direction-flip')} aria-label="Flip" title="Flip">⇅</button></span></div>;
  } else if (mode === 'angles') {
    const lower = Object.fromEntries(Object.entries(index ?? {}).map(([axis, v]) => [axis.toLowerCase(), v]));
    detail = <div class="fields">{(S.job!.rotaryAxes ?? []).map((axis: string) => {
      const value = ring && axis === 'A' ? ring.angle
        : o?.kind === 'rotary' ? o[axis.toLowerCase()] ?? 0 : lower[axis.toLowerCase()] ?? 0;
      const setAngle = (text: string) => {
        if (ring && axis === 'A') commitAngle(Number(text.replace(',', '.').trim()));
        else opAction(op, 'direction-angle', {axis, value:text});
      };
      return <div key={axis} class="fld"><label for={`dir-${axis}`}>{axis}</label><div class="box unit" style={{'--unit-w':'26px'} as any}>
        <Input id={`dir-${axis}`} class="num" inputMode="decimal" value={num(value, 3)} disabled={!!ring?.pending} onCommit={setAngle} /><span class="u">°</span></div></div>;
    })}</div>;
    at = '';
  }
  return <div class="sec">
    <span class="label">Tool direction</span>
    <div class="seg full" role="group" aria-label="Tool direction">
      {[['setup', 'Setup Z'], ['part', 'From part'], ['angles', 'Angles']].map(([value, label]) =>
        <button key={value} aria-pressed={mode === value} onClick={() => opAction(op, 'direction', {value})}>{label}</button>)}
    </div>
    {detail}
    {ring && <div class="acts">
      {ring.physical?.table && <button class="btn small" aria-pressed={ring.turn} onClick={toggleDialTurn}>Rotate part</button>}
      <button class="btn small quiet" onClick={closeDial}>Close dial</button>
    </div>}
    {ring && !ring.physical && <p class={cx('note', ring.error && 'warn')} role="status">{ring.error || 'Loading the A-axis dial…'}</p>}
    {at && <p class="note num">{at}</p>}
  </div>;
}

// The toolpath's tool as one row; choosing another opens the tool library.
// A tool the plan chose is not a choice: the library opens with none
// chosen, so taking that same tool pins it. A draft shows no tool until one
// is picked.
const chosenTool = (op: any) => op.toolSource === 'override' ? op.toolId : null;
const openTools = (op: any) => opAction({...op, toolId:chosenTool(op)}, 'tool-drawer');
function ToolPick({op, editable, id}: {op: any, editable: boolean, id: string}) {
  const draft = draftOf(op);
  const shown = draft ? chosenTool(op) : op.toolId;
  const t = shown && (S.job!.toolLibrary ?? []).find((tool: any) => tool.id === shown);
  return <button id={id} class={cx('toolpick', draft && !t && 'need')} disabled={!editable} title="Choose from the tool library" onClick={() => openTools(op)}>
    <span>{t ? `T${t.number} · ${t.description ?? t.name}` : op.enabled === false && op.toolSource === 'auto' && !draft ? 'Automatic' : 'No tool yet'}</span><em>{chosenTool(op) ? 'Change' : 'Choose'}</em>
  </button>;
}

// A draft's geometry, where its kind may run without picks: picked on the
// part, or the whole part chosen. The one place that choice is made; the
// picks themselves are made in the boxes under it.
function DraftScope({op}: {op: any}) {
  const d = draftOf(op);
  const scope = scopeOf(S.manifest, op.kind);
  if (!d || !scope.picks || !scope.whole) return null;
  const picked = explicitTargets(op.targets);
  return <div class="sec draftscope">
    <div class="seg full" role="group" aria-label="Geometry">
      <button type="button" aria-pressed={picked} onClick={() => { chooseWhole(op, false); if (featuresBox(op)) opAction(op, 'live-field', {key:''}); }}>
        {picked ? geometryWords(op.targets) : 'Pick on part'}</button>
      <button type="button" aria-pressed={!picked && d.whole} disabled={picked} onClick={() => chooseWhole(op, true)}>Whole part</button>
    </div>
  </div>;
}

// What stops the toolpath, said once, under the tabs. A draft is not
// stopped: it says what it still needs.
function Status({op, kind}: {op: any, kind: any}) {
  if (draftOf(op)) return <div class="sec"><div class="callout info">Draft · {needsLine(draftNeedsOf(op)) || 'Planning'}</div></div>;
  const {available, why} = S.manifest!.availability(op.kind);
  const off = op.enabled === false;
  // What stopped the feeds being worked out (a stickout the tool can't
  // reach to, say) comes first: it is usually why the plan failed.
  const calcNotes = off || op.status === 'generated' ? [] : op.calculationNotes ?? [];
  const r = op.refusal;
  const items: any[] = [];
  if (!available) items.push(<div class="callout">{kind?.name ?? op.kind} can't be planned here: {why}</div>);
  if (off) items.push(<div class="callout info">{op.switchedOff || 'This toolpath is switched off.'}</div>);
  for (const n of calcNotes) items.push(<div class="callout">{n}</div>);
  if (r && !off) {
    items.push(<div class="callout">
      <span><b>{r.title}</b>{r.detail && <><br />{r.detail}</>}</span>
      {(r.at?.xyz || r.actions?.some((a: any) => a.patch || a.setup || a.commands)) && <div class="acts">
        {r.at?.xyz && <button class="btn small" onClick={() => opAction(op, 'refusal-where')}>Show where</button>}
        {(r.actions ?? []).map((a: any, i: number) => a.patch || a.setup || a.commands ? <button key={i} class="btn small" onClick={() => opAction(op, 'patch', {index:i})}>{a.label}</button> : null)}
      </div>}
      {r.technical && <details><summary>Details</summary><p class="note">{r.technical}</p></details>}
    </div>);
  } else if (op.reason && !off && op.status !== 'generated') items.push(<div class="callout">{op.reason}</div>);
  // Collisions on a path it still made: one line each, which puts the
  // playhead on that move and lights its mark.
  // Each angle of a 3+2 roughing that cut nothing or could not plan.
  const visits = new Map((op.readouts?.visits ?? []).map((v: any) => [v.id, v]));
  for (const n of off ? [] : op.visitNotes ?? []) {
    const v: any = visits.get(n.visit);
    const at = v?.rotaryIndex ? Object.entries(v.rotaryIndex).map(([k, a]) => `${k.toUpperCase()}${rotaryDirection(Number(a))}°`).join(' ') : n.visit;
    items.push(<div class="callout">{at}: {n.reason ?? n.status}</div>);
  }
  if (op.errors?.length && !off) items.push(<div class="stack">{op.errors.map((e: any, i: number) =>
    <button key={i} class="opt err" onClick={() => opAction(op, 'collision', {index:i})}><span class="n">!</span><span><b>{e.text}</b></span></button>)}</div>);
  if (!items.length) return null;
  return <div class="sec">{items}</div>;
}

export function OpPane({op: raw}: {op: any}) {
  version.value;
  const op = withPending(raw);
  const draft = draftOf(raw);
  const needs = draftNeedsOf(raw);
  lookUpAngles(op);
  const manifest = S.manifest!;
  const kind = manifest.kind(op.kind);
  // The strategy reads as plain text by the name: it is chosen once, in the
  // add-toolpath picker, the one place a toolpath's kind is picked.
  const strategy = manifest.kindLabel(kindChoice(manifest, op));
  const title = strategy && !op.name.toLowerCase().includes(strategy.toLowerCase()) ? strategy : '';
  const {groups, values} = opGroups(op);
  const setup = S.doc.opSetup.get(op.id);
  const cutsCount = (op.targets?.features?.length ?? 0) + (op.targets?.faces?.length ?? 0) + (op.targets?.edges?.length ?? 0);
  const problem = problemStep(groups, op, {needsTargets:needsTargets(op, cutsCount > 0)});
  const open = openStep(op, groups);
  const changed = changedFrom(values);
  const tool = op.toolNumber != null ? `T${op.toolNumber} · ${op.toolDescription ?? ''}` : '';
  const what = 'features';
  const chains = chainsFor(op);
  const cutLine = [cutsCount ? `${cutsCount} ${cutsCount === 1 ? what.replace(/s$/, '') : what}` : '', chains.length ? `${chains.length} chain${chains.length === 1 ? '' : 's'}` : ''].filter(Boolean).join(' · ');
  const onEdit = (field: any, value: any, reset?: boolean) => edit({type:'toolpath', op:raw}, field, value, reset);
  const widgets: FieldCtx['widgets'] = {tool:(f, s, {id, editable}) => <ToolPick op={op} editable={editable} id={id} />};
  for (const name of Object.keys(compound)) {
    widgets[name] = (field, state, {editable}) => <CompoundControl widget={name}
      c={{op, field, state, editable, bounds:boundsOf(op), kind, onEdit}} />;
  }
  const fctx: FieldCtx = {scope:op.id, manifest, widgets, onEdit, live:true,
    context:{kind:op.kind, openChain:chains.some((c: any) => !c.closed), closedChain:chains.some((c: any) => c.closed)},
    valuePick:S.valuePick?.op === op.id ? S.valuePick.key : null,
    onValuePick:(field, on) => opAction(op, 'value-pick', on ? {key:field.key, pick:field.pick} : {})};
  const passes = op.readouts?.contourPasses ?? op.readouts?.borePasses;
  const cutter = S.job!.toolLibrary?.find((tool: any) => tool.id === op.toolId);
  const programmed = op.status === 'generated' ? programmedFeeds(passes, op.readouts?.programmedSpindleRpm, cutter?.flutes) : [];
  const group = groups.find(({step}: any) => step.id === open);
  const tilts = Boolean(S.job!.rotaryAxes?.length && indexes(kind));
  let body: any = null;
  if (group) {
    const {step, core, more} = group;
    const lead = core.filter(isTool);
    const feeds = [...core, ...more].filter(inFeedTable);
    const rest = [...core.filter((f: any) => !lead.includes(f)), ...more].filter((f: any) => !feeds.includes(f));
    // The chip it actually cuts, after chip thinning: the feed per tooth it
    // programs reads heavier than it is on a light radial pass.
    const chip = op.readouts?.chipLoad;
    body = <>
      {step.targets && <DraftScope op={raw} />}
      {step.targets && <Targets op={op} />}
      {lead.length > 0 && <div class="sec">
        <Fields fields={lead} values={values} ctx={fctx} />
        {!needs.tool && <div class="acts"><button class="btn small quiet" onClick={() => opAction(op, 'shop-tool')} title="Change its size, stickout and holder">Edit this tool in the Shop</button></div>}
      </div>}
      {lead.length > 0 && tilts && <Direction op={op} />}
      {feeds.length > 0 && <div class="sec">
        <FeedTable fields={feeds} values={values} scope={op.id} onEdit={onEdit} live />
        {programmed.length > 0 ? <details open><summary>Programmed spindle and feeds</summary>
          {programmed.map(([label, value]) => <div key={label} class="kv"><span>{label}</span><span class="num">{value}</span></div>)}
        </details> : Number.isFinite(chip) && <p class="chipline">Chip {num(chip, 3)} {op.readouts.chipLoadUnit ?? 'mm/tooth'}</p>}
      </div>}
      {rest.length > 0 && <div class="sec"><Fields fields={rest} values={values} ctx={fctx} /></div>}
    </>;
  }
  // The cut as the machine will see it, and what the plan says about this
  // toolpath. How the feeds were worked out stays out of the pane.
  const stops = op.readouts?.limitNotes ?? [];
  const readouts = cutData(op.readouts, programmed.length > 0);
  const notes = [...(op.readouts?.fixtureNote ? [op.readouts.fixtureNote] : []), ...(op.readouts?.operationNotes ?? []).filter((n: string) => !stops.includes(n))];
  const time = op.playbackTime ?? op.time;
  const offLabel = op.enabled === false ? 'Switch on' : 'Switch off';
  return <>
    <div class="phead">
      <h2 title={op.name}>{op.name}{title && <small>{title}</small>}</h2>
      {time > 0 && <span class="num">{clock(time)}</span>}
      <IconButton icon="edit" label="Change toolpath kind" onClick={() => changeKindOf(op.id)} />
      {!draft && <IconButton icon="power" label={offLabel} pressed={op.enabled === false} onClick={() => opAction(raw, 'toggle')} />}
      <IconButton icon="trash" label="Delete toolpath" onClick={() => opAction(raw, 'delete')} />
      <IconButton icon="close" label="Close (Esc)" onClick={deselect} />
    </div>
    {updating(op.id) ? <div class="busybar" role="progressbar" aria-label="Updating this toolpath"><i /></div> : <div class="busybar" style={{background:'none'}} />}
    <nav class="tabs" role="tablist">{groups.map((g: any) => {
      const {step, core, more} = g;
      const dot = [...core, ...more].some(changed) || core.some(isTool) && op.toolSource === 'override';
      const line = stepLine(g, values, {tool, cuts:cutLine, isTool, extra:core.some(isHeights) ? depthLine(op) : ''});
      // A draft's tabs mark the inputs it still needs, as inputs, not faults.
      const need = draft && (needs.tool && core.some(isTool) || needs.geometry && step.targets);
      return <button key={step.id} role="tab" aria-selected={step.id === open} class={cx(draft ? need && 'need' : problem === step.id ? 'warn' : dot && 'changed')} title={line}
        onClick={() => openTab(step.id)}>{step.label}</button>;
    })}</nav>
    <div class="pbody">
      {body}
      <Status op={op} kind={kind} />
      {(readouts.length > 0 || notes.length > 0) && <div class="sec"><details><summary>Cutting data</summary><div class="stack" style={{marginTop:'8px'}}>
        {readouts.map(([label, value]) => <div key={label} class="kv"><span>{label}</span><span class="num">{value}</span></div>)}
        {notes.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}
      </div></details></div>}
    </div>
  </>;
}
