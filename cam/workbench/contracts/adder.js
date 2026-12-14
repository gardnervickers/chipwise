// Explicit choices from the command catalogue and the machine's capabilities.
// Geometry only enters when the operator picks it.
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

const hasAll = (hay, words) => words.split(/\s+/).every((w) => hay.includes(w));

// What a search for a command looks at, and for one of its methods.
const commandText = (command) => [command.label, ...(command.search ?? [])].join(' ').toLowerCase();
function methodText(command, method, kind) {
  const p = kind.picker ?? {};
  return [command.label, method.label, ...(method.search ?? []), pickerName(kind), kind.name, p.summary, p.goodFor, p.keywords].join(' ').toLowerCase();
}

// Catalogue order is independent of the part and previous cuts. A command
// with several methods opens the list until the operator chooses one.
export function adderModel({manifest, job, filter = '', lab = true, open = new Set(), current = null}) {
  const words = filter.trim().toLowerCase();
  const now = current && manifest.kind(current)?.command;
  let hiddenLab = 0;
  const commands = [];
  for (const command of manifest.data?.commands ?? []) {
    const rows = [];
    for (const method of command.methods ?? []) {
      const kind = manifest.methodKind(method);
      if (!kind) continue;
      if (!lab && isExperimental(kind)) { hiddenLab++; continue; }
      const avail = manifest.availability(kind.id);
      const need = avail.available ? machineNeed(kind, job.rotaryAxes, job.rigidTap !== false) : null;
      rows.push({method, kind, ...(need ? {available:false, why:need} : avail),
        named:Boolean(words) && hasAll([method.label, ...(method.search ?? [])].join(' ').toLowerCase(), words),
        match:Boolean(words) && hasAll(methodText(command, method, kind), words)});
    }
    if (!rows.length) continue;
    // A command this machine can't plan yet stays listed, off, saying why.
    const usable = rows.filter((r) => r.available);
    const first = usable[0] ?? rows[0];
    // Words that name the command itself open only the methods they name.
    const named = words && hasAll(commandText(command), words);
    const picked = rows.filter((r) => (named ? r.named : r.match));
    if (words && !named && !picked.length) continue;
    const expanded = open.has(command.id) || command.id === now;
    commands.push({command, first, rows, shown:expanded ? rows : picked, expanded});
  }
  return {commands, hiddenLab};
}
