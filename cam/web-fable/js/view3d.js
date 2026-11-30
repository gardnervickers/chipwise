// The one viewport: part, stock outline, toolpaths, simulated stock, tool. Damped orbit camera.
import * as THREE from 'three';
import { GLTFLoader } from '../vendor/GLTFLoader.js';
import { KIND } from './sim.js';

const DEG = Math.PI / 180;
const VIEWS = { iso: [-58, 30], top: [-90, 89.5], front: [-90, 0], right: [0, 0] };

function dispose(object) {
  object.traverse((node) => {
    node.geometry?.dispose();
    for (const material of [node.material].flat()) material?.dispose?.();
  });
  object.clear();
}

export class View {
  constructor(host) {
    this.host = host;
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: true });
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.canvas = this.renderer.domElement;
    host.append(this.canvas);
    this.scene = new THREE.Scene();
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8a8f99, 1.5));
    this.key = new THREE.DirectionalLight(0xffffff, 2.2);
    this.fill = new THREE.DirectionalLight(0xffffff, 0.7);
    this.scene.add(this.key, this.fill);
    this.camera = new THREE.PerspectiveCamera(26, 1, 1, 5000);
    this.camera.up.set(0, 0, 1);

    // pivot rotates everything about the stock centre when the part is flipped for a bottom setup.
    this.pivot = new THREE.Group();
    this.root = new THREE.Group();
    this.pivot.add(this.root);
    this.scene.add(this.pivot);
    this.layer = {};
    for (const name of ['part', 'highlight', 'stock', 'fixtures', 'paths', 'roughing', 'sim', 'tool', 'pins']) {
      this.layer[name] = new THREE.Group();
      this.root.add(this.layer[name]);
    }
    this.layer.sim.visible = false;
    this.layer.tool.visible = false;

    this.goal = { az: VIEWS.iso[0] * DEG, el: VIEWS.iso[1] * DEG, dist: 400, target: new THREE.Vector3(), flip: 0 };
    this.now = { az: this.goal.az, el: this.goal.el, dist: 400, target: new THREE.Vector3(), flip: 0 };
    this.radius = 100;
    this.theme = {};
    this.hooks = new Set();
    this.dirty = true;
    this.pathObjects = [];
    this.#pointer();
    new ResizeObserver(() => { this.dirty = true; }).observe(host);
    let last = performance.now();
    const loop = (time) => {
      const dt = Math.min(0.1, (time - last) / 1000);
      last = time;
      for (const hook of this.hooks) hook(dt);
      this.#frame(dt);
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }

  invalidate() { this.dirty = true; }

  setTheme(theme) {
    this.theme = theme;
    this.partMaterial?.color.set(theme.part);
    this.edgeMaterial?.color.set(theme.edge);
    this.stockLine?.color.set(theme.stockLine);
    if (this.previewCut && !this.previewCut.material.vertexColors) this.previewCut.material.color.set(theme.accent);
    this.previewPeak?.material.color.set(theme.warn);
    this.restyle();
    this.dirty = true;
  }

  #pointer() {
    const canvas = this.canvas;
    let drag = null;
    canvas.addEventListener('contextmenu', (event) => event.preventDefault());
    canvas.addEventListener('pointerdown', (event) => {
      drag = { x: event.clientX, y: event.clientY, pan: event.button !== 0 || event.shiftKey, moved: 0 };
      canvas.setPointerCapture(event.pointerId);
    });
    canvas.addEventListener('pointermove', (event) => {
      if (!drag) return;
      const dx = event.clientX - drag.x;
      const dy = event.clientY - drag.y;
      drag.x = event.clientX; drag.y = event.clientY;
      drag.moved += Math.abs(dx) + Math.abs(dy);
      if (drag.pan) {
        const scale = 2 * this.now.dist * Math.tan(this.camera.fov * DEG / 2) / this.host.clientHeight;
        const right = new THREE.Vector3().setFromMatrixColumn(this.camera.matrixWorld, 0);
        const up = new THREE.Vector3().setFromMatrixColumn(this.camera.matrixWorld, 1);
        this.goal.target.addScaledVector(right, -dx * scale).addScaledVector(up, dy * scale);
      } else {
        this.goal.az -= dx * 0.008;
        this.goal.el = Math.min(89.5 * DEG, Math.max(-89.5 * DEG, this.goal.el + dy * 0.008));
      }
    });
    const end = (event) => {
      if (drag && drag.moved < 4 && this.onClick) this.onClick(event);
      drag = null;
    };
    canvas.addEventListener('pointerup', end);
    canvas.addEventListener('pointercancel', () => { drag = null; });
    canvas.addEventListener('wheel', (event) => {
      event.preventDefault();
      this.goal.dist = Math.min(this.radius * 30, Math.max(this.radius * 0.3, this.goal.dist * Math.exp(event.deltaY * 0.0012)));
    }, { passive: false });
  }

  #frame(dt) {
    const k = 1 - Math.exp(-dt * 12);
    const g = this.goal;
    const n = this.now;
    const gap = Math.abs(g.az - n.az) + Math.abs(g.el - n.el) + Math.abs(g.dist - n.dist) / n.dist
      + n.target.distanceTo(g.target) / this.radius + Math.abs(g.flip - n.flip);
    if (gap > 1e-4) {
      n.az += (g.az - n.az) * k;
      n.el += (g.el - n.el) * k;
      n.dist += (g.dist - n.dist) * k;
      n.target.lerp(g.target, k);
      n.flip += (g.flip - n.flip) * (1 - Math.exp(-dt * 7));
      this.dirty = true;
    }
    if (!this.dirty) return;
    this.dirty = false;
    const width = this.host.clientWidth;
    const height = this.host.clientHeight;
    if (!width || !height) return;
    if (this.canvas.width !== Math.round(width * this.renderer.getPixelRatio()) || this.canvas.height !== Math.round(height * this.renderer.getPixelRatio())) {
      this.renderer.setSize(width, height, false);
    }
    this.pivot.rotation.x = n.flip;
    const cos = Math.cos(n.el);
    this.camera.position.set(
      n.target.x + n.dist * cos * Math.cos(n.az),
      n.target.y + n.dist * cos * Math.sin(n.az),
      n.target.z + n.dist * Math.sin(n.el),
    );
    this.camera.aspect = width / height;
    this.camera.zoom = this.previewCut ? Math.min(1, this.camera.aspect) : 1;
    this.camera.near = Math.max(1, n.dist - this.radius * 4);
    this.camera.far = n.dist + this.radius * 6;
    this.camera.lookAt(n.target);
    this.camera.updateProjectionMatrix();
    this.key.position.copy(this.camera.position).add(new THREE.Vector3(-this.radius, this.radius * 0.5, this.radius * 2.5));
    this.fill.position.set(n.target.x - this.radius * 2, n.target.y - this.radius * 3, n.target.z + this.radius);
    this.renderer.render(this.scene, this.camera);
  }

  /** Frames the model. pad leaves room for floating panels: [left, top, right, bottom] in pixels. */
  fit() {
    const fov = this.camera.fov * DEG;
    this.goal.dist = this.radius / Math.sin(fov / 2) * 1.12;
    this.goal.target.copy(this.center);
  }

  view(name) {
    const [az, el] = VIEWS[name];
    // Take the short way round.
    const turns = Math.round((this.now.az - az * DEG) / (2 * Math.PI));
    this.goal.az = az * DEG + turns * 2 * Math.PI;
    this.goal.el = el * DEG;
    this.fit();
  }

  setFlip(flipped) { this.goal.flip = flipped ? Math.PI : 0; }

  async loadGlb(bytes) { return (await new GLTFLoader().parseAsync(bytes, '')).scene; }

  setStockBox(box) {
    this.box = box.clone();
    this.center = box.getCenter(new THREE.Vector3());
    this.radius = box.getSize(new THREE.Vector3()).length() / 2;
    this.pivot.position.copy(this.center);
    this.root.position.copy(this.center).negate();
    dispose(this.layer.stock);
    const size = box.getSize(new THREE.Vector3());
    const edges = new THREE.EdgesGeometry(new THREE.BoxGeometry(size.x, size.y, size.z));
    this.stockLine = new THREE.LineBasicMaterial({ color: this.theme.stockLine, transparent: true, opacity: 0.55 });
    const outline = new THREE.LineSegments(edges, this.stockLine);
    outline.position.copy(this.center);
    this.layer.stock.add(outline);
    this.fit();
    this.now.dist = this.goal.dist * 1.15;
    this.now.target.copy(this.goal.target);
    this.dirty = true;
  }

  setPart(scene) {
    dispose(this.layer.part);
    dispose(this.layer.highlight);
    this.partMaterial = new THREE.MeshStandardMaterial({ color: this.theme.part, metalness: 0.2, roughness: 0.55, polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1 });
    this.edgeMaterial = new THREE.LineBasicMaterial({ color: this.theme.edge, transparent: true, opacity: 0.7 });
    this.faces = null;
    scene.traverse((node) => {
      if (node.isMesh) {
        node.material = this.partMaterial;
        if (node.geometry.userData?.faceIds || node.userData?.faceIds) this.faces = node;
      } else if (node.isLine) node.material = this.edgeMaterial;
    });
    this.layer.part.add(scene);
    this.dirty = true;
  }

  setFixtures(scene) {
    dispose(this.layer.fixtures);
    scene.traverse((node) => {
      if (node.isMesh) node.material = new THREE.MeshStandardMaterial({ color: 0x7a7f88, transparent: true, opacity: 0.45, depthWrite: false });
    });
    this.layer.fixtures.add(scene);
    this.dirty = true;
  }

  /** Tints the faces an operation machines. */
  highlight(faceIds) {
    dispose(this.layer.highlight);
    this.dirty = true;
    const mesh = this.faces;
    if (!mesh || !faceIds?.size) return;
    const ids = mesh.geometry.userData?.faceIds || mesh.userData.faceIds;
    const position = mesh.geometry.attributes.position;
    const index = mesh.geometry.index;
    const out = [];
    for (let tri = 0; tri < ids.length; tri++) {
      if (!faceIds.has(ids[tri])) continue;
      for (let corner = 0; corner < 3; corner++) {
        const v = index ? index.getX(tri * 3 + corner) : tri * 3 + corner;
        out.push(position.getX(v), position.getY(v), position.getZ(v));
      }
    }
    if (!out.length) return;
    const geometry = new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(out, 3));
    geometry.applyMatrix4(mesh.matrixWorld.clone().premultiply(this.root.matrixWorld.clone().invert()));
    this.layer.highlight.add(new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({
      color: this.theme.accent, transparent: true, opacity: 0.28, depthWrite: false, side: THREE.DoubleSide,
    })));
  }

  /** One pair of line objects per operation: cutting moves in program order, and rapids. */
  setPaths(timeline) {
    this.setRoughingPreview(null);
    dispose(this.layer.paths);
    this.timeline = timeline;
    this.pathObjects = timeline.ops.map((op) => {
      const cut = [];
      const rapid = [];
      for (let i = op.start; i < op.end; i++) {
        const target = timeline.kind[i] === KIND.rapid ? rapid : cut;
        for (let c = 0; c < 6; c++) target.push(timeline.seg[i * 6 + c]);
      }
      const line = (points, material) => {
        const object = new THREE.LineSegments(
          new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(points, 3)), material);
        object.frustumCulled = false;
        this.layer.paths.add(object);
        return object;
      };
      const cuts = line(cut, new THREE.LineBasicMaterial({ transparent: true, depthWrite: false }));
      const rapids = line(rapid, new THREE.LineDashedMaterial({ transparent: true, opacity: 0.35, dashSize: 1.6, gapSize: 1.6, depthWrite: false }));
      rapids.computeLineDistances();
      return { id: op.id, cuts, rapids, cutCount: cut.length / 6 };
    });
    this.restyle();
  }

  /** Show a candidate in the same work frame as the installed paths. */
  setRoughingPreview(preview, peakPoint) {
    if (this.preview === preview && this.previewPoint === peakPoint) return;
    this.preview = preview;
    this.previewPoint = peakPoint;
    this.previewCut = this.previewPeak = null;
    const layer = this.layer.roughing;
    dispose(layer);
    if (preview?.segments?.length) {
      const geometry = new THREE.BufferGeometry().setAttribute('position',
        new THREE.Float32BufferAttribute(preview.segments.flat(), 3));
      const feeds = preview.feedMmMin;
      const heat = feeds?.length === preview.segments.length && feeds.every(f => Number.isFinite(f) && f > 0);
      if (heat) {
        const min = Math.min(...feeds), max = Math.max(...feeds);
        const slow = new THREE.Color('#d28217'), fast = new THREE.Color('#235fd8'), c = new THREE.Color();
        const colors = new Float32Array(feeds.length * 6);
        feeds.forEach((f, i) => {
          c.lerpColors(slow, fast, max > min ? (f - min) / (max - min) : 1);
          c.toArray(colors, i * 6);
          c.toArray(colors, i * 6 + 3);
        });
        geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
      }
      this.previewCut = new THREE.LineSegments(geometry, new THREE.LineBasicMaterial({
        color: heat ? 0xffffff : this.theme.accent, vertexColors: heat, transparent: true, opacity: heat ? 0.92 : 0.76, depthTest: false, depthWrite: false,
      }));
      this.previewCut.renderOrder = 3;
      layer.add(this.previewCut);
      if (peakPoint?.length === 3 && peakPoint.every(Number.isFinite)) {
        this.previewPeak = new THREE.Mesh(new THREE.SphereGeometry(this.radius * 0.014, 18, 12),
          new THREE.MeshBasicMaterial({ color: this.theme.warn, depthTest: false }));
        this.previewPeak.position.set(...peakPoint);
        this.previewPeak.renderOrder = 6;
        layer.add(this.previewPeak);
      }
    }
    this.restyle();
    this.dirty = true;
  }

  /** Move the force witness without rebuilding geometry while scrubbing a trace. */
  setRoughingWitness(point = this.previewPoint) {
    if (!this.previewPeak) return;
    this.previewPeak.visible = point?.length === 3 && point.every(Number.isFinite);
    if (this.previewPeak.visible) this.previewPeak.position.set(...point);
    this.dirty = true;
  }

  /** mode 'plan': every path faint, the selected one in accent. mode 'sim': only the trail of the running op. */
  restyle(state = this.pathState) {
    this.pathState = state;
    if (!state) return;
    const { mode, selected } = state;
    const previewing = mode === 'plan' && Boolean(this.previewCut);
    this.layer.roughing.visible = previewing;
    this.layer.paths.visible = !previewing;
    for (const item of this.pathObjects) {
      const active = item.id === selected;
      item.cuts.material.color.set(active || mode === 'sim' ? this.theme.accent : this.theme.path);
      item.rapids.material.color.set(this.theme.rapid);
      if (mode === 'sim') {
        item.cuts.visible = false;
        item.rapids.visible = false;
        item.cuts.material.opacity = 0.9;
      } else {
        item.cuts.geometry.setDrawRange(0, Infinity);
        item.cuts.visible = active || state.all;
        item.cuts.material.opacity = active ? 0.95 : 0.22;
        item.rapids.visible = active;
      }
    }
    this.layer.part.visible = mode !== 'sim' || state.compare;
    this.layer.highlight.visible = mode !== 'sim';
    this.layer.sim.visible = mode === 'sim' && !state.compare;
    this.layer.tool.visible = mode === 'sim' && !state.compare;
    this.layer.stock.visible = mode !== 'sim';
    this.dirty = true;
  }

  /** Shows the running operation's cutting path up to the current move. */
  trail(opIndex, moveIndex) {
    const tl = this.timeline;
    if (!tl) return;
    this.pathObjects.forEach((item, index) => {
      const visible = index === opIndex && this.pathState?.trail !== false && !this.pathState?.compare;
      item.cuts.visible = visible;
      if (!visible) return;
      const done = tl.cutsBefore[moveIndex] - tl.cutsBefore[tl.ops[index].start];
      const from = Math.max(0, done - 240);
      item.cuts.geometry.setDrawRange(from * 2, (done - from) * 2);
    });
  }

  setSim(group) {
    this.layer.sim.clear();
    if (group) this.layer.sim.add(group);
  }

  setCompare(scene) {
    if (this.compare) { this.root.remove(this.compare); dispose(this.compare); }
    this.compare = scene || null;
    if (scene) { scene.visible = false; this.root.add(scene); }
  }
  showCompare(on) { if (this.compare) this.compare.visible = on; this.dirty = true; }

  /** Builds a lathe-turned cutter and holder for the given tool record. */
  setTool(tool, stickout) {
    if (this.toolKey === tool.id + stickout) return;
    this.toolKey = tool.id + stickout;
    dispose(this.layer.tool);
    const r = (tool.diameter || 6) / 2;
    const flute = Math.min(tool.fluteLength || r * 6, stickout || 1e9);
    const out = Math.max(stickout || tool.stickout || flute * 1.5, flute + 1);
    const shank = Math.min((tool.shank_diameter || tool.diameter || 6) / 2, 12);
    const holder = (tool.holder_diameter || 30) / 2;
    const kind = `${tool.kind || ''} ${tool.type || ''}`.toLowerCase();
    const tip = [];
    if (kind.includes('ball')) for (let a = 0; a <= 8; a++) tip.push([r * Math.sin(a / 8 * Math.PI / 2), r - r * Math.cos(a / 8 * Math.PI / 2)]);
    else if (kind.includes('drill') || kind.includes('spot') || kind.includes('chamfer')) {
      const half = (tool.pointAngle || (kind.includes('drill') && !kind.includes('spot') ? 118 : 90)) / 2 * DEG;
      tip.push([0, 0], [r, r / Math.tan(half)]);
    } else tip.push([0, 0], [r, 0]);
    const turn = (profile, color, metalness) => {
      const geometry = new THREE.LatheGeometry(profile.map(([x, y]) => new THREE.Vector2(x, y)), 40);
      geometry.rotateX(Math.PI / 2);
      return new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({ color, metalness, roughness: 0.4, side: THREE.DoubleSide }));
    };
    const body = new THREE.Group();
    body.add(
      turn([...tip, [r, Math.max(flute, tip.at(-1)[1])]], this.theme.cutter, 0.3),
      turn([[r, flute], [shank, flute], [shank, out], [0, out]], this.theme.shank, 0.3),
      turn([[shank + 1, out], [holder * 0.62, out], [holder, out + 6], [holder, out + 34], [0, out + 34]], this.theme.holder, 0.2),
    );
    this.toolBody = body;
    this.layer.tool.add(body);
  }

  poseTool(x, y, z, dir) {
    if (!this.toolBody) return;
    this.toolBody.position.set(x, y, z);
    this.toolBody.rotation.x = dir > 0 ? 0 : Math.PI;
    this.dirty = true;
  }

  setPins(pins) {
    dispose(this.layer.pins);
    for (const pin of pins) {
      const dot = new THREE.Mesh(new THREE.SphereGeometry(this.radius * 0.012, 16, 12),
        new THREE.MeshBasicMaterial({ color: pin.bad ? this.theme.bad : this.theme.warn, depthTest: false, transparent: true }));
      dot.renderOrder = 5;
      dot.position.set(...pin.xyz);
      this.layer.pins.add(dot);
    }
    this.dirty = true;
  }

  lookAt(xyz) {
    const world = new THREE.Vector3(...xyz);
    this.root.localToWorld(world);
    this.goal.target.copy(world);
    this.goal.dist = Math.min(this.goal.dist, this.radius * 2.4);
  }
}
