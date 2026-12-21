// While the playhead plays or is scrubbed, the tool draws a short bright
// trail of the moves the simulation made over the last second, and its path
// stays behind as fainter context. The trail is read from the setup's own
// timeline: it lies on the moves (arcs and rotary turns followed, two moves
// never joined), ends at the tool, and stops at a dwell's start, a tool
// change and the setup's first move. Opening, holding, picking or showing
// a path whole puts the plain path back.
import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';

import { atTime, buildTimeline, jointsAt, poseAt } from '../sim.js';
import { MOVES } from '../view/moves.js';
import { CONTEXT, LOOKS, PATH_ORDER, PathLayer, RAPID_WEIGHT, WIDTH, context } from '../view/paths.js';
import { TRAIL, Trail, headAt, trailPieces } from '../view/trail.js';

globalThis.document ??= {createElement() { return {getContext() { return null; }}; }};
const { Viewport } = await import('../view/viewport.js');

const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
const NAMES = ['cut', 'link', 'rapid'];
const segment = (t0, t1, from, to, extras = {}) => ({t0, t1, from, to, kind:1, op:0, tool:0, line:1, move:'cut', ...extras});

function timelineFor(moves, {joints = ['x','y','z'], kinematics = {kind:'xyz', workFromPart:identity, rotary:[]}, total = moves.at(-1)?.t1 ?? 0, ops = ['op']} = {}) {
  const column = (name) => moves.map((m) => m[name]);
  const arc = {index:[], center:[], normal:[], sweep:[]};
  moves.forEach((m, i) => {
    if (!m.arc) return;
    arc.index.push(i); arc.center.push(...m.arc.center); arc.normal.push(...m.arc.normal); arc.sweep.push(m.arc.sweep);
  });
  return buildTimeline({total, joints, kinematics, tools:[{id:'T1'}, {id:'T2'}], problems:[], ops:ops.map((id) => ({id, t0:0, t1:total})),
    segments:{count:moves.length, arc, t0:column('t0'), t1:column('t1'), kind:column('kind'), op:column('op'), tool:column('tool'),
      line:column('line'), from:column('from').flat(), to:column('to').flat(), move:moves.map((m) => NAMES.indexOf(m.move)), moves:NAMES}});
}

// Scratch a trail is drawn from, as the Trail keeps it.
const scratch = (cap = TRAIL.cap) => ({cap, ends:new Float32Array(cap*6), tint:new Uint8Array(cap*4), age:new Float32Array(cap),
  walk:{index:new Int32Array(cap), low:new Float64Array(cap), high:new Float64Array(cap), count:new Int32Array(cap)}, joints:new Float64Array(0)});
// The trail at setup time t, on whichever toolpath `atTime` finds there.
const piecesAt = (timeline, t, out) => trailPieces(timeline, headAt(timeline, t), out);
const pieces = (out, n) => Array.from({length:n}, (_, i) => [...out.ends.slice(i*6, i*6 + 6)]);
const near = (a, b, tol = 1e-4) => a.length === b.length && a.every((v, i) => Math.abs(v - b[i]) < tol);
const bytes = (hex) => [hex >> 16 & 255, hex >> 8 & 255, hex & 255];
const tip = (timeline, t) => { const head = atTime(timeline, t); return poseAt(timeline, jointsAt(timeline, head), 'part', head.index).tip; };
const length = ([a, b, c, d, e, f]) => Math.hypot(d - a, e - b, f - c);

// A cut along x at 10 mm/s, a link along y at 10 mm/s, a rapid up at 15 mm/s.
const straight = () => timelineFor([
  segment(0, 2, [0,0,0], [20,0,0]),
  segment(2, 3, [20,0,0], [20,10,0], {move:'link'}),
  segment(3, 5, [20,10,0], [20,10,30], {kind:0, move:'rapid'}),
]);

