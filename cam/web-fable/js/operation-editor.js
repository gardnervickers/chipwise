import { clock, h, icon, trim } from './ui.js';

const parameter = key => key.startsWith('params.') ? key.slice(7) : null;
const baseValue = (op,key) => key === 'params.strategy' ? requestedRoughingStrategy(op)
  : parameter(key) ? op.params[parameter(key)]?.value : op[key];

export function requestedRoughingStrategy(op) {
  const param = op.params?.strategy;
  return op.requestedStrategy ?? (param?.source === 'auto' ? 'automatic' : param?.value);
}

const displayedOperation = (base,draft) => draft?.source === 'edited' && draft.result ? draft.result.op : base;

/** A pending edit still shows the installed path. */
export function roughingStrategyCaption(base, draft) {
  const op = displayedOperation(base,draft);
  const current = draft?.fields.size > 0 && (draft.source === 'current' || !draft.result);
  const path = {raster:'Raster', offset:'Offset', adaptive:'Adaptive'}[op.effectiveStrategy];
  if (!op.enabled || op.status !== 'generated') {
    return path ? `Planner selected ${path} · no generated path` : 'No generated path';
  }
  if (!path) return 'Generated strategy unavailable';
  const detail = op.effectiveStrategy === 'raster' ? 'parallel passes'
    : op.effectiveStrategy === 'offset' ? 'nested contours'
    : {engagement_front:'engagement front', disk_front:'disk front'}[op.pathStrategy] ?? '';
  return `${current ? 'Current path uses' : 'Using'} ${path}${detail ? ' · ' + detail : ''}`;
}

export function displayedAdaptiveCoverage(base,draft) {
  const op = displayedOperation(base,draft);
  return op.enabled && op.status === 'generated' && op.effectiveStrategy === 'adaptive'
    && op.adaptiveCoverage?.layers?.length ? op.adaptiveCoverage : null;
}

const residualKinds = [
  ['reachableResidualMm2','Reachable'],
  ['unresolvedResidualMm2','Unresolved'],
  ['unreachableResidualMm2','Beyond cutter reach'],
];
const measured = n => Number.isFinite(n) && n >= 0;
const layerZ = layer => Number.isFinite(layer.tipZMm) ? ` at Z ${trim(layer.tipZMm,3)} mm` : '';
const areaText = n => `${n > 0 && n < .01 ? '<0.01' : trim(n,2)} mm²`;
const boundText = n => `${Math.ceil(n * 10) / 10}°`;

/** Residual classes partition each Z slice. Only compare areas from different slices. */
export function adaptiveCoverageSummary({layers}) {
  let worst = null, incomplete = false, missing = 0, ordinary = null, confined = null;
  let confinedStrokes = 0, confinedLength = 0, firstUnentered;
  const peaks = new Map();
  for (const layer of layers) {
    let total = 0;
    for (const [key] of residualKinds) {
      const area = layer[key];
      total += measured(area) ? area : NaN;
      if (measured(area) && area > (peaks.get(key)?.[key] ?? 0)) peaks.set(key,layer);
    }
    if (!measured(total)) missing++;
    else if (!worst || total > worst.area) worst = {area:total,layer};
    incomplete ||= layer.reachableResidualMm2 > 0 || layer.unresolvedResidualMm2 > 0
      || layer.unenteredAreas?.length > 0;
    if (!firstUnentered && layer.unenteredAreas?.length) firstUnentered = layer;
    if (measured(layer.ordinaryMaxDeg)) ordinary = Math.max(ordinary ?? 0,layer.ordinaryMaxDeg);
    if (layer.confinedStrokes > 0) {
      confinedStrokes += layer.confinedStrokes;
      confinedLength += measured(layer.confinedLengthMm) ? layer.confinedLengthMm : NaN;
      if (measured(layer.confinedMaxDeg)) confined = Math.max(confined ?? 0,layer.confinedMaxDeg);
    }
  }
  const heading = incomplete ? 'Incomplete clearing' : missing ? 'Partial coverage report'
    : worst?.area > 0 ? 'Stock outside cutter reach' : 'No remaining area reported';
  const residual = worst?.area > 0 ? `Largest layer residual · ${areaText(worst.area)}${layerZ(worst.layer)}` : '';
  const bounds = [];
  if (ordinary !== null) bounds.push(`Ordinary engagement ≤ ${boundText(ordinary)}`);
  if (confined !== null) bounds.push(`Confined engagement ≤ ${boundText(confined)} at entry feed`);
  const details = residualKinds.filter(([key]) => peaks.has(key)).map(([key,label]) => {
    const layer = peaks.get(key);
    return `${label} · up to ${areaText(layer[key])}${layerZ(layer)}`;
  });
  if (missing) details.push(`Residual area unavailable on ${missing} ${missing === 1 ? 'layer' : 'layers'}.`);
  if (confinedStrokes) {
    const length = measured(confinedLength) ? ` · ${trim(confinedLength,2)} mm` : '';
    details.push(`${confinedStrokes} confined ${confinedStrokes === 1 ? 'stroke' : 'strokes'}${length} at entry feed.`);
  }
  if (firstUnentered) {
    const {reason} = firstUnentered.unenteredAreas[0];
    details.push(`Unentered area${layerZ(firstUnentered)}${reason ? ' · ' + reason : ''}`);
  }
  return {heading,residual,bounds,details,warning:incomplete || missing > 0};
}

