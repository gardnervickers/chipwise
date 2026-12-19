// The feature addresses an operator can pass to a chosen toolpath.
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
  if (!t.featureKinds?.includes(feature.kind)) return false;
  const wants = t.holeKinds ?? [];
  return !wants.length || !feature.holeKinds || wants.includes('any')
    || wants.some(k => feature.holeKinds.includes(k));
}

// Whether a kind's face targets take this face, by which way it looks in
// the setup (the features list's looks and shape). Floors and tops take only
// up-facing flat faces, a bore wall a cylinder, walls upright or curved
// faces, an upward surface anything not facing down; the rest take any face.
// A face listed without its looks is taken.
const FLOORS = new Set(['planarUp', 'floor']);
export function facesTake(targets, face) {
  return faceRefusal(targets, face) === null;
}

// Qualification and the cursor explanation use the same face classification.
// The caller supplies the plane as it looks along the current cutter axis.
export function faceRefusal(targets, face, canIndex = false) {
  if (!face.looks) return null;
  if (targets.every((t) => FLOORS.has(t) || t === 'boreWall')) {
    if (face.looks === 'up' || targets.includes('boreWall') && face.shape === 'cylinder') return null;
    if (face.shape && face.shape !== 'plane') return 'Pick a flat floor facing the tool';
    return canIndex ? 'Set Tool direction from this face first' : 'The floor must face the tool squarely';
  }
  if (targets.every((t) => t === 'upwardSurface') && face.looks === 'down')
    return canIndex ? 'Face points away. Change Tool direction' : 'Face points away from the tool';
  if (targets.every((t) => t === 'wall' || t === 'outerContourWall')
      && face.looks !== 'upright' && face.looks !== 'curved')
    return 'Pick a wall parallel to the tool or use Face Contours for its rim';
  return null;
}

// Match the complete selection to declared inputs in catalogue order.
// Multiple picks are one request. Never drop the picks a kind cannot take.
export function selectionKinds(manifest, features) {
  if (!features.length) return [];
  return [...manifest.authoringKinds.values()].filter((kind) =>
    features.every((f) => declares(manifest, kind, f) === true));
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

// Changing a toolpath's kind is built in construct.js, from what the
// operator chose to carry.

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
