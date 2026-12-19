// Toolpaths are drawn as fine lines in their moves' colours over a navy
// keyline. A toolpath made again shows its new path at once; the playhead
// moves the bright trail without rebuilding anything; picking lightens the
// path but leaves it plain; and nothing drawn outlives its path.
import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';

import { MOVES, moveCss } from '../view/moves.js';
import { AHEAD, KEYLINE, LOOKS, PathLayer, WIDTH, pathDetail } from '../view/paths.js';
import { LOOKS as PICKS } from '../view/overlays.js';

const path = (id, n) => ({id, positions:new Float32Array(Array.from({length:n * 6}, (_, i) => i)), kinds:Array(n).fill('feed'), motions:[{segments:n, feed:1000, move:'feed'}]});

// A path along x whose segments have the given lengths, each move at its feed.
function run(id, lengths, moves) {
  const positions = new Float32Array(lengths.length*6);
  let x = 0;
  lengths.forEach((length, i) => { positions.set([x, 0, 0, x + length, 0, 0], i*6); x += length; });
  return {id, positions, kinds:moves.map((m) => m.move === 'rapid' ? 'rapid' : 'feed'), motions:moves.map((m) => ({segments:1, ...m}))};
}

const bytes = (hex) => [hex >> 16 & 255, hex >> 8 & 255, hex & 255];
const tints = (op) => Array.from({length:op.n}, (_, i) => [...op.edge.geometry.attributes.tint.array.slice(i*16, i*16 + 4)]);

test('a replaced path in focus is drawn straight away', () => {
  const layer = new PathLayer();
  layer.put(path('op', 3));
  layer.focus('op', null);
  layer.put(path('op', 5));
  const op = layer.ops.get('op');
  assert.equal(layer.focused, 'op');
  assert.equal(op.edge.visible && op.core.visible, true);
  assert.equal(op.uniforms.done.value, 5);
});

test('a replaced path out of focus stays hidden', () => {
  const layer = new PathLayer();
  layer.put(path('a', 2));
  layer.put(path('b', 2));
  layer.focus('a', null);
  layer.put(path('b', 4));
  const b = layer.ops.get('b');
  assert.equal(b.edge.visible || b.core.visible, false);
});

test('each segment takes its move colour as sRGB bytes; rapids are narrower; the path keeps its own positions', () => {
  const layer = new PathLayer();
  const op = run('op', [1, 2, 3, 4, 5], [{move:'cut', feed:800}, {move:'plunge', feed:200}, {move:'rapid', feed:0}, {move:'lead', feed:800}, {move:'mystery', feed:800}]);
  layer.put(op);
  const drawn = layer.ops.get('op');
  const weight = (rapid) => rapid ? Math.round(.65*255) : 255;
  assert.deepEqual(tints(drawn), [
    [...bytes(MOVES.cut.color), 255], [...bytes(MOVES.plunge.color), 255], [...bytes(MOVES.rapid.color), weight(true)],
    [...bytes(MOVES.lead.color), 255], [...bytes(MOVES.cut.color), 255],
  ]);
  const geometry = drawn.edge.geometry;
  const {start, end, tint, segment, position} = geometry.attributes;
  for (let i = 0; i < drawn.n; i++) {
    const v = i*4;
    // The rapid contributes only after all cuts have had a chance to draw.
    const draw = [0,1,4,2,3][i];
    assert.deepEqual([...geometry.index.array.slice(draw*6, draw*6+6)], [v,v+1,v+2,v,v+2,v+3]);
    for (let j = 0; j < 4; j++) {
      const corner = v+j;
      assert.equal(segment.getX(corner), i);
      assert.deepEqual([position.getX(corner), position.getY(corner)], [[0,-1],[0,1],[1,1],[1,-1]][j]);
      assert.deepEqual([...tint.array.slice(corner*4, corner*4+4)], tints(drawn)[i]);
      assert.deepEqual([start.getX(corner), start.getY(corner), start.getZ(corner),
        end.getX(corner), end.getY(corner), end.getZ(corner)], [...op.positions.slice(i*6,i*6+6)]);
    }
  }
  assert.equal(drawn.core.geometry, geometry);
});

test('the playback bar names each move in the colour its path is drawn in', () => {
  for (const [name, {color}] of Object.entries(MOVES)) assert.equal(moveCss(name), `#${color.toString(16).padStart(6, '0')}`);
  assert.equal(moveCss('unknown'), moveCss('cut'));
  assert.equal(new Set(Object.values(MOVES).map((m) => m.color)).size, Object.keys(MOVES).length);
});

