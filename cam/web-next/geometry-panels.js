import { displayNumber, field, fmt, hint, link, note, section } from './ui.js';

const surfaceKinds = ['parallel','waterline','scallop','finish3d','restRough','rest','pencil'];
const indexedKinds = ['facing','face','contour','profile','outside_profile','trace','parallel','parallel_finish','waterline','waterline_finish'];
const boundsFields = [['minX','Minimum X'],['maxX','Maximum X'],['minY','Minimum Y'],['maxY','Maximum Y']];
const limitFields = {
  slopeMin:['Minimum slope','°',0], slopeMax:['Maximum slope','°',90],
  floorZ:['Depth limit Z','mm'], breakthrough:['Breakthrough','mm',0],
};
const reset = '$calc';
const rotaryAxes = (s) => s.machines?.find(({id}) => id === s.job.settings.machine?.profileId)?.rotaryAxes || [];
const catalog = (s, op) => s.operationKinds?.find((entry) => entry.id === op.kind || entry.nativeKind === op.kind);
const canEdit = (s, op, key) => {
  const entry = catalog(s,op);
  if (entry) return entry.available !== false && entry.editableParams?.includes(key);
  // Older snapshots without the catalog still use the native rectangle/slope strategies.
  return !['slopeMin','slopeMax','containment'].includes(key) || ['parallel','waterline','parallel_finish','waterline_finish'].includes(op.kind);
};
const limitKeys = (s, op, key) => (key === 'depth' ? ['floorZ','breakthrough'] : ['slopeMin','slopeMax','floorZ'])
  .filter((k) => canEdit(s,op,k) || op.params?.[k]?.value != null);
const savedUnsupported = (s,op,k) => op.params?.[k]?.source === 'override' && !canEdit(s,op,k);
const editableAxes = (s,op) => indexedKinds.includes(op.kind) ? rotaryAxes(s) : [];

function valueOf(op, key, draft) {
  const param = op.params?.[key];
  return draft[key] === reset ? param?.calc ?? limitFields[key][2] : draft[key];
}
const number = (value) => value == null || value === '' ? NaN : Number(value);
const angleText = (draft, axes) => axes.map((axis) => `${axis}${fmt(number(draft[axis]),'°')}`).join(', ');
function rectangleBounds(draft) {
  const rect = Object.fromEntries(boundsFields.map(([key]) => [key,number(draft[key])]));
  return Object.values(rect).every(Number.isFinite) && rect.minX < rect.maxX && rect.minY < rect.maxY ? rect : null;
}

export function geometryDraft(s, op, key, [min = [],max = []] = []) {
  if (key === 'boundary') {
    const rectangle = op.params?.containment?.value;
    const bounds = op.orientation ? {} : {minX:min[0],maxX:max[0],minY:min[1],maxY:max[1]};
    return {mode:rectangle ? 'rectangle' : 'whole',...bounds,...rectangle};
  }
  if (key === 'axis') {
    const authored = op.orientation;
    const angles = Object.fromEntries(rotaryAxes(s).map((axis) => [axis,authored?.kind === 'rotary'
      ? authored[axis.toLowerCase()] ?? 0 : op.readouts?.rotaryIndex?.[axis] ?? 0]));
    // Retain requested joints after a machine change so the row still explains a refusal.
    for (const axis of ['A','B','C']) {
      if (authored?.kind === 'rotary' && authored[axis.toLowerCase()] != null) angles[axis] = authored[axis.toLowerCase()];
    }
    return {mode:authored?.kind || 'setup',...angles};
  }
  return Object.fromEntries(limitKeys(s,op,key).map((k) => [k,op.params?.[k]?.value ?? limitFields[k][2] ?? '']));
}

