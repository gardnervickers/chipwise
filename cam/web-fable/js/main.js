// Chipwise web-fable: application state, the three steps (Plan, Simulate, Export) and their panels.
import * as THREE from 'three';
import { api } from './api.js';
import { Playback, Stock, Timeline, toolShape } from './sim.js';
import { choices, clock, duration, h, icon, labelFor, problemTitle, sentence, trim } from './ui.js';
import { View } from './view3d.js';

const app = document.getElementById('app');
const SPEEDS = [1, 5, 20, 100];
const S = {
  screen: 'start', step: 'plan', job: null, libs: null, selected: null, sheet: false,
  verify: null, post: null, postFile: 0, postText: new Map(), busy: null, error: null, toast: null,
  sim: { playing: false, speed: 20, time: 0, compare: false, trail: true }, allPaths: false, focus: null,
  theme: localStorage.getItem('chipwise-theme') || 'light',
};
let view, stage, overlay, events, timeline, stock, playback, features, kinds;
let live = {};

const themes = {
  light: { part: '#c9ccd1', edge: '#3d4047', stockLine: '#8e8a80', path: '#4a5568', rapid: '#c0563f', accent: '#2b5ce6', warn: '#c27a09', bad: '#d0402f',
    stock: '#b9b3a6', cut: '#dfe2e6', fresh: '#cdd6ec', cutter: '#e9d9a6', shank: '#b8bcc4', holder: '#5a5e66' },
  dark: { part: '#8f949c', edge: '#0f1012', stockLine: '#6f6a60', path: '#a4adbd', rapid: '#e07a65', accent: '#7c9cff', warn: '#e0a440', bad: '#f0705f',
    stock: '#7d786d', cut: '#b9bec6', fresh: '#a9b2c9', cutter: '#d8c98f', shank: '#9a9ea6', holder: '#3c3f45' },
};
const stockColors = () => {
  const t = themes[S.theme];
  return { stock: new THREE.Color(t.stock), cut: new THREE.Color(t.cut), fresh: new THREE.Color(t.fresh) };
};

// ---------- data helpers ----------
const allOps = () => S.job?.setups.flatMap((setup) => setup.ops.map((op) => ({ ...op, setup }))) || [];
const findOp = (id) => allOps().find((op) => op.id === id);
const toolFor = (op) => S.libs.tools.find((tool) => tool.id === op.toolId) || { id: op.toolId || 'none', diameter: 6 };
const nameOf = (list, id) => list.find((item) => item.id === id)?.name || id;
const totalTime = () => S.job.setups.reduce((sum, setup) => sum + (setup.time || 0), 0);
const stockSize = () => stock ? [stock.nx, stock.ny] && view.box.getSize(new THREE.Vector3()) : null;

function toast(message) {
  S.toast = message;
  render();
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { S.toast = null; render(); }, 4200);
}

async function guard(work) {
  try { return await work(); } catch (error) {
    if (error.status === 409) { await refresh(); toast('The job changed underneath that edit. Showing the latest version.'); } else toast(sentence(error.message));
    return undefined;
  }
}

// ---------- loading ----------
async function open(input) {
  S.screen = 'loading';
  S.error = null;
  S.busy = { label: 'Reading the model', pct: 2 };
  S.job = null; S.verify = null; S.post = null; S.selected = null; S.step = 'plan'; S.sheet = false;
  S.sim.time = 0; S.sim.playing = false; S.sim.compare = false;
  timeline = stock = playback = null;
  render();
  try {
    S.libs ??= Object.fromEntries(await Promise.all(['materials', 'machines', 'tools', 'posts'].map(async (name) => [name, await api.library(name)])));
    kinds ??= await api.library('operation-kinds');
    const created = await api.create(input);
    api.setRev(created.rev);
    S.jobId = created.jobId;
    listen();
  } catch (error) {
    S.screen = 'start';
    S.error = sentence(error.message);
    render();
  }
}

const phaseLabel = { reading: 'Reading the model', features: 'Finding features', planning: 'Planning toolpaths', feeds: 'Working out feeds and speeds', verifying: 'Checking the result', posting: 'Writing G-code' };

function listen() {
  events?.close();
  events = api.events(S.jobId);
  events.onmessage = (message) => {
    const event = JSON.parse(message.data);
    if (S.job && event.rev < S.job.rev) return;
    if (event.type === 'phase') {
      if (event.phase === 'posting') return;
      S.busy = { label: phaseLabel[event.phase] || 'Working', pct: event.pct ?? S.busy?.pct ?? 10 };
      S.screen === 'loading' ? render() : paintStatus();
    } else if (event.type === 'rev') {
      if (event.state === 'ready') loadPlan();
      else if (event.state === 'planning') { S.busy = { label: 'Planning toolpaths', pct: 20 }; paintStatus(); }
      else if (event.state === 'error') { S.busy = null; refresh(); }
    } else if (event.type === 'verify') {
      if (event.pct >= 100) loadVerify();
      else if (!S.busy || S.busy.verify) { S.busy = { label: 'Checking the result', pct: event.pct, verify: true }; paintStatus(); }
    }
  };
}

async function refresh() {
  const job = await api.job(S.jobId);
  api.setRev(job.rev);
  S.job = job;
  render();
}