// WCAG contrast between two sRGB colours.
const luminance = (hex) => bytes(hex).map((v) => v/255).map((c) => c <= .04045 ? c/12.92 : ((c + .055)/1.055)**2.4).reduce((sum, c, i) => sum + c*[.2126, .7152, .0722][i], 0);
const contrast = (a, b) => { const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x); return (hi + .05)/(lo + .05); };

test('every move reads against its keyline and the dark background, and the keyline against every light face', () => {
  // The viewport's navy background, darkest to lightest.
  const background = [0x081528, 0x0f2647, 0x1d4273];
  // What a path crosses besides the background: the part, its picks, stock.
  const light = [0xc9d3e0, 0x8d99ad, PICKS.saved, PICKS.draft, PICKS.proposed, 0xf5a524];
  // Ahead of the playhead each colour is faded toward white; it must still read.
  const faded = (hex) => bytes(hex).map((v) => Math.round(v*AHEAD + 255*(1 - AHEAD))).reduce((h, v) => h*256 + v);
  for (const [name, {color}] of Object.entries(MOVES)) {
    for (const [look, c] of [['trail', color], ['ahead', faded(color)]]) {
      assert.ok(contrast(c, KEYLINE) >= 7, `${name} ${look} against its keyline`);
      for (const b of background) assert.ok(contrast(c, b) >= 4.5, `${name} ${look} against ${b.toString(16)}`);
    }
  }
  for (const face of light) assert.ok(contrast(KEYLINE, face) >= 4.5, `keyline against ${face.toString(16)}`);
});

test('the playhead moves the trail by segment time, without touching the geometry', () => {
  // Segments of 1, 2, 3 and 4 mm at 1000 mm/min: the trail ends at 10, 30, 60 and 100% of the path's time.
  const layer = new PathLayer();
  layer.put(run('op', [1, 2, 3, 4], Array(4).fill({move:'cut', feed:1000})));
  layer.setTimes(new Map([['op', {t0:10, t1:20}]]));
  const op = layer.ops.get('op'), geometry = op.edge.geometry;
  const versions = Object.values(geometry.attributes).map((a) => (a.data ?? a).version);
  const done = (t) => { layer.focus('op', t); return op.uniforms.done.value; };
  assert.deepEqual([5, 10, 10.5, 12, 13.1, 15.99, 16.01, 19.99, 20, 30, null].map(done), [0, 0, 0, 1, 2, 2, 3, 3, 4, 4, 4]);
  assert.deepEqual(Object.values(geometry.attributes).map((a) => (a.data ?? a).version), versions);
  assert.equal(op.edge.geometry, geometry);

  // A different path: equal lengths, but a slow plunge and a rapid. The
  // plunge's mm takes 10 times a cut's; the rapid's, a fifth of it.
  layer.put(run('mix', [5, 5, 5], [{move:'plunge', feed:100}, {move:'rapid', feed:0}, {move:'cut', feed:1000}]));
  layer.setTimes(new Map([['mix', {t0:0, t1:1}]]));
  const mix = layer.ops.get('mix');
  const share = [5/100, 5/5000, 5/1000], total = share.reduce((a, b) => a + b);
  assert.ok(Math.abs(layer.seconds('mix') - total*60) < 1e-9);
  layer.focus('mix', (share[0] + share[1]/2)/total);
  assert.equal(mix.uniforms.done.value, 1);
  layer.focus('mix', (share[0] + share[1] + 1e-6)/total);
  assert.equal(mix.uniforms.done.value, 2);
  // Focus moves with the path: the old one hides.
  assert.equal(op.core.visible, false);
});

test('picking lets selected faces show through, ahead of and behind the playhead', () => {
  const layer = new PathLayer();
  layer.put(path('a', 3));
  layer.focus('a', 0);
  const [trail, ahead, edge] = LOOKS.shown;
  assert.deepEqual(layer.ops.get('a').uniforms.look.value.toArray(), [trail, ahead, edge]);
  layer.quiet(true);
  const quiet = layer.ops.get('a').uniforms.look.value.toArray();
  assert.deepEqual(quiet, LOOKS.quiet);
  // Both passes together leave at least half the face colour while picking.
  assert.ok((1-quiet[0])*(1-quiet[2]) >= .5);
  for (const [i, v] of quiet.entries()) assert.ok(v < LOOKS.shown[i] && v > 0 && v <= .5);
  assert.ok(quiet[0] > quiet[1] && quiet[1] > quiet[2]);
  // A path made while picking takes the picking look, and loses it after.
  layer.put(path('b', 2));
  assert.deepEqual(layer.ops.get('b').uniforms.look.value.toArray(), LOOKS.quiet);
  layer.quiet(false);
  for (const id of ['a', 'b']) assert.deepEqual(layer.ops.get(id).uniforms.look.value.toArray(), LOOKS.shown);
  // Progress reads by width: the trail is a fifth wider than what lies
  // ahead, at least half a pixel at a pixel ratio of 1, and its keyline
  // is thinner than either core.
  assert.ok(WIDTH.trail >= 1.2*WIDTH.ahead && WIDTH.trail - WIDTH.ahead >= .5);
  assert.ok(WIDTH.edge < WIDTH.ahead/2);
});

