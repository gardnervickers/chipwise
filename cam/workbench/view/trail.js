// The cutter's trail: while the playhead plays or is scrubbed, the moves the
// simulation made over the last second behind the tool, drawn bright over
// the path, which then stays behind as context (paths.js). Read from the
// setup's own timeline, in the frame the tool is placed in, so it lies under
// the tool: arcs, splines and rotary moves are followed, each move is drawn
// on its own (two moves never joined) and a tool change ends it. It fades
// toward its old end; nothing moves but the playhead.
import * as THREE from 'three';
import { atTime, jointsAt, poseAt, sweepAt } from '../sim.js';
import { moveColor } from './moves.js';
import { LINE, NAVY, PATH_ORDER, RAPID_WEIGHT, fragmentShader, segmentQuad } from './paths.js';

// Seconds of machine time behind the tool; core and keyline widths in CSS
// pixels; opacity at its oldest end; the most pieces it is drawn in.
export const TRAIL = {seconds:1, width:3, edge:1, tail:.5, cap:2048};
// The finest an arc and a rotary move are followed: one piece per 5° of
// arc, and per 2° a rotary axis turns.
const ARC_STEP = Math.PI/36, ROTARY_STEP = 2;

const opIndexes = new WeakMap();

// The move at the playhead, as `atTime` finds it, but on the toolpath the
// playhead is on (`op`, its id): at an instant where one toolpath's last
// move ends and the next's first starts, or a tool change takes no time,
// the moves starting at that instant have not moved yet, so the playhead
// steps back over them to its own toolpath's. The time never changes.
// Null where the simulation does not reach t. The viewport places the tool,
// its motion and its trail from this one head.
export function headAt(timeline, t, op) {
  if (!timeline?.count || t == null || timeline.partial && t > timeline.total) return null;
  const head = atTime(timeline, t);
  if (op == null) return head;
  let ids = opIndexes.get(timeline);
  if (!ids) opIndexes.set(timeline, ids = new Map(timeline.ops.map((o, i) => [o.id, i])));
  const k = ids.get(op), {t0, t1, op:owner} = timeline, time = head.time;
  if (k === undefined || owner[head.index] === k) return head;
  for (let i = head.index; i > 0 && t0[i] >= time;) {
    if (owner[--i] !== k) continue;
    const length = t1[i] - t0[i];
    return {index:i, fraction:time >= t1[i] ? 1 : Math.max(0, Math.min(1, (time - t0[i])/length)), time};
  }
  return head;
}

const glsl = (n) => n.toFixed(4);
const vertexShader = `attribute vec3 start; attribute vec3 end; attribute vec4 tint; attribute float age;
  ${LINE}
  void main() {
    float strength = mix(.4, 1., tint.a)*mix(1., ${glsl(TRAIL.tail)}, age);
    float r = ${glsl(TRAIL.width)}*tint.a*ratio*.5;
    #ifdef KEYLINE
    r += ${glsl(TRAIL.edge)}*tint.a*ratio;
    shade = vec4(${NAVY}, strength);
    #else
    shade = vec4(tint.rgb, strength);
    #endif
    place(start, end, r);
  }`;

// Pieces to follow fraction `span` of move i: one for a straight move, more
// along an arc, a spline or a turn of a rotary axis.
function steps(timeline, i, span) {
  let n = 1;
  const sweep = sweepAt(timeline, i);
  if (sweep) n = Math.max(n, Math.ceil(Math.abs(sweep)*span/ARC_STEP));
  const spline = timeline.splineSteps?.[i];
  if (spline) n = Math.max(n, Math.ceil(spline*span));
  const o = i*timeline.joints.length;
  for (const {index} of timeline.rotary) {
    n = Math.max(n, Math.ceil(Math.abs(timeline.to[o+index] - timeline.from[o+index])*span/ROTARY_STEP));
  }
  return n;
}