let planning = 0;
async function loadPlan() {
  const ticket = ++planning;
  try {
    const first = !S.job;
    const [job, paths, stockGlb, fixtureGlb, partGlb, featureList] = await Promise.all([
      api.job(S.jobId), api.paths(S.jobId), api.mesh(S.jobId, 'stock'), api.mesh(S.jobId, 'fixtures'),
      first ? api.mesh(S.jobId, 'part') : null, first ? api.features(S.jobId) : null,
    ]);
    if (ticket !== planning) return;
    api.setRev(job.rev);
    S.job = job;
    S.post = null;
    if (featureList) features = new Map(featureList.map((feature) => [feature.id, feature]));
    ensureView();
    const stockScene = await view.loadGlb(stockGlb);
    const box = new THREE.Box3().setFromObject(stockScene);
    const sameBox = view.box && view.box.equals(box);
    if (!sameBox) view.setStockBox(box);
    if (partGlb) view.setPart(await view.loadGlb(partGlb));
    try { view.setFixtures(await view.loadGlb(fixtureGlb)); } catch { /* no fixtures */ }

    const byId = new Map(paths.map((path) => [path.id, path]));
    const machine = S.libs.machines.find((item) => item.id === job.settings.machine?.profileId);
    const ops = allOps().filter((op) => op.enabled && byId.get(op.id)?.segs.length).map((op) => ({
      id: op.id, n: op.n, name: op.name, segs: byId.get(op.id).segs, kinds: byId.get(op.id).kinds, time: op.time,
      feed: +op.params.feed?.value || 0, plunge: +op.params.plunge?.value || 0,
      dir: op.setup.side === 'bottom' ? -1 : 1, cutter: toolShape(toolFor(op)), setup: op.setup.id,
      tool: toolFor(op), toolName: op.toolDescription, rpm: op.params.rpm?.value, stickout: +op.params.stickout?.value || 0,
    }));
    timeline = new Timeline(ops, job.settings.machine?.rapid || machine?.rapid || 6000);
    view.setPaths(timeline);
    stock = new Stock(box, stockColors(), 400);
    view.setSim(stock.group);
    playback = new Playback(timeline, stock);
    S.sim.time = Math.min(S.sim.time, timeline.total);
    if (S.selected && !findOp(S.selected)) S.selected = null;
    S.busy = S.busy?.verify ? S.busy : { label: 'Checking the result', pct: 0, verify: true };
    S.screen = 'work';
    render();
    applyScene();
    stepSim(0, true);
  } catch (error) {
    if (S.screen === 'loading') { S.screen = 'start'; S.error = sentence(error.message); render(); } else toast(sentence(error.message));
  }
}

async function loadVerify() {
  try {
    const [verify, job] = await Promise.all([api.verification(S.jobId), api.job(S.jobId)]);
    if (job.rev !== S.job?.rev) return;
    S.verify = verify;
    S.job = job;
    S.busy = null;
    view?.setCompare(null);
    S.sim.compare = false;
    render();
    applyScene();
  } catch { S.busy = null; paintStatus(); }
}

// ---------- scene wiring ----------
function ensureView() {
  if (view) return;
  stage = h('div.stage');
  overlay = h('div');
  view = new View(stage);
  stage.append(overlay);
  view.setTheme(themes[S.theme]);
  view.hooks.add((dt) => {
    if (S.step !== 'sim' || !playback) return;
    if (S.sim.playing) {
      S.sim.time += dt * S.sim.speed;
      if (S.sim.time >= timeline.total) { S.sim.time = timeline.total; S.sim.playing = false; render(); }
      stepSim(dt);
    }
    if (stock.commit()) view.invalidate();
  });
}

function opFaces(op) {
  const faces = new Set(op?.targets?.faces || []);
  for (const id of op?.targets?.features || []) for (const face of features?.get(id)?.faces || []) faces.add(face);
  return faces;
}

function applyScene() {
  if (!view || !timeline) return;
  const sim = S.step === 'sim';
  view.restyle({ mode: sim ? 'sim' : 'plan', selected: S.selected, all: S.allPaths, trail: S.sim.trail, compare: sim && S.sim.compare });
  view.showCompare(sim && S.sim.compare);
  view.highlight(sim ? null : opFaces(findOp(S.selected)));
  const pins = [];
  if (sim && S.focus != null) {
    const group = S.verify?.problemGroups?.find((item) => item.id === S.focus);
    for (const location of group?.locations || []) if (location.xyz) pins.push({ xyz: location.xyz, bad: group.severity === 'error' });
  }
  view.setPins(pins);
  if (sim) stepSim(0, true); else view.setFlip(false);
}

let hudTick = 0;
function stepSim(dt, force) {
  if (!playback || S.step !== 'sim' && !force) return;
  playback.seek(S.sim.time);
  const op = timeline.ops[timeline.opOf[playback.i]];
  if (!op) return;
  if (S.step === 'sim') {
    view.setTool(op.tool, op.stickout);
    view.poseTool(playback.tip[0], playback.tip[1], playback.tip[2], op.dir);
    view.trail(op.index, playback.i + 1);
    view.setFlip(op.dir < 0);
  }
  if (force || hudTick++ % 3 === 0) paintSim(op);
}

function paintSim(op) {
  if (S.step !== 'sim' || !live.head) return;
  const fraction = timeline.total ? S.sim.time / timeline.total : 0;
  live.head.style.left = `${fraction * 100}%`;
  live.clock.textContent = `${clock(S.sim.time)} / ${clock(timeline.total)}`;
  if (live.op !== op.index) {
    live.op = op.index;
    live.title.textContent = `${op.n} · ${op.name}`;
    live.tool.textContent = op.toolName || '';
    live.rows?.forEach((row, id) => {
      const index = timeline.ops.findIndex((item) => item.id === id);
      row.classList.toggle('playing', index === op.index);
      if (index === op.index) row.scrollIntoView({ block: 'nearest' });
      row.classList.toggle('done', index >= 0 && index < op.index);
    });
  }
  live.bands.forEach((band, index) => {
    const item = timeline.ops[index];
    band.style.width = `${Math.min(1, Math.max(0, (S.sim.time - item.t0) / Math.max(item.t1 - item.t0, 1e-6))) * 100}%`;
  });
  const cutting = timeline.kind[playback.i];
  live.hud.textContent = [
    `X ${playback.tip[0].toFixed(2).padStart(8)}`, `Y ${playback.tip[1].toFixed(2).padStart(8)}`, `Z ${playback.tip[2].toFixed(2).padStart(8)}`,
    `S ${String(op.rpm ?? '–').padStart(8)}`, `F ${String(cutting === 1 ? 'rapid' : cutting === 3 ? op.plunge : op.feed).padStart(8)}`,
  ].join('\n');
}

