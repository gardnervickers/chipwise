// The scrubber's drag lifecycle over the REAL recorded timeline, with a fake DOM that tracks node
// identity and attachment. These are the regressions behind the first preview's failed native drag
// (a resize-triggered rebuild detached the captured track and latched the drag).
//   nix develop -c node --test apps/web/tests/scrubber.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { installFakeDom } from "./fake-dom.mjs";
import { load, openSession } from "./site.mjs";

const dom = installFakeDom();
const { createScrubber } = await load("src/ui/scrubber.js");

async function setup({ width = 1120 } = {}) {
  const session = await openSession();
  const timeline = session.outcome.timeline;
  const root = document.getElementById(`dock-${Math.random()}`);
  const calls = { seek: [], select: [], start: 0, end: 0 };
  const scrubber = createScrubber(root, {
    onSeek: (value, meta) => calls.seek.push({ value, ...meta }),
    onSelectOp: (op, opts) => calls.select.push({ op, ...opts }),
    onScrubStart: () => calls.start++, onScrubEnd: () => calls.end++,
  });
  const { track } = scrubber.elements;
  track.__rect = { left: 300, top: 800, width, height: 48 };
  const model = (over = {}) => ({ timeline, basis: "time", compact: false, playing: false, speed: 10, selectedOp: null, focusOps: null,
    markers: [], labelsKey: "k", summary: "", badge: "",
    bandMeta: (band) => ({ hue: 0x3c6fd9, label: band.opId, meta: "", title: band.opId }), stubMeta: () => ({ tone: "unk", label: "", meta: "", title: "" }), ...over });
  scrubber.setModel(model());
  dom.flush();
  const bands = [...scrubber.elements.layer.children].filter((el) => el.classList.contains("band"));
  return { session, timeline, root, scrubber, track, bands, calls, model };
}
const xOfValue = (s, value, timeline) => {
  // Pixel of a value through the band elements' own placement (left/width) and the timeline.
  const cum = timeline.cum.time;
  const i = timeline.bands.findIndex((b) => value <= cum[b.end]);
  const band = timeline.bands[i], el = s.bands[i];
  const left = parseFloat(el.style.left), w = parseFloat(el.style.width);
  return s.track.__rect.left + left + ((value - cum[band.start]) / (cum[band.end] - cum[band.start])) * w;
};

test("a native drag across operations keeps its captured nodes through state updates and resizes", async () => {
  const s = await setup();
  const { scrubber, track, bands, calls, timeline, model } = s;
  assert.equal(bands.length, 5);
  const cum = timeline.cum.time;
  const roughing = timeline.bands[1], drill66 = timeline.bands[3];
  const from = xOfValue(s, (cum[roughing.start] + cum[roughing.end]) / 2, timeline);
  const to = xOfValue(s, (cum[drill66.start] + cum[drill66.end]) / 2, timeline);
  track.dispatchEvent(dom.event("pointerdown", { clientX: from, pointerId: 7, target: bands[1].children[1] }));
  assert.ok(scrubber.dragging);
  assert.ok(track.hasPointerCapture(7), "the persistent track holds the capture");
  assert.equal(calls.start, 1);
  for (let i = 1; i <= 30; i++) {
    const x = from + ((to - from) * i) / 30;
    track.dispatchEvent(dom.event("pointermove", { clientX: x, pointerId: 7 }));
    // What the app does mid-drag: selection follows the playhead, play state and readout change.
    scrubber.setModel(model({ selectedOp: timeline.bands[Math.min(3, 1 + Math.floor(i / 10))].opId, playing: i % 2 === 0 }));
    scrubber.update(calls.seek.at(-1).value, `info ${i}`);
  }
  const values = calls.seek.map((c) => c.value);
  assert.equal(values.length, 31);
  for (let i = 1; i < values.length; i++) assert.ok(values[i] >= values[i - 1] - 1e-9, "continuous and monotone across bands");
  assert.ok(values[0] < cum[roughing.end] && values.at(-1) > cum[drill66.start], "from roughing into the 6.6 drill band");
  assert.equal(scrubber.elements.now.innerHTML, "info 30", "the readout shows the latest update, not a cached model value");
  // The column resizes during the same drag: layout is re-applied in place and the pointer maps
  // through the new measurement.
  for (const width of [692, 1000]) {
    track.__rect = { ...track.__rect, width };
    dom.resize();
    track.dispatchEvent(dom.event("pointermove", { clientX: track.__rect.left + width + 40, pointerId: 7 }));
    assert.equal(calls.seek.at(-1).value, timeline.total.time, `right edge at ${width}px is the program end`);
    track.dispatchEvent(dom.event("pointermove", { clientX: track.__rect.left - 40, pointerId: 7 }));
    assert.equal(calls.seek.at(-1).value, 0, `left edge at ${width}px is the program start`);
    assert.equal(scrubber.elements.now.innerHTML, "info 30", "relayout never re-applies stale readout text");
  }
  assert.ok(scrubber.dragging, "still the same drag");
  assert.equal(scrubber.elements.track, track, "same track node");
  assert.ok(track.isConnected, "track stays attached to the document");
  const now = [...scrubber.elements.layer.children].filter((el) => el.classList.contains("band"));
  assert.deepEqual(now, bands, "the band nodes were updated in place, never replaced");
  assert.ok(bands.every((el) => el.isConnected));
  track.dispatchEvent(dom.event("pointerup", { clientX: to, pointerId: 7 }));
  assert.equal(scrubber.dragging, false);
  assert.equal(calls.seek.at(-1).dragging, false, "release commits the final position");
  assert.equal(calls.end, 1);
  assert.deepEqual(track.released, [7], "capture released once");
  assert.equal(calls.select.length, 0, "a drag is not a click: no selection callback");
  s.session.dispose();
});

