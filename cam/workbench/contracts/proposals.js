// Proposals: ranked, applicable suggestions for a selection. A proposal's
// commands are exactly the edit the workbench would make itself.
//
// machine-feature runs here until the server provider exists. It ranks kinds
// by the spec's declared targets when the manifest carries them, otherwise by
// what this job already uses on features of the same kind. No kind id is named.

import { get } from '../src/lib/format.ts';
import { faceKey, keepFaceSets } from './picks.js';

// How a toolpath addresses a feature comes from the manifest: by its id, by
// its faces, or by the edge id.
export function featureTargets(manifest, feature) {
  const address = manifest.feature(feature.kind)?.address ?? 'features';
  if (address === 'faces') return {faces:feature.faces};
  // A tangent chain is addressed by its member edges.
  return {[address]:address === 'edges' && feature.edges ? feature.edges : [feature.id]};
}

export function machinedBy(job, feature) {
  const out = [];
  const faces = new Set(feature.faces ?? []);
  for (const setup of job.setups) for (const op of setup.ops) {
    const t = op.targets ?? {};
    const hit = t.features?.includes(feature.id) || t.faces?.some((f) => faces.has(f)) ||
      t.edges?.includes(feature.id);
    if (hit) out.push({op, setup:setup.id});
  }
  return out;
}

// Whether the spec says a kind machines this feature: true when it names the
// feature's kind (or, for a generic face or edge, takes faces or edges at
// all), false when its targets leave it out, null when the spec is silent.
export function declares(manifest, kind, feature) {
  if (Array.isArray(kind.targets)) return kind.targets.includes(feature.kind);
  const t = kind.schema?.targets;
  if (!t) return null;
  const address = manifest.feature(feature.kind)?.address;
  if (address === 'faces') return Boolean(t.faces?.length) && facesTake(t.faces, feature);
  if (address === 'edges') return Boolean(t.edges?.length);
  return Boolean(t.featureKinds?.includes(feature.kind));
}

// Whether a kind's face targets take this face, by which way it looks in
// the setup (the features list's looks and shape). Floors and tops take only
// up-facing flat faces, a bore wall a cylinder, walls upright or curved
// faces, an upward surface anything not facing down; the rest take any face.
// A face listed without its looks is taken.
const FLOORS = new Set(['planarUp', 'floor']);
export function facesTake(targets, face) {
  if (!face.looks) return true;
  if (targets.every((t) => FLOORS.has(t) || t === 'boreWall')) {
    return face.looks === 'up' || targets.includes('boreWall') && face.shape === 'cylinder';
  }
  if (targets.every((t) => t === 'upwardSurface')) return face.looks !== 'down';
  if (targets.every((t) => t === 'wall' || t === 'outerContourWall')) return face.looks === 'upright' || face.looks === 'curved';
  return true;
}

export function machineFeature(manifest, job, features, feature, setupId) {
  const kindOf = new Map(features.map((f) => [f.id, f.kind]));
  const usage = new Map();
  for (const setup of job.setups) for (const op of setup.ops) {
    for (const id of op.targets?.features ?? []) {
      if (kindOf.get(id) !== feature.kind) continue;
      usage.set(op.kind, (usage.get(op.kind) ?? 0)+1);
    }
  }
  const options = [];
  for (const kind of manifest.kinds.values()) {
    const {available, why} = manifest.availability(kind.id);
    const declared = declares(manifest, kind, feature);
    if (declared === false && Array.isArray(kind.targets)) continue;
    const score = declared ? 100 : usage.get(kind.id) ?? 0;
    options.push({
      id:`${kind.id}:${feature.id}`, kind:kind.id, label:kind.name, available, why, score,
      commands:[{action:'add', body:{kind:kind.id, setup:setupId, targets:featureTargets(manifest, feature)}}],
    });
  }
  options.sort((a, b) => (b.available-a.available) || (b.score-a.score) || a.label.localeCompare(b.label));
  const suggested = options.filter((o) => o.score > 0 && o.available);
  const others = options.filter((o) => !suggested.includes(o));
  return {suggested, others};
}

