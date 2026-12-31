// The job browser: the job's machine, material and model, one line on the
// whole job, then each setup with its toolpaths in cutting order. A setup
// row opens that setup; a toolpath row opens the toolpath. Drag a toolpath
// within its setup to change the order; right-click for its menu.
import { useEffect, useRef, useState } from 'preact/hooks';
import { api } from '../api.ts';
import { valueOf } from '../../contracts/document.js';
import { adaptiveCoverage, exteriorDepth } from '../../contracts/adaptive.js';
import { pathNotes } from '../../contracts/planes.js';
import { elapsed, rowText } from '../../contracts/progress.js';
import { jobSummary } from '../../contracts/jobsum.js';
import { opIsExperimental } from '../../contracts/adder.js';
import { S, clockSig, redraw, version } from '../app/state.ts';
import { enqueue } from '../app/session.ts';
import { keptRow, planning, updating } from '../app/plan.ts';
import { clockState, lightOp, noteReorder, opConsequence, planWarning, previousTimes } from '../app/feedback.ts';
import { signed, timingLabel, timingTitle } from '../../contracts/feedback.js';
import { insertionPoint, needsLine } from '../../contracts/construct.js';
import { draftNeedsOf, draftOf } from '../app/construct.ts';
import { openActiveAdder, openAdder, openPanel, select, setFocus, showSetup, togglePanel } from '../app/select.ts';
import { rotaryOf } from '../app/setup.ts';
import { edit, withPending } from '../app/edits.ts';
import { wrappedEndPicks } from '../app/geometry.ts';
import { wrappedExtent } from '../lib/geometryEdit.ts';
import { indexA } from '../app/angle.ts';
import { materialChosen, materialRecords } from '../app/shop.ts';
import { clock, get, num, plural, rotaryDirection } from '../lib/format.ts';
import { Icon, IconButton, LabTag, Seg, cx } from './kit.tsx';
import { Glyph } from './Glyph.tsx';
import { configFields, Required } from './Config.tsx';
import { CreateSetup } from './CreateSetup.tsx';
import { jobMachine } from '../app/machines.ts';

// A setup row's second line: its work offset and which way is up.
function setupSub(setup: any) {
  const z = setup.frame?.rotation?.[2] ?? setup.axes?.z?.direction ?? [0, 0, 1];
  const k = [0, 1, 2].find((i) => Math.abs(z[i]) > 0.999);
  const up = rotaryOf(setup).on ? 'A axis' : k == null ? 'tilted' : `${z[k] > 0 ? '+' : '−'}${'XYZ'[k]} up`;
  return `${setup.wcs ?? 'G54'} · ${up}`;
}

function JobHead() {
  version.value;
  const job = S.job!;
  const machine = jobMachine();
  const many = (S.bodies?.bodies?.length ?? 0) > 1;
  const material = materialRecords().find((r: any) => r.id === materialChosen());
  const on = (kind: string) => S.panel?.kind === kind;
  return <div class={cx('jobhead', !machine && 'one')}>
    <button class={cx('jh', on('machine') && 'on', !machine && 'need')} onClick={() => togglePanel('machine')}>
      <small>Machine</small><b>{machine?.name ?? 'Pick a machine'}</b>
    </button>
    {machine && <button class={cx('jh', on('material') && 'on')} onClick={() => togglePanel('material')}>
      <small>Material</small><b>{material?.name ?? job.settings?.material ?? ''}</b>
    </button>}
    <button class={cx('jh', on('model') && 'on')} onClick={() => togglePanel('model')} title="The model this job is on">
      <small>Model</small><b>{job.file?.name ?? 'Model'}</b>
    </button>
    {many && <button class={cx('jh', on('bodies') && 'on')} onClick={() => togglePanel('bodies')}>
      <small>Bodies</small><b>{S.bodies.bodies.length}</b>
    </button>}
  </div>;
}

// The simulation fits whole cells to each axis. Show the coarsest
// actual pitch used by load estimation and expose all three on hover.
function GridPitch() {
  version.value;
  const timeline = S.timeline;
  const setup = timeline.spans[timeline.index(clockSig.value.t)]?.setup;
  const sim = S.sims.get(setup);
  const pitch: number[] | undefined = sim && sim.rev === S.job?.rev ? sim.timeline.stockPitchMm : undefined;
  if (!pitch?.length) return null;
  const mm = (n: number) => Number(n.toPrecision(4));
  const tolerance = S.job?.settings?.simulation?.tolerance;
  const comparison = Number.isFinite(tolerance) && tolerance > 0
    ? `Stock comparison tolerance is ${tolerance} mm.`
    : 'Stock comparison uses a separate tolerance.';
  const title = `Playback grid spacing (X × Y × Z) ${pitch.map(mm).join(' × ')} mm. ${comparison} Grid spacing is not an accuracy bound. Thin stock can be missed.`;
  return <span class="num" title={title}>{mm(Math.max(...pitch))} mm</span>;
}

