import { Viewport, operationColor, toModel } from "./viewport.js";

const $ = (id) => document.getElementById(id);
const AXES = ["X", "Y", "Z"];
const SIDES = ["top", "bottom", "front", "back", "left", "right"];
const OFFSETS = ["G54", "G55", "G56", "G57", "G58", "G59", "G59.1", "G59.2", "G59.3"];
const COOLANT = ["off", "flood", "mist", "air"];
const STAGES = { part: "Part", setups: "Setups", operations: "Operations", simulate: "Simulation", post: "Post" };
const LAYERS = { part: "Part", stock: "Stock", fixtures: "Fixtures", axes: "Setup axes", cuts: "Cuts", rapids: "Rapids", simulation: "Simulated stock" };
const STAGE_LAYERS = {
  part: ["part"],
  setups: ["part", "stock", "fixtures", "axes"],
  operations: ["part", "cuts"],
  simulate: ["simulation", "fixtures"],
  post: ["part", "cuts"],
};
const CUTTING_FIELDS = {
  spindle_rpm: ["Spindle (rpm)", 1],
  feed_mm_min: ["Feed (mm/min)", 0.01],
  plunge_mm_min: ["Plunge (mm/min)", 0.01],
  stepdown_mm: ["Stepdown (mm)", 0.001],
  stepover_mm: ["Stepover (mm)", 0.001],
  peck_mm: ["Peck (mm)", 0],
  radial_allowance_mm: ["Wall allowance (mm)", 0],
  bottom_allowance_mm: ["Floor allowance (mm)", 0],
  radial_passes: ["Radial passes", 1],
  spring_passes: ["Spring passes", 0],
};
const labels = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3 });
const human = (value) => String(value ?? "").replaceAll("_", " ").replace(/^./, (first) => first.toUpperCase());
const fmt = (value) => Number.isFinite(value) ? labels.format(value) : "—";
const vectorText = (values) => values.map(fmt).join(" × ");
const codeTitle = (value) => value?.message ?? value?.reason ?? (typeof value === "string" ? value : JSON.stringify(value));

let catalog = null;
let part = null;
let job = null;
let planned = null;
let simulated = null;
let posted = null;
let stage = "part";
let selected = null;
let simSetup = null;
let busy = null;
let dirty = false;
let view = null;
let viewUnavailable = false;
let moves = [];
let atMove = 0;
let playFrame = null;
const layerChoices = structuredClone(STAGE_LAYERS);

function el(tag, className, value) {
  const result = document.createElement(tag);
  if (className) result.className = className;
  if (value !== undefined) result.textContent = value;
  return result;
}

function action(label, callback, { primary = false, disabled = false } = {}) {
  const button = el("button", primary ? "btn primary" : "btn", label);
  button.type = "button";
  button.disabled = disabled;
  button.addEventListener("click", callback);
  return button;
}

function note(text, tone = "") {
  return el("p", `note ${tone}`, text);
}

function section(host, title) {
  const box = el("section", "section");
  box.append(el("h4", "", title));
  host.append(box);
  return box;
}

function field(label, value, custom = false) {
  const readOnly = typeof value === "string";
  const row = el(readOnly ? "div" : "label", custom ? "field mine" : "field");
  row.append(el("span", "", label), readOnly ? el("span", "value", value) : value);
  return row;
}

function choose(label, current, choices, onChange, custom = false) {
  const select = el("select");
  for (const item of choices) {
    const [value, title] = Array.isArray(item) ? item : [item, item];
    select.add(new Option(title, value));
  }
  select.value = current ?? "";
  select.addEventListener("change", () => onChange(select.value));
  return field(label, select, custom);
}

function check(label, current, onChange) {
  const control = el("input");
  control.type = "checkbox";
  control.checked = !!current;
  control.addEventListener("change", () => onChange(control.checked));
  return field(label, control);
}

function entry(label, current, onChange, options = {}) {
  const { number = false, min, max, integer = false, custom = false } = options;
  const input = el("input");
  input.type = number ? "number" : "text";
  if (number) input.step = integer ? "1" : "any";
  if (min !== undefined) input.min = min;
  if (max !== undefined) input.max = max;
  input.value = typeof current === "number" ? Math.round(current * 1000000) / 1000000 : current ?? "";
  input.addEventListener("change", () => {
    if (!input.reportValidity()) return;
    onChange(number ? (input.value ? input.valueAsNumber : undefined) : input.value);
  });
  return field(label, input, custom);
}

function editVector(host, title, values, change, min) {
  const group = section(host, title);
  for (const [index, axis] of AXES.entries()) {
    group.append(entry(`${axis} (mm)`, values[index], (value) => {
      if (value !== undefined) change(values.map((old, i) => i === index ? value : old));
      else render();
    }, { number: true, min }));
  }
}

async function request(endpoint, options) {
  const response = await fetch(`/api/${endpoint}`, options);
  const body = await response.text();
  let result;
  try {
    result = body ? JSON.parse(body) : null;
  } catch {
    result = null;
  }
  if (!response.ok) {
    const message = result?.error?.message ?? result?.error ?? result?.message ?? (body || `HTTP ${response.status}`);
    const details = Array.isArray(result?.details) ? result.details.map(codeTitle).join(" · ") : "";
    const error = new Error(details ? `${message} · ${details}` : message);
    error.status = response.status;
    throw error;
  }
  return result;
}

const json = (body, method = "POST") => ({
  method,
  headers: { "content-type": "application/json" },
  body: JSON.stringify(body),
});

function banner(message = "", tone = "") {
  const node = $("banner");
  node.hidden = !message;
  node.className = `banner ${tone}`;
  node.textContent = message;
}