test('the trail is the last second of straight moves, each move on its own, coloured by its kind', () => {
  const timeline = straight(), out = scratch();
  let n = piecesAt(timeline, 2.5, out);
  assert.equal(n, 2);
  assert.ok(near(pieces(out, n)[0], [15,0,0, 20,0,0]) && near(pieces(out, n)[1], [20,0,0, 20,5,0]));
  assert.ok(near([...out.age.slice(0, 2)], [.75, .25]));
  assert.deepEqual([...out.tint.slice(0, 8)], [...bytes(MOVES.cut.color), 255, ...bytes(MOVES.link.color), 255]);
  // First frame: nothing behind the tool yet, though the trail is drawn.
  assert.equal(piecesAt(timeline, 0, out), 0);
  // On a move's first instant only the move before is behind it.
  n = piecesAt(timeline, 2, out);
  assert.ok(n === 1 && near(pieces(out, 1)[0], [10,0,0, 20,0,0]));
  // Exactly a second into a move, the one before is out of the window.
  n = piecesAt(timeline, 3, out);
  assert.ok(n === 1 && near(pieces(out, 1)[0], [20,0,0, 20,10,0]));
  // Last frame, and past it: the rapid's last second, narrower.
  for (const t of [5, 7]) {
    n = piecesAt(timeline, t, out);
    assert.ok(n === 1 && near(pieces(out, 1)[0], [20,10,15, 20,10,30]));
    assert.deepEqual([...out.tint.slice(0, 4)], [...bytes(MOVES.rapid.color), RAPID_WEIGHT]);
  }
});

test('at every instant the trail covers the distance moved in the last second and ends at the tool', () => {
  const timeline = straight(), out = scratch();
  // Distance along the program at time t, from the feeds alone.
  const travelled = (t) => t <= 2 ? 10*t : t <= 3 ? 20 + 10*(t - 2) : 30 + 15*(Math.min(t, 5) - 3);
  for (let t = 0; t <= 5.0001; t += .05) {
    const n = piecesAt(timeline, t, out), drawn = pieces(out, n);
    const sum = drawn.reduce((s, p) => s + length(p), 0);
    assert.ok(Math.abs(sum - (travelled(t) - travelled(Math.max(0, t - 1)))) < 1e-3, `length at ${t}`);
    if (n) assert.ok(near(drawn.at(-1).slice(3), tip(timeline, t)), `ends at the tool at ${t}`);
    // Ages run oldest first, within the window.
    for (let i = 0; i < n; i++) assert.ok(out.age[i] >= 0 && out.age[i] <= 1 && (i === 0 || out.age[i] <= out.age[i-1]));
  }
});

test('a dwell, a jump between moves, a tool change and missing simulation each bound the trail', () => {
  const out = scratch();
  // A two-second dwell between moves: nothing moved during it.
  const dwell = timelineFor([segment(0, 1, [0,0,0], [10,0,0]), segment(3, 4, [10,0,0], [10,10,0])]);
  assert.equal(piecesAt(dwell, 2, out), 0);
  assert.ok(piecesAt(dwell, 1.5, out) === 1 && near(pieces(out, 1)[0], [5,0,0, 10,0,0]));
  assert.ok(piecesAt(dwell, 3.5, out) === 1 && near(pieces(out, 1)[0], [10,0,0, 10,5,0]));
  // A move that starts away from where the last ended is never joined to it.
  const jump = timelineFor([segment(0, 1, [0,0,0], [10,0,0]), segment(1, 2, [50,50,0], [60,50,0])]);
  const n = piecesAt(jump, 1.5, out);
  assert.equal(n, 2);
  assert.ok(near(pieces(out, n)[0], [5,0,0, 10,0,0]) && near(pieces(out, n)[1], [50,50,0, 55,50,0]));
  // A tool change ends it: the trail is the cutter's own.
  const change = timelineFor([segment(0, 1, [0,0,0], [10,0,0]), segment(1, 2, [10,0,0], [10,10,0], {tool:1})]);
  assert.ok(piecesAt(change, 1.5, out) === 1 && near(pieces(out, 1)[0], [10,0,0, 10,5,0]));
  // Past a partial simulation, without one, or with no moves: none can be drawn.
  const partial = straight();
  partial.partial = true; partial.total = 4;
  assert.equal(piecesAt(partial, 4.5, out), -1);
  assert.ok(piecesAt(partial, 3.5, out) > 0);
  assert.equal(piecesAt(null, 1, out), -1);
  assert.equal(piecesAt(timelineFor([]), 0, out), -1);
  assert.equal(piecesAt(straight(), null, out), -1);
});

