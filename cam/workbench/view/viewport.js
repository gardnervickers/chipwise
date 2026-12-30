// The 3D viewport: one renderer, the camera rig and view cube, and the layers
// of each setup drawn in that setup's own work frame. It knows formats
// (meshes, segments, volumes) and never what kind of toolpath it draws.
import * as THREE from 'three';
import { GLTFLoader } from '../vendor/GLTFLoader.js';
import { heldCut, jointsAt, motionAt, poseAt, revolvedSections } from '../sim.js';
import { StockVolume } from './volume.js';
import { PathLayer } from './paths.js';
import { Trail, headAt } from './trail.js';
import { displayTool, flutedGeometry } from './cutter.js';
import { LOOKS, LineOverlay, SURFACE_PATCH_COLOR, faceLooks } from './overlays.js';

const V3 = THREE.Vector3;
const ease = (t) => t < .5 ? 4*t*t*t : 1 - Math.pow(-2*t+2, 3)/2;
const PART = new THREE.Color(0xd2dbe3);
const VIEWS = {
  top:[-Math.PI/2,.001], bottom:[-Math.PI/2,Math.PI-.001], front:[-Math.PI/2,Math.PI/2],
  back:[Math.PI/2,Math.PI/2], right:[0,Math.PI/2], left:[Math.PI,Math.PI/2],
};
const HOME = [-1.02, 1.02];
const CUBE_FACES = {
  top:[[0,0,1],[1,0,0],[0,1,0]], front:[[0,-1,0],[1,0,0],[0,0,1]], right:[[1,0,0],[0,1,0],[0,0,1]],
  back:[[0,1,0],[-1,0,0],[0,0,1]], left:[[-1,0,0],[0,-1,0],[0,0,1]], bottom:[[0,0,-1],[1,0,0],[0,-1,0]],
};

// The twelve edges of a box, as line-segment pairs.
function boxEdges(a, b) {
  const c = [[a[0],a[1]],[b[0],a[1]],[b[0],b[1]],[a[0],b[1]]];
  const pts = [];
  for (let i = 0; i < 4; i++) {
    const [p, q] = [c[i], c[(i+1)%4]];
    for (const z of [a[2], b[2]]) pts.push(new V3(p[0],p[1],z), new V3(q[0],q[1],z));
    pts.push(new V3(p[0],p[1],a[2]), new V3(p[0],p[1],b[2]));
  }
  return pts;
}

// A round bar filling a box along one axis (0, 1 or 2): its two end circles
// and four lines along its side, as line-segment pairs.
function barEdges(a, b, axis) {
  const [i, j] = [0, 1, 2].filter((k) => k !== axis);
  const r = Math.min(b[i]-a[i], b[j]-a[j])/2, ci = (a[i]+b[i])/2, cj = (a[j]+b[j])/2;
  const at = (t, end) => { const p = [0, 0, 0]; p[axis] = end; p[i] = ci + r*Math.cos(t); p[j] = cj + r*Math.sin(t); return new V3(...p); };
  const pts = [];
  for (const end of [a[axis], b[axis]]) for (let k = 0; k < 48; k++) pts.push(at(k/48*Math.PI*2, end), at((k+1)/48*Math.PI*2, end));
  for (let k = 0; k < 4; k++) pts.push(at(k*Math.PI/2, a[axis]), at(k*Math.PI/2, b[axis]));
  return pts;
}

function dispose(object) {
  object.traverse((child) => {
    child.geometry?.dispose();
    for (const material of [child.material].flat().filter(Boolean)) material.dispose();
  });
}

