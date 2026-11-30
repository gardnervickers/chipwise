import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import { test } from 'node:test';

const threeURL = new URL('../../web-next/vendor/three.module.min.js', import.meta.url).href;
registerHooks({ resolve(name, ctx, next) {
  if (name === 'three') return next(threeURL, ctx);
  if (name === '../vendor/GLTFLoader.js') return next(new URL('GLTFLoader.js', threeURL).href, ctx);
  return next(name, ctx);
} });
const THREE = await import(threeURL);
const { View } = await import('../js/view3d.js');

test('a proposed path is independent of the installed paths and its peak is in work coordinates', () => {
  const view = Object.create(View.prototype);
  view.layer = Object.fromEntries(['roughing', 'paths', 'part', 'highlight', 'sim', 'tool', 'stock'].map(
    name => [name, new THREE.Group()]));
  view.theme = { accent: '#2867ce', warn: '#db732e' };
  view.pathObjects = [];
  view.radius = 30;
  view.restyle({ mode: 'plan', selected: 'rough' });
  const preview = { segments: [[0, 1, -2, 5, 1, -2], [50, 3, -4, 55, 3, -4]], partial: true };
  view.setRoughingPreview(preview, [50, 3, -4]);
  assert.equal(view.layer.paths.visible, false);
  assert.equal(view.previewCut.geometry.attributes.position.count, 4);
  assert.equal(view.previewCut.type, 'LineSegments');
  assert.deepEqual(view.previewPeak.position.toArray(), [50, 3, -4]);
  view.setRoughingPreview({ ...preview, feedMmMin: [80, 400] }, [50, 3, -4]);
  assert.equal(view.previewCut.material.vertexColors, true);
  view.setRoughingWitness([2, 0, -2]);
  assert.deepEqual(view.previewPeak.position.toArray(), [2, 0, -2]);
  view.setRoughingWitness();
  assert.deepEqual(view.previewPeak.position.toArray(), [50, 3, -4]);
  const colors = view.previewCut.geometry.attributes.color.array;
  assert.deepEqual(colors.slice(0, 3), colors.slice(3, 6));
  assert.notDeepEqual(colors.slice(0, 3), colors.slice(6, 9));
  view.restyle({ mode: 'sim', selected: 'rough' });
  assert.equal(view.layer.roughing.visible, false);
  assert.equal(view.layer.paths.visible, true);
  view.setRoughingPreview(null);
  view.restyle({ mode: 'plan', selected: 'rough' });
  assert.equal(view.layer.roughing.children.length, 0);
  assert.equal(view.layer.paths.visible, true);
});
