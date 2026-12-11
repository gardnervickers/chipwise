// What a toolpath cuts, as the picks a person made: one entry per thing
// clicked, whatever list of the targets holds it. A pick is known by its
// faces, so the same floor taken as a face and as part of a pocket is one
// pick, a second click on it takes it off, and the × on its chip, the
// count over the view and the list in the Cut box always agree.

// Every pick in the targets, largest first, each with the target entries
// that make it up ([list, id] pairs) and the faces it covers.
export function picksOf(manifest, features, targets, geo) {
  const t = targets ?? {};
  const byId = new Map((features ?? []).map((f) => [f.id, f]));
  const faceOwner = new Map();
  for (const f of features ?? []) if (manifest.feature(f.kind)?.address === 'faces') for (const face of f.faces ?? []) faceOwner.set(String(face), f);
  const out = [];
  // Faces that make up a whole smooth region read as that region.
  const faces = new Set((t.faces ?? []).map(String));
  for (const face of [...faces]) {
    const region = geo?.region?.(face);
    if (!region || !faces.has(face) || !region.faces.every((f) => faces.has(String(f)))) continue;
    const own = region.faces.map(String);
    for (const f of own) faces.delete(f);
    out.push({label:`Region ×${own.length}`, entries:own.map((f) => ['faces', f]), faces:new Set(own), first:own[0]});
  }
  for (const id of t.features ?? []) {
    const f = byId.get(id);
    out.push({feature:f, entries:[['features', id]], faces:new Set((f?.faces ?? []).map(String)), first:id});
  }
  for (const id of t.edges ?? []) out.push({feature:byId.get(id), entries:[['edges', id]], faces:new Set(), first:id});
  for (const face of faces) {
    const f = faceOwner.get(face);
    out.push({feature:f, entries:[['faces', face]], faces:new Set([face]), first:f?.id ?? face});
  }
  // A pick inside another is the same thing picked twice: it folds into the
  // larger one, so taking that off takes both.
  out.sort((a, b) => b.faces.size - a.faces.size);
  const kept = [];
  for (const pick of out) {
    const home = pick.faces.size && kept.find((k) => [...pick.faces].every((f) => k.faces.has(f)));
    if (home) home.entries.push(...pick.entries);
    else kept.push(pick);
  }
  return kept;
}

// The pick a click on `feature` lands on, if it is already picked.
export function pickAt(picks, feature) {
  const own = (feature.faces ?? []).map(String);
  const pick = picks.find((p) => p.entries.some(([, id]) => id === feature.id) ||
    !feature.edges && own.length && own.every((f) => p.faces.has(f)));
  if (!pick) return null;
  // A smooth region groups individual face targets on one chip. A click
  // on its one-face rung removes just that face. The chip removes them all.
  if (own.length === 1 && pick.faces.size > 1 && pick.entries.every(([list]) => list === 'faces')) {
    return {...pick, entries:pick.entries.filter(([, id]) => id === own[0])};
  }
  return pick;
}

// The targets without these entries.
export function withoutEntries(targets, entries) {
  const out = structuredClone(targets ?? {});
  for (const [list, id] of entries) {
    if (!out[list]) continue;
    out[list] = out[list].filter((x) => String(x) !== String(id));
    if (!out[list].length) delete out[list];
  }
  return out;
}

// Entries travel in a chip's data attribute as "list:id" words.
export const entryWords = (entries) => entries.map(([list, id]) => `${list}:${id}`).join(' ');
export const entriesOf = (words) => String(words ?? '').split(' ').filter(Boolean).map((w) => {
  const at = w.indexOf(':');
  return [w.slice(0, at), w.slice(at + 1)];
});

// Whether a hole runs along the tool's direction (both in the model frame),
// either way round. A hole without a recorded axis is taken as along it.
export function alongAxis(feature, direction) {
  const a = feature.axis;
  if (!a || !direction) return true;
  const n = Math.hypot(...a) * Math.hypot(...direction);
  return n > 0 && Math.abs(a[0]*direction[0] + a[1]*direction[1] + a[2]*direction[2]) / n > Math.cos(Math.PI / 180);
}