function setStep(step) {
  if (step === S.step) return;
  S.step = step;
  S.sheet = false;
  S.sim.playing = false;
  if (step === 'export') preparePost();
  render();
  applyScene();
}

function seek(time) {
  S.sim.time = Math.min(Math.max(time, 0), timeline.total);
  if (S.sim.compare) { S.sim.compare = false; render(); applyScene(); }
  stepSim(0, true);
}

async function toggleCompare() {
  if (!S.sim.compare && !view.compare && S.verify?.deviationMesh) {
    await guard(async () => view.setCompare(await view.loadGlb(await api.buffer(S.verify.deviationMesh))));
  }
  S.sim.compare = !S.sim.compare && Boolean(view.compare);
  S.sim.playing = false;
  render();
  applyScene();
}

// ---------- edits ----------
async function mutate(work) {
  const result = await guard(work);
  if (!result) return render();
  const job = result.job || await api.job(S.jobId);
  api.setRev(job.rev);
  S.job = job;
  S.post = null;
  S.verify = null;
  S.busy = { label: 'Planning toolpaths', pct: 10 };
  if (S.selected && !findOp(S.selected)) S.selected = result.op?.id || null;
  render();
  return result;
}
const editOp = (id, body) => mutate(() => api.editOp(S.jobId, id, body));
const editSettings = (body) => mutate(() => api.settings(S.jobId, body));
async function history(action) {
  await mutate(() => api.history(S.jobId, action));
}
async function moveOp(op, delta) {
  const order = op.setup.ops.map((item) => item.id);
  const at = order.indexOf(op.id);
  if (at + delta < 0 || at + delta >= order.length) return;
  order.splice(at, 1);
  order.splice(at + delta, 0, op.id);
  await mutate(() => api.reorder(S.jobId, { setup: op.setup.id, order }));
}

// ---------- export ----------
async function preparePost() {
  if (S.post || S.posting) return;
  S.posting = true;
  S.postText = new Map();
  const base = S.job.file.name.replace(/\.[^.]+$/, '');
  const post = S.libs.posts.find((item) => item.id === S.job.settings.post) || S.libs.posts[0];
  const result = await guard(() => api.post(S.jobId, { post: post.id, split: 'perSetup', fileName: base + (post.ext || '.ngc'), options: {} }));
  S.posting = false;
  S.post = result || { failed: true, files: [], checks: [], export: { eligible: false, blockedReasons: [] } };
  S.postFile = 0;
  render();
  showFile(0);
}
async function showFile(index) {
  S.postFile = index;
  const file = S.post?.files?.[index];
  if (file && !S.postText.has(file.url)) S.postText.set(file.url, await guard(() => api.text(file.url)) || '');
  render();
}
async function download() {
  for (const file of S.post.files) {
    const text = S.postText.get(file.url) ?? await api.text(file.url);
    const link = h('a', { href: URL.createObjectURL(new Blob([text], { type: 'text/plain' })), download: file.name });
    link.click();
    URL.revokeObjectURL(link.href);
  }
}

// ---------- views ----------
function status() {
  if (S.busy) return { tone: 'busy', text: `${S.busy.label}…` };
  const readiness = S.job.readiness;
  const groups = S.verify?.problemGroups?.filter((group) => group.blocksPost || group.severity === 'error') || [];
  const count = groups.length || readiness.blockers.length;
  if (readiness.state === 'ready') return { tone: 'ok', text: 'Ready to post' };
  if (readiness.state === 'blocked') return { tone: groups.some((group) => group.severity === 'error') ? 'bad' : 'warn', text: `${count} ${count === 1 ? 'thing' : 'things'} to review` };
  if (readiness.state === 'incomplete') return { tone: 'warn', text: 'Part incomplete' };
  return { tone: 'busy', text: 'Working…' };
}

function paintStatus() {
  if (!live.status || !S.job) return;
  const { tone, text } = status();
  live.status.replaceChildren(h('span.dot.' + tone), text);
  live.progress.hidden = !S.busy;
  live.progress.firstChild.style.width = `${Math.max(4, S.busy?.pct || 0)}%`;
}

function topBar() {
  live.status = h('button.status', { title: 'Open the review list', onClick: () => { setStep('sim'); } });
  live.progress = h('div.progress', {}, h('i'));
  const step = (id, label) => h('button', { 'aria-current': String(S.step === id), onClick: () => setStep(id) }, label);
  return h('header.bar', {},
    h('div.bar-left', {},
      h('span.mark', {}, 'chip', h('i', {}, 'wise')),
      h('button.file', { title: 'Open another part', onClick: () => { events?.close(); S.screen = 'start'; render(); } },
        h('b', {}, S.job.file.name), h('span.faint', {}, 'Open…')),
    ),
    h('nav.steps', {}, step('plan', 'Plan'), step('sim', 'Simulate'), step('export', 'Export')),
    h('div.bar-right', {},
      live.status,
      h('button.icon-btn', { title: 'Undo', onClick: () => history('undo') }, icon('undo')),
      h('button.icon-btn', { title: 'Redo', onClick: () => history('redo') }, icon('redo')),
      h('button.icon-btn', { title: 'Light or dark', onClick: toggleTheme }, icon('sun')),
    ),
    live.progress,
  );
}

