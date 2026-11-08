// A held drag belongs to one result (artifact) and one basis. If the displayed result is retired
// or replaced (edit, scenario, live generate) or the basis changes while the pointer is held, the
// drag and its resume latch end at once: later moves/release can't seek the new result or resume
// its playback. A drag on the same result stays stable and release/play still work.
//   nix develop -c node --test apps/web/tests/drag-retirement.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { load, openSession } from "./site.mjs";

const dom = installFakeDom();
const { createApp } = await load("src/ui/app.js");
const L = await load("src/model/labels.js");
const viewport = new Proxy({}, { get: () => () => {} });
let t = 5000;
const frame = (ms = 20) => { t += ms; dom.flush(t, 1); };
const frames = (n) => { for (let i = 0; i < n; i++) frame(); };

test("a held drag can't seek or resume into a retired or replaced result or a new basis; same-result drags still work", async () => {
  const session = await openSession();
  let releaseCompute = null;
  session.createClient = () => ({
    compute: (input) => new Promise((resolve) => { releaseCompute = () => resolve({ ...input.stamp, result: session.scenario.result }); }),
    invalidate() {}, cancel() {}, dispose() {},
  });
  const app = createApp({ session, viewport, params: new URLSearchParams() });
  const { track } = app.scrubber.elements;
  track.__rect = { left: 292, top: 760, width: 692, height: 48 };
  dom.resize();
  dom.flush(t);
  const bandsOf = () => app.scrubber.elements.layer.children.filter((el) => el.classList.contains("band"));
  const xIn = (i, f) => { const el = bandsOf()[i]; return track.__rect.left + parseFloat(el.style.left) + f * parseFloat(el.style.width); };
  const press = (id, x) => track.dispatchEvent(dom.event("pointerdown", { clientX: x, pointerId: id, target: bandsOf()[1] }));
  const move = (id, x) => track.dispatchEvent(dom.event("pointermove", { clientX: x, pointerId: id }));
  const up = (id, x) => track.dispatchEvent(dom.event("pointerup", { clientX: x, pointerId: id }));
  const snapshot = () => ({ ...app.state.cursor });
  const facing = session.document.operations.find((op) => L.opKind(op) === "facing");

  // Same result: drag while playing pauses, release resumes and playback advances.
  app.play(); frame();
  press(30, xIn(1, 0.2));
  assert.equal(app.state.playing, false);
  move(30, xIn(1, 0.4)); up(30, xIn(1, 0.4));
  assert.equal(app.state.playing, true, "same-result release resumes");
  const resumedAt = snapshot();
  frames(5);
  assert.notDeepEqual(snapshot(), resumedAt, "and advances");
  app.pause();

  // 1. An edit retires the recorded result while the pointer is held during playback.
  app.play(); frame();
  press(31, xIn(1, 0.3));
  assert.ok(app.scrubber.dragging);
  session.setTool(facing.id, "em6");
  assert.equal(session.freshness, "stale");
  assert.equal(app.scrubber.dragging, false, "retired synchronously with the result");
  assert.equal(app.state.playing, false);
  let held = snapshot();
  move(31, xIn(1, 0.9)); up(31, xIn(1, 0.9)); frames(6);
  assert.deepEqual(snapshot(), held, "no stale seek after retirement");
  assert.equal(app.state.playing, false, "no resume after retirement");

  // 2. A scenario replacement during a held drag.
  session.revert(); dom.flush(t);
  assert.equal(session.freshness, "recorded");
  app.play(); frame();
  press(32, xIn(1, 0.3));
  session.useScenario("no-parallels");
  assert.equal(app.scrubber.dragging, false);
  assert.equal(app.state.playing, false);
  held = snapshot();
  move(32, xIn(1, 0.95)); up(32, xIn(1, 0.95)); frames(6);
  assert.deepEqual(snapshot(), held, "the replacement result was not seeked with the old layout");
  assert.equal(app.state.playing, false);

  // 3. A live generation that completes while the pointer is held.
  session.useScenario("sample"); dom.flush(t);
  const generating = session.generate();
  assert.ok(session.pending);
  assert.equal(session.freshness, "recorded", "the recorded result stays displayed while generating");
  app.play(); frame();
  press(33, xIn(1, 0.3));
  move(33, xIn(1, 0.35));
  assert.ok(app.scrubber.dragging, "dragging the recorded result while the engine runs");
  releaseCompute();
  assert.equal((await generating).status, "accepted");
  assert.equal(session.outcome.origin, "live");
  assert.equal(app.scrubber.dragging, false, "the arriving result retires the held drag");
  assert.equal(app.state.playing, false);
  held = snapshot();
  move(33, xIn(1, 0.9)); up(33, xIn(1, 0.9)); frames(6);
  assert.deepEqual(snapshot(), held, "no seek into the new live result");
  assert.equal(app.state.playing, false, "no resume of the new result's playback");

  // 4. A basis change during a held drag.
  dom.flush(t);
  press(34, xIn(1, 0.3));
  const motionsButton = app.scrubber.elements.bar.children.find((el) => el.classList.contains("seg")).children[1];
  motionsButton.dispatchEvent(dom.event("click", {}));
  assert.equal(app.state.basis, "motion");
  assert.equal(app.scrubber.dragging, false, "a new basis retires the held drag");
  held = snapshot();
  move(34, xIn(1, 0.9)); up(34, xIn(1, 0.9));
  assert.deepEqual(snapshot(), held, "no seek measured against the old basis");

  // 5. Afterwards, an ordinary same-result drag is stable and seeks; play works.
  dom.flush(t);
  const nodes = bandsOf();
  press(35, xIn(1, 0.2));
  for (let i = 1; i <= 10; i++) move(35, xIn(1, 0.2 + i * 0.05));
  assert.deepEqual(bandsOf(), nodes, "same-result drag keeps its nodes");
  up(35, xIn(1, 0.7));
  assert.notDeepEqual(snapshot(), held, "same-result drag seeks");
  const before = snapshot();
  app.play(); frames(5); app.pause();
  assert.notDeepEqual(snapshot(), before, "play advances");
  session.dispose();
});
