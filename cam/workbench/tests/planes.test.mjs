// Height levels and planes come from the heights readout, in its own chart.
import assert from 'node:assert/strict';
import test from 'node:test';

import { chartToModel, chamferGaps, cutGaps, firstCutGap, pathNotes, cutDepthComparison, depthLine, dragLevel, movedBottom, indexTurn, heightLevels, heightSurface, levelAt, levelText, planeCorners } from '../contracts/planes.js';

const block = {heights:[
  {key:'clearance', label:'Clearance', supported:true, references:[{value:'stockTop', label:'Stock top'}]},
  {key:'retract', label:'Retract', supported:true, references:[]},
  {key:'feed', label:'Feed', supported:true, references:[]},
  {key:'top', label:'Top', supported:false, references:[]},
  {key:'bottom', label:'Bottom', supported:true, references:[{value:'selection', label:'Selection'}]},
]};
// A flipped chart: x along model x, y along model -y, up along model -z, zero at model z -25.
const flipped = {originModel:[0, 0, -25], rotation:[[1, 0, 0], [0, -1, 0], [0, 0, -1]], min:[-50, -40], max:[50, 40]};

test('resolved heights and used motion remain separate, including a strategy rule without a target plane', () => {
  const readout = {clearance:{z:20}, feed:{defaultLabel:'Link approaches'},
    bottom:{defaultLabel:'Selected floors', limitZ:-20, limitLabel:'Fixture limit'},
    used:{clearance:{z:22}, feed:{z:2.5, high:4}, bottom:{z:-18}}};
  const rows = heightLevels(block, {clearance:{from:'stockTop', offset:15}}, readout);
  assert.deepEqual(rows.map((r) => r.key), ['clearance', 'retract', 'feed', 'bottom']);
  assert.equal(rows[0].z, 20);
  assert.equal(rows[0].source, 'Set by you · 15 above stock top');
  assert.equal(rows[1].z, null);
  assert.equal(levelText(rows[1]), '—');
  assert.equal(rows[2].z, null, 'observed feed levels do not define a target plane');
  assert.equal(levelText({z:rows[2].usedZ, high:rows[2].usedHigh}), '2.5 – 4');
  assert.equal(rows[3].source, 'Default · Selected floors');
  assert.equal(rows[3].usedZ, -18);
  assert.equal(rows[3].limitZ, -20);
  assert.equal(rows[3].limitLabel, 'Fixture limit');
  assert.equal(rows[3].color, '#ff9d7a', 'bottom keeps its colour though top is skipped');
});

test('levels and planes follow the chart axis, so a flipped setup measures down model z', () => {
  assert.deepEqual(chartToModel(flipped, [10, 5, 20]), [10, -5, -45]);
  assert.equal(levelAt(flipped, [3, 3, -45]), 20);
  const corners = planeCorners(flipped, 10);
  assert.equal(corners.length, 4);
  for (const c of corners) assert.equal(levelAt(flipped, c), 10);
  assert.ok(corners[1][0] > 50, 'planes reach past the stock');
});

test('a bottom the cuts do not reach says where they stop', () => {
  const readout = {bottom:{z:-24.5}, used:{bottom:{z:-22.95, how:'deepest cut'}}};
  const rows = heightLevels(block, {bottom:{from:'modelBottom', offset:-1}}, readout);
  assert.equal(rows.at(-1).z, -24.5);
  assert.equal(cutDepthComparison(readout), 'Deepest cut Z -22.95 · 1.55 mm above bottom');
  assert.equal(cutDepthComparison({bottom:{z:-5}, used:{bottom:{z:-4.8}}}), 'Deepest cut Z -4.8 · 0.2 mm above bottom');
  assert.equal(cutDepthComparison({bottom:{z:-9.8}, used:{bottom:{z:-9.75}}}), 'Deepest cut Z -9.75 · 0.05 mm above bottom');
  assert.equal(cutDepthComparison({chart:{surface:'cylinder'}, bottom:{z:12}, used:{bottom:{z:11.95}}}), 'Deepest cut R 11.95 · 0.05 mm inside bottom');
  assert.equal(cutDepthComparison({bottom:{z:-5}, used:{bottom:{z:-5.00001}}}), '');
  assert.equal(cutDepthComparison({bottom:{z:-5}}), '');
});