test('an arc and a rotary turn are followed, not cut across', () => {
  const out = scratch();
  // Half a circle of radius 10 about the origin in one second.
  const arc = timelineFor([segment(0, 1, [10,0,0], [-10,0,0], {kind:3, arc:{center:[0,0,0], normal:[0,0,1], sweep:Math.PI}})]);
  for (const [t, count, end] of [[1, 36, [-10,0,0]], [.5, 18, [0,10,0]]]) {
    const n = piecesAt(arc, t, out), drawn = pieces(out, n);
    assert.equal(n, count);
    for (const p of drawn) for (const k of [0, 3]) assert.ok(Math.abs(Math.hypot(p[k], p[k+1]) - 10) < 1e-4 && Math.abs(p[k+2]) < 1e-9);
    for (let i = 1; i < n; i++) assert.ok(near(drawn[i].slice(0, 3), drawn[i-1].slice(3)));
    assert.ok(near(drawn[0].slice(0, 3), [10,0,0]) && near(drawn.at(-1).slice(3), end));
  }
  // A table turning 90° about X under a still spindle: in the part the tool
  // runs a quarter circle about the axis, 10 from it.
  const rotary = {name:'A', axis:[1,0,0], center:[0,0,0], sign:1, moves:'table', wrapped:false, min:-999, max:999};
  const turn = timelineFor([segment(0, 1, [0,10,0,0], [0,10,0,90])],
    {joints:['x','y','z','a'], kinematics:{kind:'xyza', workFromPart:identity, rotary:[rotary]}});
  const n = piecesAt(turn, 1, out), drawn = pieces(out, n);
  assert.equal(n, 45);
  for (const p of drawn) for (const k of [0, 3]) assert.ok(Math.abs(p[k]) < 1e-9 && Math.abs(Math.hypot(p[k+1], p[k+2]) - 10) < 1e-4);
  const [a, b] = [drawn[0].slice(1, 3), drawn.at(-1).slice(4, 6)];
  assert.ok(Math.abs(a[0]*b[0] + a[1]*b[1]) < 1e-3, 'a quarter turn');
  assert.ok(near(drawn.at(-1).slice(3), tip(turn, 1)));
});

// A fine zigzag of `count` moves of a millisecond each: a thousand a second.
function dense(count) {
  const moves = [];
  for (let i = 0; i < count; i++) moves.push(segment(i/1000, (i + 1)/1000, [i % 2 ? 10 : 0, i*.01, 0], [i % 2 ? 0 : 10, (i + 1)*.01, 0]));
  return timelineFor(moves);
}

test('a dense trail keeps its newest moves up to its cap, and costs the window, not the program', () => {
  const timeline = dense(200000);
  const small = scratch(256);
  const n = piecesAt(timeline, 100.5, small);
  assert.equal(n, 256);
  assert.ok(near(pieces(small, n).at(-1).slice(3), tip(timeline, 100.5)));
  // The oldest piece kept is 256 moves back.
  assert.ok(Math.abs(small.age[0] - (256 - .5)/1000) < 1e-6);

  const trail = new Trail();
  const arrays = [trail.ends, trail.tint, trail.age], geometry = trail.geometry;
  const started = performance.now();
  for (let k = 0; k < 120; k++) {
    assert.equal(trail.show(timeline, headAt(timeline, 1 + k*1.6, 'op')), true);
    // A second of moves, one cut short at each end of the window.
    assert.ok(geometry.instanceCount >= 1000 && geometry.instanceCount <= 1001);
  }
  const mean = (performance.now() - started)/120;
  assert.ok(mean < 6, `mean ${mean.toFixed(2)} ms a frame`);
  // Same buffers and geometry every frame; only the pieces drawn are sent.
  assert.deepEqual([trail.ends, trail.tint, trail.age], arrays);
  assert.equal(trail.geometry, geometry);
  const drawn = geometry.instanceCount;
  assert.deepEqual(trail.buffers.map((b) => b.updateRanges[0].count), [6*drawn, 4*drawn, drawn]);
});

