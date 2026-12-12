// The segments layer: toolpaths as fine lines, each move in the colour of
// its type over a thin navy keyline, so a path reads over the part, the
// picks, the stock and the background alike. The path in focus is drawn
// dimmer ahead of the playhead and bright behind it; rapids stay quiet.
import * as THREE from 'three';
import { moveColor } from './moves.js';

const GHOST = new THREE.Color(0x8fd6ff);
const RAPID_FEED = 5000;
// The keyline, the viewport's darkest navy.
export const KEYLINE = 0x081528;
// Widths in CSS pixels: the coloured core behind and ahead of the playhead,
// and the keyline each side of it. A rapid is drawn at .65 of a cut's
// width and strength (its weight, out of 255).
export const WIDTH = {trail:2.2, ahead:1.7, edge:.75};
const RAPID_WEIGHT = Math.round(.65*255);
// A move ahead of the playhead keeps this much of its colour, faded toward
// white: a touch paler than the trail, and narrower.
export const AHEAD = .89;
// Opacity of the core behind and ahead of the playhead, and of the keyline.
// Picking lightens the keyline only, so a path still reads on lit faces.
export const LOOKS = {shown:[1, 1, .85], quiet:[1, .98, .79], ghost:[.85, .85, .6]};

const glsl = (n) => n.toFixed(4);
const vec3 = (hex) => `vec3(${[16, 8, 0].map((shift) => glsl((hex >> shift & 255)/255))})`;
const NAVY = vec3(KEYLINE);

// Each segment is one instance of a quad whose corners the vertex shader
// places on screen: at the segment's start (x = 0) or end (x = 1), either
// side of it (y = ±1), reaching a pixel past the line's edge for its soft
// edge and half its width past each end so corners close. A segment through
// the near plane is cut there first, or its far end would turn over on
// screen. Colours are sRGB bytes, written out as they are.
const vertexShader = `attribute vec3 start; attribute vec3 end; attribute vec4 tint; attribute float segment;
  uniform vec2 screen; uniform float ratio; uniform float done; uniform vec3 look;
  varying vec4 shade; varying float across; varying float radius;
  void main() {
    vec4 s = modelViewMatrix*vec4(start,1.), e = modelViewMatrix*vec4(end,1.);
    if (projectionMatrix[2][3] == -1.) {
      float near = projectionMatrix[3][2]/(projectionMatrix[2][2] - 1.);
      if (s.z > -near && e.z < -near) s = mix(e, s, (e.z + near)/(e.z - s.z));
      else if (e.z > -near && s.z < -near) e = mix(s, e, (s.z + near)/(s.z - e.z));
    }
    vec4 a = projectionMatrix*s, b = projectionMatrix*e;
    vec2 d = normalize((b.xy/b.w - a.xy/a.w)*screen + 1e-9);
    bool past = segment < done;
    radius = (past ? ${glsl(WIDTH.trail)} : ${glsl(WIDTH.ahead)})*tint.a*ratio*.5;
    float strength = mix(.4, 1., tint.a);
    #ifdef KEYLINE
    radius += ${glsl(WIDTH.edge)}*tint.a*ratio;
    shade = vec4(${NAVY}, look.z*strength);
    #else
    shade = vec4(past ? tint.rgb : mix(vec3(1.), tint.rgb, ${glsl(AHEAD)}), (past ? look.x : look.y)*strength);
    #endif
    float reach = radius + 1.;
    vec4 p = position.x > .5 ? b : a;
    vec2 off = vec2(-d.y, d.x)*position.y*reach + d*(position.x*2. - 1.)*radius;
    gl_Position = p + vec4(off*2./screen*p.w, 0., 0.);
    across = position.y*reach;
  }`;
const fragmentShader = `varying vec4 shade; varying float across; varying float radius;
  void main() {
    float cover = clamp(radius + .5 - abs(across), 0., 1.);
    if (cover <= 0.) discard;
    gl_FragColor = vec4(shade.rgb, shade.a*cover);
  }`;

export class PathLayer {
  constructor({ghost = false} = {}) {
    this.group = new THREE.Group();
    this.group.renderOrder = 5;
    this.ghost = ghost;
    this.ops = new Map();
    this.focused = null;
    this.times = new Map();
    this.quieted = false;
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
    if (this.focused === id) this.focused = null;
  }

