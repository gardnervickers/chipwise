// A toolpath made again shows its new path at once: replacing the path in
// focus keeps it in focus and drawn.
import assert from 'node:assert/strict';
import test from 'node:test';

import { PathLayer } from '../view/paths.js';

const path = (id, n) => ({id, positions:new Float32Array(Array.from({length:n * 6}, (_, i) => i)), kinds:Array(n).fill('feed'), motions:[{segments:n, feed:1000, move:'feed'}]});

test('a replaced path in focus is drawn straight away', () => {
  const layer = new PathLayer();
  layer.put(path('op', 3));
  layer.focus('op', null);
  layer.put(path('op', 5));
  const op = layer.ops.get('op');
  assert.equal(layer.focused, 'op');
  assert.equal(op.base.visible, true);
  assert.equal(op.bold.geometry.drawRange.count, 10);
});

test('a replaced path out of focus stays hidden', () => {
  const layer = new PathLayer();
  layer.put(path('a', 2));
  layer.put(path('b', 2));
  layer.focus('a', null);
  layer.put(path('b', 4));
  assert.equal(layer.ops.get('b').base.visible, false);
});