function StockAccuracy({field, value}: {field: any, value: any}) {
  const [editing, setEditing] = useState(false);
  const custom = value?.custom;
  const [text, setText] = useState('');
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { if (editing) input.current?.select(); }, [editing]);
  const change = (v: string) => {
    if (v === 'custom') {
      setText('');
      setEditing(true);
    } else {
      setEditing(false);
      edit({type:'job'}, field, v);
    }
  };
  const finish = (element: HTMLInputElement) => {
    const mm = element.valueAsNumber;
    if (Number.isFinite(mm) && mm > 0 && mm !== custom) edit({type:'job'}, field, {custom:mm});
    setEditing(false);
  };
  const grid = configFields([{id:'stock-grid', label:'Grid spacing', required:true,
    active:editing || custom != null, value:editing ? text : custom}]).get('stock-grid');
  return <div class="stock-accuracy">
    <div><small>{field.label}</small><GridPitch /></div>
    <Seg label={field.label} value={editing || custom != null ? 'custom' : value}
      choices={field.choices} onPick={change} full />
    {grid && <label data-missing={grid.missing || undefined}><span>{grid.label}<Required field={grid} /></span>
      <input id={grid.id} ref={input} class="input num" aria-label="Grid spacing in mm" type="number" step="any" min={Number.MIN_VALUE} required={grid.required}
        value={editing ? text : custom} onFocus={e => {setText(e.currentTarget.value); setEditing(true);}}
        onInput={e => setText(e.currentTarget.value)} onBlur={e => finish(e.currentTarget)}
        onKeyDown={e => {
          if (e.key === 'Escape') { e.currentTarget.value = ''; e.currentTarget.blur(); }
          if (e.key === 'Enter') {
            if (e.currentTarget.reportValidity()) e.currentTarget.blur();
          }
        }} /> mm
    </label>}
  </div>;
}

function JobLine() {
  version.value;
  const job = S.job!;
  const sum = jobSummary({job});
  const fields = S.manifest!.entity('job').fields.filter((f: any) => f.choices?.length && f.editable !== false);
  if (!sum.tools && !fields.length) return null;
  return <div class="jobline">
    {sum.tools > 0 && <span>{plural(sum.tools, 'tool')} · {plural(sum.changes, 'change')}</span>}
    {fields.map((field: any) => {
      const value = S.typed.get(field.key)?.value ?? valueOf(get(job.settings ?? {}, field.read)) ?? field.default;
      if (field.key === 'stockAccuracy') return <StockAccuracy key={job.jobId} field={field} value={value} />;
      return <span class="jf" key={field.key}><small>{field.label}</small>
        <Seg label={field.label} value={value}
          choices={field.choices.map((c: any) => ({value:c.value, label:c.label}))}
          onPick={(v) => edit({type:'job'}, field, v)} /></span>;
    })}
  </div>;
}

const Check = () => <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.4 5 8.8l4.5-5.3" /></svg>;

