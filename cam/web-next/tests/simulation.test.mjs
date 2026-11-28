import assert from 'node:assert/strict';
import test from 'node:test';

import { atTime, buildTimeline, cutterProfile, Heightfield, positionAt, StockPlayback, stockResolutions } from '../simulation.js';

function close(actual, expected, tolerance = 1e-8) {
  assert.ok(Math.abs(actual-expected) <= tolerance, `${actual} differs from ${expected}`);
}
function point(actual, expected) {
  actual.forEach((coordinate,i) => close(coordinate,expected[i]));
}
const motion = (from, xyz, extras) => ({op:'op',kind:'cut',from,xyz,...extras});
const timelineFor = (moves, tool, machine) => buildTimeline(
  [{id:'op',motions:moves}],
  [{id:'op',toolId:tool?.id,params:{feed:{value:60},plunge:{value:30}}}],
  tool ? [tool] : [],machine,machine ? undefined : {rapid:1200},
);

test('time follows 3D line distance, programmed feed, plunge rate and machine rapid', () => {
  const timeline = timelineFor([
    motion([0,0,0],[3,4,12]),
    motion([3,4,12],[3,4,2],{kind:'plunge'}),
    motion([3,4,2],[13,4,2],{kind:'rapid'}),
    motion([13,4,2],[20,4,2],{feed:420}),
    motion([20,4,2],[20,0,2],{kind:'rapid',feed:120}),
  ],null,{rapid:600});
  assert.deepEqual(timeline.moves.map(({duration}) => duration),[13,20,1,1,2]);
  assert.equal(timeline.total,37);
  const head = atTime(timeline,6.5);
  assert.deepEqual(head,{index:0,fraction:.5,time:6.5});
  point(positionAt(timeline.moves[head.index],head.fraction),[1.5,2,6]);
  assert.deepEqual(atTime(timeline,13),{index:0,fraction:1,time:13});
  assert.deepEqual(atTime(timeline,33.25),{index:2,fraction:.25,time:33.25});
  assert.equal(atTime(timeline,50).time,37);
  assert.equal(atTime(timeline,-1).time,0);
  const fallback = timelineFor([motion([0,0,0],[10,0,0],{kind:'rapid'})]);
  assert.equal(fallback.total,.5);
  assert.equal(buildTimeline([{id:'test',moves:[motion([0,0,0],[10,0,0],{kind:'rapid'})]}],[],[],
    {rapid:600},{rapid:1200}).total,.5);
  assert.equal(timelineFor([motion([0,0,0],[10,0,0],{kind:'lead',feed:null})],null,{rapid:600}).total,1);
});

test('clockwise arcs and helices follow their signed sweep and axial rise', () => {
  const timeline = timelineFor([
    motion([5,0,2],[-5,0,2],{segments:8,arc:{center:[0,0,0],normal:[0,0,1],sweep:-Math.PI}}),
    motion([0,3,4],[0,3,4],{segments:8,arc:{center:[0,3,0],normal:[0,1,0],sweep:2*Math.PI}}),
    motion([0,3,4],[0,9,4],{segments:8,arc:{center:[0,3,0],normal:[0,1,0],sweep:2*Math.PI}}),
  ]);
  const [arc, circle, helix] = timeline.moves;
  close(arc.duration,5*Math.PI);
  point(positionAt(arc,.5),[0,-5,2]);
  point(positionAt(arc,1),[-5,0,2]);
  close(circle.duration,8*Math.PI);
  close(helix.duration,Math.hypot(8*Math.PI,6));
  point(positionAt(helix,.25),[4,4.5,0]);
  point(positionAt(helix,.5),[0,6,-4]);
  assert.deepEqual(timeline.displayToMotion,[...Array(8).fill(0),...Array(8).fill(1),...Array(8).fill(2)]);
});

test('a partial flat sweep affects only touched cells and evaluates a sloping cut at its deepest contact', () => {
  const timeline = timelineFor([motion([.5,.5,0],[7.5,.5,-7])],{id:'flat',kind:'flat',diameter:2});
  const field = new Heightfield([0,0,-10],[8,4,1],8);
  const playback = new StockPlayback(field,timeline.moves);
  playback.advance(atTime(timeline,timeline.total/2));
  assert.equal(field.heights[6],1);
  assert.equal(field.heights[2],-3);
  assert.equal(field.heights[3],-3.5);
  assert.equal(field.heights[4],-3.5);
  assert.equal(field.heights[9],-1);
  assert.equal(field.heights[16],1);
  field.dirty.clear();
  playback.advance(atTime(timeline,timeline.total));
  assert.equal(field.heights[6],-7);
  assert.ok(!field.dirty.has(2));
  assert.ok(field.dirty.has(6));
  assert.ok(!field.dirty.has(16));
});

