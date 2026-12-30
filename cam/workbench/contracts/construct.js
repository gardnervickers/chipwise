// Building a toolpath from what the operator chose. A new toolpath, or one
// made from another by a change of kind, is planned only once its inputs are
// explicit: a tool picked, and geometry picked or its kind's scope chosen
// where it offers one. Until then it is a draft, switched off.
// What carries from the toolpath it was made from is chosen item by item;
// nothing is dropped or retried without saying so.
//
// Every rule reads the kind's schema from the manifest (the host's answer);
// no kind id is named here.
import { cutsFeature, declares, kindChoice, withTarget, withoutTarget } from './features.js';
import { widgetOf } from './fields.js';
import { faceSetsOf } from './picks.js';
import { pickerName } from './adder.js';
import { chainRole, geometryRole, guideRoles, primaryRole } from './geometry.js';

// A preset is its base kind with settings on top: what its own entry does
// not say about targets or axes, the base's schema does. Its fields are the
// base kind's, as the toolpath it makes is of that kind.
const baseOf = (manifest, id) => manifest.kind(id)?.create?.kind ?? id;
const schemaPart = (manifest, id, key) => manifest.kind(id)?.schema?.[key] ?? manifest.kind(baseOf(manifest, id))?.schema?.[key];

// Picks a person made, as the host counts them (has_explicit_targets).
export function explicitTargets(targets) {
  const t = targets ?? {};
  return Boolean(t.faceContours) || typeof t.chainSource === 'string' || ['faces', 'edges', 'features', 'chains', 'traceGuide', 'slotGuides', 'face_references', 'edge_references'].some((key) => Array.isArray(t[key]) && t[key].length > 0)
    || t.axial?.mode === 'all'
    || t.axial?.mode === 'diameterRange' && Number.isFinite(t.axial.range?.min) && Number.isFinite(t.axial.range?.max)
    || t.axial?.mode === 'points' && Boolean(t.axial.points?.length);
}

// The primary selection and its local uses are independent of stock
// outline and hole-containment limits.
function withoutSelection(targets) {
  const {faces, faceSetSizes, edges, features, face_references, edge_references, chains,
    faceContours, traceGuide, slotGuides, chainSource, chainUses, openClosure, swarf, axial, filter, whole, empty, ...rest} = targets ?? {};
  if (axial?.containment?.length) rest.axial = {mode:'faces', containment:axial.containment};
  return rest;
}

export function scopeOf(manifest, id) {
  const g = schemaPart(manifest, id, 'targets')?.geometry;
  const s = g?.absence === 'scope' ? g.scope : undefined;
  const separate = s && g.roles?.some((role) => role.id === 'rotaryBoundary');
  return {picks:Boolean(g?.roles?.length), whole:Boolean(s), label:s?.label ?? '', ...(s ? {id:s.id} : {}), ...(s?.filter ? {filter:s.filter} : {}),
    ...(separate ? {independentBoundary:true} : {})};
}

// A rotary boundary limits a surface selection. It cannot select the
// surface on its own, and changing the surface must keep the limit.
function primaryPicks(scope, targets) {
  if (!scope.independentBoundary) return explicitTargets(targets);
  const {chains, chainSource, ...primary} = targets ?? {};
  return explicitTargets(primary);
}

const toolField = (manifest, id) => manifest.fields(baseOf(manifest, id)).find((f) => widgetOf(f) === 'tool' && f.editable !== false);
export const takesTool = (manifest, id) => Boolean(toolField(manifest, id));

export const selectionReset = (targets) => ({...withoutSelection(targets), empty:true});

export function scopeTargets(manifest, kind, targets) {
  const scope = scopeOf(manifest, kind);
  if (!scope.whole) return null;
  const next = withoutSelection(targets);
  if (scope.independentBoundary) {
    for (const k of ['chains', 'chainSource', 'chainUses']) if (targets?.[k] != null) next[k] = targets[k];
  }
  return {...next, ...(scope.filter ? {filter:scope.filter} : {whole:true})};
}

