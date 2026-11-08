// The Tool library and Machines screens as the host opens them, and what the page draws from a
// plan whose setups use different libraries. These run the real app.js (harness.mjs) against the
// CONTRACT MOCKS of the profile store and screens: the screens' own DOM is theirs and not tested
// here, and nothing here is the native worker's output.
import { test } from "node:test";
import assert from "node:assert/strict";
import { openPage, answer, settle, OPS, PLATE } from "./harness.mjs";
import { profileHostMock as mock } from "./profile-host-store-mock.mjs";
import { mounts } from "./profile-host-components-mock.mjs";

async function ready(data = answer(), options = {}) {
  mock.reset();
  const page = await openPage({ profiles: "mock", ...options });
  page.reply(page.last, data);
  await settle();
  return page;
}

test("the top bar opens each screen with the store and the part's setups and choice; Back, Escape and the screen's own close return", async () => {
  const page = await ready(answer({ setups: { top: [OPS.roughing], bottom: [OPS.roughing] } }));
  assert.match(page.text("open-tools"), /Tool library Example tools \(mock\)/);
  assert.match(page.text("open-machine"), /Machine Example three-axis LinuxCNC mill/);

  page.$("open-tools").fire("click");
  const tools = mounts.at(-1);
  assert.equal(tools.kind, "tools");
  assert.deepEqual(Object.keys(tools.options).sort(), ["context", "onClose", "store"]);
  assert.equal(tools.options.store, mock.store);
  assert.deepEqual(tools.options.context.setups, [{ id: "top", label: "Setup top, from the top" }, { id: "bottom", label: "Setup bottom, from the bottom" }]);
  assert.equal(tools.options.context.selection.libraryId, "mock-library");
  assert.equal(tools.container, page.$("manager-body"));
  assert.equal(page.$("manager").hidden, false);
  assert.ok(page.app.classList.contains("managing"));
  assert.equal(page.$("open-tools").getAttribute("aria-expanded"), "true");
  assert.equal(page.text("manager-title"), "Tool library");
  page.key("2");  // the page's shortcuts rest while a screen is open
  assert.equal(page.app.dataset.stage, "operations");

  page.$("open-machine").fire("click");  // one screen at a time
  assert.equal(tools.destroyed, true);
  const machine = mounts.at(-1);
  assert.equal(machine.kind, "machine");
  assert.equal(typeof machine.options.onContextChange, "function");
  assert.equal(page.text("manager-title"), "Machines and setups");
  page.key("Escape");
  assert.equal(machine.destroyed, true);
  assert.equal(page.$("manager").hidden, true);
  assert.ok(!page.app.classList.contains("managing"));

  page.$("open-machine").fire("click");
  mounts.at(-1).options.onClose();
  assert.equal(mounts.at(-1).destroyed, true);
  assert.equal(page.$("manager").hidden, true);
  page.$("open-tools").fire("click");
  page.$("manager-back").fire("click");
  assert.equal(mounts.at(-1).destroyed, true);
  page.$("open-tools").fire("click");
  page.$("open-tools").fire("click");  // its button closes it too
  assert.equal(page.$("manager").hidden, true);
});

test("Escape inside a screen is the screen's; every choice it sends is answered with the context, and a malformed one is refused to it", async () => {
  const page = await ready();
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  const inside = { closest: (selector) => (selector === "#manager-body" ? {} : null) };
  page.window.fire("keydown", { key: "Escape", target: inside });
  assert.equal(screen.destroyed, false);
  // The screen re-rendered and detached the focused button: the dispatch path still says where it was.
  const detached = { closest: () => null };
  page.window.fire("keydown", { key: "Escape", target: detached, composedPath: () => [detached, page.$("manager-body"), page.$("manager")] });
  assert.equal(screen.destroyed, false);
  assert.equal(page.$("manager").hidden, false);

  const sent = page.sent.length, contexts = screen.contexts.length;
  screen.options.onContextChange(structuredClone(screen.options.context.selection));  // nothing changed
  assert.equal(screen.contexts.length, contexts + 1);
  await settle();
  assert.equal(page.sent.length, sent);
  assert.equal(page.text("to-post"), "Save G-code");  // nothing changed, nothing revoked
  assert.throws(() => screen.options.onContextChange("bottom"), /not a choice of library and machine/);
  assert.equal(page.text("to-post"), "Save G-code");
  page.$("manager-back").fire("click");
  assert.ok(await page.save("top"));
});

