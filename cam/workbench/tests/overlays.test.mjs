// The viewport tells kept, draft and offered geometry apart: faces and
// lines each take their own look, a face in several lists takes the most
// current, an offered line is dashed evenly on screen, and nothing drawn
// outlives the call that replaces it.
import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';

import { LOOKS, LineOverlay, faceLooks, measureDashes } from '../view/overlays.js';
import { Viewport } from '../view/viewport.js';

const hex = (material) => material.uniforms.color.value.getHex();
const bands = (overlay) => overlay.group.children.filter((c) => c.isMesh && c.material.depthFunc !== THREE.GreaterDepth);
const behind = (overlay) => overlay.group.children.filter((c) => c.isMesh && c.material.depthFunc === THREE.GreaterDepth);

test('a face in several lists takes the last of working, hover, saved, draft', () => {
  const looks = faceLooks({working:[1, 2, 3, 4], hover:[2, 3, 4], saved:[3, 4], draft:[4, 9]});
  assert.deepEqual(Object.fromEntries(looks), {1:'working', 2:'hover', 3:'saved', 4:'draft', 9:'draft'});
  assert.equal(faceLooks({}).size, 0);
});

test('each kind of line has its colour, a faint hidden twin and its place in the draw order', () => {
  const overlay = new LineOverlay();
  const seg = (y) => [[0, y, 0], [10, y, 0], [10, y + 5, 0]];
  overlay.set({saved:[seg(0), seg(20)], stock:[seg(25)], limit:[seg(30)], draft:[seg(40)], proposed:[seg(60)]});
  const shown = bands(overlay), hidden = behind(overlay);
  assert.equal(shown.length, 6);
  assert.equal(hidden.length, 6);
  assert.deepEqual(shown.map((m) => hex(m.material)), [LOOKS.saved, LOOKS.saved, LOOKS.stock, LOOKS.limit, LOOKS.draft, LOOKS.proposed]);
  assert.equal(new Set(Object.values(LOOKS)).size, Object.keys(LOOKS).length);
  // Each hidden twin shares its band's geometry and colour, drawn fainter and first.
  for (const [i, m] of hidden.entries()) {
    assert.equal(m.geometry, shown[i].geometry);
    assert.equal(hex(m.material), hex(shown[i].material));
    assert.ok(m.material.uniforms.alpha.value < shown[i].material.uniforms.alpha.value);
    assert.ok(m.renderOrder < Math.min(...shown.map((s) => s.renderOrder)));
  }
  assert.deepEqual(shown.map((m) => m.renderOrder), [1, 1, 3, 4, 5, 6]);
  // Only the offered line is dashed, in sight and hidden alike.
  assert.equal(overlay.group.children.filter((m) => m.material.defines.DASHED != null).length, 2);
  assert.ok(shown.at(-1).onBeforeRender !== THREE.Object3D.prototype.onBeforeRender);
});

test('a point is no line, and a call without a kind draws none of it', () => {
  const overlay = new LineOverlay();
  overlay.set({draft:[[[1, 2, 3]], []], proposed:[[[0, 0, 0], [1, 0, 0]]]});
  assert.deepEqual(bands(overlay).map((m) => hex(m.material)), [LOOKS.proposed]);
  overlay.set();
  assert.equal(overlay.group.children.length, 0);
});

test('replacing or clearing lines frees their geometry and keeps the materials', () => {
  const overlay = new LineOverlay();
  const freed = new Set();
  let materialsFreed = 0;
  for (const {shown, hidden} of Object.values(overlay.materials)) for (const m of [shown, hidden]) m.addEventListener('dispose', () => materialsFreed++);
  overlay.set({saved:[[[0, 0, 0], [1, 0, 0]]], draft:[[[0, 1, 0], [1, 1, 0]]], proposed:[[[0, 2, 0], [1, 2, 0]], [[0, 3, 0], [1, 3, 0]]]});
  const geometries = new Set(overlay.group.children.map((m) => m.geometry));
  assert.equal(geometries.size, 4);
  for (const g of geometries) g.addEventListener('dispose', () => freed.add(g));
  overlay.group.add(new THREE.Sprite());
  overlay.set({saved:[[[0, 0, 0], [2, 0, 0]]]});
  assert.equal(freed.size, 4);
  assert.equal(overlay.group.children.length, 2);
  overlay.clear();
  assert.equal(overlay.group.children.length, 0);
  assert.equal(materialsFreed, 0);
});

