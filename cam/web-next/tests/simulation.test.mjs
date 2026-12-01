import assert from 'node:assert/strict';
import test from 'node:test';

import { atTime, buildTimeline, decodeVolume, jointsAt, playbackRange, poseAt, selectionHead, SimulationStockCache, sweepAt } from '../simulation.js';

const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
const rotary = (name = 'A', axis = [1,0,0], center = [0,0,0], sign = 1, moves) =>
  ({ name, axis, center, sign, moves, wrapped:false, min:-99999, max:99999 });
const segment = (t0, t1, from, to, extras = {}) =>
  ({ t0, t1, from, to, kind:1, op:0, tool:0, line:7, ...extras });

function timelineFor(moves, {
  total = moves.at(-1)?.t1 ?? 0,
  joints = ['x','y','z','a'],
  kinematics = { kind:'xyz', workFromPart:identity, rotary:[] },
  tools = [{ id:'T7', number:7 }],
} = {}) {
  const column = (name) => moves.map((move) => move[name]);
  const arc = { index:[], center:[], normal:[], sweep:[] };
  const spline = { index:[], controls:[] };
  moves.forEach((move, index) => {
    if (move.spline) {
      spline.index.push(index);
      spline.controls.push(...move.spline);
    }
    if (!move.arc) return;
    arc.index.push(index);
    arc.center.push(...move.arc.center);
    arc.normal.push(...move.arc.normal);
    arc.sweep.push(move.arc.sweep);
  });
  return buildTimeline({
    total, joints, kinematics, tools, problems:[],
    ops:[{ id:'op-1', t0:0, t1:total }],
    segments:{
      count:moves.length, arc,
      t0:column('t0'), t1:column('t1'), kind:column('kind'), op:column('op'),
      tool:column('tool'), line:column('line'), from:column('from').flat(), to:column('to').flat(),
      ...(moves.some(({interp}) => interp != null) ? {interp:column('interp')} : {}),
      ...(spline.index.length ? {spline} : {}),
    },
  });
}

function point(actual, expected) {
  assert.equal(actual.length, expected.length);
  actual.forEach((value, index) => {
    assert.ok(Math.abs(value-expected[index]) < 1e-9, `${value} differs from ${expected[index]}`);
  });
}

function sampledPose(timeline,time,view) {
  const head = atTime(timeline,time);
  return poseAt(timeline,jointsAt(timeline,head),view,head.index);
}

function assertPose(actual, {tip,axis,partMatrix,originMatrix}) {
  point(actual.tip,tip);
  point(actual.axis,axis);
  point(actual.partMatrix,partMatrix);
  point(actual.originMatrix,originMatrix);
}

test('operation focus keeps setup stock time and stops on its own last move at a shared boundary', () => {
  const timeline = timelineFor([
    segment(0,10,[0,0,0,0],[1,2,3,0]),
    segment(10,25,[4,5,6,0],[7,8,9,0],{op:1}),
    segment(25,40,[10,11,12,0],[13,14,15,0],{op:2}),
  ]);
  timeline.ops = [{id:'a',t0:0,t1:10},{id:'b',t0:10,t1:25},{id:'c',t0:25,t1:40}];
  const ids = ['before','a','refused','off','b','c'];
  const s = {step:'paths',op:'b',simSetup:'top',verified:true,verification:{rev:3},timeline,
    job:{rev:3,setups:[{id:'top',ops:ids.map((id) => ({id,enabled:id !== 'off'}))}]}};
  const range = playbackRange(s);
  assert.deepEqual([range.t0,range.t1,range.playable],[10,25,true]);
  const head = selectionHead(timeline,range,0);
  assert.deepEqual(head,atTime(timeline,10));
  assert.deepEqual(jointsAt(timeline,selectionHead(timeline,range,100)),Float64Array.from([7,8,9,0]));
  for (const [op,status,time] of [['before','No path',0],['refused','No path',10],['off','Off',10]]) {
    assert.deepEqual(playbackRange({...s,op}),{t0:time,t1:time,playable:false,status});
  }
  assert.deepEqual(playbackRange({...s,op:null}),{t0:0,t1:40,playable:true,status:''});
  for (const update of [{pending:true},{planning:true},{verified:false},{verification:{rev:2}}]) {
    assert.equal(playbackRange({...s,...update}).playable,false);
  }
});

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

