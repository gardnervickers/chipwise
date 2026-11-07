// The STEP to CAM page. worker.js recognises features (specify-core), plans them (step2cam) and
// makes and posts the toolpaths (camlib); this file draws the result as one workspace:
//
//   top bar      file, the five stages (Part, Setups, Operations, Simulate, Post), Save
//   job tree     left: what the stage is about (features, setups, operations, checks)
//   viewport     one three.js view: part, stock, toolpaths, setup axes, the stock simulation
//   inspector    right: whatever is selected, or a summary of the stage
//   timeline     bottom: playback across the operations, with the G-code drawer beside it
//
// Features, operations, setups, toolpath segments and G-code lines are all linked: hovering one
// lights the others, clicking one selects it everywhere. An operation's tool, toolpath settings
// and cutting data can be changed in the inspector: the changes ride to step2cam as overrides by
// operation id, are kept per STEP file, and can be undone, reset, saved and loaded as a job.

import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { LineMaterial } from "three/addons/lines/LineMaterial.js";
import { LineSegments2 } from "three/addons/lines/LineSegments2.js";
import { LineSegmentsGeometry } from "three/addons/lines/LineSegmentsGeometry.js";
import { StockSim, ON_SIZE_MM, GOUGE_MM } from "./sim.js";

const $ = (id) => document.getElementById(id);
const FACING = "#a6b0be", ROUGHING = "#e7ebf0", RAPID = "#59626f", BODY = "#8d97a6", UNPLANNED = "#6b7482";
const COVERED = "#b9c2cf", SKIPPED = "#ffb020";
const PALETTE = ["#2dd4bf", "#5aa9ff", "#ffb020", "#f472b6", "#a78bfa", "#a3e635", "#fb7185", "#38bdf8"];
const PLAYBACK_SECONDS = 45;
const ROW_HEIGHT = 20;
const STAGES = ["part", "setups", "operations", "simulate", "post"];

// What each stage shows by default. The layer buttons change these for the current stage only.
const STAGE_LAYERS = {
  part: { part: true, stock: false, paths: false, rapids: false, axes: false, sim: false },
  setups: { part: true, stock: true, paths: false, rapids: false, axes: true, sim: false },
  operations: { part: true, stock: false, paths: true, rapids: true, axes: false, sim: false },
  simulate: { part: false, stock: false, paths: false, rapids: false, axes: false, sim: true },
  post: { part: true, stock: false, paths: true, rapids: true, axes: true, sim: false },
};
const LAYER_NAMES = { part: "Part", stock: "Stock", paths: "Toolpaths", rapids: "Rapids", axes: "Setup axes", sim: "Stock sim" };

let model = null;        // the current part, see buildModel
let stage = "operations";
let layers = structuredClone(STAGE_LAYERS);
let focusKey = null;     // what is hovered: a feature, operation or setup key
let pinKey = null;       // what is selected
let time = 0;            // playhead, in compressed machining seconds
let playing = false;
let simColor = "left";   // the simulated stock: "left" against the part, or "op" by operation
let codeOpen = { part: false, setups: false, operations: false, simulate: true, post: true };
// The job: what was changed on the page, by operation id. Everything else follows step2cam.
// `setup` holds the stock and setup choices that differ from the library's, and the material.
let job = { sha: null, changes: {}, setup: {}, undo: [], redo: [] };
let materials = [];  // chipwise's material names, from materials.json
const engineValues = new Map();  // operation id -> {setting: value} as step2cam chose them
let regenerating = false;

// ------------------------------------------------------------------------------------------
// The data: operations, features and the parsed G-code
// ------------------------------------------------------------------------------------------

const setupKey = (id) => `setup:${id}`;
const sentence = (s) => s.charAt(0).toUpperCase() + s.slice(1);

function buildModel(data) {
  const operations = new Map(), features = new Map(), setups = new Map();
  for (const f of data.analysis.features) {
    if (f.family !== "hole_patterns") features.set(f.id, { ...f, operations: [], color: UNPLANNED });
  }
  let next = 0;
  for (const setup of data.plan.setups) {
    setups.set(setupKey(setup.id), { ...setup, key: setupKey(setup.id), operations: [], time: 0 });
    setup.operations.forEach((op, n) => {
      const id = `${setup.id}-${n + 1}-${op.kind}`;
      const color = op.kind === "facing" ? FACING : op.kind === "roughing" ? ROUGHING : PALETTE[next++ % PALETTE.length];
      operations.set(id, { ...op, id, setup, color, name: operationName(op, setup, data.plan), time: 0, notes: [], feeds: new Map(), rpm: null, tool: null });
      setups.get(setupKey(setup.id)).operations.push(id);
      for (const fid of op.features || []) {
        const feature = features.get(fid);
        if (!feature) continue;
        if (!feature.operations.length) feature.color = color;
        feature.operations.push(id);
      }
    });
  }
  const skipped = new Map(data.plan.skipped.map((s) => [s.feature, s.reason]));
  const covered = new Set(data.plan.covered_by_roughing);
  for (const f of features.values()) {
    f.skipped = skipped.get(f.id);
    f.covered = covered.has(f.id);
    f.status = f.operations.length ? "cut" : f.covered ? "covered" : "not-cut";
  }
  // step2cam's notes name the operation they are about.
  const general = [];
  for (const line of data.log) {
    const m = line.match(/^note: ([\w-]+): (.*)$/);
    if (m && operations.has(m[1])) operations.get(m[1]).notes.push(sentence(m[2]));
    else if (line.startsWith("note: ")) general.push(sentence(line.slice(6)));
  }

  for (const program of data.programs) {
    for (const s of program.settings || []) if (operations.has(s.id)) operations.get(s.id).settings = s;
  }
  const path = parseProgram(data, operations);
  const m = { data, operations, features, setups, general, ...path };
  for (const line of m.lines) {
    if (line.op && line.seconds) operations.get(line.op).time += line.seconds;
  }
  for (const op of operations.values()) setups.get(setupKey(op.setup.id)).time += op.time;
  compressTimeline(m);
  m.bounds = boundsOf(m);
  return m;
}

// Roughing can be 90% of the machining time, which would make the holes flash past. On the
// timeline and in playback an operation takes the square root of its time; the status line
// still gives the estimate at the real feed rates.
function compressTimeline(m) {
  for (const op of m.operations.values()) op.span = Math.sqrt(op.time);
  let end = 0;
  for (const s of m.segments) {
    const op = m.operations.get(s.op);
    end += s.seconds * (op && op.time ? op.span / op.time : 0);
    s.end = end;
  }
  m.total = end;
}

function operationName(op, setup, plan) {
  const where = plan.setups.length > 1 ? ` (${setup.id})` : "";
  if (op.kind === "facing") return "Facing" + where;
  if (op.kind === "roughing") return "Roughing" + where;
  if (op.kind === "counterbore") return `⌀${op.diameter} counterbore` + where;
  if (op.kind === "thread") return `${op.spec} thread` + where;
  if (op.kind === "slot") return `${op.width} × ${op.length} slot` + where;
  if (op.kind === "wall_finish") return "Finish outside wall" + where;
  if (op.kind === "edge_chamfer") return `${op.width} chamfer on r${op.radius} edges` + where;
  return `⌀${op.diameter} ${op.bottom === "through" ? "through" : op.bottom === "drill_point" ? "drill point" : op.bottom}` + where;
}

// Setup coordinates -> model coordinates: the rotation's inverse is its transpose.
function toModel(setup, p) {
  const r = setup.rotation, o = setup.origin_model;
  return [
    o[0] + r[0][0] * p[0] + r[1][0] * p[1] + r[2][0] * p[2],
    o[1] + r[0][1] * p[0] + r[1][1] * p[1] + r[2][1] * p[2],
    o[2] + r[0][2] * p[0] + r[1][2] * p[1] + r[2][2] * p[2],
  ];
}

const PLANES = { 17: [0, 1, 2], 18: [2, 0, 1], 19: [1, 2, 0] };

// G0 G1 G2 G3 in absolute coordinates with incremental arc centres, which is what step2cam's
// post writes (G90, G91.1). Each G-code line becomes one or more straight segments.
function parseProgram(data, operations) {
  const toolByNumber = new Map(data.tools.map((t) => [t.number, t]));
  const rapidRate = data.machine?.rapid_mm_min || 5000;
  const lines = [], segments = [], positions = [];
  let machining = 0;

  for (const program of data.programs) {
    const setup = data.plan.setups.find((s) => s.id === program.setup);
    let motion = 0, plane = PLANES[17], mode = null, feed = 0, pos = null, tool = null, pending = null, rpm = null;
    const ranges = program.operations;
    for (const text of program.nc.split("\n")) {
      if (!text.trim()) continue;
      const words = {};
      const codes = [];
      for (const [, letter, value] of text.matchAll(/([A-Z])(-?[\d.]+)/g)) {
        if (letter === "G" || letter === "M") codes.push(letter + value);
        else words[letter] = Number(value);
      }
      const line = { text, program: program.setup, n: lines.length, first: segments.length, last: segments.length - 1 };
      lines.push(line);
      for (const code of codes) {
        if (["G0", "G1", "G2", "G3"].includes(code)) mode = Number(code.slice(1));
        if (code === "G17" || code === "G18" || code === "G19") plane = PLANES[code.slice(1)];
        if (code === "M6" && pending != null) tool = toolByNumber.get(pending) || null;
      }
      if (words.T != null) pending = words.T;
      if (words.F != null) feed = words.F;
      if (words.S != null) rpm = words.S;
      const isMotion = codes.some((c) => ["G0", "G1", "G2", "G3"].includes(c));
      const range = ranges.find((r) => motion < r.end && motion >= r.start);
      line.op = range ? range.id : null;
      if (!isMotion) continue;
      motion += 1;
      const op = range && operations.get(range.id);
      if (op) { op.tool ??= tool; op.rpm ??= rpm; }

      const target = [words.X ?? pos?.[0] ?? 0, words.Y ?? pos?.[1] ?? 0, words.Z ?? pos?.[2] ?? 0];
      line.feature = range ? nearestFeature(op, target) : null;
      line.rapid = mode === 0;
      if (pos) {
        const pts = mode === 2 || mode === 3 ? arcPoints(pos, target, words, plane, mode) : [target];
        let from = pos, length = 0;
        const rate = mode === 0 ? rapidRate : feed || rapidRate;
        for (const to of pts) {
          const d = Math.hypot(to[0] - from[0], to[1] - from[1], to[2] - from[2]);
          length += d;
          const seconds = d / rate * 60;
          machining += seconds;
          segments.push({ line: line.n, op: line.op, feature: line.feature, rapid: line.rapid, tool, setup, seconds, machining });
          positions.push(...toModel(setup, from), ...toModel(setup, to));
          from = to;
        }
        line.seconds = length / rate * 60;
        line.last = segments.length - 1;
        if (op && !line.rapid && feed) op.feeds.set(feed, (op.feeds.get(feed) || 0) + length);
      }
      pos = target;
    }
  }
  return { lines, segments, positions: new Float32Array(positions), machining };
}

function nearestFeature(op, point) {
  if (op?.kind === "slot") return op.features[0];
  if (op?.kind === "edge_chamfer") return null;
  if (!op?.centers) return null;
  let best = null, bestD = Infinity;
  op.centers.forEach((c, i) => {
    const d = Math.hypot(point[0] - c[0], point[1] - c[1]);
    if (d < bestD) { bestD = d; best = op.features[i]; }
  });
  return bestD <= (op.diameter ?? op.start_diameter) ? best : null;
}

