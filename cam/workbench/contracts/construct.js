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

// A preset is its base kind with settings on top: what its own entry does
// not say about targets or axes, the base's schema does. Its fields are the
// base kind's, as the toolpath it makes is of that kind.
const baseOf = (manifest, id) => manifest.kind(id)?.create?.kind ?? id;
const schemaPart = (manifest, id, key) => manifest.kind(id)?.schema?.[key] ?? manifest.kind(baseOf(manifest, id))?.schema?.[key];

// Picks a person made, as the host counts them (has_explicit_targets).
export function explicitTargets(targets) {
  const t = targets ?? {};
  return Boolean(t.faceContours || t.swarf) || typeof t.chainSource === 'string' || ['faces', 'edges', 'features', 'chains'].some((key) => Array.isArray(t[key]) && t[key].length > 0)
    || t.axial?.mode === 'diameterRange' && Number.isFinite(t.axial.range?.min) && Number.isFinite(t.axial.range?.max)
    || t.axial?.mode === 'points' && Boolean(t.axial.points?.length);
}

// A named feature filter can replace its own individual picks in one edit.
// It must never discard unrelated chains, face sets or a linked source.
export function featureScope(scope, targets) {
  if (!scope.filter || !targets?.features?.length) return null;
  const {features, ...rest} = targets;
  return explicitTargets(rest) ? null : {...rest, filter:scope.filter};
}

// How a kind takes its geometry, as its schema declares it: whether it has a
// selection (`targets.geometry`), and whether that offers an explicit choice
// instead of picks (`geometry.scope`), by the catalog's id and label. What a
// scope covers is the host's answer; nothing here reads into it.
export function scopeOf(manifest, id) {
  const g = schemaPart(manifest, id, 'targets')?.geometry;
  const s = g?.scope;
  return {picks:Boolean(g), whole:Boolean(s), label:s?.label ?? '', ...(s ? {id:s.id} : {}), ...(s?.filter ? {filter:s.filter} : {})};
}

const toolField = (manifest, id) => manifest.fields(baseOf(manifest, id)).find((f) => widgetOf(f) === 'tool' && f.editable !== false);
export const takesTool = (manifest, id) => Boolean(toolField(manifest, id));

// A null override restores an automatic template. When geometry must be
// chosen, keep an explicit empty selection even on suggested operations.
export function selectionReset(manifest, kind) {
  const scope = scopeOf(manifest, kind);
  return scope.whole && !scope.filter
    ? {label:'Reset to automatic', targets:null}
    : {label:'Clear selection', targets:{}};
}

// Scopes with an explicit filter cannot be inferred from an empty list.
// While the planner is resolving the selection, keep the authored label.
export function scopeSummary(manifest, op, targets = op.targets) {
  const scope = scopeOf(manifest, op.kind);
  if (!scope.filter || targets?.filter !== scope.filter || explicitTargets(targets)) return '';
  return op.resolvedTargets?.scopeSummary || scope.label;
}

// A picked item replaces the complete set in the same edit. Drop the
// marker before more clicks can coalesce into a removal of that item.
export function pickedTargets(manifest, op, targets) {
  const filter = scopeOf(manifest, op.kind).filter;
  if (!filter || targets?.filter !== filter || !explicitTargets(targets)) return targets;
  const picked = {...targets};
  delete picked.filter;
  return picked;
}

// What a toolpath still needs before it is planned: a tool, geometry, both
// or neither. `whole` is the operator's
// choice of its kind's scope instead of picks, where it has one.
export function draftNeeds(manifest, op, whole = false) {
  const scope = scopeOf(manifest, op.kind);
  const roles = schemaPart(manifest, op.kind, 'targets')?.geometry?.guideRoles;
  const chains = op.targets?.chains?.length ?? 0;
  const guideMissing = roles?.length && (chains > 0 || op.targets?.swarf && !op.targets?.chainSource) && chains !== roles.length;
  return {
    tool:takesTool(manifest, op.kind) && !(op.toolSource === 'override' && op.toolId),
    geometry:Boolean(guideMissing || scope.picks && !explicitTargets(op.targets) && !(scope.filter ? op.targets?.filter === scope.filter : whole && scope.whole)),
  };
}
export const incomplete = (needs) => Boolean(needs.tool || needs.geometry);

// The picks in targets, counted the way they were made: "2 features ·
// 1 face set · 1 chain". Chains linked from another toolpath read as such.
export function geometryWords(targets) {
  const t = targets ?? {};
  const n = (k) => (Array.isArray(t[k]) ? t[k].length : 0);
  const sets = n('faces') ? faceSetsOf(t).length : 0;
  return [
    [n('features'), 'features'], [sets, 'face sets'], [n('edges'), 'edges'], [n('chains'), 'chains'],
  ].filter(([k]) => k > 0).map(([k, w]) => `${k} ${k === 1 ? w.slice(0, -1) : w}`)
    .concat(t.faceContours ? ['Face Contours'] : [], typeof t.chainSource === 'string' ? ['Linked chains'] : []).join(' · ');
}