test('the trail draws in one keyline and one colour pass over its path, never picked, and frees what it made', () => {
  const trail = new Trail(16);
  const [edge, core] = trail.meshes;
  assert.ok(edge.renderOrder < core.renderOrder && trail.group.renderOrder === PATH_ORDER);
  assert.equal(edge.material.defines.KEYLINE, '');
  for (const m of trail.meshes) assert.ok(m.material.transparent && m.material.depthTest && !m.material.depthWrite);
  const hits = [];
  core.raycast(new THREE.Raycaster(), hits);
  assert.equal(hits.length, 0);
  const timeline = straight();
  assert.equal(trail.show(timeline, headAt(timeline, 2.5)), true);
  assert.ok(trail.group.visible && trail.geometry.instanceCount === 2);
  // At the first frame it is on, with nothing to draw yet; where no simulation reaches, off.
  assert.ok(trail.show(timeline, headAt(timeline, 0)) && !trail.group.visible);
  assert.ok(!trail.show(null, null) && !trail.group.visible && trail.geometry.instanceCount === 0);
  // A bright core between 2.5 and 3 px over a keyline at least a pixel each
  // side, wider than any path behind it, its old end still over half strength.
  assert.ok(TRAIL.width >= 2.5 && TRAIL.width <= 3 && TRAIL.edge >= 1 && TRAIL.seconds === 1 && TRAIL.tail >= .5);
  assert.ok(WIDTH.trail*CONTEXT.sparse.lineScale < TRAIL.width && WIDTH.trail < TRAIL.width);
  let freed = 0;
  for (const thing of [trail.geometry, edge.material, core.material]) thing.addEventListener('dispose', () => freed++);
  trail.dispose();
  assert.equal(freed, 3);
});

// Straight passes `passes` times across a 10 mm box, along x.
function zigzag(id, passes) {
  const positions = new Float32Array(passes*6);
  for (let i = 0; i < passes; i++) positions.set([i % 2 ? 10 : 0, i*.01, 0, i % 2 ? 0 : 10, (i + 1)*.01, 0], i*6);
  return {id, positions, kinds:Array(passes).fill('feed'), motions:[{segments:passes, feed:1000, move:'cut'}]};
}

test('behind a trail a path is narrower and fainter, the denser the fainter, by uniforms alone', () => {
  const layer = new PathLayer();
  for (const [id, passes] of [['sparse', 1], ['mid', 25], ['dense', 400]]) layer.put(zigzag(id, passes));
  const op = (id) => layer.ops.get(id);
  const versions = Object.values(op('dense').edge.geometry.attributes).map((a) => (a.data ?? a).version);
  layer.subdue(true);
  const alpha = (id) => op(id).uniforms.look.value.x, width = (id) => op(id).uniforms.lineScale.value;
  // The ends of the scale: a single pass and 400 passes over a 10 mm box.
  assert.ok(Math.abs(alpha('sparse') - CONTEXT.sparse.alpha) < 1e-6 && Math.abs(alpha('dense') - CONTEXT.dense.alpha) < 1e-6);
  assert.ok(Math.abs(width('sparse') - CONTEXT.sparse.lineScale) < 1e-6 && Math.abs(width('dense') - CONTEXT.dense.lineScale) < 1e-6);
  // Monotone between, in opacity, keyline and width.
  for (const k of [0, 2]) assert.ok(op('sparse').uniforms.look.value.toArray()[k] > op('mid').uniforms.look.value.toArray()[k]
    && op('mid').uniforms.look.value.toArray()[k] > op('dense').uniforms.look.value.toArray()[k]);
  assert.ok(width('sparse') > width('mid') && width('mid') > width('dense'));
  assert.deepEqual(op('mid').uniforms.look.value.toArray(), context(op('mid').passes).look);
  for (const id of ['sparse', 'mid', 'dense']) {
    const [past, ahead, edge] = op(id).uniforms.look.value.toArray();
    // Still there: never below the dense floor; ahead and keyline no stronger than past.
    assert.ok(past >= CONTEXT.dense.alpha - 1e-9 && ahead <= past && edge < past && edge > .05);
  }
  // A sparse path stays well readable; a dense one recedes under the trail:
  // its widest line well under the trail's core, the trail's keyline wider still.
  assert.ok(CONTEXT.sparse.alpha >= .65 && CONTEXT.dense.alpha <= .25);
  assert.ok(WIDTH.trail*CONTEXT.dense.lineScale <= TRAIL.width*.45);
  // A path made while subdued is subdued.
  layer.put(zigzag('late', 1));
  assert.equal(op('late').uniforms.lineScale.value, CONTEXT.sparse.lineScale);
  // Picking takes the picking look, plain widths; off again, the context look returns.
  layer.quiet(true);
  assert.deepEqual(op('dense').uniforms.look.value.toArray(), LOOKS.quiet);
  assert.equal(op('dense').uniforms.lineScale.value, 1);
  layer.quiet(false);
  assert.equal(op('dense').uniforms.lineScale.value, CONTEXT.dense.lineScale);
  // Off: plain again, nothing per segment touched.
  layer.subdue(false);
  for (const id of ['sparse', 'dense', 'late']) {
    assert.deepEqual(op(id).uniforms.look.value.toArray(), LOOKS.shown);
    assert.equal(op(id).uniforms.lineScale.value, 1);
  }
  assert.deepEqual(Object.values(op('dense').edge.geometry.attributes).map((a) => (a.data ?? a).version), versions);
  // A ghost is never subdued.
  const ghost = new PathLayer({ghost:true});
  ghost.put(zigzag('g', 400));
  ghost.subdue(true);
  assert.deepEqual(ghost.ops.get('g').uniforms.look.value.toArray(), LOOKS.ghost);
});

