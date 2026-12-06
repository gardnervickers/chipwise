// "Add a toolpath" in the settings pane, for one setup. Every toolpath kind,
// grouped by the stage of the job it belongs to (as the manifest orders
// them), each with a picture of its path and a line on what it is for. A
// chip says how many features of this setup, not cut yet, it fits; clicking
// the chip adds the toolpath already cutting them. Experimental toolpaths
// carry their own mark and can be hidden. Pointing at a row shows its card.
import { h } from '../format.js';
import { machinedBy, machineFeature } from '../contracts/proposals.js';
import { FLASK, glyphSvg } from './glyphs.js';

const EXPERIMENTAL = 'experimental';

export const isExperimental = (kind) => kind?.picker?.maturity === EXPERIMENTAL;
export const pickerName = (kind) => kind?.picker?.name ?? kind?.name ?? '';

const valueOf = (raw) => (raw && typeof raw === 'object' && 'value' in raw ? raw.value : raw);

// Whether a toolpath in the job is experimental: its own kind is, or it
// holds the settings an experimental preset chooses (a strategy picked
// inside another kind counts too).
export function opIsExperimental(manifest, op) {
  if (isExperimental(manifest.kind(op.kind))) return true;
  for (const kind of manifest.kinds.values()) {
    const create = kind.create;
    if (!isExperimental(kind) || !Object.keys(create?.params ?? {}).length) continue;
    if (Object.entries(create.params ?? {}).every(([key, value]) => valueOf(op.params?.[key]) === value)) return true;
  }
  return false;
}

// How many axes a toolpath works with, read from the cells the server says
// the app plans: a fixed axis on a plane is 3-axis, on a tilted plane 3+2
// (indexed), on a cylinder 4-axis (wrapped), and a tool that leans while it
// cuts is 5-axis.
const MODES = [
  {tag:'3', words:'3-axis', when:(c) => c.chart === 'plane' && c.axis === 'fixed'},
  {tag:'3+2', words:'3+2 indexed', when:(c) => c.chart === 'tilted' && c.axis === 'fixed'},
  {tag:'4', words:'4-axis wrapped', when:(c) => c.chart === 'cylinder' && c.axis === 'fixed'},
  {tag:'5', words:'5-axis', when:(c) => c.axis === 'lead-lean'},
];
const MACHINE_AXES = {'xyz':3, 'xyza-table':4, 'xyzac-table-table':5};
const cellsOf = (kind) => kind?.schema?.app_supported ?? kind?.schema?.appSupported ?? [];

export function axisModes(kind) {
  const cells = cellsOf(kind);
  return MODES.filter((m) => cells.some(m.when));
}

// Whether the job's machine can run it: a machine with n rotary axes runs
// toolpaths the server plans for that many. Null when it can.
export function machineNeed(kind, rotaryAxes = []) {
  const cells = cellsOf(kind);
  if (!cells.length) return null;
  const axes = 3 + rotaryAxes.length;
  const counts = cells.map((c) => MACHINE_AXES[c.machine]).filter(Boolean);
  if (!counts.length || counts.includes(axes)) return null;
  const more = counts.filter((n) => n > axes);
  return `Needs a ${more.length ? Math.min(...more) : Math.max(...counts)}-axis machine.`;
}

const axesHtml = (kind) => {
  const modes = axisModes(kind);
  return modes.length ? `<span class="axes" title="${h(modes.map((m) => m.words).join(', '))}">${modes.map((m) => `<i>${m.tag}</i>`).join('')}</span>` : '';
};

// Features of the setup that no toolpath cuts yet, each with the kinds that
// declare they cut it.
export function openWork(manifest, job, features, setupId) {
  const out = [];
  for (const feature of features ?? []) {
    if (manifest.feature(feature.kind).generic) continue;
    if (machinedBy(job, feature).length) continue;
    const {suggested} = machineFeature(manifest, job, features, feature, setupId);
    if (suggested.length) out.push({feature, kinds:suggested.filter((o) => o.score >= 100).map((o) => o.kind)});
  }
  return out;
}

// Kind id → the open features it fits.
export function fitsByKind(open) {
  const fits = new Map();
  for (const {feature, kinds} of open) for (const kind of kinds) {
    if (!fits.has(kind)) fits.set(kind, []);
    fits.get(kind).push(feature);
  }
  return fits;
}

// How many toolpath kinds cut each feature kind among the open work: the
// fewer, the more a feature kind says about what a toolpath is for.
export function specificity(open) {
  const kinds = new Map();
  for (const {feature, kinds:ks} of open) {
    if (!kinds.has(feature.kind)) kinds.set(feature.kind, new Set());
    for (const k of ks) kinds.get(feature.kind).add(k);
  }
  return new Map([...kinds].map(([fk, set]) => [fk, set.size]));
}

const counted = (manifest, n, kind) => {
  const fk = manifest.feature(kind);
  return `${n} ${n === 1 ? fk.label.toLowerCase() : (fk.plural ?? `${fk.label.toLowerCase()}s`)}`;
};

// Feature kinds a toolpath fits, the most telling first: [[featureKind, n]].
function fitGroups(features, rank = new Map()) {
  const byKind = new Map();
  for (const f of features) byKind.set(f.kind, (byKind.get(f.kind) ?? 0) + 1);
  return [...byKind].sort((a, b) => ((rank.get(a[0]) ?? 0) - (rank.get(b[0]) ?? 0)) || (b[1] - a[1]));
}

// "2 pockets", or "2 pockets +8" when it fits other kinds of feature too.
export function fitWords(manifest, features, rank) {
  const [[kind, n], ...rest] = fitGroups(features, rank);
  const more = rest.reduce((sum, [, m]) => sum + m, 0);
  return `${counted(manifest, n, kind)}${more ? ` +${more}` : ''}`;
}