function OpRow({op, setup, drag}: {op: any, setup: string, drag: Drag}) {
  version.value;
  const plan = planning();
  const state = plan?.state.get(op.id);
  const shown = keptRow(op);
  // A draft is not switched off: it is waiting for its inputs.
  const draft = Boolean(draftOf(op));
  const off = shown.enabled === false && !draft;
  const selected = S.selected === op.id;
  const current = S.selected && !S.doc.ops.has(S.selected) ? null : S.current;
  const refused = !off && (shown.refusal || shown.status === 'refused' || shown.status === 'unavailable');
  const errors = off ? 0 : shown.errors?.length ?? 0;
  const done = S.timeline.span(op.id)?.t1 <= S.t + 1e-6;
  const previous = previousTimes();
  const time = shown.playbackTime ?? (shown.time > 0 ? shown.time : null);
  const lab = opIsExperimental(S.manifest, op);
  const home = S.job!.setups.find(({id}) => id === setup);
  const rotaryCut = S.manifest?.kind(op.kind)?.schema?.app_supported?.some((cell: any) => cell.chart === 'cylinder');
  const indexed = op.orientation || op.readouts?.rotaryIndex || (home?.rotaryAxis?.zeroOnAxis && !home.threeAxis && !rotaryCut);
  const a = S.job!.rotaryAxes?.includes('A') && indexed ? indexA(op) : null;
  // What changed for this toolpath since the job it is compared with.
  const cq = opConsequence(op.id);
  const changed = cq ? [cq.cuts === 'stopped' && 'No longer cuts', cq.cuts === 'started' && 'Now cuts',
    cq.selection && 'Selection changed', cq.moved && 'Moved'].filter(Boolean).join(' · ') : '';
  const said = changed && <span class={cx('cq', cq.cuts && 'cuts')} title={cq.cuts === 'stopped' ? shown.reason ?? undefined : undefined}>{changed}</span>;
  const extent = !off && wrappedEndPicks(withPending(op), null);
  const currentPath = !off && !previous && !updating(op.id) && shown.status === 'generated';
  const coverage = currentPath && adaptiveCoverage(shown);
  const depth = currentPath && exteriorDepth(shown);
  const shortFloor = depth && depth.inherited && depth.aboveModel && !depth.viseLimited;
  const note = !off && !previous && shown.status === 'generated' && pathNotes(shown.readouts)[0];
  let sub;
  let adaptiveNotice: {text:string, detail?:string} | undefined;
  if (draft) sub = <small>{said}{needsLine(draftNeedsOf(op)) || 'Planning'}</small>;
  else if (state && !off) sub = <small>{said}{rowText(state, state === 'calc' ? elapsed(plan) : '')}</small>;
  else if (refused) sub = <small>{said}{shown.refusal?.title ?? shown.reason ?? 'No toolpath'}</small>;
  else if (errors) sub = <small>{said}{errors === 1 ? shown.errors[0].text : shown.errorSummary ?? `${errors} toolpath issues`}</small>;
  else if (coverage) adaptiveNotice = {text:shortFloor ? `${coverage.title} · ${depth.title}` : coverage.title,
    detail:coverage.detail || undefined};
  else if (extent && extent.missing.length > 0 && !shown.warning) {
    const tool = S.job!.toolLibrary?.find((tool: any) => tool.id === shown.toolId);
    const cutter = [
      shown.toolNumber != null && `T${shown.toolNumber}`,
      Number.isFinite(tool?.diameter) && `Ø${num(tool.diameter, 3)} mm`,
    ].filter(Boolean);
    const text = [...cutter, extent.missing.length === 2 ? '2 ends excluded' : '1 end missing'].join(' · ');
    sub = <small title={wrappedExtent(extent)}>{said}<span>{text}</span></small>;
  }
  else if (shown.warning && !off && (shown.warning.kind !== 'adaptive_coverage' || !previous && shown.status !== 'generated')) {
    sub = <small title={planWarning(shown.warning.text)}>{said}{planWarning(shown.warning.text)}</small>;
  }
  else if (shortFloor) adaptiveNotice = {text:depth.title, detail:depth.detail};
  else if (note) sub = <small title={note.detail}>{said}{note.title}</small>;
  else sub = <small>{said}{lab && <LabTag />}{shown.toolNumber != null ? `T${shown.toolNumber} · ` : ''}{shown.toolDescription ?? ''}</small>;
  const cls = cx('orow', adaptiveNotice && 'has-adaptive-notice', selected && 'on', current === op.id && 'playing', done && 'done', off && 'off', draft && 'draft', state && !off && !draft ? state : null,
    !state && (refused || coverage) && 'warn', !state && errors && 'err', drag.over?.id === op.id && `drop-${drag.over!.after ? 'after' : 'before'}`, drag.id === op.id && 'dragging');
  return <button class={cls} aria-current={current === op.id} aria-pressed={selected} draggable
    title="Double-click to edit. Drag to change the order."
    onClick={(e) => {
      if (e.detail === 0) select(op.id);
      else if (!selected) select(op.id, {editor:false});
    }}
    onDblClick={() => select(op.id)}
    onPointerEnter={() => lightOp(op.id)} onPointerLeave={() => lightOp(null)}
    onContextMenu={(e) => { e.preventDefault(); S.ctxMenu = {x:e.clientX, y:e.clientY, op:op.id}; redraw(); }}
    onDragStart={(e) => { drag.start(op.id, setup); e.dataTransfer!.effectAllowed = 'move'; e.dataTransfer!.setData('text/plain', op.id); }}
    onDragOver={(e) => {
      if (!drag.id || drag.setup !== setup || drag.id === op.id) return;
      e.preventDefault();
      const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
      drag.hover(op.id, e.clientY > r.top + r.height / 2);
    }}
    onDrop={(e) => { e.preventDefault(); drag.drop(); }}
    onDragEnd={() => drag.end()}>
    <span class="n" aria-hidden="true">{state === 'built' && !off ? <Check /> : <Glyph name={S.manifest?.kind(op.kind)?.picker?.glyph} />}</span>
    <span class="t"><b><span>{shown.name}</span>{shown.isNew && <span class="tag new">New</span>}</b>{sub}</span>
    <span class="op-row-meta num">{a != null && <span class="op-index">A{rotaryDirection(a)}°</span>}
      {/* A built path does not update the snapshot's time. */}
      {draft ? <span class="drafttag">Draft</span>
        : <span title={!off && time ? timingTitle(shown.timing) : undefined}>{off ? 'off' : time ? <>{previous && <small class="clock-tag">was </small>}{clock(time)}{timingLabel(shown.timing) && <small class="clock-tag quiet"> {timingLabel(shown.timing)}</small>}</> : ''}</span>}
      {cq?.time && <span class="cq-d" title={[`Was ${clock(cq.time.before)}`, timingTitle(cq.time.timing)].filter(Boolean).join(' · ')}>{signed(cq.time.after - cq.time.before)}</span>}
    </span>
    {adaptiveNotice && <small class="adaptive-row-notice" title={adaptiveNotice.detail}>
      <span>{adaptiveNotice.text}</span>{said && <> {said}</>}
    </small>}
  </button>;
}

