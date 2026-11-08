// Nonvisual actual-engine regression for the first editable browser workflow.
// await (await import('/compute/project-browser-proof.js')).runProjectProof()
import { createComputeClient } from './client.js';
import { getCurrentLinuxCNCExportBundle, getCurrentLinuxCNCExportReport, getCurrentLinuxCNCPrograms } from './export.js';
import { effectiveValue, ProjectStore, resolvedValues, setManualGeometry, setOverride } from '../project/index.js';
import { buildCurrentToolpathGeometry } from './toolpath-geometry.js';

function requireProof(condition, message, details) {
  if (condition) return;
  const error = new Error(message);
  error.details = details;
  throw error;
}

const hash = async (value) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', value))]
  .map((byte) => byte.toString(16).padStart(2, '0')).join('');
const hashText = (text) => hash(new TextEncoder().encode(text));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

function expectStaleExport(store, label, transitions) {
  try { getCurrentLinuxCNCPrograms(store); }
  catch (error) {
    requireProof(error.code === 'EXPORT_STALE', `${label}: unexpected export error`, { code: error.code, message: error.message });
    transitions.push({ action: label, revision: store.revision, export: 'refused-stale' });
    return;
  }
  throw new Error(`${label}: stale NC was exportable`);
}

function assertFixtureChecks(response, fixtureIds) {
  requireProof(response.result.status === 'complete', 'Project generation was not complete', {
    status: response.result.status, postError: response.result.post_error,
    outcomes: response.result.operationOutcomes,
  });
  requireProof(response.result.programs.length > 0, 'Project generated no NC programs');
  for (const program of response.result.programs) {
    requireProof(program.motions > 0 && program.verification?.fixtureBodies === fixtureIds.length
      && program.verification?.uncertainMotions === 0 && program.uncertainMaterialReports === 0,
    'Project motion/fixture checks were incomplete', { setup: program.setup, verification: program.verification });
  }
}

