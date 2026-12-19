import assert from 'node:assert/strict';
import test from 'node:test';
import { changeGroupOverride, groupAtFace, groupKey, groupValue, hasDuplicateGroup, matchesGroupRow, selectableFaces, surfaceKey } from '../src/lib/geometryGroups.ts';

test('turning off machining over openings stays explicit through reorder and resets to inheritance', () => {
  const field = 'machineOverOpenings';
  const machine = {selector:{faces:[1, 2]}, role:'machine', params:{}};
  const other = {selector:{faces:[3]}, role:'machine', params:{[field]:true}};
  const avoid = {selector:{faces:[4]}, role:'avoid', params:{additionalClearance:0}};
  const rows = [machine, other, avoid];
  const pinned = changeGroupOverride(rows, machine, 0, field, false, true);
  assert.deepEqual(pinned, [{...machine, params:{[field]:false}}, other, avoid]);
  assert.deepEqual(rows, [machine, other, avoid]);
  assert.equal(groupValue({params:pinned[0].params, inherited:{[field]:true}}, field), false);
  const reordered = [pinned[1], pinned[0], pinned[2]];
  assert.equal(changeGroupOverride(reordered, machine, 0, field, null, true), null);
  assert.deepEqual(changeGroupOverride(reordered, machine, 1, field, null, true), [other, machine, avoid]);
  assert.equal(groupValue({params:machine.params, inherited:{[field]:true}}, field), true);
  assert.equal(groupValue({params:machine.params, inherited:{[field]:false}}, field), false);
});

test('an allowance edit affects only one field of the selected feature', () => {
  const floor = {faces:[2, 1]};
  const wall = {faces:[3]};
  const initial = [
    {selector:floor, params:{leaveWalls:0.15}},
    {selector:wall, params:{leaveFloors:1.4}},
  ];
  const pinned = changeGroupOverride(initial, {selector:{faces:[1, 2]}}, 0, 'leaveFloors', 0, false);
  assert.deepEqual(pinned, [
    {selector:floor, params:{leaveWalls:0.15, leaveFloors:0}},
    {selector:wall, params:{leaveFloors:1.4}},
  ]);
  assert.equal(initial[0].params.leaveFloors, undefined);
  assert.deepEqual(changeGroupOverride(pinned, {selector:floor}, 0, 'leaveFloors', null, false), initial);
  assert.deepEqual(changeGroupOverride(initial, {selector:floor}, 0, 'leaveWalls', null, false), initial.slice(1));
  assert.deepEqual(changeGroupOverride(initial.slice(1), {selector:wall}, 0, 'leaveFloors', null, false), []);
  assert.deepEqual(changeGroupOverride([], {selector:wall}, null, 'leaveFloors', 1.4, false), initial.slice(1));
});

test('a viewport hit identifies one whole feature by face regardless of face spelling or order', () => {
  const floor = {selector:{faces:[1, 2]}, label:'Floor'};
  const wall = {selector:{faces:[3, 4]}, label:'Wall'};
  const groups = [floor, wall];
  assert.equal(groupKey(floor.selector), groupKey({faces:[2, 1]}));
  assert.equal(groupAtFace(groups, 'face-2'), floor);
  assert.equal(groupAtFace(groups, 3), wall);
  assert.equal(groupAtFace(groups, 5), null);
  assert.equal(groupAtFace(groups, null), null);
  assert.equal(groupAtFace([...groups, {selector:{faces:[2, 6]}}], 2), null);
});

test('the effective allowance uses the resolved total from the current operation', () => {
  const group = {params:{additionalAxialStock:0.5}, inherited:{additionalAxialStock:0.3},
    overrides:{additionalAxialStock:0.2}};
  assert.equal(groupValue(group, 'additionalAxialStock'), 0.5);
  assert.equal(groupValue({...group, params:{additionalAxialStock:0}}, 'additionalAxialStock'), 0);
});

test('viewport inspection chooses the last authored group for an overlapping face', () => {
  const suggestion = {selector:{faces:[1, 2, 3]}, order:null};
  const early = {selector:{faces:[2, 3]}, order:0};
  const winner = {selector:{faces:[2]}, order:1};
  assert.equal(groupAtFace([suggestion, winner, early], 2), winner);
  assert.equal(groupAtFace([suggestion, winner, early], 3), early);
  assert.equal(groupAtFace([suggestion, winner, early], 1), suggestion);
});

test('surface clearance inheritance preserves the role and chosen faces', () => {
  const machine = {selector:{faces:[2, 3]}, role:'machine', params:{}};
  const avoid = {selector:{faces:[3, 2]}, role:'avoid', params:{additionalClearance:-0.1}};
  const saved = [machine, avoid];
  assert.deepEqual(changeGroupOverride(saved, avoid, 1, 'additionalClearance', null, true),
    [machine, {...avoid, params:{}}]);
  assert.equal(changeGroupOverride(saved, avoid, 0, 'additionalClearance', 0, true), null);
  assert.equal(changeGroupOverride(saved, avoid, null, 'additionalClearance', 0, true), null);
  assert.notEqual(surfaceKey(machine), surfaceKey(avoid));
  assert.equal(hasDuplicateGroup([machine], avoid, undefined), false);
  assert.equal(hasDuplicateGroup(saved, avoid, undefined), true);
  assert.equal(hasDuplicateGroup(saved, avoid, {...avoid}), false);
});

test('native readback never substitutes an inferred or different action for an authored row', () => {
  const authored = {selector:{faces:[3, 2]}, role:'avoid', params:{}};
  const resolved = {selector:{faces:['face-2', 3]}, role:'avoid', order:1};
  assert.equal(matchesGroupRow(resolved, authored, 1), true);
  assert.equal(matchesGroupRow({...resolved, order:null}, authored, 1), false);
  assert.equal(matchesGroupRow({...resolved, role:'machine'}, authored, 1), false);
  assert.equal(matchesGroupRow(resolved, authored, 0), false);
  assert.equal(matchesGroupRow({...resolved, selector:{faces:[2]}}, authored, 1), false);
  assert.deepEqual(selectableFaces([3, 'face-002'], ['face-2', 3, 4]), [3, 'face-2']);
  assert.equal(selectableFaces([2, 5], ['face-2', 3, 4]), null);
});

test('editing a resolved floor or exclusion saves only the authored assignment', () => {
  for (const [role, field] of [['machine','additionalAxialStock'], ['avoid','additionalClearance']]) {
    const selector = {faces:[5,9]};
    const resolved = {selector, role, order:null, label:'Surface', inherited:{[field]:1}, overrides:{}, params:{[field]:1}};
    assert.deepEqual(changeGroupOverride([], resolved, null, field, 0, true),
      [{selector, role, params:{[field]:0}}]);
  }
});
