// Durable face sets: the host keeps them as runs of the face list
// (`faceSetSizes`). Reading never loses a face, the editor writes exact
// runs, and an edit that knows nothing of sets (a pick, a chip's ×) leaves
// the sets that remain intact and never stale.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { faceKey, faceSetsOf, keepFaceSets, picksOf, withFaceSets, withoutEntries } from '../contracts/picks.js';
import { applyDraft, heldFaces, itemsOf, pickFaces, removeRow, rowsOf, startDraft } from '../src/lib/geometryEdit.ts';

const keys = (ids) => ids.map(faceKey);
const sorted = (ids) => keys(ids).sort();

test('a face is the one the host reads, however it is spelled', () => {
  assert.deepEqual([3, '3', 'face-3', 'face-003'].map(faceKey), ['3', '3', '3', '3']);
  assert.notEqual(faceKey('face-3'), faceKey('face-30'));
  assert.equal(faceKey('18446744073709551615'), '18446744073709551615');
});

test('face sets read as the host lists them, with their own spellings', () => {
  const faces = [3, 'face-4', '5', 6, 7, 'face-8'];
  assert.deepEqual(faceSetsOf({faces, faceSetSizes:[2, 1, 3]}), [[3, 'face-4'], ['5'], [6, 7, 'face-8']]);
  assert.deepEqual(faceSetsOf({faces, faceSetSizes:[6]}), [faces]);
  // Sizes that do not partition the list read as one set of every face.
  for (const sizes of [[2, 1], [2, 1, 4], [2, 0, 4], [3, -1, 4], [1.5, 4.5], ['2', 4], {0:6}, [], null, undefined]) {
    assert.deepEqual(faceSetsOf({faces, faceSetSizes:sizes}), [faces], JSON.stringify(sizes));
  }
  assert.deepEqual(faceSetsOf({faceSetSizes:[1]}), []);
  assert.deepEqual(faceSetsOf(null), []);
});

test('written face sets are exact runs, with sizes only for more than one', () => {
  const other = {features:['pocket:1'], chains:[{edges:['edge-1'], closed:true}]};
  assert.deepEqual(withFaceSets(other, [[1, 2], [], [3]]), {...other, faces:[1, 2, 3], faceSetSizes:[2, 1]});
  assert.deepEqual(withFaceSets({...other, faces:[1], faceSetSizes:[1, 1]}, [[4, 5]]), {...other, faces:[4, 5]});
  assert.deepEqual(withFaceSets({...other, faces:[1], faceSetSizes:[1, 1]}, []), other);
});

test('an edit that knows nothing of sets keeps the sets that remain', () => {
  const before = {faces:['face-1', 'face-2', 'face-3', 'face-4', 'face-5'], faceSetSizes:[2, 1, 2]};
  // A face taken out of the first set.
  assert.deepEqual(keepFaceSets(before, {...before, faces:['face-1', 'face-3', 'face-4', 'face-5']}),
    {faces:['face-1', 'face-3', 'face-4', 'face-5'], faceSetSizes:[1, 1, 2]});
  // The middle set taken out whole.
  assert.deepEqual(keepFaceSets(before, {...before, faces:['face-1', 'face-2', 'face-4', 'face-5']}),
    {faces:['face-1', 'face-2', 'face-4', 'face-5'], faceSetSizes:[2, 2]});
  // Down to one set: no sizes.
  assert.deepEqual(keepFaceSets(before, {...before, faces:['face-4']}), {faces:['face-4']});
  // Faces added: one new set after the others.
  assert.deepEqual(keepFaceSets(before, {...before, faces:[...before.faces, 'face-9', 'face-8']}),
    {faces:[...before.faces, 'face-9', 'face-8'], faceSetSizes:[2, 1, 2, 2]});
  // One face swapped for another: the sizes carried over still add up, but
  // the old face's set loses it and the new one is a set of its own.
  assert.deepEqual(keepFaceSets(before, {...before, faces:['face-1', 'face-2', 'face-4', 'face-5', 'face-7']}),
    {faces:['face-1', 'face-2', 'face-4', 'face-5', 'face-7'], faceSetSizes:[2, 2, 1]});
  // The host spelling a face another way keeps it in its set, spelled anew.
  assert.deepEqual(keepFaceSets(before, {faces:[1, 2, 3, 4, 5], faceSetSizes:[2, 1, 2]}), {faces:[1, 2, 3, 4, 5], faceSetSizes:[2, 1, 2]});
  // With no sets before, the faces there before are one set.
  assert.deepEqual(keepFaceSets({faces:[1, 2], faceSetSizes:[9]}, {faces:[1, 2, 3]}), {faces:[1, 2, 3], faceSetSizes:[2, 1]});
  assert.equal(keepFaceSets(before, null), null);
});