// Fills `out` ({ends, tint, age, cap} and scratch) with the trail behind
// `head` (from `headAt`): pieces oldest first, each [x0,y0,z0,x1,y1,z1] in
// the frame the tool is placed in, its move colour and weight, and its age
// (0 at the tool, 1 `seconds` back). Returns the number of pieces, or -1
// without a head: no trail can be drawn where the simulation does not reach.
export function trailPieces(timeline, head, out, seconds = TRAIL.seconds) {
  if (!timeline?.count || !head) return -1;
  const {t0, t1, tool, kind, move, moves} = timeline;
  const now = head.time, from = Math.max(0, now - seconds);
  // Walk back from the head over this tool's moves still inside the window,
  // newest first, until the cap: the oldest move kept may be cut short.
  const {index, low, high, count} = out.walk;
  let moved = 0, entries = 0;
  for (let i = head.index; i >= 0 && tool[i] === tool[head.index] && moved < out.cap; i--) {
    if (i !== head.index && t1[i] <= from) break;
    const length = t1[i] - t0[i];
    const b = i === head.index ? head.fraction : 1;
    const a = length > 0 ? Math.max(0, Math.min(b, (from - t0[i])/length)) : 0;
    if (b <= a) continue;
    let n = steps(timeline, i, b - a), lo = a;
    if (moved + n > out.cap) { lo = b - (b - a)*(out.cap - moved)/n; n = out.cap - moved; }
    index[entries] = i; low[entries] = lo; high[entries] = b; count[entries++] = n;
    moved += n;
  }
  const {ends, tint, age} = out;
  const joints = out.joints.length === timeline.joints.length ? out.joints : (out.joints = new Float64Array(timeline.joints.length));
  const at = {index:0, fraction:0};
  let pieces = 0;
  for (let e = entries - 1; e >= 0; e--) {
    const i = index[e], n = count[e], a = low[e], b = high[e];
    const name = moves[move[i]] ?? null;
    const rapid = kind[i] === 0 || name === 'rapid';
    const hex = moveColor(name ?? (rapid ? 'rapid' : 'cut')).getHex();
    at.index = i;
    let prev = null;
    for (let k = 0; k <= n; k++) {
      at.fraction = k === n ? b : a + (b - a)*k/n;
      const tip = poseAt(timeline, jointsAt(timeline, at, joints), 'part', i).tip;
      if (prev && (tip[0] !== prev[0] || tip[1] !== prev[1] || tip[2] !== prev[2])) {
        ends.set(prev, pieces*6); ends.set(tip, pieces*6 + 3);
        tint[pieces*4] = hex >> 16 & 255; tint[pieces*4+1] = hex >> 8 & 255; tint[pieces*4+2] = hex & 255;
        tint[pieces*4+3] = rapid ? RAPID_WEIGHT : 255;
        // Age of the piece's middle.
        const middle = t0[i] + (t1[i] - t0[i])*(at.fraction - (b - a)/n/2);
        age[pieces++] = seconds > 0 ? Math.max(0, Math.min(1, (now - middle)/seconds)) : 0;
      }
      prev = tip;
    }
  }
  return pieces;
}

export class Trail {
  constructor(cap = TRAIL.cap) {
    this.cap = cap;
    this.ends = new Float32Array(cap*6);
    this.tint = new Uint8Array(cap*4);
    this.age = new Float32Array(cap);
    this.walk = {index:new Int32Array(cap), low:new Float64Array(cap), high:new Float64Array(cap), count:new Int32Array(cap)};
    this.joints = new Float64Array(0);
    // Its group sorts with the paths' (PATH_ORDER), so its meshes' own
    // orders put it over them wherever it is placed.
    this.group = new THREE.Group();
    this.group.renderOrder = PATH_ORDER;
    this.group.visible = false;
    const geometry = this.geometry = segmentQuad(new THREE.InstancedBufferGeometry());
    const ends = new THREE.InstancedInterleavedBuffer(this.ends,6,1).setUsage(THREE.DynamicDrawUsage);
    geometry.setAttribute('start',new THREE.InterleavedBufferAttribute(ends,3,0));
    geometry.setAttribute('end',new THREE.InterleavedBufferAttribute(ends,3,3));
    geometry.setAttribute('tint',new THREE.InstancedBufferAttribute(this.tint,4,true).setUsage(THREE.DynamicDrawUsage));
    geometry.setAttribute('age',new THREE.InstancedBufferAttribute(this.age,1).setUsage(THREE.DynamicDrawUsage));
    geometry.instanceCount = 0;
    this.buffers = [ends, geometry.attributes.tint, geometry.attributes.age];
    this.screen = {value:new THREE.Vector2(800, 600)};
    this.ratio = {value:1};
    const uniforms = {screen:this.screen, ratio:this.ratio};
    // Its keyline then its colours, over the path's.
    this.meshes = [true, false].map((keyline, k) => {
      const mesh = new THREE.Mesh(geometry,new THREE.ShaderMaterial({uniforms,vertexShader,fragmentShader,
        defines:keyline ? {KEYLINE:''} : {},transparent:true,depthWrite:false,side:THREE.DoubleSide,forceSinglePass:true}));
      mesh.renderOrder = PATH_ORDER+2+k;
      mesh.frustumCulled = false;
      mesh.raycast = () => {};
      mesh.onBeforeRender = (renderer) => {
        renderer.getDrawingBufferSize(this.screen.value);
        this.ratio.value = renderer.getPixelRatio();
      };
      this.group.add(mesh);
      return mesh;
    });
  }

  // Draws the trail behind `head` (from `headAt`); false, and nothing drawn,
  // without one. Only the pieces drawn are sent to the GPU.
  show(timeline, head) {
    const n = trailPieces(timeline, head, this);
    this.geometry.instanceCount = Math.max(0, n);
    this.group.visible = n > 0;
    if (n > 0) for (const buffer of this.buffers) {
      buffer.clearUpdateRanges();
      buffer.addUpdateRange(0, n*(buffer.stride ?? buffer.itemSize));
      buffer.needsUpdate = true;
    }
    return n >= 0;
  }

  hide() {
    this.group.visible = false;
    this.geometry.instanceCount = 0;
  }

  dispose() {
    this.geometry.dispose();
    for (const mesh of this.meshes) mesh.material.dispose();
  }
}