test('a resize reaches every kind of line, shown and hidden', () => {
  const overlay = new LineOverlay();
  overlay.resize(1000, 640);
  for (const {shown, hidden} of Object.values(overlay.materials)) for (const m of [shown, hidden]) assert.deepEqual(m.uniforms.size.value.toArray(), [500, 320]);
});

// Every band corner's `along` value, in corner order.
const along = (mesh) => [...mesh.geometry.attributes.along.array].map((v) => Math.round(v*100)/100);

test('dashes are measured in screen pixels along the whole polyline', () => {
  // Orthographic, 200 × 150 units across an 800 × 600 canvas: 4 px per unit.
  const camera = new THREE.OrthographicCamera(-100, 100, 75, -75, .1, 100);
  camera.position.set(0, 0, 50);
  camera.updateMatrixWorld();
  const overlay = new LineOverlay();
  overlay.resize(800, 600);
  overlay.set({proposed:[[[0, 0, 0], [50, 0, 0], [50, 30, 0]]]});
  const [line] = bands(overlay);
  line.updateMatrixWorld();
  measureDashes(line, camera, overlay.materials.proposed.shown.uniforms.size.value);
  assert.deepEqual(along(line), [0, 0, 200, 200, 200, 200, 320, 320]);
  // The work frame's transform is the band's: the same polyline twice the size is twice as long on screen.
  const parent = new THREE.Group();
  parent.scale.setScalar(2);
  parent.add(overlay.group);
  parent.updateMatrixWorld();
  line.onBeforeRender(null, null, camera);
  assert.deepEqual(along(line), [0, 0, 400, 400, 400, 400, 640, 640]);
});

test('under perspective a receding segment is shorter on screen than an equal one across it', () => {
  // 90° vertical field on a square 600 × 600 canvas: (x, y, -d) lands at (x/d, y/d) in NDC, 300 px per NDC unit.
  const camera = new THREE.PerspectiveCamera(90, 1, .1, 100);
  camera.updateMatrixWorld();
  const overlay = new LineOverlay();
  overlay.resize(600, 600);
  overlay.set({proposed:[[[0, 0, -10], [10, 0, -10], [10, 0, -20]]]});
  const [line] = bands(overlay), [hidden] = behind(overlay);
  line.updateMatrixWorld();
  // Measured before whichever of the pair is drawn first.
  hidden.onBeforeRender(null, null, camera);
  assert.deepEqual(along(line), [0, 0, 300, 300, 300, 300, 450, 450]);
});

// A viewport without a renderer: enough of its state to place setups and
// light faces, as the constructor makes it.
function bareViewport() {
  const view = Object.create(Viewport.prototype);
  const look = (color) => new THREE.MeshBasicMaterial({color});
  Object.assign(view, {
    work:new THREE.Group(), fixtures:new THREE.Group(), tool:new THREE.Group(), setups:new Map(), active:null,
    layers:{stock:true, paths:true, fixtures:true}, working:[], lit:[[], [], []], litMeshes:[],
    highlight:look(LOOKS.saved), marker:new THREE.Object3D(), lineOverlay:new LineOverlay(),
  });
  view.work.matrixAutoUpdate = view.fixtures.matrixAutoUpdate = false;
  view.lines = view.lineOverlay.group;
  view.faceLook = {saved:view.highlight, hover:look(0x111111), draft:look(LOOKS.draft), working:look(0x222222)};
  return view;
}