// A cut that turns the part: levels are radii from the rotary axis along model x.
const around = {surface:'cylinder', point:[-1, 0, 0], axis:[1, 0, 0], along:[0, 62]};

test('heights of a cut that turns the part are radii, drawn as cylinders about the rotary', () => {
  const turning = {heights:block.heights.map((slot) => ({...slot, supported:slot.key === 'clearance'}))};
  const readout = {chart:around, used:{clearance:{z:24.5, how:'highest rapid'}, top:{z:11.5, how:'highest cut'}, bottom:{z:10, how:'deepest cut'}}};
  const rows = heightLevels(turning, {}, readout);
  assert.deepEqual(rows.map((r) => r.key), ['clearance', 'top', 'bottom'], 'the plan\'s other radii show read-only');
  assert.equal(levelText(rows[2]), 'R 10');
  assert.equal(levelAt(around, [30, 3, 4]), 5);
  const surface = heightSurface(around, rows[2]);
  for (const p of surface.corners) assert.ok(Math.abs(levelAt(around, p) - 10) < 1e-9);
  assert.equal(surface.loops.length, 2);
  assert.ok(surface.corners.every((p) => p[0] < 0 || p[0] > 62), 'the cylinder reaches past the stock ends');
});

test('a fixed-axis cut on the rotary shows the safe cylinder it turns inside', () => {
  const between = {surface:'cylinder', radius:18.971, point:[0, 0, 0], axis:[1, 0, 0], how:'safe cylinder'};
  const readout = {chart:flipped, levels:{stockTop:5, stockBottom:-27}, clearance:{z:22}, used:{between}};
  const rows = heightLevels(block, {}, readout);
  const row = rows.at(-1);
  assert.equal(row.key, 'between');
  assert.equal(levelText(row), 'R 18.971');
  assert.equal(levelText(rows[0]), '22', 'the cut\'s own heights stay planes along its axis');
  const surface = heightSurface(flipped, row, row.z, readout.levels);
  for (const p of surface.corners) assert.ok(Math.abs(Math.hypot(p[1], p[2]) - 18.971) < 1e-9);
  assert.ok(Math.min(...surface.corners.map((p) => p[0])) < -50 && Math.max(...surface.corners.map((p) => p[0])) > 50);
});

test('three-axis heights draw the same plane as before', () => {
  const rows = heightLevels(block, {}, {chart:flipped, clearance:{z:22}});
  assert.equal(rows.some((r) => r.key === 'between' || r.radial), false);
  assert.deepEqual(heightSurface(flipped, rows[0]).corners, planeCorners(flipped, 22));
});

test('the depth a toolpath cuts to is a radius when it turns the part, along its axis at an index', () => {
  assert.equal(depthLine({zMin:9.93, readouts:{heights:{chart:around, used:{bottom:{z:10}}}}}), 'Down to R 10');
  assert.equal(depthLine({zMin:-22.1, readouts:{rotaryIndex:{A:180}, heights:{chart:flipped, used:{bottom:{z:10.7}}}}}), 'Down to Z 10.7 at A180');
  assert.equal(depthLine({zMin:-3.5, readouts:{rotaryIndex:{A:0}, heights:{chart:flipped, used:{bottom:{z:-3.5}}}}}), 'Down to Z -3.5');
  assert.equal(depthLine({zMin:null, readouts:{}}), '');
});

