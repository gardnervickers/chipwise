// Runs the real createApp over the real recording with a fake DOM (fake-dom.mjs) and a recording
// fake viewport. It exercises the JavaScript paths: one authoritative cursor, selection following
// the playhead, native-style drags on the persistent track, playback lifecycle and edits. It does
// not lay out or paint and is no substitute for the trusted browser capture.
//   nix develop -c node --test apps/web/tests/app-dom.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { BAD_TEXT, load, openSession } from "./site.mjs";

const dom = installFakeDom();
const { createApp } = await load("src/ui/app.js");
const L = await load("src/model/labels.js");
const T = await load("src/model/timeline.js");

const viewportCalls = [];
let lastPose = null;
const viewport = new Proxy({}, { get: (_, name) => (...args) => { viewportCalls.push(name); if (name === "setPose") lastPose = { pose: args[0], tool: args[1] }; } });
// Synthetic document-level click: target.closest(selector) answers from a table.
const click = (table) => { for (const fn of document.listeners.click ?? []) fn({ target: { closest: (sel) => table[sel] ?? null }, preventDefault() {} }); };
const key = (k, extra = {}) => { for (const fn of document.listeners.keydown ?? []) fn({ key: k, target: { closest: () => null }, preventDefault() {}, shiftKey: false, metaKey: false, ctrlKey: false, altKey: false, ...extra }); };
const text = () => ["hdr", "side", "insp", "status", "view-ui", "dock", "layer"].map((id) => document.getElementById(id).textContent).join("\n");
const raw = () => ["hdr", "side", "insp", "status", "view-ui", "layer"].map((id) => document.getElementById(id).innerHTML).join("\n");

let t = 1000;
const frame = (ms = 16) => { t += ms; dom.flush(t, 1); };