test('density responds to zoom and the setup transform, independent of travel and tessellation', () => {
  const camera = new THREE.PerspectiveCamera(90,1,.1,1000);
  camera.position.z = 100;
  camera.updateMatrixWorld();
  const setup = new THREE.Matrix4();
  function raster(pieces, far) {
    const layer = new PathLayer(), positions = [];
    for (let y = -5; y <= 5; y += .25) {
      for (let x = 0; x < pieces; x++) positions.push(20*x/pieces, y, 0, 20*(x+1)/pieces, y, 0);
    }
    const n = positions.length/6;
    positions.push(20,5,0,far,100,500);
    layer.put({id:'a', positions, motions:[{segments:n,move:'cut'}, {segments:1,move:'rapid'}]});
    const {core,uniforms} = layer.ops.get('a');
    const version = core.geometry.index.version;
    return (ratio = 1) => {
      core.matrixWorld.copy(setup);
      core.onBeforeRender({getDrawingBufferSize:v => v.set(800*ratio,800*ratio), getPixelRatio:()=>ratio},null,camera);
      assert.equal(core.geometry.index.version,version);
      return uniforms.detail.value;
    };
  }
  const a = raster(1,20), b = raster(8,5000);
  assert.equal(a(),0);
  camera.position.z = 30;
  camera.updateMatrixWorld();
  assert.ok(a() > 0 && a() < 1);
  assert.equal(a(),b(2));
  camera.position.z = 8;
  camera.updateMatrixWorld();
  assert.equal(a(),1);
  setup.makeRotationX(Math.PI/2);
  assert.equal(a(),0);
  // A single edge-on profile and empty cutting bounds retain full weight.
  const box = new THREE.Box3(new THREE.Vector3(),new THREE.Vector3(40,0,0));
  assert.equal(pathDetail(box,40)(setup,camera,800),1);
  assert.equal(pathDetail(new THREE.Box3(),0)(setup,camera,800),1);
});

test('travel gives way to cutting without hiding entries, reordering the clock or moving the focus', () => {
  const layer = new PathLayer();
  const moves = ['rapid','plunge','cut','link','lead','ramp','retract'];
  layer.put(run('op',[100,1,5,2,3,4,50],moves.map(move=>({move,feed:500}))));
  layer.focus('op',null);
  const {core,uniforms, cumulative} = layer.ops.get('op');
  assert.deepEqual([...core.geometry.index.array].filter((_,i)=>i%6===0).map(n=>n/4),[1,2,4,5,0,3,6]);
  assert.deepEqual(tints(layer.ops.get('op')).map(t=>t[3]<255),[true,false,false,true,false,false,true]);
  assert.deepEqual([layer.cutBounds().min.x,layer.cutBounds().max.x],[100,115]);
  assert.deepEqual([layer.focusBounds().min.x,layer.focusBounds().max.x],[0,165]);
  const original = cumulative.slice();
  layer.travel.value = false;
  assert.equal(uniforms.travel.value,false);
  assert.deepEqual(cumulative,original);
  layer.put(run('op',[11],[{move:'rapid'}]));
  assert.equal(layer.ops.get('op').uniforms.travel.value,false);
  assert.equal(layer.cutBounds(),null);
});

test('overlapping operations share one opacity cap per stroke and outline, ghosts get their own', () => {
  const bits = (ghost, multisample) => {
    const layer = new PathLayer({ghost,multisample});
    layer.set([path('a',3),path('b',8)]);
    return ['edge','core'].map(role=>{
      const m = layer.ops.get('a')[role].material;
      assert.equal(m.stencilWrite,true);
      assert.equal(m.stencilFunc,THREE.NotEqualStencilFunc);
      assert.equal(m.stencilZPass,THREE.ReplaceStencilOp);
      assert.equal('MULTISAMPLE' in m.defines,multisample);
      assert.equal(m.stencilRef,layer.ops.get('b')[role].material.stencilRef);
      assert.equal(m.stencilFuncMask,m.stencilRef);
      assert.equal(m.stencilWriteMask,m.stencilRef);
      return m.stencilRef;
    });
  };
  const all = [...bits(false,true),...bits(true,false)];
  let mask = 0;
  for (const bit of all) {
    assert.ok(bit > 0 && bit < 256);
    assert.equal(mask & bit,0);
    mask |= bit;
  }
});