export function selectedScope(scope, targets) {
  if (!scope.whole || targets?.empty || primaryPicks(scope, targets)) return false;
  return scope.filter ? targets?.filter === scope.filter : targets?.whole === true;
}

// While the planner is resolving a scope, keep its authored label.
export function scopeSummary(manifest, op, targets = op.targets) {
  const scope = scopeOf(manifest, op.kind);
  return selectedScope(scope, targets) ? op.resolvedTargets?.scopeSummary || scope.label : '';
}

export function pickedTargets(manifest, op, targets) {
  const scope = scopeOf(manifest, op.kind);
  const filter = scope.filter;
  if (explicitTargets(targets)) {
    const picked = {...targets};
    if (filter && picked.filter === filter) delete picked.filter;
    delete picked.empty;
    if (!selectedScope(scope, picked)) delete picked.whole;
    return picked;
  }
  // A successful removal of the final authored pick keeps the selection
  // empty while limits and any authored rule remain in place.
  if (targets && explicitTargets(op.targets) && !targets.whole && !targets.filter) {
    return {...targets, empty:true};
  }
  return targets;
}

export function draftNeeds(manifest, op) {
  const schema = schemaPart(manifest, op.kind, 'targets');
  const scope = scopeOf(manifest, op.kind);
  const targets = op.targets;
  const chains = targets?.chains ?? [];
  const guides = guideRoles(schema);
  const rotaryBoundary = geometryRole(schema, 'rotaryBoundary');
  const alternatives = schema?.geometry?.alternatives;
  const useCount = new Map();
  if (targets?.faces?.length) useCount.set('primary', targets.faces.length);
  for (const [index, guide] of guides.entries()) {
    if (chains[index]) useCount.set(guide.id, 1);
  }
  const alternativeMissing = alternatives?.length && !alternatives.some((roles) =>
    useCount.size === roles.length && roles.every((id) => (useCount.get(id) ?? 0) >= geometryRole(schema, id).min));
  const guideOverflow = guides.length > 0 && chains.length > guides.reduce((count, guide) => count + (guide.max ?? 1), 0);
  const boundaryMissing = rotaryBoundary?.requires?.includes('primary') && (chains.length > 0 || targets?.chainSource)
    && !targets?.faces?.length && !selectedScope(scope, targets);
  return {
    tool:takesTool(manifest, op.kind) && !(op.toolSource === 'override' && op.toolId),
    geometry:Boolean(alternativeMissing || guideOverflow || boundaryMissing || scope.picks && !explicitTargets(targets) && !selectedScope(scope, targets)),
  };
}
export const incomplete = (needs) => Boolean(needs.tool || needs.geometry);

// The picks in targets, counted the way they were made: "2 features ·
// 1 face set · 1 chain". Chains linked from another toolpath read as such.
export function geometryWords(targets, {compact = false, linkedChains = 0} = {}) {
  const t = targets ?? {};
  const n = (k) => (Array.isArray(t[k]) ? t[k].length : 0);
  const sets = n('faces') ? faceSetsOf(t).length : 0;
  // Closing a guide repeats its first point in storage. Count the
  // numbered points in the editor, including a lone unfinished pick.
  const guide = t.traceGuide;
  const size = n('traceGuide');
  const closed = size > 2 && guide[0][0] === guide[size-1][0] && guide[0][1] === guide[size-1][1];
  const linked = typeof t.chainSource === 'string';
  return [
    [n('features'), 'features'], [sets, compact ? 'sets' : 'face sets'], [n('edges'), 'edges'],
    [n('slotGuides'), 'XY guides'], [n('chains'), 'chains'], [size - Number(closed), compact ? 'pts' : 'guide points'],
    [linked ? linkedChains : 0, compact ? 'chains' : 'linked chains'],
  ].filter(([k]) => k > 0).map(([k, w]) => `${k} ${k === 1 ? w.slice(0, -1) : w}`)
    .concat(t.faceContours ? ['Face Contours'] : [], linked && !linkedChains ? ['Linked chains'] : []).join(' · ');
}