test('native cubic spline playback evaluates its interior with named joints', () => {
  const timeline = timelineFor([
    segment(0, 2, [0,0,0], [0,10,0], {
      kind:4, spline:[0,0,0, 0,8,0, 10,8,0, 10,0,0],
    }),
  ], {joints:['z','x','y']});
  point(jointsAt(timeline,atTime(timeline,0)),[0,0,0]);
  point(jointsAt(timeline,atTime(timeline,1)),[0,5,6]);
  point(jointsAt(timeline,atTime(timeline,2)),[0,10,0]);
  assert.ok(timeline.splineSteps[0] > 1);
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
  assert.deepEqual([...timeline.interp],[0]);
  assert.equal(timeline.rotary[0].moves,'table');
  assertPose(poseAt(timeline,joints),{
    tip:[10,4,2],axis:[0,0,1],
    partMatrix:[1,0,0,10, 0,0,1,4, 0,-1,0,2, 0,0,0,1],originMatrix:identity,
  });
  assertPose(poseAt(timeline,joints,'part'),{
    tip:[0,0,0],axis:[0,-1,0],partMatrix:identity,
    originMatrix:[1,0,0,-10, 0,0,-1,2, 0,1,0,-4, 0,0,0,1],
  });
});

test('table A TCP interpolates in part coordinates and maps to work about the configured pivot', () => {
  const timeline = timelineFor([
    segment(0,2,[0,1,2,0],[2,5,8,180],{interp:1}),
  ],{kinematics:{
    kind:'xyza',workFromPart:[1,0,0,10, 0,1,0,3, 0,0,1,5, 0,0,0,1],
    rotary:[{name:'A',parallelTo:'x',center:[10,2,3],moves:'table',sign:-1}],
  }});
  assert.ok(timeline.interp instanceof Uint8Array);
  point(jointsAt(timeline,atTime(timeline,1)),[1,3,5,90]);
  assertPose(sampledPose(timeline,1,'machine'),{
    tip:[11,9,-1],axis:[0,0,1],originMatrix:identity,
    partMatrix:[1,0,0,10, 0,0,1,4, 0,-1,0,2, 0,0,0,1],
  });
  assertPose(sampledPose(timeline,1,'part'),{
    tip:[1,3,5],axis:[0,-1,0],partMatrix:identity,
    originMatrix:[1,0,0,-10, 0,0,-1,2, 0,1,0,-4, 0,0,0,1],
  });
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
  const expected = { partMatrix:identity, originMatrix:identity, tip:[1,2,3], axis:[0,0,1] };
  assert.deepEqual(poseAt(timeline, joints), expected);
  assert.deepEqual(poseAt(timeline, joints, 'part'), expected);
});

for (const {
  inner, innerAxis, innerCenter, partMatrix, originMatrix, jointTip, partAxis, tcpTip,
} of [{
  inner:'A',innerAxis:[1,0,0],innerCenter:[0,1,2],
  partMatrix:[0,0,1,1, 1,0,0,0, 0,1,0,1, 0,0,0,1],
  originMatrix:[0,1,0,0, 0,0,1,-1, 1,0,0,-1, 0,0,0,1],
  jointTip:[5,5,3],partAxis:[0,1,0],tcpTip:[7,4,6],
},{
  inner:'B',innerAxis:[0,1,0],innerCenter:[1,0,2],
  partMatrix:[0,-1,0,4, 0,0,1,-1, -1,0,0,3, 0,0,0,1],
  originMatrix:[0,0,-1,3, -1,0,0,4, 0,1,0,1, 0,0,0,1],
  jointTip:[-3,0,6],partAxis:[-1,0,0],tcpTip:[-1,5,-1],
}]) {
  test(`table-table ${inner}C composes inner then outer in both interpolation modes`, () => {
    const kinematics = {kind:'table-table',workFromPart:identity,rotary:[
      rotary(inner,innerAxis,innerCenter,1,'table'),rotary('C',[0,0,1],[2,2,0],1,'table'),
    ]};
    // The coordinate columns deliberately differ from the rotary chain order.
    const axes = [4,5,6,90,90];
    for (const interp of [0,1]) {
      const timeline = timelineFor([segment(0,2,axes,axes,{interp})],{
        joints:['x','y','z','c',inner.toLowerCase()],kinematics,
      });
      assertPose(sampledPose(timeline,1,'machine'),{
        tip:interp ? tcpTip : [4,5,6],axis:[0,0,1],partMatrix,originMatrix:identity,
      });
      assertPose(sampledPose(timeline,1,'part'),{
        tip:interp ? [4,5,6] : jointTip,axis:partAxis,partMatrix:identity,originMatrix,
      });
    }
  });
}

