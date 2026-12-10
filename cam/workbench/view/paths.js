// The segments layer: toolpaths as scribed lines. The path in focus is drawn
// faint ahead of the playhead and bright behind it, each move in the colour
// of its type; rapids stay quiet.
import * as THREE from 'three';
import { moveColor } from './moves.js';

const GHOST = new THREE.Color(0x8fd6ff);
const RAPID_FEED = 5000;

export class PathLayer {
  constructor({ghost = false} = {}) {
    this.group = new THREE.Group();
    this.group.renderOrder = 5;
    this.ghost = ghost;
    this.ops = new Map();
    this.focused = null;
    this.times = new Map();
  }

  set(ops) {
    for (const id of [...this.ops.keys()]) this.drop(id);
    for (const op of ops) this.put(op);
  }

  drop(id) {
    const op = this.ops.get(id);
    if (!op) return;
    op.base.geometry.dispose(); op.bold.geometry.dispose(); op.base.material.dispose(); op.bold.material.dispose();
    this.group.remove(op.base, op.bold);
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
    const colors = new Float32Array(n*6);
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
    for (let i = 0; i < n; i++) {
      const rapid = kinds?.[i] === 'rapid';
      const c = this.ghost ? GHOST : moveColor(moves[i] ?? kinds?.[i]);
      colors.set([c.r,c.g,c.b,c.r,c.g,c.b],i*6);
      const o = i*6;
      const len = Math.hypot(positions[o+3]-positions[o],positions[o+4]-positions[o+1],positions[o+5]-positions[o+2]);
      cumulative[i+1] = cumulative[i]+len/(rapid ? RAPID_FEED : feeds[i]);
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position',new THREE.BufferAttribute(positions,3));
    geometry.setAttribute('color',new THREE.BufferAttribute(colors,3));
    geometry.computeBoundingBox();
    const base = new THREE.LineSegments(geometry,new THREE.LineBasicMaterial({vertexColors:true,transparent:true,
      opacity:this.ghost ? .85 : .28,depthWrite:false}));
    // Same buffers, own draw range: the bright copy grows behind the playhead.
    const trail = new THREE.BufferGeometry();
    trail.setAttribute('position',geometry.attributes.position);
    trail.setAttribute('color',geometry.attributes.color);
    const bold = new THREE.LineSegments(trail,new THREE.LineBasicMaterial({vertexColors:true,transparent:true,opacity:.95,depthWrite:false}));
    base.renderOrder = bold.renderOrder = 5;
    base.visible = bold.visible = this.ghost;
    bold.geometry.setDrawRange(0,0);
    this.group.add(base,bold);
    this.ops.set(id,{base,bold,cumulative,n});
    if (this.quieted) { this.quieted = false; this.quiet(true); }
    if (focused) this.focus(id, this.focusT);
  }

  setTimes(times) { this.times = times; }

  // Faint, so the part's edges read through while picks are made.
  quiet(on) {
    if (this.quieted === on || this.ghost) return;
    this.quieted = on;
    for (const op of this.ops.values()) { op.base.material.opacity = on ? .12 : .28; op.bold.material.opacity = on ? .3 : .95; }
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
      if (old) old.base.visible = old.bold.visible = false;
    }
    this.focused = id;
    this.focusT = t;
    const op = this.ops.get(id);
    if (!op) return;
    op.base.visible = op.bold.visible = true;
    const span = this.times.get(id);
    let count = op.n;
    if (span && t != null) {
      const f = Math.max(0,Math.min(1,(t-span.t0)/Math.max(1e-9,span.t1-span.t0)));
      const target = f*op.cumulative[op.n];
      let lo = 0, hi = op.n;
      while (lo < hi) { const mid = (lo+hi)>>1; if (op.cumulative[mid+1] < target) lo = mid+1; else hi = mid; }
      count = f >= 1 ? op.n : lo;
    }
    op.bold.geometry.setDrawRange(0,count*2);
  }

  focusBounds() {
    return this.ops.get(this.focused)?.base.geometry.boundingBox ?? null;
  }
}
