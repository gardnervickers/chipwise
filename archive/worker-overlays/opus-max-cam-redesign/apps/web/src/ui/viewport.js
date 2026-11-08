// The shared 3D view. Scene space is MODEL millimetres, Z up. Setup-frame objects (stock,
// fixtures, origin) are placed with the setup frame once: p_model = origin + Σ p_setup[i]·axis_i.
// Posted paths arrive already in model mm from buildAcceptedToolpathGeometry. Nothing here
// computes material removal: the stock drawn is the ORIGINAL stock box only.

const COLORS = {
  part: 0xc4ccd6, partEdge: 0x3d4652, stockFill: 0xd8c39d, stockEdge: 0xa88a5a,
  jaw: 0x6a737e, body: 0x535b65, rapid: 0xe0663f, accent: 0x2b6ce6, hover: 0x7aa5f0,
  cutter: 0xd3d9e0, flute: 0xa9b3be, holder: 0x3a424c, bad: 0xd92d20, warn: 0xdf9417, origin: [0xd64545, 0x2f9e57, 0x2b6ce6],
};

import { stockMesh } from "../model/stock.js";

export async function createViewport(host, { onPick = () => {}, onHover = () => {} } = {}) {
  const THREE = await import("three");
  const { OrbitControls } = await import("three/addons/controls/OrbitControls.js");

  const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, powerPreference: "high-performance" });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  renderer.setClearColor(0x000000, 0);
  host.appendChild(renderer.domElement);

  const scene = new THREE.Scene();
  const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, -10000, 10000);
  camera.up.set(0, 0, 1);
  const controls = new OrbitControls(camera, renderer.domElement);
  controls.enableDamping = false;
  controls.screenSpacePanning = true;
  controls.zoomToCursor = true;
  controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.PAN, RIGHT: THREE.MOUSE.PAN };

  // Physical light units: about π × the legacy intensities for a light, even scene.
  scene.add(new THREE.HemisphereLight(0xffffff, 0x8f99a5, 2.1));
  const key = new THREE.DirectionalLight(0xffffff, 2.2); key.position.set(160, -220, 300); scene.add(key);
  const fill = new THREE.DirectionalLight(0xffffff, 0.7); fill.position.set(-260, 160, 120); scene.add(fill);

  const groups = { part: new THREE.Group(), stock: new THREE.Group(), remaining: new THREE.Group(), diagnostic: new THREE.Group(), fixtures: new THREE.Group(), origin: new THREE.Group(),
    paths: new THREE.Group(), tool: new THREE.Group(), markers: new THREE.Group(), floor: new THREE.Group() };
  for (const group of Object.values(groups)) scene.add(group);

  let viewSize = 200;
  let frameBox = new THREE.Box3(new THREE.Vector3(-100, -100, -50), new THREE.Vector3(100, 100, 50));
  let needsRender = true;
  const request = () => { if (!needsRender) { needsRender = true; requestAnimationFrame(draw); } };
  function draw() { needsRender = false; renderer.render(scene, camera); }
  controls.addEventListener("change", request);

  function resize() {
    const w = Math.max(host.clientWidth, 1), h = Math.max(host.clientHeight, 1);
    renderer.setSize(w, h, false);
    const aspect = w / h;
    camera.left = -viewSize * aspect / 2; camera.right = viewSize * aspect / 2;
    camera.top = viewSize / 2; camera.bottom = -viewSize / 2;
    camera.updateProjectionMatrix();
    needsRender = true; draw();
  }
  new ResizeObserver(resize).observe(host);

  // ---- helpers
  const basis = (frame) => new THREE.Matrix4().makeBasis(new THREE.Vector3(...frame.xAxis), new THREE.Vector3(...frame.yAxis), new THREE.Vector3(...frame.zAxis));
  const setupMatrix = (frame) => basis(frame).setPosition(new THREE.Vector3(...frame.origin));
  const materials = new Map();
  const std = (color, extra = {}) => {
    const k = `${color}:${JSON.stringify(extra)}`;
    if (!materials.has(k)) materials.set(k, new THREE.MeshStandardMaterial({ color, roughness: 0.62, metalness: 0.12, ...extra }));
    return materials.get(k);
  };
  const disposeGroup = (group) => {
    for (const child of [...group.children]) {
      child.traverse((o) => { o.geometry?.dispose?.(); });
      group.remove(child);
    }
  };

  // ---- part (model mm) with per-face groups for feature emphasis
  let partMesh = null;
  let faceStarts = [];          // triangle start per face
  let faceFeature = new Map();  // face index -> durable feature id
  const partMaterials = [];
  const partMaterialIndex = new Map();
  const partMat = (color) => {
    if (!partMaterialIndex.has(color)) {
      partMaterialIndex.set(color, partMaterials.length);
      partMaterials.push(new THREE.MeshStandardMaterial({ color, roughness: 0.55, metalness: 0.18, polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1, side: THREE.DoubleSide }));
    }
    return partMaterialIndex.get(color);
  };

  function setFaceFeatures(map) { faceFeature = map ?? new Map(); }
  function setPart(mesh) {
    disposeGroup(groups.part);
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.Float32BufferAttribute(mesh.positions, 3));
    geometry.setIndex(Array.from(mesh.indices));
    geometry.computeVertexNormals();
    faceStarts = mesh.faces.map(([start]) => start);
    geometry.clearGroups();
    for (const [start, count] of mesh.faces) geometry.addGroup(start * 3, count * 3, partMat(COLORS.part));
    partMesh = new THREE.Mesh(geometry, partMaterials);
    partMesh.userData.pickable = "part";
    groups.part.add(partMesh);
    const edges = [];
    for (const line of mesh.edges ?? []) for (let i = 0; i + 5 < line.length; i += 3) edges.push(line[i], line[i + 1], line[i + 2], line[i + 3], line[i + 4], line[i + 5]);
    const edgeGeometry = new THREE.BufferGeometry();
    edgeGeometry.setAttribute("position", new THREE.Float32BufferAttribute(edges, 3));
    groups.part.add(new THREE.LineSegments(edgeGeometry, new THREE.LineBasicMaterial({ color: COLORS.partEdge, transparent: true, opacity: 0.55 })));
    request();
  }

  function faceOfTriangle(tri) {
    let lo = 0, hi = faceStarts.length - 1;
    while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (faceStarts[mid] <= tri) lo = mid; else hi = mid - 1; }
    return lo;
  }

  // ---- setup: stock, fixtures, origin (setup frame -> model)
  const stockFill = new THREE.MeshBasicMaterial({ color: COLORS.stockFill, transparent: true, opacity: 0.16, depthWrite: false });
  const stockEdge = new THREE.LineBasicMaterial({ color: COLORS.stockEdge, transparent: true, opacity: 0.75 });
  const fixtureObjects = new Map();
  function setSetup({ frame, stock, fixtures }) {
    disposeGroup(groups.stock); disposeGroup(groups.fixtures); disposeGroup(groups.origin); disposeGroup(groups.floor);
    fixtureObjects.clear();
    const toModel = setupMatrix(frame);
    frameBox = new THREE.Box3();
    if (stock) {
      const size = [0, 1, 2].map((k) => stock.max[k] - stock.min[k]);
      const center = [0, 1, 2].map((k) => (stock.max[k] + stock.min[k]) / 2);
      const box = new THREE.BoxGeometry(...size);
      const fillMesh = new THREE.Mesh(box, stockFill);
      fillMesh.renderOrder = 5;
      const edges = new THREE.LineSegments(new THREE.EdgesGeometry(box), stockEdge);
      for (const o of [fillMesh, edges]) { o.applyMatrix4(new THREE.Matrix4().makeTranslation(...center)); o.applyMatrix4(toModel); groups.stock.add(o); }
      frameBox.expandByObject(fillMesh);
    }
    for (const fixture of fixtures ?? []) {
      if (fixture.shape?.kind !== "box") continue;
      const mesh = new THREE.Mesh(new THREE.BoxGeometry(...fixture.shape.size), std(fixture.role === "jaw" ? COLORS.jaw : COLORS.body));
      const local = basis(fixture.frame).setPosition(new THREE.Vector3(...fixture.frame.origin));
      mesh.applyMatrix4(local); mesh.applyMatrix4(toModel);
      mesh.userData.pick = { kind: "setup", id: fixture.id };
      const edge = new THREE.LineSegments(new THREE.EdgesGeometry(mesh.geometry), new THREE.LineBasicMaterial({ color: 0x2b323b, transparent: true, opacity: 0.35 }));
      edge.applyMatrix4(local); edge.applyMatrix4(toModel);
      groups.fixtures.add(mesh, edge);
      fixtureObjects.set(fixture.id, { mesh, edge, role: fixture.role });
      frameBox.expandByObject(mesh);
    }
    // Work origin triad at the setup origin.
    const o = new THREE.Vector3(...frame.origin);
    [frame.xAxis, frame.yAxis, frame.zAxis].forEach((axis, i) => {
      const g = new THREE.BufferGeometry().setFromPoints([o, o.clone().add(new THREE.Vector3(...axis).multiplyScalar(14))]);
      const line = new THREE.Line(g, new THREE.LineBasicMaterial({ color: COLORS.origin[i], depthTest: false }));
      line.renderOrder = 20;
      groups.origin.add(line);
    });
    const dot = new THREE.Mesh(new THREE.SphereGeometry(1.1, 16, 12), new THREE.MeshBasicMaterial({ color: 0x131820, depthTest: false }));
    dot.position.copy(o); dot.renderOrder = 21; groups.origin.add(dot);
    // Faint floor grid under everything.
    if (!frameBox.isEmpty()) {
      const grid = new THREE.GridHelper(600, 60, 0xc9cfd7, 0xdde1e7);
      grid.rotation.x = Math.PI / 2;
      grid.position.set((frameBox.min.x + frameBox.max.x) / 2, (frameBox.min.y + frameBox.max.y) / 2, frameBox.min.z - 0.5);
      grid.material.transparent = true; grid.material.opacity = 0.55;
      groups.floor.add(grid);
    }
    request();
  }

  // ---- posted paths split at the playhead
  let paths = null;
  const pathMaterials = {
    feedDone: new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, opacity: 1 }),
    feedAhead: new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, opacity: 0.22, depthWrite: false }),
    rapidDone: new THREE.LineDashedMaterial({ color: COLORS.rapid, dashSize: 1.6, gapSize: 1.2, transparent: true, opacity: 0.8 }),
    rapidAhead: new THREE.LineDashedMaterial({ color: COLORS.rapid, dashSize: 1.6, gapSize: 1.2, transparent: true, opacity: 0.16, depthWrite: false }),
    partial: new THREE.LineBasicMaterial({ vertexColors: true }),
  };
  function subset(geometry, select) {
    const idx = [];
    const codes = geometry.moveCodes;
    for (let s = 0; s < codes.length; s++) if (select(codes[s])) idx.push(s);
    const positions = new Float32Array(idx.length * 6);
    const distances = new Float32Array(idx.length * 2);
    idx.forEach((s, j) => {
      positions.set(geometry.positions.subarray(s * 6, s * 6 + 6), j * 6);
      const p = geometry.positions;
      distances[j * 2 + 1] = Math.hypot(p[s * 6 + 3] - p[s * 6], p[s * 6 + 4] - p[s * 6 + 1], p[s * 6 + 5] - p[s * 6 + 2]);
    });
    const prefix = new Uint32Array(codes.length + 1);
    for (let s = 0, j = 0; s < codes.length; s++) { if (j < idx.length && idx[j] === s) j++; prefix[s + 1] = j; }
    const position = new THREE.BufferAttribute(positions, 3);
    const lineDistance = new THREE.BufferAttribute(distances, 1);
    return { idx, prefix, position, lineDistance };
  }
  function setPaths(geometry, hues) {
    disposeGroup(groups.paths);
    paths = null;
    if (!geometry || !geometry.moveCodes.length) { request(); return; }
    const feed = subset(geometry, (code) => code !== 0);
    const rapid = subset(geometry, (code) => code === 0);
    const color = new THREE.BufferAttribute(new Float32Array(feed.idx.length * 6), 3);
    const make = (sub, material, withColor) => {
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", sub.position);
      if (withColor) g.setAttribute("color", color);
      else g.setAttribute("lineDistance", sub.lineDistance);
      const obj = new THREE.LineSegments(g, material);
      obj.frustumCulled = false;
      groups.paths.add(obj);
      return obj;
    };
    const partialGeometry = new THREE.BufferGeometry();
    partialGeometry.setAttribute("position", new THREE.BufferAttribute(new Float32Array(6), 3));
    partialGeometry.setAttribute("color", new THREE.BufferAttribute(new Float32Array(6), 3));
    const partial = new THREE.LineSegments(partialGeometry, pathMaterials.partial);
    partial.frustumCulled = false;
    groups.paths.add(partial);
    paths = { geometry, feed, rapid, color, hues,
      feedDone: make(feed, pathMaterials.feedDone, true), feedAhead: make(feed, pathMaterials.feedAhead, true),
      rapidDone: make(rapid, pathMaterials.rapidDone, false), rapidAhead: make(rapid, pathMaterials.rapidAhead, false), partial };
    setProgress(geometry.moveCodes.length, null);
    recolor(null);
  }
  const tmp = new THREE.Color();
  const dimColor = new THREE.Color(0xb7bec7);
  function hueOf(opIndex) {
    const id = paths.geometry.operations[opIndex]?.id;
    return paths.hues.get(id) ?? 0x5b6b80;
  }
  // focusOps: Set of operation ids to keep in full colour (others dimmed), or null for all.
  function recolor(focusOps, strength = 0.62) {
    if (!paths) return;
    const { feed, color, geometry } = paths;
    const array = color.array;
    feed.idx.forEach((s, j) => {
      const opIndex = geometry.operationIndices[s];
      const id = geometry.operations[opIndex]?.id;
      tmp.set(hueOf(opIndex));
      if (focusOps && !focusOps.has(id)) tmp.lerp(dimColor, strength);
      array.set([tmp.r, tmp.g, tmp.b, tmp.r, tmp.g, tmp.b], j * 6);
    });
    color.needsUpdate = true;
    request();
  }
  function setProgress(done, pose) {
    if (!paths) return;
    const f = paths.feed.prefix[Math.min(done, paths.feed.prefix.length - 1)];
    const r = paths.rapid.prefix[Math.min(done, paths.rapid.prefix.length - 1)];
    paths.feedDone.geometry.setDrawRange(0, f * 2);
    paths.feedAhead.geometry.setDrawRange(f * 2, Infinity);
    paths.rapidDone.geometry.setDrawRange(0, r * 2);
    paths.rapidAhead.geometry.setDrawRange(r * 2, Infinity);
    const partial = pose?.partial;
    const pg = paths.partial.geometry;
    if (partial) {
      pg.attributes.position.array.set([...partial.from, ...partial.to]);
      const opIndex = paths.geometry.operationIndices[pose.segment];
      tmp.set(partial.rapid ? COLORS.rapid : hueOf(opIndex));
      pg.attributes.color.array.set([tmp.r, tmp.g, tmp.b, tmp.r, tmp.g, tmp.b]);
      pg.attributes.position.needsUpdate = true; pg.attributes.color.needsUpdate = true;
      pg.setDrawRange(0, 2);
    } else pg.setDrawRange(0, 0);
    request();
  }

  // ---- tool + holder at the posted tip (nominal assembly from the tool library)
  const toolCache = new Map();
  let toolObject = null;
  // Low metalness: without an environment map, metallic surfaces render nearly black.
  const cutterMat = std(COLORS.cutter, { metalness: 0.2, roughness: 0.38 });
  const fluteMat = std(COLORS.flute, { metalness: 0.2, roughness: 0.45 });
  const holderMat = std(COLORS.holder, { metalness: 0.35, roughness: 0.45 });
  function cylinder(radius, z0, z1, material, segments = 32) {
    const g = new THREE.CylinderGeometry(radius, radius, Math.max(z1 - z0, 0.01), segments);
    g.rotateX(Math.PI / 2); g.translate(0, 0, (z0 + z1) / 2);
    return new THREE.Mesh(g, material);
  }
  function buildTool(tool) {
    const group = new THREE.Group();
    const cutter = new THREE.Group(); const holder = new THREE.Group();
    const r = tool.diameter / 2;
    const stick = Number.isFinite(tool.stickout) ? tool.stickout : (tool.flute_length ?? 30) + 10;
    const flute = Math.min(Number.isFinite(tool.flute_length) ? tool.flute_length : stick, stick);
    let z = 0;
    if (tool.type === "drill") {
      const tip = r / Math.tan(((tool.point_angle ?? 118) * Math.PI) / 360);
      const cone = new THREE.ConeGeometry(r, tip, 32); cone.rotateX(-Math.PI / 2); cone.translate(0, 0, tip / 2);
      cutter.add(new THREE.Mesh(cone, fluteMat));
      z = tip;
    }
    cutter.add(cylinder(r, z, flute, fluteMat));
    const shank = (tool.shank_diameter ?? tool.diameter) / 2;
    if (stick > flute) cutter.add(cylinder(shank, flute, stick, cutterMat));
    const hr = (tool.holder_diameter ?? Math.max(tool.diameter * 2, 16)) / 2;
    const hl = tool.holder_length ?? 40;
    holder.add(cylinder(hr * 0.72, stick, stick + 6, holderMat));
    holder.add(cylinder(hr, stick + 6, stick + hl, holderMat));
    group.add(cutter, holder);
    group.userData = { cutter, holder };
    return group;
  }
  // The exact captured native assembly: cutter (shape, diameter, cutting length, shank), stickout
  // and holder sections measured from the tip along the tool axis. Nothing is guessed.
  function frustum(r0, r1, z0, z1, material) {
    const g = new THREE.CylinderGeometry(r1, r0, Math.max(z1 - z0, 0.01), 40);
    g.rotateX(Math.PI / 2); g.translate(0, 0, (z0 + z1) / 2);
    return new THREE.Mesh(g, material);
  }
  function buildNativeTool(assembly) {
    const group = new THREE.Group();
    const cutter = new THREE.Group(); const holder = new THREE.Group();
    const c = assembly.cutter ?? {};
    const r = c.diameter_mm / 2;
    const stick = assembly.stickout_mm;
    const flute = Math.min(Number.isFinite(c.cutting_length_mm) ? c.cutting_length_mm : stick, stick);
    let z = 0;
    if (c.shape?.kind === "drill" && Number.isFinite(c.shape.point_angle_rad)) {
      const tip = r / Math.tan(c.shape.point_angle_rad / 2);
      const cone = new THREE.ConeGeometry(r, tip, 32); cone.rotateX(-Math.PI / 2); cone.translate(0, 0, tip / 2);
      cutter.add(new THREE.Mesh(cone, fluteMat));
      z = tip;
    } else if (c.shape?.kind === "ball") {
      const sphere = new THREE.SphereGeometry(r, 32, 16, 0, Math.PI * 2, Math.PI / 2, Math.PI / 2); sphere.rotateX(-Math.PI / 2); sphere.translate(0, 0, r);
      cutter.add(new THREE.Mesh(sphere, fluteMat));
      z = r;
    }
    cutter.add(cylinder(r, z, flute, fluteMat));
    if (stick > flute) cutter.add(cylinder((c.shank_diameter_mm ?? c.diameter_mm) / 2, flute, stick, cutterMat));
    for (const h of assembly.holders ?? []) holder.add(frustum(h.radius_min_mm, h.radius_max_mm, h.z_min_mm, h.z_max_mm, holderMat));
    group.add(cutter, holder);
    group.userData = { cutter, holder };
    return group;
  }
  // Setup frame -> model: columns are the captured rotation rows, origin is originModel.
  const transformMatrix = (t) => new THREE.Matrix4().makeBasis(new THREE.Vector3(...t.rotation[0]), new THREE.Vector3(...t.rotation[1]), new THREE.Vector3(...t.rotation[2]))
    .setPosition(new THREE.Vector3(...t.originModel));
  let toolAxis = null;
  function setToolAxis(frame) { toolAxis = frame ? basis(frame) : null; }
  // pose.point is MODEL mm. A native pose carries its captured assembly and transform.
  function setPose(pose, tool, show = { tool: true, holder: true }, transform = null) {
    const native = Boolean(pose?.native && pose.assembly);
    if (!pose?.point || (!native && !tool)) { if (toolObject) toolObject.visible = false; request(); return; }
    const key = native ? `native:${JSON.stringify(pose.assembly)}` : `library:${tool.id}`;
    if (!toolCache.has(key)) toolCache.set(key, native ? buildNativeTool(pose.assembly) : buildTool(tool));
    const next = toolCache.get(key);
    if (toolObject !== next) { if (toolObject) groups.tool.remove(toolObject); toolObject = next; groups.tool.add(next); }
    toolObject.matrix.identity();
    toolObject.matrixAutoUpdate = false;
    if (native && transform) toolObject.matrix.copy(transformMatrix(transform).setPosition(0, 0, 0));
    else if (toolAxis) toolObject.matrix.copy(toolAxis);
    toolObject.matrix.setPosition(new THREE.Vector3(...pose.point));
    toolObject.matrixWorldNeedsUpdate = true;
    toolObject.userData.cutter.visible = show.tool;
    toolObject.userData.holder.visible = show.holder;
    toolObject.visible = show.tool || show.holder;
    request();
  }

  // ---- remaining stock: the native conservative height field (setup mm), placed once with the
  // archive's captured transform. Opaque to the lower bound, translucent band to the upper bound.
  const remainingSolid = new THREE.MeshStandardMaterial({ color: 0xc9b183, roughness: 0.7, metalness: 0.05, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: 2, polygonOffsetUnits: 2 });
  const remainingBand = new THREE.MeshStandardMaterial({ color: 0xd9c29a, roughness: 0.8, metalness: 0, transparent: true, opacity: 0.35, depthWrite: false, side: THREE.DoubleSide });
  let remainingInfo = null;
  function setRemainingStock(stock, transform) {
    disposeGroup(groups.remaining);
    remainingInfo = null;
    if (!stock || !transform) { request(); return null; }
    const mesh = stockMesh(stock);
    const matrix = transformMatrix(transform);
    for (const [positions, normals, material, order] of [[mesh.solid, mesh.solidNormals, remainingSolid, 1], [mesh.band, mesh.bandNormals, remainingBand, 6]]) {
      if (!positions.length) continue;
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(positions, 3));
      g.setAttribute("normal", new THREE.BufferAttribute(normals, 3));
      const object = new THREE.Mesh(g, material);
      object.applyMatrix4(matrix);
      object.renderOrder = order;
      groups.remaining.add(object);
    }
    remainingInfo = { solidColumns: mesh.solidColumns, bandColumns: mesh.bandColumns, emptyColumns: mesh.emptyColumns };
    request();
    return remainingInfo;
  }

  // ---- native diagnostic overlay: a rejected trial motion (MODEL mm points), its witnesses and
  // the trial tool pose, drawn apart from committed motion in a translucent warning colour.
  const diagnosticTool = new THREE.MeshStandardMaterial({ color: COLORS.bad, transparent: true, opacity: 0.32, depthWrite: false, roughness: 0.6 });
  function setDiagnostic(d) {
    disposeGroup(groups.diagnostic);
    if (!d) { request(); return; }
    const color = d.tone === "bad" ? COLORS.bad : COLORS.warn;
    if (d.curve?.length >= 2) {
      const g = new THREE.BufferGeometry().setFromPoints(d.curve.map((p) => new THREE.Vector3(...p)));
      const line = new THREE.Line(g, new THREE.LineDashedMaterial({ color, dashSize: 1.2, gapSize: 0.8, depthTest: false }));
      line.computeLineDistances(); line.renderOrder = 31;
      groups.diagnostic.add(line);
    }
    for (const p of d.witnesses ?? []) {
      const dot = new THREE.Mesh(new THREE.SphereGeometry(0.9, 16, 12), new THREE.MeshBasicMaterial({ color, depthTest: false }));
      dot.position.set(...p); dot.renderOrder = 32;
      groups.diagnostic.add(dot);
    }
    if (d.pose?.point && d.pose.assembly && d.transform) {
      const tool = buildNativeTool(d.pose.assembly);
      tool.traverse((o) => { if (o.isMesh) o.material = diagnosticTool; });
      tool.matrixAutoUpdate = false;
      tool.matrix.copy(transformMatrix(d.transform).setPosition(0, 0, 0)).setPosition(new THREE.Vector3(...d.pose.point));
      tool.matrixWorldNeedsUpdate = true;
      groups.diagnostic.add(tool);
    }
    request();
  }

  // ---- problem markers (rings at model points)
  function setMarkers(list) {
    disposeGroup(groups.markers);
    for (const m of list ?? []) {
      const ring = new THREE.Mesh(new THREE.TorusGeometry(m.radius ?? 4, 0.45, 10, 48), new THREE.MeshBasicMaterial({ color: m.tone === "bad" ? COLORS.bad : COLORS.warn, depthTest: false }));
      ring.position.set(...m.point); ring.renderOrder = 30;
      groups.markers.add(ring);
    }
    request();
  }

  // ---- emphasis: workspace, selection, hover, layers
  function setEmphasis({ faceColors = new Map(), layers = {}, fixtureMode = "solid", selectedFixture = null, hoverFixture = null } = {}) {
    if (partMesh) {
      partMesh.geometry.groups.forEach((group, face) => { group.materialIndex = partMat(faceColors.get(face) ?? COLORS.part); });
    }
    groups.part.visible = layers.part !== false;
    // Original stock: a translucent box, or only its outline while remaining stock is drawn.
    groups.stock.visible = layers.original !== false;
    const outline = layers.remaining === true && groups.remaining.children.length > 0;
    for (const child of groups.stock.children) if (child.isMesh) child.visible = !outline;
    groups.remaining.visible = layers.remaining === true;
    groups.fixtures.visible = layers.fixtures !== false;
    for (const [id, { mesh, edge, role }] of fixtureObjects) {
      const base = role === "jaw" ? COLORS.jaw : COLORS.body;
      const color = id === selectedFixture ? COLORS.accent : id === hoverFixture ? COLORS.hover : base;
      const ghost = fixtureMode === "ghost";
      mesh.material = std(color, ghost ? { transparent: true, opacity: 0.22, depthWrite: false } : {});
      edge.material.opacity = ghost ? 0.25 : 0.35;
    }
    if (paths) {
      paths.feedDone.visible = layers.feed !== false;
      paths.feedAhead.visible = layers.feed !== false && layers.upcoming !== false;
      paths.rapidDone.visible = layers.rapid !== false;
      paths.rapidAhead.visible = layers.rapid !== false && layers.upcoming !== false;
      paths.partial.visible = layers.feed !== false || layers.rapid !== false;
    }
    groups.paths.visible = layers.paths !== false;
    request();
  }

  // ---- camera
  // camera.up stays +Z (OrbitControls caches it); top view tilts a hair so +Y reads upward.
  const VIEWS = { iso: [1, -1.15, 0.95], top: [0, -0.0015, 1], front: [0, -1, 0], right: [1, 0, 0] };
  function view(name = "iso") {
    const box = frameBox.isEmpty() ? new THREE.Box3(new THREE.Vector3(-60, -60, -30), new THREE.Vector3(60, 60, 30)) : frameBox;
    const center = box.getCenter(new THREE.Vector3());
    const size = box.getSize(new THREE.Vector3());
    const dir = new THREE.Vector3(...VIEWS[name] ?? VIEWS.iso).normalize();
    camera.position.copy(center).addScaledVector(dir, 600);
    controls.target.copy(center);
    camera.lookAt(center);
    camera.updateMatrixWorld();
    // Fit the box's projected extent.
    const inv = camera.matrixWorldInverse;
    const pts = [];
    for (const x of [box.min.x, box.max.x]) for (const y of [box.min.y, box.max.y]) for (const z of [box.min.z, box.max.z]) pts.push(new THREE.Vector3(x, y, z).applyMatrix4(inv));
    const w = Math.max(...pts.map((p) => p.x)) - Math.min(...pts.map((p) => p.x));
    const h = Math.max(...pts.map((p) => p.y)) - Math.min(...pts.map((p) => p.y));
    const aspect = Math.max(host.clientWidth, 1) / Math.max(host.clientHeight, 1);
    viewSize = Math.max(h, w / aspect) * 1.18 + 1e-6;
    camera.zoom = 1;
    controls.update();
    resize();
    void size;
  }
  // Pan (keeping the view direction) so `point` is centred, and zoom in at least to `scale`.
  function focus(point, scale = 0.45) {
    const delta = new THREE.Vector3(...point).sub(controls.target);
    camera.position.add(delta);
    controls.target.add(delta);
    camera.zoom = Math.max(camera.zoom, 1 / scale);
    camera.updateProjectionMatrix();
    controls.update();
    request();
  }

  // ---- picking
  const raycaster = new THREE.Raycaster();
  const ndc = new THREE.Vector2();
  function pick(event) {
    const rect = renderer.domElement.getBoundingClientRect();
    ndc.set(((event.clientX - rect.left) / rect.width) * 2 - 1, -((event.clientY - rect.top) / rect.height) * 2 + 1);
    raycaster.setFromCamera(ndc, camera);
    const targets = [];
    if (groups.part.visible && partMesh) targets.push(partMesh);
    if (groups.fixtures.visible) for (const { mesh } of fixtureObjects.values()) targets.push(mesh);
    const hit = raycaster.intersectObjects(targets, false)[0];
    if (!hit) return null;
    if (hit.object === partMesh) {
      const face = faceOfTriangle(hit.faceIndex);
      const featureId = faceFeature.get(face);
      return featureId ? { kind: "feature", id: featureId, face } : { kind: "part", id: "part", face };
    }
    return hit.object.userData.pick ?? null;
  }
  let down = null;
  const canvas = renderer.domElement;
  canvas.addEventListener("pointerdown", (e) => { down = { x: e.clientX, y: e.clientY }; });
  canvas.addEventListener("pointerup", (e) => {
    if (!down || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4) { down = null; return; }
    down = null;
    onPick(pick(e), e);
  });
  let hoverFrame = 0;
  canvas.addEventListener("pointermove", (e) => {
    if (e.buttons) return;
    if (hoverFrame) return;
    hoverFrame = requestAnimationFrame(() => { hoverFrame = 0; onHover(pick(e), e); });
  });
  canvas.addEventListener("pointerleave", () => onHover(null));

  return { setPart, setFaceFeatures, setSetup, setPaths, recolor, setProgress, setPose, setToolAxis, setMarkers, setEmphasis, setRemainingStock, setDiagnostic, view, focus, resize, request, colors: COLORS };
}