test('virtual patches use the setup frame, hide in playback and dispose on setup removal', () => {
  const view = bareViewport();
  const s = view.setup('indexed');
  const frame = {originModel:[1, 2, 3], rotation:[[0, -1, 0], [1, 0, 0], [0, 0, 1]]};
  const mesh = {vertices:[[2, 3, 4], [3, 3, 4], [2, 4, 5]], triangles:[[2, 0, 1]]};
  view.setSurfacePatches('indexed', frame, mesh);
  const patches = view.surfacePatches;
  s.group.updateMatrixWorld();
  const point = new THREE.Vector3().fromBufferAttribute(patches.geometry.attributes.position, 0);
  point.applyMatrix4(patches.matrixWorld);
  assert.ok(point.distanceTo(new THREE.Vector3(-1, 1, 1)) < 1e-8);
  assert.deepEqual([...patches.geometry.index.array], [2, 0, 1]);
  assert.equal(patches.parent, s.group);
  assert.ok(patches.material.depthTest);
  assert.equal(patches.material.depthWrite, false);
  view.setLive(true);
  assert.equal(patches.visible, false);
  view.setLive(false);
  assert.equal(patches.visible, true);
  let freed = 0;
  for (const resource of [patches.geometry, patches.material]) resource.addEventListener('dispose', () => freed++);
  view.clearSetups();
  assert.equal(patches.parent, null);
  assert.equal(view.surfacePatches, null);
  assert.equal(freed, 2);
});

// Loads a part of three triangles, faces 7, 8 and 9, into a setup, as the
// server's mesh would arrive.
async function withPart(view, id) {
  const s = view.setup(id);
  s.frame = {};
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute([0,0,0, 1,0,0, 0,1,0, 1,0,0, 1,1,0, 0,1,0, 0,0,1, 1,0,1, 0,1,1], 3));
  geometry.userData.faceIds = [7, 8, 9];
  const scene = new THREE.Group();
  scene.add(new THREE.Mesh(geometry));
  view.loadMesh = async () => scene;
  await view.setPart(id, null);
  return s;
}

const lit = (s) => Object.fromEntries([...s.faces].filter(([, f]) => f.mesh?.visible).map(([id, f]) => [id, f.mesh.material]));

test('draft faces are orange over saved and hover; a call without them clears them', async () => {
  const view = bareViewport();
  const s = await withPart(view, 'a');
  view.activate('a', false);
  view.setHighlight([7, 8], [9], [8]);
  assert.deepEqual(lit(s), {7:view.faceLook.saved, 8:view.faceLook.draft, 9:view.faceLook.hover});
  // Existing two-list callers keep their meaning and drop the draft.
  view.setHighlight([7], [8]);
  assert.deepEqual(lit(s), {7:view.faceLook.saved, 8:view.faceLook.hover});
  view.setHighlight();
  assert.deepEqual(lit(s), {});
});

test('lit faces follow the setup in view and a part loaded again', async () => {
  const view = bareViewport();
  const a = await withPart(view, 'a'), b = await withPart(view, 'b');
  view.activate('a', false);
  view.setHighlight([7], [], [9]);
  view.activate('b', false);
  assert.deepEqual(lit(a), {});
  assert.deepEqual(lit(b), {7:view.faceLook.saved, 9:view.faceLook.draft});
  // A part loaded again has new face meshes; the faces stay lit on them,
  // and the old meshes leave the setup.
  const old = new Set([...b.faces.values()].map((f) => f.mesh).filter(Boolean));
  await withPart(view, 'b');
  assert.deepEqual(lit(b), {7:view.faceLook.saved, 9:view.faceLook.draft});
  assert.ok(view.litMeshes.every((m) => !old.has(m) && m.parent === b.group));
  assert.ok([...old].every((m) => m.parent === null));
  // Another setup's part loaded again lights nothing there.
  await withPart(view, 'a');
  assert.deepEqual(lit(a), {});
});