function toggleTheme() {
  S.theme = S.theme === 'light' ? 'dark' : 'light';
  localStorage.setItem('chipwise-theme', S.theme);
  document.documentElement.dataset.theme = S.theme;
  view?.setTheme(themes[S.theme]);
  stock?.setColors(stockColors());
  view && (view.toolKey = null);
  if (S.screen === 'work') { render(); applyScene(); }
}

function sidePanel() {
  const { settings, file } = S.job;
  const size = view.box.getSize(new THREE.Vector3());
  live.rows = new Map();
  const row = (op) => {
    const flag = !op.enabled ? ['', 'off'] : op.status !== 'generated' ? ['warn', sentence(op.status.replace(/([A-Z])/g, ' $1').toLowerCase())]
      : op.edited ? ['edit', 'Edited'] : null;
    const node = h('button.op', {
      class: op.enabled ? '' : 'off', 'aria-selected': String(S.step === 'plan' && S.selected === op.id), title: op.reason || '',
      onClick: () => {
        if (S.step === 'sim') {
          const item = timeline.ops.find((entry) => entry.id === op.id);
          if (item) seek(item.t0 + 0.001);
          return;
        }
        if (S.step === 'export') S.step = 'plan';
        S.selected = S.selected === op.id ? null : op.id;
        S.sheet = false;
        render();
        applyScene();
      },
    },
      h('i.tick'), h('span.name', {}, op.name), h('span.t.num', {}, clock(op.time)),
      h('span.tool', {}, op.toolDescription || 'No tool'),
      flag && flag[1] !== 'off' ? h('span.flag.' + flag[0], {}, flag[1]) : null,
    );
    live.rows.set(op.id, node);
    return node;
  };
  return h('aside.side', {},
    h('button.job', { onClick: () => { S.sheet = !S.sheet; render(); } },
      h('div.row', {}, h('h2', {}, nameOf(S.libs.materials, settings.material)), h('span.edit', {}, 'Job setup')),
      h('p', {}, `Stock ${trim(size.x, 1)} × ${trim(size.y, 1)} × ${trim(size.z, 1)} mm`),
      h('p', {}, `${nameOf(S.libs.machines, settings.machine?.profileId)} · ${settings.wcs}`),
    ),
    h('div.ops', {}, S.job.setups.map((setup, index) => [
      h('div.setup-head', {}, h('h3', {}, `Setup ${index + 1} · ${setup.name}`), h('span.num.faint', {}, clock(setup.time))),
      setup.ops.map((op) => row({ ...op, setup })),
    ])),
    h('div.side-foot', {}, h('span', {}, `${allOps().length} operations`), h('b', {}, duration(totalTime()))),
  );
}

function fieldRow(op, key, param, editable) {
  const kind = kinds.find((item) => item.id === op.kind);
  const options = key === 'strategy' ? kind?.strategies?.map((item) => [item.value, item.label])
    : key === 'finishStrategy' ? ['parallel', 'waterline', 'scallop'].map((value) => [value, sentence(value)])
      : choices[key]?.map((value) => [value, sentence(value.replace(/([A-Z])/g, ' $1').toLowerCase())]);
  const commit = (value) => editOp(op.id, { params: { [key]: value } });
  const overridden = param.source === 'override';
  let control;
  if (typeof param.value === 'boolean') {
    control = h('select', { disabled: !editable, onChange: (event) => commit(event.target.value === 'true') },
      h('option', { value: 'true', selected: param.value }, 'Yes'), h('option', { value: 'false', selected: !param.value }, 'No'));
  } else if (options) {
    control = h('select', { disabled: !editable, onChange: (event) => commit(event.target.value) },
      options.map(([value, label]) => h('option', { value, selected: value === param.value }, label)));
  } else {
    const numeric = typeof param.value === 'number';
    control = [
      h('input', {
        class: (param.valid === false ? 'invalid ' : '') + (param.unit ? '' : 'nounit'), value: numeric ? trim(param.value, 3) : param.value ?? '',
        disabled: !editable, inputMode: numeric ? 'decimal' : 'text',
        onFocus: () => { S.why = key; paintWhy(op); },
        onChange: (event) => {
          const value = numeric ? Number(event.target.value) : event.target.value;
          if (numeric && !Number.isFinite(value)) { event.target.value = trim(param.value, 3); return; }
          commit(value);
        },
        onKeydown: (event) => { if (event.key === 'Enter') event.target.blur(); },
      }),
      param.unit ? h('span.unit', {}, param.unit) : null,
    ];
  }
  return h('div.field', {},
    h('label', {}, labelFor(key), overridden ? h('span.pip', { title: 'You changed this' }) : null,
      overridden ? h('button.reset', { onClick: () => editOp(op.id, { reset: [key] }) }, 'Reset') : null),
    h('div.box', {}, control),
  );
}

function paintWhy(op) {
  if (!live.why) return;
  const param = op.params[S.why];
  const text = param?.message || param?.reason || param?.explanations?.[0]?.text
    || (param?.source === 'calc' ? 'Calculated from the tool, material and machine.' : param?.source === 'job' ? 'Follows the job setup.' : '');
  live.why.hidden = !text;
  live.why.className = 'why' + (param?.valid === false ? ' bad' : '');
  live.why.textContent = text ? `${labelFor(S.why)}: ${text}` : '';
}

