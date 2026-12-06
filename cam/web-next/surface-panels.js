import { axisPickMode } from './axis-panel.js';
import { button, featureLabel, field, fmt, h, hint, link, section } from './ui.js';

const sources = [['whole','Whole part'],['edgeLoop','Edge loop'],['silhouette','Silhouette'],['rectangle','Rectangle']];
const modes = [['inside','Cutter inside'],['center','Centre inside'],['on','Follow line'],['outside','Cutter outside']];
const modeHints = {
  inside:'The cutter footprint stays inside the offset loop.',
  center:'The centre stays inside. The cutter can overhang the offset loop.',
  on:'The centre follows the offset line. Contact can fall on either side.',
  outside:'The cutter footprint stays outside the offset loop.',
};
const boundsFields = [['minX','Minimum X'],['maxX','Maximum X'],['minY','Minimum Y'],['maxY','Maximum Y']];
const number = (value) => value == null || String(value).trim() === '' ? NaN : Number(value);

function rectangle(draft) {
  const result = Object.fromEntries(boundsFields.map(([k]) => [k,number(draft[k])]));
  return Object.values(result).every(Number.isFinite) && result.minX < result.maxX && result.minY < result.maxY ? result : null;
}

export function boundaryDraft(op, [min = [], max = []] = []) {
  const saved = op.params?.boundary?.value;
  const legacy = op.params?.containment?.value;
  const source = saved?.source;
  const bounds = op.orientation ? {} : {minX:min[0],maxX:max[0],minY:min[1],maxY:max[1]};
  return {mode:source?.kind ?? (legacy ? 'rectangle' : 'whole'), cutter:saved?.mode ?? 'center', offset:saved?.offset ?? 0,
    edges:(source?.edges || []).map((id) => /^\d+$/.test(id) ? 'edge-' + id : id),
    ...bounds,...(source?.kind === 'rectangle' ? Object.fromEntries(boundsFields.map(([k]) => [k,source[k]])) : legacy)};
}

function boundaryValue(draft) {
  const source = {kind:draft.mode};
  if (draft.mode === 'rectangle') {
    const bounds = rectangle(draft);
    if (!bounds) return null;
    Object.assign(source,bounds);
  } else if (draft.mode === 'edgeLoop') {
    if (!draft.edges.length) return null;
    source.edges = draft.edges;
  } else if (draft.mode !== 'silhouette') return null;
  if (!modes.some(([key]) => key === draft.cutter) || !Number.isFinite(number(draft.offset))) return null;
  return {source,mode:draft.cutter,offset:number(draft.offset)};
}

export function boundaryPatch(op, draft, editable, legacyEditable) {
  const saved = ['boundary','containment'].filter((key) => op.params?.[key]?.value != null);
  if (draft.mode === 'whole') return saved.length ? {reset:saved} : null;
  const before = boundaryValue(boundaryDraft(op));
  const next = boundaryValue(draft);
  if (!next || JSON.stringify(next) === JSON.stringify(before)) return null;
  if (editable) return {params:{boundary:next}};
  const bounds = rectangle(draft);
  return legacyEditable && draft.mode === 'rectangle' && next.mode === 'center' && next.offset === 0 && bounds ? {params:{containment:bounds}} : null;
}

export function boundarySummary(draft, supported) {
  if (draft.mode === 'whole') return supported ? 'Whole part' : 'No boundary';
  if (!supported) return draft.mode === 'rectangle' ? 'Saved rectangle (unsupported)' : 'Saved boundary (unsupported)';
  let shape = sources.find(([key]) => key === draft.mode)?.[1] ?? draft.mode;
  if (draft.mode === 'edgeLoop') shape += draft.edges.length === 1 ? ` · ${draft.edges[0]}` : ` · ${draft.edges.length} edges`;
  if (draft.mode === 'rectangle') {
    const rect = rectangle(draft);
    if (!rect) return 'Enter ordered X and Y bounds';
    shape += ` X ${fmt(rect.minX)}–${fmt(rect.maxX,' mm')}, Y ${fmt(rect.minY)}–${fmt(rect.maxY,' mm')}`;
  }
  const cutter = modes.find(([key]) => key === draft.cutter)?.[1];
  const offset = number(draft.offset);
  return [shape,cutter,offset === 0 ? '' : Number.isFinite(offset) ? `${offset > 0 ? '+' : ''}${fmt(offset,' mm')}` : 'Enter an offset'].filter(Boolean).join(' · ');
}

