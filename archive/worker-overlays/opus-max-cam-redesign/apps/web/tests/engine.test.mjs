// Live generation through the session with the REAL engine (WASM in-process, no browser).
//   nix develop -c node --test apps/web/tests/engine.test.mjs
// With an engine identity that has a reviewed native-NC contract, the explicit em6-facing
// workload must reproduce that contract exactly. The accepted23 recorder identity has no reviewed
// contract; it is named explicitly (historical evidence only). Any other identity fails.
import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { load, openSession, site } from "./site.mjs";
import { assertCanonical296, assertCanonicalWorkload, assertContract, contractsFor, loadCanonical296, loadContracts, receiptCovers, siteIdentity } from "./native-oracle.mjs";

const L = await load("src/model/labels.js");

test("Generate runs the real engine, goes through the store gate, and enables the exact export", async (t) => {
  const s = await openSession({ live: true });
  const table = loadContracts();
  const contracts = contractsFor(table);
  if (!contracts.length) {
    assert.equal(siteIdentity().kernelSourceSha256, s.recording.engine.kernel_source_sha256, "unknown engine identity: no reviewed native-NC contract and not the historical recorder");
    assert.equal(siteIdentity().wasmSha256, s.recording.engine.wasm_sha256);
    t.diagnostic("historical accepted23 recorder identity: no reviewed native-NC contract; acceptance/stale/ZIP checks only");
  }
  const first = await s.generate();
  assert.equal(first.status, "accepted", first.error?.message);
  assert.equal(s.freshness, "current");
  assert.equal(s.outcome.origin, "live");
  assert.ok(s.store.generated, "accepted through store.acceptGeneration");
  const tl = s.outcome.timeline;
  assert.equal(tl.bands.length, 5);
  assert.equal(tl.n, s.outcome.result.programs[0].motions);
  const liveNc = s.outcome.result.programs[0].nc;
  // The first generation is the canonical automatic workload: the recorded sample project, unedited.
  assert.ok(!contracts.some((c) => c.operations[0]?.toolId !== "em6"), "the em6 contracts don't claim the automatic workload");
  const canonical = loadCanonical296();
  if (receiptCovers(canonical.receipt)) {
    assert.equal(s.store.canUndo, false, "no edits before the canonical generation");
    assertCanonicalWorkload(assert, canonical.receipt, { recordingBytes: readFileSync(join(site, "fixtures/recorded-plate.json")), projectText: s.scenario.project });
    assertCanonical296(assert, canonical, { result: s.outcome.result, document: s.document, kindOf: L.opKind });
    t.diagnostic(`canonical automatic workload: ${canonical.receipt.motions} motions, NC ${canonical.receipt.ncSha256} matched (fresh UI-flow execution)`);
  } else {
    assert.ok(!contracts.length, "an identity with em6 contracts must also be covered by the canonical receipt");
    t.diagnostic("canonical 296 receipt does not cover this engine identity; historical recorder identity only");
  }
  const bundle = await s.exportBundle();
  assert.deepEqual(bundle.entries.map((e) => e.name), ["setup-1.ngc", "report.json"]);
  assert.ok(Buffer.from(bundle.bytes).includes(Buffer.from(liveNc, "utf8")));

  // An edit while generating cancels; the stale result can never be accepted.
  const facing = s.document.operations.find((op) => L.opKind(op) === "facing");
  const pending = s.generate();
  s.setTool(facing.id, "em6");
  assert.equal((await pending).status, "cancelled");
  assert.equal(s.freshness, "stale");
  await assert.rejects(() => s.exportBundle());
  const second = await s.generate();
  assert.equal(second.status, "accepted", second.error?.message);
  const facingTool = s.outcome.result.cuttingData.find((c) => c.operationId === facing.id)?.toolId;
  assert.equal(facingTool, "em6", "the engine used the user's facing tool");

  // Exact saved workload: facing em6 by the user, everything else automatic and enabled.
  for (const op of s.document.operations) {
    assert.equal(op.enabled, true);
    if (op.id === facing.id) assert.deepEqual(op.values.toolId, { user: "em6" });
    else assert.equal(op.values.toolId?.user ?? op.values.toolId?.tool ?? null, null, "automatic tool");
  }
  for (const contract of contracts) {
    assertContract(assert, contract, { result: s.outcome.result, document: s.document, kindOf: L.opKind });
    const zip = await s.exportBundle();
    assert.ok(Buffer.from(zip.bytes).includes(Buffer.from(s.outcome.result.programs[0].nc, "utf8")), "the ZIP holds the oracle NC");
    t.diagnostic(`native-NC oracle ${contract.id}: matched`);
  }
  s.dispose();
});
