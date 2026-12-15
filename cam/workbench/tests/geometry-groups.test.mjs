import assert from 'node:assert/strict';
import test from 'node:test';
import { changeGroupOverride, groupAtFace, groupKey, groupValue, pendingGroupLabels } from '../src/lib/geometryGroups.ts';

test('an allowance edit affects only one field of the selected feature', () => {
  const floor = {faces:[2, 1]};
  const wall = {faces:[3]};
  const initial = [
    {selector:floor, params:{leaveWalls:0.15}},
    {selector:wall, params:{leaveFloors:1.4}},
  ];
  const pinned = changeGroupOverride(initial, {faces:[1, 2]}, 'leaveFloors', 0);
  assert.deepEqual(pinned, [
    {selector:floor, params:{leaveWalls:0.15, leaveFloors:0}},
    {selector:wall, params:{leaveFloors:1.4}},
  ]);
  assert.equal(initial[0].params.leaveFloors, undefined);
  assert.deepEqual(changeGroupOverride(pinned, floor, 'leaveFloors', null), initial);
  assert.deepEqual(changeGroupOverride(initial, floor, 'leaveWalls', null), initial.slice(1));
  assert.deepEqual(changeGroupOverride(initial.slice(1), wall, 'leaveFloors', null), []);
  assert.deepEqual(changeGroupOverride([], wall, 'leaveFloors', 1.4), initial.slice(1));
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

test('pending labels belong to exactly the accepted job, revision and operation', () => {
  const labels = [{selector:{faces:[3]}, label:'Pocket walls to Z-12 mm'}];
  const pending = {jobId:'preview', rev:3, op:'walls', labels};
  const job = {jobId:'preview', rev:3, planning:true};
  assert.deepEqual(pendingGroupLabels(pending, job, 'walls'), labels);
  assert.deepEqual(pendingGroupLabels(pending, job, 'floors'), []);
  assert.deepEqual(pendingGroupLabels(pending, {...job, jobId:'base'}, 'walls'), []);
  assert.deepEqual(pendingGroupLabels(pending, {...job, rev:4}, 'walls'), []);
  assert.deepEqual(pendingGroupLabels(pending, {...job, planning:false}, 'walls'), []);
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