test('setLines keeps its saved-lines meaning and adds draft and proposed', () => {
  const view = bareViewport();
  const seg = [[0, 0, 0], [5, 0, 0]];
  view.setLines([seg]);
  assert.deepEqual(bands(view.lineOverlay).map((m) => hex(m.material)), [LOOKS.saved]);
  view.setLines([seg], [], [seg, seg], [seg]);
  assert.deepEqual(bands(view.lineOverlay).map((m) => hex(m.material)), [LOOKS.saved, LOOKS.draft, LOOKS.draft, LOOKS.proposed]);
  view.setLines();
  assert.equal(view.lines.children.length, 0);
});

test('a refusal marker follows its setup without stealing face picks or masking an explicit mark', async () => {
  const view = bareViewport();
  await withPart(view, 'a');
  await withPart(view, 'b');
  view.activate('a', false);
  view.camera = new THREE.PerspectiveCamera(90,1,.1,100);
  view.canvas = {getBoundingClientRect:() => ({top:0,left:0,width:400,height:400})};
  view.setEditing(true, {setup:'a',xyz:[0,0,-10]});
  assert.equal(view.marker.visible, true);
  assert.equal(view.markAt(200,200), false);
  view.setMarker([0,0,-20]);
  assert.equal(view.markAt(200,200), true);
  assert.equal(view.marker.position.z, -20);
  view.setMarker(null);
  assert.equal(view.marker.position.z, -10);
  view.activate('b',false);
  assert.equal(view.marker.visible, false);
  view.activate('a',false);
  assert.equal(view.marker.visible, true);
  view.setEditing(true);
  assert.equal(view.marker.visible, false);
});

test('the rejected motion shows the checked cutter and only reported clearance evidence', async () => {
  const view = bareViewport();
  await withPart(view, 'a');
  await withPart(view, 'b');
  view.activate('a', false);
  const tip = [2, 6, -2], axis = [0, -1, 0], points = [[2, -4, -2], tip], contact = [2, 5, -1];
  const revolved = {profile:{segments:[{kind:'line', start:{r:2,z:0}, end:{r:2,z:10}}]}, components:['cutter']};
  const attempt = {tip, axis, points, revolved};
  const mark = {setup:'a', xyz:tip, attempt, contact};
  view.setEditing(true, mark);
  const overlay = view.entryAttempt;
  assert.equal(overlay.parent, view.work);
  const [trace, cutter, witness] = overlay.children;
  assert.deepEqual(Array.from(trace.geometry.attributes.position.array), points.flat());
  assert.equal(trace.material.isLineDashedMaterial, true);
  assert.deepEqual(cutter.position.toArray(), tip);
  assert.ok(new THREE.Vector3(0,0,1).applyQuaternion(cutter.quaternion).distanceTo(new THREE.Vector3(...axis)) < 1e-12);
  assert.deepEqual(witness.position.toArray(), contact);
  view.setEditing(true, structuredClone(mark));
  assert.equal(view.entryAttempt, overlay);
  view.setMarker([0,0,1]);
  assert.equal(view.entryAttempt, null);
  assert.equal(overlay.parent, null);
  view.setMarker(null);
  assert.ok(view.entryAttempt);
  view.activate('b', false);
  assert.equal(view.entryAttempt, null);
  view.activate('a', false);
  view.setEditing(true, {setup:'a', xyz:tip, attempt:{tip, axis, revolved}});
  assert.equal(view.entryAttempt.children.length, 1);
  assert.ok(view.entryAttempt.children[0].isGroup);
  view.setEditing(true, {setup:'a', xyz:tip});
  assert.equal(view.entryAttempt, null);
  assert.equal(view.marker.visible, true);
});

test('the From part arrow points in from the holder side and follows a flip', () => {
  const view = bareViewport();
  const tip = [2,6,-2];
  for (const y of [-1, 1]) {
    view.setPickedDirection({tip, axis:[0,y,0]});
    const [head, stem] = view.pickDirection.children;
    assert.ok((stem.position.y - tip[1]) * y > 0);
    assert.ok(new THREE.Vector3(0,1,0).applyQuaternion(head.quaternion).distanceTo(new THREE.Vector3(0,-y,0)) < 1e-12);
  }
  view.setPickedDirection(null);
  assert.equal(view.pickDirection, null);
});

