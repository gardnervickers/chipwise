import { button, check, choices, featureLabel, featureTargets, field, filters, h, hint, section, segmented, targetFilters } from './ui.js';
import { kindHooks } from './strategies/index.js';

export const isTargetPanel = (key) => ['faces','walls','targets'].includes(key);
const categories = ['faces','edges','features'];

export function targetSummary(key, selection) {
  const counts = categories.flatMap((category) => {
    const n = selection[category]?.length;
    return n ? [`${n} ${n === 1 ? category.slice(0,-1) : category}`] : [];
  });
  return counts.join(' · ') || (key === 'faces' ? 'Whole part (auto)' : 'Automatic');
}

export function targetRow(s, op, kind) {
  const surface = ['parallel','waterline','scallop'].includes(kind);
  const key = surface ? 'faces' : kind === 'contour' ? 'walls' : 'targets';
  const label = surface || kind === 'finish3d' ? 'Faces' : kind === 'contour' ? 'Walls' : 'Geometry';
  const targets = op.targets || {};
  let value;
  if (surface) {
    value = Array.isArray(op.planFaces) ? targetSummary(key,{faces:op.planFaces})
      : s.planning ? 'Updating…' : op.targetsAuthored ? 'Picks unresolved' : 'Automatic · unresolved';
  } else {
    const names = targetFilters(targets.filter).map((filter) => filters.find(([id]) => id === filter)?.[1] || filter);
    if (categories.some((category) => targets[category]?.length)) names.push(targetSummary(key,targets));
    value = names.join(' · ') || 'Automatic';
  }
  return {key,label,value,changed:Boolean(op.targetsAuthored || (surface && op.planFaces?.length)),editable:true};
}

export function targetDraft(s, op, key) {
  if (key === 'faces') {
    if (!op.planFaces?.length && !op.targetsAuthored) return {};
    // A surface filter resolves to contact faces, including filters originally defined on edges.
    if (op.planFaces?.length && op.targets?.filter) return {faces:[...op.planFaces]};
  }
  const draft = structuredClone(op.targets || {});
  // Job files and PATCH accept native IDs as well as the workbench picker IDs.
  for (const [key,prefix] of [['faces','face-'],['edges','edge-']]) {
    if (draft[key]) draft[key] = [...new Set(draft[key].map((id) =>
      /^\d+$/.test(id) ? prefix + id : String(id)))];
  }
  const selected = targetFilters(draft.filter);
  delete draft.filter;
  for (const category of new Set(selected.map((filter) => filter === 'allTopFaces' ? 'faces' : 'edges'))) {
    const resolved = op.resolvedTargets ? op.resolvedTargets[category] || [] : (s.features || [])
      .filter((item) => featureTargets(item) === category && selected.some((filter) => matchesFilter(item,filter)))
      .map(({id}) => id);
    draft[category] = [...new Set([...(draft[category] || []),...resolved])];
  }
  return draft;
}

export function targetPatch({initial,draft,changed:authored,clearRequested}) {
  if (!categories.some((key) => draft[key]?.length)) {
    // An unresolved filter can have zero visible picks. Only an explicit
    // reset removes it; opening its panel and cancelling preserves the filter.
    return authored && (clearRequested || categories.some((key) => initial[key]?.length)) ? {targets:null} : null;
  }
  const changed = categories.some((key) => {
    const before = new Set(initial[key]), after = new Set(draft[key]);
    return before.size !== after.size || [...after].some((id) => !before.has(id));
  });
  if (!changed) return null;
  const targets = Object.fromEntries(categories.filter((key) => draft[key]?.length).map((key) => [key,[...new Set(draft[key])]]));
  return {targets};
}

export function targetControls(s, op, panel) {
  const {key,draft,mode,filter,query} = panel;
  const ids = categories.flatMap((category) => draft[category] || []);
  const picked = ids.map((id) => {
    const item = s.features.find((feature) => feature.id === id);
    return `<li data-preview-target="${h(id)}"><span>${h(item ? featureLabel(item) : id)}</span>
      ${button('Remove','remove-pick',{value:id,name:`Remove ${id}`})}</li>`;
  }).join('');
  const explanation = key === 'faces' ? hint('With no picks, the planner considers the whole part. Picks restrict cutting contact to their resolved faces.') : '';
  const unresolvedFilter = !panel.clearRequested && op.targetsAuthored && op.targets?.filter &&
    !categories.some((category) => panel.initial?.[category]?.length);
  const noPicks = unresolvedFilter ? hint('The saved filter has no resolved picks. Use Clear checked under From a list to restore automatic targeting.') : hint('No picks.');
  return `<section class="sect">${segmented('Pick geometry',choices('Faces','Edges','Features'),mode,'selection-mode')}${explanation}</section>` +
    section('Picked',(picked ? `<ul class="picked-targets">${picked}</ul>` : noPicks) +
      (key === 'faces' && mode === 'Faces' ?
        check('panel-tangent','Pick tangent faces together',panel.tangent,'panel-tangent') +
        (panel.tangent ? field('panel-angle','Maximum tangent angle',panel.angle,{type:'number',unit:'°',min:0,max:180,bind:'panel-angle'}) : '') : '')) +
    `<section class="sect"><details id="panel-checklist-${h(op.id)}"><summary>From a list</summary>
      ${featuresPanel(s,draft,filter || '',query || '',op.kind)}</details></section>`;
}

export function matchesFilter(feature, filter) {
  const tags = feature.tags || [];
  return (filter === 'allTopFaces' && feature.kind === 'face' && tags.includes('top')) ||
    (filter === 'outerContourWalls' && feature.kind === 'face' && tags.includes('outer-wall')) ||
    (filter === 'allHoleEdges' && feature.kind === 'edge' && tags.includes('hole-edge')) ||
    (filter === 'allOuterTopEdges' && feature.kind === 'edge' && tags.includes('outer'));
}

export function featuresPanel(s, draft, filter, query, kind) {
  const contourRim = kindHooks(kind).contourRimEdges && filter === 'allOuterTopEdges' &&
    s.features.some((feature) => feature.tags?.includes('contour-edge'));
  const list = s.features.filter((feature) => {
    if (contourRim && !feature.tags?.includes('contour-edge')) return false;
    const category = featureTargets(feature);
    return (!filter || (filter === 'holes' ? feature.kind === 'hole' : filter === 'faces' || filter === 'edges' || filter === 'features' ? category === filter : matchesFilter(feature,filter))) &&
      `${feature.id} ${featureLabel(feature)} ${feature.tags?.join(' ') || ''}`.toLowerCase().includes(query.toLowerCase());
  });
  const outerWalls = s.features.some((feature) => matchesFilter(feature,'outerContourWalls'))
    ? [['outerContourWalls','Outer contour walls']] : [];
  const count = Object.values(draft).flat().length;
  return field('target-filter','Show geometry',filter,{options:choices(['','All geometry'],['faces','Faces'],['edges','Edges'],['features','Features'],...filters,...outerWalls,['holes','All holes']),bind:'target-filter'}) +
    field('target-search','Find by ID, size, or hole diameter',query,{bind:'target-search'}) +
    `<p class="actions">${button('Select all shown','all-targets')}${button('Clear checked','clear-targets')} <span>${count} selected</span></p>
    <div class="target-list">${list.map((feature) => check(`geometry-${feature.id}`,
      `${featureLabel(feature)} · ${feature.id}`,draft[featureTargets(feature)]?.includes(feature.id),
      `target-row:${feature.id}`)).join('') || hint('No matching geometry.')}</div>`;
}
