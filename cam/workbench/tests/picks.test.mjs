// A toolpath's picks: one per thing clicked, whatever list holds it.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { facesTake } from '../contracts/proposals.js';
import { alongAxis, entriesOf, entryWords, pickAt, picksOf, withoutEntries } from '../contracts/picks.js';

const manifest = new Manifest({
  featureKinds: [
    {id:'face', label:'Face', address:'faces'},
    {id:'pocket', label:'Pocket', address:'features'},
    {id:'hole', label:'Hole', address:'features', dimensions:'Ø{dia}'},
  ],
});
const features = [
  {id:'face-1', kind:'face', faces:['face-1']},
  {id:'face-2', kind:'face', faces:['face-2']},
  {id:'face-9', kind:'face', faces:['face-9']},
  {id:'pocket:1.2', kind:'pocket', faces:['face-1', 'face-2']},
  {id:'hole:7', kind:'hole', faces:['face-7'], dia:6, axis:[0, 0, -1]},
];

test('a floor picked as a face and inside a pocket is one pick, and a click on it takes both off', () => {
  const targets = {features:['pocket:1.2'], faces:['face-1']};
  const picks = picksOf(manifest, features, targets);
  assert.equal(picks.length, 1);
  const hit = pickAt(picks, features[0]);
  assert.deepEqual(withoutEntries(targets, hit.entries), {});
});

test('separate faces stay separate picks, and an unpicked face is not one of them', () => {
  const picks = picksOf(manifest, features, {faces:['face-1', 'face-9']});
  assert.equal(picks.length, 2);
  assert.equal(pickAt(picks, features[1]), null);
});

test("a chip's × carries exactly its entries", () => {
  const targets = {features:['hole:7'], faces:['face-9']};
  const [hole] = picksOf(manifest, features, targets).filter((p) => p.feature?.kind === 'hole');
  const words = entryWords(hole.entries);
  assert.equal(words, 'features:hole:7');
  assert.deepEqual(withoutEntries(targets, entriesOf(words)), {faces:['face-9']});
});

test('a hole is along the tool either way round, and not when tilted 30°', () => {
  assert.equal(alongAxis(features[4], [0, 0, 1]), true);
  const s = Math.sin(Math.PI / 6), c = Math.cos(Math.PI / 6);
  assert.equal(alongAxis(features[4], [0, -s, c]), false);
  assert.equal(alongAxis({dia:5}, [0, -s, c]), true);
});

test('a floor pick list refuses a wall, and a wall finish a floor', () => {
  const wall = {looks:'upright', shape:'plane'}, floor = {looks:'up', shape:'plane'}, bore = {looks:'curved', shape:'cylinder'};
  assert.equal(facesTake(['planarUp', 'boreWall'], wall), false);
  assert.equal(facesTake(['planarUp', 'boreWall'], floor), true);
  assert.equal(facesTake(['planarUp', 'boreWall'], bore), true);
  assert.equal(facesTake(['wall'], floor), false);
  assert.equal(facesTake(['upwardSurface'], {looks:'down'}), false);
  assert.equal(facesTake(['surface'], wall), true);
});

test('a face click trims a grouped region and the chip still removes the whole region', () => {
  const faces = Array.from({length:8}, (_, i) => `face-${i + 1}`);
  const targets = {faces};
  const picks = picksOf(manifest, features, targets, {region:() => ({faces})});
  assert.equal(picks.length, 1);
  assert.deepEqual(withoutEntries(targets, pickAt(picks, features[0]).entries), {faces:faces.slice(1)});
  assert.deepEqual(withoutEntries(targets, pickAt(picks, {faces}).entries), {});
  assert.deepEqual(withoutEntries(targets, picks[0].entries), {});
});
