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

// The targets without these entries. Face sets keep what is left of them.
export function withoutEntries(targets, entries) {
  const out = structuredClone(targets ?? {});
  for (const [list, id] of entries) {
    if (!out[list]) continue;
    const same = list === 'faces' ? (x) => faceKey(x) === faceKey(id) : (x) => String(x) === String(id);
    out[list] = out[list].filter((x) => !same(x));
    if (!out[list].length) delete out[list];
  }
  return keepFaceSets(targets, out);
}

// ---------- face sets ----------

// A face as the host reads it: 3, "3" and "face-3" are one face.
export function faceKey(id) {
  const s = typeof id === 'number' ? String(id) : String(id ?? '').replace(/^face-/, '');
  return /^\d+$/.test(s) ? BigInt(s).toString() : s;
}

// The face sets the targets hold: runs of their face list, `faceSetSizes`
// long, in order. Sizes that do not partition the list exactly read as one
// set, so no face is ever left out of the list.
export function faceSetsOf(targets) {
  const faces = targets?.faces ?? [];
  if (!faces.length) return [];
  const sizes = targets.faceSetSizes;
  const valid = Array.isArray(sizes) && sizes.length > 0 && sizes.every((n) => Number.isSafeInteger(n) && n > 0)
    && sizes.reduce((a, b) => a + b, 0) === faces.length;
  if (!valid) return [[...faces]];
  let at = 0;
  return sizes.map((n) => faces.slice(at, at += n));
}

// The targets holding these face sets: their faces in set order, and sizes
// only when there is more than one set. Empty sets go.
export function withFaceSets(targets, sets) {
  const out = {...targets};
  const kept = sets.filter((set) => set.length);
  const faces = kept.flat();
  if (faces.length) out.faces = faces;
  else delete out.faces;
  if (kept.length > 1) out.faceSetSizes = kept.map((set) => set.length);
  else delete out.faceSetSizes;
  return out;
}

// Targets changed by an edit that knows nothing of face sets (a pick added
// or taken away, a chip's ×): the sets before keep the faces still listed,
// in their order; faces new to the list make one set after them. Whatever
// `faceSetSizes` the edit carried over is replaced, so it never goes stale.
export function keepFaceSets(before, next) {
  if (!next) return next;
  const faces = next.faces ?? [];
  // Each face listed now, by key, in list order; a set takes them in turn,
  // as the list spells them now.
  const listed = new Map();
  for (const id of faces) listed.set(faceKey(id), [...listed.get(faceKey(id)) ?? [], id]);
  const used = new Map();
  const sets = faceSetsOf(before).map((set) => set.flatMap((id) => {
    const key = faceKey(id), n = used.get(key) ?? 0, here = listed.get(key) ?? [];
    if (n >= here.length) return [];
    used.set(key, n + 1);
    return [here[n]];
  }));
  const seen = new Map();
  const fresh = faces.filter((id) => {
    const key = faceKey(id), i = seen.get(key) ?? 0;
    seen.set(key, i + 1);
    return i >= (used.get(key) ?? 0);
  });
  return withFaceSets(next, [...sets, fresh]);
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
