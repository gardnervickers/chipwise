// Actual pinned native/WASM qualification, independent of importer admission.
// CHIPWISE_SPECIFY_ARTIFACT points directly at build-specify.py's artifact dir.
// Optional CHIPWISE_SPECIFY_REFERENCE points at the held old JS/WASM dir.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../', import.meta.url));
const dir = path.resolve(process.env.CHIPWISE_SPECIFY_ARTIFACT ?? 'missing-artifact');
const hash = (v) => createHash('sha256').update(v).digest('hex');
const manifest = JSON.parse(await readFile(path.join(dir, 'artifact-manifest.json')));
const wasm = await readFile(path.join(dir, 'specify_core_wasm_bg.wasm'));
const bindings = await readFile(path.join(dir, 'specify_core_wasm.js'));
assert.equal(hash(wasm), manifest.files['specify_core_wasm_bg.wasm']);
assert.equal(hash(bindings), manifest.files['specify_core_wasm.js']);
assert.equal(manifest.policy, 'uniform-file-units-v1');
const native = await import(pathToFileURL(path.join(dir, 'specify_core_wasm.js')));
native.initSync({ module: wasm });
const read = (relative) => readFile(path.join(root, relative));
const fixture = (name) => read(`tests/fixtures/step-units/${name}`);
const report = { artifact: dir, manifestSha256: hash(await readFile(path.join(dir, 'artifact-manifest.json'))),
  wasmSha256: hash(wasm), bindingsSha256: hash(bindings), sourceCohortSha256: manifest.sourceCohortSha256,
  admitted: [], refused: [], baseline: [] };
