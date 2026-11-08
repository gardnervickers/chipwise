// Runs the real stepcam/demo/app.js under Node with a small fake DOM and a fake worker, so tests
// can click, type, open files, answer the page's worker messages in any order, and see what Save
// actually downloads. Only three.js and sim.js are stubbed (see hooks.mjs).
//
// The profile store and the Tool library and Machines screens are the real modules beside app.js
// unless a page asks for the contract mocks (openPage({ profiles: "mock" }), or
// STEPCAM_PROFILE_MODULES=mock for every page): those are profile-host-store-mock.mjs and
// profile-host-components-mock.mjs, test stand-ins written from the frozen contracts.
// { profiles: "actual-store" } is the real store with the mock screens.
import { register } from "node:module";
import { readFileSync } from "node:fs";

register("./hooks.mjs", import.meta.url);

const APP = new URL("../app.js", import.meta.url).href;
const TOOLS_JSON = readFileSync(new URL("../tools.json", import.meta.url), "utf8");
export const PROFILE_MODULES = process.env.STEPCAM_PROFILE_MODULES === "mock" ? "mock" : "actual";

// ------------------------------------------------------------------------------------------
// A fake DOM: enough of it for app.js. innerHTML is parsed into a flat list of elements, so
// the page's own querySelectorAll finds its buttons and inputs and binds them as in a browser.
// ------------------------------------------------------------------------------------------

const ENTITIES = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"' };
const decode = (s) => s.replace(/&(amp|lt|gt|quot);/g, (e) => ENTITIES[e]);
const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());

class ClassList {
  constructor(el) { this.el = el; }
  get names() { return new Set(this.el.className.split(/\s+/).filter(Boolean)); }
  set names(set) { this.el.className = [...set].join(" "); }
  add(...names) { const s = this.names; for (const n of names) s.add(n); this.names = s; }
  remove(...names) { const s = this.names; for (const n of names) s.delete(n); this.names = s; }
  toggle(name, on = !this.contains(name)) { if (on) this.add(name); else this.remove(name); return on; }
  contains(name) { return this.names.has(name); }
}

export class El {
  constructor(tag = "div", attrs = {}) {
    this.tagName = tag.toUpperCase();
    this.attributes = {};
    this.dataset = {};
    this.style = {};
    this.listeners = {};
    this.className = "";
    this.classList = new ClassList(this);
    this.textContent = "";
    this.title = "";
    this.value = "";
    this.hidden = false;
    this.disabled = false;
    this.checked = false;
    this.scrollTop = 0;
    this.clientWidth = 800; this.clientHeight = 400; this.offsetLeft = 0; this.offsetWidth = 100;
    this.html = "";
    this.parsed = [];
    this.kids = [];
    for (const [k, v] of Object.entries(attrs)) this.setAttribute(k, v);
  }
  setAttribute(k, v) {
    this.attributes[k] = v;
    if (k.startsWith("data-")) this.dataset[camel(k.slice(5))] = v;
    else if (k === "class") this.className = v;
    else if (["hidden", "disabled", "checked", "selected"].includes(k)) this[k] = true;
    else if (k === "value") this.value = v;
  }
  getAttribute(k) { return this.attributes[k] ?? null; }
  addEventListener(type, fn) { (this.listeners[type] ||= []).push(fn); }
  removeEventListener() {}
  // Calls the listeners whatever `disabled` says, as a script or a stale handler could.
  fire(type, extra = {}) {
    const event = { type, target: this, key: "", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, preventDefault() {}, stopPropagation() {}, ...extra };
    for (const fn of this.listeners[type] || []) fn(event);
  }
  click() {
    if (this.tagName === "A") page?.downloads.push({ name: this.download, blob: page.blobs.get(this.href) });
    this.fire("click");
  }
  set innerHTML(html) { this.html = html; this.parsed = parse(html); this.kids = []; }
  get innerHTML() { return this.html; }
  get children() { return [...this.parsed, ...this.kids]; }
  get firstChild() { return this.children[0] ?? null; }
  get lastChild() { return this.children.at(-1) ?? null; }
  append(...nodes) { this.kids.push(...nodes); }
  replaceChildren(...nodes) { this.html = ""; this.parsed = []; this.kids = [...nodes]; }
  querySelectorAll(selector) {
    const out = [];
    const walk = (el) => { for (const c of el.children) if (c instanceof El) { if (matches(c, selector)) out.push(c); walk(c); } };
    walk(this);
    return out;
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }
  closest() { return null; }
  getBoundingClientRect() { return { left: 0, top: 0, width: 800, height: 600 }; }
  getContext() { return { fillText() {} }; }
  focus() {}
  blur() {}
}

