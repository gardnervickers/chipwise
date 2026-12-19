// Static paths are a translucent drawing over the part. Projected density
// sets the pen weight. A stencil bounds the accumulated opacity even when
// hundreds of strokes converge. The live trail (trail.js) stays bold.
import * as THREE from 'three';
import { MOVES, moveColor } from './moves.js';

const GHOST = new THREE.Color(0x8fd6ff);
// Draw order of the paths and the trail over them. Three sorts first by the
// order of a mesh's nearest group, then by its own, so every group a path
// or trail mesh sits in carries this one.
export const PATH_ORDER = 5;
const RAPID_FEED = 5000;
// The keyline, the viewport's darkest navy.
export const KEYLINE = 0x081528;
// CSS pixels, independent of the drawing buffer's device pixel ratio.
export const WIDTH = {trail:1.55, ahead:1, edge:.42};
export const RAPID_WEIGHT = Math.round(.65*255);
// A move ahead of the playhead keeps this much of its colour, faded toward
// white: a touch paler than the trail, and narrower.
export const AHEAD = .89;
// Opacity of the core behind and ahead of the playhead, and of the keyline.
// Even if two distant surfaces share a path and only one is edge-on, keep
// (1 - core) * (1 - keyline) >= 1/4 of the face, >= 1/2 while picking.
export const LOOKS = {shown:[.65, .55, .28], quiet:[.38, .33, .18], ghost:[.62, .55, .28]};
// A path as context behind a trail: when it crosses its own box at most
// `passes[0]` times it is drawn as `sparse`, from `passes[1]` on as `dense`,
// and in between on a log scale. Each gives the core's opacity, the
// keyline's share of it and the scale of the path's line widths: a dense
// path recedes most, so the trail reads over it.
export const CONTEXT = {sparse:{alpha:.65, keyline:.43, lineScale:.7}, dense:{alpha:.2, keyline:.45, lineScale:.55}, passes:[4, 150]};

// The context look and line scale of a path whose length is `passes`
// times its box's diagonal.
export function context(passes) {
  const [few, many] = CONTEXT.passes.map(Math.log);
  const k = Math.max(0, Math.min(1, (Math.log(Math.max(passes, 1e-9)) - few)/(many - few)));
  const {sparse, dense} = CONTEXT, at = (a, b) => a + (b - a)*k;
  const a = at(sparse.alpha, dense.alpha);
  return {look:[a, a*.85, a*at(sparse.keyline, dense.keyline)], lineScale:at(sparse.lineScale, dense.lineScale)};
}

// Project the three face areas of the cut envelope into the view. Area
// divided by stroke length estimates average row spacing. It is only a
// rough guide on curved surfaces, disjoint regions and multiple levels.
// This only sets contrast: no move is sampled out or geometrically offset.
// Measure in CSS pixels at the centre of the cuts in their own setup frame.
export function pathDetail(box, length) {
  const size = box.getSize(new THREE.Vector3());
  if (length <= 4*size.length()) return () => 1;
  const area = new THREE.Vector3(size.y*size.z, size.x*size.z, size.x*size.y).divideScalar(length);
  const centre = box.getCenter(new THREE.Vector3());
  const mv = new THREE.Matrix4(), point = new THREE.Vector3();
  return (matrix, camera, height) => {
    mv.multiplyMatrices(camera.matrixWorldInverse,matrix);
    const m = mv.elements;
    const depth = camera.isPerspectiveCamera ? Math.max(camera.near, -point.copy(centre).applyMatrix4(mv).z) : 1;
    const spacing = area.x*Math.abs(m[2]) + area.y*Math.abs(m[6]) + area.z*Math.abs(m[10]);
    const pixels = spacing * height * camera.projectionMatrix.elements[5] / (2*depth);
    return THREE.MathUtils.smoothstep(pixels,1,8);
  };
}

const glsl = (n) => n.toFixed(4);
const vec3 = (hex) => `vec3(${[16, 8, 0].map((shift) => glsl((hex >> shift & 255)/255))})`;
export const NAVY = vec3(KEYLINE);

