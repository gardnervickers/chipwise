// Session ownership of feature corrections: one catalog per extraction, one editor per store, the
// native validator forwarding the helper's prefix request unchanged, the candidate busy/cancel
// identity, staleness and reentrant commits. The compute client here is a controllable fake and
// its replies are PROTOCOL-SHAPED fixtures (corrections-helpers.mjs), so these tests cover the
// host lifecycle only; actual native refusals/checks are in corrections-native-*.test.mjs.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-feature-host-preview node --test --test-concurrency=1 apps/web/tests/corrections-host.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { load, readJson } from "./site.mjs";
import { MISSED_HOLE, apply, deferredClients, hostSession, protocolResult, tick, until } from "./corrections-helpers.mjs";

const { ProjectStore } = await load("project/index.js");
const { libraryFromProject, resolveDetectedPlan } = await load("project/detector-adapter.js");
const { createFeatureCatalog } = await load("features/index.js");
const { contextKeyFor } = await load("src/ui/feature-corrections.js");

function spyGate(s) {
  const counts = { begin: 0, accept: 0 };
  const begin = s.store.beginGeneration.bind(s.store), accept = s.store.acceptGeneration.bind(s.store);
  s.store.beginGeneration = (...a) => { counts.begin++; return begin(...a); };
  s.store.acceptGeneration = (...a) => { counts.accept++; return accept(...a); };
  return counts;
}
function spyRequests(s) {
  const requests = [];
  const original = s._validateCorrection;
  s._validateCorrection = (request) => { requests.push(request); return original.call(s, request); };
  return requests;
}

test("one catalog per extraction and one editor per store; the validator forwards the prefix request unchanged and never touches the generation gate", async () => {
  const clients = deferredClients();
  const s = hostSession({ createClient: clients.factory });
  const catalog = s.catalog, editor = s.editor;
  assert.ok(catalog && !s.catalogError, s.catalogError);
  assert.equal(catalog.binding.sourceHash, s.document.source.contentHash, "source-qualified to the document's source");
  assert.equal(catalog.binding.partId, s.document.source.selectedPart);
  assert.deepEqual(catalog.extractionIdentity, { origin: "recorded", kernelSourceSha256: s.recording.engine.kernel_source_sha256,
    buildId: s.recording.engine.engine_build_id, wasmSha256: s.recording.engine.wasm_sha256 }, "the identity of the engine that extracted it");
  s.describeCorrection({}); s.setEnabled(s.document.operations[0].id, false); s.undo();
  assert.equal(s.catalog, catalog, "never rebuilt by describes or edits");
  assert.equal(s.editor, editor, "one editor for the store");
  const before = contextKeyFor({ document: s.document, catalog: s.catalog, setupId: s.setupId });
  assert.equal(s.setupId, s.document.setups[0].id, "the explicit existing setup ID");

  const gate = spyGate(s), requests = spyRequests(s);
  const ops = s.document.operations;
  const target = { operationId: ops[2].id };
  const running = apply(s, target, "assign-operation", { toolId: "drill4" });
  await until(() => clients.calls.length === 1, "the preflight compute");
  const [request] = requests;
  const { input } = clients.calls[0];
  assert.equal(s.correctionChecking, true);
  // request.project and request.stamp are the helper's own objects, forwarded unchanged.
  assert.equal(input.project, request.project);
  assert.equal(input.stamp, request.stamp);
  assert.deepEqual(input.options, { preview: false }, "preview off and no simulation archive for a candidate");
  assert.deepEqual(input.library, libraryFromProject(request.project));
  assert.deepEqual(input.plan, resolveDetectedPlan(request.project, s.bindings, request.stamp));
  assert.equal(input.analysis, s.detection.analysis);
  assert.equal(input.mesh, s.detection.mesh);
  // The stamp identifies the ordered PREFIX; candidateFingerprint the FULL candidate.
  assert.equal(request.scope, "selected_setup_ordered_prefix");
  assert.deepEqual(request.project.operations.map((op) => op.id), ops.slice(0, 3).map((op) => op.id));
  assert.notEqual(request.stamp.projectFingerprint, request.candidateFingerprint);
  assert.equal(clients.clients.length, 1, "the Session's one client");

  // Serialized: a second Apply and a Generate are refused while the check runs.
  assert.equal((await apply(s, target, "assign-operation", { toolId: "drill5" })).code, "EDIT_PENDING");
  assert.equal((await s.generate()).status, "busy");
  assert.equal(clients.calls.length, 1);

  clients.calls[0].resolve({ result: protocolResult(input) });
  const result = await running;
  assert.equal(result.status, "applied", result.reason);
  assert.equal(result.validation.status, "native_checked", "the helper's gate accepted the protocol fixture (not engine evidence)");
  assert.deepEqual(gate, { begin: 0, accept: 0 }, "no beginGeneration/acceptGeneration for a preflight");
  assert.equal(s.store.generated, null, "a preflight is never the accepted generation");
  assert.equal(s.outcome, null, "the applied correction retired the recorded result");
  assert.equal(s.freshness, "stale");
  await assert.rejects(() => s.exportBundle(), "export stays blocked until a full Generate");
  assert.notEqual(contextKeyFor({ document: s.document, catalog: s.catalog, setupId: s.setupId }), before);
  // Only a fresh descriptor is current evidence; the receipt can describe a historical commit.
  assert.equal(s.describeCorrection(target).validation.status, "native_checked");
  s.undo();
  assert.equal(s.describeCorrection(target).validation.status, "not_validated");
  assert.equal(s.correction, null);
  s.dispose();
});

