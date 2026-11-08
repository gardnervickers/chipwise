// ACTUAL native preflight through the host: a manual pocket region with a tool the library doesn't
// have is refused by the engine and saved unresolved; assigning a real end mill reaches
// native_checked. A later applied correction retires the accepted result: export is blocked until
// the next full Generate.
//   nix develop -c env CHIPWISE_SITE=.cache/browser-builds/redesign-feature-host-preview node --test --test-concurrency=1 apps/web/tests/corrections-native-region.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { liveSession } from "./live-helpers.mjs";
import { apply } from "./corrections-helpers.mjs";

const disableAll = (draft) => { for (const op of draft.operations) op.enabled = false; };
const POCKET = { outer: [[40, 20], [64, 20], [64, 44], [40, 44]], holes: [], top_z: 0, floor_z: -3 };

test("manual region: missing tool refused, a valid tool native_checked; applied intent blocks export until a full Generate", async (t) => {
  const s = await liveSession({ edit: disableAll });
  const added = await apply(s, {}, "add-pocket-region", { ...POCKET, toolId: "not-in-library" });
  assert.equal(added.status, "applied", added.reason);
  assert.equal(added.validation.status, "unresolved", added.validation.reason);
  assert.notEqual(added.validation.outcomes?.[0]?.status, "generated", "the engine did not generate it");
  const target = { regionId: added.regionId, operationId: added.operationId };
  const assigned = await apply(s, target, "assign-operation", { toolId: "em6" });
  assert.equal(assigned.status, "applied", assigned.reason);
  assert.equal(assigned.validation.status, "native_checked", assigned.validation.reason);
  assert.equal(s.document.regions.find((r) => r.id === added.regionId).geometry.definition.kind, "polygon");

  const run = await s.generate();
  assert.equal(run.status, "accepted", run.error?.message);
  assert.equal(s.freshness, "current");
  const zip = await s.exportBundle();
  assert.ok(zip.bytes.length > 0);

  // Any applied correction is an ordinary edit: the accepted result and its export retire.
  const deeper = await apply(s, target, "assign-operation", { floor_z: -2 });
  assert.equal(deeper.status, "applied", deeper.reason);
  assert.equal(s.outcome, null);
  assert.equal(s.freshness, "stale");
  await assert.rejects(() => s.exportBundle(), "blocked until a full Generate");
  const again = await s.generate();
  assert.equal(again.status, "accepted", again.error?.message);
  await s.exportBundle();
  t.diagnostic(`manual pocket: unknown tool unresolved, em6 native_checked (${deeper.validation.status} after floor change); export only after Generate`);
  s.dispose();
});
