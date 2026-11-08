// Identity-specific native-NC oracle on an engine identity that the reviewed contract table covers.
// Fails for an unknown identity (never defaults). Real flow: served STEP bytes -> engine detection
// -> canonical project -> Generate with retained simulation.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-stock-domain-preview node --test --test-concurrency=1 apps/web/tests/native-oracle.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { liveSession, load } from "./live-helpers.mjs";
import { openSession, site } from "./site.mjs";
import { assertCanonical296, assertCanonicalWorkload, assertContract, assertWorkloadInputs, contractsFor, loadCanonical296, loadContracts,
  receiptCovers, siteIdentity, textSha256 } from "./native-oracle.mjs";

const L = await load("src/model/labels.js");

test("the explicit em6-facing workload reproduces this engine identity's reviewed native contract exactly", async (t) => {
  const table = loadContracts();
  assertWorkloadInputs(table, assert);
  const contracts = contractsFor(table);
  assert.equal(contracts.length, 1, `exactly one reviewed contract for ${JSON.stringify(siteIdentity())}`);
  const [contract] = contracts;
  assert.equal(contract.operations[0].toolId, "em6", "the reviewed contract is the em6-facing workload");

  const s = await liveSession();
  // Automatic tools first: real acceptance and exact ZIP. This live-detection project is not the
  // canonical receipt's qualified input (that is the recorded sample project; see the next test).
  const auto = await s.generate();
  assert.equal(auto.status, "accepted", auto.error?.message);
  const autoProgram = s.result.programs[0];
  assert.notEqual(textSha256(autoProgram.nc), contract.ncSha256, "the automatic workload is a different program");
  const autoZip = await s.exportBundle();
  assert.deepEqual(autoZip.entries.map((e) => e.name), ["setup-1.ngc", "report.json"]);
  assert.ok(Buffer.from(autoZip.bytes).includes(Buffer.from(autoProgram.nc, "utf8")));

  // The exact saved workload of the contract: facing em6 by the user, all else automatic + enabled.
  const facing = s.document.operations.find((op) => L.opKind(op) === "facing");
  assert.ok(s.setTool(facing.id, "em6"));
  for (const op of s.document.operations) {
    assert.equal(op.enabled, true);
    assert.deepEqual(op.values.toolId ?? null, op.id === facing.id ? { user: "em6" } : null);
  }
  assert.deepEqual(s.document.setups[0].fixtures, s.sample.setup.fixtures, "the sample's three fixture solids");
  const run = await s.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  assertContract(assert, contract, { result: s.result, document: s.document, kindOf: L.opKind });

  // The retained native archive of the same result: ranges, motions, transform and stock box.
  const sim = s.outcome.simulation;
  assert.equal(sim.status, "ready", sim.reason);
  const nt = sim.timeline;
  assert.equal(nt.frames.length, contract.motions);
  assert.deepEqual(nt.operationRanges.map((r) => [r.firstCompleted, r.lastCompleted, r.toolIds.join("+")]),
    contract.operations.map((o) => [o.start, o.end, o.toolId]));
  assert.deepEqual(nt.setupTransform, table.workload.setupTransform);
  const start = await s.seekStock({ completed: 0, fraction: 0 });
  assert.deepEqual({ min: start.stock.min, max: start.stock.max }, table.workload.stock);
  if (contract.finalDisplayStock) {
    const end = await s.seekStock({ completed: contract.motions, fraction: 0 });
    assert.deepEqual(end.stock.nativeGrid, contract.finalDisplayStock.nativeGrid);
    assert.deepEqual(end.stock.dimensions, contract.finalDisplayStock.displayGrid);
  }

  // The checked ZIP carries exactly that NC.
  const zip = await s.exportBundle();
  const ngc = zip.entries.find((e) => e.name === "setup-1.ngc");
  assert.ok(ngc);
  assert.ok(Buffer.from(zip.bytes).includes(Buffer.from(s.result.programs[0].nc, "utf8")));
  t.diagnostic(`native-NC oracle ${contract.id}: ${contract.motions} motions, NC ${contract.ncSha256} matched`);
  s.dispose();
});

test("the canonical automatic workload (receipt-qualified recorded project) reproduces the reviewed 296 NC exactly", async (t) => {
  const canonical = loadCanonical296();
  assert.ok(receiptCovers(canonical.receipt), `the canonical receipt covers ${JSON.stringify(siteIdentity())}`);
  const s = await openSession({ live: true });
  assert.equal(s.store.canUndo, false, "the recorded sample project, unedited");
  assertCanonicalWorkload(assert, canonical.receipt, { recordingBytes: readFileSync(join(site, "fixtures/recorded-plate.json")), projectText: s.scenario.project });
  const run = await s.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  assert.equal(s.freshness, "current");
  assertCanonical296(assert, canonical, { result: s.result, document: s.document, kindOf: L.opKind });
  // Its retained native archive agrees with the receipt's operation endpoints and tools.
  const sim = s.outcome.simulation;
  assert.equal(sim.status, "ready", sim.reason);
  assert.equal(sim.timeline.frames.length, canonical.receipt.motions);
  assert.deepEqual(sim.timeline.operationRanges.map((r) => r.lastCompleted), canonical.receipt.operationEndpoints);
  assert.deepEqual(sim.timeline.operationRanges.map((r) => r.toolIds.join("+")), canonical.receipt.tools);
  const zip = await s.exportBundle();
  assert.deepEqual(zip.entries.map((e) => e.name), ["setup-1.ngc", "report.json"]);
  assert.ok(Buffer.from(zip.bytes).includes(Buffer.from(canonical.nc, "utf8")), "the checked ZIP carries the reviewed NC");
  // A stale edit retires it; the exact export is refused until regenerated.
  assert.ok(s.setEnabled(s.document.operations[0].id, false));
  assert.equal(s.outcome, null);
  await assert.rejects(() => s.exportBundle());
  t.diagnostic(`canonical-auto-em12-296: ${canonical.receipt.motions} motions, NC ${canonical.receipt.ncSha256} matched (fresh UI-flow execution; receipt provenance: prior native capture + reviewed Raster equivalence)`);
  s.dispose();
});