async function run(label, task) {
  if (busy) return;
  banner();
  busy = label;
  render();
  try {
    await task();
  } catch (error) {
    banner(error.message, "bad");
  } finally {
    busy = null;
    render();
  }
}

function change(apply, affectsPlan = true) {
  if (busy) return;
  apply();
  posted = null;
  if (affectsPlan) {
    dirty = true;
    simulated = null;
    stopPlaying();
    atMove = 0;
  }
  banner();
  render();
}

function boundsOf(value) {
  return Array.isArray(value) ? { min: value[0], max: value[1] } : value;
}

function stockBounds() {
  const { min, max } = boundsOf(part.bbox);
  if (job.stock.kind === "size") {
    const center = min.map((value, i) => (value + max[i]) / 2);
    return {
      min: center.map((value, i) => value - job.stock.size[i] / 2),
      max: center.map((value, i) => value + job.stock.size[i] / 2),
    };
  }
  if (job.stock.kind === "explicit") return job.stock;
  return {
    min: min.map((value, i) => value - job.stock.min[i]),
    max: max.map((value, i) => value + job.stock.max[i]),
  };
}

function setStage(next, focus = null) {
  stage = next;
  selected = focus;
  render();
}

function existingOperation(id) {
  return job.operations.find((operation) => operation.id === id);
}

function displayName(operation) {
  return catalog?.operation_kinds?.find((kind) => kind.id === operation.kind)?.label ?? human(operation.kind);
}

function operationList() {
  return [...job.operations].sort((a, b) => a.order - b.order);
}

function outcomeOf(id) {
  return planned?.operation_outcomes?.find((outcome) => (outcome.id ?? outcome.op_id) === id);
}

function opDescription(operation) {
  if (!operation.enabled) return "Disabled";
  if (dirty) return "Pending plan";
  return human(outcomeOf(operation.id)?.status ?? "Planned");
}

function newSetup(side) {
  return { id: side, side, origin: { reference: "stock", xy: "min_min", z: "top" } };
}

function ensureJob(value) {
  const step = { filename: part.filename, sha256: part.sha256 };
  return {
    units: "mm",
    material: "aluminum",
    machine: "generic-vmc-linuxcnc",
    postprocessor: "linuxcnc",
    post_options: {},
    stock: { kind: "offsets", min: [2, 2, 0], max: [2, 2, 1] },
    setups: [],
    fixtures: [],
    tool_library: { tools: [], only_use_these: false },
    operations: [],
    coolant: "off",
    ...value,
    step: { filename: value?.step?.filename || step.filename, sha256: step.sha256 },
  };
}

function normalizedRange(range) {
  return Array.isArray(range) ? range : [range.start, range.count];
}

function showPart() {
  if (!view && !viewUnavailable) {
    try {
      view = new Viewport($("view"), (id) => setStage("part", `face:${id}`));
    } catch {
      viewUnavailable = true;
    }
  }
  if (view) view.setPart({
    ...part,
    mesh: { ...part.mesh, face_ranges: (part.mesh.face_ranges ?? part.mesh.faces ?? []).map(normalizedRange) },
  }, boundsOf(part.bbox));
  $("camera").hidden = !view;
  $("view-empty").hidden = !!view;
  if (!view) $("view-empty").replaceChildren(el("p", "", "WebGL is unavailable. Planning and posting still work."));
}

async function openStep(file) {
  await run("Reading STEP…", async () => {
    const loaded = await request(`parts?filename=${encodeURIComponent(file.name)}`, {
      method: "POST",
      headers: { "content-type": "application/step" },
      body: file,
    });
    stopPlaying();
    part = { filename: file.name, ...loaded };
    job = null;
    planned = null;
    simulated = null;
    posted = null;
    moves = [];
    atMove = 0;
    simSetup = null;
    stage = "part";
    selected = null;
    dirty = true;
    showPart();
    try {
      const saved = await request(`jobs/${encodeURIComponent(part.part_id)}`);
      job = ensureJob(saved?.job ?? saved);
    } catch (error) {
      job = ensureJob(null);
      if (![404, 405, 501, 503].includes(error.status)) banner(error.message, "bad");
    }
    busy = "Planning toolpaths…";
    render();
    await planToolpaths();
  });
}

async function openJob(file) {
  await run("Opening job…", async () => {
    const saved = JSON.parse(await file.text());
    if (saved.step?.sha256 && saved.step.sha256 !== part.sha256) throw new Error("This job belongs to a different STEP file.");
    job = ensureJob(saved);
    dirty = true;
    selected = null;
    simulated = null;
    posted = null;
    await planToolpaths();
  });
}