const PRIMARY = ['rpm', 'feed', 'plunge', 'stepdown', 'stepover'];
const HIDDEN = new Set(['coolant', 'material', 'wcs', 'rigidTap']);

function inspector(op) {
  const kind = kinds.find((item) => item.id === op.kind);
  const editable = new Set(kind?.editableParams || PRIMARY);
  const entries = Object.entries(op.params).filter(([key]) => !HIDDEN.has(key));
  const main = PRIMARY.filter((key) => op.params[key] && editable.has(key));
  const more = entries.filter(([key]) => !PRIMARY.includes(key) && editable.has(key));
  const facts = entries.filter(([key]) => !editable.has(key) && !PRIMARY.includes(key));
  const read = op.readouts || {};
  live.why = h('p.why', { hidden: true });
  const groups = new Map();
  for (const tool of S.libs.tools) {
    const group = sentence((tool.type || 'tool').replace(/_/g, ' ')) + 's';
    groups.set(group, [...(groups.get(group) || []), tool]);
  }
  const node = h('section.card.inspector', {},
    h('header', {},
      h('input', { value: op.name, 'aria-label': 'Operation name', onChange: (event) => editOp(op.id, { name: event.target.value }), onKeydown: (event) => { if (event.key === 'Enter') event.target.blur(); } }),
      h('button.icon-btn', { title: 'Close', onClick: () => { S.selected = null; render(); applyScene(); } }, icon('close')),
    ),
    h('div.body', {},
      op.status !== 'generated' || op.reason ? h('p.why.warn', { style: { marginTop: '12px' } }, sentence(op.reason || `This operation is ${op.status}.`)) : null,
      h('div.sect', {},
        h('h4', {}, 'Tool'),
        h('div.field.wide', { style: { gridTemplateColumns: '1fr' } }, h('select', { onChange: (event) => editOp(op.id, { toolId: event.target.value }) },
          [...groups].map(([group, tools]) => h('optgroup', { label: group },
            tools.map((tool) => h('option', { value: tool.id, selected: tool.id === op.toolId }, `T${tool.number} · ${tool.description || tool.name}`)))))),
      ),
      h('div.sect', {},
        h('h4', {}, 'Cutting'),
        main.map((key) => fieldRow(op, key, op.params[key], true)),
        live.why,
        read.chipLoad != null ? h('div.readout', {},
          h('div', {}, h('b', {}, trim(read.chipLoad, 3)), h('span', {}, 'mm/tooth')),
          h('div', {}, h('b', {}, trim(read.surfaceSpeed, 0)), h('span', {}, 'm/min')),
          h('div', {}, h('b', {}, `${trim(read.powerKw, 2)} kW`), h('span', {}, `${trim(read.powerPct, 0)}% load`),
            h('div.load', {}, h('i', { class: read.powerPct > 90 ? 'hot' : '', style: { width: `${Math.min(100, read.powerPct || 0)}%` } }))),
        ) : null,
        op.calculationNotes?.length ? h('p.faint', { style: { marginTop: '8px', fontSize: '12px' } }, op.calculationNotes[0]) : null,
      ),
      more.length || facts.length ? h('details.more', { open: S.moreOpen, onToggle: (event) => { S.moreOpen = event.target.open; } },
        h('summary', {}, `More settings (${more.length})`),
        more.map(([key, param]) => fieldRow(op, key, param, true)),
      ) : null,
    ),
    h('footer', {},
      h('button.btn.quiet', { title: 'Move earlier', onClick: () => moveOp(op, -1) }, '↑'),
      h('button.btn.quiet', { title: 'Move later', onClick: () => moveOp(op, 1) }, '↓'),
      h('span.spacer'),
      h('button.btn.quiet', { onClick: () => editOp(op.id, { enabled: !op.enabled }) }, op.enabled ? 'Skip' : 'Include'),
      h('button.btn.quiet', { onClick: () => mutate(() => api.duplicateOp(S.jobId, op.id)) }, 'Duplicate'),
      h('button.btn.quiet.danger', { onClick: () => { S.selected = null; mutate(() => api.deleteOp(S.jobId, op.id)); } }, 'Delete'),
    ),
  );
  return node;
}

