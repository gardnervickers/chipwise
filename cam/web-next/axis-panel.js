import { button, displayNumber, field, fmt, h, hint, note, section, segmented } from './ui.js';

// The strategy catalog says which operations can plan tilted away from setup Z.
const indexable = (s,op) => s.operationKinds?.find((entry) => entry.id === op.kind || entry.nativeKind === op.kind)
  ?.schema?.app_supported?.some(({chart}) => chart === 'tilted');
export function editableAxes(s,op) {
  if (!indexable(s,op)) return [];
  return s.machines?.find(({id}) => id === s.job.settings.machine?.profileId)?.rotaryAxes || [];
}
// Picks that set the tool axis: a face's normal or axis, or an edge's line.
const picks = {face:'Faces',edge:'Edges'};
export const axisPickMode = (draft) => picks[draft.mode] || null;

const vectorText = (axis) => '[' + axis.map((v) => displayNumber(v,4)).join(', ') + ']';
const angleText = (angles) => Object.entries(angles).map(([axis,v]) => axis + fmt(v,'°')).join(', ');

export function axisDraft(s,op) {
  const orientation = op.orientation;
  const angles = Object.fromEntries(editableAxes(s,op).map((axis) => [axis,op.readouts?.rotaryIndex?.[axis] ?? 0]));
  // Preserve requested joints that disappeared after a machine change.
  if (orientation?.kind === 'rotary') for (const [key,v] of Object.entries(orientation)) {
    if (key !== 'kind') angles[key.toUpperCase()] = v;
  }
  return {mode:orientation?.kind || 'setup',angles,pick:null,flip:false};
}

export function axisSummary(s,op,draft) {
  if (draft.mode === 'setup') return 'Setup Z';
  if (draft.mode === 'tool_axis') return 'Tool axis ' + vectorText(op.orientation.axis);
  if (axisPickMode(draft)) {
    const picked = s.features?.find(({id}) => id === draft.pick);
    return draft.pick ? (picked?.name || draft.pick) + (draft.flip ? ' · flipped' : '')
      : draft.mode === 'face' ? 'Pick a face: a flat face gives its normal, a round face its axis' : 'Pick a straight or round edge';
  }
  return Object.values(draft.angles).every((v) => v !== '' && Number.isFinite(Number(v)))
    ? angleText(draft.angles) : 'Enter rotary angles';
}

export function axisRequest(s,op,draft) {
  if (axisPickMode(draft)) return draft.pick ? {[draft.mode]:draft.pick,flip:draft.flip} : null;
  if (draft.mode === 'setup') return {orientation:null};
  if (draft.mode === 'tool_axis') return {orientation:op.orientation};
  if (!editableAxes(s,op).length || Object.values(draft.angles).some((v) => v === '' || !Number.isFinite(Number(v)))) return null;
  const orientation = {kind:'rotary'};
  for (const [axis,value] of Object.entries(draft.angles)) orientation[axis.toLowerCase()] = Number(value);
  return {orientation};
}

// Each request owns its result, including when a draft cycles back to an earlier value.
export async function refreshAxis(s,panel,op,request,isCurrent,onResult) {
  const body = axisRequest(s,op,panel.draft);
  const pending = {body};
  panel.axisPreview = pending;
  if (!body) return;
  const current = () => s.panel === panel && panel.axisPreview === pending && s.job.rev === panel.rev && isCurrent();
  try {
    const result = await request(body);
    if (!current() || result.rev !== panel.rev) return;
    pending.result = result;
  } catch (error) {
    if (!current()) return;
    pending.error = error.message;
  }
  onResult();
}

export function axisPatch(s,op,panel) {
  const {body,result} = panel.axisPreview || {};
  if (panel.rev !== s.job.rev || !result?.inTravel || result.rev !== panel.rev ||
      JSON.stringify(body) !== JSON.stringify(axisRequest(s,op,panel.draft))) return null;
  const proposed = result.orientation;
  const old = op.orientation ?? null;
  if (proposed === undefined || JSON.stringify(old) === JSON.stringify(proposed)) return null;
  if (old?.kind === 'rotary' && proposed?.kind === 'rotary' &&
      Object.keys({...old,...proposed}).every((axis) => (old[axis] ?? 0) === (proposed[axis] ?? 0))) return null;
  return {orientation:proposed};
}

export function axisControls(s,op,draft) {
  const axes = editableAxes(s,op);
  const modes = [['setup','Setup Z']];
  if (axes.length) modes.push(['face','Face'],['edge','Edge'],['rotary','Angles']);
  else if (draft.mode === 'rotary') modes.push(['rotary','Saved angles']);
  if (op.orientation?.kind === 'tool_axis') modes.push(['tool_axis','Saved vector']);
  const fields = draft.mode === 'rotary' ? axes.map((axis) =>
    field('index-'+axis,axis+' angle',draft.angles[axis],{type:'number',unit:'°',bind:'panel-field:'+axis,extra:'required'})).join('') : '';
  const picked = axisPickMode(draft) && draft.pick ? button('Flip','flip-axis',{pressed:draft.flip}) : '';
  const selection = axisPickMode(draft) || draft.mode === 'tool_axis' ? hint(axisSummary(s,op,draft)) + picked : '';
  return section('Orientation',segmented('Tool axis',modes,draft.mode,'axis-mode') + fields + selection) +
    '<div id="axis-result" aria-live="polite">' + axisResult(s,op,s.panel) + '</div>';
}

export function axisResult(s,op,panel) {
  const {body,result,error} = panel?.axisPreview || {};
  if (error) return '<div class="sect">' + note(error,'bad') + '</div>';
  if (!result) return body ? '<div class="sect">' + hint('Checking rotary travel…') + '</div>' : '';
  const {angles,errorDeg,inTravel,axis,nearestAxis,codes} = result;
  const errorText = errorDeg > 0 && errorDeg < .01 ? errorDeg.toPrecision(2) + '°' : fmt(errorDeg,'°');
  const old = op.readouts?.rotaryIndex ?? result.previousAngles;
  const row = (label,value) => `<dt>${h(label)}</dt><dd>${h(value)}</dd>`;
  const joints = Object.entries(angles || {}).map(([axis,v]) => row((inTravel ? 'Rotary ' : 'Nearest rotary ') + axis,
    inTravel ? fmt(old?.[axis],'°') + ' → ' + fmt(v,'°') : fmt(v,'°'))).join('');
  const normal = axis && axisPickMode(panel.draft) ? row('Picked axis (part)',vectorText(axis)) : '';
  const setup = s.job.setups.find((item) => item.ops?.some(({id}) => id === op.id));
  const position = section('Machine position','<dl class="axis-readouts">' + normal + joints +
    row('Axis error',errorText) + row('Work offset',setup?.wcs || s.job.settings.wcs || '—') + '</dl>' +
    (inTravel && joints ? hint('The machine holds this index while the operation cuts.') : ''));
  const requiresRotary = codes?.includes('rotary_required');
  const refusal = !inTravel ? `<section class="sect note bad"><strong>${requiresRotary ? 'This orientation requires a rotary axis' : 'This machine cannot point there'}</strong>` +
    (nearestAxis ? hint('Nearest machine axis (part) ' + vectorText(nearestAxis) + ' · ' + errorText + ' away') : '') +
    '<div class="actions">' + (requiresRotary ? '' : button('Pick again','pick-axis')) +
    button('Use setup Z','axis-mode',{value:'setup'}) + '</div></section>' : '';
  return refusal + position + (inTravel ? section('Checks',hint('Orientation within rotary travel.') +
    hint('Linear travel and tool, holder and fixture clearance are checked during planning and verification.')) : '');
}