function close(a, b, label = 'numeric geometry', tolerance = 1e-8) {
  if (typeof a === 'number' && typeof b === 'number') assert(Math.abs(a - b) <= tolerance * Math.max(1, Math.abs(a), Math.abs(b)), `${label}: ${a} != ${b}`);
  else if (Array.isArray(a) && Array.isArray(b)) { assert.equal(a.length, b.length, label); a.forEach((v, i) => close(v, b[i], `${label}[${i}]`, tolerance)); }
  else assert.deepEqual(a, b, label);
}
function snap(module, name, bytes, part = 0) {
  const engine = module.IntentEngine.openPart(name, bytes, part);
  try { return JSON.parse(engine.snapshot()); } finally { engine.free(); }
}
function admitted(name, bytes, part = 0, factor = 1) {
  const parts = JSON.parse(native.IntentEngine.parts(name, bytes)); assert(parts.some((p) => p.part === part));
  const s = snap(native, name, bytes, part);
  const u = s.provenance.unit_normalization;
  assert.deepEqual(s.analysis.binding, s.mesh.binding);
  assert.equal(s.analysis.binding.source_sha256, hash(bytes)); assert.equal(s.analysis.binding.part, part);
  assert.equal(s.provenance.source_sha256, hash(bytes)); assert.equal(s.provenance.part, part);
  assert.equal(u.policy, 'uniform-file-units-v1'); assert.equal(u.status, 'resolved');
  assert.equal(u.source_sha256, hash(bytes)); assert.equal(u.part, part);
  assert.equal(u.output_length_unit, 'mm'); assert.equal(u.factor_to_mm, factor);
  assert.equal(u.plane_angle_unit, 'radian'); assert.equal(u.factor_to_radians, 1);
  assert.equal(u.scope, 'all-global-and-representation-contexts');
  assert(u.context_ids.includes(u.global_context_id)); assert.equal(new Set(u.context_ids).size, u.context_ids.length);
  for (const id of u.context_ids) assert(Number.isSafeInteger(id) && id > 0);
  report.admitted.push({ name, part, sourceSha256: hash(bytes), factorToMm: factor, contextCount: u.context_ids.length,
    globalContextId: u.global_context_id, bbox: s.mesh.bbox, faces: s.analysis.binding.face_count,
    faceAreas: s.analysis.faces.map((f) => f.area), snapshotSha256: hash(JSON.stringify(s)) });
  return s;
}
function refused(name, text) {
  const bytes = Buffer.from(text); const errors = {};
  for (const [entry, call] of [
    ['parts', () => native.IntentEngine.parts(name, bytes)],
    ['openPart0', () => native.IntentEngine.openPart(name, bytes, 0)],
    ['openPart1', () => native.IntentEngine.openPart(name, bytes, 1)],
    ['constructor', () => new native.IntentEngine(name, bytes)],
  ]) {
    let failure;
    try { const unexpected = call(); unexpected?.free?.(); } catch (error) { failure = String(error); }
    assert(failure, `${name}/${entry} was incorrectly admitted`);
    assert(/uniform-file-units-v1|parse|invalid|failed|cannot/i.test(failure), `${name}/${entry}: ${failure}`);
    errors[entry] = failure;
  }
  report.refused.push({ name, sourceSha256: hash(bytes), errors });
}
const mm = (await fixture('cube-mm.step')).toString();
const inch = (await fixture('cube-inch.step')).toString();
const add = (text, rows) => text.replace('ENDSEC;\nEND-ISO', `${rows}\nENDSEC;\nEND-ISO`);
const reference = admitted('cube-mm.step', Buffer.from(mm));
for (const [name, factor] of [['cube-cm.step', 10], ['cube-inch.step', 25.4], ['cube-metre.step', 1000]]) {
  const s = admitted(name, await fixture(name), 0, factor);
  close(s.mesh.positions, reference.mesh.positions, name); close(s.mesh.bbox, [[0, 0, 0], [25.4, 25.4, 25.4]], name);
  close(s.analysis.faces.map((f) => f.area), Array(6).fill(645.16), name);
  close(s.analysis.dimensioning.bounds, reference.analysis.dimensioning.bounds, name);
}
for (const [name, factor] of [['cube-mm-translated.step', 1], ['cube-cm-translated.step', 10]]) {
  const s = admitted(name, await fixture(name), 0, factor);
  close(s.mesh.bbox, [[12.7, -7.62, 5.08], [38.1, 17.78, 30.48]], name);
}
for (const part of [0, 1]) admitted('cubes-mm-shared-context.step', await fixture('cubes-mm-shared-context.step'), part);
const cone = admitted('cone-radian-mm.step', await fixture('cone-radian-mm.step'));
const coneCm = admitted('cone-radian-cm.step', await fixture('cone-radian-cm.step'), 0, 10);
close(cone.mesh.bbox, [[0, 0, 0], [15, 15, 5]], 'cone bounds');
close(cone.analysis.faces.map((f) => f.area), [(10 + 15) / 2 * Math.PI / 2 * Math.sqrt(50)], 'cone area');
close(coneCm.mesh.positions, cone.mesh.positions, 'cone length+angle geometry');
close(coneCm.analysis.faces.map((f) => f.area), cone.analysis.faces.map((f) => f.area), 'cone area equivalence');
for (const [name, factor] of [['cone-trimmed-radian-mm.step', 1], ['cone-trimmed-radian-cm.step', 10]]) {
  const bytes = await fixture(name); assert(bytes.toString().includes('TRIMMED_CURVE'));
  const s = admitted(name, bytes, 0, factor);
  close(s.mesh.bbox, cone.mesh.bbox, 'trimmed NURBS cone bounds');
  close(s.analysis.faces.map((f) => f.area), cone.analysis.faces.map((f) => f.area), 'trimmed NURBS cone area');
  assert.equal(s.mesh.missing.length, 0);
  assert(s.mesh.indices.length > 20, 'trimmed angular boundary was tessellated');
}
// Unit list order must not control the admitted interpretation.
admitted('reordered-unit-list', Buffer.from(mm.replace('((#1,#2))', '((#2,#1))')));
// Explicit SI steradian is the one inert auxiliary-unit exception.
const steradian = add(mm.replace('((#1,#2))', '((#1,#2,#9000))'), '#9000=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());');
admitted('explicit-inert-steradian', Buffer.from(steradian));
for (const name of ['cube-missing.step', 'cube-derived-cm.step']) refused(name, (await fixture(name)).toString());
for (const [name, text] of [
  ['missing-angle', mm.replace('((#1,#2))', '((#1))')],
  ['unknown-angle', mm.replace('.RADIAN.', '.SECOND.')],
  ['prefixed-radian', mm.replace('SI_UNIT($,.RADIAN.)', 'SI_UNIT(.MILLI.,.RADIAN.)')],
  ['angle-role-mismatch', mm.replace('PLANE_ANGLE_UNIT()', 'LENGTH_UNIT()')],
  ['duplicate-angle', mm.replace('((#1,#2))', '((#1,#2,#2))')],
  ['duplicate-length', mm.replace('((#1,#2))', '((#1,#2,#1))')],
  ['missing-unit-entity', mm.replace('((#1,#2))', '((#1,#9999))')],
  ['dropped-unit-entity', mm.replace('SI_UNIT($,.RADIAN.)', 'SI_UNIT($)')],
  ['unknown-competing-unit', add(mm.replace('((#1,#2))', '((#1,#2,#9000))'), '#9000=DERIVED_UNIT((#9001));\n#9001=DERIVED_UNIT_ELEMENT(#1,1.);')],
  ['prefixed-steradian', steradian.replace('SI_UNIT($,.STERADIAN.)', 'SI_UNIT(.MILLI.,.STERADIAN.)')],
  ['competing-steradian', steradian.replace('((#1,#2,#9000))', '((#1,#2,#9000,#9000))')],
  ['extra-identical-global', add(mm, "#9000=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('',''));")],
  ['extra-earlier-simple-global', add(mm.replace(/#(\d+)/g, (_, id) => `#${+id + 10}`), '#1=GLOBAL_UNIT_ASSIGNED_CONTEXT((#11,#12));')],
  ['extra-earlier-complex-global', add(mm.replace(/#(\d+)/g, (_, id) => `#${+id + 10}`), "#1=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#11,#12)) REPRESENTATION_CONTEXT('',''));")],
  ['extra-simple-global', add(mm, '#9000=GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2));')],
  ['orphan-3d-context', add(mm, "#9000=(GEOMETRIC_REPRESENTATION_CONTEXT(3) REPRESENTATION_CONTEXT('',''));")],
  ['wrong-global-dimensionality', mm.replace('GEOMETRIC_REPRESENTATION_CONTEXT(3)', 'GEOMETRIC_REPRESENTATION_CONTEXT(2)')],
  ['missing-global-context', mm.replace(/#3=\([^\n]+\);\n/, '')],
  ['dangling-physical-context', mm.replace(',#3);', ',#9999);')],
  ['orphan-2d-context', add(mm, "#9000=(GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('',''));")],
  ['physical-shape-uses-2d', add(mm.replace(',#3);', ',#9000);'), "#9000=(GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('',''));")],
  ['length-base-role-mismatch', inch.replace('#1=(LENGTH_UNIT()', '#1=(PLANE_ANGLE_UNIT()')],
  ['length-dimensions-mismatch', inch.replace('DIMENSIONAL_EXPONENTS(1.,0.', 'DIMENSIONAL_EXPONENTS(0.,0.')],
  ['conversion-measure-role-mismatch', inch.replace('LENGTH_MEASURE(0.0254)', 'PLANE_ANGLE_MEASURE(0.0254)')],
  ['conversion-measure-subtype-mismatch', inch.replace('LENGTH_MEASURE_WITH_UNIT(', 'PLANE_ANGLE_MEASURE_WITH_UNIT(')],
  ['conversion-cycle', inch.replace('LENGTH_MEASURE(0.0254),#1', 'LENGTH_MEASURE(0.0254),#4')],
]) refused(name, text);
for (const value of ['0.', '-0.', '-1.', '1.E309', '1.E-400']) refused(`conversion-factor-${value}`, inch.replace('LENGTH_MEASURE(0.0254)', `LENGTH_MEASURE(${value})`));
for (const [name, text] of [
  ['conversion-degree-angle', add(mm.replace('((#1,#2))', '((#1,#9000))'), "#9000=(CONVERSION_BASED_UNIT('DEGREE',#9001) NAMED_UNIT(#9002) PLANE_ANGLE_UNIT());\n#9001=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#2);\n#9002=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);")],
  ['deep-conversion-chain', (() => { let t = inch; for (let i = 0; i < 18; i++) { const id = 9000 + i * 2; t = add(t, `#${id}=(CONVERSION_BASED_UNIT('L${i}',#${id + 1}) LENGTH_UNIT() NAMED_UNIT(#3));\n#${id + 1}=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#${i ? id - 2 : 1});`); } return t.replace('((#4,#5))', '((#9034,#5))'); })()],
]) refused(name, text);
// Mixed physical contexts refuse independently of entity/list order and selected body.
const cm = (await fixture('cube-cm.step')).toString();
function combine(first, second) {
  const data = (t) => t.split('DATA;')[1].split('ENDSEC;')[0]; const a = data(first);
  const offset = Math.max(...[...a.matchAll(/#(\d+)/g)].map((m) => +m[1])) + 1;
  return first.split('DATA;')[0] + 'DATA;' + a + data(second).replace(/#(\d+)/g, (_, id) => `#${+id + offset}`) + 'ENDSEC;\nEND-ISO-10303-21;\n';
}
refused('mixed-mm-cm', combine(mm, cm)); refused('mixed-cm-mm', combine(cm, mm));
// Baseline compatibility explicitly tests the bounded pcurve2D+steradian exceptions.
let old;
if (process.env.CHIPWISE_SPECIFY_REFERENCE) {
  const refDir = path.resolve(process.env.CHIPWISE_SPECIFY_REFERENCE);
  report.referenceArtifact = { directory: refDir, wasmSha256: hash(await readFile(path.join(refDir, 'specify_core_wasm_bg.wasm'))), bindingsSha256: hash(await readFile(path.join(refDir, 'specify_core_wasm.js'))) };
  old = await import(pathToFileURL(path.join(refDir, 'specify_core_wasm.js')));
  old.initSync({ module: await readFile(path.join(refDir, 'specify_core_wasm_bg.wasm')) });
}
for (const name of ['tests/fixtures/plate.step', 'tests/fixtures/synthetic/stepped-plate.step', 'tests/fixtures/synthetic/stepped-plate-chamfered.step']) {
  const bytes = await read(name); const s = admitted(name, bytes);
  assert(s.provenance.unit_normalization.context_ids.length > 1);
  if (old) {
    const before = snap(old, name, bytes);
    assert.deepEqual(s.analysis.binding, before.analysis.binding); assert.deepEqual(s.provenance.face_entities, before.provenance.face_entities);
    assert.deepEqual(s.mesh.faces, before.mesh.faces);
    assert.equal(s.mesh.indices.length, before.mesh.indices.length);
    const orderedVertices = (positions) => { const out = []; for (let i = 0; i < positions.length; i += 3) out.push(positions.slice(i, i + 3)); return out.sort((a, b) => a[0]-b[0] || a[1]-b[1] || a[2]-b[2]); };
    close(orderedVertices(s.mesh.positions), orderedVertices(before.mesh.positions), `${name} vertex geometry`); close(s.mesh.bbox, before.mesh.bbox, `${name} bounds`);
    close(s.analysis.faces.map((f) => f.area), before.analysis.faces.map((f) => f.area), `${name} face areas`);
    close(s.analysis.dimensioning.bounds, before.analysis.dimensioning.bounds, `${name} dimensional analysis`);
    const triangleChanges = [];
    const point = (mesh, i) => mesh.positions.slice(i * 3, i * 3 + 3);
    const faceTriangles = (mesh, start, count) => {
      const out = [];
      for (let triangle = start; triangle < start + count; triangle++) {
        out.push(mesh.indices.slice(triangle * 3, triangle * 3 + 3).map((i) => point(mesh, i)));
      }
      return out;
    };
    const canonical = (triangles) => triangles.map((t) => { const vertices = t.map((p) => p.map((v) => Math.round(v * 1e7)).join(',')); return [0,1,2].map((i) => vertices.slice(i).concat(vertices.slice(0,i)).join('|')).sort()[0]; }).sort();
    const orientedTriangleHashes = [];
    const sumArea = (triangles) => triangles.reduce((sum, [a,b,c]) => {
      const u=b.map((v,i)=>v-a[i]), v=c.map((x,i)=>x-a[i]);
      const cross=[u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]];
      return sum+Math.hypot(...cross)/2;
    },0);
    for (const face of s.analysis.faces) {
      const [start, count] = s.mesh.faces[face.id];
      const current = faceTriangles(s.mesh, start, count), previous = faceTriangles(before.mesh, start, count);
      const a=canonical(current), b=canonical(previous);
      orientedTriangleHashes.push({faceId: face.id, currentSha256: hash(JSON.stringify(a)), heldSha256: hash(JSON.stringify(b))});
      if (JSON.stringify(a) !== JSON.stringify(b)) {
        const currentArea=sumArea(current), previousArea=sumArea(previous);
        close(currentArea, previousArea, `${name} face${face.id} triangulated area`, 1e-8);
        triangleChanges.push({ faceId: face.id, kind: face.kind, triangleCount: count,
          currentTriangleSetSha256: hash(JSON.stringify(a)), heldTriangleSetSha256: hash(JSON.stringify(b)),
          currentTriangulatedArea: currentArea, heldTriangulatedArea: previousArea,
          absoluteAreaDelta: Math.abs(currentArea-previousArea),
          vertexCoordinatesUnchanged: true });
      }
    }
    assert.equal(triangleChanges.length, 0, `${name} per-face oriented triangle geometry changed`);
    report.baseline.push({ name, heldSourcePartAndFaceMappingUnchanged: true, modelAndAreaEquivalent: true, orientedTriangleMultisetsEqualAt1e7Mm: true, orientedTriangleHashes,
      triangleIndexBufferIdentical: JSON.stringify(s.mesh.indices) === JSON.stringify(before.mesh.indices), triangleChanges });
  }
}
const plate = (await read('tests/fixtures/plate.step')).toString();
refused('2d-parametric-with-global-units', plate.replace('PARAMETRIC_REPRESENTATION_CONTEXT()', 'PARAMETRIC_REPRESENTATION_CONTEXT() GLOBAL_UNIT_ASSIGNED_CONTEXT((#1018,#1019))'));
refused('2d-context-referenced-by-shape', plate.replace(',#1017);', ',#42);'));
refused('2d-context-wrong-dimension', plate.replace('GEOMETRIC_REPRESENTATION_CONTEXT(2)', 'GEOMETRIC_REPRESENTATION_CONTEXT(3)'));
refused('uncertainty-wrong-role', plate.replace('UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE', 'UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE'));
refused('uncertainty-wrong-unit', plate.replace('LENGTH_MEASURE(1.E-07),#1018', 'LENGTH_MEASURE(1.E-07),#1019'));
if (process.env.CHIPWISE_SPECIFY_UNIT_RECEIPT) await writeFile(process.env.CHIPWISE_SPECIFY_UNIT_RECEIPT, JSON.stringify(report, null, 2) + '\n');
console.log(JSON.stringify({ artifact: dir, wasmSha256: report.wasmSha256, bindingsSha256: report.bindingsSha256,
  admitted: report.admitted.length, refused: report.refused.length, baseline: report.baseline.length }));