function sheet() {
  const s = S.job.settings;
  const select = (value, options, onChange) => h('select', { onChange: (event) => onChange(event.target.value) },
    options.map((option) => {
      const [id, label] = Array.isArray(option) ? option : [option, option];
      return h('option', { value: id, selected: id === value }, label);
    }));
  const number = (value, onChange) => h('input', { value: trim(value, 3), inputMode: 'decimal', onChange: (event) => { const v = Number(event.target.value); if (Number.isFinite(v)) onChange(v); } });
  const field = (label, control) => h('div.field', {}, h('label', {}, label), h('div.box', {}, control));
  const groups = new Map();
  for (const material of S.libs.materials) groups.set(material.group, [...(groups.get(material.group) || []), material]);
  const allowance = typeof s.prefs?.finishAllowance === 'object' ? s.prefs.finishAllowance : { walls: s.prefs?.finishAllowance, floors: s.prefs?.finishAllowance };
  const size = view.box.getSize(new THREE.Vector3());
  return h('section.sheet', {},
    h('header', {}, h('h2', {}, 'Job setup'), h('button.icon-btn', { title: 'Close', onClick: () => { S.sheet = false; render(); } }, icon('close'))),
    h('div.body', {},
      h('div.sect', {}, h('h4', {}, 'Material and machine'),
        field('Material', h('select', { onChange: (event) => editSettings({ material: event.target.value }) },
          [...groups].map(([group, list]) => h('optgroup', { label: group }, list.map((item) => h('option', { value: item.id, selected: item.id === s.material }, item.name)))))),
        field('Machine', select(s.machine?.profileId, S.libs.machines.map((item) => [item.id, item.name]), (value) => editSettings({ machine: { profileId: value } }))),
        field('Coolant', select(s.coolant, [['auto', `Automatic (${s.coolantStatus?.value || 'off'})`], ['flood', 'Flood'], ['mist', 'Mist'], ['air', 'Air'], ['off', 'Off']], (value) => editSettings({ coolant: value }))),
      ),
      h('div.sect', {}, h('h4', {}, 'Stock'),
        s.stock?.mode === 'offset' ? h('div.trio', {},
          h('div', {}, h('label', {}, 'Sides, mm'), number(s.stock.sides, (v) => editSettings({ stock: { sides: v } }))),
          h('div', {}, h('label', {}, 'Top, mm'), number(s.stock.top, (v) => editSettings({ stock: { top: v } }))),
          h('div', {}, h('label', {}, 'Bottom, mm'), number(s.stock.bottom, (v) => editSettings({ stock: { bottom: v } }))),
        ) : h('p.muted', {}, `Stock is set as a ${s.stock?.mode}.`),
        h('p.result', {}, `Extra material around a ${S.job.file.size.map((v) => trim(v, 1)).join(' × ')} mm part gives ${trim(size.x, 1)} × ${trim(size.y, 1)} × ${trim(size.z, 1)} mm stock.`),
      ),
      h('div.sect', {}, h('h4', {}, 'Work zero'),
        field('Offset', select(s.wcs, ['G54', 'G55', 'G56', 'G57', 'G58', 'G59'], (value) => editSettings({ wcs: value }))),
        s.origin?.custom ? null : [
          field('X zero', select(s.origin?.x, [['min', 'Left edge'], ['center', 'Centre'], ['max', 'Right edge']], (value) => editSettings({ origin: { x: value } }))),
          field('Y zero', select(s.origin?.y, [['min', 'Front edge'], ['center', 'Centre'], ['max', 'Back edge']], (value) => editSettings({ origin: { y: value } }))),
          field('Z zero', select(s.origin?.z, [['stockTop', 'Top of stock'], ['partTop', 'Top of part'], ['bottom', 'Bottom']], (value) => editSettings({ origin: { z: value } }))),
        ],
      ),
      h('div.sect', {}, h('h4', {}, 'Finishing'),
        field('Leave on walls', number(allowance.walls, (v) => editSettings({ prefs: { finishAllowance: { ...allowance, walls: v } } }))),
        field('Leave on floors', number(allowance.floors, (v) => editSettings({ prefs: { finishAllowance: { ...allowance, floors: v } } }))),
        field('Direction', select(s.prefs?.cutDirection, [['climb', 'Climb'], ['conventional', 'Conventional']], (value) => editSettings({ prefs: { cutDirection: value } }))),
        field('Deburr edges', select(String(Boolean(s.prefs?.autoChamfer)), [['false', 'No'], ['true', 'Yes']], (value) => editSettings({ prefs: { autoChamfer: value === 'true' } }))),
      ),
    ),
  );
}

function viewBar() {
  const pressed = (on) => String(Boolean(on));
  const sim = S.step === 'sim';
  return h('div.viewbar', { style: sim ? { bottom: '92px' } : null },
    h('div.seg', {}, ['iso', 'top', 'front', 'right'].map((name) => h('button', { onClick: () => view.view(name) }, sentence(name)))),
    sim ? h('div.seg', {},
      h('button', { 'aria-pressed': pressed(S.sim.trail && !S.sim.compare), onClick: () => { S.sim.trail = !S.sim.trail; render(); applyScene(); } }, 'Path'),
      S.verify?.deviationMesh ? h('button', { 'aria-pressed': pressed(S.sim.compare), title: 'Colour the finished stock by how far it is from the part', onClick: toggleCompare }, 'Compare to part') : null,
    ) : h('div.seg', {},
      h('button', { 'aria-pressed': pressed(S.allPaths), title: 'Show every operation\'s toolpath at once', onClick: () => { S.allPaths = !S.allPaths; render(); applyScene(); } }, 'All toolpaths')),
  );
}