// Each segment is a quad whose corners the vertex shader
// places on screen: at the segment's start (x = 0) or end (x = 1), either
// side of it (y = ±1), reaching a pixel past the line's edge for its soft
// edge and half its width past each end so corners close. A segment through
// the near plane is cut there first, or its far end would turn over on
// screen. `place` takes the half width r in device pixels. Shared with the trail.
export const LINE = `uniform vec2 screen; uniform float ratio;
  varying vec4 shade; varying float across; varying float radius;
  void place(vec3 start, vec3 end, float r) {
    vec4 s = modelViewMatrix*vec4(start,1.), e = modelViewMatrix*vec4(end,1.);
    if (projectionMatrix[2][3] == -1.) {
      float near = projectionMatrix[3][2]/(projectionMatrix[2][2] - 1.);
      if (s.z > -near && e.z < -near) s = mix(e, s, (e.z + near)/(e.z - s.z));
      else if (e.z > -near && s.z < -near) e = mix(s, e, (s.z + near)/(s.z - e.z));
    }
    vec4 a = projectionMatrix*s, b = projectionMatrix*e;
    vec2 d = normalize((b.xy/b.w - a.xy/a.w)*screen + 1e-9);
    radius = r;
    #ifdef MULTISAMPLE
    float reach = radius;
    #else
    float reach = radius + 1.;
    #endif
    vec4 p = position.x > .5 ? b : a;
    vec2 off = vec2(-d.y, d.x)*position.y*reach + d*(position.x*2. - 1.)*radius;
    gl_Position = p + vec4(off*2./screen*p.w, 0., 0.);
    across = position.y*reach;
  }`;
// Colours are sRGB bytes, written out as they are.
const vertexShader = `attribute vec3 start; attribute vec3 end; attribute vec4 tint; attribute float segment;
  uniform float done; uniform vec3 look; uniform float lineScale; uniform bool travel; uniform float detail;
  ${LINE}
  void main() {
    bool transfer = tint.a < 1.;
    if (transfer && !travel) {
      gl_Position = vec4(2., 2., 2., 1.);
      return;
    }
    bool past = segment < done;
    float r = (past ? ${glsl(WIDTH.trail)} : ${glsl(WIDTH.ahead)})*tint.a*ratio*.5*lineScale;
    float strength = (transfer ? .55 : 1.) * mix(.65, 1., detail);
    #ifdef KEYLINE
    r += ${glsl(WIDTH.edge)}*tint.a*ratio*lineScale*detail;
    shade = vec4(${NAVY}, look.z*strength*mix(.6,1.,detail));
    #else
    shade = vec4(past ? tint.rgb : mix(vec3(1.), tint.rgb, ${glsl(AHEAD)}), (past ? look.x : look.y)*strength);
    #endif
    place(start, end, r*mix(.65, 1., detail));
  }`;
export const fragmentShader = `varying vec4 shade; varying float across; varying float radius;
  void main() {
    #ifdef MULTISAMPLE
    gl_FragColor = shade;
    #else
    float cover = clamp(radius + .5 - abs(across), 0., min(1.,2.*radius));
    if (cover <= .05) discard;
    gl_FragColor = vec4(shade.rgb, shade.a*cover);
    #endif
  }`;
// One quad, drawn once per segment.
export function segmentQuad(geometry) {
  geometry.setAttribute('position',new THREE.Float32BufferAttribute([0,-1,0, 0,1,0, 1,1,0, 1,-1,0],3));
  geometry.setIndex([0,1,2, 0,2,3]);
  return geometry;
}