export function geometrySummary(s, op, key, draft) {
  if (key === 'boundary') {
    if (!canEdit(s,op,'containment')) return draft.mode === 'whole' ? 'No boundary' : 'Saved rectangle (unsupported)';
    if (draft.mode === 'whole') return 'Whole part';
    const rect = rectangleBounds(draft);
    return rect ? `X ${fmt(rect.minX,' mm')} to ${fmt(rect.maxX,' mm')} · Y ${fmt(rect.minY,' mm')} to ${fmt(rect.maxY,' mm')}` : 'Enter ordered X and Y bounds';
  }
  if (key === 'axis') {
    if (draft.mode === 'setup') return 'Setup Z';
    if (draft.mode === 'tool_axis') return `Tool axis [${op.orientation.axis.map((v) => displayNumber(v,4)).join(', ')}]`;
    const axes = ['A','B','C'].filter((axis) => axis in draft);
    return axes.every((axis) => Number.isFinite(number(draft[axis]))) ? angleText(draft,axes) : 'Enter rotary angles';
  }
  const value = (k) => savedUnsupported(s,op,k) ? NaN : number(valueOf(op,k,draft));
  const parts = [];
  if (Number.isFinite(value('floorZ'))) parts.push(`Z to ${fmt(value('floorZ'),' mm')}`);
  if (['slopeMin','slopeMax'].some((k) => k in draft && !savedUnsupported(s,op,k)) &&
      (value('slopeMin') !== 0 || value('slopeMax') !== 90 || !parts.length)) {
    const lo = value('slopeMin'), hi = value('slopeMax');
    parts.push(`${fmt(Number.isFinite(lo) ? lo : 0,'°')}–${fmt(Number.isFinite(hi) ? hi : 90,'°')} slope`);
  }
  if (Number.isFinite(value('breakthrough')) && value('breakthrough') !== 0) parts.push(`${fmt(value('breakthrough'),' mm')} breakthrough`);
  for (const k of Object.keys(draft).filter((k) => savedUnsupported(s,op,k) && draft[k] !== reset)) {
    const [label,unit] = limitFields[k];
    parts.push(`Saved ${label.toLowerCase()} ${fmt(number(draft[k]),unit)} (unsupported)`);
  }
  return parts.join(' · ') || 'Calculated depth';
}

export function geometryRows(s, op, kind) {
  const rows = [];
  function add(key,label,changed,editable) {
    const draft = geometryDraft(s,op,key);
    let value = geometrySummary(s,op,key,draft);
    if (key === 'boundary' && canEdit(s,op,'containment') && draft.mode === 'rectangle' && rectangleBounds(draft)) {
      value = `Rectangle ${displayNumber(draft.maxX - draft.minX,2)} × ${fmt(draft.maxY - draft.minY,' mm')}`;
    }
    rows.push({key,label,value,changed,editable:Boolean(editable)});
  }
  const surface = surfaceKinds.includes(kind);
  if (op.params?.containment?.value || surface && canEdit(s,op,'containment')) {
    add('boundary','Boundary',Boolean(op.params?.containment?.value),true);
  }
  if (surface || kind === 'contour') {
    const key = surface ? 'limits' : 'depth';
    const keys = limitKeys(s,op,key);
    const changed = keys.some((k) => op.params?.[k]?.source === 'override');
    if (keys.length) add(key,surface ? 'Limits' : 'Depth',changed,changed || keys.some((k) => canEdit(s,op,k)));
  }
  const index = editableAxes(s,op).length > 0;
  if (surface || kind === 'contour' || index || op.orientation) add('axis','Tool axis',Boolean(op.orientation),index || Boolean(op.orientation));
  return rows;
}

function numericField(id, key, label, value, unit, options = {}) {
  return field(id,label,value,{type:'number',unit,bind:`panel-field:${key}`,...options});
}

