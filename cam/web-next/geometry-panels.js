import { axisControls, axisDraft, axisSummary, editableAxes } from './axis-panel.js';
import { calculatedValue, field, fmt, hint, link, note, section } from './ui.js';
import { avoidControls, avoidDraft, avoidValue, boundaryControls, boundaryDraft, boundaryPatch, boundarySummary, heightValue } from './surface-panels.js';
export { geometryPickMode, updateZone } from './surface-panels.js';
import { contour } from './strategies/contour.js';
import { finish3d } from './strategies/finish3d.js';

const restKinds = ['restRough','rest','pencil'];
const surfaceKinds = ['parallel','waterline','scallop','finish3d',...restKinds];
// Focused limit captions and unset fallbacks come from the strategy hooks.
const limitFields = Object.fromEntries(Object.entries({
  ...finish3d.panelFields, breakthrough:contour.panelFields.breakthrough,
}).map(([key,{label,unit,default:fallback}]) => [key,[label,unit,fallback]]));
const reset = '$calc';
const finishGroups = {boundary:['boundary','containment'],limits:['avoid','height','slopeMin','slopeMax']};
const invalidSettings = (op,group) => (finishGroups[group] || []).filter((key) => op.params?.[key]?.valid === false);
const catalog = (s, op) => s.operationKinds?.find((entry) => entry.id === op.kind || entry.nativeKind === op.kind);
const canEdit = (s, op, key) => {
  const entry = catalog(s,op);
  if (entry) return entry.available !== false && entry.editableParams?.includes(key);
  if ([...restKinds,'rest_rough','rest-rough'].includes(op.kind)) return key !== 'boundary';
  return !['slopeMin','slopeMax','containment','boundary','height','avoid'].includes(key) ||
    ['parallel','waterline','scallop','parallel_finish','waterline_finish','scallop_finish'].includes(op.kind);
};
const limitKeys = (s, op, key) => (key === 'depth' ? ['floorZ','breakthrough'] : ['slopeMin','slopeMax','floorZ'])
  .filter((k) => canEdit(s,op,k) || op.params?.[k]?.value != null);
const savedUnsupported = (s,op,k) => op.params?.[k]?.source === 'override' && !canEdit(s,op,k);

function valueOf(op, key, draft) {
  return draft[key] === reset || draft[key] === '' ? calculatedValue(op.params?.[key],limitFields[key][2]) : draft[key];
}
const number = (value) => value == null || value === '' ? NaN : Number(value);
export function geometryDraft(s, op, key, bounds) {
  // Keep unreadable saved values opaque until the operator explicitly clears them.
  if (invalidSettings(op,key).length) {
    // Offer one action that repairs all invalid groups together.
    return {invalid:[...invalidSettings(op,'boundary'),...invalidSettings(op,'limits')],mode:'keep'};
  }
  if (key === 'boundary') return boundaryDraft(op,bounds);
  if (key === 'axis') return axisDraft(s,op);
  const draft = Object.fromEntries(limitKeys(s,op,key).map((k) => [k,op.params?.[k]?.source === 'override' ? op.params[k].value : '']));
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
  if (draft.invalid) return draft.mode === 'clear' ? 'Remove saved settings' : `Invalid saved ${draft.invalid.join(', ')}`;
  if (key === 'boundary') return boundarySummary(draft,canEdit(s,op,'boundary') || canEdit(s,op,'containment'));
  if (key === 'axis') return axisSummary(s,op,draft);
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
  const savedBoundary = op.params?.boundary?.source === 'override' || op.params?.containment?.source === 'override';
  if (savedBoundary || (surface || kind === 'flatFinish') && (canEdit(s,op,'boundary') || canEdit(s,op,'containment'))) {
    add('boundary','Boundary',savedBoundary,true);
  }
  if (surface || kind === 'contour') {
    const key = surface ? 'limits' : 'depth';
    const keys = [...limitKeys(s,op,key),...(surface ? ['height','avoid'].filter((k) => canEdit(s,op,k)) : [])];
    const changed = keys.some((k) => op.params?.[k]?.source === 'override');
    const invalid = invalidSettings(op,key).length > 0;
    if (keys.length || invalid) add(key,surface ? 'Limits' : 'Depth',changed || invalid,invalid || changed || keys.some((k) => canEdit(s,op,k)));
  }
  if (!surface && invalidSettings(op,'limits').length) add('limits','Limits',true,true);
  const index = editableAxes(s,op).length > 0;
  if (surface || kind === 'contour' || index || op.orientation) add('axis','Tool axis',Boolean(op.orientation),index || Boolean(op.orientation));
  return rows;
}