// Small instances can cost as much as separate draws in software WebGL.
// Give both passes a continuous triangle stream. Index the cuts and entries
// before travel so an earlier rapid can't mask the cut it crosses in the
// stencil. All vertex attributes, including playhead order, stay chronological.
function pathGeometry(positions, tint, cutting) {
  const n = positions.length/6;
  const ends = new Float32Array(n*24), colors = new Uint8Array(n*16);
  const corners = new Int8Array(n*12), order = new Float32Array(n*4);
  const indices = n*4 < 65536 ? new Uint16Array(n*6) : new Uint32Array(n*6);
  let nextCut = 0, nextTravel = cutting;
  for (let i = 0; i < n; i++) {
    const v = i*4, o = i*6;
    for (let j = 0; j < 4; j++) {
      const k = v+j;
      order[k] = i;
      corners[k*3] = j >= 2 ? 1 : 0;
      corners[k*3+1] = j === 1 || j === 2 ? 1 : -1;
      for (let d = 0; d < 6; d++) ends[k*6+d] = positions[o+d];
      for (let d = 0; d < 4; d++) colors[k*4+d] = tint[v+d];
    }
    const at = (tint[v+3] === 255 ? nextCut++ : nextTravel++)*6;
    indices[at] = v; indices[at+1] = v+1; indices[at+2] = v+2;
    indices[at+3] = v; indices[at+4] = v+2; indices[at+5] = v+3;
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setIndex(new THREE.BufferAttribute(indices,1));
  geometry.setAttribute('position',new THREE.BufferAttribute(corners,3));
  const pairs = new THREE.InterleavedBuffer(ends,6);
  geometry.setAttribute('start',new THREE.InterleavedBufferAttribute(pairs,3,0));
  geometry.setAttribute('end',new THREE.InterleavedBufferAttribute(pairs,3,3));
  geometry.setAttribute('tint',new THREE.BufferAttribute(colors,4,true));
  geometry.setAttribute('segment',new THREE.BufferAttribute(order,1));
  return geometry;
}

export class PathLayer {
  constructor({ghost = false, multisample = false} = {}) {
    this.group = new THREE.Group();
    this.group.renderOrder = PATH_ORDER;
    this.ghost = ghost;
    this.multisample = multisample;
    this.ops = new Map();
    this.focused = null;
    this.times = new Map();
    this.quieted = false;
    this.subdued = false;
    this.travel = {value:true};
    // The drawing buffer in device pixels and device pixels per CSS pixel,
    // read from the renderer as each path is drawn.
    this.screen = {value:new THREE.Vector2(800, 600)};
    this.ratio = {value:1};
  }

  set(ops) {
    for (const id of [...this.ops.keys()]) this.drop(id);
    for (const op of ops) this.put(op);
  }

  drop(id) {
    const op = this.ops.get(id);
    if (!op) return;
    op.edge.geometry.dispose(); op.edge.material.dispose(); op.core.material.dispose();
    this.group.remove(op.edge, op.core);
    this.ops.delete(id);
    // Selection belongs to the editor and survives an empty replacement.
  }

  // Adds one op's path, or replaces it. A path in focus stays in focus, so
  // a toolpath made again shows its new path at once.
  put({id, positions, kinds, motions}) {
    const focused = this.focused === id;
    this.drop(id);
    const n = positions.length/6;
    if (!n) return;
    const tint = new Uint8Array(n*4);
    const cumulative = new Float64Array(n+1);
    // Each display segment's share of its op's time, from its length and feed.
    const feeds = new Float32Array(n).fill(1000);
    const moves = new Array(n);
    let s = 0;
    for (const motion of motions ?? []) {
      for (let k = 0; k < motion.segments && s < n; k++, s++) {
        feeds[s] = motion.feed > 0 ? motion.feed : RAPID_FEED;
        moves[s] = motion.move;
      }
    }
    // Each move's colour converted to sRGB once, not once per segment.
    const hexes = new Map();
    const cuts = new THREE.Box3(), point = new THREE.Vector3();
    let length = 0, cutLength = 0, cutting = 0;
    for (let i = 0; i < n; i++) {
      const rapid = kinds?.[i] === 'rapid';
      const move = moves[i] ?? kinds?.[i];
      let hex = hexes.get(move);
      if (hex === undefined) hexes.set(move, hex = (this.ghost ? GHOST : moveColor(move)).getHex());
      const t = i*4;
      tint[t] = hex >> 16 & 255; tint[t+1] = hex >> 8 & 255; tint[t+2] = hex & 255;
      const travel = rapid || MOVES[move]?.travel;
      tint[t+3] = travel ? RAPID_WEIGHT : 255;
      const o = i*6;
      const len = Math.hypot(positions[o+3]-positions[o],positions[o+4]-positions[o+1],positions[o+5]-positions[o+2]);
      if (!travel) {
        cutting++;
        cuts.expandByPoint(point.fromArray(positions,o));
        cuts.expandByPoint(point.fromArray(positions,o+3));
        cutLength += len;
      }
      cumulative[i+1] = cumulative[i]+len/(rapid ? RAPID_FEED : feeds[i]);
      length += len;
    }
    const geometry = pathGeometry(positions, tint, cutting);
    geometry.boundingBox = new THREE.Box3().setFromArray(positions);
    geometry.boundingSphere = geometry.boundingBox.getBoundingSphere(new THREE.Sphere());
    // How many times the path crosses its own box: how dense it reads.
    const passes = length/Math.max(1e-9, geometry.boundingBox.min.distanceTo(geometry.boundingBox.max));
    // Segments before `done` are behind the playhead.
    const detail = pathDetail(cuts,cutLength);
    const uniforms = {screen:this.screen, ratio:this.ratio, travel:this.travel, detail:{value:1},
      done:{value:this.focused == null ? n : 0}, look:{value:new THREE.Vector3()}, lineScale:{value:1}};
    this.style(uniforms, passes);
    // The whole path's keyline first, then its colours over it, so no
    // keyline crosses a colour of its own path.
    const [edge, core] = [true, false].map((keyline, k) => {
      // Cap ink per sample across the entire setup. Repeated visits and
      // head-on rows mustn't turn into an opaque sheet. The trail and
      // selection overlays remain independent of these two stencil bits.
      const bit = (keyline ? 1 : 2) << (this.ghost ? 2 : 0);
      const defines = keyline ? {KEYLINE:''} : {};
      if (this.multisample) defines.MULTISAMPLE = '';
      const mesh = new THREE.Mesh(geometry,new THREE.ShaderMaterial({uniforms,vertexShader,fragmentShader,
        stencilWrite:true, stencilFunc:THREE.NotEqualStencilFunc, stencilRef:bit,
        stencilFuncMask:bit, stencilWriteMask:bit, stencilZPass:THREE.ReplaceStencilOp,
        defines,transparent:true,depthWrite:false,side:THREE.DoubleSide,forceSinglePass:true}));
      mesh.renderOrder = PATH_ORDER+k;
      mesh.frustumCulled = false;
      mesh.raycast = () => {};
      mesh.visible = this.focused == null;
      mesh.onBeforeRender = (renderer, _scene, camera) => {
        renderer.getDrawingBufferSize(this.screen.value);
        this.ratio.value = renderer.getPixelRatio();
        uniforms.detail.value = detail(mesh.matrixWorld,camera,this.screen.value.y/this.ratio.value);
      };
      return mesh;
    });
    this.group.add(edge,core);
    this.ops.set(id,{edge,core,uniforms,cumulative,n,passes,cuts});
    if (focused) this.focus(id, this.focusT);
  }

  setTimes(times) { this.times = times; }

  // One path's look: picking's over context's, both over the plain one.
  style(uniforms, passes) {
    const behind = this.subdued && !this.quieted && !this.ghost ? context(passes) : null;
    uniforms.look.value.set(...(this.ghost ? LOOKS.ghost : this.quieted ? LOOKS.quiet : behind ? behind.look : LOOKS.shown));
    uniforms.lineScale.value = behind ? behind.lineScale : 1;
  }

  // Lighter while picks are made, so the part's edges read through, yet
  // still plain over every face and the background.
  quiet(on) {
    if (this.quieted === on || this.ghost) return;
    this.quieted = on;
    for (const op of this.ops.values()) this.style(op.uniforms, op.passes);
  }

  // Context behind the cutter's trail; off, the paths are plain again.
  // Uniforms only: nothing per segment changes.
  subdue(on) {
    if (this.subdued === on || this.ghost) return;
    this.subdued = on;
    for (const op of this.ops.values()) this.style(op.uniforms, op.passes);
  }

  // Machine time of one op's path, in seconds, from its lengths and feeds.
  seconds(id) {
    const op = this.ops.get(id);
    return op ? op.cumulative[op.n]*60 : 0;
  }

  // No selection shows the whole setup. A selected path may still be pending.
  focus(id, t) {
    if ((this.focused == null) !== (id == null)) {
      for (const op of this.ops.values()) {
        op.edge.visible = op.core.visible = id == null;
        if (id == null) op.uniforms.done.value = op.n;
      }
    } else if (this.focused != null && this.focused !== id) {
      const old = this.ops.get(this.focused);
      if (old) old.edge.visible = old.core.visible = false;
    }
    this.focused = id;
    this.focusT = t;
    const op = this.ops.get(id);
    if (!op) return;
    op.edge.visible = op.core.visible = true;
    const span = this.times.get(id);
    let count = op.n;
    if (span && t != null) {
      const f = Math.max(0,Math.min(1,(t-span.t0)/Math.max(1e-9,span.t1-span.t0)));
      const target = f*op.cumulative[op.n];
      let lo = 0, hi = op.n;
      while (lo < hi) { const mid = (lo+hi)>>1; if (op.cumulative[mid+1] < target) lo = mid+1; else hi = mid; }
      count = f >= 1 ? op.n : lo;
    }
    op.uniforms.done.value = count;
  }

  focusBounds() {
    return this.ops.get(this.focused)?.edge.geometry.boundingBox ?? null;
  }

  cutBounds() {
    const box = this.ops.get(this.focused)?.cuts;
    return box && !box.isEmpty() ? box : null;
  }
}