export function adaptiveCoveragePanel(coverage) {
  const {heading,residual,bounds,details,warning} = adaptiveCoverageSummary(coverage);
  return h('div.adaptive-coverage', {class:warning ? 'warn' : ''}, h('strong', {}, heading),
    residual && h('p', {}, residual),
    ...bounds.map(line=>h('p', {title:'Largest contact angle upper bound proven by the path planner.'},line)),
    details.length ? h('details', {}, h('summary', {}, 'Layer details'), ...details.map(line=>h('p', {},line))) : null);
}

/** One draft is bound to one installed operation revision. Each edit invalidates its old preview. */
export class OperationEditor {
  draft = null;
  constructor(preview, update) { this.preview = preview; this.update = update; }

  matches(context) {
    return Boolean(this.draft && context && ['jobId','opId','rev'].every(k => context[k] === this.draft[k]));
  }

  open(context, op) {
    if (this.matches(context)) return this.draft;
    this.clear();
    return this.draft = { ...context, base:op, fields:new Map(), phase:'clean', source:'current',
      sim:false, playing:false, fraction:0, result:null, error:null };
  }

  change(context, op, key, field) {
    const d = this.open(context,op);
    if (d.phase === 'applying') return;
    const old = d.fields.get(key);
    if (old && old.value === field.value && old.reset === field.reset && old.raw === field.raw && old.error === field.error) return;
    this.cancelRequest();
    d.resumeStock ||= d.sim;
    d.result = null; d.playing = false; d.sim = false; d.source = 'edited';
    if (!field.error && (field.reset ? op.params[parameter(key)]?.source !== 'override' : Object.is(baseValue(op,key),field.value))) d.fields.delete(key);
    else d.fields.set(key,field);
    d.error = [...d.fields.values()].find(f => f.error)?.error ?? null;
    d.phase = !d.fields.size ? 'clean' : d.error ? 'invalid' : d.supported ? 'waiting' : 'unsupported';
    if (d.phase === 'clean') { d.source='current';d.sim=Boolean(d.resumeStock);d.resumeStock=false; }
    if (d.phase === 'waiting') d.timer = setTimeout(() => this.request(d),350);
    this.update('edit');
  }

  patch() {
    const body = {};
    for (const [key,field] of this.draft.fields) {
      const param = parameter(key);
      if (field.reset) (body.reset ??= []).push(param);
      else if (param) (body.params ??= {})[param] = field.value;
      else body[key] = field.value;
    }
    return body;
  }

  async request(d) {
    if (d !== this.draft || !d.supported) return;
    this.cancelRequest();
    const abort = d.abort = new AbortController(), patch = this.patch();
    d.phase = 'loading'; d.error = null; this.update('status');
    try {
      const result = await this.preview(d,patch,abort.signal);
      if (this.draft !== d || abort.signal.aborted) return;
      if (result.rev !== d.rev || result.opId !== d.opId || result.op?.id !== d.opId) throw Error('Preview belongs to another operation revision.');
      d.result = result; d.confirmedPatch = patch; d.phase = 'ready';
      d.sim=Boolean(d.resumeStock && result.op.enabled && result.op.status==='generated');
      d.resumeStock=false;
    } catch (error) {
      if (this.draft !== d || abort.signal.aborted) return;
      d.error = error.message; d.phase = error.status === 409 ? 'stale' : 'failed';
    }
    this.update('result');
  }