test('a cut at a rotary index turns the part to put its tool axis up', () => {
  const upright = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  assert.equal(Math.round(indexTurn(flipped, upright, [1, 0, 0])*180/Math.PI), 180);
  const quarter = {originModel:[0, 0, 0], rotation:[[1, 0, 0], [0, 0, -1], [0, 1, 0]], min:[0, 0], max:[1, 1]};
  // The chart's tool axis is model +Y; turning +90 about +X brings it up.
  assert.equal(Math.round(indexTurn(quarter, upright, [1, 0, 0])*180/Math.PI), 90);
  assert.equal(indexTurn({...quarter, rotation:upright}, upright, [1, 0, 0]), null);
  assert.equal(indexTurn(around, upright, [1, 0, 0]), null);
});

test('an indexed bottom moves along the projected tool axis and retains other heights', () => {
  // A90: one millimetre along model Y projects to (3, -4) pixels.
  const axis = [{x:20, y:30}, {x:23, y:26}];
  assert.equal(dragLevel(0, axis, -3, 4), -1);
  assert.equal(dragLevel(0, axis, 4, 3), 0);
  assert.equal(dragLevel(0, [axis[0], axis[0]], 4, 3), null);
  const feed = {from:'stockTop', offset:1};
  assert.deepEqual(movedBottom({feed}, 7, 0, -1.5), {feed, bottom:{from:'stockTop', offset:-8.5}});
  const bottom = {from:'selection', point:[0, -2, 0], offset:0.5};
  assert.deepEqual(movedBottom({bottom}, 7, -1.5, 1), {bottom:{...bottom, offset:3}});
  assert.equal(bottom.offset, 0.5);
});

test('an automatic side bottom shows the axis even with floor allowance', () => {
  const readout = {levels:{bottomLimit:0}, used:{bottom:{z:0.2, how:'deepest cut'}}};
  const bottom = heightLevels(block, {}, readout).at(-1);
  assert.equal(bottom.z, 0);
  assert.equal(cutDepthComparison(readout), 'Deepest cut Z 0.2 · 0.2 mm above bottom');
  const edited = heightLevels(block, {bottom:{from:'stockTop', offset:-8.5}}, {...readout, bottom:{z:-1.5}});
  assert.equal(edited.at(-1).z, -1.5);
});

test('drill travel stays mouth-relative even with a raised origin and a stepped pilot', () => {
  const travel = {fullDiameterMm:7.8, tipTravelMm:8.851506};
  for (const top of [0, 23]) {
    assert.equal(cutDepthComparison({used:{bottom:{z:top - travel.tipTravelMm}}}, travel),
      'Max travel · full diameter 7.8 mm · tip 8.852 mm');
  }
  assert.equal(cutDepthComparison({}, {tipTravelMm:4}), '');
});

test('planned omissions and point limits stay distinct from stock and maximum travel', () => {
  assert.deepEqual(pathNotes({drillDepths:{tipTravelMm:20, fullDiameterMm:18}, stockLeft:true}), []);
  const notes = pathNotes({cutOmissions:{count:74, firstReason:'Unresolved entry'},
    drillDepths:{tipTravelMm:30, fullDiameterMm:28, pointLimits:[
      {targetMm:10, fullDiameterMm:9, shortfallMm:1, tipTravelMm:11},
      {targetMm:20, fullDiameterMm:18, shortfallMm:2, tipTravelMm:20},
    ]}});
  assert.deepEqual(notes[0], {title:'74 cut sections omitted', detail:'Unresolved entry'});
  assert.match(notes[1].title, /2 holes · up to 2 mm/);
  assert.match(notes[1].detail, /18 mm of 20 mm/);
  assert.equal(pathNotes({cutOmissions:{count:1}})[0].title, '1 cut section omitted');
});

test('chamfer gaps keep distinct edges and causes, with a setup location for each', () => {
  const gap = {edge:'7', reason:'clearance', message:'Check clearance.', location:[4,2,-2]};
  const gaps = [gap, {...gap, location:[4,3,-2]}, {...gap, edge:'8', location:[2,4,-2]},
    {...gap, reason:'too_short', message:'Too short.', location:null}];
  assert.deepEqual(chamferGaps(gaps, flipped), [
    {reason:'Check clearance.', location:'Setup X 4 · Y -2 · Z -23 mm'},
    {reason:'Check clearance.', location:'Setup X 2 · Y -4 · Z -23 mm'},
    {reason:'Too short.', location:''},
  ]);
  assert.deepEqual(chamferGaps([gap], null), [{reason:'Check clearance.', location:''}]);
  assert.deepEqual(chamferGaps(null, flipped), []);
});

