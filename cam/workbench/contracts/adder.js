// "Add a toolpath" in the settings pane, for one setup: the nine commands
// from the manifest, each opening to the methods that carry it out, with a
// picture of the path and a line on what each is for. A chip counts the
// features of this setup still waiting for that kind of toolpath (openWork);
// clicking it adds the toolpath targeting them. Experimental methods carry
// their own mark and can be hidden. Pointing at a row shows its card.
import { machinedBy, machineFeature } from './proposals.js';
import { alongAxis } from './picks.js';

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

// A wrapped cut uses one rotary whether a contact solver or a radial guide
// chooses its axis. On a plane, a solved cut depends on the wall geometry.
const MODES = [
  {tag:'3', words:'3-axis', when:(c) => c.chart === 'plane' && c.axis === 'fixed'},
  {tag:'3+2', words:'3+2 indexed', when:(c) => c.chart === 'tilted' && c.axis === 'fixed'},
  {tag:'4', words:'4-axis wrapped', when:(c) => c.chart === 'cylinder' && ['solver-owned', 'radial'].includes(c.axis)},
  {tag:'5', words:'5-axis', when:(c) => c.axis === 'lead-lean'},
  {tag:'Auto', words:'Tool axis follows the wall within machine limits', when:(c) => c.chart === 'plane' && c.axis === 'solver-owned'},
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

// A toolpath takes the work it targets only while it is in the program:
// switched on and made. One that failed or is switched off takes none. One
// being planned again keeps its place until it is decided, so a replan does
// not reopen every feature.
const inProgram = (op) => op.enabled !== false && (op.status === 'generated' || op.status === 'planning');

// Features of the setup with toolpath work that no toolpath in the program
// takes yet, each with the kinds that declare that work. It reads targets
// only, never the stock, so it says nothing about what was machined. A hole
// stays open for a stage its toolpaths leave: a drilled hole whose thread
// has no toolpath still counts.
export function openWork(manifest, job, features, setupId) {
  const out = [];
  const setup = job.setups.find((s) => s.id === setupId);
  const last = setup?.ops?.at(-1)?.orientation;
  const axis = last?.kind === 'tool_axis' ? last.axis : setup?.frame?.rotation?.[2];
  for (const feature of features ?? []) {
    if (manifest.feature(feature.kind).generic) continue;
    const done = machinedBy(job, feature).filter(({op}) => inProgram(op));
    const {suggested} = machineFeature(manifest, job, features, feature, setupId);
    const kinds = suggested.filter((o) => {
      if (o.score < 100) return false;
      const wants = manifest.kind(o.kind)?.schema?.targets?.holeKinds;
      if (!feature.holeKinds || !wants?.length) return !done.length;
      if (!alongAxis(feature, axis)) return false;
      // Drilling a pilot leaves the separate seat and thread available.
      if (wants.includes('any')) return !done.length;
      return wants.some((kind) => feature.holeKinds.includes(kind) &&
        !done.some(({op}) => manifest.kind(op.kind)?.schema?.targets?.holeKinds?.includes(kind)));
    }).map((o) => o.kind);
    if (kinds.length) out.push({feature, kinds});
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
// adds its best method: the one that fits the most features still waiting
// for it, else its first. A search that names a method (Waterline, Peck drill)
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
      const fit = fits.get(kind.id) ?? [];
      const targetIds = view === 'fits' ? fit.map((feature) => feature.id) : [];
      rows.push({method, kind, fit, targetIds, rank, ...(need ? {available:false, why:need} : avail),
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