test("Generate and Apply are serialized both ways", async () => {
  const clients = deferredClients();
  const s = hostSession({ createClient: clients.factory });
  const generating = s.generate();
  assert.ok(s.pending);
  const document = s.document;
  const refused = await apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  assert.equal(refused.code, "GENERATION_PENDING");
  assert.equal(s.document, document, "nothing applied");
  assert.equal(clients.calls.length, 1, "no preflight beside a generation");
  s.cancel();
  assert.equal((await generating).status, "cancelled");
  s.dispose();
});

test("scoped cancel, transport failure and dispose never change intent or the generation state", async () => {
  const clients = deferredClients();
  const s = hostSession({ createClient: clients.factory });
  const document = s.document, revision = s.store.revision;
  // Cancel: only the check's worker stops.
  const cancelled = apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  await until(() => s.correctionChecking, "the check");
  assert.equal(s.cancelCorrection(), true);
  const c = await cancelled;
  assert.equal(c.status, "unavailable");
  assert.equal(c.code, "VALIDATION_CANCELLED");
  assert.equal(s.document, document);
  assert.equal(s.store.revision, revision);
  assert.equal(clients.clients[0].cancelled, 1);
  assert.equal(s.pending, null);
  assert.equal(s.freshness, "recorded", "the displayed result is untouched (Session.cancel was not used)");
  assert.equal(s.correction, null);
  assert.equal(s.cancelCorrection(), false, "nothing left to cancel");

  // A transport failure is not a refusal: nothing is saved.
  const failing = apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  await until(() => clients.calls.length === 2, "the second check");
  clients.calls[1].reject(Object.assign(new Error("worker died"), { code: "WORKER_DIED" }));
  const f = await failing;
  assert.equal(f.code, "WORKER_DIED");
  assert.match(f.reason, /couldn't run the correction check/);
  assert.equal(s.document, document);

  // Dispose during a check.
  const disposed = apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  await until(() => s.correctionChecking, "the third check");
  s.dispose();
  const d = await disposed;
  assert.equal(d.status, "unavailable");
  assert.ok(["VALIDATION_CANCELLED", "STALE_EDIT"].includes(d.code), d.code);
  assert.equal(s.document, document, "a disposed session commits nothing");
});

test("stale contexts: edit, undo, identical reopen, catalog, setup and store replacement; a check is never replayed", async () => {
  const clients = deferredClients();
  const s = hostSession({ createClient: clients.factory });
  const op = s.document.operations[0];
  const values = { toolId: "em8" };
  const stale = async (token) => s.applyCorrection({ token, action: "assign-operation", values });

  let token = s.describeCorrection({ operationId: op.id }).token;
  s.setEnabled(s.document.operations[4].id, false);
  assert.equal((await stale(token)).code, "STALE_EDIT", "after an edit");

  token = s.describeCorrection({ operationId: op.id }).token;
  s.setEnabled(s.document.operations[4].id, true); s.undo();
  assert.equal((await stale(token)).code, "STALE_EDIT", "edit then undo restores the fingerprint, not the context");

  token = s.describeCorrection({ operationId: op.id }).token;
  s.store.reopen(s.store.save());
  assert.equal((await stale(token)).code, "STALE_EDIT", "identical reopen");

  // An edit while the check runs: the check is retired, the user's edit stays, nothing replays.
  const running = s.applyCorrection({ token: s.describeCorrection({ operationId: op.id }).token, action: "assign-operation", values });
  await until(() => s.correctionChecking, "the check");
  assert.equal(s.document.operations[4].enabled, false);
  assert.ok(s.setEnabled(s.document.operations[4].id, true), "a real edit while the check runs");
  const r = await running;
  assert.equal(r.status, "unavailable");
  assert.ok(["VALIDATION_CANCELLED", "STALE_EDIT"].includes(r.code), r.code);
  assert.equal(s.document.operations[4].enabled, true, "the user's edit stays");
  assert.equal(s.document.operations[0].values.toolId?.user, undefined, "the correction was not committed");
  assert.equal(clients.calls.length, 1, "and not retried");

  // A new extraction identity (re-recognition) invalidates tokens; a foreign source can't be edited.
  token = s.describeCorrection({ operationId: op.id }).token;
  s.catalog = createFeatureCatalog({ analysis: s.detection.analysis, mesh: s.detection.mesh, extractionIdentity: s.catalog.extractionIdentity });
  assert.equal((await stale(token)).code, "STALE_EDIT", "catalog replaced");
  const own = s.catalog;
  s.catalog = createFeatureCatalog({ analysis: { ...structuredClone(s.detection.analysis), binding: { ...s.detection.analysis.binding, source_sha256: "f".repeat(64) } } });
  assert.equal(s.describeCorrection({ operationId: op.id }).unavailable.code, "SOURCE_UNAVAILABLE");
  s.catalog = own;

  // Setup selection.
  token = s.describeCorrection({ operationId: op.id }).token;
  Object.defineProperty(s, "setupId", { get: () => "setup-not-in-project", configurable: true });
  assert.equal(s.describeCorrection({ operationId: op.id }).unavailable.code, "SETUP_UNAVAILABLE");
  assert.equal((await stale(token)).code, "STALE_EDIT", "a token from another setup selection");
  delete s.setupId;

  // A replaced store gets a new editor; the old one is disposed with its tokens.
  const oldEditor = s.editor;
  const oldToken = oldEditor.describe({ operationId: op.id }).token;
  s.store = ProjectStore.open(s.store.save());
  assert.notEqual(s.editor, oldEditor);
  assert.equal((await oldEditor.apply({ token: oldToken, action: "assign-operation", values })).code, "STALE_EDIT");
  assert.equal((await stale(oldToken)).code, "STALE_EDIT", "the new editor doesn't know old tokens");
  s.dispose();
});

test("reentrant commit: a subscriber's edit is preserved and the receipt claims no validation; structured refusals survive unparsed", async () => {
  const clients = deferredClients({ auto: (input) => protocolResult(input) });
  const s = hostSession({ createClient: clients.factory });
  const first = s.document.operations[0];
  let reentered = false;
  const stop = s.store.subscribe(() => {
    if (!reentered && s.document.features.some((f) => f.geometry?.selection === "manual")) { reentered = true; s.setEnabled(first.id, false); }
  });
  const result = await apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  stop();
  assert.equal(result.status, "applied", result.reason);
  assert.equal(reentered, true);
  assert.equal(result.validation.status, "not_validated", "never a stale native_checked");
  assert.equal(s.document.operations.find((o) => o.id === first.id).enabled, false, "the listener's edit is kept");
  assert.ok(s.document.features.some((f) => f.id === result.featureId), "and the correction committed");
  assert.equal(s.describeCorrection({ featureId: result.featureId, operationId: result.operationId }).validation.status, "not_validated");

  // A structured native refusal is kept as the engine gave it (no string parsing in the host).
  const obstruction = { kind: "fixture", objectId: "jaw-front", part: "holder", witness: { tipMm: [1, 2, 3] } };
  const refusing = deferredClients({ auto: (input) => protocolResult(input, { refuse: { id: input.project.operations.at(-1).id, reason: "Holder contact with jaw-front at 3.4034 mm", obstruction } }) });
  const r = hostSession({ createClient: refusing.factory });
  const refused = await apply(r, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  assert.equal(refused.status, "applied");
  assert.equal(refused.validation.status, "unresolved");
  assert.equal(refused.validation.reason, "Holder contact with jaw-front at 3.4034 mm");
  assert.deepEqual(refused.validation.outcomes.map((o) => o.obstruction), [obstruction]);
  s.dispose(); r.dispose();
});

test("intent persists through save and reopen without any validation authority; no engine means no claimed check", async () => {
  const clients = deferredClients({ auto: (input) => protocolResult(input) });
  const s = hostSession({ createClient: clients.factory });
  const added = await apply(s, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  assert.equal(added.validation.status, "native_checked");
  assert.deepEqual(s.save(), { ok: true });
  const json = s.storage.getItem(s.storageKey);
  assert.doesNotMatch(json, /native_checked|candidateFingerprint|"validation"/, "validation is never persisted");
  assert.ok(s.reopenSaved());
  const target = { featureId: added.featureId, operationId: added.operationId };
  const feature = s.document.features.find((f) => f.id === added.featureId);
  assert.equal(feature.geometry.definition.exit_clear_mm, 9, "the intent persisted");
  assert.equal(s.describeCorrection(target).validation.status, "not_validated", "no validation carried over");
  assert.equal(s.store.generated, null);

  const none = hostSession({ buildInfo: { compute_artifacts: false } });
  assert.equal(none.liveAvailable, false);
  const unresolved = await apply(none, {}, "add-hole", { ...MISSED_HOLE, exit_clear_mm: 9 });
  assert.equal(unresolved.status, "applied");
  assert.equal(unresolved.validation.status, "unresolved");
  assert.match(unresolved.validation.reason, /no engine build/);
  s.dispose(); none.dispose();
  await tick();
});

test("the build ships the reviewed component and project helper bytes", () => {
  const build = readJson("build-info.json");
  assert.equal(build.module_source_sha256.project, "b6e739f4aba076b7b3f01217c5c1877ce4353e96ee08afdc05c1c60d51445dad");
  assert.equal(build.module_source_sha256.compute, "ebca1e5891836a60a8c92c521ec7c6aefe076db45d2ab2610834f49aac7f68bb");
  assert.equal(build.module_source_sha256.features, "b0d6c5dc1f3a60ee09dd45efba3cbb80d11aff42b9ff2dc4d25cfa661980dc62");
});