function arcPoints(from, to, words, plane, mode) {
  const [a, b, c] = plane;
  const offsets = [words.I ?? 0, words.J ?? 0, words.K ?? 0];
  const ca = from[a] + offsets[a], cb = from[b] + offsets[b];
  const start = Math.atan2(from[b] - cb, from[a] - ca), end = Math.atan2(to[b] - cb, to[a] - ca);
  const radius = Math.hypot(from[a] - ca, from[b] - cb);
  let sweep = end - start;
  if (mode === 2) { if (sweep >= -1e-9) sweep -= 2 * Math.PI; } else if (sweep <= 1e-9) sweep += 2 * Math.PI;
  const steps = Math.max(4, Math.ceil(Math.abs(sweep) / (Math.PI / 18)));
  const pts = [];
  for (let i = 1; i <= steps; i++) {
    const f = i / steps, angle = start + sweep * f, p = [0, 0, 0];
    p[a] = ca + radius * Math.cos(angle);
    p[b] = cb + radius * Math.sin(angle);
    p[c] = from[c] + (to[c] - from[c]) * f;
    pts.push(p);
  }
  pts[pts.length - 1] = to;
  return pts;
}

// The stock in model coordinates: the box through the corners of the first setup's stock.
function stockBox(m) {
  const setup = m.data.plan.setups.find((s) => s.zero === "stock") || m.data.plan.setups[0];
  if (!setup?.stock) return null;
  const box = new THREE.Box3();
  const { min, max } = setup.stock;
  for (const x of [min[0], max[0]]) for (const y of [min[1], max[1]]) for (const z of [min[2], max[2]]) {
    box.expandByPoint(new THREE.Vector3(...toModel(setup, [x, y, z])));
  }
  return box;
}

function boundsOf(m) {
  const [lo, hi] = m.data.mesh.bbox;
  const part = new THREE.Box3(new THREE.Vector3(...lo), new THREE.Vector3(...hi));
  const all = part.clone();
  const stock = stockBox(m);
  if (stock) all.union(stock);
  const p = m.positions;
  for (let i = 0; i < p.length; i += 3) all.expandByPoint(new THREE.Vector3(p[i], p[i + 1], p[i + 2]));
  return { part, stock, all };
}

// ------------------------------------------------------------------------------------------
// Names and numbers
// ------------------------------------------------------------------------------------------

const describeTime = (s) => `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, "0")}`;
const escapeHtml = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const num = (v, digits = 2) => (v == null || Number.isNaN(v) ? "–" : String(Math.round(v * 10 ** digits) / 10 ** digits));
const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

function featureLabel(f) {
  const r = f.record || {};
  const kind = f.family === "holes" ? "Hole" : f.family.replace(/_/g, " ").replace(/s$/, "");
  const size = r.diameter ? ` ⌀${num(r.diameter)}` : r.width ? ` ${num(r.width)} wide` : "";
  const depth = r.bottom === "through" ? " through" : r.depth ? ` × ${num(r.depth)}` : "";
  return `${kind[0].toUpperCase()}${kind.slice(1)}${size}${depth}`;
}
const featureShortId = (f) => f.id.split(":").pop();

function nameOf(key) {
  if (!model || !key) return "";
  if (model.features.has(key)) { const f = model.features.get(key); return `${featureLabel(f)} (#${featureShortId(f)})`; }
  if (model.operations.has(key)) return model.operations.get(key).name;
  if (model.setups.has(key)) return `Setup ${model.setups.get(key).id}`;
  return key;
}

function toolLabel(tool) {
  if (!tool) return "–";
  return `T${tool.number} ${tool.id} · ${toolType(tool)} ⌀${num(tool.diameter)}`;
}
const toolType = (tool) => (tool.type || "tool").replace(/_/g, " ");

// The feed used over most of an operation's length, and the slowest (usually the plunge).
function feedsOf(op) {
  let main = null, most = -1, low = Infinity;
  for (const [f, length] of op.feeds) {
    if (length > most) { most = length; main = f; }
    low = Math.min(low, f);
  }
  return { feed: main, plunge: Number.isFinite(low) && low !== main ? low : null };
}

function setupSide(setup) {
  const up = setup.rotation[2];
  const names = [[[0, 0, 1], "top"], [[0, 0, -1], "bottom"], [[0, -1, 0], "front"], [[0, 1, 0], "back"], [[1, 0, 0], "right"], [[-1, 0, 0], "left"]];
  const hit = names.find(([v]) => v.every((x, i) => Math.abs(x - up[i]) < 1e-6));
  return hit ? hit[1] : `along (${up.map((v) => num(v)).join(", ")})`;
}

// ------------------------------------------------------------------------------------------
// The viewport: one three.js scene
// ------------------------------------------------------------------------------------------

const view = {
  scene: null, renderer: null, camera: null, controls: null,
  part: null, partColors: null, triFace: null, edges: null, stock: null, axes: null,
  future: null, done: null, focus: null, tool: null, sim: null, simDirty: false,
};

function initView() {
  const host = $("view");
  view.renderer = new THREE.WebGLRenderer({ antialias: true });
  view.renderer.setPixelRatio(devicePixelRatio);
  view.renderer.setClearColor(0x12161c);
  host.append(view.renderer.domElement);
  view.scene = new THREE.Scene();
  view.scene.add(new THREE.AmbientLight(0xffffff, 1.3));
  const sun = new THREE.DirectionalLight(0xffffff, 1.6);
  sun.position.set(1, -1.5, 2.5);
  view.scene.add(sun);
  const fill = new THREE.DirectionalLight(0xffffff, 0.5);
  fill.position.set(-1, 1, -1);
  view.scene.add(fill);
  view.camera = new THREE.OrthographicCamera(-1, 1, 1, -1, -100000, 100000);
  view.camera.up.set(0, 0, 1);
  view.controls = new OrbitControls(view.camera, view.renderer.domElement);
  view.controls.enableDamping = false;
  view.controls.zoomToCursor = true;
  view.controls.addEventListener("change", draw);

  const pointer = new THREE.Vector2(), ray = new THREE.Raycaster();
  let queued = false, downAt = null;
  // Hover finds features: facing and roughing lines cover the whole view and would light
  // everywhere the pointer went. A click can also pick those operations from their toolpath.
  const pick = (event, featuresOnly) => {
    if (!model) return null;
    const rect = view.renderer.domElement.getBoundingClientRect();
    pointer.set((event.clientX - rect.left) / rect.width * 2 - 1, -(event.clientY - rect.top) / rect.height * 2 + 1);
    ray.setFromCamera(pointer, view.camera);
    const pixels = event.pointerType === "touch" ? 12 : 4;
    ray.params.Line.threshold = pixels * (view.camera.top - view.camera.bottom) / view.camera.zoom / rect.height;
    if (view.part.visible) {
      const hit = ray.intersectObject(view.part)[0];
      const feature = hit && featureOfFace(view.triFace[hit.faceIndex]);
      if (feature) return feature;
      if (hit && featuresOnly) return null;
    }
    if (view.future.visible) {
      const hits = ray.intersectObject(view.future)
        .map((hit) => model.segments[Math.floor(hit.index / 2)])
        .filter((segment) => segment && !segment.rapid);
      const feature = hits.find((segment) => segment.feature);
      if (feature) return feature.feature;
      if (!featuresOnly && hits.length) return hits[0].op;
    }
    return null;
  };
  host.addEventListener("pointermove", (event) => {
    if (event.buttons || queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      const key = pick(event, true);
      setFocus(key);
      const hover = $("hover");
      hover.hidden = !key;
      if (key) hover.textContent = nameOf(key);
    });
  });
  host.addEventListener("pointerleave", () => { setFocus(null); $("hover").hidden = true; });
  host.addEventListener("pointerdown", (event) => { downAt = [event.clientX, event.clientY]; });
  host.addEventListener("pointerup", (event) => {
    if (downAt && Math.hypot(event.clientX - downAt[0], event.clientY - downAt[1]) < 4) select(pick(event, false));
  });
  new ResizeObserver(resizeView).observe(host);
  new ResizeObserver(() => drawMarkers()).observe($("segments"));
}

function featureOfFace(face) {
  return model.faceFeature.get(face) ?? null;
}

function draw() {
  if (!view.renderer || !view.focus) return;
  if (view.sim && view.simDirty) { view.sim.update(); view.simDirty = false; }
  view.focus.material.resolution.set(view.renderer.domElement.width / devicePixelRatio, view.renderer.domElement.height / devicePixelRatio);
  view.renderer.render(view.scene, view.camera);
}

function resizeView() {
  const box = $("view").getBoundingClientRect();
  if (!box.width || !box.height) return;
  view.renderer.setSize(box.width, box.height);
  frameCamera();
  draw();
}

// Keep the frustum's height and fit its width to the canvas.
function frameCamera() {
  const c = view.camera, box = $("view").getBoundingClientRect();
  const half = (c.top - c.bottom) / 2 || 1, aspect = box.width / box.height || 1;
  c.left = -half * aspect; c.right = half * aspect;
  c.updateProjectionMatrix();
}

const VIEWS = { iso: [1, -1, 0.9], top: [0, -0.0001, 1], front: [0, -1, 0], right: [1, 0, 0] };

function presetCamera(name) {
  if (!model) return;
  const box = layers[stage].paths ? model.bounds.all : (model.bounds.stock?.clone().union(model.bounds.part) ?? model.bounds.part);
  const centre = box.getCenter(new THREE.Vector3()), radius = box.getSize(new THREE.Vector3()).length() / 2 || 1;
  const dir = new THREE.Vector3(...VIEWS[name]).normalize();
  const c = view.camera;
  c.position.copy(centre).addScaledVector(dir, radius * 4);
  c.up.set(0, 0, 1);
  if (name === "top") c.up.set(0, 1, 0);
  c.top = radius * 1.08; c.bottom = -radius * 1.08; c.zoom = 1;
  frameCamera();
  view.controls.target.copy(centre);
  c.lookAt(centre);
  view.controls.update();
  draw();
}

// The part as one mesh, one colour per face, so features can be lit by recolouring.
function buildPart(m) {
  const mesh = m.data.mesh;
  const pos = [], nor = [], triFace = [];
  mesh.faces.forEach(([start, count], face) => {
    const sums = new Map();
    const tris = [];
    for (let t = start; t < start + count; t++) {
      const ids = [mesh.indices[3 * t], mesh.indices[3 * t + 1], mesh.indices[3 * t + 2]];
      const [p, q, r] = ids.map((i) => mesh.positions.slice(3 * i, 3 * i + 3));
      const u = [q[0] - p[0], q[1] - p[1], q[2] - p[2]], v = [r[0] - p[0], r[1] - p[1], r[2] - p[2]];
      const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
      for (const i of ids) {
        const s = sums.get(i) || [0, 0, 0];
        s[0] += n[0]; s[1] += n[1]; s[2] += n[2];
        sums.set(i, s);
      }
      tris.push(ids);
    }
    for (const ids of tris) {
      for (const i of ids) {
        pos.push(mesh.positions[3 * i], mesh.positions[3 * i + 1], mesh.positions[3 * i + 2]);
        const s = sums.get(i), len = Math.hypot(...s) || 1;
        nor.push(s[0] / len, s[1] / len, s[2] / len);
      }
      triFace.push(face);
    }
  });
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.BufferAttribute(new Float32Array(pos), 3));
  geometry.setAttribute("normal", new THREE.BufferAttribute(new Float32Array(nor), 3));
  view.partColors = new THREE.BufferAttribute(new Float32Array(pos.length / 3 * 4), 4);
  geometry.setAttribute("color", view.partColors);
  view.triFace = triFace;
  m.faceFeature = new Map();
  for (const f of m.features.values()) for (const face of f.faces || []) if (!m.faceFeature.has(face)) m.faceFeature.set(face, f.id);
  return new THREE.Mesh(geometry, new THREE.MeshLambertMaterial({
    vertexColors: true, transparent: true, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1,
  }));
}

function edgeSegments(mesh) {
  const out = [];
  for (const polyline of mesh.edges || []) {
    for (let i = 0; i + 5 < polyline.length; i += 3) out.push(...polyline.slice(i, i + 6));
  }
  return out;
}