// Whether a draft is planned follows its inputs, in the same edit that
// changes them: the edit that gives it its last input switches it on, and
// one that takes an input away switches it off, so one undo takes back
// both and unfinished inputs never cut. A switch-on is refused while
// inputs are missing; a switch-off of a complete one is the operator's.
// Returns the edit to send, or {refused} with what is missing.
export function draftEdit(manifest, op, body) {
  const next = {...op};
  // A shop selection and its new job copy are one write.
  const {toolId = body.shopTool, targets, reset} = body;
  if (toolId !== undefined) Object.assign(next, {toolId, toolSource:toolId ? 'override' : 'unset'});
  const toolKey = toolField(manifest, op.kind)?.key;
  if (toolKey && reset?.includes(toolKey)) Object.assign(next, {toolId:null, toolSource:'unset'});
  if (targets !== undefined) next.targets = targets;
  const was = !incomplete(draftNeeds(manifest, op));
  const now = draftNeeds(manifest, next);
  if (body.enabled === true && incomplete(now)) return {refused:needsLine(now)};
  if (body.enabled !== undefined) return {body};
  if (!incomplete(now) && op.enabled === false && !was) return {body:{...body, enabled:true}};
  if (incomplete(now) && op.enabled !== false) return {body:{...body, enabled:false}};
  return {body};
}

// "Needs a tool and geometry".
export function needsLine(needs) {
  const words = [needs.tool && 'a tool', needs.geometry && 'geometry'].filter(Boolean);
  return words.length ? `Needs ${words.join(' and ')}` : '';
}

// ---------- a new toolpath ----------

// A name no toolpath of the job has yet: the label, then "label 2", ...
function freshName(job, label) {
  const taken = new Set((job?.setups ?? []).flatMap((x) => x.ops.map((op) => op.name)));
  if (!taken.has(label)) return label;
  for (let n = 2; ; n++) if (!taken.has(`${label} ${n}`)) return `${label} ${n}`;
}

// Starting choices are editable. Keep any setting the operator chose to
// carry, then apply the settings that define a named preset.
function pickerSettings(manifest, choice, carried = {}) {
  const spec = manifest.kind(choice);
  return structuredClone({...spec?.picker?.initialParams, ...carried, ...spec?.create?.params});
}

// The picker and the command resolve the same operation ID against the
// current setup. Reordering follows the operation. A missing anchor or
// one in another setup means append.
export function insertionPoint(setup, after) {
  const prior = after && setup?.ops.find((op) => op.id === after);
  return prior ? {after:prior.id, label:`After ${prior.name}`} : {after:null, label:'At end'};
}

// Only explicit selections supply targets or insertion points.
export function newToolpath(manifest, job, setupId, choice, features = [], after = null) {
  const preset = manifest.kind(choice)?.create;
  const body = {kind:preset?.kind ?? choice, setup:setupId};
  const params = pickerSettings(manifest, choice);
  if (Object.keys(params).length) body.params = params;
  if (preset) body.name = freshName(job, pickerName(manifest.kind(choice)));
  const point = insertionPoint(job.setups.find((x) => x.id === setupId), after);
  if (point.after) body.after = point.after;
  if (features.length) body.targets = features.reduce((t, f) => withTarget(manifest, t, f), {});
  const needs = draftNeeds(manifest, {kind:body.kind, targets:body.targets});
  if (incomplete(needs)) body.enabled = false;
  return {body, needs};
}

// ---------- making one toolpath from another ----------

const count = (name, n) => (n > 1 ? `${name} ×${n}` : name);

