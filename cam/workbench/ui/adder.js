// "Add a toolpath" in the settings pane, for one setup: the nine commands
// from the manifest, each opening to the methods that carry it out, with a
// picture of the path and a line on what each is for. A chip says how many
// features of this setup, not cut yet, it fits; clicking the chip adds the
// toolpath already cutting them. Experimental methods carry their own mark
// and can be hidden. Pointing at a row shows its card.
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
export function machineNeed(kind, rotaryAxes = [], rigidTap = true) {
  // A Tap taps rigidly; a machine that can't is offered Thread mill instead.
  if (!rigidTap && kind.schema?.taps) return "This machine doesn't tap rigidly.";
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

// A toolpath cuts what it targets only while it is in the program: switched
// on and made. One that failed or is switched off cuts nothing. One being
// planned again keeps its place until it is decided, so a replan does not
// reopen every feature.
const inProgram = (op) => op.enabled !== false && (op.status === 'generated' || op.status === 'planning');

// Features of the setup that no toolpath in the program cuts yet, each with
// the kinds that declare they cut it.
export function openWork(manifest, job, features, setupId) {
  const out = [];
  for (const feature of features ?? []) {
    if (manifest.feature(feature.kind).generic) continue;
    if (machinedBy(job, feature).some(({op}) => inProgram(op))) continue;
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

const hasAll = (hay, words) => words.split(/\s+/).every((w) => hay.includes(w));

// What a search for a command looks at, and for one of its methods.
const commandText = (command) => [command.label, ...(command.search ?? [])].join(' ').toLowerCase();
function methodText(command, method, kind) {
  const p = kind.picker ?? {};
  return [command.label, method.label, ...(method.search ?? []), pickerName(kind), kind.name, p.summary, p.goodFor, p.keywords].join(' ').toLowerCase();
}

// The nine commands, each with the methods that carry it out. A command
// adds its best method: the one that fits the most features nothing cuts
// yet, else its first. A search that names a method (Waterline, Peck drill)
// lists that method under its command, to add pinned.
export function adderModel({manifest, job, setup, features, filter = '', view = 'all', lab = true, open = new Set(), current = null}) {
  const work = openWork(manifest, job, features, setup.id);
  const fits = fitsByKind(work);
  const rank = specificity(work);
  const words = filter.trim().toLowerCase();
  const now = current && manifest.kind(current)?.command;
  let hiddenLab = 0;
  const commands = [];
  for (const command of manifest.data?.commands ?? []) {
    const rows = [];
    for (const method of command.methods ?? []) {
      const kind = method.available !== false && manifest.kind(method.kind);
      if (!kind) continue;
      if (!lab && isExperimental(kind)) { hiddenLab++; continue; }
      const avail = manifest.availability(kind.id);
      const need = avail.available ? machineNeed(kind, job.rotaryAxes, job.rigidTap !== false) : null;
      rows.push({method, kind, fit:fits.get(kind.id) ?? [], rank, ...(need ? {available:false, why:need} : avail),
        named:Boolean(words) && hasAll([method.label, ...(method.search ?? [])].join(' ').toLowerCase(), words),
        match:Boolean(words) && hasAll(methodText(command, method, kind), words)});
    }
    if (!rows.length) continue;
    // A command this machine can't plan yet stays listed, off, saying why.
    const usable = rows.filter((r) => r.available);
    const best = usable.length ? usable.reduce((a, b) => (b.fit.length > a.fit.length ? b : a)) : rows[0];
    if (view === 'fits' && !best.fit.length) continue;
    // Words that name the command itself open only the methods they name.
    const named = words && hasAll(commandText(command), words);
    const picked = rows.filter((r) => (named ? r.named : r.match));
    if (words && !named && !picked.length) continue;
    const expanded = open.has(command.id) || command.id === now;
    commands.push({command, best, rows, shown:expanded ? rows : picked, expanded});
  }
  return {commands, fits, rank, hiddenLab};
}

export const badgeHtml = () => `<span class="labmark">${FLASK}Experimental</span>`;

function methodHtml(manifest, {kind, method, fit, rank, available, why}, current) {
  const exp = isExperimental(kind);
  // Switching a toolpath: no fit chips, and the method it is now is marked.
  const words = fit.length && current == null ? fitWords(manifest, fit, rank) : '';
  const names = fitSentence(manifest, fit, rank);
  const now = kind.id === current;
  return `<div class="kindrow method${exp ? ' exp' : ''}${now ? ' current' : ''}" data-kind-card="${h(kind.id)}">
    <button class="kindpick" data-add-kind="${h(kind.id)}" ${now ? 'aria-current="true"' : ''} ${available ? '' : `disabled title="${h(why)}"`}>
      ${glyphSvg(kind.picker?.glyph)}
      <span><b>${h(method.label)}</b>${axesHtml(kind)}${exp ? badgeHtml() : ''}<small>${h(available ? kind.picker?.summary ?? '' : why)}</small></span>
    </button>
    ${words && available ? `<button class="fitchip" data-add-kind="${h(kind.id)}" data-add-fits="${h(fit.map((f) => f.id).join(' '))}" title="${h(`Add it cutting ${names}`)}">${h(words)}</button>` : ''}
  </div>`;
}

function commandHtml(manifest, {command, best, rows, shown, expanded}, current) {
  const words = best.available && best.fit.length && current == null ? fitWords(manifest, best.fit, best.rank) : '';
  const names = fitSentence(manifest, best.fit, best.rank);
  const methods = rows.filter((r) => r.available).map((r) => r.method.label).join(' · ');
  const more = rows.length > 1;
  return `<div class="sec addgroup cmd${expanded ? ' open' : ''}" data-command="${h(command.id)}">
    <div class="kindrow cmdrow" data-kind-card="${h(best.kind.id)}">
      <button class="kindpick" data-add-kind="${h(best.kind.id)}" ${best.available ? '' : `disabled title="${h(best.why)}"`}>${glyphSvg(best.kind.picker?.glyph)}
        <span><b>${h(command.label)}</b><small>${h(best.available ? methods : best.why)}</small></span></button>
      ${words ? `<button class="fitchip" data-add-kind="${h(best.kind.id)}" data-add-fits="${h(best.fit.map((f) => f.id).join(' '))}" title="${h(`Add it cutting ${names}`)}">${h(words)}</button>` : ''}
      ${more ? `<button class="expand" data-add-expand="${h(command.id)}" aria-expanded="${expanded}" aria-label="Methods" title="Methods">${expanded ? '▴' : '▾'}</button>` : ''}
    </div>
    ${shown.length ? `<div class="methods">${shown.map((row) => methodHtml(manifest, row, current)).join('')}</div>` : ''}
  </div>`;
}

// The suggested set for a setup, ticked by default: what each toolpath
// is and what it cuts, and one button that adds the ticked ones.
// The suggested toolpaths the search words name; with no words, all.
export function suggestionShown(rows, filter = '') {
  const words = filter.trim().toLowerCase();
  return words ? rows.filter((r) => hasAll(`${r.label} ${r.why ?? ''}`.toLowerCase(), words)) : rows;
}

// The suggested toolpaths left out when the set is added: the unticked,
// and those the search hides.
export function suggestionSkipped(rows, off, filter = '') {
  const shown = new Set(suggestionShown(rows, filter).map((r) => r.id));
  return rows.filter((r) => off.has(r.id) || !shown.has(r.id)).map((r) => r.id);
}

export function suggestionHtml(suggestion, filter = '') {
  const {rows: all, off = new Set(), error} = suggestion;
  if (error) return `<div class="sugset"><p class="note warn">${h(error)}</p></div>`;
  if (!all) return `<div class="sugset"><p class="note">Finding what this setup can cut…</p></div>`;
  if (!all.length) return `<div class="sugset"><p class="note">Nothing left on this setup to suggest.</p></div>`;
  const rows = suggestionShown(all, filter);
  if (!rows.length) return `<div class="sugset"><p class="note">No suggested toolpath matches.</p></div>`;
  const n = rows.filter((r) => !off.has(r.id)).length;
  return `<div class="sugset">${rows.map((r) => `<label class="sugrow"><input type="checkbox" data-sug-id="${h(r.id)}"${off.has(r.id) ? '' : ' checked'}>
      <span><b>${h(r.label)}</b>${r.why ? `<small>${h(r.why)}</small>` : ''}</span></label>`).join('')}
    <button class="btn primary addsuggest" data-sug-add${n ? '' : ' disabled'}>${n === 1 ? 'Add 1 toolpath' : `Add ${n} toolpaths`}</button></div>`;
}

export function adderHtml({manifest, job, setup, features, filter = '', view = 'all', lab = true, current = null, open = new Set(), suggest = false, suggestion = null}) {
  const {commands, hiddenLab} = adderModel({manifest, job, setup, features, filter, view, lab, open, current});
  const chip = (attr, on, label, cls = '') => `<button class="addchip${on ? ' on' : ''}${cls}" ${attr} aria-pressed="${on}">${label}</button>`;
  let out = `<div class="sec addhead">
    <div class="fld wide"><div class="box"><input type="search" id="kindfilter" placeholder="Search" value="${h(filter)}" autocomplete="off"></div></div>
    <div class="addchips">${chip('data-add-view="all"', view !== 'fits', 'All')}${chip('data-add-view="fits"', view === 'fits', 'Fits this part')}${chip('data-add-lab', lab, `${FLASK}Experimental`, ' lab')}</div>
    ${suggest ? `<button class="btn addsuggest${suggestion ? ' on' : ''}" data-add-suggest aria-expanded="${Boolean(suggestion)}">Suggest a set for this setup</button>` : ''}</div>`;
  if (suggest && suggestion) out += suggestionHtml(suggestion, filter);
  out += commands.map((row) => commandHtml(manifest, row, current)).join('');
  if (!commands.length) out += `<div class="sec"><p class="note">${view === 'fits' ? 'Nothing left on this setup fits a toolpath.' : 'No match.'}</p></div>`;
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
    ${exp ? '<div class="labnote">Experimental: it may change between builds.</div>' : ''}`;
}