test('an authored axis never obscures stock inspection or paused playback', () => {
  const view = bareViewport();
  view.revealed = true;
  view.setPickedDirection({tip:[1,2,3], axis:[1,0,0]});
  assert.equal(view.pickDirection.visible, true);
  view.reveal();
  assert.equal(view.pickDirection.visible, false);
  // A late axis response, or following a different operation while scrubbing.
  view.setPickedDirection({tip:[4,5,6], axis:[0,0,-1]});
  assert.equal(view.pickDirection.visible, false);
  view.emphasize();
  assert.equal(view.pickDirection.visible, true);
});

test('snapshot refresh retains identical overlays and replaces changed geometry', () => {
  const view = Object.create(Viewport.prototype);
  view.layers = {guides:false};
  view.snaps = new THREE.Group();
  view.planes = new THREE.Group();
  const setup = {id:'top', radius:60, group:new THREE.Group()};
  view.setups = new Map([[setup.id,setup]]);
  const update = z => {
    view.placeOrigin(setup);
    view.setSnaps([], null, [{box:{min:[0,0,0], max:[20,20,z]}, ref:'stock'}]);
    view.setPlanes([{corners:[[0,0,z],[20,0,z],[20,20,z],[0,20,z]], color:0xffffff}]);
    return [setup.origin, view.snaps.children[0], view.planes.children[0]];
  };
  const initial = update(10);
  assert.equal(initial[0].visible,false);
  view.pinned = setup.id;
  assert.equal(initial[0].visible,true);
  view.pinned = null;
  assert.equal(initial[0].visible,false);
  view.layers.guides = true;
  view.syncOrigin(setup);
  assert.equal(initial[0].visible,true);
  update(10).forEach((mesh, i) => assert.equal(mesh, initial[i]));
  setup.radius = 100;
  update(12).forEach((mesh, i) => assert.notEqual(mesh, initial[i]));
  view.setSnaps();
  view.setPlanes();
  assert.equal(view.snaps.children.length + view.planes.children.length, 0);
});

test('model outlines batch STEP strips in work coordinates, stay out of face picking and clear on replacement', async () => {
  const view = bareViewport();
  view.layers.edges = true;
  view.partMaterial = new THREE.MeshBasicMaterial();
  const scene = new THREE.Group();
  const strip = (...points) => new THREE.Line(new THREE.BufferGeometry().setFromPoints(points.map(p=>new THREE.Vector3(...p))));
  const a = strip([0,0,0],[1,0,0],[1,1,0]);
  const b = strip([-1,1,0],[-2,2,0]);
  a.position.x = 3;
  scene.position.z = 2;
  scene.add(new THREE.Mesh(new THREE.PlaneGeometry(4,4)),a,b);
  view.loadMesh = async () => scene;
  await view.setPart('top',null);
  const s = view.setup('top');
  const edges = s.edges;
  assert.equal(edges.isLineSegments,true);
  assert.deepEqual([...edges.geometry.attributes.position.array],[3,0,2,4,0,2, 4,0,2,4,1,2, -1,1,2,-2,2,2]);
  assert.ok(edges.material.depthTest && !edges.material.depthWrite && edges.renderOrder < 2);
  const hits = new THREE.Raycaster(new THREE.Vector3(-1,1,4),new THREE.Vector3(0,0,-1)).intersectObjects(s.part.children,false);
  assert.ok(hits.length && hits.every(hit => hit.object.isMesh));
  view.setLayer('edges',false);
  assert.equal(edges.visible,false);
  let freed = 0;
  for (const r of [edges.geometry, edges.material]) r.addEventListener('dispose',()=>freed++);
  view.loadMesh = async () => new THREE.Group();
  await view.setPart('top',null);
  assert.equal(freed,2);
  assert.equal(s.edges,null);
});