// Plans for a feature: each run of toolpath kinds that machines other
// features of its kind in this setup, in machining order, offered as one
// proposal that adds them all. Only runs of two or more kinds (one kind is an
// option of its own). Runs on features of the same size come first, then the
// most common. A generic face or edge is cut by too many kinds of toolpath for
// a run to mean anything.
export function featurePlans(manifest, job, features, feature, setupId) {
  const spec = manifest.feature(feature.kind);
  if (spec?.generic !== false) return [];
  const sizes = [...(spec.dimensions ?? '').matchAll(/\{([\w.]+)\}/g)].map((m) => m[1]);
  const near = (a, b) => typeof a === 'number' && typeof b === 'number' ? Math.abs(a - b) < 0.05 : a === b;
  const sameSize = (other) => sizes.length > 0 && sizes.every((path) => near(get(other, path), get(feature, path)));
  const ops = job.setups.find((s) => s.id === setupId)?.ops.filter((op) => op.enabled !== false) ?? [];
  const runs = new Map();
  for (const other of features) {
    if (other.kind !== feature.kind || other.id === feature.id) continue;
    const run = [...new Set(ops.filter((op) => machinedBy({setups:[{ops:[op]}]}, other).length).map((op) => op.kind))];
    if (run.length < 2) continue;
    const key = run.join('+');
    const seen = runs.get(key) ?? {run, count:0, like:0};
    seen.count += 1;
    if (sameSize(other)) seen.like += 1;
    runs.set(key, seen);
  }
  const plans = [];
  for (const {run, count, like} of runs.values()) {
    const kinds = run.map((id) => manifest.kind(id));
    if (kinds.some((k) => !k || manifest.availability(k.id).available === false || declares(manifest, k, feature) === false)) continue;
    plans.push({
      id:`plan:${run.join('+')}:${feature.id}`, provider:'plan', kinds:run, label:kinds.map((k) => k.name).join(' + '),
      available:true, score:200 + 1000 * like + count,
      commands:run.map((kind) => ({action:'add', body:{kind, setup:setupId, targets:featureTargets(manifest, feature)}})),
    });
  }
  return plans.sort((a, b) => b.score - a.score || a.label.localeCompare(b.label));
}

// A toolpath's targets with a feature added or taken away, addressed the way
// the manifest says. Lists stay unique; empty lists are dropped.
export function withTarget(manifest, targets, feature) {
  const out = structuredClone(targets ?? {});
  for (const [key, ids] of Object.entries(featureTargets(manifest, feature))) {
    out[key] = [...new Set([...(out[key] ?? []), ...ids])];
  }
  return out;
}

// Face sets keep what is left of them (contracts/picks.js).
export function withoutTarget(manifest, targets, feature) {
  const out = structuredClone(targets ?? {});
  for (const [key, ids] of Object.entries(featureTargets(manifest, feature))) {
    const same = key === 'faces' ? faceKey : String;
    const drop = new Set(ids.map(same));
    out[key] = (out[key] ?? []).filter((id) => !drop.has(same(id)));
    if (!out[key].length) delete out[key];
  }
  return keepFaceSets(targets ?? {}, out);
}