export async function runProjectProof({ sampleURL = new URL('../samples/vise-plate.json', import.meta.url),
  libraryURL = new URL('../tools.json', import.meta.url), workerBudget = 1, downloadBundle = false } = {}) {
  const adapter = await import('../project/detector-adapter.js');
  const [sample, library, buildInfo] = await Promise.all([
    fetch(sampleURL).then((response) => { requireProof(response.ok, 'Canonical sample unavailable'); return response.json(); }),
    fetch(libraryURL).then((response) => { requireProof(response.ok, 'Tool library unavailable'); return response.json(); }),
    fetch(new URL('../build-info.json', import.meta.url)).then((response) => response.json()),
  ]);
  requireProof(buildInfo.compute_artifacts === true, 'The project proof requires real WASM artifacts');
  const wasmBytes = await fetch(new URL('../step2cam/step2cam_bg.wasm', import.meta.url), { cache: 'no-store' }).then((response) => response.arrayBuffer());
  const wasmSha256 = await hash(wasmBytes);
  if (buildInfo.wasm_sha256) requireProof(wasmSha256 === buildInfo.wasm_sha256, 'Served WASM differs from its build manifest');
  const bytes = await fetch(new URL(sample.source.url, sampleURL)).then((response) => {
    requireProof(response.ok, 'Canonical STEP source unavailable');
    return response.arrayBuffer();
  });
  const sourceSha256 = await hash(bytes);
  requireProof(sourceSha256 === sample.source.sha256, 'Canonical STEP bytes have the wrong checksum');
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  const bootstrap = createComputeClient({ workerBudget: 1 });
  let detected;
  try {
    detected = (await bootstrap.compute({ name: sample.source.name, bytes, library,
      projectRevision: 0, projectFingerprint: sourceSha256, sourceHash: sourceSha256 })).result;
  } finally { bootstrap.dispose(); }
  requireProof(detected.analysis.binding.source_sha256 === sourceSha256, 'Extraction was bound to a different source');
  const source = { filename: sample.source.name, contentHash: `sha256:${sourceSha256}`,
    selectedPart: String(detected.analysis.binding.part) };
  const { store, bindings } = adapter.createDetectedProject({ source, analysis: detected.analysis,
    plan: detected.plan, library, sample });
  requireProof(store instanceof ProjectStore, 'Detector adapter returned no ProjectStore');
  const fixtures = store.document.setups.flatMap((setup) => setup.fixtures);
  const fixtureIds = fixtures.map((fixture) => fixture.id).sort();
  requireProof(same(fixtures, sample.setup.fixtures), 'The project did not adopt the exact canonical vise solids');
  const facing = store.document.operations.find((operation) => resolvedValues(operation).kind === 'facing');
  requireProof(facing, 'Detection adopted no facing operation');
  const facingId = facing.id;
  const targetToolId = sample.verificationCases[0].toolId;
  const transitions = [];
  const client = createComputeClient({ workerBudget });
  let priorDocument = store.document;
  const unsubscribe = store.subscribe(() => {
    if (priorDocument === store.document) return;
    priorDocument = store.document;
    client.invalidate({ projectRevision: store.revision, projectFingerprint: store.fingerprint });
  });
  const editTool = (toolId) => store.transact(`Select ${toolId} for facing`, (draft) => {
    setOverride(draft.operations.find((operation) => operation.id === facingId), 'toolId', toolId);
  });
  const computeCurrent = async () => {
    const stamp = store.beginGeneration();
    const project = store.document;
    const plan = adapter.resolveDetectedPlan(project, bindings, stamp);
    const currentLibrary = adapter.libraryFromProject(project);
    // Rendering and computation must take stock, fixtures and tool choice from
    // this same saved document, rather than mutable sample/library side state.
    requireProof(same(plan.setups[0].fixtures, project.setups[0].fixtures), 'Resolved plan replaced saved fixtures');
    const selected = plan.setups[0].operations.find((operation) => operation.id === facingId);
    requireProof(selected?.toolId === effectiveValue(project.operations.find((operation) => operation.id === facingId), 'toolId')?.value,
      'Resolved plan ignored the saved facing tool correction');
    const response = await client.compute({ stamp, project, plan, library: currentLibrary,
      analysis: detected.analysis, mesh: detected.mesh });
    requireProof(store.acceptGeneration(response, { status: 'success', result: response.result }), 'The project rejected the current real-engine response');
    assertFixtureChecks(response, fixtureIds);
    const exported = getCurrentLinuxCNCPrograms(store);
    requireProof(exported.every((program, index) => program.nc === response.result.programs[index].nc), 'Export rewrote generated NC');
    transitions.push({ action: 'generate-and-accept', revision: store.revision,
      fingerprint: store.fingerprint, requestId: response.requestId, motions: response.result.programs.map((program) => program.motions) });
    return { response, exported };
  };
  try {
    editTool(targetToolId);
    const corrected = effectiveValue(store.document.operations.find((operation) => operation.id === facingId), 'toolId');
    requireProof(corrected?.value === targetToolId && corrected.origin === 'user', 'The tool correction has no durable user origin');
    const savedBeforeGeneration = store.save();
    const first = await computeCurrent();
    requireProof(store.save() === savedBeforeGeneration, 'Generation changed the authoritative saved project');
    const saved = store.save();
    const savedFingerprint = store.fingerprint;
    const oldStamp = first.response;
    store.reopen(saved);
    expectStaleExport(store, 'reopen', transitions);
    requireProof(store.fingerprint === savedFingerprint, 'Save/reopen changed project semantics');
    requireProof(effectiveValue(store.document.operations.find((operation) => operation.id === facingId), 'toolId')?.value === targetToolId,
      'Save/reopen lost the tool correction');
    requireProof(same(store.document.setups.flatMap((setup) => setup.fixtures), fixtures), 'Save/reopen changed the fixture geometry');
    requireProof(!store.acceptGeneration(oldStamp, { status: 'success', result: first.response.result }), 'Reopen accepted an old success');
    requireProof(!store.acceptGeneration(oldStamp, { status: 'failure', error: 'old error' }), 'Reopen accepted an old failure');
    const reopened = await computeCurrent();
    requireProof(same(reopened.exported, first.exported), 'Save/reopen changed exact NC output');
    const otherToolId = targetToolId === 'em8' ? 'em6' : 'em8';
    editTool(otherToolId);
    expectStaleExport(store, 'tool-edit', transitions);
    requireProof(!store.acceptGeneration(reopened.response, { status: 'success', result: reopened.response.result }), 'An edit accepted a stale result');
    requireProof(store.undo(), 'Tool edit could not be undone');
    expectStaleExport(store, 'undo', transitions);
    requireProof(store.fingerprint === savedFingerprint, 'Undo did not restore saved intent');
    // An edit interrupts an actual engine request, even before a result arrives.
    const pending = computeCurrent();
    const cancelled = pending.then(() => ({ accepted: true }), (error) => ({ error }));
    editTool(otherToolId);
    const interrupted = await cancelled;
    requireProof(interrupted.error?.name === 'AbortError', 'A document edit did not cancel pending compute', { error: interrupted.error?.message });
    requireProof(store.undo(), 'Interrupted edit could not be undone');
    expectStaleExport(store, 'pending-edit-and-undo', transitions);
    const final = await computeCurrent();
    requireProof(same(final.exported, first.exported), 'Undo/regeneration changed exact NC output');
    const freshStore = ProjectStore.open(saved);
    const freshStamp = freshStore.beginGeneration(oldStamp.requestId);
    requireProof(freshStamp.generationId !== oldStamp.generationId
      && !freshStore.acceptGeneration(oldStamp, { status: 'success', result: first.response.result }), 'A same-document open reused the old generation nonce');
    requireProof(await hash(bytes) === sourceSha256, 'Compute detached or changed source bytes');
    const buildAfter = await fetch(new URL('../build-info.json', import.meta.url)).then((response) => response.json());
    requireProof(buildAfter.kernel_source_sha256 === buildInfo.kernel_source_sha256
      && buildAfter.wasm_sha256 === buildInfo.wasm_sha256, 'The build changed during the project proof');
    const programs = await Promise.all(final.exported.map(async (program) => ({ ...program, sha256: await hashText(program.nc) })));
    const exportReport = await getCurrentLinuxCNCExportReport(store);
    requireProof(exportReport.programs.every((program, index) => program.ncSha256 === programs[index].sha256), 'Companion report did not hash exact current NC');
    const paths = buildCurrentToolpathGeometry(store);
    const bundle = await getCurrentLinuxCNCExportBundle(store);
    let bundleDownloadRequest = null;
    if (downloadBundle) {
      const filename = `chipwise-checked-run-proof-${Date.now()}.zip`;
      const url = URL.createObjectURL(new Blob([bundle.bytes], { type: bundle.mimeType }));
      const anchor = document.createElement('a'); anchor.href = url; anchor.download = filename;
      document.body.append(anchor); anchor.click(); anchor.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10000);
      bundleDownloadRequest = { filename, sha256: bundle.sha256, bytes: bundle.bytes.length,
        entries: bundle.entries, stamp: bundle.stamp };
    }
    return { engine: 'real-step2cam-camlib-wasm', buildInfo, wasmSha256, sourceSha256,
      projectId: store.document.id, finalRevision: store.revision, finalFingerprint: store.fingerprint,
      facingCorrection: { operationId: facingId, toolId: targetToolId, origin: corrected.origin },
      fixtureIds, exactFixtureGeometryPreserved: true, sourceBytesPreserved: true,
      savedProject: store.save(), savedRevisionBeforeReopen: JSON.parse(saved).revision,
      programs, exportReport, transitions,
      bundle: { filename: bundle.filename, sha256: bundle.sha256, bytes: bundle.bytes.length, entries: bundle.entries },
      bundleDownloadRequest,
      toolpathGeometry: { basis: paths.basis, coordinateSpace: paths.coordinateSpace, segments: paths.moveCodes.length,
        postedMotions: paths.motions.length, operationAttribution: paths.programs.map((program) => program.operationAttribution),
        maxSampleChordErrorMm: paths.maxSampleChordErrorMm, maxEndpointRoundingMm: paths.maxEndpointRoundingMm,
        bounds: paths.bounds, omissions: paths.omissions },
      verification: final.response.result.programs.map((program) => ({ setup: program.setup, motions: program.motions,
        checks: program.checks, verification: program.verification })),
      staleSuccessRejected: true, staleFailureRejected: true, pendingEditCancelled: true,
      sameDocumentOpenNonceRejected: true, exactNcStableAcrossReopenAndUndo: true,
      manualHoleClearance: { tested: false, reason: 'This proof exercises an existing facing-tool correction; manual-hole clearance has a separate regression gate.' },
      limitations: sample.limitations };
  } finally { unsubscribe(); client.dispose(); }
}