// "2 pockets and 8 holes".
export function fitSentence(manifest, features, rank) {
  const parts = fitGroups(features, rank).map(([kind, n]) => counted(manifest, n, kind));
  return parts.length > 1 ? `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}` : parts[0] ?? '';
}

function matches(kind, stage, words) {
  if (!words) return true;
  const p = kind.picker ?? {};
  const hay = [pickerName(kind), kind.name, p.summary, p.goodFor, p.keywords, stage?.label].join(' ').toLowerCase();
  return words.split(/\s+/).every((w) => hay.includes(w));
}

export function adderModel({manifest, job, setup, features, filter = '', view = 'all', lab = true}) {
  const open = openWork(manifest, job, features, setup.id);
  const fits = fitsByKind(open);
  const rank = specificity(open);
  const stages = [...(manifest.data?.toolpathStages ?? []), {id:'', label:'Other', note:''}];
  const known = new Set(stages.map((s) => s.id));
  const words = filter.trim().toLowerCase();
  const groups = stages.map((stage) => ({stage, rows:[]}));
  let hiddenLab = 0;
  for (const kind of manifest.kinds.values()) {
    const sid = known.has(kind.picker?.stage) ? kind.picker.stage : '';
    const group = groups.find((g) => g.stage.id === sid);
    if (!matches(kind, group.stage, words)) continue;
    const fit = fits.get(kind.id) ?? [];
    if (view === 'fits' && !fit.length) continue;
    if (!lab && isExperimental(kind)) { hiddenLab++; continue; }
    const avail = manifest.availability(kind.id);
    const need = avail.available ? machineNeed(kind, job.rotaryAxes) : null;
    group.rows.push({kind, fit, rank, ...(need ? {available:false, why:need} : avail)});
  }
  return {groups:groups.filter((g) => g.rows.length), fits, rank, hiddenLab};
}

export const badgeHtml = () => `<span class="labmark">${FLASK}Experimental</span>`;

function rowHtml(manifest, {kind, fit, rank, available, why}, current) {
  const exp = isExperimental(kind);
  // Switching a toolpath: no fit chips, and the kind it is now is marked.
  const words = fit.length && current == null ? fitWords(manifest, fit, rank) : '';
  const names = fitSentence(manifest, fit, rank);
  const now = kind.id === current;
  return `<div class="kindrow${exp ? ' exp' : ''}${now ? ' current' : ''}" data-kind-card="${h(kind.id)}">
    <button class="kindpick" data-add-kind="${h(kind.id)}" ${now ? 'aria-current="true"' : ''} ${available ? '' : `disabled title="${h(why)}"`}>
      ${glyphSvg(kind.picker?.glyph)}
      <span><b>${h(pickerName(kind))}</b>${axesHtml(kind)}${exp ? badgeHtml() : ''}<small>${h(available ? kind.picker?.summary ?? '' : why)}</small></span>
    </button>
    ${words && available ? `<button class="fitchip" data-add-kind="${h(kind.id)}" data-add-fits="${h(fit.map((f) => f.id).join(' '))}" title="${h(`Add it cutting ${names}`)}">${h(words)}</button>` : ''}
  </div>`;
}

export function adderHtml({manifest, job, setup, features, filter = '', view = 'all', lab = true, current = null}) {
  const {groups, hiddenLab} = adderModel({manifest, job, setup, features, filter, view, lab});
  const chip = (attr, on, label, cls = '') => `<button class="addchip${on ? ' on' : ''}${cls}" ${attr} aria-pressed="${on}">${label}</button>`;
  let out = `<div class="sec addhead">
    <div class="fld wide"><div class="box"><input type="search" id="kindfilter" placeholder="Filter by name or what it's for" value="${h(filter)}" autocomplete="off"></div></div>
    <div class="addchips">${chip('data-add-view="all"', view !== 'fits', 'All')}${chip('data-add-view="fits"', view === 'fits', 'Fits this part')}${chip('data-add-lab', lab, `${FLASK}Experimental`, ' lab')}</div></div>`;
  out += groups.map(({stage, rows}) => `<div class="sec addgroup"><div class="grouphead"><span class="label">${h(stage.label)}</span>${stage.note ? `<small>${h(stage.note)}</small>` : ''}</div>
    ${rows.map((row) => rowHtml(manifest, row, current)).join('')}</div>`).join('');
  if (!groups.length) out += `<div class="sec"><p class="note">${view === 'fits' ? 'Nothing left on this setup fits a toolpath.' : 'No toolpath matches.'}</p></div>`;
  if (hiddenLab) out += `<div class="sec"><p class="note">${hiddenLab} experimental hidden.</p></div>`;
  return out;
}

// The card beside the pane for the row under the pointer or focus.
export function kindCardHtml(manifest, kind, fit = [], rank) {
  const p = kind.picker ?? {};
  const exp = isExperimental(kind);
  const here = fit.length ? `${fitSentence(manifest, fit, rank)} not cut yet` : '';
  const axes = axisModes(kind).map((m) => m.words).join(', ');
  const rows = [['Good for', p.goodFor], ['Avoid', p.avoid], ['Axes', axes], ['Here', here]]
    .filter(([, v]) => v).map(([k, v]) => `<dt>${k}</dt><dd>${h(v)}</dd>`).join('');
  return `<h3>${h(pickerName(kind))}${exp ? badgeHtml() : ''}</h3>
    <div class="big">${glyphSvg(p.glyph)}</div>
    ${p.summary ? `<p>${h(p.summary)}</p>` : ''}
    ${rows ? `<dl>${rows}</dl>` : ''}
    ${exp ? '<div class="labnote">Experimental: you can plan and simulate it, but posting is blocked until it is proven, and it may change between builds.</div>' : ''}`;
}