function pickList(s, kind, selected, action) {
  const features = s.features || [];
  const visible = features.filter((item) => item.kind === kind);
  const byId = new Map(visible.map((item) => [item.id,item]));
  const pickedIds = new Set(selected);
  const row = (id,picked) => {
    const item = byId.get(id);
    const label = item ? `${featureLabel(item)} · ${id}` : id;
    return `<li><span>${h(label)}</span>${button(picked ? 'Remove' : 'Add',action,{value:id,name:`${picked ? 'Remove' : 'Add'} ${id}`})}</li>`;
  };
  return (selected.length ? `<ul class="picked-targets">${selected.map((id) => row(id,true)).join('')}</ul>` : '') +
    `<details id="${action}-choices"><summary>Choose ${kind === 'edge' ? 'edges' : 'faces'} from a list</summary>
    <ul class="picked-targets target-list">${visible.filter(({id}) => !pickedIds.has(id)).map(({id}) => row(id,false)).join('')}</ul></details>`;
}

export function boundaryControls(s, draft, editable, legacyEditable) {
  if (!editable && !legacyEditable) {
    const label = draft.mode === 'rectangle' ? 'rectangle' : 'boundary';
    return section('Saved boundary',field('boundary-mode','Boundary',draft.mode,{bind:'panel-field:mode',
      options:[[draft.mode === 'whole' ? 'rectangle' : draft.mode,`Keep saved ${label}`],['whole',`Remove saved ${label}`]]}) +
      hint('This operation does not support the saved boundary.'));
  }
  const source = field('boundary-mode','Boundary',draft.mode,{bind:'panel-field:mode',options:editable ? sources : [sources[0],sources[3]]});
  const shape = draft.mode === 'rectangle' ? boundsFields.map(([k,label]) => field(k,label,draft[k],{type:'number',bind:`panel-field:${k}`,unit:'mm',extra:'required'})).join('') + hint('Bounds use operation XY.') :
    draft.mode === 'edgeLoop' ? hint('Pick the edges of one closed loop.') + pickList(s,'edge',draft.edges,'boundary-edge') :
    draft.mode === 'silhouette' ? hint('Projects the selected target faces, or the whole part when no faces are selected.') : '';
  const cutter = draft.mode !== 'whole' && editable ?
    field('boundary-cutter','Cutter at the boundary',draft.cutter,{options:modes,bind:'panel-field:cutter'}) + hint(modeHints[draft.cutter]) +
    field('boundary-offset','Offset (+ outward)',draft.offset,{type:'number',unit:'mm',bind:'panel-field:offset',extra:'required'}) : '';
  return section('Cutting area',source + shape + cutter + hint('Limits cutting passes. Entries and links may start outside it.'));
}

export function geometryPickMode(panel) {
  const draft = panel?.draft;
  if (panel?.key === 'axis') return axisPickMode(draft);
  if (panel?.key === 'boundary' && draft.mode === 'edgeLoop') return 'Edges';
  return panel?.key === 'limits' && Array.isArray(draft.avoid?.[draft.zone]?.faces) ? 'Faces' : null;
}

export function updateZone(draft, action, value) {
  const zones = draft.avoid;
  if (!zones) return;
  if (action === 'add-zone') {
    let n = zones.length + 1;
    while (zones.some((z) => z.name === `Zone ${n}`)) n++;
    draft.zone = zones.length;
    zones.push({name:`Zone ${n}`,faces:[],clearance:0});
  } else if (action === 'zone-face') {
    const zone = zones[draft.zone];
    if (Array.isArray(zone?.faces)) zone.faces = zone.faces.includes(value) ? zone.faces.filter((id) => id !== value) : [...zone.faces,value];
  } else {
    const i = Number(value);
    if (!Number.isInteger(i) || !zones[i]) return;
    if (action === 'select-zone') draft.zone = i;
    if (action === 'remove-zone') {
      zones.splice(i,1);
      if (i === draft.zone) draft.zone = -1;
      else if (i < draft.zone) draft.zone--;
    }
  }
}

