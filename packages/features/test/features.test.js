import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createFeatureCatalog, featureById, faceById, featuresForFaces, facesForFeatures,
  createSelection, resolveSelection, planReextraction, projectFeatureEvidence } from '../index.js';
import { createProject, createFeature, createGeometryReference } from '../../project/index.js';

const plate = JSON.parse(await readFile(new URL('../../../tests/fixtures/plate.analysis.json', import.meta.url)));
const mesh = JSON.parse(await readFile(new URL('../../../tests/fixtures/plate.mesh.json', import.meta.url)));
const stepped = JSON.parse(await readFile(new URL('../../../tests/fixtures/synthetic/stepped-plate.analysis.json', import.meta.url)));
const clone = structuredClone;
const catalog = (options = {}) => createFeatureCatalog({ analysis:plate, ...options });

test('real recognition facts index both directions without mutating or authoring intent', () => {
  const before = JSON.stringify(plate); const data = catalog();
  assert.equal(data.faces.length, 14); assert.equal(data.features.length, 9);
  assert.deepEqual(data.accounting.unclaimedFaceIds, [0,1,2,3,4,5]);
  const hole = plate.features.find((feature) => feature.family === 'holes');
  assert.deepEqual(facesForFeatures(data, [hole.id]).faceIds, hole.faces);
  assert.ok(featuresForFaces(data, hole.faces).featureIds.includes(hole.id));
  assert.equal(featureById(data, hole.id).status, 'resolved');
  assert.deepEqual(featureById(data, hole.id).candidates[0].record, hole.record);
  assert.equal(data.features[0].independentProof, 'not_established');
  assert.equal(data.accounting.recognitionIsIndependentProof, false);
  assert.equal(JSON.stringify(plate), before);
  assert.throws(() => { data.features[0].record.diameter = 1; }, TypeError);
});

test('explicit defining and constituent face roles survive section recognition', () => {
  const data = createFeatureCatalog({ analysis:stepped });
  const source = stepped.features.find((feature) => feature.family === 'section_recesses');
  const feature = featureById(data, source.id).candidates[0];
  assert.ok(feature.faceIds.includes(7));
  assert.ok(feature.references.some((reference) => reference.faceId === 7 && reference.role === 'constituent_faces'));
  assert.ok(featuresForFaces(data, [7]).featureIds.includes(source.id));
  assert.deepEqual(feature.descriptor.record.evidence, source.record.evidence);
});

test('duplicate feature and face IDs remain ambiguous, never last-write wins', () => {
  const analysis = clone(plate); analysis.features.push({ ...clone(analysis.features[0]), record:{ diameter:500 } });
  let data = catalog({ analysis });
  assert.equal(featureById(data, analysis.features[0].id).status, 'ambiguous');
  const related = featuresForFaces(data, [6]);
  assert.equal(related.status, 'unresolved');
  assert.ok(related.ambiguousFeatureIds.includes(analysis.features[0].id));
  assert.throws(() => createSelection(data, { kind:'features', ids:[analysis.features[0].id] }), { code:'UNRESOLVED_SELECTION' });
  analysis.faces.push(clone(analysis.faces[6])); data = catalog({ analysis });
  assert.equal(faceById(data, 6).status, 'ambiguous');
  assert.ok(data.issues.some((issue) => issue.code === 'ambiguous_face_reference'));
});

test('selections use explicit IDs and canonical descriptors; reordering cannot remap faces', () => {
  const data = catalog(); const selection = createSelection(data, { ids:[6] });
  const reordered = clone(plate); reordered.faces.reverse();
  reordered.faces = reordered.faces.map((face) => Object.fromEntries(Object.entries(face).reverse()));
  assert.equal(resolveSelection(catalog({ analysis:reordered }), selection).status, 'resolved');
  const changed = clone(plate); changed.faces.find((face) => face.id === 6).radius += 0.1;
  assert.equal(resolveSelection(catalog({ analysis:changed }), selection).status, 'descriptor_changed');
  const removed = clone(plate); removed.faces = removed.faces.filter((face) => face.id !== 6);
  assert.equal(resolveSelection(catalog({ analysis:removed }), selection).status, 'missing');
});

