import assert from 'node:assert/strict';
import test from 'node:test';
import { snapTab, tabPositions, tabPreview } from '../tabs.js';

const contour = {loops:[[[0,0],[40,0,Math.SQRT2-1],[42,2],[42,22],[0,22]]]};
const op = {
  tabContour:contour,
  params:{holdingTabs:{value:true},tabCount:{value:5},tabWidth:{value:3}},
};

test('pending automatic tabs stay on long straight stretches away from junctions',() => {
  const centers = tabPreview({...op,tabPreviewPending:true},undefined,6);
  assert.equal(centers.length,5);
  assert.ok(centers.every(([x,y]) => (y === 0 && x >= 6 && x <= 34) ||
    (x === 42 && y >= 8 && y <= 16) || (y === 22 && x >= 6 && x <= 36) ||
    (x === 0 && y >= 6 && y <= 16)));
  assert.deepEqual(tabPreview({...op,tabPreviewPending:true},undefined,100),[]);
});

test('typed positions snap to an exact arc and completed plans use native centers',() => {
  const point = snapTab(contour,[42,0]);
  assert.ok(Math.hypot(point[0]-40-Math.SQRT2,point[1]-2+Math.SQRT2) < 1e-9);
  const typed = {...op,params:{...op.params,tabPlacement:{value:'typed'},tabPositions:{value:[[42,0]]}}};
  assert.deepEqual(tabPreview(typed),[point]);
  const native = {...typed,tabPreview:[point]};
  assert.equal(tabPositions(native),native.tabPreview);
  assert.equal(tabPreview(native),native.tabPreview);
  assert.deepEqual(tabPreview({...op,tabPreview:null},undefined,6),[]);
});