interface Drag {id: string | null, setup: string | null, over: {id: string, after: boolean} | null, start(id: string, setup: string): void, hover(id: string, after: boolean): void, drop(): void, end(): void}

// A toolpath dragged within its setup: the line where it would land shows,
// and dropping sends the new order.
function useDrag(): Drag {
  const [state, setState] = useState<{id: string | null, setup: string | null, over: {id: string, after: boolean} | null}>({id:null, setup:null, over:null});
  return {
    ...state,
    start:(id, setup) => setState({id, setup, over:null}),
    hover:(id, after) => { if (state.over?.id !== id || state.over.after !== after) setState({...state, over:{id, after}}); },
    drop:() => {
      const {id, setup, over} = state;
      setState({id:null, setup:null, over:null});
      if (!id || !setup || !over) return;
      const order = S.job!.setups.find((s) => s.id === setup)!.ops.map((o) => o.id).filter((x) => x !== id);
      order.splice(order.indexOf(over.id) + (over.after ? 1 : 0), 0, id);
      noteReorder(enqueue('Reorder toolpaths', (job) => api.reorder(job, {setup, order})));
    },
    end:() => setState({id:null, setup:null, over:null}),
  };
}

function SetupBlock({setup, index, drag}: {setup: any, index: number, drag: Drag}) {
  version.value;
  const shut = S.shut?.has(setup.id);
  const focused = S.focus === setup.id;
  const appending = S.adding === setup.id && !S.switching && !insertionPoint(setup, S.addAfter).after;
  // While its plan is made a setup shows its settled time before;
  // a subtotal is the job clock's to show, not a row's.
  const time = S.timeline.setups.find((x: any) => x.id === setup.id), reading = time && clockState(setup.id);
  const seconds = !time ? setup.time : reading.tag === 'so far' ? null : reading.total;
  const tag = !time ? previousTimes() ? 'was' : null : reading.tag === 'previous' ? 'was' : reading.tag;
  const timing = time ? reading.timing : setup.timing;
  const fold = (e: Event) => {
    e.stopPropagation();
    S.shut ??= new Set();
    if (shut) S.shut.delete(setup.id); else S.shut.add(setup.id);
    redraw();
  };
  const lock = focused ? 'Work in the whole job again' : `Work in Setup ${index + 1} only`;
  return <div class="setup">
    <div role="button" tabIndex={0} data-setup-id={setup.id} class={cx('srow', S.panel?.kind === 'setup' && S.panel.id === setup.id && 'on', S.focus && !focused && 'away')} aria-expanded={!shut}
      onClick={() => { openPanel({kind:'setup', id:setup.id, tab:S.panel?.kind === 'setup' ? S.panel.tab : 'wcs'}); showSetup(setup.id); }}
      onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); (e.currentTarget as HTMLElement).click(); } }}>
      <button class="chev" onClick={fold} aria-label={shut ? 'Unfold' : 'Fold'} title={shut ? 'Unfold' : 'Fold'}><svg viewBox="0 0 12 12"><path d="M4.5 2.5 8 6l-3.5 3.5" /></svg></button>
      <span class="sq">S{index + 1}</span>
      <span class="t"><b>Setup {index + 1}</b><small>{setupSub(setup)}</small></span>
      <span class="num" title={seconds ? timingTitle(timing) : undefined}>{seconds ? <>{tag && tag !== 'checking' && <small class="clock-tag">{tag} </small>}{clock(seconds)}{timingLabel(timing) && <small class="clock-tag quiet"> {timingLabel(timing)}</small>}</> : ''}</span>
      <button class="lock" onClick={(e) => { e.stopPropagation(); setFocus(focused ? null : setup.id); }} aria-pressed={focused} title={lock} aria-label={lock}>
        <svg viewBox="0 0 12 12"><circle cx="6" cy="6" r="3.6" /><path d="M6 .8v2M6 9.2v2M.8 6h2M9.2 6h2" /></svg>
      </button>
    </div>
    {!shut && <div class="ops">
      {setup.ops.map((op: any) => <OpRow key={op.id} op={op} setup={setup.id} drag={drag} />)}
      <button class={cx('addrow', appending && 'on')} onClick={() => openAdder(setup.id)} title={`Add a toolpath at the end of Setup ${index + 1}`}>
        <span class="plus"><svg viewBox="0 0 12 12"><path d="M6 2v8M2 6h8" /></svg></span>Add toolpath
      </button>
    </div>}
  </div>;
}