test("the screens open with no part open, and the machine screen hears of each new plan's setups", async () => {
  mock.reset();
  const page = await openPage({ profiles: "mock" });
  page.fail(page.last, "not a STEP file");
  await settle();
  assert.match(page.text("inspector"), /Nothing open/);
  page.$("open-machine").fire("click");
  const machine = mounts.at(-1);
  assert.deepEqual(machine.options.context.setups, []);
  assert.equal(machine.options.context.selection.machineId, "mock-machine");

  const load = await page.open("plate.step", PLATE.slice(0));
  page.reply(load, answer({ setups: { top: [OPS.roughing], bottom: [OPS.roughing] } }));
  await settle();
  assert.deepEqual(machine.contexts.at(-1).setups.map((s) => s.id), ["top", "bottom"]);
  assert.equal(machine.contexts.at(-1).selection.toolRefs.length, 2);  // what the plan posted
  // The post and its recovery stay in sight while the screen is open.
  assert.equal(page.$("manager").hidden, false);
  assert.match(page.text("to-post"), /^Save G-code$/);
});

// Two setups whose libraries both have a T1, of different shapes, and whose machines rapid at
// different rates: each program's T1 is the tool in its own settings rows, and its rapids are
// timed at its own machine's rate. A single T-number map for the whole job gets this wrong.
test("each program's T words and timing bind its own settings' tools and its own machine", async () => {
  const data = answer({ setups: { top: [OPS.roughing], bottom: [OPS.roughing] } });
  data.tools = [
    { id: "lib-a-em6", number: 1, type: "end_mill", diameter: 6, stickout: 30 },
    { id: "lib-b-drill10", number: 1, type: "drill", diameter: 10, stickout: 50 },
  ];
  const [top, bottom] = data.programs;
  const body = ["G54", "T1", "M6", "G43 H1", "G0 X0 Y0 Z5", "G0 X10 Y0 Z5", "G1 Z-1 F100"];  // as camlib posts it
  top.nc = ["; answer top", ...body].join("\n");
  bottom.nc = ["; answer bottom", ...body].join("\n");
  top.settings[0].tool = "lib-a-em6";
  bottom.settings[0].tool = "lib-b-drill10";
  top.machine = { name: "Mill A", rapid_mm_min: 1000 };
  bottom.machine = { name: "Mill B", rapid_mm_min: 4000 };
  data.machine = { name: "Default", rapid_mm_min: 5000 };
  const page = await ready(data);

  const model = globalThis.window.__model;
  const segments = (setup) => model.segments.filter((s) => s.setup.id === setup);
  assert.ok(segments("top").length && segments("bottom").length);
  assert.deepEqual([...new Set(segments("top").map((s) => s.tool?.id))], ["lib-a-em6"]);
  assert.deepEqual([...new Set(segments("bottom").map((s) => s.tool?.id))], ["lib-b-drill10"]);
  assert.equal(model.operations.get("top-1-roughing").tool.id, "lib-a-em6");
  assert.equal(model.operations.get("bottom-1-roughing").tool.id, "lib-b-drill10");
  const rapid = (setup) => model.lines.find((l) => l.program === setup && l.text === "G0 X10 Y0 Z5").seconds;
  assert.equal(rapid("top"), 10 / 1000 * 60);
  assert.equal(rapid("bottom"), 10 / 4000 * 60);

  page.stage("operations");
  page.select("bottom-1-roughing");
  assert.match(page.text("inspector"), /Type drill library/);
  assert.match(page.text("inspector"), /Diameter 10 mm library/);
  page.stage("post");
  assert.match(page.text("inspector"), /Setup top .*T1 lib-a-em6.*Setup bottom .*T1 lib-b-drill10/);
});

