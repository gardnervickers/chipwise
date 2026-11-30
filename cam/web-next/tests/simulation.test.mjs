import assert from 'node:assert/strict';
import test from 'node:test';

import { atTime, buildTimeline, decodeVolume, jointsAt, poseAt, sweepAt } from '../simulation.js';

const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
const rotary = (name = 'A', axis = [1,0,0], center = [0,0,0], sign = 1) =>
  ({ name, axis, center, sign, wrapped:false, min:-99999, max:99999 });
const segment = (t0, t1, from, to, extras = {}) =>
  ({ t0, t1, from, to, kind:1, op:0, tool:0, line:7, ...extras });

function timelineFor(moves, {
  total = moves.at(-1)?.t1 ?? 0,
  joints = ['x','y','z','a'],
  kinematics = { kind:'xyz', workFromPart:identity, rotary:[] },
} = {}) {
  const column = (name) => moves.map((move) => move[name]);
  const arc = { index:[], center:[], normal:[], sweep:[] };
  moves.forEach((move, index) => {
    if (!move.arc) return;
    arc.index.push(index);
    arc.center.push(...move.arc.center);
    arc.normal.push(...move.arc.normal);
    arc.sweep.push(move.arc.sweep);
  });
  return buildTimeline({
    total, joints, kinematics, problems:[],
    tools:[{ id:'T7', number:7 }],
    ops:[{ id:'op-1', t0:0, t1:total }],
    segments:{
      count:moves.length, arc,
      t0:column('t0'), t1:column('t1'), kind:column('kind'), op:column('op'),
      tool:column('tool'), line:column('line'), from:column('from').flat(), to:column('to').flat(),
    },
  });
}

function point(actual, expected) {
  assert.equal(actual.length, expected.length);
  actual.forEach((value, index) => {
    assert.ok(Math.abs(value-expected[index]) < 1e-9, `${value} differs from ${expected[index]}`);
  });
}

test('posted times drive linear joints and include long rapids and operation boundaries', () => {
  const start = [0,0,0,0];
  const end = [12,6,3,360];
  const timeline = timelineFor([
    segment(0, 8, start, end, { kind:0, op:-1, line:4 }),
    segment(8, 12, end, [4,2,-1,360], { line:17 }),
  ]);
  assert.ok(timeline.t0 instanceof Float64Array);
  assert.ok(timeline.from instanceof Float64Array);
  assert.ok(timeline.op instanceof Int32Array);
  assert.ok(timeline.line instanceof Uint32Array);
  assert.deepEqual(atTime(timeline, 2), { index:0, fraction:.25, time:2 });
  point(jointsAt(timeline, atTime(timeline, 2)), [3,1.5,.75,90]);
  point(jointsAt(timeline, atTime(timeline, 7.999999)), [11.9999985,5.99999925,2.999999625,359.999955]);
  const boundary = atTime(timeline, 8);
  assert.deepEqual(boundary, { index:1, fraction:0, time:8 });
  assert.equal(timeline.line[boundary.index],17);
  point(jointsAt(timeline, boundary), end);
  point(jointsAt(timeline, atTime(timeline, 10)), [8,4,1,360]);
  point(jointsAt(timeline, atTime(timeline, -1)), start);
  point(jointsAt(timeline, atTime(timeline, 99)), [4,2,-1,360]);
});

test('leading, inter-segment and trailing gaps hold the neighboring pose at full timeline precision', () => {
  const timeline = timelineFor([
    segment(3, 4.125, [0,0,0,0], [1,1,1,0]),
    segment(6, 8, [1,1,1,0], [2,2,2,0], { op:-1, tool:-1, line:0 }),
  ], { total:9.123456789123456 });
  assert.deepEqual(atTime(timeline, 0), { index:0, fraction:0, time:0 });
  assert.deepEqual(atTime(timeline, 5), { index:0, fraction:1, time:5 });
  assert.deepEqual(atTime(timeline, 6), { index:1, fraction:0, time:6 });
  assert.deepEqual(atTime(timeline, 9.2), { index:1, fraction:1, time:timeline.total });
  assert.equal(timeline.tool[1],-1);
  assert.equal(timeline.line[1],0);
  assert.deepEqual(atTime(timelineFor([]), 1), { index:-1, fraction:0, time:0 });
});

