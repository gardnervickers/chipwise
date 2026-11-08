// The demo checks over the shared plate/vise sample (the frozen plate.step analysis): suggested
// fixes must name a tool that actually suits the feature, never a shared operation's other tool.
// Run: CHIPWISE_PROJECT_DIR=<checkout>/packages/project node --test apps/web/tests/plate-demo.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { FakeTimers, MemoryStorage, checkoutDir, load } from "./harness.mjs";

const { buildPlatePart } = await load("src/core/sample-part.js");
const { param, operationLabel } = await load("src/core/model.js");
const { createDemoCompute } = await load("src/core/compute-demo.js");
const { runDemoChecks } = await load("src/core/checks.js");
const { renderIssue, renderLegend } = await load("src/ui/panels.js");
const { Workspace } = await load("src/core/workspace.js");

const read = (path) => JSON.parse(readFileSync(join(checkoutDir, path), "utf8"));
const part = buildPlatePart(read("tests/fixtures/browser-cam/vise-plate.json"), read("tests/fixtures/plate.analysis.json"), read("tests/fixtures/plate.mesh.json"));

async function workspace() {
  const timers = new FakeTimers();
  const storage = new MemoryStorage();
  storage.setItem("chipwise.web.view.v1", JSON.stringify({ autoCheck: true, autoPreview: false }));
  const ws = new Workspace({ part, compute: createDemoCompute({ part, timers, now: timers.now }), storage, timers, now: timers.now });
  await timers.advance(2000);
  assert.equal(ws.check.status, "current");
  return { ws, timers };
}
const holes = (ws, d) => [...ws.ctx.features.values()].filter((f) => f.family === "hole" && f.dims.diameter === d);
const uncoveredIssue = (ws, f) => ws.issues.find((i) => i.key === `feature-uncovered|${f.id}`);
const toolOf = (ws, op) => param(ws.ctx, op, "tool").value;

test("plate holes have distinct, positioned labels", () => {
  const labels = [...part.features.values()].filter((f) => f.family === "hole").map((f) => f.label);
  assert.ok(labels.length > 6);
  assert.equal(new Set(labels).size, labels.length, labels.join(" | "));
  for (const l of labels) assert.match(l, /^Hole \d+ ⌀[\d.]+ \S+ · X-?[\d.]+ Y-?[\d.]+$/);
});

test("a missed ⌀4.2 hole is never added to the ⌀6.6 drill; the fix adds a ⌀4.2 drill operation", async () => {
  const { ws, timers } = await workspace();
  const small = holes(ws, 4.2);
  assert.ok(small.length >= 1, "the plate has a ⌀4.2 hole");
  const drill66 = ws.doc.operations.find((o) => toolOf(ws, o) === "drill6.6");
  let issue = uncoveredIssue(ws, small[0]);
  assert.ok(issue, "the ⌀4.2 hole is reported uncovered");
  for (const s of issue.suggestions) {
    assert.ok(!(s.action.type === "assignFeature" && s.action.opId === drill66.id), `never "${s.label}"`);
    assert.ok(s.action.type !== "setParam", "a coverage fix never changes an operation's tool");
  }
  const add = issue.suggestions[0];
  assert.equal(add.id, "add");
  assert.equal(add.action.tool, "drill4.2");
  assert.match(add.label, /⌀4\.2 drill/);
  assert.equal(issue.suggestions.filter((s) => s.id === "add" || s.id === "region").length, 1, "one add-operation suggestion");

  assert.ok(!renderIssue(ws, issue).includes("disabled"), "fixes are usable while the check is current");
  ws.do({ type: "renameProject", name: "Plate, renamed" });
  assert.match(renderIssue(ws, issue), /disabled title="Computed for r\d+; recheck first"/, "after an edit, older fixes wait for a recheck");
  assert.equal(ws.applySuggestion(issue.key, add.id).refused, "stale");
  await timers.advance(2000);
  issue = uncoveredIssue(ws, small[0]);
  const before = ws.doc.operations.length;
  assert.ok(ws.applySuggestion(issue.key, add.id).changed);
  assert.equal(ws.applySuggestion(issue.key, add.id).refused, "already-applied", "a repeated click does not add a second operation");
  assert.equal(ws.doc.operations.length, before + 1);
  const created = ws.doc.operations.at(-1);
  assert.equal(toolOf(ws, created), "drill4.2");
  assert.equal(toolOf(ws, drill66), "drill6.6", "the shared ⌀6.6 drill is unchanged");
  await timers.advance(2000);
  assert.ok(!uncoveredIssue(ws, small[0]));
  assert.ok(!ws.issues.some((i) => i.code === "drill-size"), ws.issues.map((i) => i.title).join("; "));
});

test("the assignment legend has its own class and says it is not a toolpath check", async () => {
  const { ws } = await workspace();
  const html = renderLegend(ws);
  assert.match(html, /class="lg lg-cov"/);
  assert.ok(!/class="lg cov"/.test(html), "the legend does not take the 10×10 swatch class");
  assert.match(html, /demo rules, toolpaths not checked/);
});

test("an existing operation whose tool suits the hole stays eligible", async () => {
  const { ws, timers } = await workspace();
  const [small] = holes(ws, 4.2);
  ws.do({ type: "addOperation", setupId: ws.doc.setups[0].id, kind: "drill", featureIds: [], tool: "drill4.2", name: "Spot ⌀4.2" });
  await timers.advance(2000);
  const op = ws.doc.operations.find((o) => operationLabel(ws.ctx, o) === "Spot ⌀4.2");
  const issue = uncoveredIssue(ws, small);
  assert.equal(issue.suggestions[0].id, "assign");
  assert.equal(issue.suggestions[0].action.opId, op.id);
  ws.applySuggestion(issue.key, "assign");
  await timers.advance(2000);
  assert.ok(!uncoveredIssue(ws, small));
  assert.ok(!ws.issues.some((i) => i.code === "drill-size" && i.target.id === op.id));
});

test("with no suitable tool in the library the issue says so instead of proposing one", async () => {
  const { ws } = await workspace();
  const [small] = holes(ws, 4.2);
  // An end mill that is not smaller than the hole cannot bore it; no ⌀4.2 drill: blocked.
  const doc = structuredClone(ws.doc);
  doc.snapshots.tools = doc.snapshots.tools.filter((t) => t.id !== "drill4.2" && !(t.type === "end_mill" && t.diameter < 4.2));
  const issue = runDemoChecks(doc, part).issues.find((i) => i.key === `feature-uncovered|${small.id}`);
  assert.ok(!issue.suggestions.some((s) => s.id === "add" || s.id === "assign"), issue.suggestions.map((s) => s.label).join("; "));
  assert.match(issue.detail, /No tool in the library can drill or helical bore it/);
});