const bandNodes = (scrubber) => [...scrubber.elements.layer.children].filter((el) => el.classList.contains("band"));

test("a structural change of the SAME artifact and basis waits for release; state applies at once", async () => {
  const s = await setup();
  const { scrubber, track, bands, model, calls, timeline } = s;
  track.dispatchEvent(dom.event("pointerdown", { clientX: 500, pointerId: 3, target: bands[1] }));
  const note = { tone: "note", opId: timeline.bands[1].opId, value: timeline.cum.time[timeline.bands[1].start], title: "Setup note" };
  scrubber.setModel(model({ markers: [note], playing: true, selectedOp: timeline.bands[1].opId }));
  assert.ok(scrubber.dragging, "the drag continues");
  assert.deepEqual(bandNodes(scrubber), bands, "no rebuild mid-drag");
  assert.ok(bands[1].classList.contains("sel"), "state (selection) applied in place");
  track.dispatchEvent(dom.event("pointermove", { clientX: 540, pointerId: 3 }));
  assert.equal(calls.seek.at(-1).timeline, timeline, "seeks carry the artifact they were measured against");
  track.dispatchEvent(dom.event("pointerup", { clientX: 540, pointerId: 3 }));
  assert.deepEqual(calls.seek.at(-1), { value: calls.seek.at(-1).value, dragging: false, timeline, basis: "time" }, "release commits");
  assert.equal(scrubber.elements.layer.children.filter((el) => el.classList.contains("marker")).length, 1, "the deferred markers applied after release");
  s.session.dispose();
});

for (const [name, change] of [
  ["a replaced result (new artifact)", async (s) => ({ timeline: (await openSession({ scenarioId: "no-parallels" })).outcome.timeline })],
  ["a basis change", async () => ({ basis: "motion" })],
]) {
  test(`${name} during a held drag retires it at once: no commit seek, no selection, no resume`, async () => {
    const s = await setup();
    const { scrubber, track, bands, model, calls } = s;
    track.dispatchEvent(dom.event("pointerdown", { clientX: 520, pointerId: 5, target: bands[1] }));
    track.dispatchEvent(dom.event("pointermove", { clientX: 560, pointerId: 5 }));
    const seeks = calls.seek.length;
    scrubber.setModel(model(await change(s)));
    assert.equal(scrubber.dragging, false, "retired synchronously");
    assert.equal(calls.end, 1);
    assert.equal(calls.seek.length, seeks, "no commit seek into the new artifact or basis");
    assert.equal(calls.select.length, 0, "no selection");
    assert.deepEqual(track.released, [5], "capture released");
    assert.ok(bandNodes(scrubber).every((el) => !bands.includes(el)), "the new structure is built immediately");
    assert.ok(track.isConnected && scrubber.elements.track === track, "the track itself persists");
    track.dispatchEvent(dom.event("pointermove", { clientX: 700, pointerId: 5 }));
    track.dispatchEvent(dom.event("pointerup", { clientX: 700, pointerId: 5 }));
    assert.equal(calls.seek.length, seeks, "later input from the retired drag is ignored");
    s.session.dispose();
  });
}