function download(name, data, type) {
  const url = URL.createObjectURL(new Blob([data], { type }));
  const anchor = el("a");
  anchor.href = url;
  anchor.download = name;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

async function saveJob() {
  await run("Saving job…", async () => {
    const name = `${part.filename.replace(/\.(step|stp)$/i, "")}.job.json`;
    download(name, JSON.stringify(job, null, 2) + "\n", "application/json");
    try {
      await request(`jobs/${encodeURIComponent(part.part_id)}`, json(job, "PUT"));
      banner(`Saved ${name} and updated the workspace job.`, "good");
    } catch (error) {
      if (![404, 405, 501, 503].includes(error.status)) {
        throw new Error(`Downloaded ${name}. Workspace save failed. ${error.message}`);
      }
      banner(`Downloaded ${name}.`, "good");
    }
  });
}

const FRAMES = { xy: [0, 1, 2], xz: [2, 0, 1], yz: [1, 2, 0] };
function curvePoints(curve) {
  if (curve.kind === "line") return [curve.start, curve.end];
  const { start, end, center, sweep_rad: sweep } = curve;
  const [u, v, w] = FRAMES[curve.plane];
  const radius = Math.hypot(start[u] - center[u], start[v] - center[v]);
  const angle = Math.atan2(start[v] - center[v], start[u] - center[u]);
  const count = Math.min(200, Math.max(2, Math.ceil(Math.abs(sweep) / (Math.PI / 30))));
  const points = [start];
  for (let index = 1; index < count; index++) {
    const fraction = index / count;
    const point = [...start];
    point[u] = center[u] + radius * Math.cos(angle + fraction * sweep);
    point[v] = center[v] + radius * Math.sin(angle + fraction * sweep);
    point[w] = start[w] + fraction * (end[w] - start[w]);
    points.push(point);
  }
  points.push(end);
  return points;
}

function displayMoves(result) {
  const frames = new Map(result.plan.setups.map((setup) => [setup.id, setup]));
  return result.programs.flatMap((program) => program.motions.map((motion) => ({
    points: curvePoints(motion.curve).map((point) => toModel(frames.get(program.setup), point)),
    rapid: motion.kind === "rapid" || motion.kind === "shift",
    setup: program.setup,
    id: motion.id,
    op: motion.operation,
  })));
}

function planRequest() {
  return { part_id: part.part_id, job };
}

async function planToolpaths() {
  stopPlaying();
  posted = null;
  simulated = null;
  const result = await request("plan", json(planRequest()));
  const nextMoves = displayMoves(result);
  job = ensureJob(result.job);
  planned = result;
  moves = nextMoves;
  atMove = 0;
  dirty = false;
}

async function simulate() {
  await run("Running stock simulation…", async () => {
    simulated = await request("simulate", json(planRequest()));
    simSetup = simulationSetups()[0]?.setup ?? null;
    const active = new Set(layerChoices.simulate);
    active.add("simulation");
    layerChoices.simulate = [...active];
  });
}

async function postProgram() {
  await run("Posting and checking G-code…", async () => {
    posted = await request("post", json({
      ...planRequest(),
      postprocessor: job.postprocessor,
      options: job.post_options,
    }));
  });
}

function selectRow(label, detail, key, color) {
  const button = el("button", "row");
  button.type = "button";
  button.setAttribute("aria-pressed", selected === key);
  if (color) {
    const swatch = el("span", "swatch");
    swatch.style.background = color;
    button.append(swatch);
  }
  const text = el("span", "", label);
  if (detail) text.append(el("small", "", detail));
  button.append(text);
  button.addEventListener("click", () => {
    selected = key;
    const problem = selectedProblem();
    if (problem) simSetup = problem.setup;
    render();
  });
  return button;
}

function faceRows() {
  return Array.isArray(part.faces) ? part.faces : [];
}

function features() {
  if (Array.isArray(part.features)) return part.features;
  return part.features?.items ?? [];
}

function simulationSetups() {
  return simulated?.setups ?? [];
}

function problems() {
  return simulationSetups().flatMap((setup) => (setup.problems ?? []).map((problem) => ({ setup: setup.setup, ...problem })));
}

function selectedProblem() {
  const [category, index] = (selected ?? "").split(":");
  return stage === "simulate" && category === "problem" ? problems()[Number(index)] : null;
}

function renderTree() {
  const host = $("tree");
  const count = $("tree-count");
  host.replaceChildren();
  $("tree-title").textContent = STAGES[stage];
  count.textContent = "";
  if (!part || !job) {
    host.append(el("p", "empty", "No part loaded"));
    return;
  }
  if (stage === "part") {
    const records = features();
    const families = !records.length && part.features && Object.entries(part.features).filter(([, value]) => typeof value === "number");
    if (records.length || families?.length) {
      host.append(el("div", "group", "Recognized features"));
      for (const feature of records) {
        host.append(selectRow(human(feature.family ?? feature.kind), feature.id, `feature:${feature.id}`));
      }
      for (const [family, count] of families || []) {
        host.append(field(human(family), fmt(count)));
      }
    }
    count.textContent = `${faceRows().length} faces`;
    host.append(el("div", "group", "Faces"));
    for (const [index, face] of faceRows().entries()) {
      host.append(selectRow(`Face ${face.id ?? index}`, human(face.kind), `face:${face.id ?? index}`));
    }
  } else if (stage === "setups") {
    host.append(selectRow("Job settings", "Material, machine, stock and tools", "stock"));
    host.append(el("div", "group", "Work offsets"));
    for (const setup of job.setups) {
      host.append(selectRow(human(setup.id), `${human(setup.side)} · ${setup.work_offset}`, `setup:${setup.id}`));
    }
    host.append(el("div", "group", "Workholding"));
    for (const [index, fixture] of job.fixtures.entries()) {
      host.append(selectRow(fixture.label, human(fixture.kind), `fixture:${index}`, "#f28d93"));
    }
  } else if (stage === "operations") {
    const operations = operationList();
    count.textContent = String(operations.length);
    for (const [index, operation] of operations.entries()) {
      host.append(selectRow(displayName(operation), `${human(operation.setup)} · ${opDescription(operation)}`, operation.id, operationColor(index)));
    }
    if (!operations.length) host.append(el("p", "empty", "Plan the job to generate operations."));
  } else if (stage === "simulate") {
    const items = problems();
    if (!simulated) host.append(el("p", "empty", "Run a stock simulation to inspect the moves."));
    else if (!items.length) host.append(el("p", "empty", "No problems reported by the simulation."));
    for (const [index, problem] of items.entries()) {
      host.append(selectRow(human(problem.kind), problem.message, `problem:${index}`, "#ff9d9d"));
    }
  } else {
    for (const [index, file] of (posted?.files ?? []).entries()) {
      host.append(selectRow(file.name, "Checked program", `file:${index}`, "#8be0aa"));
    }
    if (!posted) host.append(el("p", "empty", "Checked files appear here after posting."));
  }
}

function inspectPart(host) {
  const [category, id] = (selected ?? "").split(/:(.*)/s, 2);
  if (category === "face") {
    const face = faceRows().find((item, index) => String(item.id ?? index) === id);
    if (face) {
      host.append(el("h3", "", `Face ${id}`), field("Surface", human(face.kind)));
      if (face.area !== undefined) host.append(field("Area", `${fmt(face.area)} mm²`));
      if (face.centroid) host.append(field("Centroid (mm)", vectorText(face.centroid)));
      if (face.direction) host.append(field("Direction", vectorText(face.direction)));
      return;
    }
  }
  if (category === "feature") {
    const feature = features().find((item) => item.id === id);
    if (feature) {
      host.append(el("h3", "", human(feature.family ?? feature.kind)), field("Feature", feature.id));
      for (const [key, value] of Object.entries(feature.record ?? {})) {
        if (typeof value === "number") host.append(field(human(key), fmt(value)));
        else if (typeof value === "string") host.append(field(human(key), value));
        else if (Array.isArray(value) && value.every(Number.isFinite)) host.append(field(human(key), vectorText(value)));
      }
      return;
    }
  }
  const { min, max } = boundsOf(part.bbox);
  host.append(
    el("h3", "", part.filename),
    field("Size (mm)", vectorText(max.map((value, i) => value - min[i]))),
    field("Minimum (mm)", vectorText(min)),
    field("Maximum (mm)", vectorText(max)),
    field("Mesh triangles", fmt(part.mesh.indices.length / 3)),
    field("STEP SHA-256", part.sha256),
    el("div", "buttons"),
  );
  host.lastChild.append(action("Set up job", () => setStage("setups", "stock"), { primary: true }));
}

function setupOptions() {
  const choices = SIDES.filter((side) => !job.setups.some((setup) => setup.id === side || setup.side === side));
  const availableOffsets = OFFSETS.filter((offset) => !job.setups.some((setup) => setup.work_offset === offset));
  return { choices, availableOffsets };
}

function addSetup() {
  const { choices, availableOffsets } = setupOptions();
  if (!choices.length || !availableOffsets.length) return;
  change(() => {
    const setup = { ...newSetup(choices[0]), work_offset: availableOffsets[0] };
    job.setups.push(setup);
    selected = `setup:${setup.id}`;
  });
}

function addFixture() {
  const { min, max } = stockBounds();
  const center = (min[0] + max[0]) / 2;
  change(() => {
    job.fixtures.push({
      kind: "clamp",
      label: `Clamp ${job.fixtures.length + 1}`,
      min: [center - 5, min[1] - 12, max[2] - 2],
      max: [center + 5, min[1] - 2, max[2] + 10],
    });
    selected = `fixture:${job.fixtures.length - 1}`;
  });
}

function inspectSetups(host) {
  const [category, id] = (selected ?? "").split(":");
  const top = el("div", "buttons");
  const { choices, availableOffsets } = setupOptions();
  top.append(action("Add setup", addSetup, { disabled: !choices.length || !availableOffsets.length }), action("Add fixture", addFixture));
  host.append(top);
  const setup = job.setups.find((value) => value.id === id);
  if (category === "setup" && setup) {
    host.append(el("h3", "", human(setup.id)));
    host.append(
      choose("Part side", setup.side, SIDES.filter((side) => !job.setups.some((other) => other !== setup && other.side === side)).map((side) => [side, human(side)]), (side) => change(() => { setup.side = side; })),
      check("Secondary roughing", setup.secondary_roughing, (value) => change(() => { setup.secondary_roughing = value; })),
      choose("Work offset", setup.work_offset, OFFSETS, (offset) => change(() => { setup.work_offset = offset; })),
    );
    const origin = section(host, "Setup zero");
    origin.append(
      choose("Reference", setup.origin.reference, [["part", "Part"], ["stock", "Stock"]], (reference) => change(() => { setup.origin.reference = reference; })),
      choose("XY", setup.origin.xy, [["center", "Centre"], ["min_min", "Min X, min Y"], ["max_min", "Max X, min Y"], ["min_max", "Min X, max Y"], ["max_max", "Max X, max Y"]], (xy) => change(() => { setup.origin.xy = xy; })),
      choose("Z", setup.origin.z, [["top", "Top"], ["bottom", "Bottom"]], (z) => change(() => { setup.origin.z = z; })),
    );
    host.append(el("div", "buttons"));
    host.lastChild.append(action("Remove setup", () => change(() => {
      job.setups = job.setups.filter((old) => old.id !== setup.id);
      job.operations = job.operations.filter((op) => op.setup !== setup.id);
      selected = "stock";
    }), { disabled: job.setups.length < 2 }));
    return;
  }
  const fixture = job.fixtures[Number(id)];
  if (category === "fixture" && fixture) {
    host.append(el("h3", "", fixture.label));
    host.append(
      entry("Label", fixture.label, (label) => change(() => { fixture.label = label; })),
      choose("Kind", fixture.kind, [["clamp", "Clamp"], ["vise", "Vise"], ["keepout", "Keep-out"]], (kind) => change(() => { fixture.kind = kind; })),
    );
    editVector(host, "Minimum, part coordinates", fixture.min, (min) => change(() => { fixture.min = min; }));
    editVector(host, "Maximum, part coordinates", fixture.max, (max) => change(() => { fixture.max = max; }));
    host.append(el("div", "buttons"));
    host.lastChild.append(action("Remove fixture", () => change(() => {
      job.fixtures.splice(Number(id), 1);
      selected = "stock";
    })));
    return;
  }
  inspectStock(host);
  inspectTools(host);
}

const optionPairs = (items) => (items ?? []).map((item) => [
  item.id ?? item.name,
  item.display_name ?? item.description ?? item.name ?? item.id,
]);

function inspectStock(host) {
  host.append(el("h3", "", "Job settings"));
  const machine = catalog?.machines?.find((profile) => (profile.id ?? profile.name) === job.machine);
  host.append(
    choose("Material", job.material, optionPairs(catalog?.materials), (material) => change(() => { job.material = material; })),
    choose("Machine", job.machine, optionPairs(catalog?.machines), (machine) => change(() => { job.machine = machine; })),
    choose("Coolant", job.coolant, COOLANT.map((mode) => [mode, human(mode)]), (coolant) => change(() => { job.coolant = coolant; })),
  );
  if (machine) {
    host.append(el("p", "detail", `${fmt(machine.min_rpm)}–${fmt(machine.max_rpm)} rpm · ${fmt(machine.power_kw ?? machine.spindle_power_kw)} kW · ${fmt(machine.max_feed_mm_min)} mm/min`));
  }
  const stock = section(host, "Stock box");
  stock.append(choose("Dimensions", job.stock.kind, [["offsets", "Part offsets"], ["size", "Size"], ["explicit", "Explicit bounds"]], (kind) => change(() => {
    const { min, max } = stockBounds();
    const bounds = boundsOf(part.bbox);
    if (kind === "size") job.stock = { kind, size: max.map((value, i) => value - min[i]) };
    else if (kind === "explicit") job.stock = { kind, min, max };
    else job.stock = { kind, min: min.map((value, i) => Math.max(0, bounds.min[i] - value)), max: max.map((value, i) => Math.max(0, value - bounds.max[i])) };
  })));
  if (job.stock.kind === "size") {
    editVector(stock, "Size", job.stock.size, (size) => change(() => { job.stock.size = size; }), 0.001);
    return;
  }
  const offsets = job.stock.kind === "offsets";
  editVector(stock, offsets ? "Negative-side allowance" : "Minimum", job.stock.min, (min) => change(() => { job.stock.min = min; }), offsets ? 0 : undefined);
  editVector(stock, offsets ? "Positive-side allowance" : "Maximum", job.stock.max, (max) => change(() => { job.stock.max = max; }), offsets ? 0 : undefined);
}

const catalogTools = () => catalog?.tool_library?.tools ?? catalog?.tool_library ?? [];
function toolChoices() {
  const byId = new Map(catalogTools().map((tool) => [tool.id, tool]));
  for (const tool of job.tool_library.tools) byId.set(tool.id, tool);
  return [...byId.values()].sort((a, b) => a.number - b.number);
}
const toolLabel = (tool) => `T${tool.number} · ${tool.name ?? tool.id}`;

function inspectTools(host) {
  const box = section(host, "Tool library");
  const { tools, only_use_these: limited } = job.tool_library;
  const available = toolChoices();
  const assigned = new Map(tools.map((tool) => [tool.id, tool]));
  box.append(check("Only use selected tools", limited, (value) => change(() => {
    job.tool_library.only_use_these = value;
    if (value && !tools.length) job.tool_library.tools = available;
  })));
  if (!limited) {
    box.append(el("p", "detail", `${available.length} tools available`));
    return;
  }
  const list = el("div", "checklist");
  for (const tool of available) {
    const label = el("label");
    const input = el("input");
    input.type = "checkbox";
    input.checked = assigned.has(tool.id);
    input.addEventListener("change", () => change(() => {
      if (input.checked) assigned.set(tool.id, tool);
      else assigned.delete(tool.id);
      job.tool_library.tools = [...assigned.values()];
    }));
    label.append(input, document.createTextNode(toolLabel(tool)));
    list.append(label);
  }
  box.append(list);
}

function changeOperationOrder(operation, displacement) {
  const siblings = operationList().filter((item) => item.setup === operation.setup);
  const peer = siblings[siblings.indexOf(operation) + displacement];
  if (peer) change(() => { [operation.order, peer.order] = [peer.order, operation.order]; });
}

function inspectOperations(host) {
  const operation = existingOperation(selected);
  if (!operation) {
    host.append(el("h3", "", "Operation plan"), field("Operations", fmt(job.operations.length)));
    if (planned?.plan?.skipped?.length && !dirty) {
      const box = section(host, "Unplanned features");
      for (const item of planned.plan.skipped) box.append(note(`${item.feature} · ${item.reason}`, "warn"));
    }
    if (planned?.warnings?.length && !dirty) {
      const box = section(host, "Plan warnings");
      for (const item of planned.warnings) box.append(note(codeTitle(item), "warn"));
    }
    addOperationControls(host);
    return;
  }
  const siblings = operationList().filter((item) => item.setup === operation.setup);
  const index = siblings.indexOf(operation);
  host.append(
    el("h3", "", displayName(operation)),
    field("Setup", human(operation.setup)),
    field("Outcome", opDescription(operation)),
    check("Enabled", operation.enabled, (enabled) => change(() => { operation.enabled = enabled; })),
  );
  const buttons = el("div", "buttons");
  buttons.append(
    action("Move earlier", () => changeOperationOrder(operation, -1), { disabled: index === 0 }),
    action("Move later", () => changeOperationOrder(operation, 1), { disabled: index >= siblings.length - 1 }),
  );
  host.append(buttons);
  const outcome = outcomeOf(operation.id);
  if (!dirty && outcome?.reason) host.append(note(outcome.reason, "bad"));
  if (operation.geometry) inspectUserGeometry(host, operation);
  const calculated = operation.calculated ?? {};
  const overrides = operation.overrides ?? {};
  const settings = planned?.operation_settings?.find((setting) => setting.id === operation.id) ?? {};
  const box = section(host, "Cutting settings");
  const tools = job.tool_library.only_use_these ? job.tool_library.tools : toolChoices();
  const selectedTool = calculated.tool ?? settings.tool;
  const operationKind = catalog?.operation_kinds?.find((kind) => kind.id === operation.kind);
  const editable = new Set(operationKind?.editable_params ?? []);
  if (editable.has("tool")) box.append(choose("Tool", overrides.tool ?? selectedTool ?? "", [
    ["", "Calculated"],
    ...tools.map((tool) => [tool.id, `${toolLabel(tool)}${tool.id === selectedTool ? " (calculated)" : ""}`]),
  ], (tool) => change(() => {
    operation.overrides ??= {};
    if (!tool || tool === selectedTool) delete operation.overrides.tool;
    else operation.overrides.tool = tool;
  }), "tool" in overrides));
  for (const [key, [label, min]] of Object.entries(CUTTING_FIELDS)) {
    const fallback = calculated[key] ?? settings[key];
    if (fallback == null && overrides[key] == null && !editable.has(key)) continue;
    box.append(entry(label, overrides[key] ?? fallback, (value) => change(() => {
      operation.overrides ??= {};
      if (value === undefined || value === fallback) delete operation.overrides[key];
      else operation.overrides[key] = value;
    }), { number: true, min, integer: key.endsWith("_passes"), custom: key in overrides }));
    if (key in overrides && fallback != null) box.append(el("p", "detail", `Calculated ${label.toLowerCase()} · ${fmt(fallback)}`));
  }
  if (editable.has("strategy")) {
    const fallback = calculated.strategy ?? settings.strategy ?? "automatic";
    box.append(choose("Roughing strategy", overrides.strategy ?? fallback, [
      ["automatic", "Automatic"], ["raster", "Raster"], ["offset", "Offset clearing"],
    ], (value) => change(() => {
      operation.overrides ??= {};
      if (value === fallback) delete operation.overrides.strategy;
      else operation.overrides.strategy = value;
    }), "strategy" in overrides));
  }
  if (Object.keys(overrides).length) {
    const reset = el("div", "buttons");
    reset.append(action("Reset to calculated", () => change(() => { operation.overrides = {}; })));
    box.append(reset);
  }
  if (!dirty) for (const item of calculated.notes ?? []) box.append(note(codeTitle(item)));
  addOperationControls(host);
}

function addOperationControls(host) {
  if (!job.setups.length || !planned || dirty) return;
  const box = section(host, "Manual operation");
  const setups = new Set(planned.plan.setups.map((setup) => setup.id));
  const setupId = existingOperation(selected)?.setup ?? job.setups.find(({ id }) => setups.has(id))?.id;
  const frame = planned.plan.setups.find((setup) => setup.id === setupId);
  if (!frame) return;
  const kind = el("select");
  for (const id of ["facing", "roughing", "parallel_finish"]) kind.add(new Option(displayName({ kind: id }), id));
  box.append(field("Kind", kind), action("Add operation", () => change(() => {
    const id = crypto.randomUUID();
    const order = Math.max(0, ...job.operations.map((op) => op.order ?? 0)) + 1;
    const dimension = frame.rotation[2].findIndex((value) => value !== 0);
    const normal = frame.rotation[2][dimension];
    const bbox = boundsOf(part.bbox);
    const top = normal * (bbox[normal > 0 ? "max" : "min"][dimension] - frame.origin_model[dimension]);
    const geometry = kind.value === "facing" ? { floor_z: top } : {};
    job.operations.push({ id, setup: setupId, order, kind: kind.value, enabled: true, overrides: {}, geometry });
    selected = id;
  })));
}

function inspectUserGeometry(host, operation) {
  const box = section(host, "Manual geometry");
  for (const [key, old] of Object.entries(operation.geometry)) {
    if (!Number.isFinite(old)) continue;
    box.append(entry(`${human(key)} (mm)`, old, (value) => {
      if (value !== undefined) change(() => { operation.geometry[key] = value; });
    }, { number: true }));
  }
  const buttons = el("div", "buttons");
  buttons.append(action("Remove operation", () => change(() => {
    job.operations = job.operations.filter((old) => old.id !== operation.id);
    selected = null;
  })));
  box.append(buttons);
}

function inspectSimulation(host) {
  host.append(el("h3", "", "Stock simulation"));
  const commands = el("div", "buttons");
  commands.append(action(simulated ? "Run again" : "Run simulation", simulate, { primary: true, disabled: !planned || dirty }));
  host.append(commands);
  if (!simulated) {
    host.append(el("p", "muted", dirty ? "Plan the current job to simulate it." : "Inspect the remaining stock and flagged moves."));
    return;
  }
  const setups = simulationSetups();
  const setup = setups.find((item) => item.setup === simSetup);
  if (setups.length > 1) host.append(choose("Display setup", simSetup, setups.map((value) => [value.setup, human(value.setup)]), (id) => {
    simSetup = id;
    render();
  }));
  if (setup) {
    const leftover = setup.leftover ?? setup.leftover_summary;
    if (leftover) {
      host.append(field("Target comparison", human(leftover.status)));
      if (Array.isArray(leftover.removed_mm3)) {
        host.append(field("Material removed", `${leftover.removed_mm3.map(fmt).join("–")} mm³`));
      }
      if (leftover.residual) host.append(field("Cells with definite leftover", fmt(leftover.residual.definite_cells)));
      if (leftover.gouge) host.append(field("Cells with definite gouges", fmt(leftover.gouge.definite_cells)));
      if (leftover.reason) host.append(note(leftover.reason, "warn"));
    }
    const milestones = setup.removed_material_timeline_indices ?? setup.removed_material_timeline;
    if (milestones?.length) host.append(field("Removal steps", fmt(milestones.length)));
  }
  const problem = selectedProblem();
  if (problem) {
    const info = section(host, human(problem.kind));
    info.append(note(problem.message, "bad"), field("Setup", human(problem.setup)));
    if (problem.op_id) info.append(field("Operation", displayName(existingOperation(problem.op_id) ?? { kind: problem.op_id })));
    if (problem.xyz) info.append(field("Location in setup (mm)", vectorText(problem.xyz)));
    if (problem.depth_mm != null) info.append(field("Depth (mm)", fmt(problem.depth_mm)));
    const found = moves.findIndex((move) => move.setup === problem.setup && move.id === problem.move_index);
    if (found >= 0) info.append(action("Show move", () => {
      simSetup = problem.setup;
      render();
      seek(found + 1);
    }));
  }
}

function inspectPost(host) {
  host.append(el("h3", "", "Postprocessor"));
  const processors = catalog?.postprocessors ?? [];
  const processor = processors.find((item) => item.id === job.postprocessor);
  host.append(choose("Dialect", job.postprocessor, optionPairs(processors), (id) => change(() => {
    job.postprocessor = id;
    job.post_options = {};
  })));
  for (const [key, schema] of Object.entries(processor?.options_schema?.properties ?? {})) {
    const title = schema.title ?? human(key);
    const value = job.post_options[key] ?? schema.default;
    const set = (next) => change(() => {
      if (next == null || next === "") delete job.post_options[key];
      else job.post_options[key] = next;
    }, !["program_number", "program_name", "line_numbers", "comments"].includes(key));
    if (schema.enum) {
      const choices = schema.enum.map((item) => [item, human(item)]);
      if (schema.default === undefined) choices.unshift(["", "Use job setting"]);
      host.append(choose(title, value, choices, set));
    }
    else if (schema.type === "boolean") host.append(check(title, value, set));
    else host.append(entry(title, value, set, {
      number: ["integer", "number"].includes(schema.type),
      integer: schema.type === "integer",
      min: schema.minimum,
      max: schema.maximum,
    }));
  }
  const eligibility = planned?.export;
  if (dirty || !planned) host.append(note("Plan the current job before posting.", "warn"));
  else if (!eligibility?.eligible) {
    const box = section(host, "Export blocked");
    for (const reason of eligibility?.blocking_reasons ?? []) box.append(note(codeTitle(reason), "bad"));
  }
  const commands = el("div", "buttons");
  commands.append(action("Check and post G-code", postProgram, {
    primary: true,
    disabled: !processor || dirty || !eligibility?.eligible,
  }));
  host.append(commands);
  if (!posted) return;
  for (const warning of posted.warnings ?? []) host.append(note(codeTitle(warning), "warn"));
  const [category, index] = (selected ?? "").split(":");
  const file = posted.files[category === "file" ? Number(index) : 0];
  if (file) {
    const output = section(host, file.name);
    const code = el("pre", "code", file.text);
    code.tabIndex = 0;
    code.setAttribute("aria-label", file.name);
    output.append(action("Download G-code", () => download(file.name, file.text, "text/plain"), { primary: true }), code);
    if (posted.files.length > 1) output.append(el("p", "detail", "Select a setup program from the file list."));
  }
  if (posted.checks?.length) {
    const report = section(host, "Post checks");
    for (const { setup, checks } of posted.checks) {
      const summary = [`${human(setup)} · ${fmt(checks.motions)} checked motions`];
      if (checks.linearized_arcs) summary.push(`${fmt(checks.linearized_arcs)} linearized arcs`);
      report.append(note(summary.join(" · "), "good"));
    }
  }
}

function renderInspector() {
  const host = $("inspector");
  host.replaceChildren();
  host.inert = !!busy;
  if (!part || !job) {
    host.append(el("p", "empty", "Open a STEP file to start a job."));
    return;
  }
  const inspectors = { part: inspectPart, setups: inspectSetups, operations: inspectOperations, simulate: inspectSimulation, post: inspectPost };
  inspectors[stage](host);
}

function renderHeader() {
  $("meta").textContent = part?.filename ?? "No part open";
  $("file").disabled = !!busy || !catalog;
  $("job-file").disabled = !part || !!busy;
  $("save-job").disabled = !job || !!busy;
  $("replan").disabled = !job || !!busy;
  $("replan").textContent = planned ? "Replan toolpaths" : "Plan toolpaths";
  for (const button of $("stages").querySelectorAll("button")) {
    if (button.dataset.stage === stage) button.setAttribute("aria-current", "step");
    else button.removeAttribute("aria-current");
    button.disabled = !!busy;
  }
  const status = $("plan-status");
  if (busy) {
    status.className = "plan-status";
    status.textContent = busy;
  } else if (dirty && planned) {
    status.className = "plan-status warn";
    status.textContent = "Edits pending · Replan to check";
  } else if (planned?.export?.eligible) {
    status.className = "plan-status good";
    status.textContent = posted ? "G-code checked" : "Ready to post";
  } else if (planned) {
    status.className = "plan-status warn";
    status.textContent = "Export blocked";
  } else {
    status.className = "plan-status";
    status.textContent = catalog ? "" : "Loading catalog…";
  }
}

const none = [];
let lastPaths = null;
let lastFocus = null;
let lastField = null;
function renderView() {
  if (!job) return;
  const active = new Set(layerChoices[stage]);
  const layer = $("layers");
  layer.replaceChildren();
  if (!view) return;
  const frames = dirty ? [] : planned?.plan.setups ?? [];
  const display = dirty ? none : moves;
  const focus = stage === "operations" && existingOperation(selected) ? selected : null;
  const colors = new Map(operationList().map((op, index) => [op.id, operationColor(index)]));
  view.setWorkholding(stockBounds(), job.fixtures, frames);
  if (lastPaths !== display || lastFocus !== focus) {
    view.setPaths(display, colors, focus);
    view.setMove(dirty ? 0 : atMove);
    lastPaths = display;
    lastFocus = focus;
  }
  const result = simulationSetups().find((item) => item.setup === simSetup);
  const stock = result?.stock;
  if (lastField !== stock) {
    if (stock) {
      view.setSimulation({
        basis: stock.min,
        spacing: [(stock.max[0] - stock.min[0]) / Math.max(1, stock.width - 1), (stock.max[1] - stock.min[1]) / Math.max(1, stock.height - 1)],
        columns: stock.width,
        rows: stock.height,
        heights: stock.heights_mm,
      }, frames.find((frame) => frame.id === simSetup));
    } else view.setSimulation();
    lastField = stock;
  }
  const unavailable = new Set();
  if (!job.fixtures.length) unavailable.add("fixtures");
  if (!frames.length) unavailable.add("axes");
  if (!display.length) {
    unavailable.add("cuts");
    unavailable.add("rapids");
  }
  if (!stock) unavailable.add("simulation");
  if (stage === "simulate" && !stock) active.add("part");
  for (const [key, title] of Object.entries(LAYERS)) {
    if (unavailable.has(key)) continue;
    const button = action(title, () => {
      if (active.has(key)) active.delete(key);
      else active.add(key);
      layerChoices[stage] = [...active];
      renderView();
    });
    button.setAttribute("aria-pressed", active.has(key));
    layer.append(button);
  }
  view.setLayers(Object.fromEntries(Object.keys(LAYERS).map((key) => [key, !unavailable.has(key) && active.has(key)])));
  const problem = selectedProblem();
  view.setProblem(problem?.xyz && toModel(frames.find((frame) => frame.id === problem.setup), problem.xyz));
  const forecast = $("view-note");
  forecast.hidden = !dirty || !planned;
  forecast.textContent = "Replan to show updated toolpaths";
}

function render() {
  renderHeader();
  renderTree();
  renderInspector();
  renderView();
  renderTimeline();
}

function renderTimeline() {
  const total = dirty ? 0 : moves.length;
  $("play").disabled = !total || !!busy;
  $("play").textContent = playFrame === null ? "Play" : "Pause";
  const scrub = $("scrub");
  scrub.disabled = !total || !!busy;
  scrub.max = total;
  scrub.value = atMove;
  const move = dirty ? null : moves[atMove - 1];
  const current = move && existingOperation(move.op);
  $("status").textContent = total ? `${fmt(atMove)} / ${fmt(total)} moves${current ? ` · ${displayName(current)}` : ""}` : "No toolpaths";
}

function seek(index) {
  atMove = index;
  view?.setMove(index);
  renderTimeline();
}

function stopPlaying() {
  if (playFrame !== null) cancelAnimationFrame(playFrame);
  playFrame = null;
}

function togglePlayback() {
  if (playFrame !== null) {
    stopPlaying();
    renderTimeline();
    return;
  }
  if (atMove >= moves.length) seek(0);
  const startMove = atMove;
  const start = performance.now();
  const speed = Math.max(12, moves.length / 45);
  const tick = (now) => {
    const elapsed = Math.max(0, now - start);
    const index = Math.min(moves.length, startMove + Math.floor(elapsed * speed / 1000));
    playFrame = index < moves.length ? requestAnimationFrame(tick) : null;
    seek(index);
  };
  playFrame = requestAnimationFrame(tick);
  renderTimeline();
}

$("file").addEventListener("change", (event) => {
  const file = event.target.files[0];
  if (file) void openStep(file);
  event.target.value = "";
});
$("job-file").addEventListener("change", (event) => {
  const file = event.target.files[0];
  if (file && part) void openJob(file);
  event.target.value = "";
});
$("save-job").addEventListener("click", saveJob);
$("replan").addEventListener("click", () => run("Planning toolpaths…", planToolpaths));
$("stages").addEventListener("click", (event) => {
  const button = event.target.closest("[data-stage]");
  if (button) setStage(button.dataset.stage);
});
$("camera").addEventListener("click", (event) => {
  const camera = event.target.closest("[data-view]")?.dataset.view;
  if (camera) view?.setCamera(camera);
});
$("play").addEventListener("click", togglePlayback);
$("scrub").addEventListener("input", (event) => {
  stopPlaying();
  seek(event.target.valueAsNumber);
});

void run("Loading catalog…", async () => {
  catalog = await request("catalog");
});
