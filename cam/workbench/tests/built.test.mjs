// A toolpath made while its plan is still being made carries its new time
// and notes, so the open toolpath's pane can show them before the plan lands.
import assert from 'node:assert/strict';
import test from 'node:test';

import { decodeToolpaths } from '../src/api.ts';

const segments = Buffer.from(new Float32Array([0, 0, 5, 10, 0, 5]).buffer).toString('base64');

test('a made toolpath brings its notes along with its path', () => {
  const errors = [{code:'collision', text:'Holder hits the part.'}];
  const [op] = decodeToolpaths({ops:[{id:'a', segments, kinds:['feed'], playbackTime:12.5, time:20, errors}]});
  assert.deepEqual([...op.positions], [0, 0, 5, 10, 0, 5]);
  assert.deepEqual(op.result, {playbackTime:12.5, time:20, errors});
});

test('a refused edit has no path, only why', () => {
  const refusal = {code:'no_entry', stage:'linking', title:'No admissible entry reaches this piece.', detail:'', actions:[]};
  const errors = [{text:refusal.title}];
  const [op] = decodeToolpaths({ops:[{id:'a', refused:true, refusal, errors}]});
  assert.equal(op.positions.length, 0);
  assert.deepEqual(op.result, {errors, refused:true, refusal});
});

test('a published toolpath has nothing of its own to add', () => {
  const [op] = decodeToolpaths({ops:[{id:'a', segments, kinds:['feed']}]});
  assert.deepEqual(op.result, {});
});