export function geometryControls(s, op, key, draft) {
  if (key === 'boundary') {
    if (!canEdit(s,op,'containment')) {
      return section('Saved boundary',field('boundary-mode','Rectangle',draft.mode,{bind:'panel-field:mode',
        options:[['rectangle','Keep saved rectangle'],['whole','Remove saved rectangle']]}) +
        hint('This operation does not support rectangle containment.'));
    }
    const mode = field('boundary-mode','Boundary',draft.mode,{bind:'panel-field:mode',options:[['whole','Whole part'],['rectangle','Rectangle']]});
    const inputs = draft.mode === 'rectangle' ? boundsFields.map(([k,label]) => numericField(k,k,label,draft[k],'mm',{extra:'required'})).join('') + hint('Centre inside · operation XY') : '';
    return section('Cutting area',mode + inputs + hint('Limits cutting passes. Entries and links may start outside it.'));
  }
  if (key === 'axis') {
    const axes = editableAxes(s,op);
    const modes = [['setup','Setup Z']];
    if (axes.length || op.orientation?.kind === 'rotary') modes.push(['rotary',axes.length ? 'Rotary angles' : 'Saved rotary angles']);
    if (op.orientation?.kind === 'tool_axis') modes.push(['tool_axis','Tool axis vector']);
    const mode = field('axis-mode','Orientation',draft.mode,{bind:'panel-field:mode',options:modes});
    const angles = draft.mode === 'rotary' ? axes.map((axis) => numericField(`index-${axis}`,axis,`${axis} angle`,draft[axis],'°',{extra:'required'})).join('') : '';
    const resolved = op.readouts?.rotaryIndex;
    const planned = axes.filter((axis) => Number.isFinite(resolved?.[axis]));
    const explanation = draft.mode === 'tool_axis' ? hint(geometrySummary(s,op,key,draft)) : '';
    return section('Orientation',mode + angles + explanation + (planned.length ? hint(`Current plan: ${angleText(resolved,planned)}`) : ''));
  }
  const inputs = limitKeys(s,op,key).map((k) => {
    const [label,unit] = limitFields[k];
    const p = op.params?.[k];
    const invalid = p?.valid === false && draft[k] !== reset && String(p.value) === String(draft[k]);
    const unsupported = savedUnsupported(s,op,k);
    if (unsupported && draft[k] === reset) return hint(`Removing saved ${label.toLowerCase()}.`);
    const attrs = {disabled:!canEdit(s,op,k),invalid};
    if (unit === '°') Object.assign(attrs,{min:0,max:90});
    if (k === 'breakthrough') attrs.min = 0;
    const control = numericField(`param-${k}`,k,unsupported ? `${label} (unsupported)` : label,valueOf(op,k,draft),unit,attrs);
    const clear = p?.source === 'override' && draft[k] !== reset ?
      link('Reset','panel-set',{value:`${k}:${reset}`,name:`Reset ${label} to calculated`}) : '';
    return control + clear + (invalid && p.message ? note(p.message,'bad') : '');
  }).join('');
  return section(key === 'depth' ? 'Depth in operation coordinates' : 'Cutting limits',inputs +
    (('slopeMin' in draft || 'slopeMax' in draft) ? hint('Slope is measured from horizontal in the operation frame.') : ''));
}

export function geometryPatch(s, op, key, draft) {
  const previous = geometryDraft(s,op,key);
  if (key === 'boundary') {
    if (draft.mode === 'whole') return previous.mode === 'whole' ? null : {reset:['containment']};
    if (!canEdit(s,op,'containment')) return null;
    const rect = rectangleBounds(draft);
    if (!rect) return null;
    if (previous.mode === draft.mode && boundsFields.every(([k]) => previous[k] === rect[k])) return null;
    return {params:{containment:rect}};
  }
  if (key === 'axis') {
    if (draft.mode === 'setup') return op.orientation ? {orientation:null} : null;
    if (draft.mode !== 'rotary') return null;
    const axes = editableAxes(s,op);
    if (!axes.length || !axes.every((axis) => Number.isFinite(number(draft[axis])))) return null;
    if (previous.mode === 'rotary' && axes.every((axis) => previous[axis] === number(draft[axis]))) return null;
    const orientation = op.orientation?.kind === 'rotary' ? {...op.orientation} : {kind:'rotary'};
    for (const axis of axes) orientation[axis.toLowerCase()] = number(draft[axis]);
    return {orientation};
  }
  const params = {}, resets = [];
  for (const k of limitKeys(s,op,key)) {
    if (String(draft[k]) === String(previous[k])) continue;
    if (draft[k] === reset && op.params?.[k]?.source === 'override') { resets.push(k); continue; }
    if (!canEdit(s,op,k)) continue;
    const v = number(draft[k]);
    if (!Number.isFinite(v) || k === 'breakthrough' && v < 0 || limitFields[k][1] === '°' && (v < 0 || v > 90)) return null;
    if (v !== number(previous[k])) params[k] = v;
  }
  if (canEdit(s,op,'slopeMin') && canEdit(s,op,'slopeMax') && number(valueOf(op,'slopeMin',draft)) > number(valueOf(op,'slopeMax',draft))) return null;
  const patch = {};
  if (Object.keys(params).length) patch.params = params;
  if (resets.length) patch.reset = resets;
  return Object.keys(patch).length ? patch : null;
}