test('source, selected part, loader and extractor changes require explicit reselection', () => {
  const data = catalog({ extractionIdentity:{ wasmSha256:'a'.repeat(64), bindingsSha256:'b'.repeat(64) } });
  const selected = createSelection(data, { ids:[6] });
  for (const field of ['source_sha256', 'part', 'loader_version']) {
    const analysis = clone(plate); analysis.binding[field] = field === 'source_sha256' ? 'c'.repeat(64) : analysis.binding[field] + 1;
    assert.equal(resolveSelection(catalog({ analysis, extractionIdentity:data.extractionIdentity }), selected).status, 'source_changed');
  }
  assert.equal(resolveSelection(catalog({ extractionIdentity:{ ...data.extractionIdentity, wasmSha256:'d'.repeat(64) } }), selected).status, 'extractor_changed');
  assert.equal(data.bindingStrength, 'recorded_artifact_identity');
  assert.equal(catalog({ extractionIdentity:{ version:'0.1.12' } }).bindingStrength, 'declared_loader_version_only');
  const limited = catalog(); const weak = clone(createSelection(limited, { ids:[6] })); delete weak.items[0].descriptor;
  assert.equal(resolveSelection(limited, weak).status, 'same_source_id_only');
  assert.equal(resolveSelection(limited, weak).bindingStrength, 'declared_loader_version_only');
  const additionalMetadata = clone(plate); additionalMetadata.binding.topology_revision = 'different';
  const changedMetadata = catalog({ analysis:additionalMetadata });
  assert.equal(resolveSelection(changedMetadata, createSelection(limited, { ids:[6] })).status, 'source_metadata_changed');
  assert.notEqual(faceById(limited, 6).candidates[0].key, faceById(changedMetadata, 6).candidates[0].key);
});

test('unclaimed geometry, absent proof and explicitly reported failures stay distinct', () => {
  const data = catalog();
  for (const report of Object.values(data.reports)) assert.deepEqual(report, { availability:'not_supplied', value:null });
  assert.equal(data.accounting.unclaimedFaceIds.length, 6);
  const reported = catalog({ reports:{ refused:[{ feature:'holes:6', reason:'unproved access' }], unexplained:[], unproved:[6] } });
  assert.equal(reported.reports.unexplained.availability, 'supplied');
  assert.deepEqual(reported.reports.unexplained.value, []);
  assert.equal(reported.reports.refused.value[0].reason, 'unproved access');
  assert.equal(reported.features[0].independentProof, 'not_established');
});

test('tessellated mesh cannot provide missing analytic facts or row-based face remapping', () => {
  const data = catalog({ mesh });
  assert.equal(data.meshEvidence.representation, 'tessellated_approximation');
  assert.equal(data.meshEvidence.faceMapping, 'not_inferred_from_row_order');
  assert.equal(data.meshEvidence.availability, 'source_bound');
  assert.equal(data.faces[6].descriptor.radius, 3.3);
  assert.equal(data.faces[6].triangleRange, undefined);
  const foreign = clone(mesh); foreign.binding.part = 1;
  assert.equal(catalog({ mesh:foreign }).meshEvidence.availability, 'foreign_binding');
});

test('loops and regions need explicit source metadata; profiles are not invented as topology', () => {
  const data = catalog();
  assert.equal(data.loops.availability, 'not_supplied');
  assert.throws(() => createSelection(data, { kind:'loops', ids:['L1'] }), { code:'TOPOLOGY_NOT_SUPPLIED' });
  const analysis = clone(plate);
  analysis.loops = [{ id:'L1', face_ids:[6], closed:true, basis:'source wire' }];
  analysis.regions = [{ id:'R1', faces:[6,7], boundary_loop_ids:['L1'] }];
  const explicit = catalog({ analysis });
  assert.equal(resolveSelection(explicit, createSelection(explicit, { kind:'loops', ids:['L1'] })).status, 'resolved');
  assert.deepEqual(explicit.regions.items[0].descriptor.boundary_loop_ids, ['L1']);
});

