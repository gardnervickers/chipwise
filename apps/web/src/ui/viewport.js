// The 3D view, in model coordinates with Z up, drawn with three.js (as the upstream step2cam
// demo does). Draws the part mesh, the setup's stock and fixture boxes, user regions, issue
// pins and illustrative sketches, and turns pointer input into workspace selections and edits.
import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { toModel, toSetup } from "../core/fixture-part.js";
import { triangulate } from "../core/triangulate.js";
import { regionDef, regionMode, regionName, operationLabel, stockCornersModel } from "../core/model.js";
import { createAcceptedToolpathLayer } from "./accepted-toolpaths.js";

const C = {
  body: new THREE.Color(0xc4cad1), assigned: new THREE.Color(0x93a9c9), atRisk: new THREE.Color(0xf2b75e),
  partial: new THREE.Color(0xe9d56f), unassigned: new THREE.Color(0xea7f72), op: new THREE.Color(0x5a83ff),
  selected: new THREE.Color(0x2f5bff), hover: new THREE.Color(0x9db7ff), issue: new THREE.Color(0xe03131),
};
const PREVIEW = 0x6f42e8, PREVIEW_DIM = 0xa898ee, STALE = 0x9aa1aa, MACHINE = 0xe8590c, AVOID = 0xc92a2a;
const H = 100; // half height of the orthographic view at zoom 1, mm