// A viewport without a renderer: one setup, `top`, with a path and its simulation.
function viewport() {
  const v = Object.create(Viewport.prototype);
  Object.assign(v, {setups:new Map(), work:new THREE.Group(), fixtures:new THREE.Group(), stage:new THREE.Group(), tool:new THREE.Group(),
    head:new THREE.Group(), toolModels:new Map(), layers:{paths:true, stock:true, fixtures:true}, view:'part', active:'top',
    pose:{tip:[0,0,0], axis:[0,0,1]}, lit:[[], [], []], litMeshes:[], working:[], dimTarget:0, need:false});
  const s = v.setup('top');
  s.paths.put(zigzag('op', 400));
  s.paths.setTimes(new Map([['op', {t0:0, t1:5}]]));
  v.setTimeline('top', straight());
  return {v, s};
}
const state = (s) => ({trail:s.trail.group.visible, subdued:s.paths.ops.get('op').uniforms.lineScale.value < 1});

test('playback and scrubbing draw the trail; opening, holding, picking or a whole path put the plain path back', () => {
  const {v, s} = viewport();
  // A playhead set by the app alone (a toolpath opened, the clock laid out) is plain.
  v.setPlayhead('top', 2.5, 'op');
  assert.deepEqual(state(s), {trail:false, subdued:false});
  v.reveal();
  v.setPlayhead('top', 2.5, 'op');
  assert.deepEqual(state(s), {trail:true, subdued:true});
  assert.equal(s.trail.geometry.instanceCount, 2);
  // A scrub back: the second before the new place, nothing carried over.
  v.setPlayhead('top', 1.2, 'op');
  assert.ok(near(pieces(s.trail, s.trail.geometry.instanceCount)[0], [2,0,0, 12,0,0]));
  // The first frame: on, with nothing behind the tool yet.
  v.setPlayhead('top', 0, 'op');
  assert.deepEqual(state(s), {trail:false, subdued:true});
  // Opening a toolpath.
  v.setPlayhead('top', 2.5, 'op');
  v.emphasize();
  assert.deepEqual(state(s), {trail:false, subdued:false});
  v.setPlayhead('top', 2.6, 'op');
  assert.deepEqual(state(s), {trail:false, subdued:false});
  // Picking on the part.
  v.reveal(); v.setPlayhead('top', 2.5, 'op');
  v.setPicking(true);
  assert.deepEqual(state(s), {trail:false, subdued:false});
  assert.deepEqual(s.paths.ops.get('op').uniforms.look.value.toArray(), LOOKS.quiet);
  v.setPicking(false);
  // The path shown whole while it is made again.
  v.reveal(); v.setPlayhead('top', 2.5, 'op');
  v.showPath('top', 'op');
  assert.deepEqual(state(s), {trail:false, subdued:false});
  assert.equal(s.paths.ops.get('op').uniforms.done.value, 400);
  // The tool held at a toolpath's first cut to judge its reach.
  v.reveal(); v.setPlayhead('top', 2.5, 'op');
  v.preview = {setup:'top', op:'op'};
  v.holdTool();
  assert.deepEqual(state(s), {trail:false, subdued:false});
  // Playing again lets go of it.
  v.reveal(); v.setPlayhead('top', 2.7, 'op');
  assert.deepEqual(state(s), {trail:true, subdued:true});
  // Past what a partial simulation covers, and with none, the plain path.
  const partial = straight();
  partial.partial = true; partial.total = 2;
  v.setTimeline('top', partial);
  assert.deepEqual(state(s), {trail:false, subdued:false});
  v.setTimeline('top', straight());
  assert.deepEqual(state(s), {trail:true, subdued:true});
  v.setTimeline('top', null);
  assert.deepEqual(state(s), {trail:false, subdued:false});
});

