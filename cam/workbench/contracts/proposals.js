// Proposals: ranked, applicable suggestions for a selection. A proposal's
// commands are exactly the edit the workbench would make itself.
//
// machine-feature runs here until the server provider exists. It ranks kinds
// by the spec's declared targets when the manifest carries them, otherwise by
// what this job already uses on features of the same kind. No kind id is named.

// How a toolpath addresses a feature comes from the manifest: by its id, by
// its faces, or by the edge id.
export function featureTargets(manifest, feature) {
  const address = manifest.feature(feature.kind)?.address ?? 'features';
  return address === 'faces' ? {faces:feature.faces} : {[address]:[feature.id]};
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
  if (address === 'faces') return Boolean(t.faces?.length);
  if (address === 'edges') return Boolean(t.edges?.length);
  return Boolean(t.featureKinds?.includes(feature.kind));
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

// A toolpath's targets with a feature added or taken away, addressed the way
// the manifest says. Lists stay unique; empty lists are dropped.
export function withTarget(manifest, targets, feature) {
  const out = structuredClone(targets ?? {});
  for (const [key, ids] of Object.entries(featureTargets(manifest, feature))) {
    out[key] = [...new Set([...(out[key] ?? []), ...ids])];
  }
  return out;
}

export function withoutTarget(manifest, targets, feature) {
  const out = structuredClone(targets ?? {});
  for (const [key, ids] of Object.entries(featureTargets(manifest, feature))) {
    const drop = new Set(ids.map(String));
    out[key] = (out[key] ?? []).filter((id) => !drop.has(String(id)));
    if (!out[key].length) delete out[key];
  }
  return out;
}
