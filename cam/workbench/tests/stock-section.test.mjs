import assert from 'node:assert/strict';
import test from 'node:test';
import { displayRegionCoordinate, displayRegionEdges, gridMm, gridPitch, moveWindow, openingSpan, raster, regionBounds, regionEdges, regionReading, sectionPosition, stockReadout, stockSectionError, surfaceReading } from '../src/lib/stockSection.ts';

const w = {job:'A', rev:4, setup:'right', center:[10,20,-5], span:4, plane:'XZ', clock:7.5};
const reply = { ...w, size:2, source:'planned', pitchMm:[.02, .01, .02], pixels:btoa('\x01\x00\x00\x01') };

test('surface estimates respect both sampling and mesh scale, and refuse another point or clock', () => {
  const q = {job:'A', rev:4, setup:'right', point:[10,20,-5], normal:[0,-.6,.8], reach:1, clock:7.5};
  const estimate = {...q, source:'planned', pitchMm:[.015,.016,.015], sampleMm:1/256,
    meshDeflectionMm:.02, state:'estimated', thicknessMm:.188};
  assert.equal(surfaceReading(q, estimate).text, '≈0.19 mm stock estimate');
  assert.equal(surfaceReading(q, {...estimate, meshDeflectionMm:.1}).text, '≈0.2 mm stock estimate');
  const thin = surfaceReading(q, {...estimate, thicknessMm:.019});
  assert.equal(thin.nearGrid, true);
  assert.equal(thin.text, 'Thin stock detected');
  assert.equal(surfaceReading(q, {...estimate, state:'none_detected', thicknessMm:null}).text,
    'No attached excess detected');
  assert.equal(surfaceReading(q, {...estimate, state:'at_limit', thicknessMm:null}).text,
    'Stock reaches the 1 mm sample limit');
  assert.equal(surfaceReading(q, {...estimate, state:'unresolved_surface', pitchMm:null,
    sampleMm:null, thicknessMm:null}).grid, null);
  for (const mismatch of [{point:[10,20,-6]}, {normal:[0,.6,-.8]}, {clock:7.6}, {source:'verified'}]) {
    assert.throws(() => surfaceReading(q, {...estimate, ...mismatch}), /does not match/);
  }
});

test('a thin stock estimate stays distinct from zero detected excess and missing data', () => {
  const coarse = gridPitch([.4141, .4, .41]);
  const local = gridPitch([.188, .185, .184]);
  assert.equal(gridMm(coarse), '0.4141 mm');
  assert.equal(gridMm(local), '0.188 mm');
  assert.deepEqual(stockReadout(0, coarse), {text:'No excess detected on the 0.4141 mm grid', nearGrid:false});
  assert.deepEqual(stockReadout(0, null), {text:'No excess detected in the sample', nearGrid:false});
  assert.equal(stockReadout(null, coarse), null);
  assert.deepEqual(stockReadout(.037, coarse), {text:'<0.1 mm stock estimate', nearGrid:true});
  assert.deepEqual(stockReadout(.4141, coarse), {text:'≈0.4 mm stock estimate', nearGrid:true});
  assert.deepEqual(stockReadout(.4142, coarse), {text:'≈0.4 mm stock estimate', nearGrid:true});
  assert.deepEqual(stockReadout(.46, coarse), {text:'≈0.5 mm stock estimate', nearGrid:false});
  assert.deepEqual(stockReadout(.2, local), {text:'≈0.2 mm stock estimate', nearGrid:false});
  assert.deepEqual(stockReadout(1.84, coarse), {text:'≈1.8 mm stock estimate', nearGrid:false});
  assert.equal(gridPitch([.4141, 0, .41]), null);
  assert.equal(stockReadout(.037, null).text, 'Stock sampled here');
  assert.equal(stockReadout(NaN, coarse), null);
});

test('a permanent thin-stock sample reports presence without estimating thickness', () => {
  for (const pitch of [null, .34, .127]) {
    assert.deepEqual(stockReadout('thin', pitch), {text:'Thin stock detected · thickness unresolved', nearGrid:false});
  }
});

