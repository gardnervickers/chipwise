import { displayNumber, field, fmt, hint, link, note, section } from './ui.js';
import { avoidControls, avoidDraft, avoidValue, boundaryControls, boundaryDraft, boundaryPatch, boundarySummary, heightValue } from './surface-panels.js';
export { geometryPickMode, updateZone } from './surface-panels.js';

const surfaceKinds = ['parallel','waterline','scallop','finish3d'];
const indexedKinds = ['facing','face','contour','profile','outside_profile','trace','parallel','parallel_finish','waterline','waterline_finish','scallop','scallop_finish'];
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
  return !['slopeMin','slopeMax','containment','boundary','height','avoid'].includes(key) ||
    ['parallel','waterline','scallop','parallel_finish','waterline_finish','scallop_finish'].includes(op.kind);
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
export function geometryDraft(s, op, key, bounds) {
  if (key === 'boundary') return boundaryDraft(op,bounds);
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
  const draft = Object.fromEntries(limitKeys(s,op,key).map((k) => [k,op.params?.[k]?.value ?? limitFields[k][2] ?? '']));
  if (key === 'limits') {
    if (canEdit(s,op,'height')) {
      const range = op.params?.height?.value || {};
      Object.assign(draft,{top:range.top ?? '',bottom:range.bottom ?? ''});
    }
    if (canEdit(s,op,'avoid')) Object.assign(draft,{avoid:avoidDraft(op),zone:-1});
  }
  return draft;
}

export function geometrySummary(s, op, key, draft) {
  if (key === 'boundary') return boundarySummary(draft,canEdit(s,op,'boundary') || canEdit(s,op,'containment'));
  if (key === 'axis') {
    if (draft.mode === 'setup') return 'Setup Z';
    if (draft.mode === 'tool_axis') return `Tool axis [${op.orientation.axis.map((v) => displayNumber(v,4)).join(', ')}]`;
    const axes = ['A','B','C'].filter((axis) => axis in draft);
    return axes.every((axis) => Number.isFinite(number(draft[axis]))) ? angleText(draft,axes) : 'Enter rotary angles';
  }
  const value = (k) => savedUnsupported(s,op,k) ? NaN : number(valueOf(op,k,draft));
  const parts = [];
  if (Number.isFinite(number(draft.top))) parts.push(`Top ${fmt(number(draft.top),' mm')}`);
  if (Number.isFinite(number(draft.bottom))) parts.push(`Bottom ${fmt(number(draft.bottom),' mm')}`);
  if (draft.avoid?.length) {
    const [zone] = draft.avoid;
    parts.push(draft.avoid.length === 1 ? `Avoid ${zone.name} · ${fmt(number(zone.clearance ?? 0),' mm')} clear` : `${draft.avoid.length} avoid zones`);
  }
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
    const value = geometrySummary(s,op,key,draft);
    rows.push({key,label,value,changed,editable:Boolean(editable)});
  }
  const surface = surfaceKinds.includes(kind);
  const savedBoundary = op.params?.boundary?.value || op.params?.containment?.value;
  if (savedBoundary || surface && (canEdit(s,op,'boundary') || canEdit(s,op,'containment'))) {
    add('boundary','Boundary',Boolean(savedBoundary),true);
  }
  if (surface || kind === 'contour') {
    const key = surface ? 'limits' : 'depth';
    const keys = [...limitKeys(s,op,key),...(surface ? ['height','avoid'].filter((k) => canEdit(s,op,k)) : [])];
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
  if (key === 'boundary') return boundaryControls(s,draft,canEdit(s,op,'boundary'),canEdit(s,op,'containment'));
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
  const limitInput = (k) => {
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
  };
  if (key === 'depth') return section('Depth in operation coordinates',limitKeys(s,op,key).map(limitInput).join(''));
  const slope = ['slopeMin','slopeMax'].filter((k) => k in draft).map(limitInput).join('');
  const height = ('top' in draft ? numericField('height-top','top','Top',draft.top,'mm',{extra:'placeholder="No upper limit"'}) +
    numericField('height-bottom','bottom','Bottom',draft.bottom,'mm',{extra:'placeholder="No lower limit"'}) : '') +
    ('floorZ' in draft ? limitInput('floorZ') : '');
  return (draft.avoid ? avoidControls(s,op,draft) : '') +
    (slope ? section('Slope from horizontal',slope + hint('Shading is a preview from the mesh. Blue marks faces within the slope range, red marks avoid zones. The planner checks each cutting contact.')) : '') +
    (height ? section('Height in operation Z',height) : '');
}

export function geometryPatch(s, op, key, draft) {
  const previous = geometryDraft(s,op,key);
  if (key === 'boundary') return boundaryPatch(op,draft,canEdit(s,op,'boundary'),canEdit(s,op,'containment'));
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
  if ('top' in previous) {
    const range = heightValue(draft);
    if (!range) return null;
    if (JSON.stringify(range) !== JSON.stringify(heightValue(previous))) {
      if (Object.keys(range).length) params.height = range;
      else resets.push('height');
    }
  }
  if (previous.avoid) {
    const zones = avoidValue(draft.avoid);
    if (!zones) return null;
    if (JSON.stringify(zones) !== JSON.stringify(avoidValue(previous.avoid))) {
      if (zones.length) params.avoid = zones;
      else resets.push('avoid');
    }
  }
  const patch = {};
  if (Object.keys(params).length) patch.params = params;
  if (resets.length) patch.reset = resets;
  return Object.keys(patch).length ? patch : null;
}