test('a slow moving view recovers full resolution once, only after the last frame settles', t => {
  const previous = Object.getOwnPropertyDescriptor(globalThis,'devicePixelRatio');
  Object.defineProperty(globalThis,'devicePixelRatio',{value:2, configurable:true});
  t.after(()=>{
    if (previous) Object.defineProperty(globalThis,'devicePixelRatio',previous);
    else delete globalThis.devicePixelRatio;
  });
  const view = bareViewport();
  let ratio = 2, resizes = 0;
  view.renderer = {getPixelRatio:()=>ratio, setPixelRatio:value=>{ ratio=value; }};
  view.resize = () => { resizes++; view.dirty(); };
  view.adaptQuality(150,150);
  view.adaptQuality(180,330);
  assert.ok(ratio < 2);
  view.refineStill(900);
  assert.equal(resizes,1,'no interruption while another frame is due');
  view.need = false;
  view.adaptQuality(20,920);
  view.refineStill(950);
  assert.equal(resizes,1);
  view.refineStill(1600);
  assert.equal(ratio,2);
  assert.equal(view.need,true);
  view.need = false;
  view.adaptQuality(200,1800);
  view.refineStill(3000);
  assert.equal(resizes,2);
});

test('retiring a timeline removes the obsolete stock from the scene', () => {
  const view = Object.create(Viewport.prototype);
  let disposed = 0;
  const setup = {volume:{dispose() { disposed++; }}};
  view.setup = () => setup;
  view.setTimeline('top', {});
  assert.equal(disposed, 0);
  view.setTimeline('top', null);
  view.setTimeline('top', null);
  assert.equal(disposed, 1);
  assert.equal(setup.volume, null);
  assert.ok(view.need);
});

test('omitted cut dots follow only their setup and stay out of playback and collision stops', async () => {
  const view = bareViewport();
  await withPart(view, 'a');
  await withPart(view, 'b');
  view.activate('a', false);
  const points = [[1, 2, 3], [2, 4, 6], [12, 3, 1]];
  const causes = [{points, color:'#efac33'}, {points:[[4, 7, 5]], color:'#abcdef'}];
  view.setCutGaps('a', causes);
  const gaps = view.cutGaps;
  assert.equal(gaps.parent, view.setups.get('a').group);
  assert.equal(gaps.children.length, 2);
  const [dots, other] = gaps.children;
  assert.equal(dots.isPoints, true);
  assert.equal(dots.material.depthTest, false);
  assert.deepEqual(Array.from(dots.geometry.attributes.position.array), points.flat());
  assert.notEqual(dots.material.color.getHex(), other.material.color.getHex());
  assert.equal(view.setups.get('a').errors?.children?.length ?? 0, 0);
  view.activate('b', false);
  assert.equal(gaps.parent.visible, false);
  view.activate('a', false);
  view.reveal();
  assert.equal(gaps.visible, false);
  view.emphasize();
  assert.equal(gaps.visible, true);
  view.setCutGaps('b', causes);
  assert.equal(gaps.parent, null);
  view.setCutGaps(null);
  assert.equal(view.cutGaps, null);
});

test('an upright boundary is filled around its island and cleared on the next pick', () => {
  const view = bareViewport();
  const square = r => [[0,-r,-r],[0,r,-r],[0,r,r],[0,-r,r]];
  view.setLines([], [], [], [], [{outer:square(5), holes:[square(2).reverse()]}], [square(5).slice(2)]);
  const mesh = view.lines.children.find(child => child.material === view.lineOverlay.fill);
  const vertices = mesh.geometry.getAttribute('position');
  const index = mesh.geometry.index.array;
  let area = 0;
  const at = i => new THREE.Vector3().fromBufferAttribute(vertices, index[i]);
  for (let i = 0; i < index.length; i += 3) area += new THREE.Triangle(at(i), at(i+1), at(i+2)).getArea();
  assert.equal(area, 84);
  assert.equal(behind(view.lineOverlay).length, 1);
  view.setLines();
  assert.equal(view.lines.children.length, 0);
});
