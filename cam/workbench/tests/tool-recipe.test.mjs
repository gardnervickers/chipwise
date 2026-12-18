import test from 'node:test';
import assert from 'node:assert/strict';
import { recipeValue, toolRecipeRows } from '../src/lib/toolRecipe.ts';

const field = (key, label, unit, fromToolRecipe = true) => ({key, label, unit, fromToolRecipe});
const recipe = value => ({value, source:'recipe'});
const override = value => ({value, source:'override'});
const displayed = (fields, values, previous) => toolRecipeRows(fields, values, previous)
  .map(row => [row.label, recipeValue(row), row.source]);

test('wrapped pocket reports the resolved inherited increments and retained explicit feeds', () => {
  const fields = [
    field('rpm', 'Spindle', 'rpm'), field('feed', 'Cutting', 'mm/min'),
    field('stepdown', 'Max stepdown', 'mm'), field('stepover', 'Stepover', 'mm'),
  ];
  const previous = {rpm:override(9000), feed:override(500), stepdown:recipe(2), stepover:recipe(0.6)};
  const selected = {...previous, stepdown:recipe(4), stepover:recipe(1.2)};
  assert.deepEqual(displayed(fields, selected, previous), [
    ['Spindle', '9000 rpm', 'Kept override'], ['Cutting', '500 mm/min', 'Kept override'],
    ['Max stepdown', '2 → 4 mm', 'Recipe'], ['Stepover', '0.6 → 1.2 mm', 'Recipe'],
  ]);
  const edited = {...selected, stepdown:override(3)};
  assert.deepEqual(displayed(fields, edited, previous)[2], ['Max stepdown', '3 mm', 'Override']);
  assert.deepEqual(displayed(fields, previous)[2], ['Max stepdown', '2 mm', 'Recipe']);
  assert.deepEqual(displayed(fields, selected)[0], ['Spindle', '9000 rpm', 'Override']);
});

test('review follows operation presentation, ignoring absent, unresolved, invalid and unrelated values', () => {
  const fields = [
    field('roughingStepdown', 'Roughing stepdown limit', 'mm'),
    field('roughingStepover', 'Roughing stepover limit', 'mm'),
    field('roughingFeed', 'Roughing feed', 'mm/min'),
    field('feed', 'Thread feed', 'mm/min', false),
    field('plunge', 'Plunge', 'mm/min'),
  ];
  const previous = {roughingStepdown:recipe(1.0001), roughingStepover:recipe(0.5)};
  const selected = {roughingStepdown:recipe(1.0002), roughingStepover:{...recipe(-1), valid:false},
    feed:override(250), plunge:{...recipe(15), awaitingInitialValue:true}, stepdown:recipe(1)};
  assert.deepEqual(displayed(fields, selected, previous), [
    ['Roughing stepdown limit', '1.0001 → 1.0002 mm', 'Recipe'],
  ]);
  assert.deepEqual(displayed(fields, {}), []);
});