// Each kind of pick in targets, how many, and whether a kind's targets have
// any place for it: picks only with a selection, stock contours only where
// the kind takes them. Chains are fitted to the kind before this; a host
// filter (one id or a list, as the host reads it) is never reused here.
const filters = (t) => (typeof t.filter === 'string' ? 1 : Array.isArray(t.filter) ? t.filter.length : 0);
const places = (t) => [
  ['features', 'Feature', t.features?.length, (k) => k.geometry && k.featureKinds?.length],
  ['faces', 'Face set', faceSetsOf(t).length, (k) => primaryRole(k)?.inputs.includes('faces')],
  ['edges', 'Edge', t.edges?.length, (k) => k.geometry && k.edges?.length],
  ['face_references', 'Face reference', t.face_references?.length, (k) => primaryRole(k)?.inputs.includes('faces')],
  ['edge_references', 'Edge reference', t.edge_references?.length, (k) => k.geometry && k.edges?.length],
  ['chains', 'Chain', t.chains?.length, () => true],
  ['faceContours', 'Face Contours', t.faceContours ? 1 : 0, (k) => primaryRole(k)?.inputs.includes('faceContours')],
  ['axial', 'Hole selection settings', t.axial ? 1 : 0, () => false],
  ['chainSource', 'Linked chains', typeof t.chainSource === 'string' ? 1 : 0, (k) => primaryRole(k)?.inputs.includes('chain')],
  ['stockChains', 'Stock contour', t.stockChains?.length, (k) => geometryRole(k, 'stockOutline')],
  ['filter', 'Geometry filter', filters(t), () => false],
];
// All of it, named, for geometry that does not carry.
const named = (t) => places(t).filter(([, , n]) => n).map(([, name, n]) => count(name, n));

// What could carry from `op` to a toolpath of kind `choice`, each item on its
// own: the tool picked for it, its geometry (or its scope, where `scoped`:
// chosen rather than not yet picked), its tool direction, and the settings
// it set that mean the same thing in the new kind. Items the new kind's
// schema leaves out are named, never dropped quietly. Whether a carried item
// works is the host's answer on the change.
export function changeOffer(manifest, op, choice, features = [], scoped = op.targetsAuthored === false || op.targets == null) {
  const kind = baseOf(manifest, choice);
  const spec = manifest.kind(kind);
  // Settings: those it set by hand that the new kind has under the same
  // label. What made the old one a preset stays with that preset.
  const own = new Set(Object.keys(manifest.kind(kindChoice(manifest, op))?.create?.params ?? {}));
  const was = new Map(manifest.fields(op.kind).map((f) => [f.key, f]));
  const takes = new Set(manifest.fields(kind).filter((f) => f.editable && (!was.has(f.key) || was.get(f.key).label === f.label)).map((f) => f.key));
  const label = (key) => was.get(key)?.label ?? key;
  const params = {}, kept = [], reset = [];
  for (const [key, raw] of Object.entries(op.params ?? {})) {
    if (raw?.source !== 'override' || own.has(key)) continue;
    if (takes.has(key)) { params[key] = raw.value; kept.push(label(key)); } else reset.push(label(key));
  }
  // Geometry: what it picked, less what the new kind's schema leaves out.
  const before = op.targets ?? {};
  const from = scopeOf(manifest, op.kind), to = scopeOf(manifest, choice);
  const filtered = from.filter && before.filter === from.filter && !explicitTargets(before);
  let targets = structuredClone(before);
  delete targets.whole;
  delete targets.empty;
  if (filtered) delete targets.filter;
  const left = new Map();
  const drop = (name, n = 1) => left.set(name, (left.get(name) ?? 0) + n);
  for (const feature of features) {
    if (!spec || !cutsFeature(targets, feature) || declares(manifest, spec, feature) !== false) continue;
    targets = withoutTarget(manifest, targets, feature);
    drop(manifest.feature(feature.kind)?.label ?? feature.kind);
  }
  const t = schemaPart(manifest, choice, 'targets') ?? {};
  const axialRole = geometryRole(t, 'axial');
  const axial = geometryRole(schemaPart(manifest, op.kind, 'targets'), 'axial');
  const axialPicks = targets.axial || axial && explicitTargets(targets);
  const keepAxial = Boolean(axialPicks && axialRole && baseOf(manifest, op.kind) === kind
    && axialRole.modes?.includes(targets.axial?.mode ?? 'faces'));
  if (axialPicks && !keepAxial) {
    targets = withoutSelection(targets);
    delete targets.axial;
    drop('Hole selection');
  }
  const chainKinds = chainRole(t)?.chainKinds ?? [];
  const chains = targets.chains ?? [];
  const fit = chains.filter((c) => keepAxial ? axialRole.rimEdges : chainKinds.includes(c.closed ? 'closed' : 'open'));
  for (const c of chains) if (!fit.includes(c)) drop(c.closed ? 'Closed chain' : 'Open chain');
  if (fit.length) targets.chains = fit; else delete targets.chains;
  if (targets.swarf && (primaryRole(t)?.purpose !== 'flank' || fit.length !== guideRoles(t).length)) {
    drop('Guide synchronization');
    delete targets.swarf;
  }
  for (const [key, name, n, takes] of places(targets)) {
    if (keepAxial && ['features', 'faces', 'face_references', 'axial'].includes(key)) continue;
    if (keepAxial && ['edges', 'edge_references'].includes(key) && axialRole.rimEdges) continue;
    if (n && !takes(t)) { drop(name, n); delete targets[key]; }
  }
  if (!targets.chainSource) delete targets.chainUses;
  if (!targets.faces) delete targets.faceSetSizes;
  const dropped = [...left].map(([name, n]) => count(name, n));
  let geometry = null;
  // Only the declared scope filter is a transferable choice.
  if (filters(before) && !filtered) geometry = {targets:null, dropped:named(before)};
  else if (!selectedScope(from, before) && explicitTargets(before)) geometry = explicitTargets(targets) ? {targets, dropped} : {targets:null, dropped:[...dropped, ...named(targets)]};
  // With no picks it ran over its kind's scope, if that was chosen. It
  // carries only to a kind with the same scope, with the target settings
  // that went with it (stock contours, say); another scope is another
  // choice, so nothing carries and the scope is named.
  else if (selectedScope(from, before) || scoped && from.whole && !before.empty) {
    geometry = to.whole && to.id === from.id ? {whole:true, label:to.label, targets:Object.keys(targets).length ? targets : null, dropped}
      : {targets:null, dropped:[from.label, ...named(targets)]};
  }
  // Tool direction carries where the new kind can tilt.
  const tilts = Boolean(schemaPart(manifest, choice, 'app_supported')?.some((c) => c.chart === 'tilted' && c.axis === 'fixed'));
  return {
    kind,
    tool:op.toolSource === 'override' && op.toolId && takesTool(manifest, choice) ? op.toolId : null,
    geometry,
    direction:op.orientation && tilts ? op.orientation : null,
    settings:{params, kept, reset},
  };
}