// An arrow per setup axis at its zero, and the setup's name beside it.
function buildAxes(m) {
  const group = new THREE.Group();
  const size = m.bounds.part.getSize(new THREE.Vector3()).length() * 0.16;
  for (const setup of m.data.plan.setups) {
    const origin = new THREE.Vector3(...setup.origin_model);
    [0xff6b6b, 0x4ade80, 0x5aa9ff].forEach((color, i) => {
      const dir = new THREE.Vector3(...setup.rotation[i]);
      const arrow = new THREE.ArrowHelper(dir, origin, size, color, size * 0.18, size * 0.1);
      arrow.line.material.depthTest = false; arrow.cone.material.depthTest = false;
      arrow.renderOrder = 10;
      group.add(arrow);
    });
    const canvas = document.createElement("canvas");
    canvas.width = 256; canvas.height = 64;
    const g = canvas.getContext("2d");
    g.font = "500 34px 'IBM Plex Sans', sans-serif";
    g.fillStyle = "#e7ebf0";
    g.fillText(setup.id, 8, 44);
    const sprite = new THREE.Sprite(new THREE.SpriteMaterial({ map: new THREE.CanvasTexture(canvas), depthTest: false }));
    sprite.scale.set(size * 1.6, size * 0.4, 1);
    sprite.position.copy(origin).addScaledVector(new THREE.Vector3(...setup.rotation[2]), size * 1.25);
    sprite.renderOrder = 11;
    group.add(sprite);
  }
  return group;
}

function showModel(m) {
  for (const key of ["part", "edges", "stock", "axes", "future", "done", "focus", "tool"]) {
    if (view[key]) { view.scene.remove(view[key]); view[key] = null; }
  }
  if (view.sim) { view.scene.remove(view.sim.mesh); view.sim.dispose(); view.sim = null; }

  view.part = buildPart(m);
  view.scene.add(view.part);
  const edges = new THREE.BufferGeometry();
  edges.setAttribute("position", new THREE.BufferAttribute(new Float32Array(edgeSegments(m.data.mesh)), 3));
  view.edges = new THREE.LineSegments(edges, new THREE.LineBasicMaterial({ color: 0x20262e }));
  view.scene.add(view.edges);

  view.stock = new THREE.Group();
  if (m.bounds.stock) view.stock.add(new THREE.Box3Helper(m.bounds.stock, 0x7c8796));
  view.scene.add(view.stock);
  view.axes = buildAxes(m);
  view.scene.add(view.axes);

  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.BufferAttribute(m.positions, 3));
  // RGBA per vertex: what is still to come is faint, except the holes, which would otherwise
  // be lost among thousands of roughing lines.
  m.futureColors = new THREE.BufferAttribute(new Float32Array(m.positions.length / 3 * 4), 4);
  m.doneColors = new THREE.BufferAttribute(new Float32Array(m.positions.length / 3 * 4), 4);
  geometry.setAttribute("color", m.futureColors);
  view.future = new THREE.LineSegments(geometry, new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, depthWrite: false }));
  const done = new THREE.BufferGeometry();
  done.setAttribute("position", geometry.getAttribute("position"));
  done.setAttribute("color", m.doneColors);
  view.done = new THREE.LineSegments(done, new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, depthWrite: false }));
  view.scene.add(view.future, view.done);

  view.focus = new LineSegments2(new LineSegmentsGeometry(), new LineMaterial({ linewidth: 3, color: 0xffffff }));
  view.focus.visible = false;
  view.focus.frustumCulled = false;
  view.scene.add(view.focus);

  const shaft = new THREE.CylinderGeometry(1, 1, 1, 24);
  shaft.rotateX(Math.PI / 2);
  shaft.translate(0, 0, 0.5);
  view.tool = new THREE.Mesh(shaft, new THREE.MeshLambertMaterial({ color: 0xffffff, transparent: true, opacity: 0.55 }));
  view.scene.add(view.tool);
}

// The stock simulation is made the first time it is shown: it costs a grid of the stock.
function ensureSim() {
  if (view.sim || !model?.bounds.stock) return view.sim;
  const box = model.bounds.stock;
  const colors = [...model.operations.values()].map((op) => [op.id, op.color]);
  view.sim = new StockSim({ min: box.min.toArray(), max: box.max.toArray() }, colors);
  view.sim.setTarget(model.data.mesh.positions, model.data.mesh.indices);
  view.sim.colorMode = simColor;
  view.scene.add(view.sim.mesh);
  view.simDirty = true;
  return view.sim;
}

// ------------------------------------------------------------------------------------------
// The problem scan: the whole program run once on a stock of its own, a slice at a time so the
// page stays live. It finds feed moves that cut into the part and rapids that go into stock.
// ------------------------------------------------------------------------------------------

const RAPID_MM = 0.05;
let scanToken = 0;

function scanProblems(m) {
  const token = ++scanToken;
  m.problems = null;
  m.scanned = 0;
  if (!m.bounds.stock || !m.segments.length) { m.problems = []; return; }
  const box = m.bounds.stock;
  const sim = new StockSim({ min: box.min.toArray(), max: box.max.toArray() }, [], { headless: true });
  sim.setTarget(m.data.mesh.positions, m.data.mesh.indices);
  const found = [];
  const p = m.positions;
  let k = 0;
  const note = (kind, s, depth) => {
    const last = found[found.length - 1];
    if (last && last.kind === kind && last.op === s.op && last.lastSegment >= k - 50) {
      last.count++; last.depth = Math.max(last.depth, depth); last.lastSegment = k;
      return;
    }
    found.push({ kind, op: s.op, segment: k, lastSegment: k, line: s.line, depth, count: 1 });
  };
  const slice = () => {
    if (token !== scanToken) return;
    const stop = performance.now() + 12;
    for (; k < m.segments.length && performance.now() < stop; k++) {
      const s = m.segments[k];
      const up = s.setup.rotation[2];
      if (s.rapid) {
        const at = 6 * k;
        const depth = sim.intrudes([p[at], p[at + 1], p[at + 2]], [p[at + 3], p[at + 4], p[at + 5]], s.tool, up);
        if (depth > RAPID_MM) note("rapid", s, depth);
      } else {
        sim.gouge = 0;
        sim.cutSegment(s, p, k, 1);
        if (sim.gouge > 0) note("gouge", s, sim.gouge);
      }
    }
    m.scanned = k / m.segments.length;
    if (k < m.segments.length) { setTimeout(slice, 0); return; }
    m.problems = found;
    m.finalStock = sim.tally();
    if (model !== m) return;
    drawMarkers();
    buildTree();
    if (!pinKey) buildInspector();
  };
  setTimeout(slice, 0);
}

const problemText = (p) => p.kind === "gouge"
  ? `Cuts ${num(p.depth, 2)} mm into the part`
  : `Rapid ${num(p.depth, 2)} mm into stock`;

function drawMarkers() {
  const host = $("markers");
  host.replaceChildren();
  if (!model?.problems?.length || !model.total) return;
  const lane = $("segments");
  const width = lane.clientWidth || 1;
  const els = new Map([...lane.querySelectorAll(".segment")].map((el) => [el.dataset.key, el]));
  model.problems.forEach((p, n) => {
    const el = els.get(p.op);
    const s = model.segments[p.segment];
    let x;
    if (el) {
      const f = Math.max(0, Math.min(1, (s.end - Number(el.dataset.start)) / Number(el.dataset.span)));
      x = el.offsetLeft + f * el.offsetWidth;
    } else {
      x = s.end / model.total * width;
    }
    const b = document.createElement("button");
    b.type = "button";
    b.className = `marker ${p.kind}`;
    b.style.left = `${(x / width) * 100}%`;
    b.title = `${problemText(p)}: ${nameOf(p.op)}, line ${p.line + 1}${p.count > 1 ? ` (${p.count} moves)` : ""}`;
    b.setAttribute("aria-label", b.title);
    b.addEventListener("click", () => goToProblem(n));
    host.append(b);
  });
}

function goToProblem(n) {
  const p = model.problems?.[n];
  if (!p) return;
  setPlaying(false);
  if (stage !== "simulate") setStage("simulate");
  seek(model.segments[p.segment].end);
  select(p.op);
}

function applyLayers() {
  if (!model) return;
  const on = layers[stage];
  if (on.sim) ensureSim();
  view.part.visible = on.part;
  view.edges.visible = on.part;
  // Over toolpaths the part is see-through, so the paths inside holes stay in sight.
  const ghost = on.paths || on.sim;
  view.part.material.opacity = ghost ? 0.38 : 1;
  view.part.material.depthWrite = !ghost;
  view.stock.visible = on.stock;
  view.axes.visible = on.axes;
  view.future.visible = on.paths;
  view.done.visible = on.paths;
  if (view.sim) view.sim.mesh.visible = on.sim;
  view.tool.visible = toolShown();
  paintPart();
  paintToolpaths();
  buildLayerButtons();
}

const toolShown = () => ["operations", "simulate"].includes(stage) && (layers[stage].paths || layers[stage].sim) && time > 0 && time < model.total;

function buildLayerButtons() {
  const host = $("layers");
  host.replaceChildren();
  if (!model) return;
  for (const name of Object.keys(LAYER_NAMES)) {
    if (name === "sim" && !model.bounds.stock) continue;
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = LAYER_NAMES[name];
    b.setAttribute("aria-pressed", String(layers[stage][name]));
    b.addEventListener("click", () => { layers[stage][name] = !layers[stage][name]; applyLayers(); draw(); });
    host.append(b);
  }
}

const statusColor = (f) => (f.status === "cut" ? f.color : f.status === "covered" ? COVERED : f.skipped ? SKIPPED : UNPLANNED);

function paintPart() {
  if (!model || !view.partColors) return;
  const key = activeFocus(), lit = litFeatures(key), c = new THREE.Color(), body = new THREE.Color(BODY);
  const colors = view.partColors.array;
  const colorOf = new Map();
  for (const f of model.features.values()) colorOf.set(f.id, new THREE.Color(stage === "part" ? statusColor(f) : f.color));
  const nowFeature = !key && (playing || time > 0) ? model.segments[currentSegment()]?.feature : null;
  view.triFace.forEach((face, t) => {
    const fid = model.faceFeature.get(face);
    c.copy(fid ? colorOf.get(fid) : body);
    if (key && !lit.has(fid)) c.lerp(body, 0.75).multiplyScalar(0.7);
    if (fid && (lit.has(fid) || fid === nowFeature)) c.lerp(new THREE.Color("#ffffff"), 0.25);
    for (let v = 0; v < 3; v++) colors.set([c.r, c.g, c.b, 1], 12 * t + 4 * v);
  });
  view.partColors.needsUpdate = true;
}

// The features a key stands for: itself, an operation's, or a setup's.
function litFeatures(key) {
  const out = new Set();
  if (!key) return out;
  if (model.features.has(key)) out.add(key);
  for (const fid of model.operations.get(key)?.features || []) out.add(fid);
  for (const id of model.setups.get(key)?.operations || []) for (const fid of model.operations.get(id).features || []) out.add(fid);
  return out;
}

function matchesKey(segment, key) {
  if (!key) return false;
  if (segment.feature === key || segment.op === key) return true;
  return model.setups.has(key) && setupKey(segment.setup.id) === key;
}

function paintToolpaths() {
  if (!model?.futureColors) return;
  const key = activeFocus(), c = new THREE.Color(), rapid = new THREE.Color(RAPID);
  const future = model.futureColors.array, done = model.doneColors.array;
  const showRapids = layers[stage].rapids;
  const focused = [];
  let focusColor = null;
  model.segments.forEach((s, i) => {
    const op = model.operations.get(s.op);
    const matches = matchesKey(s, key);
    if (s.rapid) c.copy(rapid);
    else c.set(op?.color || UNPLANNED);
    const wholePart = op && !op.features?.length;
    let a = s.rapid ? 0.28 : wholePart ? 0.13 : 0.9, b = s.rapid ? 0.45 : wholePart ? 0.3 : 0.9;
    if (s.rapid && !showRapids) { a = 0; b = 0; }
    if (key && !matches) { a *= 0.25; b *= 0.2; }
    for (let v = 0; v < 2; v++) {
      future.set([c.r, c.g, c.b, a], 8 * i + 4 * v);
      done.set([c.r, c.g, c.b, b], 8 * i + 4 * v);
    }
    if (matches && !s.rapid && !model.setups.has(key)) {
      focusColor ??= op?.color || UNPLANNED;
      for (let k = 0; k < 6; k++) focused.push(model.positions[6 * i + k]);
    }
  });
  model.futureColors.needsUpdate = true;
  model.doneColors.needsUpdate = true;
  view.focus.visible = layers[stage].paths && focused.length > 0;
  if (focused.length) {
    view.focus.geometry.dispose();
    view.focus.geometry = new LineSegmentsGeometry().setPositions(focused);
    view.focus.material.color.set(focusColor);
    const operation = model.operations.get(key);  // whole-part paths are too dense to draw bold
    view.focus.material.linewidth = operation && !operation.features?.length ? 1 : 3;
  }
}