  // Adds one op's path, or replaces it. A path in focus stays in focus, so
  // a toolpath made again shows its new path at once.
  put({id, positions, kinds, motions}) {
    const focused = this.focused === id;
    this.drop(id);
    const n = positions.length/6;
    if (!n) return;
    const tint = new Uint8Array(n*4);
    const order = new Float32Array(n);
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
    for (let i = 0; i < n; i++) {
      const rapid = kinds?.[i] === 'rapid';
      const move = moves[i] ?? kinds?.[i];
      let hex = hexes.get(move);
      if (hex === undefined) hexes.set(move, hex = (this.ghost ? GHOST : moveColor(move)).getHex());
      const t = i*4;
      tint[t] = hex >> 16 & 255; tint[t+1] = hex >> 8 & 255; tint[t+2] = hex & 255;
      tint[t+3] = rapid || move === 'rapid' ? RAPID_WEIGHT : 255;
      order[i] = i;
      const o = i*6;
      const len = Math.hypot(positions[o+3]-positions[o],positions[o+4]-positions[o+1],positions[o+5]-positions[o+2]);
      cumulative[i+1] = cumulative[i]+len/(rapid ? RAPID_FEED : feeds[i]);
    }
    // One quad drawn once per segment, its ends read from the path's own positions.
    const geometry = new THREE.InstancedBufferGeometry();
    geometry.setAttribute('position',new THREE.Float32BufferAttribute([0,-1,0, 0,1,0, 1,1,0, 1,-1,0],3));
    geometry.setIndex([0,1,2, 0,2,3]);
    const ends = new THREE.InstancedInterleavedBuffer(positions,6,1);
    geometry.setAttribute('start',new THREE.InterleavedBufferAttribute(ends,3,0));
    geometry.setAttribute('end',new THREE.InterleavedBufferAttribute(ends,3,3));
    geometry.setAttribute('tint',new THREE.InstancedBufferAttribute(tint,4,true));
    geometry.setAttribute('segment',new THREE.InstancedBufferAttribute(order,1));
    geometry.instanceCount = n;
    geometry.boundingBox = new THREE.Box3().setFromArray(positions);
    geometry.boundingSphere = geometry.boundingBox.getBoundingSphere(new THREE.Sphere());
    // Segments before `done` are behind the playhead.
    const look = this.ghost ? LOOKS.ghost : this.quieted ? LOOKS.quiet : LOOKS.shown;
    const uniforms = {screen:this.screen, ratio:this.ratio, done:{value:this.ghost ? n : 0}, look:{value:new THREE.Vector3(...look)}};
    // The whole path's keyline first, then its colours over it, so no
    // keyline crosses a colour of its own path.
    const [edge, core] = [true, false].map((keyline, k) => {
      const mesh = new THREE.Mesh(geometry,new THREE.ShaderMaterial({uniforms,vertexShader,fragmentShader,
        defines:keyline ? {KEYLINE:''} : {},transparent:true,depthWrite:false,side:THREE.DoubleSide,forceSinglePass:true}));
      mesh.renderOrder = 5+k;
      mesh.frustumCulled = false;
      mesh.raycast = () => {};
      mesh.visible = this.ghost;
      mesh.onBeforeRender = (renderer) => {
        renderer.getDrawingBufferSize(this.screen.value);
        this.ratio.value = renderer.getPixelRatio();
      };
      return mesh;
    });
    this.group.add(edge,core);
    this.ops.set(id,{edge,core,uniforms,cumulative,n});
    if (focused) this.focus(id, this.focusT);
  }

  setTimes(times) { this.times = times; }

  // Lighter while picks are made, so the part's edges read through, yet
  // still plain over every face and the background.
  quiet(on) {
    if (this.quieted === on || this.ghost) return;
    this.quieted = on;
    for (const op of this.ops.values()) op.uniforms.look.value.set(...(on ? LOOKS.quiet : LOOKS.shown));
  }

  // Machine time of one op's path, in seconds, from its lengths and feeds.
  seconds(id) {
    const op = this.ops.get(id);
    return op ? op.cumulative[op.n]*60 : 0;
  }

  // Show one op's path, bright up to setup time t. A null op shows nothing (or, for a ghost, everything).
  focus(id, t) {
    if (this.focused && this.focused !== id) {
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
}