const headTable = {
  joints:['x','y','z','a','c'],
  kinematics:{kind:'head-table',workFromPart:identity,rotary:[
    rotary('C',[0,0,1],[1,2,0],1,'table'),rotary('A',[1,0,0],[0,2,5],1,'head'),
  ]},
  tools:[{id:'T7',number:7,gaugeLength:20,stickout:12,holder:[{length:30}]}],
};
const headTablePartMatrix = [0,-1,0,3, 1,0,0,1, 0,0,1,0, 0,0,0,1];
const headTableOriginMatrix = [0,1,0,-1, -1,0,0,3, 0,0,1,0, 0,0,0,1];

test('head-table honors the head pivot and override gauge length in joint mode and preserves a TCP tip', () => {
  const nominal = [4,5,6,90,90], tcp = [3,4,7,90,90];
  const timeline = timelineFor([
    segment(0,1,nominal,nominal,{interp:0}),
    segment(1,2,tcp,tcp,{interp:1}),
  ],headTable);
  for (const [time,machineTip,partTip] of [[.5,[4,32,29],[31,-1,29]],[1.5,[-1,4,7],[3,4,7]]]) {
    assertPose(sampledPose(timeline,time,'machine'),{
      tip:machineTip,axis:[0,-1,0],partMatrix:headTablePartMatrix,originMatrix:identity,
    });
    assertPose(sampledPose(timeline,time,'part'),{
      tip:partTip,axis:[-1,0,0],partMatrix:identity,originMatrix:headTableOriginMatrix,
    });
  }
});

test('head-head applies both pivots using the default gauge length and leaves the table fixed', () => {
  const axes = [1,2,3,90,90];
  const timeline = timelineFor([
    segment(0,1,axes,axes,{interp:0}),
    segment(1,2,axes,axes,{interp:1}),
  ],{
    joints:['x','y','z','a','c'],
    kinematics:{kind:'head-head',workFromPart:identity,rotary:[
      rotary('A',[1,0,0],[0,2,1],1,'head'),rotary('C',[0,0,1],[3,0,4],1,'head'),
    ]},
    tools:[{id:'T7',number:7,stickout:12,holder:[{length:5},{length:3}]}],
  });
  for (const view of ['machine','part']) {
    assertPose(sampledPose(timeline,.5,view),{tip:[-19,-1,22],axis:[1,0,0],partMatrix:identity,originMatrix:identity});
    assertPose(sampledPose(timeline,1.5,view),{tip:[1,2,3],axis:[1,0,0],partMatrix:identity,originMatrix:identity});
  }
});

test('switching interpolation modes preserves the endpoint pose across both boundaries', () => {
  const nominal = [4,5,6,90,90], tcp = [31,-1,29,90,90];
  // Distinct payloads describe the same pose at each boundary.
  const timeline = timelineFor([
    segment(0,1,nominal,nominal,{interp:0}),
    segment(1,2,tcp,tcp,{interp:1}),
    segment(2,3,nominal,nominal,{interp:0}),
  ],headTable);
  for (const view of ['machine','part']) {
    for (const time of [1,2]) {
      const previous = {index:time-1,fraction:1,time};
      assert.equal(atTime(timeline,time).index,time);
      const priorPose = poseAt(timeline,jointsAt(timeline,previous),view,previous.index);
      assertPose(sampledPose(timeline,time,view),priorPose);
    }
  }
});