test('signed arcs and helices replace XYZ interpolation while preserving named rotary joints', () => {
  const joints = ['A','Z','x','y'];
  const timeline = timelineFor([
    segment(0, 2, [0,2,5,0], [90,2,-5,0], {
      kind:2, arc:{ center:[0,0,0], normal:[0,0,1], sweep:-Math.PI },
    }),
    segment(2, 6, [90,4,0,3], [450,4,0,9], {
      kind:3, arc:{ center:[0,3,0], normal:[0,1,0], sweep:2*Math.PI },
    }),
  ], { joints });
  assert.deepEqual(timeline.jointIndex,{ a:0, z:1, x:2, y:3 });
  assert.equal(sweepAt(timeline,0),-Math.PI);
  assert.equal(sweepAt(timeline,1),2*Math.PI);
  point(jointsAt(timeline, atTime(timeline, 1)), [45,2,0,-5]);
  point(jointsAt(timeline, atTime(timeline, 3)), [180,0,4,4.5]);
  point(jointsAt(timeline, atTime(timeline, 4)), [270,-4,0,6]);
  point(jointsAt(timeline, atTime(timeline, 6)), [450,4,0,9]);
});

test('machine view applies the signed rotation about a work-space pivot and part view applies its inverse', () => {
  const timeline = timelineFor([
    segment(0, 2, [10,4,2,0], [10,4,2,180]),
  ], {
    kinematics:{
      kind:'xyza',
      workFromPart:[1,0,0,10, 0,1,0,3, 0,0,1,5, 0,0,0,1],
      rotary:[rotary('A',[1,0,0],[10,2,3],-1)],
    },
  });
  const joints = jointsAt(timeline, atTime(timeline, 1));
  const machine = poseAt(timeline, joints);
  point(machine.tip,[10,4,2]);
  point(machine.axis,[0,0,1]);
  point(machine.partMatrix,[1,0,0,10, 0,0,1,4, 0,-1,0,2, 0,0,0,1]);
  const part = poseAt(timeline, joints, 'part');
  point(part.tip,[0,0,0]);
  point(part.axis,[0,-1,0]);
  point(part.partMatrix,identity);
});

test('additional named rotary joints compose in manifest order', () => {
  const timeline = timelineFor([
    segment(0, 1, [0,0,-1,90,90], [0,0,-1,90,90]),
  ], {
    joints:['x','y','z','b','a'],
    kinematics:{
      kind:'xyzab', workFromPart:identity,
      rotary:[rotary(), rotary('B',[0,1,0])],
    },
  });
  const joints = jointsAt(timeline, atTime(timeline, .5));
  const part = poseAt(timeline, joints, 'part');
  point(part.tip,[1,0,0]);
  point(part.axis,[-1,0,0]);
});

test('identity three-axis kinematics leave the part and tool poses the same in both views', () => {
  const timeline = timelineFor([segment(0, 1, [0,0,0,0], [2,4,6,0])]);
  const joints = jointsAt(timeline, atTime(timeline, .5));
  const expected = { partMatrix:identity, tip:[1,2,3], axis:[0,0,1] };
  assert.deepEqual(poseAt(timeline, joints), expected);
  assert.deepEqual(poseAt(timeline, joints, 'part'), expected);
});

test('decodes the three wire planes and preserves partial-brick occupancy and diagnostics', () => {
  const metadata = {dims:[9,2,1],min:[0,0,0],max:[9,2,1],timeScale:.01};
  const count = 18;
  const wire = new ArrayBuffer(4*count);
  const removal = new DataView(wire,0,2*count);
  removal.setUint16(16,253,true);
  removal.setUint16(18,65535,true);
  removal.setUint16(34,258,true);
  new Uint8Array(wire,2*count,count).set([5],8);
  new Uint8Array(wire,3*count,count).set([4],8);

  const decoded = decodeVolume(metadata,wire);
  assert.equal(decoded.removal[17],258);
  assert.equal(decoded.operation[8],5);
  assert.equal(decoded.classification[8],4);
  assert.equal(decoded.removal.buffer,decoded.operation.buffer);
  assert.equal(decoded.removal.buffer,decoded.classification.buffer);
  assert.deepEqual(decoded.brickDims,[2,1,1]);
  assert.deepEqual([...decoded.bricks],[65535,0,258,1]);
  assert.throws(() => decodeVolume(metadata,new ArrayBuffer(2)),/Incomplete simulation volume/);
});
