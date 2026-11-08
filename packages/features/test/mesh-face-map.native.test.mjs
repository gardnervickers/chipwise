// Explicit actual-Specify proof. Use the same CHIPWISE_IMPORT_ARTIFACT as the
// import proof when running the final unified candidate suite; no browser needed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import path from 'node:path';
import { createFeatureCatalog, createSelection } from '../index.js';
import { createSourceFaceMeshMap, sourceFaceForTriangle, trianglesForSourceFace, SPECIFY_FACE_RANGE_CONTRACTS } from '../mesh-face-map.js';

const hash = (bytes) => createHash('sha256').update(bytes).digest('hex');
const root = fileURLToPath(new URL('../../../', import.meta.url));
test('qualified native snapshots map actual source face IDs across files and selected bodies', async () => {
  assert(process.env.CHIPWISE_IMPORT_ARTIFACT, 'Set CHIPWISE_IMPORT_ARTIFACT to the exact candidate WASM site');
  const site = path.resolve(process.env.CHIPWISE_IMPORT_ARTIFACT);
  const build = JSON.parse(await readFile(path.join(site, 'build-info.json')));
  const wasm = await readFile(path.join(site, 'specify/specify_core_wasm_bg.wasm'));
  const bindings = await readFile(path.join(site, 'specify/specify_core_wasm.js'));
  assert.equal(hash(wasm), build.specify_wasm_sha256);
  assert.equal(hash(bindings), build.specify_bindings_sha256);
  const contract = SPECIFY_FACE_RANGE_CONTRACTS.find(value => value.wasmSha256 === hash(wasm)
    && value.bindingsSha256 === hash(bindings));
  assert(contract, 'The actual pair must have an independently qualified face-range contract');
  for (const [local, built] of [['packages/features/index.js', 'features/index.js'], ['packages/project/index.js', 'project/index.js']]) {
    assert.equal(hash(await readFile(path.join(root, local))), hash(await readFile(path.join(site, built))));
  }
  const specify = await import(pathToFileURL(path.join(site, 'specify/specify_core_wasm.js')));
  specify.initSync({ module: wasm });
  const cases = [];
  for (const [name, relative] of [
    ['plate', 'plate.step'], ['stepped', 'synthetic/stepped-plate.step'],
    ['chamfered', 'synthetic/stepped-plate-chamfered.step'],
    ...['cube-mm', 'cube-cm', 'cube-mm-translated', 'cone-radian-mm', 'cone-radian-cm']
      .map(name => [name, `step-units/${name}.step`]),
    ['two-products', 'step-units/cubes-mm-shared-context.step'],
  ]) {
    const bytes = await readFile(path.join(root, 'tests/fixtures', relative));
    const parts = JSON.parse(specify.IntentEngine.parts(`${name}.step`, bytes));
    if (name === 'two-products') assert.equal(parts.length, 2);
    for (const part of parts) {
      const engine = specify.IntentEngine.openPart(`${name}.step`, bytes, part.part);
      let snapshot;
      try { snapshot = JSON.parse(engine.snapshot()); } finally { engine.free(); }
      const { analysis, mesh, provenance } = snapshot;
      assert.deepEqual(analysis.binding, mesh.binding);
      assert.equal(analysis.binding.source_sha256, hash(bytes));
      assert.equal(analysis.binding.part, part.part);
      assert.equal(provenance.source_sha256, hash(bytes)); assert.equal(provenance.part, part.part);
      assert.equal(provenance.face_entities.length, analysis.binding.face_count);
      const catalog = createFeatureCatalog({ analysis, mesh, extractionIdentity: {
        wasmSha256: hash(wasm), bindingsSha256: hash(bindings),
      } });
      const mapping = createSourceFaceMeshMap({ catalog, mesh });
      assert.equal(mapping.status, 'qualified');
      assert.equal(mapping.contract, contract.id);
      const reordered = createFeatureCatalog({ analysis: { ...analysis, faces: [...analysis.faces].reverse() }, mesh,
        extractionIdentity: catalog.extractionIdentity });
      const reorderedMapping = createSourceFaceMeshMap({ catalog: reordered, mesh });
      let seen = 0;
      for (const face of analysis.faces) {
        const [start, count] = mesh.faces[face.id];
        const entity = provenance.face_entities[face.id];
        assert(new RegExp(`#${entity}\\s*=\\s*(?:ADVANCED_FACE|FACE_SURFACE)\\s*\\(`).test(bytes.toString()));
        if (!count) {
          assert.equal(trianglesForSourceFace(mapping, face.id, mesh).reason, 'face_not_meshed');
          continue;
        }
        assert.equal(trianglesForSourceFace(mapping, face.id, mesh).triangleCount, count);
        for (let triangle = start; triangle < start + count; triangle++) {
          assert.equal(sourceFaceForTriangle(mapping, triangle, mesh).faceId, face.id);
          assert.equal(sourceFaceForTriangle(reorderedMapping, triangle, mesh).faceId, face.id);
          seen++;
        }
        const selection = createSelection(catalog, { kind: 'faces', ids: [sourceFaceForTriangle(mapping, start, mesh).faceId] });
        assert.equal(selection.items[0].id, face.id);
      }
      assert.equal(seen, mesh.indices.length / 3);
      assert.equal(sourceFaceForTriangle(mapping, seen, mesh).reason, 'triangle_out_of_range');
      assert.equal(sourceFaceForTriangle(mapping, 0, structuredClone(mesh)).reason, 'stale_mesh_incarnation');
      cases.push({ name, part: part.part, sourceHash: hash(bytes), faces: analysis.faces.length, mappedTriangles: seen,
        sourceEntityCount: provenance.face_entities.length });
    }
  }
  console.log(JSON.stringify({ artifact: site, specifyWasm: hash(wasm), specifyBindings: hash(bindings), cases }));
});