test('ball and bull noses leave their rounded radial profiles during a plunge', () => {
  const heights = (tool) => {
    const field = new Heightfield([0,0,-5],[7,7,2],7);
    field.sweep([3.5,3.5,1],[3.5,3.5,-2],cutterProfile(tool),4);
    assert.equal(field.heights[3*7+3],-2);
    assert.equal(field.operations[3*7+3],4);
    assert.equal(field.heights[3*7+6],2);
    return field.heights;
  };
  close(heights({kind:'ball',diameter:4})[3*7+4],-Math.sqrt(3));
  const bull = heights({kind:'bullnose',diameter:5,cornerRadius:1});
  close(bull[3*7+4],-2);
  close(bull[3*7+5],-1-Math.sqrt(.75));
});

test('split cuts and bounded checkpoint replay agree with forward sweeps, including arcs and rapids', () => {
  const { moves, total } = timelineFor([
    motion([2.5,2.5,0],[8.5,2.5,-2]),
    motion([8.5,2.5,-2],[9.5,9.5,-4],{kind:'rapid'}),
    motion([9.5,6.5,-4],[3.5,6.5,-5],{segments:16,arc:{center:[6.5,6.5,-4],normal:[0,0,1],sweep:Math.PI}}),
    motion([3.5,6.5,-5],[2.5,2.5,-5]),
  ],{id:'bull',kind:'bullnose',diameter:3,cornerRadius:1});
  const timeline = { moves, total };
  const make = () => new StockPlayback(new Heightfield([0,0,-7],[12,12,1],12),moves,2);
  const direct = make(), split = make();
  const target = atTime(timeline,total);
  direct.advance(target);
  for (let i = 1; i <= 53; i++) split.advance(atTime(timeline,total*i/53));
  const compare = () => {
    direct.field.heights.forEach((height,i) => close(height,split.field.heights[i],1e-5));
    assert.deepEqual(direct.field.operations,split.field.operations);
  };
  compare();
  const middle = atTime(timeline,moves[2].start+moves[2].duration*.4);
  const progress = split.advance(middle,1);
  assert.equal(progress.index,2);
  close(progress.fraction,1/16);
  assert.ok(split.checkpoints.has(2));
  const fresh = make();
  fresh.advance(middle);
  assert.equal(split.advance(middle),middle);
  fresh.field.heights.forEach((height,i) => close(height,split.field.heights[i],1e-5));
  assert.equal(fresh.field.heights[10*12+9],1);
  split.advance(target);
  compare();
});

test('opposite-side sweeps narrow the same stock column, and seeking an exact end is idempotent', () => {
  const one = motion([1.5,1.5,0],[1.5,1.5,-3]);
  const two = motion([1.5,1.5,-6],[1.5,1.5,-2],{op:'reverse'});
  const timeline = buildTimeline([
    {id:'op',motions:[one]},
    {id:'reverse',motions:[two],toolAxis:[0,0,-1]},
  ],[],[]);
  const field = new Heightfield([0,0,-5],[3,3,0],3);
  const stock = new StockPlayback(field,timeline.moves,1);
  const end = atTime(timeline,timeline.total);
  stock.advance(end);
  assert.equal(field.heights[4],-3);
  assert.equal(field.underside[4],3);
  assert.equal(field.operations[4],1);
  field.dirty.clear();
  stock.advance(end);
  assert.equal(field.dirty.size,0);
  stock.advance(atTime(timeline,timeline.moves[0].end));
  assert.equal(field.heights[4],-3);
  assert.equal(field.underside[4],5);
});

test('finish detail increases the sample density and bounds checkpoint storage for a dense path', () => {
  const bounds = [[0,0,-8],[114,84,1]];
  const preview = new Heightfield(...bounds);
  const finish = new Heightfield(...bounds,stockResolutions.finish);
  assert.ok(finish.dx < preview.dx/5 && finish.dy < preview.dy/5);

  const tool = {id:'ball',kind:'ball',diameter:4};
  const path = [motion([40,12,0],[40,12,-1],{segments:8,arc:{center:[24,12,0],normal:[0,0,1],sweep:2*Math.PI}})];
  const { moves } = timelineFor(path,tool);
  const dense = Array(24_000).fill(moves[0]);
  const playback = new StockPlayback(finish,dense);
  const bytes = finish.heights.byteLength + finish.underside.byteLength + finish.operations.byteLength;
  assert.ok(Math.floor(dense.length/playback.interval)*bytes <= 16*1024*1024);
  assert.ok(playback.chords[0] > new StockPlayback(preview,moves).chords[0]);
});
