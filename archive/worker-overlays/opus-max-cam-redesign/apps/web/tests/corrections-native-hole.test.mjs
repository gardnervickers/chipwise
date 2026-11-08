// ACTUAL native preflight through the host (real WASM in an in-process worker, the real detection of
// the served STEP bytes, the Session-owned client): an explicit missed through hole is refused by
// the engine without a numeric exit clearance, then a fresh clearance reaches native_checked.
// Intent persists through save/reopen with no validation authority, and export needs a full
// Generate. As in the helper's own native case, the authoring starts on the declared incoming
// stock with no prior operation enabled (no cleared predecessor stock is invented).
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-feature-host-preview node --test --test-concurrency=1 apps/web/tests/corrections-native-hole.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { liveSession, load } from "./live-helpers.mjs";
import { MISSED_HOLE, apply, memoryStorage } from "./corrections-helpers.mjs";

const { libraryFromProject } = await load("project/detector-adapter.js");
const disableAll = (draft) => { for (const op of draft.operations) op.enabled = false; };

test("real missed-hole refusal, then a fresh clearance is native_checked; save/reopen keeps intent without validation authority", async (t) => {
  const s = await liveSession({ edit: disableAll });
  s.storage = memoryStorage();
  const counts = { begin: 0, accept: 0 };
  const begin = s.store.beginGeneration.bind(s.store), accept = s.store.acceptGeneration.bind(s.store);
  s.store.beginGeneration = (...a) => { counts.begin++; return begin(...a); };
  s.store.acceptGeneration = (...a) => { counts.accept++; return accept(...a); };
  const client = s._ensureClient();
  const inputs = [];
  const compute = client.compute.bind(client);
  client.compute = (input) => { inputs.push(input); return compute(input); };
  const requests = [];
  const validate = s._validateCorrection;
  s._validateCorrection = (request) => { requests.push(request); return validate.call(s, request); };

  const added = await apply(s, {}, "add-hole", MISSED_HOLE);
  assert.equal(added.status, "applied", added.reason);
  assert.equal(added.validation.status, "unresolved", "the engine refused it, so the intent is saved unresolved");
  assert.match(added.validation.reason, /numeric exit_clear_mm/, "the engine's own refusal");
  assert.equal(inputs.length, 1);
  assert.equal(inputs[0].project, requests[0].project, "the prefix project, unchanged");
  assert.equal(inputs[0].stamp, requests[0].stamp, "the prefix stamp, unchanged");
  assert.deepEqual(inputs[0].options, { preview: false });
  assert.deepEqual(inputs[0].library, libraryFromProject(requests[0].project));
  assert.equal(inputs[0].analysis, s.detection.analysis, "the actual detection");
  assert.deepEqual(counts, { begin: 0, accept: 0 }, "no generation gate for a preflight");
  assert.equal(s.store.generated, null);
  await assert.rejects(() => s.exportBundle(), "no export authority from a preflight");

  const target = { featureId: added.featureId, operationId: added.operationId };
  const fixed = await apply(s, target, "correct-hole", { exit_clear_mm: 9 });
  assert.equal(fixed.status, "applied", fixed.reason);
  assert.equal(fixed.validation.status, "native_checked", fixed.validation.reason);
  assert.equal(inputs.length, 2);
  assert.equal(inputs[1].stamp, requests[1].stamp);
  assert.notEqual(requests[1].stamp.requestId, requests[0].stamp.requestId);
  assert.equal(fixed.validation.outcomes[0].status, "generated");
  assert.equal(s.describeCorrection(target).validation.status, "native_checked", "fresh descriptor evidence for this document");
  assert.deepEqual(counts, { begin: 0, accept: 0 });
  await assert.rejects(() => s.exportBundle(), "still no export until a full Generate");

  // Save and reopen: intent stays, validation doesn't.
  assert.deepEqual(s.save(), { ok: true });
  assert.doesNotMatch(s.storage.getItem(s.storageKey), /native_checked|candidateFingerprint/);
  assert.ok(s.reopenSaved());
  assert.equal(s.describeCorrection(target).validation.status, "not_validated");
  assert.equal(s.document.features.find((f) => f.id === added.featureId).geometry.definition.exit_clear_mm, 9);

  // Only a full Generate through the store gate authorizes the exact export.
  const run = await s.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  assert.deepEqual(counts, { begin: 1, accept: 1 });
  assert.equal(s.result.operationOutcomes.find((o) => o.id === added.operationId).status, "generated");
  const zip = await s.exportBundle();
  assert.ok(Buffer.from(zip.bytes).includes(Buffer.from(s.result.programs[0].nc, "utf8")));
  t.diagnostic(`missed hole: engine refusal without exit clearance, native_checked with 9 mm; ${s.result.programs[0].motions} motions after Generate`);
  s.dispose();
});