test('re-extraction planning truthfully requests one full selected part', () => {
  const data = catalog(); const selection = createSelection(data, { ids:[6] });
  const request = planReextraction(data, { selection, reason:'review missed pocket' });
  assert.equal(request.executionScope, 'full_selected_part');
  assert.equal(request.subsetExtractionSupported, false);
  assert.deepEqual(request.requestedSelection, selection);
  assert.equal(request.preserveAuthoredIntent, true);
  const stale = clone(selection); stale.binding.partId = 'different';
  assert.throws(() => planReextraction(data, { selection:stale }), { code:'UNRESOLVED_SELECTION' });
});

test('manual intent and overrides overlay source evidence without replacing facts', () => {
  const data = catalog(); const source = { filename:'plate.step', contentHash:data.binding.sourceHash, selectedPart:data.binding.partId };
  const document = createProject({ id:'feature-evidence-test', source });
  document.features.push(createFeature({ id:'durable-hole', origin:'detected', sourceKey:'existing-adapter-key',
    geometry:createGeometryReference(source, { entityKeys:[plate.features[0].id] }), values:{ diameter:{ auto:6.6, user:7.0 } } }));
  document.features.push(createFeature({ id:'authored-region', origin:'manual', geometry:createGeometryReference(source,
    { selection:'manual', definition:{ kind:'user_region', faceIds:[6], purpose:'wall finishing' } }), values:{ kind:{ user:'pocket' } } }));
  const before = JSON.stringify(document); const result = projectFeatureEvidence(document, data);
  assert.deepEqual(result[0].fields.diameter, { value:7, origin:'user' });
  assert.equal(result[0].sourceFeatures[0].candidates[0].record.diameter, 6.6);
  assert.equal(result[1].origin, 'manual'); assert.equal(result[1].authoredGeometry.purpose, 'wall finishing');
  assert.equal(JSON.stringify(document), before);
  assert.equal(data.sourceExistingAnnotations.length, 0);
});

test('missing explicit IDs and malformed face refs fail rather than invent row identity', () => {
  const missing = clone(plate); delete missing.faces[0].id;
  assert.throws(() => catalog({ analysis:missing }), /array position is not an ID/);
  const invalid = clone(plate); invalid.features[0].faces = [-1];
  assert.throws(() => catalog({ analysis:invalid }), /Invalid explicit source face reference/);
  const unresolved = clone(plate); unresolved.features[0].faces = [999];
  const incomplete = catalog({ analysis:unresolved });
  assert.ok(incomplete.issues.some((issue) => issue.code === 'missing_face_reference' && issue.faceId === 999));
  const selected = createSelection(incomplete, { kind:'features', ids:[unresolved.features[0].id] });
  assert.equal(selected.items[0].evidence.referencedFaceStatus, 'incomplete');
  const resolved = resolveSelection(incomplete, selected);
  assert.equal(resolved.status, 'resolved');
  assert.equal(resolved.meaning, 'source_identity_correspondence_only');
  assert.equal(resolved.independentProof, false);
  assert.deepEqual(resolved.unresolvedReferencedFaceIds, [999]);
});

test('all other bundled recognition families retain complete source records', async () => {
  for (const name of ['mounting-plate.analysis.json', 'spindle.analysis.json', 'synthetic/stepped-plate-chamfered.analysis.json']) {
    const analysis = JSON.parse(await readFile(new URL(`../../../tests/fixtures/${name}`, import.meta.url)));
    const data = createFeatureCatalog({ analysis });
    assert.equal(data.features.length, analysis.features.length, name);
    assert.deepEqual(data.rawAnalysis, analysis, name);
    assert.deepEqual(data.features.map((feature) => feature.record), analysis.features.map((feature) => feature.record), name);
  }
});
