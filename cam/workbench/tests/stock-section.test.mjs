import assert from 'node:assert/strict';
import test from 'node:test';
import { moveWindow, openingSpan, raster } from '../src/lib/stockSection.ts';

const w = {job:'A', rev:4, setup:'right', center:[10,20,-5], span:4, plane:'XZ', clock:7.5};
const reply = { ...w, size:2, source:'planned', pitchMm:[.02, .01, .02], pixels:btoa('\x01\x00\x00\x01') };

test('the opening window includes the cutter and context within the supported range', () => {
  assert.equal(openingSpan(10), 20);
  assert.equal(openingSpan(0.8), 4);
  assert.equal(openingSpan(75), 100);
  assert.equal(openingSpan(undefined), 4);
});

test('only empty sections get a label, keeping a missing model interior distinct from open space', () => {
  const label = (...samples) => raster(w, {...reply, pixels:btoa(String.fromCharCode(...samples))}).emptyLabel;
  assert.equal(label(0,0,0,0), 'Air in this section');
  assert.equal(label(2,2,2,2), 'Model only in this section');
  assert.equal(label(0,0,1,0), null);
  assert.equal(label(4,4,4,4), null);
  assert.equal(label(0,2,2,0), null);
});

test('stock section maps pixel positions to the chosen work plane and preserves the zoom anchor', () => {
  for (const [plane, expected] of [['XY',[9,21,-5]], ['XZ',[9,20,-4]], ['YZ',[10,19,-4]]]) {
    const original = {...w, plane};
    assert.deepEqual(moveWindow(original,.25,.25).center, expected);
    const zoom = moveWindow(original,.25,.25,.5);
    assert.equal(zoom.span, 2);
    assert.deepEqual(moveWindow(zoom,.25,.25).center, expected);
    assert.deepEqual(moveWindow({...zoom, span:.1},.95,.1,.5).center, zoom.center);
    assert.deepEqual(moveWindow({...zoom, span:100},.95,.1,2).center, zoom.center);
    assert.deepEqual(original.center, [10,20,-5]);
  }
});

test('the display walks upward in the setup, preserving stock outside the target and unknown parity', () => {
  const image = raster(w, reply);
  const rgba = (k) => Array.from(image.data.slice(4*k, 4*k+4));
  assert.deepEqual(rgba(0),rgba(3));
  assert.deepEqual(rgba(1),rgba(2));
  assert.ok(rgba(1)[0] > rgba(0)[0]); // bottom left and top right hold material
  assert.equal(image.uncertain,false);
  assert.equal(raster(w,{...reply, pixels:btoa('\x00\x02\x03\x04')}).uncertain,true);
});

test('stock sections refuse stale motion and unrelated windows or malformed pixels', () => {
  for (const partial of [
    {rev:3}, {setup:'top'}, {clock:7.51}, {source:'posted'}, {plane:'XY'}, {span:3},
    {center:[10,20,-5.01]}, {center:[]}, {size:0}, {size:2.5}, {size:4096},
    {pitchMm:[.1,.1,0]}, {pitchMm:[.1,.1]}, {pixels:''},
    {pixels:btoa('\x00\x01\x02\x06')}, {pixels:btoa('12345')},
  ]) assert.throws(() => raster(w,{...reply,...partial}));
});

test('only the requested removal is highlighted and model edges survive the overlay', () => {
  const q = {...w, op:'wall'};
  const samples = {...reply, op:'wall', wholeCutMm3:12, pixels:btoa('\x08\x03\x00\x01')};
  const off = raster(w, {...reply, pixels:btoa('\x00\x03\x00\x01')});
  const on = raster(q, samples);
  assert.equal(off.sliceMm2, 0);
  assert.equal(off.wholeCutMm3, null);
  assert.equal(on.sliceMm2, 4);
  assert.equal(on.wholeCutMm3, 12);
  assert.notDeepEqual(on.data.slice(8,12), off.data.slice(8,12));
  assert.deepEqual(on.data.slice(12), off.data.slice(12));
  assert.deepEqual(on.data.slice(0,8), off.data.slice(0,8));
  assert.throws(() => raster(w, samples));
  assert.throws(() => raster(q, {...samples, op:'floor'}));
  assert.throws(() => raster(q, {...samples, pixels:btoa('\x09\x03\x00\x01')}));
  assert.throws(() => raster(w, {...samples, op:null, wholeCutMm3:null}));
  assert.throws(() => raster(q, {...samples, wholeCutMm3:-1}));
});