test('TCP helical arcs use a part-frame center and signed sweep with linear rotary motion', () => {
  const timeline = timelineFor([
    segment(0,2,[2,0,1,0],[-2,0,3,180],{
      kind:3,interp:1,arc:{center:[0,0,1],normal:[0,0,1],sweep:Math.PI},
    }),
    segment(2,4,[-2,0,3,180],[2,0,5,360],{
      kind:2,interp:1,arc:{center:[0,0,3],normal:[0,0,1],sweep:-Math.PI},
    }),
  ],{kinematics:{kind:'xyza',workFromPart:identity,rotary:[rotary()]}});
  point(jointsAt(timeline,atTime(timeline,1)),[0,2,2,90]);
  point(jointsAt(timeline,atTime(timeline,3)),[0,2,4,270]);
  assertPose(sampledPose(timeline,1,'machine'),{
    tip:[0,-2,2],axis:[0,0,1],originMatrix:identity,partMatrix:[1,0,0,0, 0,0,-1,0, 0,1,0,0, 0,0,0,1],
  });
  assertPose(sampledPose(timeline,3,'part'),{
    tip:[0,2,4],axis:[0,-1,0],partMatrix:identity,originMatrix:[1,0,0,0, 0,0,-1,0, 0,1,0,0, 0,0,0,1],
  });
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

const nextTurn = () => new Promise((resolve) => setImmediate(resolve));

function stockFixture({canRenderVolume = true, download, idle} = {}) {
  const calls = [], volumes = new Set();
  const viewport = {
    canRenderVolume, supportsVolume:() => true,
    disposeVolumeCache:() => volumes.clear(), discardFineVolume:(setup) => volumes.delete(setup+'/384'),
    hasVolume:(setup,resolution) => volumes.has(setup+'/'+resolution),
    uploadVolume:async (setup,resolution) => { volumes.add(setup+'/'+resolution); return true; },
  };
  const setups = [{id:'top'},{id:'bottom'}];
  const cache = new SimulationStockCache(viewport,
    (rev,setup,resolution) => `http://localhost/${rev}/${setup}/${resolution}`,
    () => cache.warm(setups,false),{
      manifest:async (url,{setup,timeline}) => {
        calls.push('manifest '+new URL(url).pathname);
        return {timeline:timeline && {ops:[{id:setup}]},volume:{url,dims:[32,32,32]}};
      },
      volume:async (url,metadata,signal) => {
        calls.push('stock '+new URL(url).pathname);
        return download?.(url,signal);
      },
      idle:idle || (() => Promise.resolve()),
    });
  const select = (plan,rev,setup) => {
    cache.select(plan,rev,setup);
    cache.warm(setups,false);
  };
  return {cache,calls,select,volumes};
}

test('checked stock warms selected coarse first, upgrades only the selection when idle and survives note acceptance', async () => {
  const idle = Promise.withResolvers();
  const {calls,select,volumes} = stockFixture({idle:() => idle.promise});
  select('plan1',undefined,'top');
  assert.deepEqual(calls,[]);
  select('plan1',1,'top');
  await nextTurn();
  assert.deepEqual(calls,['manifest /1/top/192','stock /1/top/192','manifest /1/bottom/192','stock /1/bottom/192']);
  idle.resolve();
  await nextTurn();
  assert.deepEqual([...volumes].sort(),['bottom/192','top/192','top/384']);
  const completed = [...calls];
  select(undefined,undefined,'top');
  select('plan1',2,'top');
  await nextTurn();
  assert.deepEqual(calls,completed);
  select('plan1',2,'bottom');
  await nextTurn();
  assert.deepEqual(calls.slice(completed.length),['manifest /2/bottom/384','stock /2/bottom/384']);
  assert.deepEqual([...volumes].sort(),['bottom/192','bottom/384','top/192']);
});

test('changing setup or revision cancels in-flight work and late bytes cannot populate the new cache', async () => {
  const stalled = Promise.withResolvers(), signals = [];
  const {cache,select,volumes} = stockFixture({download:(url,signal) => {
    if (url.includes('/1/')) { signals.push(signal); return stalled.promise; }
  }});
  select('plan1',1,'top');
  await nextTurn();
  select('plan1',1,'bottom');
  await nextTurn();
  assert.equal(signals.length,2);
  assert.ok(signals[0].aborted);
  select(undefined,undefined,'bottom');
  assert.ok(signals[1].aborted);
  stalled.resolve();
  await nextTurn();
  assert.equal(volumes.size,0);
  select('plan2',2,'bottom');
  await nextTurn();
  assert.equal(cache.entry('top').timelineRev,2);
  assert.deepEqual([...volumes].sort(),['bottom/192','bottom/384','top/192']);
});

test('a viewport without 3D textures loads the selected playback timeline without requesting a volume', async () => {
  const {cache,calls,select} = stockFixture({canRenderVolume:false});
  select('plan1',1,'bottom');
  await nextTurn();
  assert.deepEqual(cache.entry('bottom').timeline.ops,[{id:'bottom'}]);
  assert.deepEqual(calls,['manifest /1/bottom/192']);
});
