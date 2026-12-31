// The open toolpath's properties. Each tab contains the kind's visible
// manifest fields, with plan feedback below so it cannot displace a control
// under the pointer during an edit.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks';
import { api } from '../api.ts';
import { previewEdit } from '../app/preview.ts';
import { adaptiveCoverage, exteriorDepth } from '../../contracts/adaptive.js';
import { compound } from '../../contracts/compound.js';
import { toWork } from '../../contracts/items.js';
import { fluteLength, jobToolChoices, sharesMount } from '../../contracts/drawer.js';
import { matchesVisibility, stateOf, widgetOf } from '../../contracts/fields.js';
import { timingLabel, timingTitle } from '../../contracts/feedback.js';
import { changedFrom, operationSteps, problemStep, roughingOrderLine, stepLine } from '../../contracts/opsteps.js';
import { chamferGaps, cutDepthComparison, cutGaps, depthLine, firstCutGap, pathNotes } from '../../contracts/planes.js';
import { clearanceGroups } from '../../contracts/status.js';
import { S, version, viewport } from '../app/state.ts';
import { keptRow, updating } from '../app/plan.ts';
import { operationPartBounds } from '../app/picking.ts';
import { inspectCutGaps, inspectTarget } from '../app/machiningTarget.ts';
import { planWarning, previousTimes } from '../app/feedback.ts';
import { activeDial, angleInputs, closeDial, commitAngle, dial, directionIndex, toggleDialTurn } from '../app/angle.ts';
import { cutData, indexes, needsTargets, openStep, openTab, opGroups, opPickStep, toolChosen, toolField, toolpathFieldWarnings } from '../app/inspect.ts';
import { draftNeedsOf, draftOf } from '../app/construct.ts';
import { materialChosen, materialRecords, toolTypes } from '../app/shop.ts';
import { needsLine, scopeSummary } from '../../contracts/construct.js';
import { edit, lookUpAngles, opAction, refusalLocation, withPending } from '../app/edits.ts';
import { changeKindOf, deselect, openPanel } from '../app/select.ts';
import { GeometrySelectionActions, GeometryWorkflow, isGeometrySwitch, light } from './GeometryWorkflow.tsx';
import { MachiningTargetView } from './MachiningTarget.tsx';
import { clock, num, rotaryDirection, rotaryIndexLabel, sentence } from '../lib/format.ts';
import { geometryWorkflow, partScene, surfaceGroupRole, wrappedEndPicks } from '../app/geometry.ts';
import { wrappedExtent } from '../lib/geometryEdit.ts';
import { point3, pointFrame, pointText } from '../lib/partPoint.ts';
import { programmedFeeds } from '../lib/values.ts';
import { recipeValue, toolRecipeRows } from '../lib/toolRecipe.ts';
import { IconButton, Input, cx } from './kit.tsx';
import { Mounted, rackScale } from './drawings.tsx';
import { fieldsByFamily, motionTime, OperationGuide, OperationMotion, OperationSection } from './OperationSettings.tsx';
import { FeedTable, Fields, type FieldCtx } from './fields/Fields.tsx';
import { Config, ConfigNeeds, configField, Required } from './Config.tsx';
import { operationConfig } from './operationConfig.ts';
import { CompoundControl } from './fields/Compound.tsx';

const isTool = (f: any) => widgetOf(f) === 'tool';
const isHeights = (f: any) => compound[widgetOf(f)] === compound.heights;
const inFeedTable = (f: any) => f.table === 'feeds';