// A small deterministic generator for edits made elsewhere.
function* edits(count) {
  let seed = 7;
  const rand = (n) => ((seed = (Math.imul(seed, 1103515245) + 12345) >>> 0) >>> 16) % n;
  for (let i = 0; i < count; i++) {
    const total = 1 + rand(9);
    const faces = Array.from({length:total}, (_, k) => [k, `face-${k}`, String(k)][rand(3)]);
    const sizes = [];
    for (let left = total; left > 0;) { const n = 1 + rand(left); sizes.push(n); left -= n; }
    const kept = faces.filter(() => rand(3));
    const added = Array.from({length:rand(3)}, (_, k) => total + k);
    const next = [...kept, ...added];
    for (let k = next.length - 1; k > 0 && rand(2); k--) { const j = rand(k + 1); [next[k], next[j]] = [next[j], next[k]]; }
    yield {before:{faces, faceSetSizes:sizes}, next:{faces:next, faceSetSizes:sizes, features:['f']}};
  }
}

test('after any edit the sets partition exactly the faces listed, each within one set it came from', () => {
  const seen = {split:0, dropped:0, added:0, emptied:0};
  for (const {before, next} of edits(300)) {
    const out = keepFaceSets(before, next);
    if (out.faceSetSizes) seen.split++;
    if (next.faces.length < before.faces.length) seen.dropped++;
    if (next.faces.some((id) => !keys(before.faces).includes(faceKey(id)))) seen.added++;
    if (faceSetsOf(before).some((s) => !keys(s).some((k) => keys(next.faces).includes(k)))) seen.emptied++;
    const sets = faceSetsOf(out);
    assert.deepEqual(sorted(sets.flat()), sorted(next.faces), JSON.stringify({before, next}));
    assert.deepEqual(out.features, ['f']);
    if (out.faceSetSizes) assert.deepEqual(out.faceSetSizes, sets.map((s) => s.length));
    else assert.ok(sets.length <= 1);
    assert.ok(sets.every((s) => s.length > 0));
    const old = faceSetsOf(before).map((s) => new Set(keys(s)));
    const fresh = new Set(keys(next.faces).filter((k) => !old.some((s) => s.has(k))));
    for (const set of sets) {
      const home = old.find((s) => keys(set).every((k) => s.has(k)));
      assert.ok(home || keys(set).every((k) => fresh.has(k)), JSON.stringify({before, next, set}));
    }
    // Faces that stay in a set keep their order in it.
    for (const s of faceSetsOf(before)) {
      const order = keys(s);
      const stay = sets.find((set) => keys(set).some((k) => order.includes(k)));
      if (stay) assert.deepEqual(keys(stay).filter((k) => order.includes(k)), order.filter((k) => keys(stay).includes(k)));
    }
  }
  // The cases cover several sets, faces taken away, faces added and whole sets emptied.
  for (const [what, n] of Object.entries(seen)) assert.ok(n >= 30, `${what}: ${n}`);
});