export class Viewport {
  constructor(host, ws) {
    this.host = host;
    this.ws = ws;
    this.overlay = host.querySelector("#vp-overlay");
    this.tooltip = host.querySelector("#vp-tooltip");
    this.renderer = new THREE.WebGLRenderer({ antialias: true });
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.renderer.setClearColor(0xeceae5);
    host.prepend(this.renderer.domElement);
    this.scene = new THREE.Scene();
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8a8f99, 1.6));
    const sun = new THREE.DirectionalLight(0xffffff, 1.6);
    sun.position.set(0.6, -0.8, 1.4);
    this.scene.add(sun);
    this.camera = new THREE.OrthographicCamera(-H, H, H, -H, 0.1, 20000);
    this.camera.up.set(0, 0, 1);
    this.controls = new OrbitControls(this.camera, this.renderer.domElement);
    this.controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.DOLLY, RIGHT: THREE.MOUSE.PAN };
    this.controls.zoomToCursor = true;
    this.controls.addEventListener("change", () => this.requestRender());
    this.raycaster = new THREE.Raycaster();
    this.groups = {};
    for (const name of ["stock", "fixtures", "regions", "previews", "draw", "wcs", "toolpaths"]) {
      this.groups[name] = new THREE.Group();
      this.scene.add(this.groups[name]);
    }
    // Posted paths of the current accepted result, already in model mm: the group stays at the
    // scene root with no transform (the layer refuses anything else).
    this.toolpaths = createAcceptedToolpathLayer({ THREE, group: this.groups.toolpaths, onChange: () => this.requestRender() });
    this._pathGeneration = null;
    this._pathHighlight = undefined;
    this._buildPart();
    this._buildStatic();
    this._bindPointer();
    new ResizeObserver(() => this._resize()).observe(host);
    ws.subscribe((e) => {
      if (e.type === "frame") this.frame(e);
      if (e.type === "change" || e.type === "hover" || e.type === "drag") this.update(e.type);
    });
    this._resize();
    this.view("iso");
    this.update("change");
  }

  // ---- building ----------------------------------------------------------------------------

  _buildPart() {
    const { positions, indices, edges, faceOfTri } = this.ws.part.mesh;
    const tri = indices.length / 3;
    const pos = new Float32Array(tri * 9);
    for (let i = 0; i < indices.length; i++) {
      const v = indices[i];
      pos[3 * i] = positions[3 * v]; pos[3 * i + 1] = positions[3 * v + 1]; pos[3 * i + 2] = positions[3 * v + 2];
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("color", new THREE.BufferAttribute(new Float32Array(tri * 9), 3));
    g.computeVertexNormals();
    this.faceOfTri = faceOfTri;
    this.partMesh = new THREE.Mesh(g, new THREE.MeshStandardMaterial({ vertexColors: true, metalness: 0.1, roughness: 0.7, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1 }));
    this.partMesh.userData = { kind: "part" };
    this.scene.add(this.partMesh);
    const seg = [];
    for (const line of edges) for (let i = 0; i + 5 < line.length; i += 3) seg.push(...line.slice(i, i + 6));
    const eg = new THREE.BufferGeometry();
    eg.setAttribute("position", new THREE.BufferAttribute(new Float32Array(seg), 3));
    this.edges = new THREE.LineSegments(eg, new THREE.LineBasicMaterial({ color: 0x2b3038 }));
    this.scene.add(this.edges);
  }

  // Stock and fixtures come from the current document's setups: the same values the resolved
  // plan sends to the engine, not the sample or part assets.
  _buildStatic() {
    for (const g of [this.groups.stock, this.groups.fixtures]) g.clear();
    const corners = stockCornersModel(this.ws.doc);
    this.stockBox = new THREE.Box3();
    if (corners) {
      const v = corners.map((c) => new THREE.Vector3(...c));
      for (const p of v) this.stockBox.expandByPoint(p);
      // Corner order: x-major, then y, then z (see stockCornersModel).
      const edges = [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]];
      const g = new THREE.BufferGeometry().setFromPoints(edges.flatMap(([a, b]) => [v[a], v[b]]));
      this.groups.stock.add(new THREE.LineSegments(g, new THREE.LineBasicMaterial({ color: 0x7d8590 })));
    }
    this.fixtureMeshes = [];
    for (const setup of this.ws.doc.setups) {
      const f = setup.frame;
      const toWorld = new THREE.Matrix4().makeBasis(new THREE.Vector3(...f.xAxis), new THREE.Vector3(...f.yAxis), new THREE.Vector3(...f.zAxis)).setPosition(...f.origin);
      for (const fx of setup.fixtures || []) {
        const local = new THREE.Matrix4().makeBasis(new THREE.Vector3(...fx.frame.xAxis), new THREE.Vector3(...fx.frame.yAxis), new THREE.Vector3(...fx.frame.zAxis)).setPosition(...fx.frame.origin);
        const m = new THREE.Matrix4().multiplyMatrices(toWorld, local);
        const geom = new THREE.BoxGeometry(...fx.shape.size);
        const mat = new THREE.MeshStandardMaterial({ color: fx.role === "jaw" ? 0x6d7f96 : 0x58606b, metalness: 0.3, roughness: 0.6, transparent: true });
        const mesh = new THREE.Mesh(geom, mat);
        mesh.applyMatrix4(m);
        mesh.userData = { kind: "fixture", id: fx.id, setupId: setup.id };
        const lines = new THREE.LineSegments(new THREE.EdgesGeometry(geom), new THREE.LineBasicMaterial({ color: 0x2a3340, transparent: true }));
        lines.applyMatrix4(m);
        mesh.userData.lines = lines;
        this.groups.fixtures.add(mesh, lines);
        this.fixtureMeshes.push(mesh);
      }
    }
  }

  // ---- updating ----------------------------------------------------------------------------

  update(type) {
    if (type === "change" && this._docRev !== this.ws.revision) {
      this._docRev = this.ws.revision;
      const key = JSON.stringify([this.ws.doc.setups.map((s) => [s.frame, s.fixtures]), stockCornersModel(this.ws.doc)]);
      if (this._staticKey !== key) {
        this._staticKey = key;
        this._buildStatic();
      }
    }
    this._paintFaces();
    this._paintFixtures();
    this._syncPaths();
    if (type !== "hover") {
      this._buildRegions();
      this._buildPreviews();
      this._buildDraw();
      this._buildWcs();
    }
    const d = this.ws.view.display;
    this.groups.stock.visible = d.stock;
    this.edges.visible = d.edges;
    this.renderer.domElement.style.cursor = this.ws.mode.type === "draw" ? "crosshair" : this.ws.mode.type === "pick" ? "cell" : "";
    this.requestRender();
  }

  _paintFaces() {
    const ws = this.ws, ctx = ws.ctx, part = ws.part;
    const faces = part.mesh.faces;
    const colors = faces.map(() => C.body.clone());
    const coverage = ws.check.last?.coverage?.features || {};
    const facesOf = (docFeatureId) => ctx.feature(docFeatureId)?.faces || [];
    const tint = (face, color, amount) => colors[face]?.lerp(color, amount);
    if (ws.view.display.colorBy === "coverage" && ws.check.last) {
      for (const [fid, c] of Object.entries(coverage)) {
        const color = { assigned: C.assigned, "at-risk": C.atRisk, partial: C.partial, unassigned: C.unassigned }[c.status];
        if (color) for (const face of facesOf(fid)) tint(face, color, ws.check.status === "current" ? 0.75 : 0.4);
      }
    }
    const sel = ws.selection;
    const opId = ws.mode.type === "pick" ? ws.mode.opId : sel?.kind === "operation" ? sel.id : null;
    const op = opId && ctx.operations.get(opId);
    if (op) for (const fid of op.featureIds) for (const face of facesOf(fid)) tint(face, C.op, 0.85);
    const issue = ws.focusedIssue && ws.issue(ws.focusedIssue);
    for (const fid of issue?.related.featureIds || []) for (const face of facesOf(fid)) tint(face, C.issue, 0.6);
    if (sel?.kind === "feature") for (const face of facesOf(sel.id)) tint(face, C.selected, 0.9);
    const hov = ws.hover;
    if (hov?.kind === "feature") for (const face of facesOf(hov.id)) tint(face, C.hover, 0.55);
    const attr = this.partMesh.geometry.getAttribute("color");
    const a = attr.array;
    for (let t = 0; t < this.faceOfTri.length; t++) {
      const c = colors[this.faceOfTri[t]] || C.body;
      for (let k = 0; k < 3; k++) { a[9 * t + 3 * k] = c.r; a[9 * t + 3 * k + 1] = c.g; a[9 * t + 3 * k + 2] = c.b; }
    }
    attr.needsUpdate = true;
  }

  // Installs the captured posted paths of the current accepted generation, once per generation
  // id; clears them as soon as there is none (edit, undo, redo, reopen, a new run pending,
  // failure). Nothing older is kept or re-placed with the edited document's frame.
  _syncPaths() {
    const real = this.ws.real;
    if (!real) return;
    const captured = real.currentPaths;
    const id = captured?.geometry ? captured.generationId : null;
    if (id !== this._pathGeneration) {
      this._pathGeneration = id;
      this._pathHighlight = undefined;
      this.pathInstall = null;
      if (id) {
        const r = this.toolpaths.install(captured.geometry);
        this.pathInstall = r.ok ? { ok: true, generationId: id } : { ok: false, generationId: id, reasons: r.reasons };
        if (!r.ok) this.ws.notify("error", `Posted paths not shown: ${r.reasons[0]}`);
      } else this.toolpaths.clear();
    }
    if (!id) return;
    const d = this.ws.view.display;
    this.toolpaths.setDisplay({ visible: d.paths !== false, rapids: d.pathRapids !== false, feeds: d.pathFeeds !== false });
    const sel = this.ws.selection;
    const opId = sel?.kind === "operation" ? sel.id : null;
    if (opId !== this._pathHighlight) {
      this._pathHighlight = opId;
      this.toolpaths.setHighlight(opId ? { operationId: opId } : null);
    }
  }

  _paintFixtures() {
    const mode = this.ws.view.display.fixtures || "solid";
    for (const mesh of this.fixtureMeshes) {
      const selected = this.ws.selection?.kind === "fixture" && this.ws.selection.id === mesh.userData.id;
      const hovered = this.ws.hover?.kind === "fixture" && this.ws.hover.id === mesh.userData.id;
      const ghost = mode === "ghost";
      const lines = mesh.userData.lines;
      mesh.visible = lines.visible = mode !== "hidden";
      // Ghosted, a selected jaw is still found: more opaque, and its outline drawn in the
      // selection colour over the part so it shows from any view direction.
      mesh.material.opacity = ghost ? (selected ? 0.5 : hovered ? 0.3 : 0.14) : 0.92;
      mesh.material.depthWrite = !ghost;
      mesh.material.emissive.setHex(selected ? 0x1d3fbf : hovered ? 0x22324d : 0x000000);
      lines.material.color.setHex(selected ? 0x2f5bff : 0x2a3340);
      lines.material.opacity = ghost && !selected ? 0.35 : 1;
      lines.material.depthTest = !(ghost && selected);
      lines.renderOrder = ghost && selected ? 10 : 0;
    }
  }

  _regionPoints(region) {
    const def = regionDef(region);
    const d = this.ws.drag;
    if (d && d.regionId === region.id) return def.points.map((p, i) => (i === d.index ? d.point : p));
    return def.points;
  }

  _buildRegions() {
    const g = this.groups.regions;
    disposeChildren(g);
    this.regionFills = [];
    if (!this.ws.view.display.regions) return;
    const ctx = this.ws.ctx;
    for (const region of this.ws.doc.regions) {
      if (!this.ws.regionVisible(region.id)) continue;
      const setup = ctx.regionSetup(region);
      const def = regionDef(region);
      if (!setup || !def?.points?.length) continue;
      const pts = this._regionPoints(region);
      const selected = this.ws.selection?.kind === "region" && this.ws.selection.id === region.id;
      const color = regionMode(region) === "avoid" ? AVOID : MACHINE;
      const at = (p, z) => new THREE.Vector3(...toModel(setup.frame, [p[0], p[1], z]));
      const top = pts.map((p) => at(p, def.top)), floor = pts.map((p) => at(p, def.floor));
      g.add(new THREE.LineLoop(new THREE.BufferGeometry().setFromPoints(top), new THREE.LineBasicMaterial({ color, depthTest: false, transparent: true, opacity: selected ? 1 : 0.85 })));
      const floorLine = new THREE.LineLoop(new THREE.BufferGeometry().setFromPoints(floor), new THREE.LineDashedMaterial({ color, dashSize: 1.5, gapSize: 1.2, transparent: true, opacity: 0.7 }));
      floorLine.computeLineDistances();
      g.add(floorLine);
      const verticals = [];
      top.forEach((p, i) => verticals.push(p, floor[i]));
      g.add(new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(verticals), new THREE.LineBasicMaterial({ color, transparent: true, opacity: 0.45 })));
      if (pts.length >= 3) {
        const { points, triangles } = triangulate(pts);
        const geo = new THREE.BufferGeometry().setFromPoints(points.map((p) => at(p, def.top)));
        geo.setIndex(triangles.flat());
        const fill = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: selected ? 0.32 : 0.18, side: THREE.DoubleSide, depthWrite: false, depthTest: false }));
        fill.userData = { kind: "region", id: region.id };
        fill.renderOrder = 2;
        g.add(fill);
        this.regionFills.push(fill);
      }
    }
  }

  _buildPreviews() {
    const g = this.groups.previews;
    disposeChildren(g);
    const ws = this.ws;
    const wanted = new Set(ws.wantedPreviewOps());
    const selected = ws.selection?.kind === "operation" ? ws.selection.id : null;
    for (const id of wanted) {
      const entry = ws.previews.get(id);
      if (!entry?.result?.ok) continue;
      const stale = entry.status !== "current";
      const cut = [], link = [];
      for (const path of entry.result.polylines) {
        const out = path.kind === "cut" ? cut : link;
        for (let i = 1; i < path.points.length; i++) out.push(new THREE.Vector3(...path.points[i - 1]), new THREE.Vector3(...path.points[i]));
      }
      const color = stale ? STALE : id === selected || wanted.size === 1 ? PREVIEW : PREVIEW_DIM;
      if (cut.length) {
        g.add(new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(cut), new THREE.LineBasicMaterial({ color, transparent: true, opacity: stale ? 0.5 : 0.95 })));
        // Hidden parts of the sketch, faintly, so paths inside the material can be seen.
        g.add(new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(cut), new THREE.LineBasicMaterial({ color, transparent: true, opacity: 0.18, depthTest: false })));
      }
      if (link.length) {
        const l = new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(link), new THREE.LineDashedMaterial({ color, dashSize: 1.2, gapSize: 1.5, transparent: true, opacity: 0.6 }));
        l.computeLineDistances();
        g.add(l);
      }
    }
  }

  _buildDraw() {
    const g = this.groups.draw;
    disposeChildren(g);
    const m = this.ws.mode;
    if (m.type !== "draw") return;
    const setup = this.ws.ctx.setups.get(m.setupId);
    if (!setup) return;
    const pts = [...m.points, ...(m.cursor ? [m.cursor] : [])].map((p) => new THREE.Vector3(...toModel(setup.frame, [p[0], p[1], 0])));
    if (pts.length >= 2) g.add(new THREE.Line(new THREE.BufferGeometry().setFromPoints(pts), new THREE.LineBasicMaterial({ color: MACHINE, depthTest: false })));
    if (pts.length >= 3) {
      const back = new THREE.Line(new THREE.BufferGeometry().setFromPoints([pts.at(-1), pts[0]]), new THREE.LineDashedMaterial({ color: MACHINE, dashSize: 1, gapSize: 1, depthTest: false }));
      back.computeLineDistances();
      g.add(back);
    }
  }

  _buildWcs() {
    const g = this.groups.wcs;
    disposeChildren(g);
    const ctx = this.ws.ctx, sel = this.ws.selection;
    const setupId = sel?.kind === "setup" ? sel.id : sel?.kind === "operation" ? ctx.operations.get(sel.id)?.setupId
      : sel?.kind === "region" ? regionDef(ctx.regions.get(sel.id) || {})?.setupId : this.ws.mode.setupId || this.ws.doc.setups[0]?.id;
    const setup = ctx.setups.get(setupId);
    if (!setup) return;
    const f = setup.frame, o = new THREE.Vector3(...f.origin);
    [[f.xAxis, 0xd9480f], [f.yAxis, 0x2b8a3e], [f.zAxis, 0x1c7ed6]].forEach(([axis, color]) => {
      g.add(new THREE.ArrowHelper(new THREE.Vector3(...axis), o, 14, color, 3, 1.6));
    });
  }

  // ---- overlay: issue pins, vertex handles, labels ----------------------------------------

  _overlay() {
    const ws = this.ws, ov = this.overlay;
    const rect = this.renderer.domElement.getBoundingClientRect();
    const project = (p) => {
      const v = new THREE.Vector3(...p).project(this.camera);
      return [(v.x + 1) / 2 * rect.width, (1 - v.y) / 2 * rect.height];
    };
    const html = [];
    const stale = ws.check.status !== "current";
    ws.issues.forEach((issue, n) => {
      if (!issue.anchor) return;
      const [x, y] = project(issue.anchor);
      const focused = ws.focusedIssue === issue.key;
      html.push(`<button type="button" class="pin ${issue.severity}${stale ? " stale" : ""}${focused ? " focused" : ""}" data-issue="${esc(issue.key)}" style="left:${x}px;top:${y}px" title="${esc(issue.title)}${stale ? " (from an older check)" : ""}">${n + 1}</button>`);
    });
    const sel = ws.selection;
    if (sel?.kind === "region" && ws.mode.type === "select") {
      const region = ws.ctx.regions.get(sel.id);
      const setup = region && ws.ctx.regionSetup(region);
      if (setup && ws.regionVisible(region.id)) {
        const def = regionDef(region), pts = this._regionPoints(region);
        pts.forEach((p, i) => {
          const [x, y] = project(toModel(setup.frame, [p[0], p[1], def.top]));
          html.push(`<div class="handle" data-vertex="${i}" style="left:${x}px;top:${y}px" title="Vertex ${i + 1}: X ${p[0]} Y ${p[1]} mm. Drag to move."></div>`);
          const q = pts[(i + 1) % pts.length];
          const [mx, my] = project(toModel(setup.frame, [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2, def.top]));
          html.push(`<button type="button" class="handle mid" data-insert="${i}" style="left:${mx}px;top:${my}px" title="Add a vertex here">+</button>`);
        });
      }
    }
    if (ws.mode.type === "draw") {
      const setup = ws.ctx.setups.get(ws.mode.setupId);
      for (const p of ws.mode.points) {
        const [x, y] = project(toModel(setup.frame, [p[0], p[1], 0]));
        html.push(`<div class="handle drawn" style="left:${x}px;top:${y}px"></div>`);
      }
    }
    ov.innerHTML = html.join("");
  }

  // ---- pointer input -------------------------------------------------------------------------

  _bindPointer() {
    const el = this.renderer.domElement;
    let down = null;
    el.addEventListener("contextmenu", (e) => e.preventDefault());
    el.addEventListener("pointerdown", (e) => { down = [e.clientX, e.clientY, e.button]; });
    el.addEventListener("pointerup", (e) => {
      if (!down || Math.hypot(e.clientX - down[0], e.clientY - down[1]) > 4 || down[2] !== 0) { down = null; return; }
      down = null;
      this._click(e);
    });
    el.addEventListener("dblclick", () => { if (this.ws.mode.type === "draw") this.ws.finishDraw(); });
    let queued = false;
    el.addEventListener("pointermove", (e) => {
      if (e.buttons || queued) return;
      queued = true;
      requestAnimationFrame(() => { queued = false; this._move(e); });
    });
    el.addEventListener("pointerleave", () => { this.ws.setHover(null); this.tooltip.hidden = true; });

    // Region vertex handles: drag to move, "+" to insert.
    this.overlay.addEventListener("click", (e) => {
      const pin = e.target.closest("[data-issue]");
      if (pin) { this.ws.focusIssue(pin.dataset.issue); return; }
      const ins = e.target.closest("[data-insert]");
      if (ins && this.ws.selection?.kind === "region") this.ws.do({ type: "insertVertex", regionId: this.ws.selection.id, after: Number(ins.dataset.insert) });
    });
    this.overlay.addEventListener("pointerdown", (e) => {
      const h = e.target.closest("[data-vertex]");
      if (!h || this.ws.selection?.kind !== "region") return;
      e.preventDefault();
      const regionId = this.ws.selection.id, index = Number(h.dataset.vertex);
      const region = this.ws.ctx.regions.get(regionId);
      const setup = this.ws.ctx.regionSetup(region);
      const def = regionDef(region);
      this.controls.enabled = false;
      const move = (ev) => {
        const p = this._planePoint(ev, setup, def.top);
        if (p) this.ws.setDrag({ regionId, index, point: [round(p[0]), round(p[1])], moved: true });
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        this.controls.enabled = true;
        this.ws.endDrag();
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    });
  }

  _ndc(e) {
    const r = this.renderer.domElement.getBoundingClientRect();
    return new THREE.Vector2((e.clientX - r.left) / r.width * 2 - 1, -(e.clientY - r.top) / r.height * 2 + 1);
  }

  // The point under the pointer on a setup's plane at height z, in setup coordinates.
  _planePoint(e, setup, z = 0) {
    this.raycaster.setFromCamera(this._ndc(e), this.camera);
    const f = setup.frame;
    const normal = new THREE.Vector3(...f.zAxis);
    const point = new THREE.Vector3(...toModel(f, [0, 0, z]));
    const plane = new THREE.Plane().setFromNormalAndCoplanarPoint(normal, point);
    const hit = this.raycaster.ray.intersectPlane(plane, new THREE.Vector3());
    return hit ? toSetup(f, hit.toArray()) : null;
  }

  _pick(e) {
    this.raycaster.setFromCamera(this._ndc(e), this.camera);
    const fixtureMode = this.ws.view.display.fixtures || "solid";
    const targets = [this.partMesh, ...(this.regionFills || [])];
    if (fixtureMode !== "hidden") targets.push(...this.fixtureMeshes);
    let hits = this.raycaster.intersectObjects(targets, false);
    if (fixtureMode === "ghost" && hits.some((h) => h.object.userData.kind !== "fixture")) hits = hits.filter((h) => h.object.userData.kind !== "fixture");
    const region = hits.find((h) => h.object.userData.kind === "region");
    let hit = region || hits[0];
    // A posted path segment within ~3 px wins over the surface it lies on (or in front of).
    if (!region && this.ws.mode.type !== "pick" && this._pathGeneration) {
      this.raycaster.params.Line.threshold = (3 * 2 * H) / (this.camera.zoom * Math.max(this.host.clientHeight, 1));
      const pathHit = this.raycaster.intersectObjects(this.toolpaths.pickTargets(), false)[0];
      const meta = pathHit && this.toolpaths.resolveHit(pathHit);
      if (meta && (!hit || pathHit.distance <= hit.distance + 1)) return { kind: "path", meta };
    }
    if (!hit) return null;
    const u = hit.object.userData;
    if (u.kind === "region") return { kind: "region", id: u.id };
    if (u.kind === "fixture") return { kind: "fixture", id: u.id, setupId: u.setupId };
    const face = this.faceOfTri[hit.faceIndex];
    const fixtureId = this.ws.part.mesh.faces[face]?.featureId;
    const feature = fixtureId && this.ws.ctx.featureByFixture(fixtureId);
    return feature ? { kind: "feature", id: feature.id, face } : { kind: "part", face };
  }

  _click(e) {
    const ws = this.ws;
    if (ws.mode.type === "draw") {
      const setup = ws.ctx.setups.get(ws.mode.setupId);
      const p = this._planePoint(e, setup, 0);
      if (p) ws.drawPoint([round(p[0]), round(p[1])]);
      return;
    }
    const hit = this._pick(e);
    if (ws.mode.type === "pick") {
      if (hit?.kind === "feature") ws.togglePick(hit.id);
      return;
    }
    if (!hit) { ws.select(null); return; }
    if (hit.kind === "path") {
      // Only an explicitly attributed move selects its operation; otherwise it stays unknown.
      if (hit.meta.operationId && ws.ctx.operations.has(hit.meta.operationId)) ws.select({ kind: "operation", id: hit.meta.operationId });
      else ws.notify("info", `NC line ${hit.meta.ncLine}: ${hit.meta.label}. Not attributed to an operation (${hit.meta.attribution}).`);
      return;
    }
    ws.select(hit.kind === "part" ? { kind: "part", id: "part" } : { kind: hit.kind, id: hit.id, setupId: hit.setupId });
  }

  _move(e) {
    const ws = this.ws;
    if (ws.mode.type === "draw") {
      const setup = ws.ctx.setups.get(ws.mode.setupId);
      const p = this._planePoint(e, setup, 0);
      ws.mode.cursor = p ? [round(p[0]), round(p[1])] : null;
      this._buildDraw();
      this.requestRender();
      this._tip(e, p ? `X ${p[0].toFixed(2)}  Y ${p[1].toFixed(2)} mm (${ws.ctx.setups.get(ws.mode.setupId) ? "setup" : ""} Z0 plane) · click to add, double-click or Enter to finish` : "");
      return;
    }
    const hit = this._pick(e);
    ws.setHover(hit && hit.kind !== "part" && hit.kind !== "path" ? { kind: hit.kind, id: hit.id } : null);
    let text = "";
    if (hit?.kind === "path") {
      const m = hit.meta, op = m.operationId && ws.ctx.operations.get(m.operationId);
      text = `${m.label} · NC line ${m.ncLine} · tool ${m.toolId} · ${op ? operationLabel(ws.ctx, op) : "operation not attributed"}${m.diagnosticOnly ? " · diagnostic only" : ""}`;
    } else if (hit?.kind === "feature") {
      const f = ws.ctx.feature(hit.id);
      const ops = ws.doc.operations.filter((o) => o.featureIds.includes(hit.id)).map((o) => operationLabel(ws.ctx, o));
      text = `${f.label}${ops.length ? ` · ${ops.join(", ")}` : " · no operation"}${ws.mode.type === "pick" ? " · click to add/remove" : ""}`;
    } else if (hit?.kind === "fixture") {
      const fx = ws.doc.setups.flatMap((s) => s.fixtures).find((x) => x.id === hit.id);
      text = `${fx?.name || hit.id} (${ws.real ? "vise solid from the project" : "sample fixture box, not clearance-checked"})`;
    } else if (hit?.kind === "region") {
      const r = ws.ctx.regions.get(hit.id);
      text = `${regionName(r)} · ${regionMode(r) === "avoid" ? "avoid" : "machine"} region (yours)`;
    } else if (hit?.kind === "part") text = `${ws.part.mesh.faces[hit.face]?.label || "Part"}`;
    this._tip(e, text);
  }

  _tip(e, text) {
    if (!text) { this.tooltip.hidden = true; return; }
    const r = this.host.getBoundingClientRect();
    this.tooltip.hidden = false;
    this.tooltip.textContent = text;
    this.tooltip.style.left = `${e.clientX - r.left + 14}px`;
    this.tooltip.style.top = `${e.clientY - r.top + 14}px`;
  }

  // ---- camera ----------------------------------------------------------------------------------

  _resize() {
    const w = this.host.clientWidth, h = this.host.clientHeight;
    if (!w || !h) return;
    this.renderer.setSize(w, h);
    const aspect = w / h;
    Object.assign(this.camera, { left: -H * aspect, right: H * aspect, top: H, bottom: -H });
    this.camera.updateProjectionMatrix();
    this.requestRender();
  }

  _sceneBox() {
    const box = this.stockBox.isEmpty() ? new THREE.Box3().setFromObject(this.partMesh) : this.stockBox.clone();
    if ((this.ws.view.display.fixtures || "solid") !== "hidden") for (const m of this.fixtureMeshes) box.union(new THREE.Box3().setFromObject(m));
    const b = this.toolpaths.info?.bounds;
    if (b && this.ws.view.display.paths !== false) box.union(new THREE.Box3(new THREE.Vector3(...b.min), new THREE.Vector3(...b.max)));
    return box;
  }

  view(name, box = this._sceneBox()) {
    const dirs = { iso: [1, -1.25, 1.1], top: [0, -0.0001, 1], front: [0, -1, 0.0001], right: [1, 0, 0.0001] };
    this._fit(box, new THREE.Vector3(...dirs[name]).normalize());
  }

  _fit(box, dir = this.camera.position.clone().sub(this.controls.target).normalize()) {
    const center = box.getCenter(new THREE.Vector3());
    const radius = Math.max(box.getSize(new THREE.Vector3()).length() / 2, 4);
    this.controls.target.copy(center);
    this.camera.position.copy(center).addScaledVector(dir, 2000);
    const aspect = this.host.clientWidth / Math.max(this.host.clientHeight, 1);
    this.camera.zoom = (H * Math.min(1, aspect)) / (radius * 1.12);
    this.camera.updateProjectionMatrix();
    this.controls.update();
    this.requestRender();
  }

  frame(e) {
    const ctx = this.ws.ctx;
    const box = new THREE.Box3();
    const addFeature = (id) => {
      const f = ctx.feature(id);
      if (!f || f.missing) return;
      for (const [x, y] of f.outline) box.expandByPoint(new THREE.Vector3(x, y, f.zTop)).expandByPoint(new THREE.Vector3(x, y, f.zBottom));
    };
    const addRegion = (id) => {
      const r = ctx.regions.get(id), s = r && ctx.regionSetup(r);
      if (!s) return;
      const d = regionDef(r);
      for (const p of d.points) box.expandByPoint(new THREE.Vector3(...toModel(s.frame, [p[0], p[1], d.top]))).expandByPoint(new THREE.Vector3(...toModel(s.frame, [p[0], p[1], d.floor])));
    };
    const t = e.target;
    if (t?.kind === "feature") addFeature(t.id);
    if (t?.kind === "region") addRegion(t.id);
    if (t?.kind === "fixture") for (const m of this.fixtureMeshes) if (m.userData.id === t.id) box.union(new THREE.Box3().setFromObject(m));
    if (t?.kind === "operation") { const op = ctx.operations.get(t.id); op?.featureIds.forEach(addFeature); op?.regionIds.forEach(addRegion); }
    for (const id of e.related?.featureIds || []) addFeature(id);
    for (const id of e.related?.regionIds || []) addRegion(id);
    if (e.anchor) box.expandByPoint(new THREE.Vector3(...e.anchor));
    if (box.isEmpty()) return;
    const size = box.getSize(new THREE.Vector3()).length();
    if (size < 30) box.expandByScalar((30 - size) / 2);
    this._fit(box);
  }

  requestRender() {
    if (this._raf) return;
    this._raf = requestAnimationFrame(() => {
      this._raf = null;
      this.renderer.render(this.scene, this.camera);
      this._overlay();
    });
  }
}

function disposeChildren(g) {
  for (const c of [...g.children]) {
    c.geometry?.dispose();
    c.material?.dispose();
    g.remove(c);
  }
}

const round = (v) => Math.round(v * 10) / 10;
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