export function Browser() {
  version.value;
  const drag = useDrag();
  const list = useRef<HTMLDivElement>(null);
  const job = S.job;
  const addButton = useRef<HTMLButtonElement>(null);
  const [creatingFor, setCreatingFor] = useState<string | null>(null);
  const [createdSetup, setCreatedSetup] = useState<string | null>(null);
  useEffect(() => {
    if (creatingFor && creatingFor !== job?.jobId) setCreatingFor(null);
  }, [creatingFor, job?.jobId]);
  useEffect(() => {
    if (!createdSetup) return;
    const row = list.current?.querySelector<HTMLElement>(`[data-setup-id="${CSS.escape(createdSetup)}"]`);
    row?.focus({preventScroll:true});
    row?.scrollIntoView({block:'nearest'});
    setCreatedSetup(null);
  }, [createdSetup]);
  // Follow the playhead only when the current row changes, so a redraw
  // never pulls the rows out of view under the reader.
  const on = S.selected && S.doc?.ops.has(S.selected) ? S.selected : S.current;
  useEffect(() => {
    list.current?.querySelector('.orow.on, .orow.playing')?.scrollIntoView({block:'nearest'});
  }, [on]);
  const total = S.timeline.total, reading = clockState();
  const selected = S.doc?.ops.get(S.selected);
  const canConfigure = job && S.manifest?.entity('setup').create;
  return <>
    <div class="phead">
      <IconButton icon="panel" label="Hide the job" onClick={() => { S.leftOpen = false; redraw(); }} />
      <h2>Operations</h2>
      {total > 0 && reading.total != null && <span class="num browser-time" title={timingTitle(reading.timing)}>{clock(reading.total)}{(reading.tag && reading.tag !== 'checking') && <small class="clock-tag on">{reading.tag}</small>}{timingLabel(reading.timing) && <small class="clock-tag quiet">{timingLabel(reading.timing)}</small>}</span>}
      {!!job?.setups.length && <button class="btn small" onClick={openActiveAdder} title="Add a toolpath to the setup in view (A)"><Icon name="plus" />Add</button>}
    </div>
    <div class="pbody" ref={list}>
      {job && S.manifest && <>
        <JobHead />
        <JobLine />
      </>}
      <div class="tree">
        {!job && <p class="empty">Open a part to start a job.</p>}
        {job && S.doc && S.doc.setups.map((setup: any) => <SetupBlock key={setup.id} setup={setup.record} index={setup.index} drag={drag} />)}
        {canConfigure && <div class="create-setup-entry">
          <button ref={addButton} type="button" class="btn wide" aria-haspopup="dialog" onClick={() => setCreatingFor(job!.jobId)}>
            <Icon name="plus" />Add setup
          </button>
        </div>}
      </div>
    </div>
    {Boolean(S.doc?.ops.size) && <div class="job-edit"><button class="btn" disabled={!selected}
      onClick={() => selected && select(selected.id)}>Edit operation</button></div>}
    {creatingFor && creatingFor === job?.jobId && <CreateSetup jobId={creatingFor}
      close={() => { setCreatingFor(null); addButton.current?.focus(); }}
      created={id => { setCreatingFor(null); openPanel({kind:'setup', id, tab:'wcs'}); setCreatedSetup(id); }}
      prerequisite={kind => {
        setCreatingFor(null);
        openPanel(kind === 'machine' ? {kind} : {kind, role:'part'});
      }} />}
  </>;
}