// ------------------------------------------------------------------------------------------
// The job tree: what the stage is about
// ------------------------------------------------------------------------------------------

function rowEvents(el, key) {
  el.dataset.key = key;
  el.addEventListener("pointerenter", () => setFocus(key));
  el.addEventListener("pointerleave", () => setFocus(null));
  el.addEventListener("focus", () => setFocus(key));
  el.addEventListener("blur", () => setFocus(null));
  el.addEventListener("click", () => select(pinKey === key ? null : key));
}

function button(className, html, key) {
  const el = document.createElement("button");
  el.type = "button"; el.className = className; el.innerHTML = html;
  if (key) rowEvents(el, key);
  return el;
}

function group(host, text, right = "") {
  const d = document.createElement("div");
  d.className = "group";
  d.innerHTML = `<span>${escapeHtml(text)}</span><span>${escapeHtml(right)}</span>`;
  host.append(d);
}

const swatch = (color) => `<span class="swatch" style="background:${color}"></span>`;
const opStatus = (op) => (!op.time ? "bad" : op.notes.length ? "warn" : "ok");

function buildTree() {
  const host = $("tree");
  host.replaceChildren();
  if (!model) { host.innerHTML = `<div class="empty">Open a STEP file, or drop one anywhere on the page.</div>`; return; }
  if (stage === "part") return buildFeatureTree(host);
  if (stage === "setups") return buildSetupTree(host);
  if (stage === "post") return buildCheckTree(host);
  return buildJobTree(host);
}

function buildFeatureTree(host) {
  $("tree-title").textContent = "Features";
  $("tree-note").textContent = plural(model.features.size, "feature");
  const all = [...model.features.values()];
  const groups = [
    ["Cut by an operation", all.filter((f) => f.status === "cut")],
    ["Covered by roughing", all.filter((f) => f.status === "covered")],
    ["Not cut", all.filter((f) => f.status === "not-cut")],
  ];
  for (const [title, list] of groups) {
    if (!list.length) continue;
    group(host, title, String(list.length));
    for (const f of list) {
      const op = f.operations[0] && model.operations.get(f.operations[0]);
      const detail = op ? op.name : f.covered ? "left to roughing" : f.skipped || "not recognised as something to cut";
      host.append(button("row", `${swatch(statusColor(f))}<span class="grow"><span class="name">${escapeHtml(featureLabel(f))}</span><span class="detail">#${escapeHtml(featureShortId(f))} · ${escapeHtml(detail)}</span></span>`, f.id));
    }
  }
}

function buildSetupTree(host) {
  $("tree-title").textContent = "Setups";
  $("tree-note").textContent = plural(model.setups.size, "setup");
  if (model.bounds.stock) {
    group(host, "Stock");
    const s = model.bounds.stock.getSize(new THREE.Vector3());
    host.append(button("row", `${swatch("#7c8796")}<span class="grow"><span class="name">Stock box</span><span class="detail">${num(s.x)} × ${num(s.y)} × ${num(s.z)} mm</span></span>`, null));
  }
  group(host, "Setups, in order");
  for (const setup of model.setups.values()) {
    host.append(button("row", `<span class="dot ${setup.operations.length ? "" : "none"}"></span><span class="grow"><span class="name">Setup ${escapeHtml(setup.id)}</span><span class="detail">From the ${setupSide(setup)} · ${plural(setup.operations.length, "operation")}</span></span><span class="time">${describeTime(setup.time)}</span>`, setup.key));
  }
}

function buildJobTree(host) {
  $("tree-title").textContent = "Job";
  $("tree-note").textContent = `${plural(model.operations.size, "operation")} · ${describeTime(model.machining)}`;
  for (const setup of model.setups.values()) {
    host.append(button("row setup-row", `<span class="grow"><span class="name">Setup ${escapeHtml(setup.id)}</span></span><span class="time">${describeTime(setup.time)}</span>`, setup.key));
    for (const id of setup.operations) {
      const op = model.operations.get(id);
      const count = op.features?.length || 0;
      const t = op.settings ? toolById(op.settings.tool) : op.tool;
      const what = [t ? `T${t.number} ${toolType(t)} ⌀${num(t.diameter)}` : "no tool", count > 1 ? plural(count, "feature") : null].filter(Boolean).join(" · ");
      const mine = job.changes[op.id] ? `<span class="mine-tag" title="${plural(Object.keys(job.changes[op.id]).length, "change")} of yours">edited</span>` : "";
      host.append(button("row indent", `<span class="dot ${opStatus(op)}"></span>${swatch(op.color)}<span class="grow"><span class="name">${escapeHtml(op.name.replace(/ \([^)]*\)$/, ""))}${mine}</span><span class="detail">${escapeHtml(what)}</span></span><span class="time">${op.time ? describeTime(op.time) : "–"}</span>`, op.id));
      if (count > 1) {
        const chips = document.createElement("div");
        chips.className = "chips";
        for (const fid of op.features) chips.append(button("chip", escapeHtml(fid.split(":").pop()), fid));
        host.append(chips);
      } else if (count === 1) {
        host.lastChild.dataset.keyAlso = op.features[0];
      }
    }
  }
  const others = [...model.features.values()].filter((f) => f.status === "not-cut");
  if (others.length) {
    group(host, "Not cut", String(others.length));
    for (const f of others) {
      host.append(button("row", `${swatch(statusColor(f))}<span class="grow"><span class="name">${escapeHtml(featureLabel(f))}</span><span class="detail">${escapeHtml(f.skipped || "not planned")}</span></span>`, f.id));
    }
  }
}

// What stands between this job and the machine. Errors stop the save; warnings are for reading.
function checksOf(m) {
  const out = [];
  if (m.data.post_error) out.push({ level: "bad", text: `Posting failed: ${m.data.post_error}` });
  for (const op of m.operations.values()) {
    if (!op.time) out.push({ level: "bad", text: "No toolpath was made for this operation.", key: op.id });
    for (const note of op.notes) out.push({ level: "warn", text: note, key: op.id });
  }
  for (const p of m.problems || []) out.push({ level: "warn", text: `${problemText(p)} at line ${p.line + 1}${p.count > 1 ? ` (${p.count} moves)` : ""}`, key: p.op });
  for (const w of m.data.plan.warnings) out.push({ level: "warn", text: w });
  for (const g of m.general) out.push({ level: "warn", text: g });
  for (const f of m.features.values()) if (f.status === "not-cut" && f.skipped) out.push({ level: "warn", text: `Not cut: ${f.skipped}`, key: f.id });
  out.push({ level: "warn", text: "Tools and cutting data are placeholders from the demo library, not for a real machine." });
  if (m.data.notice) out.push({ level: "warn", text: m.data.notice });
  return out;
}

function buildCheckTree(host) {
  const checks = checksOf(model);
  const errors = checks.filter((c) => c.level === "bad").length;
  $("tree-title").textContent = "Checks";
  $("tree-note").textContent = errors ? plural(errors, "error") : `${plural(checks.length, "warning")}`;
  for (const [level, title] of [["bad", "Errors: fix before saving"], ["warn", "Warnings: read before cutting"]]) {
    const list = checks.filter((c) => c.level === level);
    if (!list.length) continue;
    group(host, title, String(list.length));
    for (const c of list) {
      const where = c.key ? `<span class="detail">${escapeHtml(nameOf(c.key))}</span>` : "";
      host.append(button("row", `<span class="dot ${level}"></span><span class="grow"><span class="name">${escapeHtml(c.text)}</span>${where}</span>`, c.key || null));
    }
  }
}

// ------------------------------------------------------------------------------------------
// The inspector: whatever is selected, or the stage's summary
// ------------------------------------------------------------------------------------------

function field(label, value, source = "engine") {
  return `<div class="field"><span class="label">${escapeHtml(label)}</span><span class="value">${escapeHtml(value)}</span><span class="src">${escapeHtml(source)}</span></div>`;
}
const section = (title, body, source = "") => `<div class="section"><h3><span>${escapeHtml(title)}</span><span class="src">${escapeHtml(source)}</span></h3>${body}</div>`;
const head = (title, sub, color) => `<div class="ins-head"><h2>${color ? swatch(color) : ""}${escapeHtml(title)}</h2>${sub ? `<div class="sub">${sub}</div>` : ""}</div>`;
const notes = (list, level = "warn") => list.map((n) => `<div class="note ${level}">${escapeHtml(n)}</div>`).join("");
const keyLink = (key) => `<button type="button" class="link" data-select="${escapeHtml(key)}">${escapeHtml(nameOf(key))}</button>`;

function buildInspector() {
  const host = $("inspector");
  if (!model) { host.innerHTML = head("Nothing open", "Open a STEP file to start."); return; }
  const key = pinKey;
  let html;
  if (model.operations.has(key)) html = inspectOperation(model.operations.get(key));
  else if (model.features.has(key)) html = inspectFeature(model.features.get(key));
  else if (model.setups.has(key)) html = inspectSetup(model.setups.get(key));
  else html = { part: summaryPart, setups: summarySetups, operations: summaryJob, simulate: summarySimulate, post: summaryPost }[stage]();
  host.innerHTML = html;
  for (const el of host.querySelectorAll("[data-select]")) el.addEventListener("click", () => select(el.dataset.select));
  for (const el of host.querySelectorAll("[data-save]")) el.addEventListener("click", () => saveProgram(el.dataset.save));
  for (const el of host.querySelectorAll("[data-problem]")) el.addEventListener("click", () => goToProblem(Number(el.dataset.problem)));
  for (const el of host.querySelectorAll("[data-sim-color]")) el.addEventListener("click", () => setSimColor(el.dataset.simColor));
  for (const input of host.querySelectorAll("[data-plan]")) {
    const fallback = PLAN_EDITS.find((e) => e.key === input.dataset.plan).fallback;
    const check = () => {
      const v = Number(input.value.trim().replace(",", "."));
      const why = !Number.isFinite(v) ? "Type a number" : v < 0 ? "0 or more" : v > 500 ? "500 mm at most" : null;
      input.classList.toggle("invalid", Boolean(why) && input.value.trim() !== "");
      input.title = why || "";
      return why;
    };
    input.addEventListener("input", check);
    const commitPlan = () => {
      const text = input.value.trim();
      if (text === "") { changeSetup(input.dataset.plan, null); return; }
      if (check()) return;
      const v = Number(text.replace(",", "."));
      if (v !== planValue(input.dataset.plan, fallback)) changeSetup(input.dataset.plan, v);
    };
    input.addEventListener("change", commitPlan);
    input.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); commitPlan(); } });
  }
  for (const el of host.querySelectorAll("[data-plan-choice]")) el.addEventListener("change", () => changeSetup(el.dataset.planChoice, el.value));
  for (const el of host.querySelectorAll("[data-plan-flag]")) el.addEventListener("change", () => changeSetup(el.dataset.planFlag, el.checked));
  host.querySelector("[data-material]")?.addEventListener("change", (event) => changeSetup("material", event.target.value || null));
  for (const el of host.querySelectorAll("[data-reset-setup]")) el.addEventListener("click", (event) => { event.preventDefault(); changeSetup(el.dataset.resetSetup, null); });
  const op = model.operations.get(key);
  if (!op) return;
  for (const input of host.querySelectorAll("[data-edit]")) {
    const edit = EDITS.find((e) => e.key === input.dataset.edit);
    const check = () => {
      const why = invalid(op, edit, Number(input.value.trim().replace(",", ".")));
      input.classList.toggle("invalid", Boolean(why) && input.value.trim() !== "");
      input.title = why || "";
      return why;
    };
    input.addEventListener("input", check);
    const commit = () => {
      const text = input.value.trim();
      if (text === "") { change(op.id, edit.key, null); return; }
      if (check()) return;
      const value = Number(text.replace(",", "."));
      if (value === op.settings?.[edit.key]) return;
      change(op.id, edit.key, value);
    };
    input.addEventListener("change", commit);
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); commit(); }
      if (event.key === "Escape") { input.value = num(op.settings?.[edit.key], 3); check(); input.blur(); event.stopPropagation(); }
    });
  }
  host.querySelector("[data-tool]")?.addEventListener("change", (event) => change(op.id, "tool", event.target.value));
  for (const el of host.querySelectorAll("[data-reset]")) el.addEventListener("click", (event) => { event.preventDefault(); change(op.id, el.dataset.reset, null); });
  host.querySelector("[data-reset-op]")?.addEventListener("click", () => resetOperation(op.id));
}