function review() {
  const groups = S.verify?.problemGroups || [];
  const setupName = (id) => S.job.setups.find((setup) => setup.id === id)?.name.replace(/\s*\(.*/, '') || id;
  const extra = S.job.readiness.blockers.filter((blocker) => blocker.target?.problem == null);
  const notes = S.job.readiness.notes || [];
  const clear = !groups.length && !extra.length;
  return h('section.card.review', {},
    h('header', {}, h('h3', {}, S.busy ? 'Checking…' : clear ? 'Nothing to review' : 'To review'),
      !S.busy && !clear ? h('span.faint', {}, `${groups.length + extra.length}`) : null),
    h('div.body', {},
      clear && !S.busy ? h('p.allclear', {}, 'The simulated part matches the model with no collisions or gouges.') : null,
      groups.map((group) => {
        const first = group.locations?.[0] || {};
        const blocking = group.blocksPost || group.severity === 'error';
        return h('button.finding', {
          onClick: () => { S.focus = S.focus === group.id ? null : group.id; applyScene(); if (S.focus != null && first.xyz) view.lookAt(first.xyz); },
        },
          h('span.dot.' + (group.severity === 'error' ? 'bad' : blocking ? 'warn' : '')),
          h('b', {}, problemTitle[group.kind] || sentence(group.kind)), h('span.n', {}, group.count === 1 ? '1 spot' : `${group.count} spots`),
          h('p', {}, `${setupName(group.setup)} setup${first.nearestOp ? `, near “${first.nearestOp.name}”` : ''}`),
          group.kind === 'left' && blocking ? h('p', {}, h('a', {
            href: '#', onClick: (event) => { event.preventDefault(); event.stopPropagation(); mutateAccept(first.problem); },
          }, 'Accept as intended')) : null,
        );
      }),
      extra.map((blocker) => h('button.finding', { onClick: () => { if (blocker.target?.op) { S.step = 'plan'; S.selected = blocker.target.op; render(); applyScene(); } } },
        h('span.dot.warn'), h('b', {}, sentence(blocker.kind)), h('span.n'), h('p', {}, blocker.text))),
      notes.length ? h('details.more', { style: { padding: '0 8px' } },
        h('summary', {}, `${notes.reduce((sum, note) => sum + (note.count || 1), 0)} notes`),
        notes.flatMap((note) => note.targets?.some((target) => target.text) ? note.targets.map((target) => target.text) : [note.detail || note.text])
          .map((text) => h('p.muted', { style: { padding: '4px 0', fontSize: '12px' } }, text))) : null,
    ),
  );
}

async function mutateAccept(problem) {
  const result = await guard(() => api.accept(S.jobId, problem));
  if (!result) return;
  S.job = result.job || S.job;
  api.setRev(S.job.rev);
  S.verify = await api.verification(S.jobId);
  S.post = null;
  render();
}

function transport() {
  const total = timeline.total || 1;
  live.head = h('i.head');
  live.clock = h('span.clock.num');
  live.title = h('b');
  live.tool = h('span.faint');
  live.op = -1;
  live.bands = [];
  const bands = timeline.ops.map((op, index) => {
    const fill = h('u');
    live.bands.push(fill);
    const flipGap = index > 0 && timeline.ops[index - 1].dir !== op.dir ? 3 : 0;
    return h('i', { title: `${op.n} · ${op.name}`, style: { position: 'absolute', left: `calc(${op.t0 / total * 100}% + ${flipGap}px)`, width: `max(1px, calc(${(op.t1 - op.t0) / total * 100}% - ${1 + flipGap}px))` } }, fill);
  });
  const track = h('div.track', {}, h('div.bands', {}, bands), live.head);
  const at = (event) => {
    const rect = track.getBoundingClientRect();
    seek((event.clientX - rect.left) / rect.width * total);
  };
  track.addEventListener('pointerdown', (event) => { track.setPointerCapture(event.pointerId); S.sim.playing = false; live.play.replaceChildren(icon('play')); at(event); });
  track.addEventListener('pointermove', (event) => { if (track.hasPointerCapture(event.pointerId)) at(event); });
  live.play = h('button.play', { title: 'Play or pause (space)', onClick: togglePlay }, icon(S.sim.playing ? 'pause' : 'play'));
  return h('section.card.transport', {},
    live.play,
    h('div.now', {}, live.title, live.tool, h('span.spacer'), live.clock),
    h('div.seg.speed', {}, SPEEDS.map((speed) => h('button', { 'aria-pressed': String(S.sim.speed === speed), onClick: () => { S.sim.speed = speed; render(); } }, `${speed}×`))),
    track,
  );
}

function togglePlay() {
  if (!timeline) return;
  if (S.sim.compare) { S.sim.compare = false; applyScene(); }
  if (!S.sim.playing && S.sim.time >= timeline.total - 0.01) S.sim.time = 0;
  S.sim.playing = !S.sim.playing;
  render();
}

function exportPage() {
  const post = S.post;
  const waiting = !post || (S.busy && !S.busy.verify);
  const eligible = post?.export?.eligible;
  const file = post?.files?.[S.postFile];
  const text = file ? S.postText.get(file.url) : null;
  const sections = (post?.sections || []).filter((section) => !file || section.file === file.name);
  const starts = new Map(sections.map((section) => [section.startLine, findOp(section.op)]));
  const reasons = [...new Set(post?.export?.blockedReasons || [])];
  const passes = [...new Map((post?.checks || []).map((check) => [check.text.replace(/\d+/g, '#') + check.status, check])).values()];
  const check = (state, title, detail) => h('div.check.' + state, {}, icon(state === 'pass' ? 'check' : state === 'fail' ? 'alert' : 'info'), h('div', {}, title, detail ? h('small', {}, detail) : null));
  let code;
  if (text) {
    const lines = text.split('\n');
    code = h('pre', {}, lines.map((line, index) => h('span', { class: starts.has(index + 1) ? 'sec' : line.trimStart().startsWith('(') || line.trimStart().startsWith(';') ? 'c' : '' }, line || ' ')));
  }
  return h('section.export', {},
    h('div.left', {},
      h('h2', {}, waiting ? 'Preparing the program…' : eligible ? 'Ready to run' : 'Not ready to run yet'),
      h('p.lede', {}, waiting ? 'Planning and checks need to finish first.'
        : `${post.files.length} ${post.files.length === 1 ? 'program' : 'programs'}, ${allOps().filter((op) => op.enabled).length} operations, about ${duration(totalTime())} of cutting.`),
      waiting ? null : h('div.checks', {},
        reasons.map((reason) => {
          const group = S.verify?.problemGroups?.find((item) => item.text === reason);
          const where = S.job.setups.find((setup) => setup.id === group?.setup)?.name.replace(/\s*\(.*/, '').toLowerCase();
          return check('fail', group ? `${problemTitle[group.kind] || sentence(group.kind)}${where ? `, ${where} setup` : ''}` : reason, 'Open Simulate to look at it, then fix or accept it.');
        }),
        S.job.readiness.blockers.filter((blocker) => !reasons.includes(blocker.text)).map((blocker) => check('fail', blocker.text)),
        passes.map((item) => check(item.status, item.text.replace(/\d+ motion blocks/, 'every motion block'))),
        (post.export?.limitations || []).map((item) => check('info', 'Before you press cycle start', item)),
      ),
      waiting ? null : h('div.actions', {},
        h('button.btn.primary.big', { disabled: !eligible, onClick: download }, post.files.length > 1 ? `Download ${post.files.length} programs` : 'Download G-code'),
        h('a.btn.big', { href: api.sheetUrl(S.jobId, 'html'), target: '_blank', style: { display: 'inline-flex', alignItems: 'center', textDecoration: 'none' } }, 'Setup sheet'),
        !eligible && reasons.length ? h('button.btn.big.quiet', { onClick: () => setStep('sim') }, 'Review in Simulate') : null,
      ),
    ),
    h('div.code', {},
      h('header', {},
        post?.files?.length ? h('div.seg', {}, post.files.map((item, index) => h('button', { 'aria-pressed': String(index === S.postFile), onClick: () => showFile(index) }, item.name))) : h('span.muted', {}, 'G-code'),
        h('span.spacer'), file ? h('span.faint.num', {}, `${file.lines.toLocaleString()} lines`) : null),
      code || h('pre', {}, h('span.c', {}, waiting ? 'Waiting for the plan…' : 'Loading…')),
    ),
  );
}

function startScreen() {
  const input = h('input', { type: 'file', accept: '.step,.stp', hidden: true, onChange: (event) => event.target.files[0] && open(event.target.files[0]) });
  const drop = h('button.drop', {
    onClick: () => input.click(),
    onDragover: (event) => { event.preventDefault(); drop.classList.add('over'); },
    onDragleave: () => drop.classList.remove('over'),
    onDrop: (event) => { event.preventDefault(); const file = event.dataTransfer.files[0]; if (file) open(file); },
  }, h('b', {}, 'Drop a STEP file here'), h('span.muted', {}, 'or click to choose one. Chipwise plans the toolpaths, you review and adjust.'));
  const sample = (id, title, text) => h('button.sample', { onClick: () => open(id) }, h('b', {}, title), h('span', {}, text));
  return h('main.start', {}, h('div.start-inner', {},
    h('h1', {}, 'chip', h('i', {}, 'wise')),
    h('p.lede', {}, 'From a STEP file to checked G-code.'),
    drop, input,
    h('div.samples', {},
      sample('bracket', 'Bracket', 'Shoulders, a slot and tapped holes'),
      sample('manifold', 'Manifold', 'Pockets and ports, two setups'),
      sample('mold', 'Mold', 'Sculpted 3D cavity')),
    S.error ? h('p.err', {}, S.error) : null,
    S.job ? h('p', { style: { marginTop: '14px' } }, h('a', { href: '#', onClick: (event) => { event.preventDefault(); S.screen = 'work'; listen(); render(); } }, `Back to ${S.job.file.name}`)) : null,
  ));
}

function render() {
  document.documentElement.dataset.theme = S.theme;
  live = { rows: live.rows };
  if (S.screen === 'start') return app.replaceChildren(startScreen());
  if (S.screen === 'loading') {
    return app.replaceChildren(h('main.start', {}, h('div.loading', {},
      h('b', {}, `${S.busy?.label || 'Working'}…`), h('div.rail', {}, h('i', { style: { width: `${Math.max(4, S.busy?.pct || 0)}%` } })))));
  }
  const op = S.step === 'plan' ? findOp(S.selected) : null;
  overlay.replaceChildren(...[
    viewBar(),
    S.step === 'plan' && op ? inspector(op) : null,
    S.step === 'plan' && !op && !S.sheet ? h('p.hint', {}, 'Pick an operation to see its toolpath and settings.') : null,
    S.step === 'sim' ? [h('pre.hud.num', {}, ''), review(), transport()] : null,
    S.step === 'sim' && S.sim.compare ? h('p.legend', {}, h('i'), 'Blue is material still on the part after every operation.') : null,
  ].flat().filter(Boolean));
  if (S.step === 'sim') live.hud = overlay.querySelector('.hud');
  const work = h('div.work', {}, sidePanel(), stage, S.sheet ? sheet() : null, S.step === 'export' ? exportPage() : null,
    S.toast ? h('div.toast', {}, S.toast) : null);
  app.replaceChildren(topBar(), work);
  paintStatus();
  if (S.step === 'sim' && playback) stepSim(0, true);
  view.invalidate();
}

addEventListener('keydown', (event) => {
  if (S.screen !== 'work' || /INPUT|SELECT|TEXTAREA/.test(event.target.tagName)) return;
  if (event.key === 'Escape') { S.sheet = false; S.selected = null; render(); applyScene(); }
  if ((event.metaKey || event.ctrlKey) && event.key === 'z') { event.preventDefault(); history(event.shiftKey ? 'redo' : 'undo'); }
  if (S.step !== 'sim') return;
  if (event.key === ' ') { event.preventDefault(); togglePlay(); }
  if (event.key === 'ArrowRight') seek(S.sim.time + timeline.total / 200);
  if (event.key === 'ArrowLeft') seek(S.sim.time - timeline.total / 200);
});

window.chipwise = { S, open, setStep, seek, get view() { return view; }, get timeline() { return timeline; } };
render();
const sampleParam = new URLSearchParams(location.search).get('sample');
if (sampleParam) open(sampleParam);