test('trimmed path length excludes changes in axis or lift', () => {
  assert.deepEqual(pathNotes({avoidance:[
    {action:'lifted', length_mm:40}, {action:'trimmed', length_mm:7.4, text:'First trim'},
    {action:'trimmed', length_mm:2.1},
  ]}), [{title:'9.5 mm of cutting path trimmed', detail:'First trim'}]);
});

test('a default contour plane drags relative to the new contour, independent of stock and actual cutting clearance', () => {
  const slot = {key:'bottom', supported:true, defaultFrom:'contour', defaultOffset:0,
    references:[{value:'contour',label:'Selected contour(s)'}]};
  for (const z of [-7,-18]) {
    const [row] = heightLevels({heights:[slot]}, {}, {bottom:{z}, used:{bottom:{z:z + 0.2}}});
    assert.equal(row.z, z);
    assert.match(row.source, /selected contour/);
    assert.deepEqual(movedBottom({}, 3, z, z + 0.25, slot), {bottom:{from:'contour', offset:0.25}});
  }
});

test('the actual rejected pieces stay separate after a setup flip and counts include unshown cuts', () => {
  const omitted = {
    count:4,
    causes:[
      {code:'plan.entry_blocked', count:3, reason:'no clear entry was found'},
      {code:'plan.final_retract', count:1, reason:'no clear final retract was found'},
    ],
    tracesPart:[
      {code:'plan.final_retract', tips:[[5,3,-5],[3,4,-1]]},
      {code:'plan.entry_blocked', tips:[[0,5,-2],[1,6,-3]]},
      {code:'plan.entry_blocked', tips:[[10,6,-3],[10,7,-3]]},
    ],
  };
  const [entry, exit] = cutGaps(omitted, flipped);
  assert.deepEqual(entry.points, [[0,-5,-23],[1,-6,-22],[10,-6,-22],[10,-7,-22]]);
  assert.deepEqual(exit.points, [[5,-3,-20],[3,-4,-24]]);
  assert.notEqual(entry.color, exit.color);
  assert.match(entry.label, /3 · No clear entry was found · 2 shown/);
  assert.match(exit.label, /1 · No clear final retract was found$/);
  assert.deepEqual(cutGaps(omitted, null).flatMap(c => c.points), []);
  assert.deepEqual(cutGaps(null, flipped), []);
  assert.equal(pathNotes({cutOmissions:omitted})[0].title, '4 cut sections omitted');
});

test('a partial path explains the actual first refusal in the setup frame even without a preview', () => {
  const reason = 'Stock stands 0.6 mm above this entry.';
  const omitted = {firstReason:reason, xyzPart:[4,2,-2]};
  assert.deepEqual(firstCutGap(omitted, flipped), {reason, location:'Setup X 4 · Y -2 · Z -23 mm'});
  assert.deepEqual(firstCutGap(omitted, null), {reason, location:''});
  assert.deepEqual(firstCutGap({...omitted,xyzPart:[3,NaN,2]}, flipped), {reason, location:''});
  assert.equal(firstCutGap({tracesPart:[{tips:[[4,2,1]]}]}, flipped), null);
});

test('only a fallback explains the missed opening on the toolpath row', () => {
  const site = [12, -4, -2.5];
  assert.deepEqual(pathNotes({roughingStart:{site, fallbackReason:null}}), []);
  const fallbackReason = 'Check the depth of the opening.';
  const [note] = pathNotes({roughingStart:{site, fallbackReason}});
  assert.equal(note.title, 'Automatic entry used');
  assert.match(note.detail, /Z-2.5.*Check the depth/);
});