  applicable(context) {
    if (!this.matches(context)) return null;
    const d = this.draft;
    // Disabled operations have no motion by design; their explicit edits still preview.
    if (d.phase === 'ready' && (!d.result.op.enabled || d.result.op.status === 'generated')) return d.confirmedPatch;
    if (d.phase === 'unsupported') return this.patch();
    return null;
  }

  cancelRequest() { clearTimeout(this.draft?.timer); this.draft?.abort?.abort(); }
  clear() { this.cancelRequest(); this.draft = null; }
}

export function operationDraftView(base, d) {
  if (!d) return base;
  const op = { ...base, ...d.result?.op, setup:base.setup, params:{...(d.result?.op?.params ?? base.params)} };
  for (const [key,field] of d.fields) {
    const param = parameter(key);
    if (param) {
      if (field.reset || field.error) continue;
      op.params[param] = {...op.params[param],value:field.value,source:'override'};
      if (param === 'strategy') op.requestedStrategy = field.value;
    } else op[key] = field.raw ?? field.value;
  }
  return op;
}

export function editorDock(d, controls) {
  const button = (label,click,disabled=false,primary=false) => h('button.btn', {class:primary?'primary':'quiet',disabled,onClick:click},label);
  if (!d) return h('div.op-preview-start', {}, button('Preview this cut',controls.start,!controls.hasCurrent));
  const dirty = d.fields.size > 0, ready = d.phase === 'ready', applying = d.phase === 'applying';
  const current = d.source === 'current';
  const path = current ? controls.hasCurrent : controls.hasEdited;
  let message = null;
  if (['waiting','loading'].includes(d.phase)) message = 'Generating edited path… Showing the current operation.';
  if (d.phase === 'unsupported') message = 'Live preview is unavailable on this server.';
  if (d.error) message = d.error;
  if (ready && !controls.hasEdited) message = d.result.op.reason || (d.result.op.enabled ? 'This edit has no generated path.' : 'This edit skips the operation.');
  return h('div.op-edit-dock', {},
    h('div.op-edit-heading', {}, h('strong', {}, dirty ? 'Unsaved operation preview' : 'Operation preview'),
      ready ? h('small.num', {title:'Current → edited operation time'}, `Time ${clock(d.result.baselineSeconds)} → ${clock(d.result.proposedSeconds)}`) : null),
    message && h('p.op-edit-message', {role:'status'}, message),
    ready ? h('div.seg.op-source', {role:'group','aria-label':'Preview displayed in viewport'},
      [['current','Current path',controls.hasCurrent],['edited','Edited path',controls.hasEdited]].map(([source,label,available]) =>
        h('button', {'aria-pressed':String(source===d.source),disabled:!available||applying,onClick:()=>controls.source(source)},label))) : null,
    path && !applying && (ready || !dirty) ? h('div.op-edit-transport', {},
      h('button.icon-btn', {title:d.playing?'Pause cut':'Play cut','aria-label':d.playing?'Pause cut':'Play cut',onClick:controls.play,disabled:!controls.canSim},
        icon(d.playing?'pause':'play')),
      h('input', {type:'range',min:0,max:1000,step:1,value:Math.round(d.fraction*1000),disabled:!controls.canSim,
        'aria-label':'Scrub operation preview',onInput:e=>controls.seek(Number(e.target.value)/1000)}),
      h('span.num', {},clock(d.fraction*controls.seconds)),
      h('button.btn.quiet.op-speed', {title:'Change playback speed','aria-label':`Preview speed ${controls.speed}×`,onClick:controls.cycleSpeed}, `${controls.speed}×`),
      h('button.btn.quiet.op-show-path', {hidden:!d.sim,onClick:controls.path}, 'Show path')) : null,
    path && !controls.canSim && (ready || !dirty) ? h('p.op-edit-message', {}, 'Stock playback is unavailable for this stock shape, cutter or setup.') : null,
    h('div.op-edit-actions', {}, button(dirty?'Discard':'Close preview',controls.discard,applying),
      d.phase === 'failed' ? button('Retry preview',controls.retry) : null,
      dirty ? button(applying?'Applying…':'Apply edits',controls.apply,!controls.canApply,true) : null));
}