// Whether a draft is planned follows its inputs, in the same edit that
// changes them: the edit that gives it its last input switches it on, and
// one that takes an input away switches it off, so one undo takes back
// both and unfinished inputs never cut. A switch-on is refused while
// inputs are missing; a switch-off of a complete one is the operator's.
// `whole` is its scope chosen and not yet sent; one switched on with no
// picks runs over its scope by that choice. Returns the edit
// to send, or {refused} with what is missing.
export function draftEdit(manifest, op, body, whole = false) {
  const next = {...op};
  const {toolId, targets, reset} = body;
  if (toolId !== undefined) Object.assign(next, {toolId, toolSource:toolId ? 'override' : 'unset'});
  const toolKey = toolField(manifest, op.kind)?.key;
  if (toolKey && reset?.includes(toolKey)) Object.assign(next, {toolId:null, toolSource:'unset'});
  if (targets !== undefined) next.targets = targets;
  const all = whole || (op.enabled !== false && !explicitTargets(op.targets));
  const was = !incomplete(draftNeeds(manifest, op, all));
  const now = draftNeeds(manifest, next, all);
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
  ['faces', 'Face set', faceSetsOf(t).length, (k) => k.geometry && k.faces?.length],
  ['edges', 'Edge', t.edges?.length, (k) => k.geometry && k.edges?.length],
  ['chains', 'Chain', t.chains?.length, () => true],
  ['faceContours', 'Face Contours', t.faceContours ? 1 : 0, (k) => k.geometry && k.faceContours],
  ['axial', 'Hole selection settings', t.axial ? 1 : 0, () => false],
  ['chainSource', 'Linked chains', typeof t.chainSource === 'string' ? 1 : 0, (k) => k.geometry && k.chainKinds?.length],
  ['stockChains', 'Stock contour', t.stockChains?.length, (k) => k.stockContours],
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
export function changeOffer(manifest, op, choice, features = [], scoped = true) {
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
  if (filtered) delete targets.filter;
  const left = new Map();
  const drop = (name, n = 1) => left.set(name, (left.get(name) ?? 0) + n);
  for (const feature of features) {
    if (!spec || !cutsFeature(targets, feature) || declares(manifest, spec, feature) !== false) continue;
    targets = withoutTarget(manifest, targets, feature);
    drop(manifest.feature(feature.kind)?.label ?? feature.kind);
  }
  const t = schemaPart(manifest, choice, 'targets') ?? {};
  const chainKinds = t.geometry ? t.chainKinds ?? [] : [];
  const chains = targets.chains ?? [];
  const fit = chains.filter((c) => chainKinds.includes(c.closed ? 'closed' : 'open'));
  for (const c of chains) if (!fit.includes(c)) drop(c.closed ? 'Closed chain' : 'Open chain');
  if (fit.length) targets.chains = fit; else delete targets.chains;
  if (targets.swarf && (!t.geometry?.guideRoles || fit.length !== t.geometry.guideRoles.length)) {
    drop('Guide synchronization');
    delete targets.swarf;
  }
  for (const [key, name, n, takes] of places(targets)) if (n && !takes(t)) { drop(name, n); delete targets[key]; }
  if (!targets.chainSource) delete targets.chainUses;
  if (!targets.faces) delete targets.faceSetSizes;
  const dropped = [...left].map(([name, n]) => count(name, n));
  let geometry = null;
  // Only the declared scope filter is a transferable choice.
  if (filters(before) && !filtered) geometry = {targets:null, dropped:named(before)};
  else if (explicitTargets(before)) geometry = explicitTargets(targets) ? {targets, dropped} : {targets:null, dropped:[...dropped, ...named(targets)]};
  // With no picks it ran over its kind's scope, if that was chosen. It
  // carries only to a kind with the same scope, with the target settings
  // that went with it (stock contours, say); another scope is another
  // choice, so nothing carries and the scope is named.
  else if (from.filter ? filtered : scoped && from.whole) {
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
  const filter = scopeOf(manifest, offer.kind).filter;
  if (whole && filter) body.targets = {filter};
  const needs = draftNeeds(manifest, {kind:offer.kind, toolSource:body.toolId ? 'override' : 'unset', toolId:body.toolId, targets:body.targets}, whole);
  if (incomplete(needs)) body.enabled = false;
  const commands = [{action:'add', body}];
  if (mode === 'replace') commands.push({action:'delete', target:op.id});
  return {commands, needs, whole};
}