// Toolpath A cuts along x with T1 and ends at 1 s; two moves that take no
// time (a retract with T1, then nothing) and B's first move with T2, away
// from where A ended, all start at that same instant.
const handover = (bStart = 1) => timelineFor([
  segment(0, 1, [0,0,0], [10,0,0], {op:0}),
  segment(1, 1, [10,0,0], [10,0,50], {op:-1, kind:0, move:'rapid'}),
  segment(1, 1, [10,0,50], [10,0,50], {op:-1, kind:0, move:'rapid', tool:1}),
  segment(bStart, bStart + 1, [40,40,0], [50,40,0], {op:1, tool:1, move:'link'}),
], {ops:['A', 'B']});

test('at the instant one toolpath hands over to the next, the head is on the toolpath asked for', () => {
  const timeline = handover();
  // Without a toolpath, and for an unknown one, the head is atTime's: B's first move, not yet begun.
  for (const op of [undefined, null, 'gone']) assert.deepEqual(headAt(timeline, 1, op), atTime(timeline, 1));
  assert.deepEqual(atTime(timeline, 1), {index:3, fraction:0, time:1});
  // A at its very end: its own last move, done; B: its first, not begun. The time stays.
  assert.deepEqual(headAt(timeline, 1, 'A'), {index:0, fraction:1, time:1});
  assert.deepEqual(headAt(timeline, 1, 'B'), {index:3, fraction:0, time:1});
  // Away from the instant nothing changes, whichever toolpath is named.
  for (const [t, op] of [[.5, 'B'], [1.5, 'A'], [0, 'B'], [2, 'A'], [9, 'A']]) assert.deepEqual(headAt(timeline, t, op), atTime(timeline, t));
  // With B starting later, atTime at A's end is the tool change that takes
  // no time, already with B's tool; A keeps its own last move.
  const gap = handover(1.5);
  assert.equal(gap.tool[atTime(gap, 1).index], 1);
  assert.deepEqual(headAt(gap, 1, 'A'), {index:0, fraction:1, time:1});
  assert.deepEqual(headAt(gap, 1.2, 'A'), atTime(gap, 1.2));
  // The trail ends with the toolpath asked for: A's last second; B, with a
  // new tool and nothing moved yet, none (nothing joined across).
  const out = scratch();
  let n = trailPieces(timeline, headAt(timeline, 1, 'A'), out);
  assert.ok(n === 1 && near(pieces(out, 1)[0], [0,0,0, 10,0,0]));
  n = trailPieces(timeline, headAt(timeline, 1, 'B'), out);
  assert.equal(n, 0);
  // Where the simulation does not reach, no head.
  const partial = handover();
  partial.partial = true; partial.total = 1.5;
  assert.equal(headAt(partial, 1.6, 'B'), null);
  assert.equal(headAt(null, 1, 'A'), null);
});

test('the toolpaths are looked up once per timeline, not every frame', () => {
  const timeline = handover();
  let reads = 0;
  timeline.ops = new Proxy(timeline.ops, {get(target, key) { reads++; return Reflect.get(target, key); }});
  headAt(timeline, 1, 'A');
  const first = reads;
  assert.ok(first > 0);
  for (let k = 0; k < 100; k++) headAt(timeline, 1, k % 2 ? 'A' : 'B');
  assert.equal(reads, first);
});

test('the viewport places tool, motion and trail on the toolpath asked for at its exact end', () => {
  const {v, s} = viewport();
  v.setTimeline('top', handover());
  v.reveal();
  v.setPlayhead('top', 1, 'A');
  assert.ok(near(v.pose.tip, [10,0,0]));
  assert.equal(v.toolKey, 'T1');
  assert.equal(v.motion.move, 'cut');
  assert.ok(s.trail.group.visible && near(pieces(s.trail, s.trail.geometry.instanceCount).at(-1).slice(3), [10,0,0]));
  v.setPlayhead('top', 1, 'B');
  assert.ok(near(v.pose.tip, [40,40,0]));
  assert.equal(v.toolKey, 'T2');
  assert.equal(v.motion.move, 'link');
  assert.ok(!s.trail.group.visible && s.trail.geometry.instanceCount === 0);
  // The same playhead, asked again after the clock or a pick changed: same answer.
  v.setTimeline('top', handover());
  v.setPicking(true); v.setPicking(false);
  v.reveal(); v.setPlayhead('top', 1, 'A');
  assert.ok(near(v.pose.tip, [10,0,0]) && v.toolKey === 'T1');
});