function numericField(id, key, label, value, unit, options = {}) {
  return field(id,label,value,{type:'number',unit,bind:`panel-field:${key}`,...options});
}

export function geometryControls(s, op, key, draft) {
  if (draft.invalid) return section('Saved settings',draft.invalid.map((k) => hint(`${k} · ${op.params[k].message}`)).join('') +
    field('saved-setting','Saved selection',draft.mode,{bind:'panel-field:mode',
      options:[['keep','Keep saved settings'],['clear','Remove saved settings']]}));
  if (key === 'boundary') return boundaryControls(s,draft,canEdit(s,op,'boundary'),canEdit(s,op,'containment'));
  if (key === 'axis') return axisControls(s,op,draft);
  const limitInput = (k) => {
    const [label,unit] = limitFields[k];
    const p = op.params?.[k];
    const invalid = p?.valid === false && draft[k] !== reset && String(p.value) === String(draft[k]);
    const unsupported = savedUnsupported(s,op,k);
    if (unsupported && draft[k] === reset) return hint(`Removing saved ${label.toLowerCase()}.`);
    const attrs = {disabled:!canEdit(s,op,k),invalid,placeholder:calculatedValue(p,limitFields[k][2]) ?? 'Unset'};
    if (unit === '°') Object.assign(attrs,{min:0,max:90});
    if (k === 'breakthrough') attrs.min = 0;
    const control = numericField(`param-${k}`,k,unsupported ? `${label} (unsupported)` : label,draft[k] === reset ? '' : draft[k],unit,attrs);
    const clear = p?.source === 'override' && draft[k] !== reset ?
      link('Reset','panel-set',{value:`${k}:${reset}`,name:`Reset ${label} to calculated`}) : '';
    return control + clear + (invalid && p.message ? note(p.message,'bad') : '');
  };
  if (key === 'depth') return section('Depth in operation coordinates',limitKeys(s,op,key).map(limitInput).join(''));
  const slope = ['slopeMin','slopeMax'].filter((k) => k in draft).map(limitInput).join('');
  const height = ('top' in draft ? numericField('height-top','top','Top',draft.top,'mm',{extra:'placeholder="No limit"'}) +
    numericField('height-bottom','bottom','Bottom',draft.bottom,'mm',{extra:'placeholder="No limit"'}) : '') +
    ('floorZ' in draft ? limitInput('floorZ') : '');
  return (draft.avoid ? avoidControls(s,op,draft) : '') +
    (slope ? section('Slope from horizontal',slope + hint('Shading is a preview from the mesh. Blue marks faces within the slope range, red marks avoid zones. The planner checks each cutting contact.')) : '') +
    (height ? section('Height in operation Z',height) : '');
}

export function geometryPatch(s, op, key, draft) {
  if (draft.invalid) return draft.mode === 'clear' ? {reset:draft.invalid} : null;
  const previous = geometryDraft(s,op,key);
  if (key === 'boundary') return boundaryPatch(op,draft,canEdit(s,op,'boundary'),canEdit(s,op,'containment'));
  const params = {}, resets = [];
  for (const k of limitKeys(s,op,key)) {
    if (String(draft[k]) === String(previous[k])) continue;
    if (draft[k] === reset || draft[k] === '') {
      if (op.params?.[k]?.source === 'override') resets.push(k);
      continue;
    }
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