// The STEP edge strips are separate GLB nodes. Batch them into one depth-
// tested drawing, without joining strips, drawing tessellation edges or
// introducing a second picking surface.
function partEdges(strips) {
  const count = strips.reduce((n, strip) => n + Math.max(0, strip.geometry.attributes.position.count - 1), 0);
  if (!count) return null;
  const pairs = new Float32Array(count*6);
  const point = new V3();
  let offset = 0;
  for (const strip of strips) {
    const points = strip.geometry.attributes.position;
    for (let i = 0; i < points.count; i++) {
      point.fromBufferAttribute(points,i).applyMatrix4(strip.matrixWorld);
      if (i > 0) { point.toArray(pairs,offset); offset += 3; }
      if (i+1 < points.count) { point.toArray(pairs,offset); offset += 3; }
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(pairs,3));
  const edges = new THREE.LineSegments(geometry,new THREE.LineBasicMaterial({
    color:0x15283e, transparent:true, opacity:.56, depthWrite:false,
  }));
  edges.raycast = () => {};
  edges.renderOrder = 1; // before stock and face highlights
  return edges;
}

// Setup frames are {originModel, rotation} with rotation row-wise model→work.
export function workFromModel(frame) {
  const r = frame?.rotation ?? [[1,0,0],[0,1,0],[0,0,1]];
  const o = frame?.originModel ?? [0,0,0];
  const m = new THREE.Matrix4().set(
    r[0][0],r[0][1],r[0][2],0, r[1][0],r[1][1],r[1][2],0, r[2][0],r[2][1],r[2][2],0, 0,0,0,1);
  const shift = new THREE.Matrix4().makeTranslation(-o[0],-o[1],-o[2]);
  return m.multiply(shift);
}

// The regular tool's steel surfaces reflect two tall studio lights. Share
// the maps for the life of the page but leave material disposal with the mesh.
const toolMatcaps = new Map();
function toolMatcap(holder) {
  const cached = toolMatcaps.get(holder);
  if (cached) return cached;
  const size = 128;
  const data = new Uint8Array(size * size * 4);
  const bell = (distance, width) => Math.exp(-.5 * (distance / width) ** 2);
  const byte = value => Math.round(Math.max(0, Math.min(255, value)));
  for (let j = 0; j < size; j++) {
    for (let i = 0; i < size; i++) {
      const x = (i + .5) / size * 2 - 1, y = (j + .5) / size * 2 - 1;
      const radius = Math.min(1, Math.hypot(x, y));
      const across = x + .05 * y;
      const field = 166 + 12 * y + 9 * (1 - radius * radius);
      const shadow = 66 * bell(across + .65, .19) + 42 * bell(across - .30, .18);
      const key = 113 * bell(across + .31, .057) * (.62 + .38 * bell(y - .12, .73));
      const fill = 69 * bell(across - .59, .083);
      const rim = (holder ? 114 : 29) * bell(radius - .95, .055);
      const value = field - shadow + key + fill + rim;
      const k = (j * size + i) * 4;
      data[k] = byte(value - (holder ? 8 : 3));
      data[k + 1] = byte(value);
      data[k + 2] = byte(value + (holder ? 9 : 4));
      data[k + 3] = 255;
    }
  }
  const texture = new THREE.DataTexture(data, size, size);
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.magFilter = THREE.LinearFilter;
  texture.minFilter = THREE.LinearMipmapLinearFilter;
  texture.generateMipmaps = true;
  texture.needsUpdate = true;
  toolMatcaps.set(holder, texture);
  return texture;
}

function toolFinish(kind) {
  const holder = kind !== 'cutter';
  return new THREE.MeshMatcapMaterial({matcap:toolMatcap(holder), transparent:holder,
    opacity:holder ? .40 : 1, depthWrite:!holder});
}

function toolModel(tool, materialFor) {
  const model = new THREE.Group();
  const metal = (color, opacity = 1) => new THREE.MeshStandardMaterial({color,metalness:.3,roughness:.35,
    transparent:opacity < 1,opacity,depthWrite:opacity >= 1});
  if (!tool?.revolved) return model;
  let fluted = null;
  const sections = revolvedSections(tool);
  const stem = kind => kind === 'shank' || kind === 'neck';
  for (const [index,{kind, points}] of sections.entries()) {
    const joinsShank = stem(sections[index+1]?.kind);
    const grind = kind === 'cutter' && tool.grind && flutedGeometry(points,tool.grind,joinsShank);
    if (grind) fluted = grind;
    const shank = fluted && stem(kind);
    // Drop the internal caps added by revolvedSections and split the
    // normals at exposed shoulders so the shank reflects as a cylinder.
    const profile = shank ? points.slice(1,joinsShank ? -1 : undefined)
      .flatMap((p,i,rows) => i && i+1 < rows.length ? [p,p] : [p]) : points;
    const geometry = grind?.geometry ?? new THREE.LatheGeometry(profile.map(p => new THREE.Vector2(...p)),
      shank ? fluted.segments : 32, shank ? fluted.phiStart : 0);
    const holder = kind !== 'cutter' && !shank;
    const material = materialFor ? materialFor(shank ? 'cutter' : kind) : holder ? metal(0x9db8e0,.32) : metal(0xf2f6fb);
    if (grind) material.vertexColors = true;
    const mesh = new THREE.Mesh(geometry,material);
    mesh.rotation.x = Math.PI/2;
    mesh.userData.holder = holder;
    model.add(mesh);
  }
  return model;
}

// Snap marker colours: the stock box orange, the model box blue, points
// on the part's own edges green.
const SNAP_COLORS = {stock:0xf5a524, part:0x6cc4ff, model:0x7ee081, body:0xeaf4ff, fixture:0xb89cff};
const snapTextures = new Map();
// One marker picture per kind, box and state: a square corner, a diamond
// edge middle, a ring for a face or box centre; the hot one ringed in white.
function snapTexture(kind, ref, on) {
  const key = `${kind}:${ref}:${on}`;
  if (snapTextures.has(key)) return snapTextures.get(key);
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 64;
  const g = canvas.getContext('2d');
  const color = `#${SNAP_COLORS[ref].toString(16).padStart(6, '0')}`;
  const r = on ? 14 : 20;
  g.translate(32, 32);
  g.lineWidth = 6;
  g.fillStyle = color; g.strokeStyle = 'rgba(8,18,36,.9)';
  g.beginPath();
  if (kind === 'corner') g.rect(-r, -r, 2*r, 2*r);
  else if (kind === 'edgeMid') { g.moveTo(0, -r*1.25); g.lineTo(r*1.25, 0); g.lineTo(0, r*1.25); g.lineTo(-r*1.25, 0); g.closePath(); }
  else g.arc(0, 0, r, 0, Math.PI*2);
  g.stroke();
  if (kind === 'faceCentre' || kind === 'boxCentre') { g.lineWidth = 7; g.strokeStyle = color; g.stroke(); if (kind === 'boxCentre') { g.beginPath(); g.arc(0, 0, 5, 0, Math.PI*2); g.fill(); } }
  else g.fill();
  if (on) { g.beginPath(); g.arc(0, 0, 28, 0, Math.PI*2); g.lineWidth = 4; g.strokeStyle = '#ffffff'; g.stroke(); }
  const texture = new THREE.CanvasTexture(canvas);
  snapTextures.set(key, texture);
  return texture;
}

export class Viewport extends EventTarget {
  constructor(canvas, cube) {
    super();
    this.canvas = canvas;
    this.renderer = new THREE.WebGLRenderer({canvas,antialias:true,alpha:true,stencil:true});
    const gl = this.renderer.getContext();
    this.multisample = gl.getParameter(gl.SAMPLES) > 1;
    this.renderer.setPixelRatio(Math.min(2,devicePixelRatio));
    this.renderer.localClippingEnabled = true;
    this.scene = new THREE.Scene();
    this.camera = new THREE.PerspectiveCamera(30,1,2,20000);
    this.camera.up.set(0,0,1);
    const hemi = new THREE.HemisphereLight(0xffffff,0x8797a7,1.15);
    hemi.position.set(0,0,1);
    this.key = new THREE.DirectionalLight(0xffffff,1.6);
    this.fill = new THREE.DirectionalLight(0xcfe4ff,.4);
    this.fill.position.set(150,-100,500);
    this.scene.add(hemi,this.key,this.key.target,this.fill);

    this.stage = new THREE.Group();   // everything bolted to the machine table
    this.work = new THREE.Group();    // the workpiece in the active setup; moves between setups
    this.work.matrixAutoUpdate = false;
    this.fixtures = new THREE.Group();
    this.fixtures.matrixAutoUpdate = false;
    this.stage.add(this.work,this.fixtures);
    this.scene.add(this.stage);

    this.partMaterial = new THREE.MeshStandardMaterial({color:PART,metalness:.16,roughness:.54,
      polygonOffset:true,polygonOffsetFactor:1,polygonOffsetUnits:1});
    this.fixtureMaterial = new THREE.MeshStandardMaterial({color:0x223c69,metalness:.2,roughness:.7,transparent:true});
    // A stock body from the file, seen through to the part inside it.
    this.stockBodyMaterial = new THREE.MeshStandardMaterial({color:0xf5a524,metalness:.1,roughness:.6,transparent:true,opacity:.16,depthWrite:false});
    // The file's other bodies, seen through, and the one under the pointer.
    this.bodyMaterial = new THREE.MeshStandardMaterial({color:0x8a94a6,metalness:.1,roughness:.7,transparent:true,opacity:.35,depthWrite:false});
    this.bodyHotMaterial = new THREE.MeshStandardMaterial({color:0x8fd6ff,metalness:.1,roughness:.6,transparent:true,opacity:.6,depthWrite:false});
    this.bodyLook = {};
    this.highlight = new THREE.MeshBasicMaterial({color:LOOKS.saved,transparent:true,opacity:.55,depthWrite:false,
      side:THREE.DoubleSide,polygonOffset:true,polygonOffsetFactor:-1,polygonOffsetUnits:-2});
    this.hoverMaterial = this.highlight.clone();
    this.hoverMaterial.opacity = .3;
    // Faces picked in an edit not yet kept.
    this.draftMaterial = this.highlight.clone();
    this.draftMaterial.color.set(LOOKS.draft);
    // A steady highlight lets an idle scene sleep between planning updates.
    this.workingMaterial = this.highlight.clone();
    this.workingMaterial.color.set(0xffb547);
    this.faceLook = {saved:this.highlight, hover:this.hoverMaterial, draft:this.draftMaterial, working:this.workingMaterial};
    this.working = [];
    this.lit = [[], [], []];
    this.litMeshes = [];
    this.grid = new THREE.GridHelper(1200,48,0xa9b9cb,0xa9b9cb);
    this.grid.rotation.x = Math.PI/2;
    this.grid.material.transparent = true;
    this.grid.material.opacity = .13;
    this.grid.material.depthWrite = false;
    this.scene.add(this.grid);

    // A simple machine silhouette for machine view until a machine layer exists.
    const machine = new THREE.MeshStandardMaterial({color:0x15284a,metalness:.2,roughness:.8});
    this.table = new THREE.Mesh(new THREE.BoxGeometry(1,1,1),machine);
    this.column = new THREE.Mesh(new THREE.BoxGeometry(1,1,1),machine);
    this.head = new THREE.Mesh(new THREE.BoxGeometry(1,1,1),new THREE.MeshStandardMaterial({color:0x9db8e0,
      metalness:.2,roughness:.5,transparent:true,opacity:.3,depthWrite:false}));
    this.head.renderOrder = 7;
    this.stage.add(this.table);
    this.scene.add(this.column,this.head);
    for (const m of [this.table,this.column,this.head]) m.visible = false;

    this.tool = new THREE.Group();
    this.tool.visible = false;
    this.scene.add(this.tool);
    this.toolModels = new Map();

    this.ghostPaths = new PathLayer({ghost:true,multisample:this.multisample});
    this.work.add(this.ghostPaths.group);
    this.planes = new THREE.Group();
    this.work.add(this.planes);
    this.snaps = new THREE.Group();
    this.work.add(this.snaps);
    this.marker = new THREE.Mesh(new THREE.SphereGeometry(1.6,16,10),
      new THREE.MeshBasicMaterial({color:0xffc567,depthTest:false,transparent:true}));
    this.marker.renderOrder = 12;
    this.marker.visible = false;
    this.work.add(this.marker);
    // Edges picked, being picked or offered, drawn over the part.
    this.lineOverlay = new LineOverlay();
    this.lines = this.lineOverlay.group;
    this.work.add(this.lines);
    // The line a setup's part turns about on a rotary table, when shown.
    this.axis = null;
    this.axisMaterial = new THREE.LineDashedMaterial({color:0xf5a524,dashSize:3,gapSize:2,depthTest:false,transparent:true});

    this.setups = new Map();     // id → {group, part, fixtures, paths, volume, frame, center, ...}
    this.active = null;
    this.layers = {stock:true, paths:true, fixtures:true, lens:true, edges:true, travel:true, guides:false, toolAssembly:true};
    this.heat = false;
    this.view = 'part';
    this.lock = 'work';
    this.cam = {th:HOME[0], ph:HOME[1], r:600, t:new V3()};
    this.off = new V3();
    this.tween = null;
    this.transition = null;
    this.dim = 0;
    this.dimTarget = 0;
    this.need = true;
    this.cubeButtons = [...cube.querySelectorAll('button')];
    this.raycaster = new THREE.Raycaster();
    this.raycaster.params.Line.threshold = 0;
    this.lastFrame = performance.now();
    this.pose = {tip:[0,0,0], axis:[0,0,1]};
    this.motion = null;   // the move at the playhead: {move, feed, rpm}
    this.live = false;    // the playhead is played or scrubbed: the tool draws its trail
    this.bindInput(cube);
    new ResizeObserver(() => this.resize()).observe(canvas);
    this.resize();
    requestAnimationFrame((t) => this.frame(t));
  }

  dirty() { this.need = true; }

  // The setup panel always shows its work origin. Returning to a path
  // restores the operator's preference without rebuilding the triad.
  get pinned() { return this.pinnedSetup; }

  set pinned(id) {
    if (id === this.pinnedSetup) return;
    this.pinnedSetup = id;
    for (const s of this.setups.values()) this.syncOrigin(s);
    this.dirty();
  }

  syncOrigin(s) {
    if (s.origin) s.origin.visible = this.layers.guides || this.pinned === s.id;
  }

  // Slow frames (software rendering, a weak GPU, a big stock volume) drop the
  // pixel ratio so the view stays responsive; quick ones earn it back.
  adaptQuality(ms, finished) {
    const best = Math.min(2,devicePixelRatio), now = this.renderer.getPixelRatio();
    this.slow = ms > 120 ? (this.slow ?? 0)+1 : 0;
    this.quick = ms < 12 ? (this.quick ?? 0)+1 : 0;
    let next = now;
    if (this.slow >= 2 && now > .5) next = Math.max(.5,now*.7);
    else if (this.quick >= 90 && now < best) next = Math.min(best,now/.7);
    this.refineAt = next < best ? finished + 450 : null;
    if (next === now) return;
    this.slow = this.quick = 0;
    this.renderer.setPixelRatio(next);
    this.resize();
    this.need = true;
  }

  // An idle viewport doesn't produce the 90 quick frames above. Give it
  // one sharp redraw after the last drag, scrub or slow stock upload.
  refineStill(now) {
    if (this.need || this.refineAt == null || now < this.refineAt) return;
    this.refineAt = null;
    this.slow = this.quick = 0;
    this.renderer.setPixelRatio(Math.min(2,devicePixelRatio));
    this.resize();
  }

  get canRenderVolume() { return this.renderer.capabilities.isWebGL2; }

  // The editing card floats over the same canvas. Shift its projection
  // toward the unobstructed area without changing the operator's orbit,
  // pan or zoom. Rendering and picking continue to share this camera.
  setEditorInset(right, bottom) {
    this.editorInset = [right, bottom];
    this.syncProjection();
    this.dirty();
  }

  syncProjection() {
    const w = this.canvas.clientWidth, h = this.canvas.clientHeight;
    if (!w || !h) return;
    const [right, bottom] = this.editorInset ?? [0, 0];
    const x = Math.min(right, w - 1), y = Math.min(bottom, h - 1);
    this.camera.zoom = Math.min(1, (w - x)/Math.min(w,h), (h - y)/Math.min(w,h));
    this.camera.aspect = w/h;
    if (x || y) this.camera.setViewOffset(w,h,x/2,y/2,w,h);
    else this.camera.clearViewOffset();
  }

  resize() {
    const w = this.canvas.clientWidth, h = this.canvas.clientHeight;
    if (!w || !h) return;
    this.renderer.setSize(w,h,false);
    this.syncProjection();
    this.lineOverlay.resize(w,h);
    this.dirty();
  }

  // ---------- setup content ----------

  setup(id) {
    if (!this.setups.has(id)) {
      const group = new THREE.Group();
      group.visible = false;
      const fixtures = new THREE.Group();
      fixtures.visible = false;
      this.work.add(group);
      this.fixtures.add(fixtures);
      const s = {id,group,fixtures,part:null,faces:new Map(),paths:new PathLayer({multisample:this.multisample}),trail:new Trail(),volume:null,
        center:new V3(),radius:80,frame:null,top:0};
      this.setups.set(id,s);
      s.paths.travel.value = this.layers.travel !== false;
      s.paths.focus(this.pathSelection ?? null, null);
      // The trail shows and hides with its setup's paths.
      s.paths.group.add(s.trail.group);
      group.add(s.paths.group);
    }
    return this.setups.get(id);
  }

  clearSetups(keep = []) {
    for (const [id, s] of this.setups) {
      if (keep.includes(id)) continue;
      if (this.surfacePatches?.parent === s.group) this.setSurfacePatches(null);
      dispose(s.group); dispose(s.fixtures);
      s.volume?.dispose();
      this.work.remove(s.group); this.fixtures.remove(s.fixtures);
      this.setups.delete(id);
    }
  }

  // Bounds come from the snapshot: stock and part bounds in the setup frame.
  placeSetup(id, {stockBounds, partBounds, frame, wcs}) {
    const s = this.setup(id);
    const b = stockBounds || partBounds;
    if (b) {
      const min = new V3(...b.min), max = new V3(...b.max);
      s.center.copy(min).add(max).multiplyScalar(.5);
      s.radius = Math.max(20,min.distanceTo(max)/2);
      s.bottom = min.z;
      s.size = max.clone().sub(min);
    }
    s.frame = frame;
    this.placeOrigin(s, wcs);
    // The setup in view sits again on its new stock (a new size moves its centre).
    // A pinned setup (an open setup panel) stays in view.
    if (this.pinned ? this.pinned === id && this.active !== id : !this.active || this.active === id && !this.transition) this.activate(id,false);
    else if (this.active === id && !this.transition) this.activate(id,false);
    this.layoutMachine();
  }

  // The work origin: X, Y and Z arrows at the setup's zero, named by its offset.
  placeOrigin(s, wcs) {
    const size = Math.max(10, Math.min(30, s.radius*.22));
    // The frame is applied by the parent. Recreating the last users of a
    // shader on every snapshot would force a synchronous WebGL relink.
    if (s.origin && s.originSize === size && s.originLabel === wcs) return;
    if (s.origin) { s.group.remove(s.origin); dispose(s.origin); }
    s.originSize = size;
    s.originLabel = wcs;
    const origin = new THREE.Group();
    const r = size*.029;
    [[1,0,0,0xff6b6b],[0,1,0,0x7ee081],[0,0,1,0x8fd6ff]].forEach(([x,y,z,color]) => {
      const material = new THREE.MeshBasicMaterial({color,depthTest:false,transparent:true});
      const shaft = new THREE.Mesh(new THREE.CylinderGeometry(r,r,size*.78,10),material);
      shaft.position.y = size*.39;
      const head = new THREE.Mesh(new THREE.ConeGeometry(r*2.6,size*.24,14),material);
      head.position.y = size*.88;
      const arrow = new THREE.Group();
      arrow.add(shaft,head);
      // Cylinders stand along +Y; turn each onto its axis.
      arrow.quaternion.setFromUnitVectors(new V3(0,1,0),new V3(x,y,z));
      arrow.traverse((m) => { m.renderOrder = 6; });
      origin.add(arrow);
    });
    const dot = new THREE.Mesh(new THREE.SphereGeometry(r*1.8,14,10),new THREE.MeshBasicMaterial({color:0xffffff,depthTest:false,transparent:true}));
    dot.renderOrder = 6;
    origin.add(dot);
    if (wcs) {
      const canvas = document.createElement('canvas');
      canvas.width = 128; canvas.height = 48;
      const g = canvas.getContext('2d');
      g.fillStyle = 'rgba(11,29,56,.85)'; g.beginPath(); g.roundRect(4,6,120,36,10); g.fill();
      g.fillStyle = '#e8f1ff'; g.font = '600 24px JetBrains Mono, monospace'; g.textAlign = 'center'; g.textBaseline = 'middle';
      g.fillText(wcs,64,25);
      const sprite = new THREE.Sprite(new THREE.SpriteMaterial({map:new THREE.CanvasTexture(canvas),depthTest:false,transparent:true}));
      sprite.scale.set(size*.9,size*.34,1);
      sprite.position.set(-size*.35,-size*.35,size*.25);
      sprite.renderOrder = 7;
      origin.add(sprite);
    }
    s.origin = origin;
    this.syncOrigin(s);
    s.group.add(origin);
    this.dirty();
  }

  // World placement of a setup's work frame: stock centred over the table origin, resting on it.
  worldFromWork(s) {
    return new THREE.Matrix4().makeTranslation(-s.center.x,-s.center.y,-(s.bottom ?? 0));
  }

  async loadMesh(bytes) {
    const {scene} = await new GLTFLoader().parseAsync(bytes,'');
    return scene;
  }

  // Another version of the part drawn see-through over the one in view, as
  // a re-import compares them; null takes it away.
  async setModelGhost(id, bytes) {
    for (const s of this.setups.values()) if (s.modelGhost) { s.group.remove(s.modelGhost); dispose(s.modelGhost); s.modelGhost = null; }
    if (!bytes) { this.dirty(); return; }
    const s = this.setup(id);
    const scene = await this.loadMesh(bytes);
    scene.updateMatrixWorld(true);
    const ghost = new THREE.Group();
    const fill = new THREE.MeshBasicMaterial({color:0x8fd6ff, transparent:true, opacity:.22, depthWrite:false, side:THREE.DoubleSide});
    const lines = new THREE.LineBasicMaterial({color:0x8fd6ff, transparent:true, opacity:.9, depthTest:false});
    scene.traverse((node) => {
      if (!node.isMesh) return;
      const geometry = node.geometry.clone().applyMatrix4(node.matrixWorld);
      ghost.add(new THREE.Mesh(geometry, fill));
      const edges = new THREE.LineSegments(new THREE.EdgesGeometry(geometry, 30), lines);
      edges.renderOrder = 9;
      ghost.add(edges);
    });
    dispose(scene);
    s.modelGhost = ghost;
    s.group.add(ghost);
    this.dirty();
  }

  async setPart(id, bytes, current = () => true) {
    const s = this.setup(id);
    const scene = await this.loadMesh(bytes);
    if (!current()) { dispose(scene); return; }
    if (s.part) { s.group.remove(s.part); dispose(s.part); }
    for (const face of s.faces?.values() ?? []) {
      if (face.mesh) { s.group.remove(face.mesh); face.mesh.geometry.dispose(); }
    }
    const part = new THREE.Group(), strips = [];
    s.faces = new Map();
    scene.updateMatrixWorld(true);
    scene.traverse((node) => {
      if (node.isLine) strips.push(node);
      if (!node.isMesh) return;
      const geometry = node.geometry.clone().applyMatrix4(node.matrixWorld);
      const faceIds = geometry.userData?.faceIds;
      const mesh = new THREE.Mesh(geometry,this.partMaterial);
      mesh.userData.faceIds = faceIds;
      part.add(mesh);
      if (faceIds) this.indexFaces(s,geometry,faceIds);
    });
    s.edges = partEdges(strips);
    if (s.edges) {
      s.edges.visible = this.layers.edges;
      part.add(s.edges);
    }
    dispose(scene);
    s.part = part;
    s.group.add(part);
    if (id === this.active) this.setHighlight(...this.lit);
  }

  // The bodies of the file the job does not machine, one mesh each by its
  // body ID; drawn only while `setBodyLook` says so.
  async setBodies(id, bytes) {
    const s = this.setup(id);
    const scene = await this.loadMesh(bytes);
    if (s.bodies) { s.group.remove(s.bodies); dispose(s.bodies); }
    const bodies = new THREE.Group();
    scene.updateMatrixWorld(true);
    scene.traverse((node) => {
      if (!node.isMesh) return;
      const mesh = new THREE.Mesh(node.geometry.clone().applyMatrix4(node.matrixWorld), this.bodyMaterial);
      mesh.userData.bodyId = node.geometry.userData?.bodyId;
      mesh.renderOrder = 2;
      bodies.add(mesh);
    });
    dispose(scene);
    s.bodies = bodies;
    s.group.add(bodies);
    this.styleBodies(s);
  }

  // Whether the bodies are drawn, which are the stock and the fixture, and
  // which is under the pointer.
  setBodyLook(look = {}) {
    this.bodyLook = {...look};
    for (const s of this.setups.values()) this.styleBodies(s);
  }

  styleBodies(s) {
    if (!s.bodies) return;
    const {shown, stock, fixture, hot} = this.bodyLook;
    s.bodies.visible = Boolean(shown);
    for (const mesh of s.bodies.children) {
      const id = mesh.userData.bodyId;
      mesh.material = id === hot ? this.bodyHotMaterial : id === stock ? this.stockBodyMaterial : id === fixture ? this.fixtureMaterial : this.bodyMaterial;
    }
    this.dirty();
  }

  // One highlight mesh per STEP face, built lazily from the triangle face ids.
  indexFaces(s, geometry, faceIds) {
    const index = geometry.index?.array;
    for (let t = 0; t < faceIds.length; t++) {
      const id = faceIds[t];
      if (!s.faces.has(id)) s.faces.set(id,{triangles:[],geometry,mesh:null});
      s.faces.get(id).triangles.push(t);
    }
    s.faceIndex = index;
  }

  // Vertices of one face of the active setup's part, in its work frame.
  faceVertices(id) {
    const s = this.setups.get(this.active);
    const face = s?.faces.get(id);
    if (!face) return [];
    const src = face.geometry.attributes.position.array, idx = face.geometry.index?.array;
    const out = [];
    for (const t of face.triangles) for (let c = 0; c < 3; c++) {
      const v = idx ? idx[t*3+c] : t*3+c;
      out.push([src[v*3], src[v*3+1], src[v*3+2]]);
    }
    return out;
  }

  faceMesh(s, id) {
    const face = s.faces.get(id);
    if (!face) return null;
    if (!face.mesh) {
      const src = face.geometry.attributes.position.array;
      const idx = face.geometry.index?.array;
      const out = new Float32Array(face.triangles.length*9);
      face.triangles.forEach((t,k) => {
        for (let c = 0; c < 3; c++) {
          const v = idx ? idx[t*3+c] : t*3+c;
          out.set(src.subarray(v*3,v*3+3),k*9+c*3);
        }
      });
      const g = new THREE.BufferGeometry();
      g.setAttribute('position',new THREE.BufferAttribute(out,3));
      face.mesh = new THREE.Mesh(g,this.highlight);
      face.mesh.visible = false;
      face.mesh.renderOrder = 4;
      s.group.add(face.mesh);
    }
    return face.mesh;
  }

  // Faces of the active setup's part to light: those a toolpath has (blue),
  // the one under the pointer (faint blue) and those picked in an edit not
  // yet kept (orange). They stay lit on whichever setup comes into view and
  // after its part is loaded again.
  setHighlight(faces = [], hover = [], draft = []) {
    this.lit = [faces, hover, draft];
    for (const m of this.litMeshes) m.visible = false;
    this.litMeshes = [];
    const s = this.setups.get(this.active);
    if (s) for (const [id, look] of faceLooks({working:this.working, hover, saved:faces, draft})) {
      const m = this.faceMesh(s,id);
      if (m) { m.material = this.faceLook[look]; m.visible = true; this.litMeshes.push(m); }
    }
    this.dirty();
  }

  // Polylines in the setup frame to light as edges, a few pixels wide so
  // they read against the part: those a toolpath has (blue), those picked in
  // an edit not yet kept (orange) and those offered to take (purple,
  // dashed). None clears them.
  setLines(polylines = [], labels = [], draft = [], proposed = [], area = [], returns = [], limits = {}) {
    this.lineOverlay.set({saved:polylines, draft, proposed, area, returns, ...limits});
    for (const {at,text} of labels) {
      const {material,aspect} = this.chainLabel(text);
      const label = new THREE.Sprite(material);
      label.position.fromArray(at);
      label.center.set(0, text === 'End' ? 1 : 0);
      label.scale.set(.012*aspect,.012,1);
      label.renderOrder = 12;
      this.lines.add(label);
    }
    this.dirty();
  }

  // Four reusable screen-facing labels. A sprite's anchor marks the exact
  // setup-space point and its type remains readable through part rotation.
  chainLabel(text) {
    this.chainLabelCache ??= new Map();
    if (this.chainLabelCache.has(text)) return this.chainLabelCache.get(text);
    // Drawn at twice its displayed size, in the plane-tag style.
    const canvas = document.createElement('canvas');
    const ctx = canvas.getContext('2d');
    const font = '600 24px "Barlow Condensed","Barlow","Arial Narrow",sans-serif';
    const label = text.toUpperCase();
    ctx.font = font;
    canvas.width = Math.ceil(ctx.measureText(label).width)+36;
    canvas.height = 44;
    ctx.fillStyle = 'rgba(9,22,43,.86)';
    ctx.strokeStyle = 'rgba(143,214,255,.6)';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.roundRect(1,1,canvas.width-2,canvas.height-2,12);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = '#8fd6ff';
    ctx.font = font;
    ctx.fillText(label,18,31);
    const map = new THREE.CanvasTexture(canvas);
    const material = new THREE.SpriteMaterial({map,transparent:true,depthTest:false,depthWrite:false,sizeAttenuation:false});
    const descriptor = {material,aspect:canvas.width/canvas.height};
    this.chainLabelCache.set(text, descriptor);
    return descriptor;
  }

  // Where the workpiece rests in the world: its setup pose, turned about
  // the rotary when a toolpath at an index is being looked at.
  restingWork(s) {
    const m = this.worldFromWork(s);
    return this.turn ? m.multiply(this.turn) : m;
  }

  // Turns the workpiece about a setup-frame rotary line by an angle in
  // radians, the way the rotary presents it to the spindle at an index;
  // null puts it back.
  setTurn(turn = null) {
    const key = turn ? `${turn.point}|${turn.direction}|${turn.angle.toFixed(6)}` : '';
    if (key === (this.turnKey ?? '')) return;
    this.turnKey = key;
    this.turn = turn ? new THREE.Matrix4().makeTranslation(...turn.point)
      .multiply(new THREE.Matrix4().makeRotationAxis(new V3(...turn.direction).normalize(), turn.angle))
      .multiply(new THREE.Matrix4().makeTranslation(...turn.point.map((v) => -v))) : null;
    const s = this.setups.get(this.active);
    if (s && !this.transition) {
      this.work.matrix.copy(this.restingWork(s));
      this.work.matrixWorldNeedsUpdate = true;
    }
    this.dirty();
  }

  // Draws the rotary axis as a dashed line between two setup-frame points;
  // null hides it.
  setAxis(ends = null) {
    if (this.axis) { this.work.remove(this.axis); this.axis.geometry.dispose(); this.axis = null; }
    if (ends) {
      this.axis = new THREE.Line(new THREE.BufferGeometry().setFromPoints(ends.map((p) => new V3(...p))), this.axisMaterial);
      this.axis.computeLineDistances();
      this.axis.renderOrder = 11;
      this.work.add(this.axis);
    }
    this.dirty();
  }

  // Rejected cutting samples are neither machine moves nor collision
  // stops. Dots show only positions the planner supplied, through the part.
  setCutGaps(id, causes = []) {
    if (this.cutGaps) {
      this.cutGaps.removeFromParent();
      dispose(this.cutGaps);
      this.cutGaps = null;
      this.dirty();
    }
    if (!id || !causes.some(cause => cause.points.length)) return;
    const group = this.cutGaps = new THREE.Group();
    for (const {points, color} of causes) {
      if (!points.length) continue;
      const dots = new THREE.Points(
        new THREE.BufferGeometry().setFromPoints(points.map(p => new V3(...p))),
        new THREE.PointsMaterial({color, size:4, sizeAttenuation:false, transparent:true, depthTest:false, depthWrite:false}));
      dots.renderOrder = 10;
      group.add(dots);
    }
    group.visible = !this.live;
    this.setup(id).group.add(group);
    this.dirty();
  }

  // Virtual target triangles in part coordinates, below the face highlights.
  // They stay outside the part pick list and obey the part's depth occlusion.
  setSurfacePatches(id, frame, mesh) {
    if (this.surfacePatches) {
      this.surfacePatches.removeFromParent();
      dispose(this.surfacePatches);
      this.surfacePatches = null;
      this.dirty();
    }
    if (!id || !mesh?.triangles.length) return;
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(mesh.vertices.flat(), 3));
    geometry.setIndex(mesh.triangles.flat());
    const patches = this.surfacePatches = new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({
      color:SURFACE_PATCH_COLOR, opacity:.64, transparent:true, depthWrite:false, side:THREE.DoubleSide,
    }));
    patches.applyMatrix4(workFromModel(frame));
    patches.renderOrder = 3;
    patches.visible = !this.live;
    this.setup(id).group.add(patches);
    this.dirty();
  }

  // Collisions on a setup's toolpaths: a red mark at each, drawn over the
  // part, the hot one larger. Marks are [{xyz, hot}] in the setup frame.
  setErrors(id, marks = []) {
    const s = this.setup(id);
    const key = JSON.stringify(marks);
    if (key === s.errorKey) return;
    s.errorKey = key;
    if (s.errors) { s.group.remove(s.errors); dispose(s.errors); }
    s.errors = new THREE.Group();
    for (const mark of marks) {
      const dot = new THREE.Mesh(new THREE.SphereGeometry(mark.hot ? 2.4 : 1.5, 16, 10),
        new THREE.MeshBasicMaterial({color:0xff4d4f, depthTest:false, transparent:true, opacity:mark.hot ? 1 : .8}));
      dot.position.fromArray(mark.xyz);
      dot.renderOrder = 13;
      s.errors.add(dot);
    }
    s.group.add(s.errors);
    this.dirty();
  }

  // Whether a finding's mark (or the marker) is under a screen point: such
  // a click is about the finding, never a pick on the part.
  markAt(x, y) {
    const s = this.setups.get(this.active);
    const r = this.canvas.getBoundingClientRect();
    const dots = [...(s?.errors?.children ?? []), ...(this.explicitMark?.setup === this.active && this.marker.visible ? [this.marker] : [])];
    return dots.some((dot) => {
      const p = dot.getWorldPosition(new V3()).project(this.camera);
      return Math.hypot((p.x+1)/2*r.width + r.left - x, (1-p.y)/2*r.height + r.top - y) < 10;
    });
  }

  // Marks the faces the planner is working on; an empty list clears them.
  setWorking(faces = []) {
    if (faces.join() === this.working.join()) return;
    this.working = faces;
    this.setHighlight(...this.lit);
  }

  async setFixtures(id, bytes, current = () => true) {
    const s = this.setup(id);
    const scene = bytes == null ? null : await this.loadMesh(bytes);
    if (!current()) { if (scene) dispose(scene); return; }
    dispose(s.fixtures);
    s.fixtures.clear();
    scene?.updateMatrixWorld(true);
    scene?.traverse((node) => {
      if (!node.isMesh) return;
      const mesh = new THREE.Mesh(node.geometry.clone().applyMatrix4(node.matrixWorld),this.fixtureMaterial);
      mesh.userData = {...node.geometry.userData};
      s.fixtures.add(mesh);
    });
    if (scene) dispose(scene);
    this.syncVisibility();
  }

  setPaths(id, ops) {
    this.setup(id).paths.set(ops);
    this.syncVisibility();
  }

  // One op's path, added or replaced while its plan is being made.
  putPath(id, op) {
    this.setup(id).paths.put(op);
    this.syncVisibility();
  }

  async setVolume(id, metadata, decoded, signal) {
    const s = this.setup(id);
    const volume = new StockVolume(this.renderer);
    volume.setHeat(this.heat);
    await volume.upload(metadata,decoded,signal);
    if (signal?.aborted) {
      volume.dispose();
      signal.throwIfAborted();
    }
    s.volume?.dispose();
    s.volume = volume;
    s.group.add(volume.mesh);
    this.syncVisibility();
  }

  hasVolume(id) { return Boolean(this.setups.get(id)?.volume); }

  // Stock coloured by its thickness over the part, in every setup.
  setHeat(on) {
    this.heat = Boolean(on);
    for (const s of this.setups.values()) s.volume?.setHeat(this.heat);
    this.dirty();
  }

  // ---------- playhead ----------

  setTimeline(id, timeline, library) {
    const s = this.setup(id);
    s.timeline = timeline;
    s.displayTools = timeline?.tools?.map(tool => displayTool(tool,library));
    if (s.volume && !timeline) {
      s.volume.dispose();
      s.volume = null;
      this.dirty();
    }
    if (s.volume) s.volume.timeline = timeline;
    if (this.playhead?.[0] === id) this.redrawTrail();
    if (this.preview?.setup === id) this.previewTool(this.preview);
  }

  // While a toolpath's tool is being chosen, its tool and holder stand at
  // the first cut so their size and reach can be judged against the part,
  // until the playhead reaches that cut; from there the tool follows the
  // playhead again. null hands the tool back to the playhead. The tool
  // stands there only while held (`holdTool`); another toolpath shown is
  // not held.
  previewTool(target, selected = target?.op ?? null) {
    // The open operation outlives its Tool tab and may have no simulation yet.
    if (this.pathSelection !== selected) {
      this.pathSelection = selected;
      for (const s of this.setups.values()) {
        s.paths.focus(selected, null);
        this.drawTrail(s, null);
      }
    }
    const same = target && this.preview && target.setup === this.preview.setup && target.op === this.preview.op;
    if (!same) this.held = false;
    this.preview = target;
    this.syncHolder();
    const playhead = this.playhead;
    // Clearing a preview can restore the cutter in the setup already in
    // view. Only an explicit playhead move can take us back to another setup.
    if (playhead && playhead[0] === (target?.setup ?? this.active)) {
      this.setPlayhead(...playhead);
      return;
    }
    if (!target) { this.showTool(null); return; }
    if (this.active !== target.setup && this.setups.has(target.setup)) this.activate(target.setup,true);
    const s = this.setups.get(target.setup);
    if (s) this.drawTrail(s,null);
    this.placePreview(this.previewCut());
    this.placeTool();
    this.dirty();
  }

  // Holds the previewed toolpath's tool at its first cut, to judge its
  // reach, while the playhead stays where it is now: playback, a scrub or a
  // jump to a collision moves it and lets go, so the tool shows where the
  // machine has it. Laying the clock out again at the same time keeps it.
  holdTool() {
    if (!this.preview) return;
    this.held = true;
    this.setLive(false);
    this.heldAt = this.playhead?.[1] ?? null;
    this.previewTool(this.preview);
  }

  // The previewed toolpath's first cutting move while the playhead at t has
  // not reached it, else -1.
  previewCut(t) {
    const s = this.setups.get(this.preview.setup);
    return s?.timeline ? heldCut(s.timeline,this.preview.op,t) : -1;
  }

  // The tool and its pose at the start of the toolpath's first cutting move.
  placePreview(index) {
    if (index < 0) { this.showTool(null); return; }
    const {timeline,displayTools} = this.setups.get(this.preview.setup);
    this.motion = null;
    this.pose = poseAt(timeline,jointsAt(timeline,{index,fraction:0}),'part',index);
    this.showTool(displayTools[timeline.tool[index]]);
  }

  // Draws one toolpath whole in place of the playhead's, as for the open
  // toolpath while it waits behind the fence for its new plan.
  showPath(id, op) {
    const s = this.setups.get(id);
    if (!s) return;
    if (this.pathSelection !== undefined && op !== this.pathSelection) return;
    s.paths.focus(op, null);
    this.drawTrail(s,null);
    this.dirty();
  }

  // While the playhead is played or scrubbed, the tool draws its trail
  // behind the playhead's move (`headAt`) and its path stays behind as
  // context. Where the simulation does not reach (no head), and for a held
  // tool, a path shown whole or picking, the path is drawn as it is.
  drawTrail(s, head) {
    const matches = this.pathSelection == null || this.pathSelection === this.playhead?.[2];
    const on = matches && this.live && !this.held && !this.picking && head && s.trail.show(s.timeline,head);
    if (!on) s.trail.hide();
    s.paths.subdue(Boolean(on));
    this.dirty();
  }

  // The trail again at the playhead, after what it depends on changed.
  redrawTrail() {
    const [id, t, op] = this.playhead ?? [];
    const s = this.setups.get(id);
    if (s) this.drawTrail(s,headAt(s.timeline,t,op));
  }

  // t is the setup clock in seconds; op the display op id whose path is in focus.
  setPlayhead(id, t, op) {
    this.playhead = [id,t,op];
    this.motion = null;
    if (this.held) {
      if (this.heldAt == null) this.heldAt = t;
      else if (Math.abs(t-this.heldAt) > 1e-9) this.held = false;
    }
    const s = this.setups.get(id);
    if (!s) return;
    // The playhead turns the view to its setup, unless another is pinned:
    // then its tool is not shown over the pinned setup's part.
    if (this.pinned && this.pinned !== id) { this.showTool(null); return; }
    if (id !== this.active) this.activate(id,true);
    s.volume?.setTime(t);
    const selected = this.pathSelection ?? null;
    s.paths.focus(selected, this.live && selected === op ? t : null);
    const timeline = s.timeline;
    // One move at the playhead, on its own toolpath, places the tool, its
    // motion and its trail.
    const head = headAt(timeline,t,op);
    this.drawTrail(s,head);
    // Past what a simulation of the toolpaths made so far covers, only
    // their paths play.
    if (timeline?.partial && t > timeline.total) this.showTool(null);
    else if (head) {
      // Between moves (a dwell, a tool change) nothing is moving.
      if (t <= timeline.t1[head.index] + 1e-6) this.motion = motionAt(timeline,head);
      const joints = jointsAt(timeline,head);
      this.pose = poseAt(timeline,joints,'part',head.index);
      const toolIndex = timeline.tool[head.index];
      this.showTool(s.displayTools[toolIndex]);
    }
    if (this.held && this.preview?.setup === id) {
      const cut = this.previewCut(t);
      if (cut >= 0) this.placePreview(cut);
    }
    this.placeTool();
    this.dirty();
  }

  showTool(tool) {
    if (this.shownTool === tool) return;
    this.shownTool = tool;
    const key = tool ? tool.id : '';
    this.toolKey = key;
    this.tool.clear();
    if (!tool) return;
    // A T number can be remounted or assigned a different grind on a new
    // timeline. Keep only the latest mesh for it, outside the per-frame path.
    const signature = JSON.stringify([tool.revolved,tool.grind]);
    const cached = this.toolModels.get(key);
    if (cached?.signature !== signature) {
      if (cached) dispose(cached.model);
      this.toolModels.set(key,{signature,model:toolModel(tool,toolFinish)});
    }
    this.tool.add(this.toolModels.get(key).model);
    this.syncHolder();
  }

  // While a toolpath is open or picked for, the holder's see-through bulk
  // would sit over the work, so only the cutter and shank show; choosing the
  // toolpath's tool brings the holder back, to judge its reach.
  syncHolder() {
    const shown = !(this.picking || this.editing) || Boolean(this.preview);
    this.tool.traverse((node) => { if (node.userData.holder) node.visible = shown; });
  }

  placeTool() {
    const s = this.setups.get(this.active);
    if (!s) return;
    const tip = new V3(...this.pose.tip).applyMatrix4(this.work.matrix);
    const axis = new V3(...this.pose.axis).transformDirection(this.work.matrix);
    if (this.view === 'machine') {
      // The table carries the part under a still spindle.
      this.stage.position.set(-tip.x,-tip.y,0);
      tip.set(0,0,tip.z);
    } else this.stage.position.set(0,0,0);
    this.tool.position.copy(tip);
    this.tool.quaternion.setFromUnitVectors(new V3(0,0,1),axis.normalize());
    this.syncToolVisibility();
    this.head.position.set(0,90,tip.z+120);
  }

  // ---------- setup transitions ----------

  activate(id, animate) {
    const from = this.active && this.setups.get(this.active);
    const to = this.setup(id);
    this.active = id;
    this.syncMarker();
    if (from !== to && this.pickDirection) this.setPickedDirection(null);
    if (from !== to) this.setHighlight(...this.lit);
    if (!animate || !from || !from.frame || !to.frame || from === to) {
      this.transition = null;
      this.work.matrix.copy(this.restingWork(to));
      this.work.matrixWorldNeedsUpdate = true;
      this.fixtures.matrix.copy(this.worldFromWork(to));
      this.syncVisibility();
      return;
    }
    // Generic transition: the workpiece travels from its pose in the old
    // setup to the pose the new setup frame gives it, about its own centre.
    const workAtoB = workFromModel(to.frame).multiply(workFromModel(from.frame).invert());
    const end = this.worldFromWork(to).multiply(workAtoB);
    const start = this.worldFromWork(from);
    const pivot = from.center.clone();
    const p0 = pivot.clone().applyMatrix4(start), p1 = pivot.clone().applyMatrix4(end);
    const q1 = new THREE.Quaternion().setFromRotationMatrix(end);
    const lift = q1.angleTo(new THREE.Quaternion()) > .01 ? Math.max(40,from.radius*.9) : 0;
    this.transition = {t0:performance.now(),ms:lift ? 1100 : 500,from,to,pivot,p0,p1,q1,lift};
    from.group.visible = true;
    this.syncVisibility();
  }

  stepTransition(now) {
    const tr = this.transition;
    const k = Math.min(1,(now-tr.t0)/tr.ms), e = ease(k);
    const q = new THREE.Quaternion().slerp(tr.q1,e);
    const p = tr.p0.clone().lerp(tr.p1,e);
    p.z += Math.sin(Math.PI*k)*tr.lift;
    const m = new THREE.Matrix4().compose(p,q,new V3(1,1,1)).multiply(new THREE.Matrix4().makeTranslation(-tr.pivot.x,-tr.pivot.y,-tr.pivot.z));
    this.work.matrix.copy(m);
    this.work.matrixWorldNeedsUpdate = true;
    // Workholding opens and re-seats around the move.
    const fade = Math.abs(1-2*k);
    this.fixtureMaterial.opacity = Math.max(.08,fade)*(1-.78*this.dim);
    if (k >= .5 && this.fixtures.matrix !== tr.to) {
      this.fixtures.matrix.copy(this.worldFromWork(tr.to));
      this.fixtures.matrixWorldNeedsUpdate = true;
    }
    tr.from.fixtures.visible = k < .5 && this.layers.fixtures;
    tr.to.fixtures.visible = k >= .5 && this.layers.fixtures;
    if (k >= 1) {
      this.transition = null;
      this.work.matrix.copy(this.restingWork(tr.to));
      this.fixtures.matrix.copy(this.worldFromWork(tr.to));
      this.fixtureMaterial.opacity = 1-.78*this.dim;
      this.syncVisibility();
    }
  }

  // While a toolpath's picks are being made, the part stands clear: no
  // stock left over it and no tool in front of it, and its path is faint.
  setPicking(on, picker = null) {
    // A scrub can reveal stock while the Geometry tab stays open. Starting
    // another pick needs the model clear again. Ordinary redraws during the
    // same pick must leave the playhead and the display preferences alone.
    if (picker !== this.activePicker && this.canvas?.style) this.canvas.style.cursor = picker ? 'crosshair' : 'grab';
    const entering = picker != null && picker !== this.activePicker;
    this.activePicker = picker;
    if (this.picking === Boolean(on) && !entering) return;
    this.picking = Boolean(on);
    if (this.picking) {
      this.revealed = false;
      this.setLive(false);
    }
    this.redrawTrail();
    this.syncVisibility();
  }

  // While a toolpath is open for editing, the stock left stays out of the
  // way of its part and path until the playhead is moved or played. Once the
  // sim has been played, opening a toolpath keeps its stock in view: the
  // part with its holes drawn open would say they are cut.
  setEditing(on, refusal = null) {
    this.refusal = refusal;
    this.syncMarker();
    if (this.editing === Boolean(on)) return;
    this.editing = Boolean(on);
    this.syncVisibility();
  }

  // The tool stands over the part only while it is being chosen, or once
  // the playhead has been moved or played.
  toolQuiet() {
    return (this.picking || this.editing && !this.preview) && !this.revealed;
  }

  // The authored axis belongs to the tool editor. An inspection, a scrub
  // or playback shows the actual machine pose, including when paused.
  setLive(live) {
    this.live = live;
    if (this.cutGaps) {
      this.cutGaps.visible = !live;
      this.dirty();
    }
    if (this.surfacePatches) {
      this.surfacePatches.visible = !live;
      this.dirty();
    }
    if (this.pickDirection) {
      this.pickDirection.visible = !live;
      this.dirty();
    }
  }

  // Playback or a scrub: the tool goes where the machine has it, even
  // before the open toolpath's first cut, until a tool is held again.
  reveal() {
    this.held = false;
    this.setLive(true);
    if (this.revealed) return;
    this.revealed = true;
    this.syncVisibility();
  }

  syncVisibility() {
    const moving = this.transition, quiet = (this.picking || this.editing) && !this.revealed;
    const paths = this.layers.paths && !moving && !this.modelOnly;
    if (this.ghostPaths) {
      this.ghostPaths.group.visible = paths;
      this.ghostPaths.travel.value = this.layers.travel;
    }
    for (const [id, s] of this.setups) {
      const shown = id === this.active || (moving && s === moving.from);
      const own = moving ? s === moving.from : id === this.active;
      s.group.visible = Boolean(own || (!moving && shown));
      if (s.volume) s.volume.mesh.visible = this.layers.stock && !quiet && !this.modelOnly;
      if (s.edges) s.edges.visible = this.layers.edges;
      this.syncOrigin(s);
      s.paths.travel.value = this.layers.travel !== false;
      s.paths.group.visible = paths;
      s.paths.quiet(Boolean(this.picking));
      if (!moving) s.fixtures.visible = id === this.active && this.layers.fixtures;
    }
    this.syncToolVisibility();
    this.syncHolder();
    this.dirty();
  }

  syncToolVisibility() {
    const visible = this.layers.toolAssembly !== false && !this.modelOnly;
    if (this.angleTool) this.angleTool.visible = visible;
    this.tool.visible = visible && !this.angleTool && !this.transition && !this.toolQuiet() && Boolean(this.toolKey);
  }

  setLayer(name, on) {
    this.layers[name] = on;
    this.syncVisibility();
  }

  setModelOnly(on) {
    if (Boolean(this.modelOnly) === on) return false;
    this.modelOnly = on;
    this.syncVisibility();
    return true;
  }

  // ---------- views ----------

  setView(view) {
    this.view = view;
    for (const m of [this.table,this.column,this.head]) m.visible = view === 'machine';
    this.placeTool();
    this.dirty();
  }

  layoutMachine() {
    const s = this.setups.get(this.active);
    const size = s?.size ?? new V3(120,80,30);
    const w = Math.max(400,size.x*3.2), d = Math.max(220,size.y*2.4);
    this.table.scale.set(w,d,18);
    this.table.position.set(0,0,-9-(this.fixtureDepth ?? 30));
    this.column.scale.set(w*.4,110,600);
    this.column.position.set(0,d/2+120,200);
    this.head.scale.set(120,190,170);
    this.grid.position.z = -(this.fixtureDepth ?? 30)-18.2;
  }

  setLock(lock) {
    if (lock === this.lock) return;
    const old = this.cam.t.clone();
    this.lock = lock;
    this.cam.t.copy(this.baseTarget());
    this.off.add(old).sub(this.cam.t);
    this.tween = null;
    this.undive();
    this.dirty();
  }

  baseTarget() {
    const s = this.setups.get(this.active);
    if (this.lock === 'tool') return new V3(0,0,6);
    return new V3(0,0,s ? s.center.z-(s.bottom ?? 0) : 0);
  }

  // Camera distance needed to fit a sphere in either aspect ratio.
  distanceForRadius(radius) {
    const half = this.camera.fov/2*Math.PI/180;
    const h = Math.min(half,Math.atan(Math.tan(half)*this.camera.aspect));
    return radius/Math.sin(h);
  }

  // Far enough to see the stock and, when shown, the workholding round it:
  // a chuck bigger than the bar must not leave the camera inside it.
  fitRadius() {
    const s = this.setups.get(this.active);
    let radius = s?.radius ?? 100;
    if (s?.fixtures?.visible && s.fixtures.children.length) {
      const box = new THREE.Box3().setFromObject(s.fixtures);
      if (!box.isEmpty()) radius = Math.max(radius, box.getBoundingSphere(new THREE.Sphere()).radius);
    }
    return this.distanceForRadius(radius*1.35);
  }

  // Quiets everything but what a toolpath cuts, leaving the camera alone.
  // A toolpath opened is looked at whole: its path plain, with no trail.
  emphasize() {
    this.setLive(false);
    this.redrawTrail();
    this.dimTarget = 1;
    this.dirty();
  }

  camTo(th, ph, r, t, ms = 480) {
    let d = th-this.cam.th;
    d = Math.atan2(Math.sin(d),Math.cos(d));
    this.tween = {t0:performance.now(),ms,a:{th:this.cam.th,ph:this.cam.ph,r:this.cam.r,t:this.cam.t.clone()},
      b:{th:this.cam.th+d,ph,r,t}};
    this.dirty();
  }

  home(animate = true) {
    this.undive();
    if (animate) this.camTo(HOME[0],HOME[1],this.fitRadius(),this.baseTarget());
    else Object.assign(this.cam,{th:HOME[0],ph:HOME[1],r:this.fitRadius(),t:this.baseTarget()});
    this.dirty();
  }

  // Home includes workholding. Fit drills down to the operation in the
  // current orientation, including indexed and machine views. Do not let
  // a transfer to the next region or the reach of a chuck set the scale.
  fit() {
    const s = this.setups.get(this.active);
    const box = s?.paths.cutBounds();
    if (box && this.lock === 'work' && !this.transition) {
      const target = s.group.localToWorld(box.getCenter(new V3()));
      const radius = Math.max(1, box.getSize(new V3()).length()/2);
      this.camTo(this.cam.th,this.cam.ph,this.distanceForRadius(radius*1.15),target);
    } else {
      this.camTo(this.cam.th,this.cam.ph,this.fitRadius(),this.baseTarget());
    }
  }

  standardView(name) {
    const v = VIEWS[name];
    if (v) this.camTo(v[0],v[1],this.cam.r,this.cam.t.clone());
  }

  // Dive: fly to what a toolpath cuts and quiet everything else.
  dive(faceIds, points = []) {
    const s = this.setups.get(this.active);
    if (!s) return;
    const box = new THREE.Box3();
    for (const point of points) box.expandByPoint(new V3(...point));
    for (const id of faceIds) {
      const mesh = this.faceMesh(s,id);
      if (mesh) { mesh.geometry.computeBoundingBox(); box.union(mesh.geometry.boundingBox); }
    }
    const pathBox = s.paths.focusBounds();
    if (box.isEmpty() && pathBox) box.copy(pathBox);
    if (box.isEmpty()) return;
    const c = box.getCenter(new V3()).applyMatrix4(this.worldFromWork(s));
    const R = Math.max(12,box.getSize(new V3()).length()/2);
    this.dimTarget = 1;
    if (this.lock === 'tool') c.set(0,0,6);
    this.camTo(this.cam.th,Math.max(.55,Math.min(1.08,this.cam.ph)),Math.min(this.fitRadius(),this.distanceForRadius(R*2.2)),c,700);
  }

  undive() {
    if (!this.dimTarget) return;
    this.dimTarget = 0;
    this.dirty();
  }

  applyDim() {
    const d = this.dim;
    this.fixtureMaterial.opacity = 1-.78*d;
    this.fixtureMaterial.depthWrite = d < .01;
    this.grid.material.opacity = .13*(1-.5*d);
  }

  applyCamera() {
    const c = this.cam, sp = Math.sin(c.ph);
    const focus = c.t.clone().add(this.off);
    this.camera.position.set(focus.x+c.r*sp*Math.cos(c.th),focus.y+c.r*sp*Math.sin(c.th),focus.z+c.r*Math.cos(c.ph));
    this.camera.near = Math.max(.5,c.r/200);
    this.camera.far = c.r*20+4000;
    this.camera.updateProjectionMatrix();
    this.camera.lookAt(focus);
    this.camera.updateMatrixWorld();
    const e = this.camera.matrixWorld.elements;
    const right = new V3(e[0],e[1],e[2]), up = new V3(e[4],e[5],e[6]);
    this.key.position.copy(this.camera.position).addScaledVector(right,-c.r*.35).addScaledVector(up,c.r*.5);
    this.key.target.position.copy(focus);
    this.syncCube();
  }

  syncCube() {
    const m = this.camera.matrixWorldInverse.copy(this.camera.matrixWorld).invert().elements;
    const R = (v) => [m[0]*v[0]+m[4]*v[1]+m[8]*v[2],-(m[1]*v[0]+m[5]*v[1]+m[9]*v[2]),m[2]*v[0]+m[6]*v[1]+m[10]*v[2]];
    for (const b of this.cubeButtons) {
      const [n0,u0,v0] = CUBE_FACES[b.dataset.v];
      const n = R(n0), u = R(u0), v = R(v0);
      b.style.transform = 'matrix3d('+[u[0],u[1],u[2],0,-v[0],-v[1],-v[2],0,n[0],n[1],n[2],0,n[0]*26,n[1]*26,n[2]*26,1]
        .map((x) => x.toFixed(4)).join(',')+')';
    }
  }

  // ---------- picking ----------

  ndc(x, y) {
    const r = this.canvas.getBoundingClientRect();
    return new THREE.Vector2((x-r.left)/r.width*2-1,-((y-r.top)/r.height)*2+1);
  }

  // A ray can pass right through an opening without a mesh hit.
  viewRay(x, y) {
    if (!this.setups.get(this.active)?.part || this.transition) return null;
    this.raycaster.setFromCamera(this.ndc(x,y),this.camera);
    const ray = this.raycaster.ray.clone().applyMatrix4(this.work.matrixWorld.clone().invert());
    return {origin:ray.origin.toArray(), direction:ray.direction.toArray()};
  }

  // Returns the face, triangle index, and setup-frame point and normal under the cursor.
  pick(x, y) {
    const s = this.setups.get(this.active);
    if (!s?.part || this.transition) return null;
    this.raycaster.setFromCamera(this.ndc(x,y),this.camera);
    const hit = this.raycaster.intersectObjects(s.part.children,false)[0];
    if (!hit) return null;
    const inverse = this.work.matrixWorld.clone().invert();
    const point = hit.point.clone().applyMatrix4(inverse);
    const normal = hit.face.normal.clone().normalize();
    if (normal.dot(this.raycaster.ray.direction.clone().transformDirection(inverse)) > 0) normal.negate();
    const face = hit.object.userData.faceIds?.[hit.faceIndex];
    return {face, triangle:hit.faceIndex, point, normal};
  }

  // Every face of the part along the line of sight at the cursor, nearest
  // first, each once.
  facesAt(x, y) {
    const s = this.setups.get(this.active);
    if (!s?.part || this.transition) return [];
    this.raycaster.setFromCamera(this.ndc(x,y),this.camera);
    const out = [];
    for (const hit of this.raycaster.intersectObjects(s.part.children,false)) {
      const face = hit.object.userData.faceIds?.[hit.faceIndex];
      if (face != null && !out.includes(face)) out.push(face);
    }
    return out;
  }

  // Whether a setup-frame point on the part is in sight: no part surface
  // stands between it and the camera. Points on an edge sit on its faces,
  // so a small allowance keeps the faces it lies on from hiding it.
  seen(point) {
    const s = this.setups.get(this.active);
    if (!s?.part) return true;
    const at = new V3(...point).applyMatrix4(this.work.matrixWorld);
    const from = this.camera.getWorldPosition(new V3());
    const far = from.distanceTo(at);
    this.raycaster.set(from, at.clone().sub(from).normalize());
    const hit = this.raycaster.intersectObjects(s.part.children,false)[0];
    return !hit || hit.distance >= far - Math.max(.3, far*1e-3);
  }

  // Intersect the pointer with a plane in the setup's zero-angle frame.
  pickRestingPlane(x, y, point, direction) {
    this.raycaster.setFromCamera(this.ndc(x, y), this.camera);
    const ray = this.raycaster.ray.clone().applyMatrix4(this.zeroAngleWorld().invert());
    const normal = new V3(...direction);
    if (Math.abs(ray.direction.dot(normal)) < .08) return null;
    return ray.intersectPlane(new THREE.Plane().setFromNormalAndCoplanarPoint(normal, new V3(...point)), new V3())?.toArray();
  }

  zeroAngleWorld() {
    const matrix = this.work.matrixWorld.clone();
    return this.turn ? matrix.multiply(this.turn.clone().invert()) : matrix;
  }

  // The dial has its own tool at the ring, away from any previous cut.
  setAngleTool(tip, direction, tool) {
    if (!tip) {
      if (this.angleTool) { this.work.remove(this.angleTool); dispose(this.angleTool); this.angleTool = null; }
      this.placeTool();
      this.dirty();
      return;
    }
    const key = tool?.revolved ?? tool;
    if (!this.angleTool || this.angleToolKey !== key) {
      if (this.angleTool) { this.work.remove(this.angleTool); dispose(this.angleTool); }
      this.angleTool = tool?.revolved ? toolModel(tool) : new THREE.Group();
      if (!tool?.revolved && tool?.diameter > 0) {
        const cutter = new THREE.MeshStandardMaterial({color:0xf2f6fb});
        const holder = new THREE.MeshStandardMaterial({color:0x9db8e0,transparent:true,opacity:.55});
        const flute = Math.min(tool.stickout, tool.flute_length ?? tool.stickout);
        for (const [material, diameter, bottom, length] of [
          [cutter,tool.diameter,0,flute],
          [cutter,tool.shank_diameter ?? tool.diameter,flute,tool.stickout-flute],
          [holder,tool.holder_diameter,tool.stickout,tool.holder_length],
        ]) {
          if (!(diameter > 0 && length > 0)) continue;
          const mesh = new THREE.Mesh(new THREE.CylinderGeometry(diameter/2,diameter/2,length,24), material);
          mesh.rotation.x = Math.PI/2;
          mesh.position.z = bottom + length/2;
          this.angleTool.add(mesh);
        }
      }
      this.angleToolKey = key;
      this.work.add(this.angleTool);
    }
    this.angleTool.position.fromArray(tip);
    this.angleTool.quaternion.setFromUnitVectors(new V3(0,0,1),new V3(...direction));
    this.syncToolVisibility();
    this.dirty();
  }

  // Screen positions of setup-frame points given as arrays.
  projectAll(points) { return points.map((p) => this.project(p)); }

  // Screen position in CSS pixels relative to the canvas, with the
  // homogeneous divisor used to recover positions along projected edges.
  project(point, zeroAngle = false) {
    const [x, y, z] = Array.isArray(point) ? point : [point.x, point.y, point.z];
    const p = new THREE.Vector4(x, y, z, 1)
      .applyMatrix4(zeroAngle ? this.zeroAngleWorld() : this.work.matrixWorld)
      .applyMatrix4(this.camera.matrixWorldInverse)
      .applyMatrix4(this.camera.projectionMatrix);
    const r = this.canvas.getBoundingClientRect();
    return {x:(p.x/p.w+1)/2*r.width, y:(1-p.y/p.w)/2*r.height, behind:p.w <= 0 || p.z/p.w > 1, clipW:p.w};
  }

  stockLeft(point, normal) {
    const s = this.setups.get(this.active);
    return s?.volume ? s.volume.thicknessAt(point,normal) : null;
  }

  // A picked point or issue takes priority. The passive location of the
  // selected refusal is visible through stock and never steals a face pick.
  setMarker(point) {
    this.explicitMark = point && {setup:this.active, xyz:Array.isArray(point) ? point : point.toArray()};
    this.syncMarker();
  }

  syncMarker() {
    const explicit = this.explicitMark?.setup === this.active && this.explicitMark;
    const mark = explicit || this.refusal;
    const xyz = mark?.setup === this.active && mark?.xyz;
    this.marker.visible = Boolean(xyz);
    if (xyz) this.marker.position.fromArray(xyz);
    this.drawEntryAttempt(xyz && !explicit ? mark.attempt : null, xyz && !explicit ? mark.contact : null);
    this.dirty();
  }

  // Evidence is already in the setup's work frame. Draw only the sampled
  // motion, checked assembly and clearance witness the planner supplied.
  drawEntryAttempt(attempt, contact) {
    const key = attempt || contact ? JSON.stringify([attempt, contact]) : null;
    if (key === this.entryAttemptKey) return;
    this.entryAttemptKey = key;
    if (this.entryAttempt) {
      this.work.remove(this.entryAttempt);
      dispose(this.entryAttempt);
      this.entryAttempt = null;
    }
    if (!key) return;
    const group = this.entryAttempt = new THREE.Group();
    const amber = 0xffc567;
    if (attempt?.points?.length > 1) {
      const line = new THREE.Line(new THREE.BufferGeometry().setFromPoints(attempt.points.map((p) => new V3(...p))),
        new THREE.LineDashedMaterial({color:0xff8fd5,dashSize:1.2,gapSize:.75,depthTest:false,depthWrite:false,transparent:true}));
      line.computeLineDistances();
      line.renderOrder = 11;
      group.add(line);
    }
    if (attempt?.revolved) {
      const model = toolModel(attempt, (kind) => new THREE.MeshBasicMaterial({color:amber,
        transparent:true,opacity:kind === 'cutter' ? .4 : .18,depthTest:false,depthWrite:false}));
      model.position.fromArray(attempt.tip);
      model.quaternion.setFromUnitVectors(new V3(0,0,1),new V3(...attempt.axis).normalize());
      for (const mesh of model.children) mesh.renderOrder = 10;
      group.add(model);
    }
    if (contact) {
      const witness = new THREE.Mesh(new THREE.SphereGeometry(1,16,10),
        new THREE.MeshBasicMaterial({color:0xff6168,depthTest:false,depthWrite:false,transparent:true}));
      witness.position.fromArray(contact);
      witness.renderOrder = 13;
      group.add(witness);
    }
    this.work.add(group);
  }

  // The selected axis points from tip to holder. The arrow approaches the
  // picked point from the holder side and does not represent a tool move.
  setPickedDirection(direction) {
    const key = direction ? JSON.stringify([this.active, direction]) : null;
    if (key === this.pickDirectionKey) return;
    this.pickDirectionKey = key;
    if (this.pickDirection) {
      this.work.remove(this.pickDirection);
      dispose(this.pickDirection);
      this.pickDirection = null;
    }
    if (direction) {
      const tip = new V3(...direction.tip);
      const axis = new V3(...direction.axis).normalize();
      const length = Math.max(5, Math.min(25, (this.setups.get(this.active)?.radius ?? 40) * .35));
      const base = tip.clone().addScaledVector(axis, length);
      const neck = tip.clone().addScaledVector(axis, length * .22);
      const color = 0x6cc4ff;
      const material = new THREE.MeshBasicMaterial({color,depthTest:false,depthWrite:false,transparent:true});
      const group = this.pickDirection = new THREE.Group();
      group.visible = !this.live;
      const head = new THREE.Mesh(new THREE.ConeGeometry(length * .08,length * .22,12),material);
      head.position.copy(tip).lerp(neck,.5);
      head.quaternion.setFromUnitVectors(new V3(0,1,0),axis.clone().negate());
      const stem = new THREE.Mesh(new THREE.CylinderGeometry(length * .022,length * .022,length * .78,12),material.clone());
      stem.position.copy(neck).lerp(base,.5);
      stem.quaternion.setFromUnitVectors(new V3(0,1,0),axis);
      head.renderOrder = stem.renderOrder = 12;
      group.add(head, stem);
      this.work.add(group);
    }
    this.dirty();
  }

  // Height planes in the active setup's frame: [{corners:[4 × [x,y,z]],
  // color, label, strong, ghost}]. A strong plane is the one being looked
  // at; a ghost is a level being picked, drawn dashed.
  setPlanes(planes = []) {
    const key = JSON.stringify([planes]);
    if (key === this.planesKey) return;
    this.planesKey = key;
    for (const child of [...this.planes.children]) { this.planes.remove(child); dispose(child); }
    // A plane is four corners; a cylinder or sphere brings its own
    // triangles, outline loops and lines.
    for (const plane of planes) {
      const corners = plane.corners.map((c) => new V3(...c));
      const color = new THREE.Color(plane.color);
      const triangles = plane.triangles?.map((c) => new V3(...c)) ?? [corners[0],corners[1],corners[2],corners[0],corners[2],corners[3]];
      const sheet = new THREE.Mesh(new THREE.BufferGeometry().setFromPoints(triangles),
        new THREE.MeshBasicMaterial({color,transparent:true,opacity:plane.strong || plane.ghost ? .2 : .07,side:THREE.DoubleSide,depthWrite:false}));
      sheet.renderOrder = 8;
      this.planes.add(sheet);
      const material = () => plane.ghost ? new THREE.LineDashedMaterial({color,dashSize:3,gapSize:2,transparent:true,depthTest:false})
        : new THREE.LineBasicMaterial({color,transparent:true,opacity:plane.strong ? 1 : .6,depthTest:false});
      const outline = [
        ...(plane.loops ?? [plane.corners]).map((loop) => new THREE.LineLoop(new THREE.BufferGeometry().setFromPoints(loop.map((c) => new V3(...c))), material())),
        ...(plane.lines?.length ? [new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(plane.lines.flat().map((c) => new V3(...c))), material())] : []),
      ];
      for (const edge of outline) {
        edge.computeLineDistances();
        edge.renderOrder = 9;
        this.planes.add(edge);
      }
    }
    this.dirty();
  }

  // Snap points for picking a zero, in the active setup's frame: [{point,
  // kind ('corner'|'edgeMid'|'faceCentre'|'boxCentre'), ref ('stock'|'part')}], and the
  // index of the one under the cursor. Each box is outlined dashed; markers
  // keep one size on screen and draw over the part.
  setSnaps(snaps = [], hot = null, boxes = []) {
    const key = JSON.stringify([snaps, hot, boxes]);
    if (key === this.snapsKey) return;
    this.snapsKey = key;
    for (const child of [...this.snaps.children]) { this.snaps.remove(child); child.geometry?.dispose(); child.material?.dispose(); }
    for (const {box, ref, axis, frame} of boxes) {
      if (!box?.min || !box?.max) continue;
      const [a, b] = [box.min, box.max];
      const pts = axis == null ? boxEdges(a, b) : barEdges(a, b, axis);
      if (frame) {
        const transform = workFromModel(frame);
        for (const p of pts) p.applyMatrix4(transform);
      }
      const lines = new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(pts),
        new THREE.LineDashedMaterial({color:SNAP_COLORS[ref],dashSize:2.5,gapSize:2,transparent:true,opacity:.85,depthTest:false}));
      lines.computeLineDistances();
      lines.renderOrder = 10;
      this.snaps.add(lines);
    }
    snaps.forEach((snap, i) => {
      const on = i === hot;
      const sprite = new THREE.Sprite(new THREE.SpriteMaterial({map:snapTexture(snap.kind, snap.ref, on),
        depthTest:false,transparent:true,sizeAttenuation:false}));
      const size = on ? .03 : snap.kind === 'corner' ? .015 : .013;
      sprite.scale.set(size,size,1);
      sprite.position.fromArray(snap.point);
      sprite.renderOrder = on ? 13 : 12;
      this.snaps.add(sprite);
    });
    this.dirty();
  }

  setGhost(ops) {
    this.ghostPaths.set(ops ?? []);
    this.dirty();
  }

  // ---------- input ----------

  bindInput(cube) {
    const c = this.canvas, pointers = new Map();
    let drag = null;
    const orbit = (dx, dy) => {
      this.cam.th -= dx*.0065;
      this.cam.ph = Math.max(.001,Math.min(Math.PI-.001,this.cam.ph-dy*.0065));
      this.tween = null; this.dirty();
    };
    const pan = (dx, dy) => {
      const e = this.camera.matrixWorld.elements;
      const k = 2*this.cam.r*Math.tan(this.camera.fov/2*Math.PI/180)/(c.clientHeight*this.camera.zoom);
      this.cam.t.addScaledVector(new V3(e[0],e[1],e[2]),-dx*k).addScaledVector(new V3(e[4],e[5],e[6]),dy*k);
      this.tween = null; this.dirty();
    };
    const zoom = (k, x, y) => {
      const at = this.ndc(x,y), e = this.camera.matrixWorld.elements;
      const ray = new V3(at.x,at.y,-1).applyMatrix4(this.camera.projectionMatrixInverse);
      const nr = Math.max(20,Math.min(8000,this.cam.r*k)), s = 1-nr/this.cam.r;
      const scale = s*this.cam.r/-ray.z;
      this.cam.t.addScaledVector(new V3(e[0],e[1],e[2]),ray.x*scale).addScaledVector(new V3(e[4],e[5],e[6]),ray.y*scale);
      this.cam.r = nr; this.tween = null; this.dirty();
    };
    this.orbit = orbit;
    c.addEventListener('contextmenu',(e) => e.preventDefault());
    // `grab(x, y)` (set by the app) claims a press for a handle under it;
    // that drag then moves the handle instead of the camera.
    c.addEventListener('pointerdown',(e) => {
      c.setPointerCapture(e.pointerId);
      pointers.set(e.pointerId,[e.clientX,e.clientY]);
      const grab = e.button === 0 && pointers.size === 1 ? this.grab?.(e.clientX,e.clientY) : null;
      drag = {x:e.clientX,y:e.clientY,moved:0,pan:e.button === 2 || e.button === 1 || e.shiftKey,d0:0,grab};
    });
    c.addEventListener('pointermove',(e) => {
      if (!pointers.has(e.pointerId)) {
        this.dispatchEvent(new CustomEvent('hover',{detail:{x:e.clientX,y:e.clientY,shift:e.shiftKey,alt:e.altKey}}));
        return;
      }
      const old = pointers.get(e.pointerId), dx = e.clientX-old[0], dy = e.clientY-old[1];
      pointers.set(e.pointerId,[e.clientX,e.clientY]);
      drag.moved += Math.abs(dx)+Math.abs(dy);
      if (drag.grab) { this.dispatchEvent(new CustomEvent('grab',{detail:{grab:drag.grab,x:e.clientX,y:e.clientY}})); return; }
      if (drag.moved > 4) this.dispatchEvent(new CustomEvent('hover',{detail:null}));
      if (pointers.size === 2) {
        const a = [...pointers.values()], d = Math.hypot(a[0][0]-a[1][0],a[0][1]-a[1][1]);
        if (drag.d0) zoom(drag.d0/d,(a[0][0]+a[1][0])/2,(a[0][1]+a[1][1])/2);
        drag.d0 = d; pan(dx/2,dy/2);
      } else if (drag.moved > 4) (drag.pan ? pan : orbit)(dx,dy);
    });
    const up = (e) => {
      if (!pointers.has(e.pointerId)) return;
      pointers.delete(e.pointerId);
      if (drag?.grab) { this.dispatchEvent(new CustomEvent('grab',{detail:{grab:drag.grab,x:e.clientX,y:e.clientY,done:true}})); drag = null; return; }
      if (drag && drag.moved <= 4 && e.type === 'pointerup' && e.button === 0) {
        // Motion below the drag threshold never generated a hover. Pick
        // at the press point, where the user saw the selection preview.
        this.dispatchEvent(new CustomEvent('click',{detail:{x:drag.x,y:drag.y,shift:e.shiftKey,alt:e.altKey}}));
      }
      if (drag) drag.d0 = 0;
    };
    c.addEventListener('pointerup',up);
    c.addEventListener('pointercancel',up);
    c.addEventListener('pointerleave',() => this.dispatchEvent(new CustomEvent('hover',{detail:null})));
    c.addEventListener('wheel',(e) => { e.preventDefault(); zoom(Math.exp(e.deltaY*.0012),e.clientX,e.clientY); },{passive:false});
    c.addEventListener('dblclick',() => this.fit());

    let d = null;
    cube.addEventListener('pointerdown',(e) => { d = {x:e.clientX,y:e.clientY,m:0,v:e.target.dataset.v}; cube.setPointerCapture(e.pointerId); });
    cube.addEventListener('pointermove',(e) => {
      if (!d) return;
      const dx = e.clientX-d.x, dy = e.clientY-d.y;
      d.x = e.clientX; d.y = e.clientY; d.m += Math.abs(dx)+Math.abs(dy);
      if (d.m > 4) orbit(dx*1.6,dy*1.6);
    });
    cube.addEventListener('pointerup',() => { if (d && d.m <= 4 && d.v) this.standardView(d.v); d = null; });
    cube.addEventListener('keydown',(e) => {
      if ((e.key === 'Enter' || e.key === ' ') && e.target.dataset.v) { e.preventDefault(); this.standardView(e.target.dataset.v); }
    });
  }

  // ---------- frame loop ----------

  frame(now) {
    // Playback keeps machine time even at a low frame rate; only a long stall
    // (a hidden tab, a debugger) is cut short.
    const dt = Math.min(.25,(now-this.lastFrame)/1000);
    this.lastFrame = now;
    this.dispatchEvent(new CustomEvent('tick',{detail:{dt}}));
    if (this.tween) {
      const k = Math.min(1,(now-this.tween.t0)/this.tween.ms), e = ease(k), {a,b} = this.tween;
      this.cam.th = a.th+(b.th-a.th)*e; this.cam.ph = a.ph+(b.ph-a.ph)*e; this.cam.r = a.r+(b.r-a.r)*e;
      this.cam.t.lerpVectors(a.t,b.t,e);
      if (k >= 1) this.tween = null;
      this.need = true;
    }
    if (Math.abs(this.dim-this.dimTarget) > .003) {
      this.dim += (this.dimTarget-this.dim)*Math.min(1,dt*6);
      this.applyDim();
      this.need = true;
    }
    if (this.transition) { this.stepTransition(now); this.placeTool(); this.need = true; }
    // The camera follows its lock target smoothly, so switching or moving never jumps.
    const want = this.lock === 'tool' ? this.tool.position : new V3();
    if (this.off.distanceToSquared(want) > 1e-4) { this.off.lerp(want,Math.min(1,dt*9)); this.need = true; }
    this.refineStill(now);
    if (this.need) {
      this.need = false;
      this.applyCamera();
      const started = performance.now();
      this.renderer.render(this.scene,this.camera);
      const finished = performance.now();
      this.adaptQuality(finished-started,finished);
      this.dispatchEvent(new CustomEvent('render'));
    }
    requestAnimationFrame((t) => this.frame(t));
  }
}
