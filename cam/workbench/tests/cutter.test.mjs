import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';

import { buildTimeline } from '../sim.js';
import { Viewport } from '../view/viewport.js';

const em6 = {id:'em6',number:4,type:'end_mill',diameter:6,flutes:3,flute_length:22};
const em4 = {id:'em4',number:3,type:'end_mill',diameter:4,flutes:2,flute_length:12,helix_angle_deg:27};
const drill = {number:19,type:'drill',diameter:6,flutes:2,flute_length:47,point_angle:118};
const close = (a,b) => Math.abs(a-b) < 1e-5;

// Minimal replay, with a separately identified shank and holder.
function replay({number,diameter,flute_length:length,corner_radius:corner,point_angle}) {
  const r = diameter/2, stickout = length+6;
  const segments = [], components = [];
  let start = {r:0,z:0};
  function line(kind,r,z,arc) {
    const end = {r,z};
    segments.push({kind:'line',start,end,...arc});
    components.push(kind);
    start = end;
  }
  if (point_angle) line('cutter',r,r/Math.tan(point_angle*Math.PI/360));
  else {
    if (corner !== r) line('cutter',r-(corner ?? 0),0);
    if (corner) line('cutter',r,corner,{kind:'arc',center:{r:r-corner,z:corner},ccw:true});
  }
  line('cutter',r,length);
  if (r < 3) line('shank',3,length);
  line('shank',3,stickout);
  line('holder',10,stickout);
  line('holder',10,stickout+35);
  line('holder',0,stickout+35);
  return {id:`T${number}`,number,diameter,stickout,gaugeLength:stickout+35,revolved:{profile:{segments},components}};
}

function mounted() {
  const v = Object.assign(Object.create(Viewport.prototype), {
    setups:new Map([['top',{}]]),tool:new THREE.Group(),toolModels:new Map(),
  });
  return (tool,library) => {
    const timeline = buildTimeline({tools:[tool],ops:[{id:'op'}],total:1,joints:['x','y','z'],
      kinematics:{kind:'xyz',workFromPart:new THREE.Matrix4().toArray(),rotary:[]},
      segments:{count:1,arc:{index:[]},t0:[0],t1:[1],kind:[1],op:[0],tool:[0],line:[1],from:[1,2,3],to:[2,2,3]}});
    v.preview = null;
    v.setTimeline('top',timeline,library);
    v.preview = {setup:'top',op:'op'};
    v.placePreview(0);
    assert.deepEqual(v.pose.tip,[1,2,3]);
    assert.equal(timeline.tools[0].grind,undefined);
    return v.tool.children[0].children;
  };
}

// Inspect the actual mesh in its local lathe frame. At two stations count
// disconnected gullets and measure their rotation around the cutter axis.
function checkFlutes(mesh,entry) {
  const {position,normal} = mesh.geometry.attributes;
  const r = entry.diameter/2, length = entry.flute_length;
  const rings = new Map();
  assert.ok(mesh.geometry.index && position.count < 15000);
  for (let i = 0; i < position.count; i++) {
    const x = position.getX(i), y = position.getZ(i), z = position.getY(i);
    const radius = Math.hypot(x,y);
    assert.ok(z >= 0 && z <= length+1e-5 && radius <= r+1e-5);
    assert.ok(close(new THREE.Vector3().fromBufferAttribute(normal,i).length(),1));
    if (!rings.has(z)) rings.set(z,[]);
    rings.get(z).push({radius,angle:Math.atan2(x,y),index:i});
  }
  assert.ok(rings.has(0) && rings.has(length));
  assert.ok(rings.get(length).every(p => close(p.radius,r)));
  const stations = [...rings.keys()].filter(z => z > length*.35 && z < length*.7).sort((a,b) => a-b);
  assert.ok(stations.length >= 2);
  const phase = z => {
    const ring = rings.get(z).sort((a,b) => a.angle-b.angle);
    const deep = p => p.radius < r*.8;
    assert.equal(ring.filter((p,i) => deep(p) && !deep(ring.at(i-1))).length,entry.flutes);
    assert.ok(ring.some(p => close(p.radius,r)));
    return ring.reduce((a,b) => a.radius < b.radius ? a : b).angle;
  };
  const a = stations[0], b = stations.at(-1);
  const expected = (b-a)*Math.tan((entry.helix_angle_deg ?? 30)*Math.PI/180)/r;
  const turns = (phase(b)-phase(a)-expected)*entry.flutes/(2*Math.PI);
  assert.ok(close(turns,Math.round(turns)));
  return [...rings].flatMap(([z,ring]) => ring.map(p => ({z,...p})));
}