test("one cursor drives clock, playhead, row, readout, inspector and tool through jumps, drags, play and steps", async () => {
  const session = await openSession();
  const app = createApp({ session, viewport, params: new URLSearchParams() });
  const { track } = app.scrubber.elements;
  track.__rect = { left: 292, top: 760, width: 692, height: 48 }; // the 1280-wide middle column
  dom.resize();
  dom.flush(t);
  const ops = session.document.operations;
  const tl = session.outcome.timeline;
  const clockOf = () => app.scrubber.elements.clock.textContent;
  const timeOf = () => app.context().source.valueAt("time", app.state.cursor);
  const expectAgreement = (opId, label) => {
    const ctx = app.context();
    assert.equal(ctx.curOpId, opId, `${label}: playhead operation`);
    assert.deepEqual(app.state.selection, { kind: "operation", id: opId }, `${label}: selection follows`);
    assert.equal(clockOf(), L.fmtDuration(timeOf()), `${label}: clock is the cursor`);
    const title = L.opTitle(session.document, ops.find((o) => o.id === opId), session.outcome.result);
    assert.ok(app.scrubber.elements.now.innerHTML.includes(title.replace("×", "&#215;")) || app.scrubber.elements.now.innerHTML.includes(title), `${label}: readout names ${title}`);
    if (lastPose.pose) assert.equal(lastPose.pose.operationId, opId, `${label}: tool pose`);
    const sideHtml = document.getElementById("side").innerHTML;
    assert.match(sideHtml, new RegExp(`class="row op-row[^"]*current[^"]*"[^>]*data-id="${opId}"`), `${label}: current row`);
    assert.match(document.getElementById("insp").innerHTML, new RegExp(`Operation ${ctx.opNumber(opId)} of`), `${label}: inspector`);
  };

  // Landing: roughing under the playhead, selected.
  assert.equal(app.state.workspace, "toolpaths");
  expectAgreement(ops[1].id, "landing");
  assert.ok(!BAD_TEXT.test(raw()), raw().match(new RegExp(`.{60}(${BAD_TEXT.source}).{40}`))?.[0]);

  // Click operation 5 in the list: the playhead jumps to its first proven tool position.
  click({ "[data-select]": { dataset: { select: "operation", id: ops[4].id } } });
  dom.flush(t);
  expectAgreement(ops[4].id, "op5 jump");
  assert.match(clockOf(), /^15:3\d$/);
  assert.equal(lastPose.tool?.id, "drill8");
  assert.ok(lastPose.pose?.point, "the drill is drawn at its approach, not hidden");

  // Native-style drag from Roughing to the 6.6 drill band, through the drill 4.2 band.
  const cum = tl.cum.time;
  const layer = app.scrubber.elements.layer;
  const bands = layer.children.filter((el) => el.classList.contains("band"));
  const xOf = (value) => {
    const i = tl.bands.findIndex((b) => value <= cum[b.end]);
    const el = bands[i];
    const left = parseFloat(el.style.left), w = parseFloat(el.style.width);
    return track.__rect.left + left + ((value - cum[tl.bands[i].start]) / (cum[tl.bands[i].end] - cum[tl.bands[i].start])) * w;
  };
  const from = xOf((cum[tl.bands[1].start] + cum[tl.bands[1].end]) / 2);
  const to = xOf((cum[tl.bands[3].start] + cum[tl.bands[3].end]) / 2);
  track.dispatchEvent(dom.event("pointerdown", { clientX: from, pointerId: 21, target: bands[1] }));
  expectAgreement(ops[1].id, "press in roughing");
  const seen = new Set();
  for (let i = 1; i <= 40; i++) {
    track.dispatchEvent(dom.event("pointermove", { clientX: from + ((to - from) * i) / 40, pointerId: 21 }));
    seen.add(app.context().curOpId);
    if (i % 10 === 0) frame(); // renders interleave with moves
    assert.ok(track.isConnected && app.scrubber.elements.track === track, "the captured track is never replaced");
    assert.ok(bands.every((el) => el.isConnected), "band nodes stay attached");
  }
  assert.ok(seen.has(ops[2].id) && seen.has(ops[3].id), "the playhead crossed into drill 4.2 and drill 6.6");
  expectAgreement(ops[3].id, "drag into the 6.6 drills");
  track.dispatchEvent(dom.event("pointerup", { clientX: to, pointerId: 21 }));
  dom.flush(t);
  assert.equal(app.scrubber.dragging, false);
  assert.equal(lastPose.tool?.id, "drill6.6");

  // Play advances; pause stops.
  const before = timeOf();
  app.togglePlay();
  for (let i = 0; i < 20; i++) frame(20);
  const during = timeOf();
  assert.ok(during > before + 1, `playback advanced ${before} -> ${during}`);
  app.togglePlay();
  frame(); frame();
  assert.equal(timeOf(), timeOf());
  const paused = timeOf();
  for (let i = 0; i < 5; i++) frame(20);
  assert.equal(timeOf(), paused, "paused stays put");

  // Scrubbing while playing pauses for the drag and resumes on release.
  app.togglePlay();
  frame();
  track.dispatchEvent(dom.event("pointerdown", { clientX: xOf(cum[tl.bands[1].start] + 30), pointerId: 22, target: bands[1] }));
  assert.equal(app.state.playing, false, "paused while scrubbing");
  track.dispatchEvent(dom.event("pointermove", { clientX: xOf(cum[tl.bands[1].start] + 60), pointerId: 22 }));
  track.dispatchEvent(dom.event("pointerup", { clientX: xOf(cum[tl.bands[1].start] + 60), pointerId: 22 }));
  assert.equal(app.state.playing, true, "resumed after release");
  const resumed = timeOf();
  for (let i = 0; i < 10; i++) frame(20);
  assert.ok(timeOf() > resumed, "and advances again");
  expectAgreement(app.context().curOpId, "after resume");
  app.togglePlay();

  // A lost capture never latches the timeline: play still works afterwards.
  track.dispatchEvent(dom.event("pointerdown", { clientX: xOf(cum[tl.bands[1].start] + 90), pointerId: 23, target: bands[1] }));
  track.dispatchEvent(dom.event("lostpointercapture", { pointerId: 23 }));
  assert.equal(app.scrubber.dragging, false);
  const stuck = timeOf();
  app.togglePlay();
  for (let i = 0; i < 10; i++) frame(20);
  assert.ok(timeOf() > stuck, "play advances after a lost capture");
  app.togglePlay();

  // Step and keyboard.
  const motion = app.state.cursor.completed;
  app.transport("next");
  assert.ok(app.state.cursor.completed >= motion);
  key("ArrowRight", { shiftKey: true });
  expectAgreement(app.context().curOpId, "next operation");

  // Workspaces render cleanly; edits retire the recorded result; revert restores it.
  for (const ws of ["features", "program", "toolpaths"]) {
    click({ "[data-ws]": { dataset: { ws } } });
    dom.flush(t);
    assert.ok(!BAD_TEXT.test(raw()), `${ws}: ${raw().match(new RegExp(`.{60}(${BAD_TEXT.source}).{40}`))?.[0]}`);
  }
  const facing = ops.find((op) => L.opKind(op) === "facing");
  session.setTool(facing.id, "em6");
  dom.flush(t);
  assert.equal(session.freshness, "stale");
  assert.ok(text().includes("Regenerate"));
  assert.equal(app.state.playing, false);
  click({ "[data-act]": { dataset: { act: "revert" }, tagName: "BUTTON" } });
  dom.flush(t);
  assert.equal(session.freshness, "recorded");

  // Setup notes are counted separately from issues and open the operation's notes.
  assert.match(document.getElementById("status").innerHTML, /4 setup notes/);
  assert.match(document.getElementById("status").innerHTML, /No issues/);
  click({ "[data-note-op]": { dataset: { noteOp: ops[3].id } } });
  dom.flush(t);
  expectAgreement(ops[3].id, "setup note Show");
  assert.match(document.getElementById("insp").innerHTML, /Setup note[\s\S]*2\.98 mm below the stock bottom/);
  assert.ok(!/2\.9828/.test(document.getElementById("insp").innerHTML.replace(/title="[^"]*"/g, "")), "displayed values are rounded; raw stays in the tooltip");

  // The refused scenario: stubs, issues, program.
  click({ "[data-scenario]": { dataset: { scenario: "no-parallels" } } });
  dom.flush(t);
  click({ "[data-ws]": { dataset: { ws: "program" } } });
  dom.flush(t);
  const all = text();
  for (const phrase of ["Refused", "Blocked", "Not configured", "Download checked run (.zip)", "Before you run"]) assert.ok(all.includes(phrase), phrase);
  assert.ok(!BAD_TEXT.test(raw()));
  session.dispose();
});