// The order the renderer draws transparent meshes in, as the vendored
// three.js sorts them: by the order of the nearest group above (or being)
// the mesh, then by the mesh's own; depth only breaks ties after both.
function drawOrder(root) {
  const out = [];
  (function walk(node, group) {
    if (node.isGroup) group = node.renderOrder;
    if (node.isMesh) out.push({mesh:node, group});
    for (const child of node.children) walk(child, group);
  })(root, 0);
  return out.sort((a, b) => a.group - b.group || a.mesh.renderOrder - b.mesh.renderOrder).map(({mesh}) => mesh);
}

test('in every setup the trail draws after its whole path, keyline then colour, still depth tested', () => {
  const {v, s} = viewport();
  const other = v.setup('side');
  other.paths.put(zigzag('op', 3));
  for (const setup of [s, other]) {
    const order = drawOrder(v.work).filter((m) => setup.group.getObjectById(m.id));
    const [edge, core] = setup.trail.meshes;
    const path = [...setup.paths.ops.values()].flatMap((op) => [op.edge, op.core]);
    assert.ok(path.length && path.every((m) => order.indexOf(m) < order.indexOf(edge)), 'over every path mesh');
    assert.equal(order.indexOf(core), order.indexOf(edge) + 1);
    assert.equal(setup.trail.group.parent, setup.paths.group);
    for (const m of [edge, core]) assert.ok(m.material.depthTest && !m.material.depthWrite);
  }
  // Placed anywhere, under groups of any order, it still sorts with the paths.
  const elsewhere = new THREE.Group();
  elsewhere.renderOrder = 99;
  const trail = new Trail(4), layer = new PathLayer();
  layer.put(zigzag('op', 3));
  elsewhere.add(trail.group);
  const scene = new THREE.Group();
  scene.add(layer.group, elsewhere);
  const order = drawOrder(scene);
  assert.deepEqual(order.slice(-2), trail.meshes);
  // The failure this guards against: a trail group at order 0 draws first.
  trail.group.renderOrder = 0;
  assert.deepEqual(drawOrder(scene).slice(0, 2), trail.meshes);
});

test('a setup taken away frees its trail with its paths', () => {
  const {v, s} = viewport();
  let freed = 0;
  for (const thing of [s.trail.geometry, ...s.trail.meshes.map((m) => m.material)]) thing.addEventListener('dispose', () => freed++);
  assert.ok(s.paths.group.children.includes(s.trail.group));
  v.clearSetups();
  assert.ok(freed >= 3 && !v.setups.size && !v.work.children.length);
});

test('selection controls paths independently of the tool tab, clock and incoming plans', () => {
  const {v, s} = viewport();
  const visible = () => [...s.paths.ops].filter(([, p]) => p.edge.visible && p.core.visible).map(([id]) => id);
  v.putPath('top', zigzag('finish', 20));
  v.setPlayhead('top', 2, 'op');
  assert.deepEqual(visible(), ['op', 'finish']);
  // Editing geometry, without a tool preview, behind another operation's fence.
  v.previewTool(null, 'finish');
  v.setPlayhead('top', 2, 'op');
  assert.deepEqual(visible(), ['finish']);
  v.showPath('top', 'op');
  assert.deepEqual(visible(), ['finish']);
  v.setPaths('top', [zigzag('op', 40)]);
  assert.deepEqual(visible(), []);
  v.putPath('top', zigzag('finish', 30));
  assert.deepEqual(visible(), ['finish']);
  v.reveal();
  v.setPlayhead('top', 2, 'op');
  assert.equal(s.trail.group.visible, false);
  v.previewTool(null, 'op');
  assert.deepEqual(visible(), ['op']);
  v.previewTool(null, null);
  assert.deepEqual(visible(), ['op', 'finish']);
  v.putPath('top', zigzag('third', 40));
  assert.deepEqual(visible(), ['op', 'finish', 'third']);
  assert.equal(s.paths.focusBounds(), null);
  v.setLayer('paths', false);
  v.previewTool(null, 'finish');
  assert.equal(s.paths.group.visible, false);
});