export function avoidDraft(op) {
  return (op.params?.avoid?.value || []).map((zone) => {
    if (!zone.geometry?.faces) return structuredClone(zone);
    return {name:zone.name,clearance:zone.clearance ?? 0,faces:zone.geometry.faces.map((id) => `face-${id}`)};
  });
}

function applicableFixtures(s, op) {
  const setup = s.job.setups?.find((entry) => entry.ops.some(({id}) => op.id === id));
  const items = setup?.fixtures?.items ?? s.job.fixtures?.items ?? [];
  const fixtures = items.filter(({appliesTo}) => !Array.isArray(appliesTo) || appliesTo.includes(op.id))
    .map((item) => item.name || item.id);
  const workholding = setup?.workholding?.value ?? s.job.settings?.workholdingStatus?.value ?? s.job.settings?.workholding;
  const grip = setup?.fixtures?.vise?.gripDepth ?? s.job.fixtures?.vise?.gripDepth;
  if (workholding === 'vise' && grip !== 0) fixtures.unshift('Vise');
  return fixtures;
}

function zoneShape(zone) {
  if (Array.isArray(zone.faces)) return `${zone.faces.length} face${zone.faces.length === 1 ? '' : 's'}`;
  return zone.geometry?.volume ? 'Volume' : 'Boundary loop';
}

export function avoidControls(s, op, draft) {
  const fixtures = applicableFixtures(s,op);
  const rows = fixtures.map((name) => `<li><span>${h(name)}</span><small>Job fixture</small></li>`);
  for (const [i,zone] of draft.avoid.entries()) {
    rows.push(`<li><span>${h(zone.name)} · ${h(zoneShape(zone))} · ${h(fmt(number(zone.clearance ?? 0),' mm'))}</span>
      ${button('Edit','select-zone',{value:i,name:`Edit ${zone.name}`,pressed:draft.zone === i})}
      ${button('Remove','remove-zone',{value:i,name:`Remove ${zone.name}`})}</li>`);
  }
  const zone = draft.avoid[draft.zone];
  const edit = zone ? field('zone-name','Zone name',zone.name,{bind:`zone-field:${draft.zone}:name`}) +
    field('zone-clearance','Clearance',zone.clearance ?? 0,{bind:`zone-field:${draft.zone}:clearance`,type:'number',unit:'mm',min:0}) +
    (Array.isArray(zone.faces) ? hint('Pick faces for this zone.') + pickList(s,'face',zone.faces,'zone-face') : '') : '';
  return section('Avoid zones',(rows.length ? `<ul class="picked-targets">${rows.join('')}</ul>` : hint('No avoid zones.')) +
    edit + `<p class="actions">${button('Add face zone','add-zone')}${link('Edit job fixtures…','settings',{value:'fixtures'})}</p>`);
}

// Preserve native meshes and contours, including their precision, when editing another limit.
export function avoidValue(zones) {
  const result = [];
  for (const zone of zones) {
    const clearance = number(zone.clearance ?? 0);
    if (!zone.name?.trim() || !Number.isFinite(clearance) || clearance < 0 || (zone.faces && !zone.faces.length)) return null;
    if (zone.faces) result.push({name:zone.name,faces:zone.faces,clearance});
    else result.push({...zone,clearance});
  }
  return result;
}

export function heightValue(draft) {
  const result = {};
  for (const key of ['bottom','top']) {
    if (draft[key] === '' || draft[key] == null) continue;
    const z = number(draft[key]);
    if (!Number.isFinite(z)) return null;
    result[key] = z;
  }
  return result.bottom > result.top ? null : result;
}