// Which way the tool points while this toolpath cuts: setup Z, along a face
// or edge picked on the part (kept linked to it, and flippable), or typed
// rotary angles. Under it, the rotary position the plan used.
function Direction({op}: {op: any}) {
  // Entering or cancelling a pick changes local state while the saved
  // operation and the rotary dial both stay unchanged.
  version.value;
  dial.value;
  const current = activeDial();
  const ring = current?.op === op.id ? current : null;
  const o = op.orientation;
  const pick = S.orientPick?.op === op.id ? S.orientPick : null;
  const saving = pick?.phase === 'saving';
  const sourcePick = configField({id:'direction-pick', label:'Tool direction', required:pick?.phase === 'ready', present:!pick});
  const pending = S.anglesPending === op.id;
  const mode = pick ? 'part' : pending || o?.kind === 'rotary' ? 'angles' : !o ? 'setup' : 'part';
  const index = directionIndex(op);
  const angles = index ? Object.entries(index).map(([axis, v]) => rotaryIndexLabel(axis, Number(v))).join(' · ') : '';
  let at = angles;
  let detail: any = null;
  if (mode === 'part') {
    const [what, id] = Object.entries(o?.from ?? {})[0] ?? [];
    const label = what ? `${sentence(what)} ${String(id).replace(/^\D+-/, '')}`
      : o?.axis ? angles || `Along ${o.axis.map((v: number) => num(v, 3)).join(', ')}` : null;
    if (!what && label) at = '';
    // Pointing at the chip lights the face or edge it came from.
    const source = what ? `${what}-${String(id).replace(/^\D+-/, '')}` : '';
    detail = <>
      {label && <div class="chips">
        <span class="chip" onPointerEnter={source ? () => light([source]) : undefined} onPointerLeave={source ? () => light([]) : undefined}>
          <span class="direction-source">{label}</span>
          <button class="x" disabled={!!pick} onClick={() => opAction(op, 'direction-flip')} aria-label="Flip tool direction" title="Flip tool direction">⇅</button>
          <button class="x" disabled={saving} onClick={() => opAction(op, 'direction-clear')} aria-label="Clear tool direction" title="Clear tool direction to Setup Z">×</button>
        </span>
        {!pick && <button class="btn small" onClick={() => opAction(op, 'direction-repick')}>Change direction</button>}
      </div>}
      {!pick && !S.inspection && viewport?.pickDirection?.visible &&
        <p class="note">The blue arrow shows which side the tool approaches from.</p>}
      {pick && <div class="acts">
        <span class="empty faint" role="status">{saving ? 'Saving direction…' : pick.phase === 'checking' ? 'Checking direction…' : 'Pick a face or edge'}<Required field={sourcePick} /></span>
        <button class="btn small quiet" disabled={saving} onClick={() => opAction(op, 'direction-cancel')}>Cancel</button>
      </div>}
    </>;
  } else if (mode === 'angles') {
    const inputs = angleInputs(op);
    detail = !inputs ? <p class="note" role="status">{S.job?.planning ? 'Resolving rotary angles…' : 'Rotary angles unavailable for this direction.'}</p>
      : <div class="fields">{(S.job!.rotaryAxes ?? []).map((axis: string) => {
      const value = ring && axis === 'A' ? ring.angle : inputs[axis.toLowerCase()];
      const setAngle = (text: string) => {
        if (ring && axis === 'A') commitAngle(Number(text.replace(',', '.').trim()));
        else opAction(op, 'direction-angle', {axis, value:text});
      };
      const field = configField({id:'dir-' + axis, label:axis, required:true, value});
      return <div key={axis} class="fld" data-missing={field.missing || undefined}><label for={field.id}>{axis}<Required field={field} /></label><div class="box unit" style={{'--unit-w':'26px'} as any}>
        <Input id={field.id} required={field.required} class="num" inputMode="decimal" value={num(value, 3)} disabled={!!ring?.pending} onCommit={setAngle} /><span class="u">°</span></div></div>;
    })}</div>;
    if (o?.kind !== 'tool_axis' || (ring && ring.angle !== ring.saved)) at = '';
  }
  return <div class="sec">
    <span class="label">Tool direction</span>
    <div class="seg full" role="group" aria-label="Tool direction">
      {[['setup', 'Setup Z'], ['part', 'From part'], ['angles', 'Angles']].map(([value, label]) =>
        <button key={value} aria-pressed={mode === value} disabled={saving} onClick={() => opAction(op, 'direction', {value})}>{label}</button>)}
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

// A draft shows no tool until the operator picks one.
const chosenTool = (op: any) => op.toolSource === 'override' ? op.toolId : null;
const openTools = (op: any) => opAction({...op, toolId:chosenTool(op)}, 'tool-drawer');
const toolLabel = (tool: any) => `T${tool.number} · ${tool.description ?? tool.name}`;

function ToolPick({op, editable, id}: {op: any, editable: boolean, id: string}) {
  const draft = draftOf(op);
  const shown = draft ? chosenTool(op) : op.toolId;
  const library = S.job!.toolLibrary ?? [];
  const t = shown && library.find((tool: any) => tool.id === shown);
  return <div>
    <button type="button" id={id} class={cx('toolpick', draft && !t && 'need')} disabled={!editable} title="Choose from the tool library" onClick={() => openTools(op)}>
      <svg viewBox="-20 -2 40 40" aria-hidden="true">
        {t ? <Mounted t={t} k={rackScale([t], 32, 29, 1.7)} /> :
          <path d="M-5 3H5v8l-2 3v12l-3 3-3-3V14l-2-3V3Z" fill="none" stroke="currentColor" stroke-dasharray="3 2" />}
      </svg>
      <span title={t ? toolLabel(t) : undefined}>{t ? toolLabel(t) : 'No tool yet'}</span><em>{chosenTool(op) ? 'Change' : 'Choose'}</em>
    </button>
  </div>;
}

function ToolRecipeReview({op, fields, values}: {op: any, fields: any[], values: Record<string, any>}) {
  if (op.toolSource !== 'override' || S.pendingFields.has(`${op.id}:toolId`)) return null;
  const preview = S.preview;
  const base = preview?.baseJob.setups.flatMap(setup => setup.ops).find(before => before.id === op.id);
  const changedTool = base && base.kind === op.kind && base.toolId !== op.toolId;
  const rows = toolRecipeRows(fields, values, changedTool ? base.params : undefined);
  if (!rows.length) return null;
  return <details class="tool-recipe-review" key={op.toolId} open={Boolean(changedTool || preview && !base)}>
    <summary title={changedTool ? 'Compared with the applied toolpath' : undefined}>Tool recipe settings</summary>
    <dl>{rows.map(row => <div key={row.key}>
      <dt>{row.label}</dt>
      <dd class="num">{recipeValue(row)}</dd>
      <dd class="recipe-source">{row.source}</dd>
    </div>)}</dl>
  </details>;
}

// What stops the toolpath, said once, under the tabs. A draft is not
// stopped: it says what it still needs.
function Status({op, kind, draft}: {op: any, kind: any, draft: boolean | null}) {
  // The pending inputs can complete a draft before the server acknowledges
  // the edit that enables it. Use the pending inputs for the needs message.
  if (draft || draftOf(op)) return <div class="sec"><div class="callout info">Draft · {needsLine(draftNeedsOf(op)) || 'Planning'}</div></div>;
  const {available, why} = S.manifest!.availability(op.kind);
  const off = op.enabled === false;
  // What stopped the feeds being worked out (a stickout the tool can't
  // reach to, say) comes first: it is usually why the plan failed.
  const calcNotes = off || op.status === 'generated' ? [] : op.calculationNotes ?? [];
  const r = !updating(op.id) && op.refusal;
  const entry = r?.code === 'entry_blocked';
  const {xyz:located, attempt, contact} = refusalLocation(r, S.doc.opSetup.get(op.id));
  const motion = attempt?.points?.length > 1;
  const pickStep = r && !located && !attempt && !contact ? opPickStep() : null;
  const geometry = pickStep ? partScene(op) : null;
  const selectedGeometry = geometry && (geometry.saved.length || geometry.savedLines.length) ? geometry : null;
  const cutter = Boolean(attempt?.revolved);
  const reach = r?.entryBlock === 'holder' || r?.entryBlock === 'withdrawal';
  const cutterField = entry && toolField(op)?.key;
  const reviewCutter = cutterField && r.actions?.find((action: any) => action.field === cutterField);
  const items: any[] = [];
  if (!available) items.push(<div class="callout">{kind?.name ?? op.kind} can't be planned here: {why}</div>);
  if (off) items.push(<div class="callout info">{op.switchedOff || 'This toolpath is switched off.'}</div>);
  for (const n of calcNotes) items.push(<div class="callout">{n}</div>);
  if (r && !off) {
    items.push(<div class="callout">
      <span><b>{r.title}</b>{r.detail && <><br />{r.detail}</>}</span>
      {entry && <p class="note">This toolpath was omitted.
        {motion && ' Pink dashes show the rejected motion.'}
        {cutter && ' The translucent cutter shows the checked pose.'}
        {!motion && !cutter && !contact && located && ' Only the failure location is available.'}
        {contact && ' The red marker shows the clearance witness.'}
      </p>}
      {(reach || reviewCutter || located || selectedGeometry || r.actions?.some((a: any) => a.patch || a.setup || a.commands)) && <div class="acts">
        {located && <button class="btn small" onClick={() => opAction(op, 'refusal-where')}>{motion ? 'Zoom to rejected motion' : cutter ? 'Zoom to checked cutter' : 'Zoom to location'}</button>}
        {pickStep && selectedGeometry && <button class="btn small" onClick={() => {
          openTab(pickStep);
          viewport.dive(selectedGeometry.saved, selectedGeometry.savedLines.flat());
        }}>Show selected geometry</button>}
        {(reach || reviewCutter) && <button class="btn small" onClick={() => openTools(op)}>{reach ? 'Compare cutters…' : reviewCutter.label}</button>}
        {(r.actions ?? []).map((a: any, i: number) => a.patch || a.setup || a.commands ? <button key={i} class="btn small" onClick={() => opAction(op, 'patch', {index:i})}>{a.label}</button> : null)}
      </div>}
      {r.technical && <details><summary>Details</summary><p class="note">{r.technical}</p></details>}
    </div>);
  } else if (op.reason && !off && op.status !== 'generated' && !updating(op.id)) items.push(<div class="callout">{op.reason}</div>);
  // Each angle of a 3+2 roughing that cut nothing or could not plan.
  const visits = new Map((op.readouts?.visits ?? []).map((v: any) => [v.id, v]));
  for (const n of off ? [] : op.visitNotes ?? []) {
    const v: any = visits.get(n.visit);
    const at = v?.rotaryIndex ? Object.entries(v.rotaryIndex).map(([k, a]) => `${k.toUpperCase()}${rotaryDirection(Number(a))}°`).join(' ') : n.visit;
    items.push(<div class="callout">{at}: {n.reason ?? n.status}</div>);
  }
  if (op.errors?.length && !off) {
    const stop = (index: number, grouped: boolean) => {
      const e = op.errors[index];
      const position = e.at?.xyz?.map((v: number, i: number) => 'XYZ'[i] + num(v, 3)).join(' ');
      const detail = [Number.isFinite(e.t) ? clock(e.t) : null, position].filter(Boolean).join(' · ');
      return <button key={index} class="opt err" title={e.text}
        onClick={() => opAction(op, 'collision', {index})}>
        <span class="n">!</span><span><b>{grouped ? detail || `Finding ${index+1}` : e.text}</b></span>
      </button>;
    };
    items.push(<div class="stack">{clearanceGroups(op.errors).map(({key, text, indices}) =>
      indices.length === 1 ? stop(indices[0], false)
        : <details key={key + indices[0]} class="clearance-group">
          <summary><span>{text} <b class="num">×{indices.length}</b></span></summary>
          {indices.map((i: number) => stop(i, true))}
        </details>
    )}</div>);
  }
  if (!items.length) return null;
  return <div class="sec">{items}</div>;
}

type CutValue = {key: string, label: string, unit: string, value: number};

// Mounted for exactly one operation revision. A late response cannot be
// applied to another tool, job, preview or revision.
function CutCalculator({op, ready}: {op: any, ready: boolean}) {
  const {jobId, rev} = S.job!;
  const [request, setRequest] = useState<AbortController | null>(null);
  const [rows, setRows] = useState<CutValue[] | null>(null);
  const [failure, setFailure] = useState('');
  useEffect(() => () => request?.abort(), [request]);
  const calculate = async () => {
    const controller = new AbortController();
    setRequest(controller);
    setFailure('');
    try {
      const report = await api.calculateCut(jobId, op.id, rev, controller.signal);
      if (!controller.signal.aborted && report.rev === rev) setRows(report.values);
    } catch (e: any) {
      if (!controller.signal.aborted) setFailure(e.message);
    } finally {
      if (!controller.signal.aborted) setRequest(null);
    }
  };
  const apply = () => {
    if (!rows || S.job?.jobId !== jobId || S.job.rev !== rev) return;
    const params = Object.fromEntries(rows.map(({key, value}) => [key, value]));
    setRows(null);
    void previewEdit('Calculated cutting values', id => {
      if (id === jobId) return api.editOp(id, op.id, {params}, rev);
      if (S.preview?.baseId !== jobId || S.preview.baseRev !== rev) {
        throw new Error('The job changed. Calculate again for this revision.');
      }
      return api.editOp(id, op.id, {params});
    });
  };
  return <div class="cut-recipe">
    <div class="recipe-line">
      <strong>{op.recipe?.name ?? 'Default'} recipe</strong>
      {ready && !rows && <button class="btn small" type="button" disabled={!!request} onClick={calculate}
        title="Calculate cutting values for this tool, material and machine">{request ? 'Calculating…' : 'Calculate…'}</button>}
    </div>
    {failure && <div role="alert" class="callout">{failure}</div>}
    {rows && <div role="group" aria-label="Calculated cutting values" class="cut-result">
      {rows.map(row => <div key={row.key} class="kv"><span>{row.label}</span>
        <span class="num">{num(row.value, 3)} {row.unit}</span></div>)}
      <div class="acts">
        <button class="btn small primary" type="button" onClick={apply}>Use values</button>
        <button class="btn small" type="button" onClick={() => setRows(null)}>Cancel</button>
      </div>
    </div>}
  </div>;
}

function RejectedCuts({op, setup}: {op:any, setup:string}) {
  const omitted = op.readouts.cutOmissions;
  const frame = S.job?.setups.find(row => row.id === setup)?.frame;
  const first = op.status === 'generated' && firstCutGap(omitted, frame);
  const causes = useMemo(() => cutGaps(omitted, frame), [omitted, frame]);
  useLayoutEffect(() => {
    viewport.setCutGaps(setup, causes);
    return () => viewport.setCutGaps(null);
  }, [setup, causes]);
  return <div class="sec">
    <strong>{omitted.count} cut {omitted.count === 1 ? 'section' : 'sections'} {op.status === 'refused' ? 'rejected' : 'omitted'}</strong>
    {causes.map(({code, color, points, label}) => <p key={code} class="note">
      {points.length > 0 && <span aria-hidden="true" style={{color}}>● </span>}{label}
    </p>)}
    {op.status === 'generated' && omitted.intervals?.length > 0 && <details>
      <summary>Omitted intervals ({omitted.intervals.length})</summary>
      <p class="note">Piece and curve numbers start at zero. Positions are fractions along the directed curve.</p>
      {omitted.intervals.map((gap: {text:string}, i:number) => <p class="note" key={i}>{gap.text}</p>)}
    </details>}
    {first && <details>
      <summary>First omitted cut section</summary>
      {first.location && <p class="note">{first.location}</p>}
      {first.reason && <p class="note">{first.reason}</p>}
    </details>}
  </div>;
}

function AdaptiveCoverage({coverage, setup, geometryStep, holesReserved}: {
  coverage: ReturnType<typeof adaptiveCoverage>, setup?: string, geometryStep?: string, holesReserved: boolean,
}) {
  const frame = S.job?.setups.find(row => row.id === setup)?.frame;
  const workPoint = (xyz: unknown) => setup && point3(xyz) && pointFrame(frame) ? toWork(frame, xyz) : null;
  const locate = (point: number[] | null) => point && setup && <button class="link" type="button" onClick={() => {
    if (viewport.active !== setup) viewport.activate(setup, true);
    viewport.dive([], [point]);
  }}>Zoom to area</button>;
  const area = ({bore, levels}: typeof coverage.areas[number], index: number) => {
    const depths = levels.map(row => row.levelZMm).filter(Number.isFinite);
    const low = Math.min(...depths);
    const high = Math.max(...depths);
    const depth = depths.length ? `Operation Z ${num(low, 3)}${low < high ? ` to ${num(high, 3)}` : ''} mm` : '';
    const point = workPoint(levels.find(row => point3(row.xyzPart))?.xyzPart);
    const site = bore ? `Ø${num(bore.diameterMm, 3)} mm hole · Operation X ${num(bore.center[0], 3)}, Y ${num(bore.center[1], 3)} mm`
      : 'Missed area';
    const messages = [...new Set<string>(levels.map(row => sentence(row.text)).filter(Boolean))];
    return <li key={index}>
      <strong>{site}</strong>
      {depth && <div>{depth}{depths.length > 1 && ` · ${depths.length} levels`}</div>}
      {!bore && point && <div>Setup {pointText(point)}</div>}
      {messages.map(message => <p key={message}>{message}</p>)}
      {locate(point)}
    </li>;
  };
  return <details class="adaptive-coverage callout">
    <summary><span><strong>{coverage.title}</strong><span>{coverage.why}</span></span></summary>
    <div class="adaptive-coverage-content">
      {coverage.areas.length > 0 ? <>
        <p>These cuts were missed within the target depth, outside the floor and wall allowances.</p>
        {coverage.holes > 0 && !holesReserved && geometryStep && <p>For separate hole operations, enable{' '}
          <button type="button" class="link" onClick={() => openTab(geometryStep)}>Reserve holes</button> in Geometry.
          Add drilling, boring or counterbore operations for the features you need.
        </p>}
        <ul>{coverage.areas.map(area)}</ul>
        {coverage.additional > 0 && <p>{coverage.additional} additional level {coverage.additional === 1 ? 'patch' : 'patches'} omitted from this summary.</p>}
      </> : <>
        <p>{coverage.detail}</p>
        {locate(workPoint(coverage.xyzPart))}
      </>}
    </div>
  </details>;
}

type ContactBand = {bottom?: number, from?: string, error?: string, resetKey?: string};

function ContactSelection({opId, band}: {opId: string, band?: ContactBand}) {
  const error = band?.error?.trim();
  const limit = band?.from === 'origin' && Number.isFinite(band.bottom);
  if (!error && !limit) return null;
  const resetKey = band?.resetKey;
  const clear = error ? 'Clear invalid contact band' : 'Clear contact limit';
  return <OperationSection icon="levels" title="Contact selection">
    {error ? <p class="note bad" role="alert">{error}</p>
      : <div class="kv"><span>Lower contact limit from Origin</span><span class="num">Z {num(band?.bottom, 4)} mm</span></div>}
    {resetKey && <div class="acts">
      <button type="button" class="btn small" disabled={updating(opId)}
        onClick={() => void previewEdit(clear, id => api.editOp(id, opId, {reset:[resetKey]}))}>{clear}</button>
    </div>}
  </OperationSection>;
}

export function OpPane({op: raw}: {op: any}) {
  version.value;
  const scrollBody = useRef<HTMLDivElement>(null);
  const op = withPending(raw);
  const draft = draftOf(raw);
  const needs = draftNeedsOf(op);
  lookUpAngles(op);
  const manifest = S.manifest!;
  const kind = manifest.kind(op.kind);
  const {groups, values, chains, context} = opGroups(op);
  // Built paths carry contacts and refusals, but field warnings still
  // belong to the snapshot until the replacement plan arrives.
  const previous = previousTimes();
  const current = !previous && op === raw && op.enabled !== false && !updating(op.id);
  const currentPath = current && op.status === 'generated';
  const gaps = current && inspectCutGaps(op);
  const depth = currentPath && exteriorDepth(op);
  const coverage = currentPath && adaptiveCoverage(op);
  if (currentPath) {
    const opening = op.readouts?.roughingStart;
    if (opening && !opening.fallbackReason && values.preparedStart) {
      const [x, y, z] = opening.site;
      const resultLine = `Entered at operation X${num(x, 3)} Y${num(y, 3)} Z${num(z, 3)} mm.`;
      values.preparedStart = {...values.preparedStart, resultLine};
    }
    const fineStepUpLevels = op.readouts?.roughingFineStepUpLevels;
    if (values.fineStepdown && Number.isInteger(fineStepUpLevels)) {
      const resultLine = fineStepUpLevels === 0 ? 'No cuts at fine step-up levels.'
        : `${fineStepUpLevels} fine step-up ${fineStepUpLevels === 1 ? 'level' : 'levels'} cut.`;
      values.fineStepdown = {...values.fineStepdown, resultLine};
    }
    const order = values.traversal;
    if (order && op.readouts?.roughingOrder) values.traversal = {...order, resultLine:roughingOrderLine(order.value, op.readouts.roughingOrder)};
    // Keep the outcome beside both inputs. The bottom reference can be on
    // another tab and the actual depth is independent of its description.
    const resultLine = cutDepthComparison(op.readouts?.heights, op.readouts?.drillDepths);
    if (resultLine) {
      // Supported bottom slots already show the depth difference alongside
      // the reference. Drill travel and allowances have their own readouts.
      const bottomShowsResult = !kind?.schema?.heights?.throughBottom
        && compound.heights.slots({kind, readouts:op.readouts}).some((slot: any) => slot.key === 'bottom')
        && resultLine === cutDepthComparison(op.readouts?.heights);
      for (const field of kind?.schema?.fields ?? []) {
        if (field.showCutDepth && values[field.key] && !(bottomShowsResult && isHeights(field))) {
          values[field.key] = {...values[field.key], resultLine};
        }
      }
    }
  }
  const setup = S.doc.opSetup.get(op.id);
  const incomplete = current && op.readouts?.chamferNotes?.length
    ? chamferGaps(op.readouts.chamferNotes, S.job?.setups.find(row => row.id === setup)?.frame)
    : [];
  const cutsCount = (op.targets?.features?.length ?? 0) + (op.targets?.faces?.length ?? 0) + (op.targets?.edges?.length ?? 0);
  const scope = scopeSummary(manifest, op);
  const problem = problemStep(groups, op, {needsTargets:needsTargets(op, cutsCount > 0 || Boolean(scope))});
  const open = openStep(op, groups);
  useLayoutEffect(() => {
    if (scrollBody.current) scrollBody.current.scrollTop = 0;
  }, [open]);
  const config = operationConfig(op, groups, values);
  const geometryStep = groups.find(({step}) => step.targets)?.step.id;
  const extent = geometryStep && open !== geometryStep ? wrappedEndPicks(op, null) : undefined;
  const changed = changedFrom(values);
  const tool = op.toolNumber != null ? `T${op.toolNumber} · ${op.toolDescription ?? ''}` : '';
  const what = 'features';
  const cutLine = scope || [cutsCount ? `${cutsCount} ${cutsCount === 1 ? what.replace(/s$/, '') : what}` : '', chains.length ? `${chains.length} chain${chains.length === 1 ? '' : 's'}` : ''].filter(Boolean).join(' · ');
  const onEdit = (field: any, value: any, reset?: boolean) => edit({type:'toolpath', op:raw}, field, value, reset);
  const widgets: FieldCtx['widgets'] = {tool:(_f, _s, {id, editable}) =>
    <ToolPick op={op} editable={editable} id={id} />};
  for (const name of Object.keys(compound)) {
    widgets[name] = (field, state, {editable}) => <CompoundControl widget={name}
      c={{op, field, state, editable, bounds:operationPartBounds(op), kind, onEdit, currentPath}} />;
  }
  const fctx: FieldCtx = {scope:op.id, manifest, widgets, onEdit, live:true, context, values, warningsBelow:true,
    valuePick:S.valuePick?.op === op.id ? S.valuePick.key : null,
    onValuePick:(field, on) => opAction(op, 'value-pick', on ? {key:field.key, pick:field.pick} : {})};
  const passes = op.readouts?.contourPasses ?? op.readouts?.borePasses;
  const cutter = S.job!.toolLibrary?.find((tool: any) => tool.id === op.toolId);
  const siblings = S.job!.setups.find(s => s.id === setup)?.ops ?? [];
  const length = fluteLength(cutter);
  const mount = [length != null && `${num(length, 2)} mm ${cutter?.type === 'slot_mill' ? 'head thickness' : 'flute length'}`,
    sharesMount(siblings, op) && 'Shared stickout in this setup'].filter(Boolean).join(' · ');
  const programmed = currentPath ? programmedFeeds(passes, op.readouts?.programmedSpindleRpm, cutter?.flutes) : [];
  const group = groups.find(({step}: any) => step.id === open);
  const fieldWarnings = group ? toolpathFieldWarnings([...group.core, ...group.more], values) : [];
  const tilts = Boolean(S.job!.rotaryAxes?.length && indexes(kind));
  let body: any = null;
  if (group) {
    const {step, core, more} = group;
    const lead = core.filter(isTool);
    const toolField = lead[0];
    const available = toolField && toolField.editable !== false && !values[toolField.key]?.awaitingInitialValue
      && draft && !chosenTool(op) ? jobToolChoices(S.job!.toolLibrary ?? [], S.job!.setups,
        toolTypes(op), op.readouts?.toolFits) : [];
    const feeds = [...core, ...more].filter(inFeedTable);
    const rest = [...core.filter((f: any) => !lead.includes(f)), ...more].filter((f: any) => !feeds.includes(f));
    const fields = (list: any[]) => <Fields fields={list} values={values} ctx={fctx} />;
    if (step.targets) {
      // Operation-wide surface choices sit above individual group overrides.
      const surfaceSettings = surfaceGroupRole(op)?.membership === 'modelFaces'
        ? rest.filter(f => f.family === 'geometry') : [];
      const switches = rest.filter(f => !surfaceSettings.includes(f) && isGeometrySwitch(f));
      const purpose = geometryWorkflow(op).primary?.purpose;
      const datum = purpose === 'traceGuide' || purpose === 'slotGuide'
        ? rest.filter(f => f.family === 'geometry' && !switches.includes(f)) : [];
      // A pinned guide dimension can outlive its source. Let the user
      // remove it without offering an inapplicable width or end control.
      const stale = purpose === 'slotGuide' ? datum.filter(f => f.visibleWhen?.authoredOr &&
        !matchesVisibility(f.visibleWhen.authoredOr, (key:string) => key in values ? stateOf(values[key]).value : context[key])) : [];
      const otherFields = rest.filter(f => !switches.includes(f) && !surfaceSettings.includes(f) && !datum.includes(f));
      body = <>
        {tilts && <Direction op={op} />}
        {datum.length > 0 && <div class="sec">{fields(datum.filter(f => !stale.includes(f)))}
          {stale.map(f => <button key={f.key} type="button" class="btn small"
            onClick={() => onEdit(f,null,true)}>Clear {f.label.toLowerCase()}</button>)}</div>}
        <GeometryWorkflow key={op.kind} op={op}
          switches={switches.map(field => ({field, state:stateOf(values[field.key]), onEdit}))}
          surfaceSettings={surfaceSettings.length > 0 && <div class="sec">{fields(surfaceSettings)}</div>} />
        {otherFields.length > 0 && <div class="sec">{fields(otherFields)}</div>}
      </>;
    } else if (lead.length || feeds.length) {
      const material = materialRecords().find((r: any) => r.id === materialChosen());
      const chip = currentPath ? op.readouts?.chipLoad : null;
      const hasToolActions = lead.length > 0 && (available.length > 0 || !needs.tool);
      body = <div class="op-settings">
        {lead.length > 0 && <OperationSection icon="cutter" title="Cutter" primary>{fields(lead)}</OperationSection>}
        {lead.length > 0 && tilts && <OperationSection icon="setup" title="Orientation"><Direction op={op} /></OperationSection>}
        {feeds.length > 0 && <OperationSection icon="feeds" title="Feeds & speeds" detail={material?.name}>
          <FeedTable fields={feeds} values={values} scope={op.id} onEdit={onEdit} live warningsBelow />
          {programmed.length > 0 ? <details class="op-settings-result" open>
            <summary>Programmed spindle and feeds</summary>
            {programmed.map(([label, value]) => <div key={label} class="kv"><span>{label}</span><span class="num">{value}</span></div>)}
          </details> : Number.isFinite(chip) && <div class="op-settings-fact">
            <span>Chip load</span><span class="num">{num(chip, 3)} {op.readouts.chipLoadUnit ?? 'mm/tooth'}</span>
          </div>}
        </OperationSection>}
        {/* Cutter-dependent actions sit below the feed inputs. */}
        {(hasToolActions || rest.length > 0) && <OperationSection icon="setup" title="Tool setup">
          {fields(rest)}
          {hasToolActions && <>
            <ToolRecipeReview op={op} fields={groups.flatMap(({core, more}: any) => [...core, ...more])} values={values} />
            {available.length > 0 && <div class="job-tools" role="group" aria-label="In this job">
              <span class="label">In this job</span>
              {available.map((tool: any) => <button type="button" key={tool.id} title={toolLabel(tool)}
                onClick={() => { onEdit(toolField, tool.id); toolChosen(); }}>Use {toolLabel(tool)}</button>)}
            </div>}
            {!needs.tool && mount && <p class="note">{mount}</p>}
            {!needs.tool && <div class="acts"><button class="btn small quiet" onClick={() => opAction(op, 'shop-tool')} title="Change its size, stickout and holder">Edit this tool in the Shop</button></div>}
            {feeds.length > 0 && chosenTool(op) &&
              <CutCalculator key={JSON.stringify([S.job!.jobId, op.id, S.job!.rev])} op={op} ready={op.enabled !== false && !needs.geometry} />}
          </>}
        </OperationSection>}
      </div>;
    } else if (step.id === operationSteps.levels) {
      const levels = rest.filter(isHeights);
      const otherFields = rest.filter(field => !isHeights(field));
      const usedDepth = currentPath ? depthLine(op) : '';
      body = <div class="op-settings">
        {levels.length > 0 && <OperationSection icon="levels" title="Height levels" detail={usedDepth || 'mm'} primary>
          {fields(levels)}
        </OperationSection>}
        <ContactSelection opId={op.id} band={op.readouts?.heights?.contactBand} />
        {otherFields.length > 0 && <OperationSection icon="levels" title={levels.length ? 'Additional heights' : 'Cut heights'}
          detail={levels.length ? undefined : usedDepth} primary={!levels.length}>
          {fields(otherFields)}
        </OperationSection>}
      </div>;
    } else if (step.id === operationSteps.cutting) {
      const [allowances, cut] = fieldsByFamily(rest, ['allowances']);
      const cutting = currentPath ? motionTime(op.timeBreakdown?.cutting) : '';
      const detail = cutting ? `Cutting ≈ ${cutting}` : undefined;
      const hasBottomHeight = compound.heights.slots({kind, readouts:op.readouts}).some((slot: any) => slot.key === 'bottom');
      const levelDrop = cut.some(field => field.help?.figure === 'levelDrop');
      body = <div class="op-settings">
        {cut.length > 0 && <OperationSection icon="cut" title="Cut parameters" detail={detail} primary>
          {hasBottomHeight && levelDrop && <p class="note">Maximum stepdown limits the vertical spacing between cutting levels. Bottom height sets the floor.</p>}
          {fields(cut)}
        </OperationSection>}
        {allowances.length > 0 && <OperationSection icon="stock" title="Stock allowances" primary={!cut.length}>
          {fields(allowances)}
        </OperationSection>}
        <OperationGuide fields={cut} figures={['levelDrop', 'rowSpacing', 'radialBite', 'rowPaths']} />
      </div>;
    } else if (step.id === operationSteps.transfers) {
      const [leads, links] = fieldsByFamily(rest, ['leads']);
      body = <div class="op-settings">
        {leads.length > 0 && <OperationSection icon="entry" title="Entry & leads" primary>
          {fields(leads)}
        </OperationSection>}
        {links.length > 0 && <OperationSection icon="transfer" title="Between cuts" primary={!leads.length}>
          {fields(links)}
        </OperationSection>}
        <OperationGuide fields={rest} figures={['lowTransfer', 'sameDepthOrRetract', 'rampDirection', 'entrySpeed', 'rampGrade', 'leadPair', 'leadRadius', 'openEntry']} />
        {currentPath && <OperationMotion op={op} />}
      </div>;
    } else {
      body = <div class="sec">{fields([...lead, ...feeds, ...rest])}</div>;
    }
  }
  // The cut as the machine will see it, and what the plan says about this
  // toolpath. How the feeds were worked out stays out of the pane.
  const stops = op.readouts?.limitNotes ?? [];
  const readouts = cutData(op.readouts, programmed.length > 0);
  const notes = [...(op.readouts?.fixtureNote ? [op.readouts.fixtureNote] : []), ...(op.readouts?.operationNotes ?? []).filter((n: string) => !stops.includes(n))];
  const timed = keptRow(raw);
  const time = timed.playbackTime ?? timed.time;
  const offLabel = op.enabled === false ? 'Switch on' : 'Switch off';
  const machiningTarget = inspectTarget(raw);
  const coverageView = coverage && <AdaptiveCoverage coverage={coverage} setup={setup} geometryStep={geometryStep}
    holesReserved={Boolean(stateOf(values.reserveHoles).value)} />;
  return <>
    <div class="phead">
      <h2 id="operation-editor-title" title={op.name}>{op.name}</h2>
      {time > 0 && <span class="num" title={timingTitle(timed.timing)}>{clock(time)}{previous && <small class="clock-tag">previous</small>}{timingLabel(timed.timing) && <small class="clock-tag quiet">{timingLabel(timed.timing)}</small>}</span>}
      <IconButton icon="swap" label="Change toolpath kind" onClick={() => changeKindOf(op.id)} />
      {draft ? <span class="ico" aria-hidden="true" /> :
        <IconButton icon="power" label={offLabel} pressed={op.enabled === false} onClick={() => opAction(raw, 'toggle')} />}
      <IconButton icon="trash" label="Delete toolpath" onClick={() => opAction(raw, 'delete')} />
      <IconButton icon="close" label="Close (Esc)" onClick={deselect} />
    </div>
    {updating(op.id) ? <div class="busybar" role="progressbar" aria-label="Updating this toolpath"><i /></div> : <div class="busybar" style={{background:'none'}} />}
    <nav class="tabs" role="tablist">{groups.map((g: any) => {
      const {step, core, more} = g;
      const dot = [...core, ...more].some(changed) || core.some(isTool) && op.toolSource === 'override';
      const line = stepLine(g, values, {tool, cuts:cutLine, isTool, extra:core.some(isHeights) ? depthLine(op) : ''});
      // A draft's tabs mark the inputs it still needs, as inputs, not faults.
      const need = [...config.values()].some(input => input.step === step.id && input.missing);
      const warned = problem === step.id || !previous && toolpathFieldWarnings([...core, ...more], values).length > 0;
      return <button key={step.id} role="tab" aria-selected={step.id === open} class={cx(need ? 'need' : !draft && (warned ? 'warn' : dot && 'changed'))} title={line}
        onClick={() => openTab(step.id)}>{step.label}</button>;
    })}</nav>
    {group?.step.targets && <GeometrySelectionActions op={op} />}
    {extent && <div class="op-extent" role="status">
      <span>{wrappedExtent(extent)}</span>
      {extent.missing.length > 0 && <button type="button" class="link" onClick={() => openTab(geometryStep)}>Review geometry</button>}
    </div>}
    {depth && open !== operationSteps.levels && (depth.viseLimited || depth.inherited && depth.aboveModel) &&
      <div class={cx('op-extent adaptive-depth adaptive-depth-short', depth.viseLimited && 'warn')} role="status">
        <strong>{depth.title}</strong>
        {groups.some(({step}) => step.id === operationSteps.levels) &&
          <button type="button" class="link" onClick={() => openTab(operationSteps.levels)}>Review bottom height</button>}
      </div>}
    <div class={cx('pbody', group && !group.step.targets && 'settings-body')} ref={scrollBody}>
      {open !== operationSteps.levels && coverageView}
      <ConfigNeeds fields={config} />
      {depth && open === operationSteps.levels && <div class={cx('op-extent adaptive-depth', depth.viseLimited && 'warn')} role="status">
        <div><strong>{depth.title}</strong><br />{depth.detail}</div>
        {depth.viseLimited && setup && !S.preview &&
          <button type="button" class="link" onClick={() => openPanel({kind:'setup', id:setup, tab:'hold'})}>Review workholding</button>}
      </div>}
      <Config value={config}>{body}</Config>
      {open === operationSteps.levels && coverageView}
      {incomplete.length > 0 && <div class="sec">
        <details class="callout" open={op.status === 'skipped'}>
          <summary>{op.status === 'skipped' ? 'Chamfer omitted' : op.warning?.text ?? 'Incomplete chamfer'}</summary>
          {incomplete.map(({reason, location}) => <p class="note">
            {location && <><b>{location}</b><br /></>}{reason}
          </p>)}
        </details>
      </div>}
      {gaps && <RejectedCuts op={op} setup={setup} />}
      {currentPath && pathNotes({...op.readouts, cutOmissions:null}).map(({title, detail}) =>
        <div key={title} class="sec"><strong>{title}</strong>{detail && <p class="note">{detail}</p>}</div>)}
      {fieldWarnings.length > 0 && <div class="sec">
        {fieldWarnings.map(({field, text}) => <div key={field.key} class={cx('callout', previous && 'info')} id={`f-${op.id}-${field.key}-warning`}>
          <strong>{planWarning(field.label)}</strong><div>{text}</div>
        </div>)}
      </div>}
      <Status op={op} kind={kind} draft={draft} />
      {/* Edits can retire and replace a target while the pointer is still
          over a picker. Keep all changing readouts below the controls. */}
      <MachiningTargetView key={JSON.stringify([S.jobId, raw.id])} inspection={machiningTarget}
        plannedZ={currentPath ? op.readouts?.heights?.used?.bottom?.z : undefined} />
      {(readouts.length > 0 || notes.length > 0) && <div class="sec"><details><summary>Cutting data</summary><div class="stack" style={{marginTop:'8px'}}>
        {readouts.map(([label, value]) => <div key={label} class="kv"><span>{label}</span><span class="num">{value}</span></div>)}
        {notes.map((n: string, i: number) => <p key={i} class="note">{n}</p>)}
      </div></details></div>}
    </div>
  </>;
}