// The settings the page can change, in the order the inspector shows them. Each shows only for
// operations step2cam reports it for.
const EDITS = [
  { key: "stepdown_mm", label: "Stepdown", unit: "mm", group: "path" },
  { key: "stepover_mm", label: "Stepover", unit: "mm", group: "path" },
  { key: "radial_allowance_mm", label: "Wall allowance", unit: "mm", group: "path", zero: true },
  { key: "bottom_allowance_mm", label: "Floor allowance", unit: "mm", group: "path", zero: true },
  { key: "peck_mm", label: "Peck (0 for none)", unit: "mm", group: "path", zero: true },
  { key: "radial_passes", label: "Radial passes", unit: "", group: "path", int: true },
  { key: "spring_passes", label: "Spring passes", unit: "", group: "path", int: true, zero: true },
  { key: "spindle_rpm", label: "Spindle", unit: "rpm", group: "cut", int: true },
  { key: "feed_mm_min", label: "Feed", unit: "mm/min", group: "cut" },
  { key: "plunge_mm_min", label: "Plunge", unit: "mm/min", group: "cut" },
];

// Why a value cannot be used, or null.
function invalid(op, edit, value) {
  if (!Number.isFinite(value)) return "Type a number";
  if (value < 0 || (!edit.zero && value === 0)) return edit.zero ? "0 or more" : "More than 0";
  if (edit.int && !Number.isInteger(value)) return "A whole number";
  const machine = model.data.machine || {};
  if (edit.key === "spindle_rpm" && machine.max_spindle_rpm && value > machine.max_spindle_rpm) return `The spindle tops out at ${machine.max_spindle_rpm} rpm`;
  if (/feed|plunge/.test(edit.key) && machine.max_feed_mm_min && value > machine.max_feed_mm_min) return `The machine feeds at most ${machine.max_feed_mm_min} mm/min`;
  const tool = toolById(op.settings?.tool);
  if (edit.key === "stepover_mm" && tool && value > tool.diameter) return `More than the ⌀${num(tool.diameter)} tool`;
  return null;
}

const toolById = (id) => model.data.tools.find((t) => t.id === id) || null;

// The tools that could cut an operation, as step2cam will accept them.
function toolChoices(op) {
  const tools = model.data.tools;
  const narrower = (d) => (t) => t.diameter < d - 0.05;
  const mills = tools.filter((t) => t.type === "end_mill");
  switch (op.kind) {
    case "facing": case "roughing": case "wall_finish": return mills;
    case "counterbore": return mills.filter(narrower(op.diameter));
    case "slot": return mills.filter(narrower(op.width));
    case "holes": return [...tools.filter((t) => t.type === "drill").sort((a, b) => Math.abs(a.diameter - op.diameter) - Math.abs(b.diameter - op.diameter)).slice(0, 6), ...mills.filter(narrower(op.diameter))];
    default: return null;
  }
}

function editRow(op, edit) {
  const value = op.settings?.[edit.key];
  const mine = job.changes[op.id]?.[edit.key] != null;
  const was = engineValues.get(op.id)?.[edit.key];
  const source = mine
    ? `<button type="button" class="src mine" data-reset="${edit.key}" title="Yours${was != null ? `; step2cam chose ${num(was, 3)}` : ""}. Click to go back to step2cam's.">you ×</button>`
    : `<span class="src">engine</span>`;
  return `<label class="field edit${mine ? " is-mine" : ""}"><span class="label">${escapeHtml(edit.label)}</span>
    <span class="value"><input data-edit="${edit.key}" inputmode="decimal" value="${escapeHtml(num(value, 3))}" aria-label="${escapeHtml(edit.label)}">${edit.unit ? `<span class="unit">${escapeHtml(edit.unit)}</span>` : ""}</span>${source}</label>`;
}