test('end mills have ground tips, the catalog twist, a steel shank and a translucent holder', () => {
  for (const entry of [em6,em4]) {
    const [mesh,shank,holder] = mounted()(replay(entry),[em4,em6]);
    const vertices = checkFlutes(mesh,entry);
    assert.ok(vertices.some(p => p.z > .01 && p.z < .25 && p.radius > entry.diameter*.4));
    // A centre-cutting lip passes through the relieved web. The short
    // teeth are gashed back from it, rather than all converging at a point.
    const web = vertices.filter(p => p.radius > .1*entry.diameter && p.radius < .2*entry.diameter);
    assert.ok(web.some(p => p.z === 0) && web.some(p => p.z > .05*entry.diameter));
    // Every web vertex shares its normal with both the inner tip and the
    // outer ground face. A separate cap creates a circular crease.
    const center = new Set(vertices.filter(p => !p.radius && !p.z).map(p => p.index));
    const inside = new Set(), outside = new Set();
    const indices = mesh.geometry.index.array;
    for (let i = 0; i < indices.length; i += 3) {
      const triangle = indices.subarray(i,i+3);
      const region = triangle.some(j => center.has(j)) ? inside : outside;
      for (const j of triangle) region.add(j);
    }
    assert.ok(web.every(p => inside.has(p.index) && outside.has(p.index)));
    assert.ok(mesh.material.vertexColors && !shank.material.transparent && !shank.userData.holder);
    assert.ok(holder.material.transparent && holder.userData.holder);
  }
});

test('equal-diameter flutes and shank meet on one shared rim', () => {
  for (const entry of [em6,drill]) {
    const [mesh,shank] = mounted()(replay(entry),[entry]);
    const rim = ({geometry:{attributes:{position}}}) => {
      const vertices = new Set();
      for (let i = 0; i < position.count; i++) {
        const x = position.getX(i), y = position.getZ(i);
        if (position.getY(i) !== entry.flute_length) continue;
        assert.ok(close(Math.hypot(x,y),3), 'no internal cap at the joint');
        vertices.add(`${Math.round(x*1e5)},${Math.round(y*1e5)}`);
      }
      return vertices;
    };
    assert.ok(rim(mesh).size > 32);
    assert.deepEqual(rim(mesh),rim(shank));
  }
});

test('a reduced neck keeps both exposed annular shoulders', () => {
  const tool = replay(em6);
  const {profile:{segments},components} = tool.revolved;
  const line = (r,z,r1,z1) => ({kind:'line',start:{r,z},end:{r:r1,z:z1}});
  segments.splice(2,1,line(3,22,2,22),line(2,22,2,24),line(2,24,3,24),line(3,24,3,28));
  components.splice(2,1,'cutter','neck','shank','shank');
  const [head,neck,shank] = mounted()(tool,[em6]);
  const radii = ({geometry:{attributes:{position:p}}},z) => new Set(
    Array.from({length:p.count},(_,i) => i).filter(i => p.getY(i) === z)
      .map(i => Math.round(Math.hypot(p.getX(i),p.getZ(i)))));
  assert.deepEqual(radii(head,22),new Set([2,3]));
  assert.deepEqual(radii(neck,22),new Set([2]));
  assert.deepEqual(radii(neck,24),new Set([2]));
  assert.deepEqual(radii(shank,24),new Set([2,3]));
});

test('the cutting lips follow the replay arc or drill point, all relief stays inside it', () => {
  for (const entry of [{...em6,type:'bull_mill',corner_radius:1},{...em6,type:'ball_mill',corner_radius:3,flutes:2},drill]) {
    const [mesh] = mounted()(replay(entry),[entry]);
    const vertices = checkFlutes(mesh,entry);
    const c = entry.corner_radius, slope = Math.tan(59*Math.PI/180);
    const limit = z => c ? 3-c+Math.sqrt(c*c-Math.max(0,c-z)**2) : Math.min(3,z*slope);
    assert.ok(vertices.every(p => p.radius <= limit(p.z)+1e-5));
    const shoulder = c ?? 3/slope;
    assert.ok(vertices.some(p => close(p.z,shoulder) && close(p.radius,3)));
    if (c) assert.ok(vertices.some(p => p.z > .1*c && p.z < .9*c && close(p.radius,limit(p.z))));
  }
});

test('reusing a T number replaces stale grinds and mounts but reuses an identical mesh', () => {
  const mount = mounted(), tool = replay(em6);
  const [first] = mount(tool,[em6]);
  assert.equal(mount(replay(em6),[em6])[0],first);
  const revised = {...em6,flutes:2,helix_angle_deg:0};
  const [second] = mount(tool,[revised]);
  assert.notEqual(first,second);
  checkFlutes(second,revised);
  const shorter = {...em4,number:em6.number};
  const [third] = mount(replay(shorter),[shorter]);
  assert.notEqual(second,third);
  checkFlutes(third,shorter);
});

test('unconfirmed or unsupported grinds preserve the replay lathe', () => {
  const mount = mounted(), tool = replay(em6);
  mount(tool,[em6]);
  for (const library of [undefined,[],[em4],[em6,em6],...[{diameter:5},{flute_length:18},{flutes:null},
    {type:'tap'},{type:'face_mill'},{type:'drill',flutes:2,point_angle:118},{type:'ball_mill'}]
    .map(change => [{...em6,...change}])]) {
    const [mesh] = mount(tool,library);
    assert.equal(mesh.geometry.type,'LatheGeometry');
    assert.deepEqual(mesh.geometry.parameters.points.map(p => p.toArray()),[[0,0],[3,0],[3,22],[0,22]]);
  }
});

test('a spot drill with the same point, T number and flutes keeps its lathed envelope', () => {
  const mount = mounted(), tool = replay(drill);
  assert.equal(mount(tool,[drill])[0].geometry.type,'BufferGeometry');
  assert.equal(mount(tool,[{...drill,type:'spot_drill'}])[0].geometry.type,'LatheGeometry');
});
