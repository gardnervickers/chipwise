// The Cut list's chips: every pick can be taken away by its chip, the last
// one included, whether the plan could use it or not.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { withoutEntries } from '../contracts/picks.js';
import { cutChips } from '../src/lib/cuts.ts';

const manifest = new Manifest({
  featureKinds: [
    {id:'face', label:'Face', address:'faces'},
    {id:'pocket', label:'Pocket', address:'features', dimensions:'{depth} deep'},
    {id:'hole', label:'Hole', address:'features', dimensions:'Ø{dia}'},
  ],
});
const features = [
  {id:'face-1', kind:'face', faces:['face-1']},
  {id:'face-9', kind:'face', faces:['face-9'], name:'Planar face at Z-1'},
  {id:'pocket:1.2', kind:'pocket', faces:['face-1', 'face-2'], depth:4},
  {id:'hole:7', kind:'hole', faces:['face-7'], dia:6},
  {id:'hole:8', kind:'hole', faces:['face-8'], dia:6},
];

test('the chip of a lone pick the plan refused clears the targets', () => {
  const targets = {features:['pocket:1.2']};
  const [chip, ...rest] = cutChips(manifest, targets, features, null);
  assert.equal(rest.length, 0);
  assert.equal(chip.name, 'Pocket 4 deep');
  assert.deepEqual(withoutEntries(targets, chip.entries), {});
});

test('each chip takes away exactly its own picks, holes of one size together', () => {
  const targets = {features:['pocket:1.2', 'hole:7', 'hole:8'], faces:['face-9']};
  const chips = cutChips(manifest, targets, features, null);
  assert.deepEqual(chips.map((c) => c.name).sort(), ['Hole Ø6 ×2', 'Planar face at Z-1', 'Pocket 4 deep']);
  let left = targets;
  for (const chip of chips) left = withoutEntries(left, chip.entries);
  assert.deepEqual(left, {});
  const holes = chips.find((c) => c.base === 'Hole Ø6');
  assert.deepEqual(withoutEntries(targets, holes.entries), {features:['pocket:1.2'], faces:['face-9']});
});