function inspectOperation(op) {
  const tool = op.settings ? toolById(op.settings.tool) : op.tool;
  const count = op.features?.length || 0;
  const sub = `${keyLink(setupKey(op.setup.id))} · ${escapeHtml((op.settings?.kind || op.kind).replace(/_/g, " "))}${count ? ` · ${plural(count, "feature")}` : " · whole part"}`;
  const changes = job.changes[op.id] || {};
  const choices = toolChoices(op);
  const toolMine = changes.tool != null;
  const toolPick = choices && op.settings
    ? `<label class="field edit${toolMine ? " is-mine" : ""}"><span class="label">Tool</span><span class="value"><select data-tool aria-label="Tool">${choices.map((t) => `<option value="${escapeHtml(t.id)}" ${t.id === op.settings.tool ? "selected" : ""}>T${t.number} ${escapeHtml(t.id)} · ${escapeHtml(toolType(t))} ⌀${num(t.diameter)}</option>`).join("")}</select></span>${toolMine ? `<button type="button" class="src mine" data-reset="tool" title="Yours. Click to go back to step2cam's pick.">you ×</button>` : `<span class="src">engine</span>`}</label>`
    : field("Tool", tool ? `T${tool.number} ${tool.id}` : "–");
  const toolBody = tool ? [
    toolPick,
    field("Type", toolType(tool), "library"),
    field("Diameter", `${num(tool.diameter)} mm`, "library"),
    tool.flute_length != null && field("Flute length", `${num(tool.flute_length)} mm`, "library"),
    tool.stickout != null && field("Stickout", `${num(tool.stickout)} mm`, "library"),
    tool.holder_diameter != null && field("Holder", `⌀${num(tool.holder_diameter)} × ${num(tool.holder_length)} mm`, "library"),
  ].filter(Boolean).join("") : `<div class="note bad">No tool in the library fits this operation.</div>`;

  const lib = model.data.toolLibrary || {};
  const geometry = [
    op.floor_z != null && field("Floor", `Z ${num(op.floor_z)} mm`, "plan"),
    op.top_z != null && field("Top", `Z ${num(op.top_z)} mm`, "plan"),
    op.bottom_z != null && field("Bottom", `Z ${num(op.bottom_z)} mm`, "plan"),
    op.bottom && field("Hole bottom", op.bottom.replace(/_/g, " "), "plan"),
    op.diameter != null && op.kind !== "roughing" && field("Diameter", `${num(op.diameter)} mm`, "plan"),
    op.pitch != null && field("Pitch", `${num(op.pitch)} mm`, "plan"),
    op.web_mm != null && field("Web left", `${num(op.web_mm)} mm`, "plan"),
    lib.clearance_mm != null && field("Clearance", `${num(lib.clearance_mm)} mm`, "library"),
  ].filter(Boolean).join("");
  const edits = (group) => (op.settings ? EDITS.filter((e) => e.group === group && op.settings[e.key] != null).map((e) => editRow(op, e)).join("") : "");
  const rpm = op.settings?.spindle_rpm, feed = op.settings?.feed_mm_min;
  const derived = [
    tool?.diameter && rpm && field("Surface speed", `${num(Math.PI * tool.diameter * rpm / 1000, 0)} m/min`, "derived"),
    tool?.flutes && feed && rpm && field("Chip load", `${num(feed / rpm / tool.flutes, 4)} mm`, "derived"),
    field("Time", op.time ? describeTime(op.time) : "not posted", "estimate"),
  ].filter(Boolean).join("");
  const edited = Object.keys(changes).length;

  return head(op.name, sub, op.color)
    + (edited ? `<div class="mine-bar"><span>${plural(edited, "change")} of yours</span><button type="button" class="link" data-reset-op>Back to step2cam's</button></div>` : "")
    + notes(op.notes)
    + section("Tool", toolBody, toolMine ? "your pick" : "step2cam's pick")
    + section("Toolpath", (edits("path") + geometry) || `<div class="empty">No settings for this kind.</div>`)
    + section("Cutting data", edits("cut") + derived, "placeholder library")
    + (count ? section("Features", `<div class="chips" style="padding:4px 0">${op.features.map((fid) => `<button type="button" class="chip" data-select="${escapeHtml(fid)}">#${escapeHtml(fid.split(":").pop())}</button>`).join("")}</div>`) : "")
    + `<p class="later">Type a value and press Enter. Only what you change is kept; everything else follows step2cam. Chipwise cutting data replaces the placeholder library later.</p>`;
}

function inspectFeature(f) {
  const r = f.record || {};
  const status = f.status === "cut" ? "Cut" : f.status === "covered" ? "Covered by roughing" : "Not cut";
  const body = [
    field("Family", f.family.replace(/_/g, " "), "specify-core"),
    r.diameter != null && field("Diameter", `${num(r.diameter)} mm`, "specify-core"),
    r.width != null && field("Width", `${num(r.width)} mm`, "specify-core"),
    r.depth != null && field("Depth", `${num(r.depth)} mm`, "specify-core"),
    r.bottom && field("Bottom", r.bottom.replace(/_/g, " "), "specify-core"),
    r.location && field("Location", r.location.map((v) => num(v)).join(", "), "specify-core"),
    r.axis && field("Axis", r.axis.map((v) => num(v)).join(", "), "specify-core"),
    r.cbore && field("Counterbore", `⌀${num(r.cbore.diameter)} × ${num(r.cbore.depth)}`, "specify-core"),
    r.thread && field("Thread", r.thread.spec || "yes", "specify-core"),
    field("Faces", plural((f.faces || []).length, "face"), "specify-core"),
  ].filter(Boolean).join("");
  const cut = f.operations.length
    ? f.operations.map((id) => `<div class="field"><span class="label">${keyLink(id)}</span><span class="value">${describeTime(model.operations.get(id).time)}</span><span class="src">step2cam</span></div>`).join("")
    : `<div class="note ${f.skipped ? "warn" : ""}">${escapeHtml(f.covered ? "Left to the roughing pass, which clears it to its allowance." : f.skipped || "step2cam made no operation for it.")}</div>`;
  return head(featureLabel(f), `#${escapeHtml(featureShortId(f))} · ${status}`, statusColor(f))
    + section("Geometry", body)
    + section("Cut by", cut)
    + `<p class="later">Choosing which operation cuts a feature, or adding one for it, comes later.</p>`;
}

function inspectSetup(setup) {
  const size = setup.stock ? setup.stock.max.map((v, i) => v - setup.stock.min[i]) : null;
  const body = [
    field("Machined from", `the ${setupSide(setup)}`),
    field("Zero", `X0 Y0 at the minimum corner, Z0 on the ${setup.zero} top`),
    size && field("Stock", `${size.map((v) => num(v)).join(" × ")} mm`),
    field("Origin in the model", setup.origin_model.map((v) => num(v)).join(", ")),
  ].filter(Boolean).join("");
  const program = model.data.programs.find((p) => p.setup === setup.id);
  const ops = setup.operations.map((id) => `<div class="field"><span class="label">${keyLink(id)}</span><span class="value">${model.operations.get(id).time ? describeTime(model.operations.get(id).time) : "–"}</span><span class="src"></span></div>`).join("");
  return head(`Setup ${setup.id}`, `${plural(setup.operations.length, "operation")} · ${describeTime(setup.time)} est.${program ? ` · ${plural(program.nc.split("\n").length, "line")} of G-code` : ""}`)
    + section("Work coordinates", body, "step2cam")
    + section("Operations, in order", ops || `<div class="empty">Nothing to cut from this side.</div>`);
}

function partSize() {
  const s = model.bounds.part.getSize(new THREE.Vector3());
  return `${num(s.x)} × ${num(s.y)} × ${num(s.z)} mm`;
}

function summaryPart() {
  const families = new Map();
  for (const f of model.features.values()) {
    const k = featureLabel(f);
    families.set(k, (families.get(k) || 0) + 1);
  }
  const rows = [...families].sort((a, b) => b[1] - a[1]).map(([k, n]) => field(k, String(n), "specify-core")).join("");
  const cut = [...model.features.values()].filter((f) => f.status === "cut").length;
  return head(model.data.name, `${partSize()} · ${model.data.analysis.binding.face_count} faces`)
    + (model.data.notice ? notes([model.data.notice]) : "")
    + section("Recognised", rows || `<div class="empty">No features recognised: roughing only.</div>`)
    + section("Plan", [field("Cut by an operation", String(cut), "step2cam"), field("Covered by roughing", String(model.data.plan.covered_by_roughing.length), "step2cam"), field("Not cut", String(model.features.size - cut - model.data.plan.covered_by_roughing.length), "step2cam")].join(""))
    + `<p class="about">Runs in your browser: your file is not uploaded. <a href="https://github.com/pzfreo/step2cam">step2cam</a> uses <a href="https://github.com/pzfreo/specify-core">specify-core</a>, <a href="https://github.com/stevecad/camlib">camlib</a> (<a href="licenses/camlib-LICENSE.txt">MIT</a>) and <a href="https://threejs.org">three.js</a>.</p>`;
}

// Stock and setup choices step2cam plans with, as the library gives them unless changed here.
const PLAN_EDITS = [
  { key: "margin", label: "Margin around the part", unit: "mm", fallback: 2 },
  { key: "top_stock", label: "Stock above the part", unit: "mm", fallback: 1 },
  { key: "bottom_stock", label: "Stock below the part", unit: "mm", fallback: 0 },
  { key: "skin", label: "Web left under the part", unit: "mm", fallback: 0.5 },
];
const SIDES = ["top", "bottom", "front", "back", "left", "right"];

function planValue(key, fallback) {
  const lib = model.data.toolLibrary?.plan || {};
  return job.setup[key] ?? lib[key] ?? fallback;
}

function setupSource(key) {
  return job.setup[key] != null
    ? `<button type="button" class="src mine" data-reset-setup="${key}" title="Yours. Click to go back to the library's.">you ×</button>`
    : `<span class="src">library</span>`;
}

function summarySetups() {
  const s = model.bounds.stock?.getSize(new THREE.Vector3());
  const rows = PLAN_EDITS.map((e) => `<label class="field edit${job.setup[e.key] != null ? " is-mine" : ""}"><span class="label">${escapeHtml(e.label)}</span>
    <span class="value"><input data-plan="${e.key}" inputmode="decimal" value="${escapeHtml(num(planValue(e.key, e.fallback), 3))}" aria-label="${escapeHtml(e.label)}"><span class="unit">mm</span></span>${setupSource(e.key)}</label>`).join("");
  const from = planValue("rough_from", "top");
  const sideRows = `<label class="field edit${job.setup.rough_from != null ? " is-mine" : ""}"><span class="label">Rough from</span><span class="value"><select data-plan-choice="rough_from" aria-label="Rough from">${SIDES.map((n) => `<option value="${n}" ${n === from ? "selected" : ""}>the ${n}</option>`).join("")}</select></span>${setupSource("rough_from")}</label>
    <label class="field edit${job.setup.second_side != null ? " is-mine" : ""}"><span class="label">Rough again from the opposite side</span><span class="value"><input type="checkbox" data-plan-flag="second_side" ${planValue("second_side", false) ? "checked" : ""}></span>${setupSource("second_side")}</label>`;
  const material = job.setup.material || "";
  const materialRow = `<label class="field edit${material ? " is-mine" : ""}"><span class="label">Material</span><span class="value"><select data-material aria-label="Material"><option value="">Not set</option>${materials.map((m) => `<option value="${escapeHtml(m)}" ${m === material ? "selected" : ""}>${escapeHtml(m.replace(/_/g, " "))}</option>`).join("")}</select></span>${material ? `<button type="button" class="src mine" data-reset-setup="material" title="Clear the material">you ×</button>` : `<span class="src"></span>`}</label>`;
  const setups = [...model.setups.values()].map((setup) => `<div class="field"><span class="label">${keyLink(setup.key)}</span><span class="value">${plural(setup.operations.length, "op")}</span><span class="src">step2cam</span></div>`).join("");
  return head("Stock and setups", `${plural(model.setups.size, "setup")}, chosen by step2cam from the sides the features open to`)
    + section("Stock", [s && field("Stock box", `${num(s.x)} × ${num(s.y)} × ${num(s.z)} mm`, "result"), field("Part", partSize(), "STEP")].filter(Boolean).join("") + rows)
    + section("Setups", sideRows + setups)
    + section("Material and machine", materialRow + field("Machine", model.data.machine?.name || "–", "library"))
    + `<p class="later">Changing the stock or the roughing side re-plans the whole part. Your changes to operations follow them by what they cut; a change whose operation is gone is left out with a notice, and Undo brings it back. The material is kept with the job; it changes the cutting data once chipwise supplies it.</p>`;
}

function summaryJob() {
  const tools = new Map();
  for (const op of model.operations.values()) if (op.tool) tools.set(op.tool.number, op.tool);
  const toolRows = [...tools.values()].sort((a, b) => a.number - b.number).map((t) => field(`T${t.number}`, `${toolType(t)} ⌀${num(t.diameter)}`, t.id)).join("");
  const warnings = [...model.operations.values()].filter((op) => op.notes.length).length;
  return head("Job", `${plural(model.operations.size, "operation")} in ${plural(model.setups.size, "setup")} · ${describeTime(model.machining)} est.`)
    + (warnings ? `<div class="note warn">${plural(warnings, "operation has", "operations have")} notes: the yellow dots in the job tree.</div>` : "")
    + section("Tools", toolRows || `<div class="empty">No tools used.</div>`, "step2cam's picks")
    + `<p class="later">Select an operation to see its tool, toolpath settings and cutting data. Hover a feature or toolpath to find it in the tree.</p>`;
}

function summarySimulate() {
  const i = currentSegment();
  const s = i >= 0 ? model.segments[i] : null;
  const body = [
    field("Machining time", describeTime(model.machining), "estimate"),
    field("Position", s ? `${describeTime(s.machining)} · line ${s.line + 1}` : "–"),
    field("Now cutting", s ? nameOf(s.feature || s.op) : "–"),
  ].join("");
  const side = view.sim?.skippedSide || model.segments.some((sg) => Math.abs(sg.setup.rotation[2][2]) < 0.5)
    ? notes(["Setups from a side are not simulated yet: the stock shows only top and bottom setups."]) : "";
  const modes = [["left", "What's left"], ["op", "By operation"]].map(([v, label]) =>
    `<button type="button" class="seg-btn" data-sim-color="${v}" aria-pressed="${simColor === v}">${label}</button>`).join("");
  const legend = simColor === "left"
    ? `<div class="legend"><span><i style="background:#3fbf6f"></i>On size (±${ON_SIZE_MM} mm)</span><span><i style="background:linear-gradient(90deg,#6fa8dc,#2251c7)"></i>Stock left, to 2 mm+</span><span><i style="background:#ff4d4d"></i>Into the part</span></div>`
    : `<div class="legend"><span>Each cut face takes its operation's colour.</span></div>`;
  return head("Simulation", "Stock removal from every feed move")
    + side
    + section("Stock colour", `<div class="seg-group" role="group" aria-label="Stock colour">${modes}</div>${legend}`)
    + section("Problems", problemList(), "whole program")
    + finalStock()
    + section("Playback", body)
    + `<p class="later">Space plays and pauses. Click an operation or a marker on the timeline to jump to it.</p>`;
}

function problemList() {
  if (!model.problems) return `<div class="empty">Checking the program… ${Math.round((model.scanned || 0) * 100)}%</div>`;
  if (!model.problems.length) return `<div class="note good">No feed move cuts more than ${GOUGE_MM} mm into the part, and no rapid goes into stock.</div>`;
  return model.problems.map((p, n) => `<button type="button" class="row problem" data-problem="${n}">
      <span class="dot ${p.kind === "rapid" ? "bad" : "warn"}"></span>
      <span class="grow"><span class="name">${escapeHtml(problemText(p))}</span><span class="detail">${escapeHtml(nameOf(p.op))} · line ${p.line + 1}${p.count > 1 ? ` · ${p.count} moves` : ""}</span></span></button>`).join("");
}

function finalStock() {
  const t = model.finalStock;
  if (!t) return "";
  const pct = (v) => `${Math.round(v * 100)}%`;
  const say = (x) => {
    const parts = [`${pct(x.size)} on size`];
    if (x.left) parts.push(`${pct(x.left)} up to ${num(x.most, 1)} mm left`);
    if (x.gouged) parts.push(`${pct(x.gouged)} cut in`);
    return parts.join(" · ");
  };
  return section("At the end", field("Top", say(t.top), "simulated") + field("Bottom", say(t.bottom), "simulated"), "walls not counted");
}

function summaryPost() {
  const errors = checksOf(model).filter((c) => c.level === "bad");
  const stem = model.data.name.replace(/\.[^.]*$/, "");
  const cards = model.data.programs.map((program) => {
    const setup = model.setups.get(setupKey(program.setup));
    const tools = new Map();
    for (const id of setup.operations) { const t = model.operations.get(id).tool; if (t) tools.set(t.number, t); }
    const lineCount = program.nc.split("\n").filter((l) => l.trim()).length;
    return `<div class="program"><div class="row-line"><b>Setup ${escapeHtml(program.setup)}</b><span class="time">${describeTime(setup.time)}</span></div>
      <div class="sub" style="color:var(--muted);font-size:12px">${stem}-${escapeHtml(program.setup)}.nc · ${plural(lineCount, "line")}</div>
      <div class="tools">${[...tools.values()].sort((a, b) => a.number - b.number).map((t) => `T${t.number} ${escapeHtml(t.id)}`).join(" · ") || "no tools"}</div>
      <button type="button" class="btn primary" data-save="${escapeHtml(program.setup)}" ${errors.length ? "disabled" : ""}>Save ${escapeHtml(program.setup)}</button></div>`;
  }).join("");
  return head("Post", `LinuxCNC, ${model.data.machine?.output_units || "mm"} · one file per setup`)
    + (errors.length ? `<div class="note bad">Fix the ${plural(errors.length, "error")} in the check list before saving.</div>` : "")
    + (cards || `<div class="empty">No programs were posted.</div>`)
    + `<p class="later">The saved files carry the page's notes as comments at the top.</p>`;
}

// What the page says and a saved file would otherwise lose: it goes in the file as comments.
function savedText(m, program) {
  const setup = m.data.plan.setups.find((s) => s.id === program.setup);
  const leftOut = m.data.plan.warnings.filter((w) => w.includes(" left out: "));
  const notesOut = [
    `chipwise STEP to CAM, from ${m.data.name}, setup ${program.setup}`,
    "PLACEHOLDER TOOLS AND CUTTING DATA: NOT FOR A REAL MACHINE",
    `X0 Y0 on the minimum corner and Z0 on the top of the ${setup.zero}`,
    ...leftOut.map((w) => `NOT CUT: ${w}`),
  ];
  const comments = notesOut.map((n) => `; ${n.replace(/[^\x20-\x7e]/g, "?")}`);
  return `${comments.join("\n")}\n${program.nc}`;
}

function saveProgram(setupId) {
  const program = model.data.programs.find((p) => p.setup === setupId);
  if (!program) return;
  const stem = model.data.name.replace(/\.[^.]*$/, "");
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([savedText(model, program)], { type: "text/plain" }));
  link.download = `${stem}-${program.setup}.nc`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

function setSimColor(mode) {
  simColor = mode;
  if (view.sim) { view.sim.colorMode = mode; view.sim.dirty = true; view.simDirty = true; }
  buildInspector();
  draw();
}

// ------------------------------------------------------------------------------------------
// Timeline and G-code drawer
// ------------------------------------------------------------------------------------------

function buildTimeline(m) {
  const host = $("segments");
  host.replaceChildren();
  let start = 0;
  for (const op of m.operations.values()) {
    if (!op.time) continue;
    const el = document.createElement("button");
    el.type = "button"; el.className = "segment"; el.style.flex = `${op.span} 1 0`;
    el.setAttribute("aria-label", `Go to ${op.name}`);
    el.title = `${op.name}: ${describeTime(op.time)} est.${op.notes.length ? `\n${op.notes.join("\n")}` : ""}`;
    el.innerHTML = `<span class="fill" style="background:${op.color};width:0"></span><span class="label">${op.span / m.total > 0.1 ? escapeHtml(op.name) : ""}</span>${op.notes.length ? '<span class="flag"></span>' : ""}`;
    const at = start;
    el.dataset.key = op.id; el.dataset.start = start; el.dataset.span = op.span;
    el.addEventListener("pointerenter", () => setFocus(op.id));
    el.addEventListener("pointerleave", () => setFocus(null));
    el.addEventListener("click", () => { seek(at); select(op.id); });
    host.append(el);
    start += op.span;
  }
}

function drawCode() {
  if (!model || !codeOpen[stage]) return;
  const host = $("code"), rows = $("code-rows");
  const first = Math.max(0, Math.floor(host.scrollTop / ROW_HEIGHT) - 4);
  const count = Math.ceil(host.clientHeight / ROW_HEIGHT) + 8;
  rows.style.top = `${first * ROW_HEIGHT}px`;
  const key = activeFocus(), now = currentLine();
  const out = [];
  for (let i = first; i < Math.min(model.lines.length, first + count); i++) {
    const line = model.lines[i];
    const lit = key && (line.feature === key || line.op === key || setupKey(line.program) === key);
    const cls = i === now ? "now" : lit ? "focus" : key ? "other" : "";
    out.push(`<div class="code-row ${cls}" data-line="${i}"><span class="n">${i + 1}</span><span>${escapeHtml(line.text)}</span></div>`);
  }
  rows.innerHTML = out.join("");
}

function scrollCodeTo(line) {
  const host = $("code");
  if (!codeOpen[stage]) return;
  const y = line * ROW_HEIGHT;
  if (y < host.scrollTop + ROW_HEIGHT || y > host.scrollTop + host.clientHeight - 2 * ROW_HEIGHT) {
    host.scrollTop = Math.max(0, y - host.clientHeight / 3);
  }
}

function applyCodeOpen() {
  document.querySelector(".app").classList.toggle("code-open", codeOpen[stage]);
  $("code-toggle").setAttribute("aria-pressed", String(codeOpen[stage]));
  if (model) $("code-note").textContent = plural(model.lines.length, "line");
  requestAnimationFrame(() => { drawCode(); const l = currentLine(); if (l >= 0) scrollCodeTo(l); });
}

// ------------------------------------------------------------------------------------------
// The links: focus, selection and playhead
// ------------------------------------------------------------------------------------------

const activeFocus = () => focusKey || pinKey;

function currentSegment() {
  const s = model.segments;
  if (!s.length) return -1;
  let low = 0, high = s.length - 1;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (s[mid].end < time) low = mid + 1; else high = mid;
  }
  return low;
}

function currentLine() {
  const i = model ? currentSegment() : -1;
  return i < 0 ? -1 : model.segments[i].line;
}

function setFocus(key) {
  if (focusKey === key) return;
  focusKey = key;
  applyFocus(true);
}

function select(key) {
  pinKey = key || null;
  focusKey = null;
  buildInspector();
  applyFocus(true);
}

function linesOf(key) {
  return model.lines.filter((l) => l.feature === key || l.op === key || setupKey(l.program) === key);
}

function applyFocus(scroll) {
  if (!model) return;
  const key = activeFocus();
  for (const el of document.querySelectorAll("[data-key]")) {
    const on = key && (el.dataset.key === key || el.dataset.keyAlso === key);
    el.classList.toggle("is-lit", Boolean(on) && el.dataset.key !== pinKey);
    el.classList.toggle("is-selected", pinKey !== null && (el.dataset.key === pinKey || el.dataset.keyAlso === pinKey));
  }
  paintPart();
  paintToolpaths();
  if (scroll) {
    const lines = key ? linesOf(key) : [];
    const target = lines.length ? lines[0].n : currentLine();
    if (target >= 0) scrollCodeTo(target);
  }
  drawCode();
  drawStatus();
  draw();
}

function drawStatus() {
  if (!model) return;
  const key = activeFocus();
  let text;
  if (key) {
    const lines = linesOf(key);
    text = lines.length ? `${nameOf(key)} · lines ${lines[0].n + 1}–${lines[lines.length - 1].n + 1}` : `${nameOf(key)} · no G-code`;
  } else if (model.segments.length) {
    const s = model.segments[currentSegment()];
    const what = nameOf(s.feature || s.op);
    text = `${playing || time > 0 ? "Cutting" : "Ready"}: ${what} · line ${s.line + 1}/${model.lines.length} · ${describeTime(s.machining)}/${describeTime(model.machining)} est.`;
  } else {
    text = "No G-code for this part";
  }
  $("status").textContent = text;
}

function seek(t) {
  if (!model) return;
  time = Math.max(0, Math.min(model.total, t));
  drawPlayhead();
}

function drawPlayhead() {
  $("scrub").value = model.total ? Math.round(time / model.total * 1000) : 0;
  for (const el of document.querySelectorAll(".segment")) {
    const f = Math.max(0, Math.min(1, (time - el.dataset.start) / el.dataset.span));
    el.firstChild.style.width = `${f * 100}%`;
  }
  const i = currentSegment();
  if (i < 0) { drawStatus(); return; }
  const s = model.segments[i];
  const before = i ? model.segments[i - 1].end : 0;
  const f = s.end > before ? Math.max(0, Math.min(1, (time - before) / (s.end - before))) : 1;
  view.done.geometry.setDrawRange(0, 2 * i + (f > 0 ? 2 : 0));
  const p = model.positions;
  const at = 6 * i;
  const tip = [0, 1, 2].map((k) => p[at + k] + (p[at + 3 + k] - p[at + k]) * f);
  view.tool.position.set(tip[0], tip[1], tip[2]);
  const up = new THREE.Vector3(...s.setup.rotation[2]);
  view.tool.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), up);
  const radius = (s.tool?.diameter || 3) / 2;
  view.tool.scale.set(radius, radius, s.tool?.stickout || 30);
  view.tool.visible = toolShown();
  if (view.sim && layers[stage].sim) {
    if (time <= 0) view.sim.reset(); else view.sim.seek(model, i, f);
    view.simDirty = true;
  }
  scrollCodeTo(s.line);
  drawCode();
  drawStatus();
  if (stage === "simulate" && !pinKey) buildInspector();
  paintPart();
  draw();
}