function parse(html) {
  const out = [];
  for (const [, tag, attrText] of html.matchAll(/<([a-zA-Z][\w-]*)((?:\s+[^\s=>]+(?:="[^"]*")?)*)\s*\/?>/g)) {
    const attrs = {};
    for (const [, k, v] of attrText.matchAll(/([^\s=]+)(?:="([^"]*)")?/g)) attrs[k] = v == null ? "" : decode(v);
    out.push(new El(tag, attrs));
  }
  return out;
}

// Selectors app.js uses: tag, .class and [attr] or [attr="v"], comma lists; for "a b" the last
// part only (the fake DOM is flat).
function matches(el, selector) {
  return selector.split(",").some((part) => {
    const last = part.trim().split(/\s+/).pop();
    const tag = last.match(/^[a-zA-Z][\w-]*/)?.[0];
    if (tag && tag.toUpperCase() !== el.tagName) return false;
    for (const [, cls] of last.matchAll(/\.([\w-]+)/g)) if (!el.classList.contains(cls)) return false;
    for (const [, k, v] of last.matchAll(/\[([\w-]+)(?:="([^"]*)")?\]/g)) {
      if (!(k in el.attributes) && !(k.startsWith("data-") && camel(k.slice(5)) in el.dataset)) return false;
      if (v != null && (el.attributes[k] ?? el.dataset[camel(k.slice(5))]) !== v) return false;
    }
    return true;
  });
}

// The visible text of an element: what was set as text or HTML, and what was appended to it.
export function text(el) {
  return decode(`${el.textContent} ${el.html.replace(/<[^>]*>/g, " ")} ${el.kids.filter((k) => k instanceof El).map(text).join(" ")}`).replace(/\s+/g, " ").trim();
}

// ------------------------------------------------------------------------------------------
// The page
// ------------------------------------------------------------------------------------------

let page = null;
let pages = 0;
export const PLATE = new TextEncoder().encode("ISO-10303-21; plate").buffer;

export const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
export async function until(condition, what = "condition") {
  for (let i = 0; i < 200; i++) { if (condition()) return; await tick(); }
  throw new Error(`timed out waiting for ${what}`);
}
export async function settle() { for (let i = 0; i < 10; i++) await tick(); }

class Page {
  constructor(storage) {
    this.ids = new Map();
    this.app = new El("div", { class: "app" });
    this.window = new El("window");
    this.sent = [];
    this.posted = [];  // the messages as posted, profile snapshot and all
    this.profiles = new WeakMap();
    this.downloads = [];
    this.blobs = new Map();
    this.storage = new Map(Object.entries(storage));
    this.worker = null;
  }
  // `sent` keeps each message's R2 wire fields (id, name, bytes, source, overrides, plan); the
  // profile snapshot posted with it is kept beside it, for profileOf.
  post(message) {
    this.posted.push(message);
    const { profileSnapshot, ...wire } = message;
    if ("profileSnapshot" in message) this.profiles.set(wire, profileSnapshot);
    this.sent.push(wire);
  }
  profileOf(message) { return this.profiles.get(message); }
  $(id) { if (!this.ids.has(id)) this.ids.set(id, new El("div", { id })); return this.ids.get(id); }
  get last() { return this.sent.at(-1); }
  // An answer names back the snapshot it was asked with, as the profile-aware worker does, unless
  // the test says otherwise (profileSnapshotId: null or another id).
  reply(message, data) {
    const out = structuredClone(data), snapshot = this.profileOf(message);
    if (out && out.profileSnapshotId === undefined) out.profileSnapshotId = snapshot?.id ?? null;
    if (out && out.profileBindings === undefined) out.profileBindings = snapshot ? structuredClone(snapshot.bindings) : null;
    this.worker.onmessage({ data: { id: message.id, data: out } });
  }
  fail(message, error) { this.worker.onmessage({ data: { id: message.id, error } }); }
  key(key) { this.window.fire("keydown", { key, target: new El() }); }
  stage(name) { this.key(String(["part", "setups", "operations", "simulate", "post"].indexOf(name) + 1)); }
  text(id) { return text(this.$(id)); }
  inspector() { return this.$("inspector"); }
  // The Save buttons on the Post stage, as rendered now.
  saveButtons() { this.stage("post"); return this.inspector().querySelectorAll("[data-save]"); }
  // Click a Save button even if it is disabled, and return what was downloaded, if anything.
  async press(button) {
    const before = this.downloads.length;
    button.fire("click");
    if (this.downloads.length === before) return null;
    const d = this.downloads.at(-1);
    return { name: d.name, text: await d.blob.text() };
  }
  async save(setup = "top") {
    const button = this.saveButtons().find((b) => b.dataset.save === setup);
    return button ? this.press(button) : null;
  }
  select(key) {
    const row = this.$("tree").querySelectorAll("[data-key]").find((el) => el.dataset.key === key);
    if (!row) throw new Error(`no row for ${key}`);
    row.fire("click");
  }
  editOperation(opId, setting, value) {
    this.stage("operations");
    this.select(opId);
    const input = this.inspector().querySelectorAll("[data-edit]").find((el) => el.dataset.edit === setting);
    input.value = String(value);
    input.fire("change");
  }
  input(selector) { return this.inspector().querySelector(selector); }
  setPlan(key, value) {
    this.stage("setups");
    const input = this.inspector().querySelectorAll("[data-plan]").find((el) => el.dataset.plan === key);
    input.value = String(value);
    input.fire("change");
  }
  setFlag(key, on) {
    this.stage("setups");
    const box = this.inspector().querySelectorAll("[data-plan-flag]").find((el) => el.dataset.planFlag === key);
    box.checked = on;
    box.fire("change");
  }
  undo() { this.$("undo").fire("click"); }
  dismiss() { this.$("banner").querySelector("button")?.fire("click"); }
  async open(name, bytes) {
    const count = this.sent.length;
    this.choose(new File([bytes], name));
    await until(() => this.sent.length > count, `${name} to be sent to the worker`);
    return this.last;
  }
  // Pick a file in the file input, or cancel the picker (no file), and wait for nothing.
  choose(file) { this.$("file").fire("change", { target: { files: file ? [file] : [], value: file?.name ?? "" } }); }
  drop(file) { this.window.fire("drop", { dataTransfer: { files: file ? [file] : [] } }); }
  storedJob() {
    const [key] = [...this.storage.keys()].filter((k) => k.startsWith("chipwise-job:"));
    return key ? JSON.parse(this.storage.get(key)) : null;
  }
}

// A file whose bytes (or text) come only when the test says: release() or reject(error).
export function held(name, content) {
  let release, reject;
  const gate = new Promise((resolve, fail) => { release = resolve; reject = fail; });
  const real = new File([content], name);
  const file = { name, arrayBuffer: () => gate.then(() => real.arrayBuffer()), text: () => gate.then(() => real.text()) };
  return { file, release: () => release(), reject: (error) => reject(error) };
}

// A fresh page, with its own module instance of app.js. It opens plate.step by itself; the
// returned page has that first message waiting for an answer. With `sample` (a function giving
// the bytes) the page reads plate.step through it and is returned without waiting for it.
export async function openPage({ storage = {}, sample = null, profiles = PROFILE_MODULES, fetchTools = null } = {}) {
  const p = new Page(storage);
  p.profileModules = profiles;
  page = p;
  globalThis.window = p.window;
  globalThis.document = {
    getElementById: (id) => p.$(id),
    querySelector: (s) => (s === ".app" ? p.app : null),
    querySelectorAll: (s) => [p.app, ...p.ids.values()].flatMap((el) => [...(matches(el, s) ? [el] : []), ...el.querySelectorAll(s)]),
    createElement: (tag) => new El(tag),
  };
  globalThis.localStorage = {
    getItem: (k) => p.storage.get(k) ?? null,
    setItem: (k, v) => p.storage.set(k, String(v)),
    removeItem: (k) => p.storage.delete(k),
  };
  globalThis.Worker = class { constructor() { p.worker = this; } postMessage(message) { p.post(message); } };
  // tools.json is the real file, which seeds the profile store; `fetchTools` can hold or fail it.
  const tools = async () => ({ ok: true, json: async () => JSON.parse(TOOLS_JSON), text: async () => TOOLS_JSON });
  globalThis.fetch = async (url) => (url === "plate.step"
    ? { ok: true, arrayBuffer: sample ?? (async () => PLATE.slice(0)) }
    : url === "tools.json" ? (fetchTools ? fetchTools(tools) : tools())
    : { ok: true, json: async () => ["aluminium_6061"] });
  globalThis.requestAnimationFrame = (fn) => setTimeout(() => fn(performance.now()), 0);
  globalThis.ResizeObserver = class { observe() {} };
  globalThis.devicePixelRatio = 1;
  URL.createObjectURL = (blob) => { const href = `blob:test/${p.blobs.size}`; p.blobs.set(href, blob); return href; };
  URL.revokeObjectURL = () => {};
  console.error = () => {};
  await import(`${APP}?page=${++pages}${profiles === "actual" ? "" : `&profiles=${profiles}`}`);
  if (sample) { await settle(); return p; }
  await until(() => p.sent.length === 1, "plate.step to be sent to the worker");
  return p;
}

// ------------------------------------------------------------------------------------------
// The worker's answers, in the agreed wire shape (backend-contract.txt)
// ------------------------------------------------------------------------------------------

export const SOURCE = { sha256: "a".repeat(64), part: 0 };
export const OTHER_SOURCE = { sha256: "b".repeat(64), part: 0 };

const ROTATIONS = { top: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], bottom: [[1, 0, 0], [0, -1, 0], [0, 0, -1]] };
export const TOOLS = [
  { number: 1, id: "em6", type: "end_mill", diameter: 6, flutes: 3 },
  { number: 2, id: "em3", type: "end_mill", diameter: 3, flutes: 2 },
  { number: 3, id: "drill5", type: "drill", diameter: 5 },
];
const hole = (f, diameter = 5) => ({ kind: "holes", features: [`f:${f}`], diameter, bottom: "through", centers: [[10, 10]] });
export const OPS = { roughing: { kind: "roughing", features: [] }, facing: { kind: "facing", features: [] }, h1: hole("h1"), h2: hole("h2", 6) };
export const PLATE_PLAN = { top: [OPS.roughing, OPS.h1, OPS.h2] };

// An answer for a plan of `setups` (setup id -> operations). `tag` goes into every program as a
// lowercase comment, so a test can tell which answer a saved file came from. `settings` are what
// the engine applied, by operation id; `outcomes` override the generated ones, by operation id.
// `requested` are the operationSettings rows, by operation id; left out when not given.
export function answer({
  setups = PLATE_PLAN, tag = "base", source = SOURCE, status = "complete", settings = {}, outcomes = {}, requested = null,
  post_error = null, exported = { eligible: true, blockedReasons: [], limitations: ["Fixtures and holders are not checked."] }, name = "plate.step",
} = {}) {
  const features = Object.values(setups).flat().flatMap((op) => op.features)
    .map((id) => ({ id, family: "holes", record: { diameter: 5, depth: 10, bottom: "through" }, faces: [] }));
  const plan = { setups: [], skipped: [], covered_by_roughing: [], warnings: [] };
  const programs = [], operationOutcomes = [];
  for (const [id, ops] of Object.entries(setups)) {
    plan.setups.push({ id, rotation: ROTATIONS[id], origin_model: [0, 0, 10], zero: "stock", stock: { min: [-2, -2, -11], max: [102, 62, 1] }, operations: ops });
    const nc = [`; answer ${tag}`], ranges = [], applied = [];
    ops.forEach((op, n) => {
      const opId = `${id}-${n + 1}-${op.kind}`;
      nc.push(`G0 X${n} Y0 Z5`, "G1 Z-1 F100", `G1 X${n + 1} F300`);
      ranges.push({ id: opId, start: 3 * n, end: 3 * n + 3 });
      applied.push({ id: opId, kind: op.kind, tool: "em6", stepdown_mm: 1, feed_mm_min: 300, spindle_rpm: 10000, ...settings[opId] });
      operationOutcomes.push(outcomes[opId] ?? { id: opId, setup: id, kind: op.kind, status: "generated", reason: null });
    });
    programs.push({ setup: id, nc: nc.join("\n"), operations: ranges, settings: applied });
  }
  const refused = status === "refused";
  return {
    name, notice: null, ms: 1,
    analysis: { features, binding: { face_count: 6 } },
    mesh: { bbox: [[0, 0, 0], [100, 60, 10]], faces: [], indices: [], positions: [], edges: [] },
    tools: TOOLS, machine: { name: "Test mill", output_units: "mm" }, toolLibrary: { plan: {} },
    source, plan, programs: refused ? [] : programs, log: [], post_error, status, operationOutcomes,
    ...(exported === null ? {} : { export: exported }),  // null: an engine that does not say
    ...(requested ? { operationSettings: Object.entries(requested).map(([id, row]) => ({ id, ...row })) } : {}),
  };
}

// A refusal of `opId` as the engine reports it: no programs, the refused operation and the
// others not made, and the export denied with the reason.
export function refusal(opId, reason, { setups = PLATE_PLAN, settings = {}, requested = null } = {}) {
  const outcomes = {};
  for (const [id, ops] of Object.entries(setups)) {
    ops.forEach((op, n) => {
      const o = `${id}-${n + 1}-${op.kind}`;
      outcomes[o] = { id: o, setup: id, kind: op.kind, status: o === opId ? "refused" : "blocked", reason: o === opId ? reason : null };
    });
  }
  return answer({ setups, settings, outcomes, requested, status: "refused", post_error: reason, tag: "refused", exported: { eligible: false, blockedReasons: [reason], limitations: [] } });
}
