// Host stand-in for the corrections component: a list, an inspector slot and a
// store subscription. It follows the protocol in README.md exactly.
const $ = (id) => document.getElementById(id);

let fixture;
try {
  fixture = await import('./fixture.js');
} catch (error) {
  $('insp').innerHTML = '<div class="d-boot"><b>The frozen backend snapshot did not load.</b> Serve the repository root (not this folder) so <code>/.cache/feature-corrections-context/</code> is reachable. See README.md.</div>';
  throw error;
}
const { createFixture, bindCorrections } = fixture;

const fx = createFixture({ delayMs: 1200 });
const log = [];
let selection = { featureId: 'hole-A' };
let inspectorKey = null;
let applying = false;

const esc = (value) => String(value ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const note = (text) => { log.unshift({ at: new Date(), text }); log.length = Math.min(log.length, 12); renderLog(); };
const fmt = (n) => String(Number(n.toFixed(3))).replace(/^-/, '−');

/**
 * Host-side names, derived from the current document at render time. The store
 * notifies (and the sidebar renders) before onApplied runs, so names can't wait for it.
 */
function nameFor(kind, id) {
  const fixed = fx.label(kind, id);
  if (fixed) return fixed;
  const doc = fx.store.document;
  const feature = doc.features.find((item) => item.id === id);
  const def = feature?.geometry?.definition;
  if (def?.kind === 'hole' && Array.isArray(def.center)) return `Manual hole ⌀ ${fmt(def.diameter)} at X${fmt(def.center[0])} Y${fmt(def.center[1])}`;
  const region = doc.regions.find((item) => item.id === id);
  if (region) return `Manual region ${doc.regions.indexOf(region) + 1}`;
  const op = doc.operations.find((item) => item.id === id);
  if (op) return `${doc.operations.indexOf(op) + 1} · ${opKind(op)}`;
  return null;
}

const corrections = bindCorrections(fx, {
  label: nameFor,
  // The host owns apply, so it knows when one is running.
  async apply(intent) {
    applying = true; renderStatus();
    try { return await fx.editor.apply(intent); } finally { applying = false; renderStatus(); }
  },
  onApplied(result, info) { note(`${info.action} applied at revision ${result.revision}; validation ${result.validation?.status}.`); },
  onSelect(target) { selection = target; render(); },
});
const value = (entity, key) => { const layers = entity.values[key]; return layers ? layers.user ?? layers.tool ?? layers.auto : undefined; };
const opKind = (op) => ({ holes: 'Drill', pocket: 'Pocket', contour: 'Contour', facing: 'Facing' })[value(op, 'kind')] ?? 'Operation';
const sameTarget = (a, b) => JSON.stringify(Object.entries(a).sort()) === JSON.stringify(Object.entries(b).sort());

function row(target, title, sub, off = false) {
  const selected = sameTarget(target, selection);
  return `<button type="button" class="d-row${off ? ' off' : ''}" aria-pressed="${selected}" data-target="${esc(JSON.stringify(target))}">
    <span class="d-row-title">${esc(title)}</span><span class="d-row-sub">${esc(sub)}</span></button>`;
}
function renderSide() {
  const doc = fx.store.document;
  const features = doc.features.map((f) => row({ featureId: f.id }, nameFor('feature', f.id) ?? f.id,
    f.geometry?.selection === 'manual' ? 'Entered by hand' : `Recognized · ${f.geometry?.entityKeys?.join(', ') ?? ''}`));
  const regions = doc.regions.map((r) => row({ regionId: r.id }, nameFor('region', r.id) ?? r.id, `${r.geometry?.definition?.outer?.length ?? 0} vertices`));
  const ops = doc.operations.map((op) => row({ operationId: op.id }, nameFor('operation', op.id) ?? op.id,
    op.enabled ? `Tool ${value(op, 'toolId') ?? 'not saved'}` : 'Suppressed', !op.enabled));
  $('side').innerHTML = `<div class="d-head"><h2>Project</h2></div>
    <div class="d-section"><div class="d-title">Features</div>${features.join('')}</div>
    <div class="d-section"><div class="d-title">Manual regions</div>${regions.join('')}</div>
    <div class="d-section"><div class="d-title">Operations</div>${ops.join('')}</div>
    <div class="d-section">${row({}, 'Missed something?', 'Add a hole or region recognition didn’t find')}</div>`;
}

function inspectorHead() {
  const [kind, id] = Object.entries(selection)[0] ?? ['none', null];
  const kicker = { featureId: 'Feature', regionId: 'Manual region', operationId: 'Operation', none: 'Project' }[kind] ?? 'Item';
  const title = id ? nameFor(kind.replace('Id', ''), id) ?? id : 'Add missed geometry';
  return `<div class="d-insp-head"><div class="d-kicker">${esc(kicker)}</div><h2>${esc(title)}</h2></div>`;
}

/**
 * The host protocol: show(target) on every render (it describes only when the
 * target or context changed), then mount the slot. The inspector markup is
 * rebuilt only when the selection or revision changes, like the real host's
 * render(), which skips identical HTML.
 */
function render() {
  $('rev').textContent = `Revision ${fx.store.revision}`;
  $('undo').disabled = !fx.store.canUndo; $('redo').disabled = !fx.store.canRedo;
  renderSide();
  corrections.show(selection);
  const key = JSON.stringify([selection, fx.store.revision]);
  if (key !== inspectorKey) {
    inspectorKey = key;
    $('insp').innerHTML = `${inspectorHead()}<div class="d-insp-body"><div data-fc-slot></div></div>`;
  }
  corrections.mount($('insp').querySelector('[data-fc-slot]'));
  renderStatus();
}
function renderStatus() {
  const busy = applying;
  $('status').innerHTML = `<span class="d-item"><span class="d-dot${busy ? ' busy' : ''}"></span>${busy ? 'Applying a correction…' : 'Idle'}</span>
    <span class="d-item"><span class="d-dot warn"></span>No native engine in this demo: every check answers “unavailable”</span>
    <span class="d-grow"></span><span class="d-item">Setup ${esc(fx.getSetupId())} · mm</span>`;
}
function renderLog() {
  $('log').innerHTML = log.length ? log.map((item) => `<li><time>${item.at.toLocaleTimeString()}</time>${esc(item.text)}</li>`).join('')
    : '<li class="d-muted">Nothing yet.</li>';
}

$('side').addEventListener('click', (event) => {
  const button = event.target.closest('[data-target]');
  if (!button) return;
  selection = JSON.parse(button.dataset.target);
  render();
});
$('undo').addEventListener('click', () => { fx.store.undo(); note('Undo.'); });
$('redo').addEventListener('click', () => { fx.store.redo(); note('Redo.'); });
$('delay').addEventListener('change', (event) => { fx.setDelay(Number(event.target.value)); note(`Native answer delay ${event.target.value} ms.`); });
$('setup').addEventListener('change', (event) => { fx.setSetup(event.target.value); note(`Selected setup: ${event.target.value}.`); render(); });
$('stage').addEventListener('click', (event) => {
  const scenario = event.target.closest('[data-scenario]')?.dataset.scenario;
  if (scenario === 'redraw') {
    // An unrelated host re-render that replaces the inspector DOM, as app.js does when its HTML changes.
    inspectorKey = null; render();
    note('Redraw: the host replaced the inspector DOM. Same context, so nothing was described again.');
  } else if (scenario === 'elsewhere') {
    fx.store.transact('Edit elsewhere', (draft) => {
      const face = draft.operations.find((op) => op.id === 'face-1');
      if (face.values.feed_mm_min) delete face.values.feed_mm_min; else face.values.feed_mm_min = { user: 900 };
    });
    note('Another part of the app edited the project.');
  } else if (scenario === 'redetect') {
    fx.redetect(); render(); note('Recognition ran again: new catalog identity.');
  } else if (scenario === 'evict') {
    for (let i = 0; i < 40; i++) fx.editor.describe({});
    note('Described 40 times. Tokens older than the last 32 are gone from the editor.');
  }
});

fx.store.subscribe(() => render());
renderLog();
render();