test("a T number two tools claim in one program is left unknown, not guessed", async () => {
  const data = answer({ setups: { top: [OPS.roughing, OPS.facing] } });
  data.tools = [
    { id: "a", number: 1, type: "end_mill", diameter: 6 },
    { id: "b", number: 1, type: "end_mill", diameter: 12 },
  ];
  const [top] = data.programs;
  top.nc = top.nc.replace("; answer base", "; answer base\nT1\nM6");
  top.settings[0].tool = "a";
  top.settings[1].tool = "b";
  await ready(data);
  const model = globalThis.window.__model;
  assert.ok(model.segments.length);
  assert.ok(model.segments.every((s) => s.tool === null));
});

test("values from the tool library say library, step2cam's say engine, yours say you; the material changes no cutting data", async () => {
  const data = answer({ requested: { "top-1-roughing": { kind: "roughing", tool: "em6", stepdown_mm: 1.5, stepover_mm: 2.4 } } });
  data.tools = [{ id: "em6", number: 3, type: "end_mill", diameter: 6, stepdown_mm: 1.5 }];
  const page = await ready(data);
  page.stage("operations");
  page.select("top-1-roughing");
  const cell = (key) => new RegExp(`data-edit="${key}"[^>]*><span class="unit">mm</span></span><span class="src"[^>]*>(\\w+)<`).exec(page.inspector().html)?.[1];
  assert.equal(cell("stepdown_mm"), "library");
  assert.equal(cell("stepover_mm"), "engine");
  assert.match(page.text("inspector"), /Cutting data tool library/);
  page.stage("post");  // so the row click below selects rather than unselects
  page.editOperation("top-1-roughing", "stepover_mm", 2);
  assert.match(page.inspector().html, /data-reset="stepover_mm"[^>]*>you ×/);
  page.stage("setups");
  assert.match(page.text("inspector"), /It does not change the cutting data yet/);
});

test("asking for an opposite-side setup that step2cam did not plan says so, and changes nothing else", async () => {
  const data = answer();
  data.toolLibrary = { plan: { second_side: true } };
  const page = await ready(data);
  page.stage("setups");
  assert.match(page.text("inspector"), /No setup from the bottom was planned for this part/);
  const sent = page.sent.length;
  await settle();
  assert.equal(page.sent.length, sent);

  const both = answer({ setups: { top: [OPS.roughing], bottom: [OPS.roughing] } });
  both.toolLibrary = { plan: { second_side: true } };
  const two = await ready(both);
  two.stage("setups");
  assert.doesNotMatch(two.text("inspector"), /No setup from the bottom was planned/);
});

test("the Setups stage shows each setup's library, machine and work offset as chosen now, and opens the Machines screen", async () => {
  const page = await ready(answer({ setups: { top: [OPS.roughing], bottom: [OPS.roughing] } }));
  page.$("open-machine").fire("click");
  const screen = mounts.at(-1);
  screen.options.onContextChange({ ...screen.options.context.selection, setups: { bottom: { libraryId: "mock-library", machineId: "mock-machine", work_offset: 3 } } });
  page.$("manager-back").fire("click");
  page.reply(page.last, answer({ setups: { top: [OPS.roughing], bottom: [OPS.roughing] } }));
  await settle();
  page.stage("setups");
  const said = page.text("inspector");
  assert.match(said, /Setup top Example tools \(mock\) · Example three-axis LinuxCNC mill part/);
  assert.match(said, /Setup bottom Example tools \(mock\) · Example three-axis LinuxCNC mill · G56 you/);
  assert.match(page.text("open-machine"), /\+1 per setup/);
  page.inspector().querySelectorAll("[data-open-manager]").find((b) => b.dataset.openManager === "machine").fire("click");
  assert.equal(mounts.at(-1).kind, "machine");
  assert.equal(page.$("manager").hidden, false);
});