/** A moved/manual through-hole cannot inherit an unmeasured exit-clearance claim. */
export async function runManualExitClearanceProof({ sampleURL = new URL('../samples/vise-plate.json', import.meta.url),
  libraryURL = new URL('../tools.json', import.meta.url) } = {}) {
  const adapter = await import('../project/detector-adapter.js');
  const [sample, library, buildInfo] = await Promise.all([
    fetch(sampleURL).then((response) => response.json()), fetch(libraryURL).then((response) => response.json()),
    fetch(new URL('../build-info.json', import.meta.url)).then((response) => response.json()),
  ]);
  requireProof(buildInfo.compute_artifacts, 'Manual clearance proof requires real WASM');
  const bytes = await fetch(new URL(sample.source.url, sampleURL)).then((response) => response.arrayBuffer());
  const sourceSha256 = await hash(bytes);
  requireProof(sourceSha256 === sample.source.sha256, 'Manual clearance proof source checksum mismatch');
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  const client = createComputeClient({ workerBudget: 1 });
  try {
    const detected = (await client.compute({ name: sample.source.name, bytes, library,
      projectRevision: 0, projectFingerprint: sourceSha256, sourceHash: sourceSha256 })).result;
    const { store, bindings } = adapter.createDetectedProject({
      source: { filename: sample.source.name, contentHash: `sha256:${sourceSha256}`, selectedPart: String(detected.analysis.binding.part) },
      analysis: detected.analysis, plan: detected.plan, library, sample,
    });
    const operation = store.document.operations.find((candidate) => {
      const values = resolvedValues(candidate);
      return values.kind === 'holes' && values.bottom === 'through' && candidate.featureIds.length === 1 && values.diameter === 4.2;
    });
    requireProof(operation, 'Canonical sample has no single 4.2 mm through-hole to repair');
    const featureId = operation.featureIds[0];
    const original = resolvedValues(operation);
    const center = [original.centers[0][0] - 5, original.centers[0][1]];
    store.transact('Move a through-hole with unknown exit clearance', (draft) => {
      for (const candidate of draft.operations) candidate.enabled = candidate.id === operation.id;
      const feature = draft.features.find((candidate) => candidate.id === featureId);
      setManualGeometry(feature, { ...feature.geometry, entityKeys: [], definition: {
        kind: 'hole', units: 'mm', space: 'setup', setupId: operation.setupId,
        diameter: original.diameter, center, top_z: original.top_z, bottom_z: original.bottom_z,
        bottom: 'through', exit_clear_mm: null,
      } });
      setOverride(draft.operations.find((candidate) => candidate.id === operation.id), 'toolId', 'drill4.2');
    });
    const compute = async () => {
      const stamp = store.beginGeneration();
      const response = await client.compute({ stamp, project: store.document,
        plan: adapter.resolveDetectedPlan(store.document, bindings, stamp),
        library: adapter.libraryFromProject(store.document), analysis: detected.analysis, mesh: detected.mesh });
      requireProof(store.acceptGeneration(response, { status: 'success', result: response.result }), 'Manual-hole result failed its current project gate');
      return response;
    };
    const unknown = await compute();
    const refusal = unknown.result.operationOutcomes.find((outcome) => outcome.id === operation.id);
    requireProof(refusal?.status === 'refused' && /exit|clearance/i.test(refusal.reason ?? '')
      && unknown.result.export.eligible === false && unknown.result.programs.length === 0,
    'Unknown manual through-hole exit clearance was not explicitly refused', { outcome: refusal, status: unknown.result.status, export: unknown.result.export });
    try { getCurrentLinuxCNCPrograms(store); throw new Error('Unknown manual clearance authorized export'); }
    catch (error) { requireProof(error.code === 'EXPORT_INELIGIBLE', 'Unknown manual clearance export did not fail closed', { message: error.message }); }
    store.transact('Provide explicit nominal exit clearance', (draft) => {
      draft.features.find((feature) => feature.id === featureId).geometry.definition.exit_clear_mm = 9;
    });
    const measured = await compute();
    const generated = measured.result.operationOutcomes.find((outcome) => outcome.id === operation.id);
    requireProof(generated?.status === 'generated' && measured.result.status === 'complete',
      'Explicit manual-hole exit clearance did not produce a checked operation', { outcome: generated, postError: measured.result.post_error });
    const programs = getCurrentLinuxCNCPrograms(store);
    requireProof(programs.length > 0, 'Explicit manual-hole clearance generated no exportable NC');
    return { engine: 'real-step2cam-camlib-wasm', buildInfo, sourceSha256,
      featureId, operationId: operation.id, center, unknownExitClearance: { refused: true, reason: refusal.reason, exportEligible: false },
      explicitNominalExitClearanceMm: 9, explicitClearanceGenerated: true,
      programs: await Promise.all(programs.map(async (program) => ({ setup: program.setup, sha256: await hashText(program.nc) }))),
      verification: measured.result.programs.map((program) => program.verification),
      limitations: ['The 9 mm exit bound is an explicit nominal input for this modeled sample, not a measured physical clearance.',
        'Independent fixture/full-assembly checks still run; these diagnostics do not establish a calibrated machining setup.'] };
  } finally { client.dispose(); }
}
