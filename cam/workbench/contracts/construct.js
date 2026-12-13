// Building a toolpath from what the operator chose. A new toolpath, or one
// made from another by a change of kind, is planned only once its inputs are
// explicit: a tool picked, and geometry picked or the whole part chosen where
// its kind may run without picks. Until then it is a draft, switched off.
// What carries from the toolpath it was made from is chosen item by item;
// nothing is dropped or retried without saying so.
//
// Every rule reads the kind's schema from the manifest (the host's answer);
// no kind id is named here.
import { cutsFeature, declares, kindChoice, withTarget, withoutTarget } from './proposals.js';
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
  return typeof t.chainSource === 'string' || ['faces', 'edges', 'features', 'chains'].some((key) => Array.isArray(t[key]) && t[key].length > 0);
}

// How a kind takes its geometry: whether anything can be picked for it, and
// whether it may run with no picks, over what it reaches by itself (the
// schema's minCount of zero allows automatic targeting).
export function scopeOf(manifest, id) {
  const t = schemaPart(manifest, id, 'targets');
  const picks = Boolean(t && (t.featureKinds?.length || t.faces?.length || t.edges?.length));
  return {picks, whole:!(t?.minCount > 0)};
}

const toolField = (manifest, id) => manifest.fields(baseOf(manifest, id)).find((f) => widgetOf(f) === 'tool' && f.editable !== false);
export const takesTool = (manifest, id) => Boolean(toolField(manifest, id));

// What a toolpath still needs before it is planned: a tool, geometry, both
// or neither. A tool the plan chose is no choice; `whole` is the operator's
// choice of the whole part for a kind that may run without picks.
export function draftNeeds(manifest, op, whole = false) {
  const scope = scopeOf(manifest, op.kind);
  return {
    tool:takesTool(manifest, op.kind) && !(op.toolSource === 'override' && op.toolId),
    geometry:scope.picks && !explicitTargets(op.targets) && !(whole && scope.whole),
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
    .concat(typeof t.chainSource === 'string' ? ['Linked chains'] : []).join(' · ');
}

// Whether a draft is planned follows its inputs, in the same edit that
// changes them: the edit that gives it its last input switches it on, and
// one that takes an input away switches it off, so one undo takes back
// both and unfinished inputs never cut. A switch-on is refused while
// inputs are missing; a switch-off of a complete one is the operator's.
// `whole` is the whole part chosen for it and not yet sent; one switched on
// with no picks runs over the whole part by that choice. Returns the edit
// to send, or {refused} with what is missing.
export function draftEdit(manifest, op, body, whole = false) {
  const next = {...op};
  const {toolId, targets, reset} = body;
  if (toolId !== undefined) Object.assign(next, {toolId, toolSource:toolId ? 'override' : 'auto'});
  const toolKey = toolField(manifest, op.kind)?.key;
  if (toolKey && reset?.includes(toolKey)) next.toolSource = 'auto';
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

// The add command for a kind picked in the add pane: its kind's defaults,
// aimed at the features of a fit chip if one was clicked, and nothing taken
// from other toolpaths. Missing a tool or geometry, it is a draft, switched
// off. It goes after `after` (the toolpath selected when the pane opened),
// else last. A preset adds its kind with its settings, named for the entry
// picked; with nothing selected it goes ahead of the setup's first toolpath
// planned the same way, so it meets the stock they would.
export function newToolpath(manifest, job, setupId, choice, features = [], after = null) {
  const preset = manifest.kind(choice)?.create;
  const body = {kind:preset?.kind ?? choice, setup:setupId};
  if (preset?.params) body.params = {...preset.params};
  if (preset) body.name = freshName(job, pickerName(manifest.kind(choice)));
  const ops = job.setups.find((x) => x.id === setupId)?.ops ?? [];
  if (after && ops.some((op) => op.id === after)) body.after = after;
  else if (preset) {
    const planner = (id) => manifest.kind(id)?.nativeKind ?? '';
    const at = ops.findIndex((op) => planner(op.kind) === planner(preset.kind));
    if (at > 0) body.after = ops[at - 1].id;
  }
  if (features.length) body.targets = features.reduce((t, f) => withTarget(manifest, t, f), {});
  const needs = draftNeeds(manifest, {kind:body.kind, targets:body.targets});
  if (incomplete(needs)) body.enabled = false;
  return {body, needs};
}

// ---------- making one toolpath from another ----------

const count = (name, n) => (n > 1 ? `${name} ×${n}` : name);

// What could carry from `op` to a toolpath of kind `choice`, each item on its
// own: the tool picked for it, its geometry (or its whole-part scope), its
// tool direction, and the settings it set that mean the same thing in the
// new kind. Items the new kind's schema leaves out are named, never dropped
// quietly. Whether a carried item works is the host's answer on the change.
export function changeOffer(manifest, op, choice, features = []) {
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
  let targets = structuredClone(before);
  const left = new Map();
  for (const feature of features) {
    if (!spec || !cutsFeature(targets, feature) || declares(manifest, spec, feature) !== false) continue;
    targets = withoutTarget(manifest, targets, feature);
    const name = manifest.feature(feature.kind)?.label ?? feature.kind;
    left.set(name, (left.get(name) ?? 0) + 1);
  }
  const chainKinds = schemaPart(manifest, choice, 'targets')?.chainKinds ?? [];
  const chains = targets.chains ?? [];
  const fit = chains.filter((c) => chainKinds.includes(c.closed ? 'closed' : 'open'));
  for (const c of chains) if (!fit.includes(c)) left.set(c.closed ? 'Closed chain' : 'Open chain', (left.get(c.closed ? 'Closed chain' : 'Open chain') ?? 0) + 1);
  if (fit.length) targets.chains = fit; else delete targets.chains;
  const dropped = [...left].map(([name, n]) => count(name, n));
  const scope = scopeOf(manifest, choice);
  let geometry = null;
  if (explicitTargets(before)) geometry = {targets:explicitTargets(targets) ? targets : null, dropped};
  // With no picks it ran over the whole part; the new kind may too. Its
  // other target settings (stock contours, say) go with that scope.
  else if (scope.picks && scope.whole) geometry = {whole:true, targets:Object.keys(targets).length ? targets : null, dropped};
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
  const preset = manifest.kind(choice)?.create;
  const body = {kind:offer.kind, setup:setupId, after:op.id};
  if (carry.tool && offer.tool) body.toolId = offer.tool;
  if (carry.geometry && offer.geometry?.targets) body.targets = structuredClone(offer.geometry.targets);
  if (carry.direction && offer.direction) body.orientation = structuredClone(offer.direction);
  const params = carry.settings ? structuredClone(offer.settings.params) : {};
  for (const [key, value] of Object.entries(preset?.params ?? {})) params[key] = value;
  if (Object.keys(params).length) body.params = params;
  const whole = Boolean(carry.geometry && offer.geometry?.whole);
  const needs = draftNeeds(manifest, {kind:offer.kind, toolSource:body.toolId ? 'override' : 'auto', toolId:body.toolId, targets:body.targets}, whole);
  if (incomplete(needs)) body.enabled = false;
  const commands = [{action:'add', body}];
  if (mode === 'replace') commands.push({action:'delete', target:op.id});
  return {commands, needs, whole};
}