test('clearing a tool preview leaves an empty setup in view until an explicit scrub', () => {
  const {v} = viewport();
  v.marker = new THREE.Group();
  v.reveal();
  v.setPlayhead('top', 2.5, 'op');
  assert.equal(v.tool.visible, true);
  v.activate('back', false);
  v.previewTool({setup:'back', op:'draft'});
  assert.equal(v.active, 'back');

  v.previewTool(null, 'draft');
  assert.equal(v.active, 'back', 'clearing an editor preview cannot navigate to an older setup');
  assert.deepEqual(v.playhead, ['top', 2.5, 'op'], 'the clock stays at its last cut');
  assert.equal(v.tool.visible, false, 'a cutter from the previous setup stays hidden');

  v.reveal();
  v.setPlayhead('top', 1.2, 'op');
  assert.equal(v.active, 'top');
  assert.equal(v.tool.visible, true);
});

test('hiding static travel leaves replay intact and the cutter and path can be isolated separately', () => {
  const {v,s} = viewport();
  v.reveal();
  v.setPlayhead('top',2.5,'op');
  const trail = s.trail.geometry.instanceCount;
  assert.ok(trail && v.tool.visible);
  v.setLayer('travel',false);
  assert.equal(s.paths.ops.get('op').uniforms.travel.value,false);
  assert.equal(v.setup('other').paths.travel.value,false);
  v.setPlayhead('top',2.5,'op');
  assert.equal(s.trail.geometry.instanceCount,trail);
  assert.equal(s.trail.group.visible,true);
  v.setLayer('paths',false);
  assert.equal(s.paths.group.visible,false);
  assert.equal(v.tool.visible,true);
  v.setLayer('toolAssembly',false);
  v.setLayer('paths',true);
  v.setPlayhead('top',3,'op');
  assert.equal(v.tool.visible,false);
  assert.equal(s.paths.group.visible,true);
  assert.equal(s.paths.ops.get('op').uniforms.travel.value,false);
  v.setAngleTool([1,2,3],[0,0,1],{diameter:4,stickout:5});
  assert.equal(v.angleTool.visible,false);
  v.setLayer('toolAssembly',true);
  assert.equal(v.angleTool.visible,true);
  assert.equal(v.tool.visible,false);
  v.setAngleTool(null);
  assert.equal(v.tool.visible,true);
});

test('fit in an indexed view centres the actual cut and home keeps the full setup', () => {
  const {v,s} = viewport();
  v.stage.add(v.work);
  v.stage.position.set(-10,-20,0);
  v.work.rotation.x = Math.PI/2;
  v.work.position.set(1,2,3);
  v.camera = new THREE.PerspectiveCamera(30,1,.1,1000);
  v.cam = {th:1,ph:1,t:new THREE.Vector3(),r:300};
  v.lock = 'work';
  v.putPath('top',{id:'slot',positions:[-100,0,0, 2,6,7, 2,6,7, 6,6,7, 6,6,7, 6,0,300],
    kinds:['rapid','feed','rapid'],motions:[{segments:1,move:'rapid'},{segments:1,move:'cut'},{segments:1,move:'retract'}]});
  s.paths.focus('slot',null);
  v.fit();
  assert.ok(v.tween.b.t.distanceTo(new THREE.Vector3(-5,-25,9)) < 1e-9);
  assert.ok(v.tween.b.r > 7 && v.tween.b.r < 12);
  v.home();
  assert.ok(v.tween.b.r > 100);
  v.lock = 'tool';
  v.fit();
  assert.deepEqual(v.tween.b.t.toArray(),[0,0,6]);
});

test('starting another pick after scrubbing exposes the model without undoing a scrub on redraw', () => {
  const {v} = viewport();
  v.setPicking(true);
  v.reveal();
  assert.equal(v.revealed, true);
  v.setPicking(true, 'op/geometry');
  assert.equal(v.revealed, false);
  v.reveal();
  v.setPicking(true, 'op/geometry');
  assert.equal(v.revealed, true);
  v.setPicking(true, 'op/direction');
  assert.equal(v.revealed, false);
  v.reveal();
  v.setPicking(true, null);
  assert.equal(v.revealed, true, 'ending the pick alone leaves the view alone');
  v.setPicking(true, 'op/direction');
  assert.equal(v.revealed, false, 'a second pick in the same control is a new request');
});