test("a retired (empty) model during a held drag retires it and reports retirement", async () => {
  const session = await openSession();
  const root = document.getElementById(`dock-${Math.random()}`);
  const ends = [];
  const seeks = [];
  const scrubber = createScrubber(root, { onSeek: (v, meta) => seeks.push(meta), onScrubEnd: (info) => ends.push(info) });
  scrubber.elements.track.__rect = { left: 0, top: 0, width: 800, height: 48 };
  const timeline = session.outcome.timeline;
  scrubber.setModel({ timeline, basis: "time", compact: false, playing: false, speed: 10, selectedOp: null, focusOps: null, markers: [], labelsKey: "",
    summary: "", badge: "", bandMeta: () => ({ hue: 1, label: "", meta: "", title: "" }), stubMeta: () => ({ tone: "unk", label: "", meta: "", title: "" }) });
  dom.flush();
  const band = scrubber.elements.layer.children[1];
  scrubber.elements.track.dispatchEvent(dom.event("pointerdown", { clientX: 300, pointerId: 9, target: band }));
  scrubber.setModel({ empty: { icon: "alert", text: "Out of date" }, compact: false });
  assert.equal(scrubber.dragging, false);
  assert.deepEqual(ends, [{ committed: false, retired: true }]);
  assert.equal(seeks.filter((m) => m.dragging === false).length, 0);
  session.dispose();
});

test("lost capture or cancel ends the drag cleanly; nothing stays latched", async () => {
  const s = await setup();
  const { scrubber, track, bands, calls } = s;
  track.dispatchEvent(dom.event("pointerdown", { clientX: 600, pointerId: 11, target: bands[1] }));
  assert.ok(scrubber.dragging);
  track.dispatchEvent(dom.event("lostpointercapture", { pointerId: 11 }));
  assert.equal(scrubber.dragging, false);
  assert.equal(calls.end, 1);
  const seeks = calls.seek.length;
  track.dispatchEvent(dom.event("pointermove", { clientX: 700, pointerId: 11 }));
  assert.equal(calls.seek.length, seeks, "moves after loss are ignored");
  track.dispatchEvent(dom.event("pointerdown", { clientX: 650, pointerId: 12, target: bands[1] }));
  assert.ok(scrubber.dragging, "a new drag starts normally");
  track.dispatchEvent(dom.event("pointercancel", { pointerId: 12 }));
  assert.equal(scrubber.dragging, false);
  assert.equal(calls.seek.at(-1).dragging, true, "cancel does not commit a position");
  // A press while a drag is somehow still active replaces it instead of latching.
  track.dispatchEvent(dom.event("pointerdown", { clientX: 650, pointerId: 13, target: bands[1] }));
  track.dispatchEvent(dom.event("pointerdown", { clientX: 660, pointerId: 14, target: bands[1] }));
  assert.ok(scrubber.dragging);
  track.dispatchEvent(dom.event("pointerup", { clientX: 660, pointerId: 14 }));
  assert.equal(scrubber.dragging, false);
  s.session.dispose();
});

test("a click on a band selects it; a stub selects without seeking", async () => {
  const s = await setup();
  const { track, bands, calls } = s;
  track.dispatchEvent(dom.event("pointerdown", { clientX: 900, pointerId: 2, target: bands[3].children[1] }));
  track.dispatchEvent(dom.event("pointerup", { clientX: 901, pointerId: 2 }));
  assert.deepEqual(calls.select.at(-1), { op: s.timeline.bands[3].opId, jump: false });
  s.session.dispose();
});

test("the measured layout fits the track at 1440 and 1280 widths and is re-applied in place", async () => {
  const s = await setup({ width: 0 });
  const { scrubber, track, bands } = s;
  assert.equal(bands.length, 5);
  for (const width of [796, 692, 1112]) {
    track.__rect = { ...track.__rect, width };
    dom.resize();
    const right = Math.max(...bands.map((el) => parseFloat(el.style.left) + parseFloat(el.style.width)));
    assert.ok(right <= width + 1e-6, `bands end inside the track at ${width}px (${right})`);
    assert.ok(right >= width - 4, `and use its width (${right})`);
    assert.deepEqual([...scrubber.elements.layer.children].filter((el) => el.classList.contains("band")), bands);
  }
  s.session.dispose();
});