const manifest = new Manifest({featureKinds:[
  {id:'face', label:'Face', address:'faces'},
  {id:'pocket', label:'Pocket', address:'features', dimensions:'{depth} deep'},
]});
const features = [
  {id:'face-1', kind:'face', faces:['face-1']}, {id:'face-2', kind:'face', faces:['face-2']},
  {id:'face-7', kind:'face', faces:['face-7']}, {id:'face-9', kind:'face', faces:['face-9']},
  {id:'pocket:1.2', kind:'pocket', faces:['face-1', 'face-2'], depth:4},
];

test('a chip taking a feature and its folded faces keeps the other sets', () => {
  // The pocket's floor face was also picked as a face; its chip takes both.
  const targets = {features:['pocket:1.2'], faces:['face-1', 'face-7', 'face-9'], faceSetSizes:[1, 2]};
  const pocket = picksOf(manifest, features, targets, null).find((p) => p.entries.some(([list]) => list === 'features'));
  const out = withoutEntries(targets, pocket.entries);
  assert.deepEqual(out, {faces:['face-7', 'face-9']});
  // A face of the second set, named as the host spells it.
  const numeric = {faces:[1, 7, 9], faceSetSizes:[1, 2], edges:['edge-3']};
  assert.deepEqual(withoutEntries(numeric, [['faces', 'face-9']]), {faces:[1, 7], faceSetSizes:[1, 1], edges:['edge-3']});
  // Every chip in turn leaves nothing, and no sizes behind.
  let left = targets;
  for (const chip of picksOf(manifest, features, targets, null)) left = withoutEntries(left, chip.entries);
  assert.deepEqual(left, {});
});

test('the editor reads, edits and removes the host sets', () => {
  const targets = {faces:[3, 4, 5, 6], faceSetSizes:[1, 3], chains:[{edges:['edge-2'], closed:true}]};
  const items = itemsOf(targets, null);
  assert.deepEqual(items.faceSets, [[3], [4, 5, 6]]);
  assert.deepEqual(itemsOf({...targets, faceSetSizes:[1, 2]}, null).faceSets, [[3, 4, 5, 6]]);
  // Picks may name faces another way: they are the host's faces.
  let draft = startDraft(items, 'faces', 1);
  assert.equal(pickFaces(draft, ['face-3'], heldFaces(items, draft)), null);
  draft = pickFaces(draft, ['face-5'], heldFaces(items, draft));
  assert.deepEqual(draft.faces, [4, 6]);
  draft = pickFaces(draft, ['face-10'], heldFaces(items, draft));
  const out = applyDraft(targets, items, draft);
  assert.deepEqual(out.targets, {faces:[3, 4, 6, 'face-10'], faceSetSizes:[1, 3], chains:targets.chains});
  // Durable: read back from the targets alone, the same sets.
  assert.deepEqual(itemsOf(out.targets, null).faceSets, [[3], [4, 6, 'face-10']]);
  assert.deepEqual(Object.keys(out), ['targets']);
  // Removing a set leaves the other exactly, and no sizes for one set.
  assert.deepEqual(removeRow(out.targets, itemsOf(out.targets, null), {kind:'faces', index:1}).targets, {faces:[3], chains:targets.chains});
  // Lost faces are found whatever the spelling of the model's list.
  assert.deepEqual(rowsOf(items, {faces:new Set(['face-3', 'face-4'])}).map((r) => r.missing), [0, 2, 0]);
});

test('an edit made elsewhere reads back as the sets that remain', () => {
  const targets = {faces:['face-1', 'face-2', 'face-9'], faceSetSizes:[2, 1]};
  const after = withoutEntries(targets, [['faces', 'face-2']]);
  assert.deepEqual(itemsOf(after, null).faceSets, [['face-1'], ['face-9']]);
  const grown = keepFaceSets(after, {...after, faces:[...after.faces, 'face-7']});
  assert.deepEqual(itemsOf(grown, null).faceSets, [['face-1'], ['face-9'], ['face-7']]);
});