// Changing a toolpath's kind: a toolpath of the new kind takes its place in
// the order, cutting the same things it can (features its spec leaves out are
// dropped and named), with the tool you chose and every setting the new kind
// also has, meaning the same thing (a mill's cutting feed is not a drill's
// plunge, though both are its feed). The rest go back to the new kind's
// defaults. A preset is its kind with its own settings on top. One batch, so
// it is one undo step.
export function changeKind(manifest, setupId, op, choice, features = []) {
  const preset = manifest.kind(choice)?.create;
  // What made the old toolpath a preset stays with that preset.
  const own = new Set(Object.keys(manifest.kind(kindChoice(manifest, op))?.create?.params ?? {}));
  const kind = preset?.kind ?? choice;
  const was = new Map(manifest.fields(op.kind).map((f) => [f.key, f]));
  const takes = new Set(manifest.fields(kind).filter((f) => f.editable && (!was.has(f.key) || was.get(f.key).label === f.label)).map((f) => f.key));
  const label = (key) => was.get(key)?.label ?? key;
  const body = {kind, setup:setupId, after:op.id};
  const kept = [], reset = [], params = {}, left = new Map();
  let aimed = structuredClone(op.targets ?? {});
  const spec = manifest.kind(kind);
  for (const feature of features) {
    if (!spec || !cutsFeature(aimed, feature) || declares(manifest, spec, feature) !== false) continue;
    aimed = withoutTarget(manifest, aimed, feature);
    const name = manifest.feature(feature.kind)?.label ?? feature.kind;
    left.set(name, (left.get(name) ?? 0) + 1);
  }
  if (Object.values(aimed).some((v) => Array.isArray(v) ? v.length : v)) {
    body.targets = aimed;
    kept.push(left.size ? 'what it can cut' : 'what it cuts');
  }
  if (op.toolSource === 'override' && op.toolId) {
    body.toolId = op.toolId;
    kept.push('its tool');
  }
  for (const [key, raw] of Object.entries(op.params ?? {})) {
    if (raw?.source !== 'override' || own.has(key)) continue;
    if (takes.has(key)) { params[key] = raw.value; kept.push(label(key)); } else reset.push(label(key));
  }
  for (const [key, value] of Object.entries(preset?.params ?? {})) params[key] = value;
  if (Object.keys(params).length) body.params = params;
  const dropped = [...left].map(([name, n]) => n > 1 ? `${name} ×${n}` : name);
  return {commands:[{action:'add', body}, {action:'delete', target:op.id}], kept, reset, dropped};
}

// The entry a toolpath reads as in the list of kinds: a preset whose
// settings it holds, else its own kind.
export function kindChoice(manifest, op) {
  const value = (raw) => raw && typeof raw === 'object' && 'value' in raw ? raw.value : raw;
  for (const k of manifest.kinds.values()) {
    const create = k.create;
    if (create?.kind !== op.kind || !Object.keys(create.params ?? {}).length) continue;
    if (Object.entries(create.params).every(([key, v]) => value(op.params?.[key]) === v)) return k.id;
  }
  return op.kind;
}

// The same change of kind without the carried picks, for when the new kind
// cannot reach them (Finish walls cannot cut the outside walls an Outside
// profile picked, for one): it then cuts what it would by default. Null when
// nothing was carried.
export function withoutCarriedTargets(commands) {
  const add = commands.find((c) => c.action === 'add');
  if (!add?.body.targets || add.body.targets.chains?.length || add.body.targets.chainSource) return null;
  const {targets, ...body} = add.body;
  return commands.map((c) => c === add ? {...c, body} : c);
}

// Whether a toolpath of this kind can take the feature: only a spec that
// leaves the feature out says no.
export function accepts(manifest, kind, feature) {
  const spec = manifest.kind(kind);
  return !spec || declares(manifest, spec, feature) !== false;
}

// Whether these targets already cut the feature.
// A group of faces or a chain of edges is cut only when all of it is.
export function cutsFeature(targetsOf, feature) {
  if (feature.edges) return feature.edges.every((id) => targetsOf.edges?.includes(id));
  if (feature.synthetic) return feature.faces.every((id) => targetsOf.faces?.includes(id));
  return machinedBy({setups:[{ops:[{targets:targetsOf}]}]}, feature).length > 0;
}

// A proposal for one feature, aimed at every selected feature its kind takes.
export function aimAt(manifest, proposal, features) {
  return proposal.commands.map((command) => {
    if (command.action !== 'add' || !features.length) return command;
    let aimed = command.body.targets ?? {};
    for (const f of features) if (accepts(manifest, command.body.kind, f)) aimed = withTarget(manifest, aimed, f);
    return {...command, body:{...command.body, targets:aimed}};
  });
}