test('a ghost draws every path whole in one colour, and picking leaves it alone', () => {
  const layer = new PathLayer({ghost:true});
  layer.set([run('a', [1, 1], [{move:'cut', feed:1000}, {move:'plunge', feed:100}]), run('b', [2], [{move:'lead', feed:1000}])]);
  layer.focus(null);
  for (const op of layer.ops.values()) {
    assert.equal(op.edge.visible && op.core.visible, true);
    assert.equal(op.uniforms.done.value, op.n);
    assert.equal(new Set(tints(op).map((t) => t.slice(0, 3).join())).size, 1);
    assert.deepEqual(op.uniforms.look.value.toArray(), LOOKS.ghost);
  }
  assert.notDeepEqual(tints(layer.ops.get('a'))[0].slice(0, 3), bytes(MOVES.cut.color));
  layer.quiet(true);
  assert.deepEqual(layer.ops.get('a').uniforms.look.value.toArray(), LOOKS.ghost);
});

test('keyline then colour, behind the part, sized from the renderer at any pixel ratio', () => {
  const layer = new PathLayer();
  layer.put(path('a', 2));
  const {edge, core, uniforms} = layer.ops.get('a');
  // The keyline is drawn first, both are seen through and hidden by what is nearer.
  assert.ok(edge.renderOrder < core.renderOrder);
  // Flat quads seen from either side, drawn in one pass each.
  for (const m of [edge, core]) assert.ok(m.material.transparent && m.material.depthTest && !m.material.depthWrite && m.material.forceSinglePass);
  assert.equal(edge.material.defines.KEYLINE, '');
  assert.equal(core.material.defines.KEYLINE, undefined);
  assert.equal(edge.material.uniforms, core.material.uniforms);
  // Paths are never picked.
  const hits = [];
  edge.raycast(new THREE.Raycaster(), hits);
  assert.equal(hits.length, 0);
  for (const [w, h, ratio] of [[800, 600, 1], [1600, 1200, 2], [1201, 803, 1.5]]) {
    const renderer = {getDrawingBufferSize:(v) => v.set(w, h), getPixelRatio:() => ratio};
    core.onBeforeRender(renderer);
    assert.deepEqual([...uniforms.screen.value.toArray(), uniforms.ratio.value], [w, h, ratio]);
  }
});

test('focus bounds are the focused path box; dropping a path frees its geometry and materials', () => {
  const layer = new PathLayer();
  const op = {id:'a', positions:new Float32Array([-3, 2, 5, 4, -1, 0, 4, -1, 0, 1, 7, -2]), kinds:['feed', 'feed'], motions:[{segments:2, feed:500, move:'cut'}]};
  layer.put(op);
  assert.equal(layer.focusBounds(), null);
  layer.focus('a', null);
  const box = layer.focusBounds();
  assert.deepEqual([box.min.toArray(), box.max.toArray()], [[-3, -1, -2], [4, 7, 5]]);
  const {edge, core} = layer.ops.get('a');
  let freed = 0;
  for (const thing of [edge.geometry, edge.material, core.material]) thing.addEventListener('dispose', () => freed++);
  layer.set([path('b', 1)]);
  assert.equal(freed, 3);
  assert.equal(layer.focused, 'a'); // The requested path is pending.
  assert.equal(layer.focusBounds(), null);
  assert.equal(layer.ops.get('b').core.visible, false);
  assert.equal(layer.group.children.length, 2);
  assert.ok(!layer.group.children.includes(edge) && !layer.group.children.includes(core));
});

test('long paths retain the last quad across the 16-bit primitive restart index', () => {
  const layer = new PathLayer();
  for (const n of [16383, 16384, 22382]) {
    layer.put(path('many', n));
    const {index, attributes} = layer.ops.get('many').edge.geometry;
    assert.equal(index.count, 6*n);
    assert.equal(index.getX(index.count-1), 4*n-1);
    assert.equal(attributes.end.getZ(4*n-1), 6*n-1);
    assert.equal(attributes.segment.getX(4*n-1), n-1);
    assert.ok(index.array instanceof (n < 16384 ? Uint16Array : Uint32Array));
  }
});