// The commands for a change, with what the operator ticked carried. `mode`
// 'replace' puts the new toolpath in the old one's place, in one batch (one
// undo); 'after' adds it after the old one, which stays. Carried values are
// copies: the two toolpaths never share them. A result missing a tool or
// geometry is added as a draft, switched off.
export function changeCommands(manifest, setupId, op, choice, offer, {mode = 'replace', carry = {}} = {}) {
  const body = {kind:offer.kind, setup:setupId, after:op.id};
  if (carry.tool && offer.tool) body.toolId = offer.tool;
  if (carry.geometry && offer.geometry?.targets) body.targets = structuredClone(offer.geometry.targets);
  if (carry.direction && offer.direction) body.orientation = structuredClone(offer.direction);
  const params = pickerSettings(manifest, choice, carry.settings ? offer.settings.params : {});
  if (Object.keys(params).length) body.params = params;
  const whole = Boolean(carry.geometry && offer.geometry?.whole);
  if (whole) body.targets = scopeTargets(manifest, offer.kind, body.targets);
  const needs = draftNeeds(manifest, {kind:offer.kind, toolSource:body.toolId ? 'override' : 'unset', toolId:body.toolId, targets:body.targets});
  if (incomplete(needs)) body.enabled = false;
  const commands = [{action:'add', body}];
  if (mode === 'replace') commands.push({action:'delete', target:op.id});
  return {commands, needs, whole};
}