test('section errors retain their diagnostics and suggest retries relevant to the request', () => {
  const sweep = 'Stock inspection exceeds the local sweep budget for ray work';
  assert.equal(stockSectionError('Simulation unavailable: ' + sweep, w),
    'Stock section unavailable. ' + sweep +
    '. Try a wider section, a different section position or an earlier playhead position.');
  const moves = 'Stock inspection exceeds the playback move budget at this time';
  assert.equal(stockSectionError(moves, w), 'Stock section unavailable. ' + moves + '. Try an earlier playhead position.');
  const subdivision = 'Stock inspection could not subdivide this motion within its budget: Line 2628 exceeds the sweep subdivision limit or has invalid sampling inputs';
  assert.equal(stockSectionError('Simulation unavailable: ' + subdivision, {...w, span:100, clock:0}),
    'Stock section unavailable. ' + subdivision + '.');
  const unknown = 'Simulation unavailable: The original blank could not be loaded';
  assert.equal(stockSectionError(unknown, w), unknown);
  assert.equal(stockSectionError('Section does not match this playback.', w), 'Section does not match this playback.');
});

test('the opening window includes the cutter and context within the supported range', () => {
  assert.equal(openingSpan(10), 20);
  assert.equal(openingSpan(0.8), 4);
  assert.equal(openingSpan(75), 100);
  assert.equal(openingSpan(undefined), 4);
});

test('only empty sections get a label, keeping a missing model interior distinct from open space', () => {
  const label = (...samples) => raster(w, {...reply, pixels:btoa(String.fromCharCode(...samples))}).emptyLabel;
  assert.equal(label(0,0,0,0), 'Only air sampled');
  assert.equal(label(2,2,2,2), 'Only model sampled');
  assert.equal(label(0,0,1,0), null);
  assert.equal(label(4,4,4,4), null);
  assert.equal(label(0,2,2,0), null);
});

test('the selected rectangle follows each oriented section at its exact datum', () => {
  for (const [plane,min,max] of [
    ['XY',[9,18.5,-5],[10.5,21,-5]],
    ['XZ',[9,20,-6.5],[10.5,20,-4]],
    ['YZ',[10,19,-6.5],[10,20.5,-4]],
  ]) {
    const window = {...w, plane};
    const edges = regionEdges(window, [.625,.875], [.25,.25]);
    assert.deepEqual(regionBounds(window, edges.map(String)), {min,max});
    assert.deepEqual(sectionPosition(window, min), [.25,.875]);
    assert.deepEqual(sectionPosition(window, max), [.625,.25]);
  }
});

test('region coordinates stay within the section without rounding, clipping or reordering', () => {
  const window = {...w, center:[10,20.123456789,-5]};
  assert.deepEqual(regionBounds(window, ['8','12','-7','-3']), {
    min:[8,20.123456789,-7], max:[12,20.123456789,-3],
  });
  for (const fields of [
    ['7.999999','12','-7','-3'], ['8','12','-7','-2.99'],
    ['10','9','-7','-3'], ['8','8','-7','-3'], ['8','12',' -7 ',' '], ['8','12','-7','Infinity'],
  ]) assert.equal(regionBounds(window, fields), null);
});

test('region display shortens drawn coordinates while keeping narrow intervals distinguishable', () => {
  assert.equal(displayRegionCoordinate(21.608999999999995), '21.609');
  assert.equal(displayRegionCoordinate(-0.0000000045612), '-4.561e-9');
  assert.deepEqual(displayRegionEdges([2.5100000000000002,4.49,1,1.000000000000001]),
    ['2.51','4.49','1','1.000000000000001']);
});

test('whole-region readings require the exact playback and selection with valid evidence', () => {
  const q = {job:w.job, rev:w.rev, setup:w.setup, clock:w.clock, min:[9,20,-6.5], max:[10.5,20,-4]};
  const response = {...q, source:'planned', status:'material', reason:'interiorPoint', witness:[10,20,-6]};
  assert.deepEqual(regionReading(q, response), {status:'material', reason:'interiorPoint', witness:[10,20,-6]});
  assert.equal(regionReading(q, {...response, status:'clear', reason:'covered', witness:null}).status, 'clear');
  for (const reason of ['history','motion','boundary','budget']) {
    assert.deepEqual(regionReading(q, {...response, status:'unresolved', reason, witness:null}),
      {status:'unresolved', reason, witness:null});
  }
  for (const reason of ['constructor','toString','other', ['budget']]) {
    assert.throws(() => regionReading(q, {...response, status:'unresolved', reason, witness:null}));
  }
  for (const patch of [
    {rev:3}, {setup:'top'}, {clock:7.500000000000001}, {source:'posted'},
    {min:[9.000000000000002,20,-6.5]}, {max:[10.5,20,-3.9]}, {witness:null},
    {witness:[10,20.000001,-6]}, {witness:[11,20,-6]}, {status:'clear'}, {reason:'boundary'},
  ]) assert.throws(() => regionReading(q, {...response,...patch}));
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