let lastFrame = 0;
function tick(now) {
  if (!playing) return;
  const dt = (now - lastFrame) / 1000;
  lastFrame = now;
  time = Math.min(model.total, time + dt * model.total / PLAYBACK_SECONDS);
  drawPlayhead();
  if (time >= model.total) { setPlaying(false); return; }
  requestAnimationFrame(tick);
}

function setPlaying(on) {
  playing = on && Boolean(model?.segments.length);
  $("play").textContent = playing ? "Pause" : "Play";
  if (playing) {
    if (time >= model.total) time = 0;
    lastFrame = performance.now();
    requestAnimationFrame(tick);
  }
}

// ------------------------------------------------------------------------------------------
// Stages
// ------------------------------------------------------------------------------------------

function setStage(name) {
  if (!STAGES.includes(name)) return;
  const previous = stage;
  stage = name;
  // Operations and Simulate share the job tree, so a selection carries between them; any other
  // stage starts from its own summary.
  const shared = ["operations", "simulate"];
  if (name !== previous && !(shared.includes(name) && shared.includes(previous))) { pinKey = null; focusKey = null; }
  document.querySelector(".app").dataset.stage = name;
  for (const b of document.querySelectorAll(".stages [data-stage]")) b.setAttribute("aria-selected", String(b.dataset.stage === name));
  // A selection that means nothing in the new stage's tree stays: the inspector still shows it.
  applyCodeOpen();
  buildTree();
  buildInspector();
  if (model) {
    applyLayers();
    if (name === "simulate" && previous !== "simulate") drawPlayhead();
    applyFocus(false);
  }
}

// ------------------------------------------------------------------------------------------
// Loading a part
// ------------------------------------------------------------------------------------------

function showBanner(text, level = "bad") {
  $("banner").hidden = !text;
  $("banner").className = `banner ${level}`;
  $("banner").innerHTML = text ? `<span>${escapeHtml(text)}</span><button type="button" class="link" aria-label="Dismiss">Dismiss</button>` : "";
  $("banner").querySelector("button")?.addEventListener("click", () => showBanner(""));
}

// A fresh file starts from its summary; a re-plan after a change keeps the stage, the
// selection, the camera and the playhead where they were.
function show(data, keep = false) {
  const before = keep && model ? { pin: pinKey, fraction: model.total ? time / model.total : 0 } : null;
  setPlaying(false);
  focusKey = null;
  if (!before) { pinKey = null; time = 0; layers = structuredClone(STAGE_LAYERS); }
  model = buildModel(data);
  window.__model = model;
  rememberEngineValues(model);
  if (before) {
    pinKey = before.pin && (model.operations.has(before.pin) || model.features.has(before.pin) || model.setups.has(before.pin)) ? before.pin : null;
    time = before.fraction * model.total;
  }
  updateMeta();
  const errors = checksOf(model).filter((c) => c.level === "bad").length;
  $("to-post").textContent = errors ? `Save G-code · ${plural(errors, "error")}` : "Save G-code";
  showModel(model);
  buildTimeline(model);
  scanProblems(model);
  drawMarkers();
  $("code-spacer").style.height = `${model.lines.length * ROW_HEIGHT}px`;
  if (!before) $("code").scrollTop = 0;
  const camera = before && { position: view.camera.position.clone(), up: view.camera.up.clone(), zoom: view.camera.zoom, top: view.camera.top, bottom: view.camera.bottom, target: view.controls.target.clone() };
  setStage(stage);
  if (camera) {
    Object.assign(view.camera, { zoom: camera.zoom, top: camera.top, bottom: camera.bottom });
    view.camera.position.copy(camera.position); view.camera.up.copy(camera.up);
    view.controls.target.copy(camera.target);
    frameCamera(); view.controls.update();
  } else {
    presetCamera("iso");
  }
  drawPlayhead();
  updateJobButtons();
}

function updateMeta() {
  if (!model) return;
  const holes = [...model.features.values()].filter((f) => f.family === "holes").length;
  const material = job.setup.material ? `${job.setup.material.replace(/_/g, " ")} · ` : "";
  $("meta").textContent = `${model.data.name} · ${material}${partSize()} · ${plural(holes, "hole")} · ${plural(model.setups.size, "setup")} · ${describeTime(model.machining)} est.`;
}

// step2cam's choice for each setting, from any result where the setting was not changed, so the
// inspector can say what a change replaced.
function rememberEngineValues(m) {
  for (const op of m.operations.values()) {
    if (!op.settings) continue;
    const mine = job.changes[op.id] || {};
    const known = engineValues.get(op.id) || {};
    for (const [k, v] of Object.entries(op.settings)) if (mine[k] == null && typeof v !== "object") known[k] = v;
    engineValues.set(op.id, known);
  }
}

// ------------------------------------------------------------------------------------------
// The job: changes, undo, re-planning, keeping and loading
// ------------------------------------------------------------------------------------------

// What an operation is, so a change saved for `top-3-holes` is not applied to a different
// operation that took that name after the plan moved.
const fingerprint = (op) => `${op.kind}|${(op.features || []).join(",")}`;

function change(opId, key, value) {
  const next = structuredClone(job.changes);
  const mine = { ...(next[opId] || {}) };
  if (value == null) delete mine[key]; else mine[key] = value;
  if (Object.keys(mine).length) next[opId] = mine; else delete next[opId];
  commit(next);
}

function resetOperation(opId) {
  const next = structuredClone(job.changes);
  delete next[opId];
  commit(next);
}

function changeSetup(key, value) {
  const next = { ...job.setup };
  if (value == null) delete next[key]; else next[key] = value;
  commit(job.changes, next);
}

const snapshot = () => ({ changes: job.changes, setup: job.setup });

function commit(next, setup = job.setup) {
  if (JSON.stringify({ changes: next, setup }) === JSON.stringify(snapshot())) { buildInspector(); return; }
  // The material changes no toolpath yet: no re-plan for it alone.
  const quiet = JSON.stringify(next) === JSON.stringify(job.changes) && JSON.stringify(planOf(setup)) === JSON.stringify(planOf(job.setup));
  job.undo.push(snapshot());
  job.redo = [];
  job.changes = next;
  job.setup = setup;
  if (quiet) { keepJob(); updateJobButtons(); updateMeta(); buildTree(); buildInspector(); } else replan();
}

function undo() {
  if (!job.undo.length) return;
  job.redo.push(snapshot());
  ({ changes: job.changes, setup: job.setup } = job.undo.pop());
  updateMeta();
  replan();
}

function redo() {
  if (!job.redo.length) return;
  job.undo.push(snapshot());
  ({ changes: job.changes, setup: job.setup } = job.redo.pop());
  updateMeta();
  replan();
}

// The planning options step2cam reads from the library's "plan", over the library's own.
function planOf(setup) {
  const { material, ...plan } = setup;
  return plan;
}

// The worker keeps the recognised part, so a re-plan is step2cam and camlib only.
// Changes are re-checked against what each operation cuts after every re-plan, as a new stock or
// roughing side can renumber the operations.
function replan(remember = true) {
  if (remember && model) {
    // A job file's own record of what its operations cut wins over today's plan.
    const loaded = job.fingerprints || {};
    job.fingerprints = {};
    for (const id of Object.keys(job.changes)) {
      const op = model.operations.get(id);
      job.fingerprints[id] = loaded[id] ?? (op ? fingerprint(op) : null);
    }
  }
  keepJob();
  updateJobButtons();
  buildTree();
  buildInspector();
  regenerating = true;
  document.querySelector(".app").classList.add("replanning");
  const id = ++request;
  worker.postMessage({ id, overrides: job.changes, plan: planOf(job.setup) });
}

function updateJobButtons() {
  $("undo").disabled = !job.undo.length;
  $("redo").disabled = !job.redo.length;
  const count = Object.values(job.changes).reduce((n, c) => n + Object.keys(c).length, 0) + Object.keys(job.setup).length;
  $("save-job").textContent = count ? `Save job · ${plural(count, "change")}` : "Save job";
  $("save-job").disabled = !model;
}

// Changes are kept in this browser by the STEP file's hash, so reopening the file brings them
// back. A saved job file carries them anywhere.
function storedJob(sha) {
  try { return JSON.parse(localStorage.getItem(`chipwise-job:${sha}`) || "null"); } catch { return null; }
}

function jobFile() {
  const operations = {};
  for (const [id, changes] of Object.entries(job.changes)) {
    const op = model?.operations.get(id);
    operations[id] = { fingerprint: op ? fingerprint(op) : job.fingerprints?.[id] || null, changes };
  }
  return { format: "chipwise-job", version: 1, step: { name: model?.data.name, sha256: job.sha }, setup: job.setup, operations };
}

function keepJob() {
  if (!job.sha) return;
  try {
    if (Object.keys(job.changes).length || Object.keys(job.setup).length) localStorage.setItem(`chipwise-job:${job.sha}`, JSON.stringify(jobFile()));
    else localStorage.removeItem(`chipwise-job:${job.sha}`);
  } catch { /* private window or storage off: the job file still works */ }
}

function changesFrom(file) {
  const changes = {}, fingerprints = {};
  for (const [id, entry] of Object.entries(file?.operations || {})) {
    if (entry?.changes && Object.keys(entry.changes).length) { changes[id] = entry.changes; fingerprints[id] = entry.fingerprint; }
  }
  const setup = file?.setup && typeof file.setup === "object" ? { ...file.setup } : {};
  return { changes, fingerprints, setup };
}

// After a file opens with changes from before: any whose operation is not the same any more are
// dropped, and said so.
function checkFingerprints() {
  if (!job.fingerprints) return;
  const moved = {}, dropped = [];
  const taken = new Set(Object.keys(job.changes));
  for (const [id, print] of Object.entries(job.fingerprints)) {
    const op = model.operations.get(id);
    if (!job.changes[id] || !print || (op && fingerprint(op) === print)) continue;
    // The operation may only have been renumbered: follow it by what it cuts.
    const same = [...model.operations.values()].find((o) => fingerprint(o) === print && !taken.has(o.id));
    if (same) { moved[same.id] = job.changes[id]; taken.add(same.id); } else dropped.push(id);
    delete job.changes[id];
  }
  job.fingerprints = null;
  if (!Object.keys(moved).length && !dropped.length) return;
  Object.assign(job.changes, moved);
  if (dropped.length) {
    showBanner(`${plural(dropped.length, "change")} to ${dropped.length === 1 ? "an operation" : "operations"} no longer matching this plan ${dropped.length === 1 ? "was" : "were"} left out: ${dropped.join(", ")}. Undo brings ${dropped.length === 1 ? "it" : "them"} back with the plan ${dropped.length === 1 ? "it was" : "they were"} made for.`, "warn");
  }
  replan(false);
}

function saveJob() {
  if (!model) return;
  const stem = model.data.name.replace(/\.[^.]*$/, "");
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([JSON.stringify(jobFile(), null, 2)], { type: "application/json" }));
  link.download = `${stem}.job.json`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

async function openJob(file) {
  let data;
  try { data = JSON.parse(await file.text()); } catch { showBanner(`${file.name} is not a job file.`); return; }
  if (data?.format !== "chipwise-job") { showBanner(`${file.name} is not a job file.`); return; }
  if (!model) { showBanner("Open the STEP file first, then its job."); return; }
  const { changes, fingerprints, setup } = changesFrom(data);
  if (data.step?.sha256 && data.step.sha256 !== job.sha) showBanner(`${file.name} was saved for a different version of ${data.step.name || "the part"}: changes that no longer match an operation are left out.`, "warn");
  job.fingerprints = fingerprints;
  commit(changes, setup);
}

// ------------------------------------------------------------------------------------------
// Loading a part
// ------------------------------------------------------------------------------------------

// specify-core, step2cam and camlib all run in this worker, in the visitor's browser.
const worker = new Worker("worker.js", { type: "module" });
let request = 0;
let opening = false;

async function run(name, bytes) {
  const id = ++request;
  $("busy").hidden = false;
  showBanner("");
  // The changes kept for this file, if any, go with its first plan.
  // crypto.subtle is only there on https or localhost; elsewhere changes are not kept.
  const sha = crypto.subtle ? [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("") : null;
  const kept = changesFrom(sha && storedJob(sha));
  job = { sha, changes: kept.changes, setup: kept.setup, fingerprints: kept.fingerprints, undo: [], redo: [] };
  engineValues.clear();
  opening = true;
  worker.postMessage({ id, name, bytes, overrides: job.changes, plan: planOf(job.setup) }, [bytes]);
}

worker.onmessage = ({ data: { id, data, error } }) => {
  if (id !== request) return;  // a newer file or change was sent meanwhile
  $("busy").hidden = true;
  regenerating = false;
  document.querySelector(".app").classList.remove("replanning");
  if (error) {
    console.error(error);
    showBanner(opening ? `Could not process that file: ${error}` : `step2cam could not plan with that change: ${error}. Undo to go back.`);
    opening = false;
    return;
  }
  const fresh = opening;
  opening = false;
  show(data, !fresh);
  const back = [Object.keys(job.changes).length && plural(Object.keys(job.changes).length, "operation"), Object.keys(job.setup).length && "the stock and setups"].filter(Boolean);
  if (fresh && back.length) showBanner(`Your changes to ${back.join(" and ")} from last time are back. Undo them, or reset them in the inspector.`, "info");
  checkFingerprints();
};
worker.onerror = (event) => {
  $("busy").hidden = true;
  showBanner(`The worker stopped: ${event.message}`);
};

async function openFile(file) {
  if (/\.json$/i.test(file.name)) return openJob(file);
  run(file.name, await file.arrayBuffer());
}

$("file").addEventListener("change", (event) => {
  if (event.target.files[0]) openFile(event.target.files[0]);
  event.target.value = "";
});
const app = document.querySelector(".app");
window.addEventListener("dragover", (event) => { event.preventDefault(); app.classList.add("dragging"); });
window.addEventListener("dragleave", (event) => { if (!event.relatedTarget) app.classList.remove("dragging"); });
window.addEventListener("drop", (event) => {
  event.preventDefault();
  app.classList.remove("dragging");
  if (event.dataTransfer.files[0]) openFile(event.dataTransfer.files[0]);
});
for (const b of document.querySelectorAll(".stages [data-stage]")) b.addEventListener("click", () => setStage(b.dataset.stage));
$("to-post").addEventListener("click", () => setStage("post"));
$("undo").addEventListener("click", undo);
$("redo").addEventListener("click", redo);
$("save-job").addEventListener("click", saveJob);
$("play").addEventListener("click", () => setPlaying(!playing));
$("scrub").addEventListener("input", (event) => { setPlaying(false); seek(event.target.value / 1000 * model.total); });
$("code-toggle").addEventListener("click", () => { codeOpen[stage] = !codeOpen[stage]; applyCodeOpen(); });
$("code").addEventListener("scroll", () => requestAnimationFrame(drawCode));
$("code").addEventListener("click", (event) => {
  const row = event.target.closest("[data-line]");
  if (!row) return;
  const line = model.lines[Number(row.dataset.line)];
  if (line.last >= line.first) { setPlaying(false); seek(model.segments[line.last].end); }
});
$("code").addEventListener("pointermove", (event) => {
  const row = event.target.closest("[data-line]");
  const line = row && model.lines[Number(row.dataset.line)];
  setFocusQuiet(line ? line.feature || line.op : null);
});
$("code").addEventListener("pointerleave", () => setFocusQuiet(null));
for (const b of document.querySelectorAll("[data-view]")) b.addEventListener("click", () => presetCamera(b.dataset.view));
window.addEventListener("keydown", (event) => {
  if (event.target.closest("input, textarea, select")) return;
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "z") { event.preventDefault(); if (event.shiftKey) redo(); else undo(); return; }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "y") { event.preventDefault(); redo(); return; }
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  if (/^[1-5]$/.test(event.key)) setStage(STAGES[Number(event.key) - 1]);
  else if (event.key === " " && model) { event.preventDefault(); setPlaying(!playing); }
  else if (event.key === "Escape") select(null);
});

// Hovering the code must not scroll the code away from under the pointer.
function setFocusQuiet(key) {
  if (focusKey === key) return;
  focusKey = key;
  applyFocus(false);
}

initView();
updateJobButtons();
fetch("materials.json").then((r) => (r.ok ? r.json() : [])).then((list) => { materials = list; if (model && stage === "setups") buildInspector(); }).catch(() => {});
setStage(stage);
fetch("plate.step").then((r) => r.arrayBuffer()).then((bytes) => run("plate.step", bytes));
