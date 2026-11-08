/**
 * Feature corrections: an inspector section over createFeatureEdits() descriptors.
 *
 * The host owns describe/apply, the ProjectStore and native validation. This
 * component holds drafts only: raw input bound to the descriptor token and the
 * context identity the draft was opened under. It never keeps a project copy,
 * never looks inside a token, and never submits a draft on its own. A stale
 * draft needs an explicit Refresh, which retires its values.
 *
 * Host protocol and API: apps/web/feature-corrections-demo/README.md.
 */

// ---------------------------------------------------------------- escaped templating
const RAW = Symbol('fc.raw');
const esc = (value) => String(value ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const raw = (markup) => ({ [RAW]: String(markup) });
function part(value) {
  if (value == null || value === false) return '';
  if (Array.isArray(value)) return value.map(part).join('');
  if (typeof value === 'object' && RAW in value) return value[RAW];
  return esc(value);
}
function html(strings, ...values) {
  let out = strings[0];
  for (let i = 0; i < values.length; i++) out += part(values[i]) + strings[i + 1];
  return raw(out);
}
const flat = (fragment) => part(fragment);
const attr = (name, value) => (value == null || value === false ? '' : raw(` ${name}="${esc(value === true ? '' : value)}"`));

// Same 16px stroke family as the host icons.
const ICONS = {
  alert: '<path d="M8 2.5 14 13H2z"/><path d="M8 6.5v3"/><circle cx="8" cy="11.3" r=".4" fill="currentColor"/>',
  stop: '<circle cx="8" cy="8" r="5.8"/><path d="m5.5 5.5 5 5"/>',
  info: '<circle cx="8" cy="8" r="5.8"/><path d="M8 7.2v3.6"/><circle cx="8" cy="5.2" r=".4" fill="currentColor"/>',
  check: '<path d="m3.5 8.5 3 3 6-7"/>',
  minus: '<circle cx="8" cy="8" r="5.8"/><path d="M5.5 8h5"/>',
  x: '<path d="m4 4 8 8M12 4l-8 8"/>',
  plus: '<path d="M8 3v10M3 8h10"/>',
  chevronRight: '<path d="m6.5 4.5 3.5 3.5-3.5 3.5"/>',
  chevronDown: '<path d="m4.5 6.5 3.5 3.5 3.5-3.5"/>',
  hole: '<circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="2.4"/>',
  pocket: '<path d="M2.5 3.5h11v9h-11z"/><path d="M5 6h6v4H5z" stroke-dasharray="1.6 1.4"/>',
  contour: '<path d="M3 4.5 7 2.5l6 2.5-1 7-6 1.5-3.5-4z"/>',
  tool: '<path d="M6.5 2.5h3v4h-3zM7 6.5h2v7H7z"/>',
  eyeOff: '<path d="M2.5 2.5l11 11M6.6 6.7A2 2 0 0 0 9.3 9.4M4.3 4.9C2.7 6 1.8 8 1.8 8S4 12.2 8 12.2c1.3 0 2.4-.4 3.3-1M7 3.9c.3 0 .7-.1 1-.1 4 0 6.2 4.2 6.2 4.2s-.5 1-1.4 2"/>',
  undo: '<path d="M5.5 4 3 6.5 5.5 9"/><path d="M3 6.5h6.5a3.5 3.5 0 0 1 0 7H7"/>',
  refresh: '<path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.8v2.8h-2.8"/>',
  target: '<circle cx="8" cy="8" r="5.5"/><circle cx="8" cy="8" r="1.6" fill="currentColor"/>',
  dot: '<circle cx="8" cy="8" r="2.5" fill="currentColor"/>',
};
const icon = (name, cls = '') => raw(`<svg class="fc-i ${cls}" viewBox="0 0 16 16" aria-hidden="true">${ICONS[name] ?? ICONS.dot}</svg>`);

// ---------------------------------------------------------------- copy
const ACTION_COPY = {
  'correct-hole': { icon: 'hole', group: 'here', apply: 'Apply correction', done: 'Hole corrected',
    text: 'Fix the position, size, depth or bottom of this hole, or its tool.' },
  'assign-operation': { icon: 'tool', group: 'here', apply: 'Apply', done: 'Operation updated',
    text: 'Choose the saved tool for the operation. Manual regions can also switch between pocket and contour.' },
  'reset-field': { icon: 'undo', group: 'here', apply: 'Reset value', done: 'Value reset',
    text: 'Remove a value you set. The detected value applies again, if there is one.' },
  'suppress-operation': { icon: 'eyeOff', group: 'here', apply: 'Suppress operation', done: 'Operation suppressed',
    text: 'Turn off the whole operation. Everything it machines stops being cut.' },
  'add-hole': { icon: 'plus', group: 'add', apply: 'Add hole', done: 'Hole added',
    text: 'Recognition missed a hole. Describe it in setup coordinates; a drilling operation is added for it.' },
  'add-pocket-region': { icon: 'pocket', group: 'add', apply: 'Add pocket', done: 'Pocket region added',
    text: 'Enter a closed boundary and levels. A pocket operation clears inside it.' },
  'add-contour-region': { icon: 'contour', group: 'add', apply: 'Add contour', done: 'Contour region added',
    text: 'Enter a boundary and a floor. A contour operation follows it.' },
};
// Plain words for what each action needs. These restate the backend requirement;
// they never guess which part of it failed. The backend reason stays available as detail.
const UNAVAILABLE_COPY = {
  'correct-hole': { text: 'Only a hole with its own drilling operation in this setup can be corrected here.',
    next: 'If it is drilled together with other holes, select that operation to change their tool. “Add explicit missed hole” (under Add what recognition missed) adds a separate hole, but the grouped operation still drills the detected one; suppressing that operation stops every hole in it.' },
  'assign-operation': { text: 'This needs exactly one operation in this setup that machines the selection.',
    next: 'Select the operation itself in the operations list.' },
  'suppress-operation': { text: 'This needs exactly one operation in this setup that machines the selection and is still turned on.',
    next: 'Select the operation itself in the operations list.' },
  'reset-field': { text: 'Nothing here can be reset from this panel.' },
};
const ACTION_ORDER = ['correct-hole', 'assign-operation', 'reset-field', 'suppress-operation', 'add-hole', 'add-pocket-region', 'add-contour-region'];

const FIELD_COPY = {
  center: { label: 'Center', help: 'Hole axis in setup X and Y.' },
  centers: { label: 'Centers' },
  diameter: { label: 'Diameter' },
  top_z: { label: 'Top Z', help: 'Where cutting starts, in setup Z.' },
  bottom_z: { label: 'Bottom Z', help: 'Deepest point. Must be below Top Z.' },
  bottom: { label: 'Bottom' },
  exit_clear_mm: { label: 'Exit clearance', help: 'How far the drill may travel past the exit of a through hole. You declare this; it is not measured. The native engine checks it against the modeled fixtures. Without it, a through hole is saved but stays unresolved.' },
  toolId: { label: 'Tool', help: 'A saved tool ID. Whether it fits and can cut here is decided by the native engine.' },
  outer: { label: 'Boundary' },
  holes: { label: 'Inner boundaries', help: 'Closed loops inside the boundary, such as islands.' },
  floor_z: { label: 'Floor Z', help: 'Final depth of the region, in setup Z.' },
  kind: { label: 'Strategy' },
  scope: { label: 'Reset on' },
  field: { label: 'Value' },
  feed_mm_min: { label: 'Feed' },
  spindle_rpm: { label: 'Spindle speed' },
};
const OPTION_COPY = {
  bottom: { through: 'Through', flat: 'Flat', drill_point: 'Drill point', unknown: 'Unknown' },
  kind: { pocket: 'Pocket', contour: 'Contour', holes: 'Drill holes', facing: 'Facing', roughing: 'Roughing' },
  scope: { feature: 'Feature', operation: 'Operation' },
};
const ORIGIN_COPY = { user: ['Your value', 'accent'], tool: ['Set automatically', ''], auto: ['Detected', ''] };

const CODE_COPY = {
  STALE_EDIT: { tone: 'warn', title: 'This correction is out of date' },
  EDIT_PENDING: { tone: 'warn', title: 'Another correction is still being checked', next: 'Wait for it to finish, then apply again.' },
  NO_CHANGE: { tone: 'unk', title: 'Nothing would change', next: 'These values already match the project.' },
  INVALID_EDIT: { tone: 'bad', title: 'These values can\u2019t be used' },
  ACTION_UNAVAILABLE: { tone: 'warn', title: 'Not available for this selection' },
  SHARED_GEOMETRY: { tone: 'warn', title: 'This geometry is shared' },
  UNSUPPORTED_STRATEGY: { tone: 'warn', title: 'Strategy not supported here' },
  NO_OVERRIDE: { tone: 'unk', title: 'There is no value of yours to reset' },
  NO_AUTOMATIC_GEOMETRY: { tone: 'unk', title: 'Nothing detected to go back to', next: 'This geometry was entered by hand. Correct it instead.' },
  STALE_VALIDATION: { tone: 'bad', title: 'The native check answered for a different edit' },
  INVALID_VALIDATION: { tone: 'bad', title: 'The native check evidence was incomplete' },
  VALIDATION_UNAVAILABLE: { tone: 'bad', title: 'The correction couldn\u2019t be completed' },
  SOURCE_UNAVAILABLE: { tone: 'warn', title: 'Recognition doesn\u2019t match this part', next: 'Run recognition for the current source and part, then check again.', retry: true },
  SETUP_UNAVAILABLE: { tone: 'warn', title: 'Setup doesn\u2019t match', next: 'Choose the setup this item belongs to, then check again.', retry: true },
  TARGET_UNAVAILABLE: { tone: 'warn', title: 'This item isn\u2019t in the project now', next: 'It may have been removed by Undo. Select another item.' },
  UNRESOLVED_SELECTION: { tone: 'warn', title: 'The recognized feature can\u2019t be found',
    next: 'The current recognition no longer contains the feature this item refers to. Select the operation that machines it to suppress or reassign it, or run recognition again.' },
  DESCRIBE_FAILED: { tone: 'warn', title: 'Couldn\u2019t read this selection', next: 'Nothing was changed. Check again; if it keeps failing, reopen the project.', retry: true },
  HOST_ERROR: { tone: 'bad', title: 'The correction request failed', next: 'No result came back, so it is unknown whether anything changed. Check Undo before trying again.' },
};
const codeCopy = (code) => CODE_COPY[code] ?? { tone: 'warn', title: 'Not available' };

const VALIDATION_COPY = {
  native_checked: { tone: 'ok', icon: 'check', title: 'Native checks ran for this edit' },
  unresolved: { tone: 'warn', icon: 'alert', title: 'Saved without machining evidence' },
  intent_only: { tone: 'unk', icon: 'minus', title: 'Saved as intent only' },
  not_validated: { tone: 'unk', icon: 'minus', title: 'Not checked in this session' },
};
const SCOPE_COPY = { selected_setup_ordered_prefix: 'This setup only, operations in order up to the edited one.' };
const NOT_APPROVAL = 'Not export approval and not a physical machining check. Generate the program and review it before running.';

// ---------------------------------------------------------------- values
const own = (value, key) => value != null && Object.prototype.hasOwnProperty.call(value, key);
const clone = (value) => (value === undefined ? undefined : structuredClone(value));
const MINUS = '\u2212';
const MM = new Set(['center', 'centers', 'diameter', 'top_z', 'bottom_z', 'exit_clear_mm', 'floor_z']);
const unitOf = (key) => (MM.has(key) ? 'mm' : key === 'feed_mm_min' ? 'mm/min' : key === 'spindle_rpm' ? 'rpm' : '');
const HOLE_GEOMETRY = new Set(['center', 'centers', 'diameter', 'top_z', 'bottom_z', 'bottom']);

function fmt(value, digits = 3) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return String(value);
  const text = String(Number(value.toFixed(digits)) || 0);
  return text.startsWith('-') ? MINUS + text.slice(1) : text;
}
const prettify = (key) => {
  const words = String(key).replace(/([a-z])([A-Z])/g, '$1 $2').replace(/[_-]+/g, ' ').trim().toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
};
const fieldLabel = (key, fallback) => FIELD_COPY[key]?.label ?? (fallback && fallback !== key ? fallback : prettify(key));
const optionText = (fieldKey, option) => OPTION_COPY[fieldKey]?.[option.value] ?? (fieldKey === 'field' ? fieldLabel(option.value) : String(option.label ?? option.value));
const shortId = (id) => { const text = String(id ?? ''); return text.length > 22 ? `${text.slice(0, 20)}\u2026` : text; };

function fmtValue(value, key) {
  if (value === null || value === undefined) return 'none';
  const unit = unitOf(key);
  if (typeof value === 'number') return unit ? `${fmt(value)} ${unit}` : fmt(value);
  if (typeof value === 'boolean') return value ? 'yes' : 'no';
  if (typeof value === 'string') return OPTION_COPY[key]?.[value] ?? value;
  if (Array.isArray(value)) {
    const point = (p) => `X ${fmt(p[0])}, Y ${fmt(p[1])}`;
    if (value.length === 2 && value.every(Number.isFinite) && (key === 'center' || key === 'location')) return `${point(value)}${unit ? ' mm' : ''}`;
    if (key === 'centers' && value.every((p) => Array.isArray(p) && p.length === 2)) return value.length === 1 ? `${point(value[0])} mm` : `${value.length} positions`;
    if (value.every((v) => typeof v === 'number')) return `${value.map((v) => fmt(v)).join(', ')}${unit ? ` ${unit}` : ''}`;
    if (value.every(Array.isArray)) return `${value.length} ${value.length === 1 ? 'point' : 'points'}`;
    return `${value.length} ${value.length === 1 ? 'item' : 'items'}`;
  }
  return `${Object.keys(value).length} fields`;
}

// Normalizes a trailing zero bulge so [x,y,0] and [x,y] compare equal.
function normal(value) {
  if (!Array.isArray(value)) return value;
  if (value.length === 3 && value.every((v) => typeof v === 'number') && value[2] === 0) return value.slice(0, 2);
  return value.map(normal);
}
const same = (a, b) => JSON.stringify(normal(a)) === JSON.stringify(normal(b));
const hasCurrent = (field) => own(field, 'value') && field.value !== null && field.value !== undefined;

const NUMBER = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i;
function parseNumber(input) {
  const text = String(input ?? '').trim().replace(/^[\u2212\u2013]/, '-');
  if (!text) return { empty: true };
  if (!NUMBER.test(text)) return { error: 'Enter a number, like 4.2 or -11' };
  const value = Number(text);
  if (!Number.isFinite(value) || Math.abs(value) > 1e6) return { error: 'Enter a value within \u00b11,000,000' };
  return { value: value === 0 ? 0 : value };
}

const str = (value) => (value === null || value === undefined ? '' : String(value));
const vertexRaw = (point) => [str(point?.[0]), str(point?.[1]), point?.length > 2 ? str(point[2]) : ''];
function initialRaw(field, preset) {
  const value = preset !== undefined ? preset : field.value;
  switch (field.type) {
    case 'point2': return Array.isArray(value) ? [str(value[0]), str(value[1])] : ['', ''];
    case 'ring': return Array.isArray(value) ? value.map(vertexRaw) : [];
    case 'rings': return Array.isArray(value) ? value.map((ring) => (Array.isArray(ring) ? ring.map(vertexRaw) : [])) : [];
    default: return str(value);
  }
}

function parseRing(rows, name) {
  const filled = rows.filter((row) => row.some((cell) => String(cell).trim() !== ''));
  if (!filled.length) return { empty: true, value: [] };
  const points = [];
  for (const [index, row] of rows.entries()) {
    if (!row.some((cell) => String(cell).trim() !== '')) continue;
    const x = parseNumber(row[0]); const y = parseNumber(row[1]); const bulge = parseNumber(row[2]);
    if (x.empty || y.empty) return { error: `${name}: vertex ${index + 1} needs X and Y` };
    if (x.error || y.error || bulge.error) return { error: `${name}: vertex ${index + 1} has a value that isn\u2019t a number` };
    points.push(bulge.empty || bulge.value === 0 ? [x.value, y.value] : [x.value, y.value, bulge.value]);
  }
  if (points.length < 3) return { error: `${name} needs at least 3 vertices` };
  return { value: points };
}

/** Options shown for a select field; reset values follow the chosen scope. */
function optionsFor(field, draft, corrections) {
  const options = Array.isArray(field.options) ? field.options : [];
  if (field.key !== 'field' || draft.actionId !== 'reset-field') return options;
  const scope = draft.raw.scope;
  const resettable = options.filter((option) => corrections.some((row) => row.scope === scope && row.key === option.value && row.canReset));
  return resettable;
}

function parseField(field, input, draft, corrections) {
  switch (field.type) {
    case 'number': {
      const parsed = parseNumber(input);
      if (parsed.error || parsed.empty) return parsed;
      if (field.key === 'diameter' && parsed.value <= 0) return { error: 'Diameter must be more than 0' };
      if (Number.isFinite(field.min) && parsed.value < field.min) return { error: `Must be ${fmt(field.min)} or more` };
      return parsed;
    }
    case 'point2': {
      const [x, y] = [parseNumber(input?.[0]), parseNumber(input?.[1])];
      if (x.empty && y.empty) return { empty: true };
      if (x.empty || y.empty) return { error: 'Enter both X and Y' };
      if (x.error || y.error) return { error: x.error ?? y.error };
      return { value: [x.value, y.value] };
    }
    case 'select': {
      const value = String(input ?? '');
      if (!value) return { empty: true };
      if (!optionsFor(field, draft, corrections).some((option) => option.value === value)) return { error: 'Choose one of the listed options' };
      return { value };
    }
    case 'tool-id': {
      const value = String(input ?? '').trim();
      return value ? { value } : { empty: true };
    }
    case 'ring': return parseRing(input ?? [], fieldLabel(field.key, field.label));
    case 'rings': {
      const rings = [];
      for (const [index, rows] of (input ?? []).entries()) {
        const parsed = parseRing(rows, `Inner boundary ${index + 1}`);
        if (parsed.empty) return { error: `Inner boundary ${index + 1} is empty. Add vertices or remove it.` };
        if (parsed.error) return parsed;
        rings.push(parsed.value);
      }
      return { value: rings };
    }
    default:
      return field.required ? { error: `${fieldLabel(field.key, field.label)} can\u2019t be edited in this panel` } : { empty: true, unsupported: true };
  }
}

function visible(field, draft, byKey) {
  if (field.key === 'exit_clear_mm' && byKey.bottom) return draft.raw.bottom === 'through';
  return true;
}

/** Pure evaluation of a draft: what would be submitted and what blocks it. */
function evaluateDraft(draft, corrections = []) {
  const fields = draft.action.fields ?? [];
  const byKey = Object.fromEntries(fields.map((field) => [field.key, field]));
  const states = {}; const values = {}; const problems = [];
  for (const field of fields) {
    const shown = visible(field, draft, byKey);
    const parsed = parseField(field, draft.raw[field.key], draft, corrections);
    const state = { field, visible: shown, parsed, include: false, changed: false, missing: false, error: null };
    states[field.key] = state;
    if (!shown) continue;
    if (parsed.error) { state.error = parsed.error; problems.push({ key: field.key, message: parsed.error }); continue; }
    if (field.required) {
      if (parsed.empty) { state.missing = true; problems.push({ key: field.key, message: `${fieldLabel(field.key, field.label)} is needed`, missing: true }); } else state.include = true;
    } else if (hasCurrent(field)) state.include = !parsed.empty && !same(parsed.value, field.value);
    else state.include = !parsed.empty;
    state.changed = hasCurrent(field) ? !parsed.empty && !same(parsed.value, field.value) : !parsed.empty && draft.edited.has(field.key);
    if (state.include) values[field.key] = clone(parsed.value);
  }
  const effective = (key) => {
    const state = states[key];
    if (!state?.visible || state.error) return undefined;
    return state.include ? state.parsed.value : hasCurrent(state.field) ? state.field.value : undefined;
  };
  for (const [upper, lower, name] of [['top_z', 'bottom_z', 'Bottom Z'], ['top_z', 'floor_z', 'Floor Z']]) {
    const top = effective(upper); const low = effective(lower);
    if (typeof top === 'number' && typeof low === 'number' && (states[upper].include || states[lower].include) && low >= top) {
      states[lower].error = `${name} must be below Top Z (${fmt(top)} mm)`;
      problems.push({ key: lower, message: states[lower].error });
    }
  }
  if (fields.length && !Object.keys(values).length && !problems.length) problems.push({ key: null, message: 'Change at least one value to apply.', nothing: true });
  return { states, values, problems };
}

// ---------------------------------------------------------------- ring geometry (preview only)
function arcPoints(p, q, bulge, steps = 12) {
  if (!bulge) return [q];
  const theta = 4 * Math.atan(bulge);
  const dx = q[0] - p[0]; const dy = q[1] - p[1]; const chord = Math.hypot(dx, dy);
  if (!chord) return [q];
  const radius = chord / (2 * Math.sin(theta / 2));
  const offset = radius * Math.cos(theta / 2);
  const cx = (p[0] + q[0]) / 2 - (dy / chord) * offset; const cy = (p[1] + q[1]) / 2 + (dx / chord) * offset;
  const start = Math.atan2(p[1] - cy, p[0] - cx); const r = Math.abs(radius);
  return Array.from({ length: steps }, (_, i) => {
    const angle = start + (theta * (i + 1)) / steps;
    return i === steps - 1 ? q : [cx + r * Math.cos(angle), cy + r * Math.sin(angle)];
  });
}
function sampleRing(points) {
  const out = [];
  points.forEach((p, i) => { out.push(...arcPoints(p, points[(i + 1) % points.length], p[2] ?? 0)); });
  return out;
}
const signedArea = (pts) => pts.reduce((sum, p, i) => { const q = pts[(i + 1) % pts.length]; return sum + p[0] * q[1] - q[0] * p[1]; }, 0) / 2;
function crosses(pts) {
  const n = pts.length;
  const orient = (a, b, c) => Math.sign((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]));
  for (let i = 0; i < n; i++) {
    for (let j = i + 1; j < n; j++) {
      if (j === i + 1 || (i === 0 && j === n - 1)) continue;
      const [a, b, c, d] = [pts[i], pts[(i + 1) % n], pts[j], pts[(j + 1) % n]];
      if (orient(a, b, c) * orient(a, b, d) < 0 && orient(c, d, a) * orient(c, d, b) < 0) return true;
    }
  }
  return false;
}
function inside(point, pts) {
  let hit = false;
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const [xi, yi] = pts[i]; const [xj, yj] = pts[j];
    if ((yi > point[1]) !== (yj > point[1]) && point[0] < ((xj - xi) * (point[1] - yi)) / (yj - yi) + xi) hit = true;
  }
  return hit;
}
/** Lenient parse for the preview: complete numeric vertices only. */
function previewPoints(rows) {
  return (rows ?? []).flatMap((row) => {
    const x = parseNumber(row[0]); const y = parseNumber(row[1]); const b = parseNumber(row[2]);
    return x.value !== undefined && y.value !== undefined ? [[x.value, y.value, b.value ?? 0]] : [];
  });
}
function ringFindings(outer, holes = []) {
  const notes = [];
  const outerPts = outer.length >= 3 ? sampleRing(outer) : null;
  if (outerPts) {
    const area = signedArea(outerPts);
    if (Math.abs(area) < 1e-9) notes.push('The boundary encloses no area.');
    if (crosses(outerPts)) notes.push('Boundary edges cross each other.');
  }
  holes.forEach((ring, index) => {
    if (ring.length < 3) return;
    const pts = sampleRing(ring);
    if (crosses(pts)) notes.push(`Inner boundary ${index + 1} crosses itself.`);
    if (outerPts && !ring.every((p) => inside(p, outerPts))) notes.push(`Inner boundary ${index + 1} isn\u2019t fully inside the boundary.`);
  });
  return { area: outerPts ? Math.abs(signedArea(outerPts)) : null, notes };
}

function ringPreview(outer, holes, { compact = false } = {}) {
  const rings = [outer, ...holes].filter((ring) => ring.length >= 2).map(sampleRingOpen);
  const all = rings.flat();
  if (!all.length || outer.length < 3) {
    return html`<div class="fc-preview-empty">${compact ? 'No preview' : 'Enter at least three vertices to see the boundary from above.'}</div>`;
  }
  let [minX, minY, maxX, maxY] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const [x, y] of all) { minX = Math.min(minX, x); minY = Math.min(minY, y); maxX = Math.max(maxX, x); maxY = Math.max(maxY, y); }
  const w = maxX - minX; const h = maxY - minY; const pad = Math.max(w, h, 1) * 0.08;
  const vb = [minX - pad, -(maxY + pad), w + 2 * pad, h + 2 * pad];
  const path = (pts) => `M${pts.map((p) => `${p[0]},${-p[1]}`).join('L')}Z`;
  const outerPts = sampleRing(outer);
  const holeShapes = holes.filter((ring) => ring.length >= 3).map((ring) => path(sampleRing(ring)));
  const originVisible = vb[0] <= 0 && vb[0] + vb[2] >= 0 && vb[1] <= 0 && vb[1] + vb[3] >= 0;
  const tick = Math.max(vb[2], vb[3]) * 0.06;
  const svg = `<svg class="fc-preview-svg" viewBox="${vb.map((n) => n.toFixed(4)).join(' ')}" preserveAspectRatio="xMidYMid meet" role="img" aria-label="Boundary seen from above">
    <path class="fc-pv-outer" d="${path(outerPts)}${holeShapes.join('')}" fill-rule="evenodd"/>
    ${holeShapes.map((d) => `<path class="fc-pv-hole" d="${d}"/>`).join('')}
    <circle class="fc-pv-start" cx="${outer[0][0]}" cy="${-outer[0][1]}" r="${(tick * 0.35).toFixed(4)}"/>
    ${originVisible ? `<path class="fc-pv-origin" d="M${-tick},0H${tick}M0,${-tick}V${tick}"/>` : ''}
  </svg>`;
  if (compact) return raw(svg);
  return html`${raw(svg)}<div class="fc-preview-cap"><span>${fmt(w, 2)} \u00d7 ${fmt(h, 2)} mm</span><span>X ${fmt(minX, 2)} to ${fmt(maxX, 2)} \u00b7 Y ${fmt(minY, 2)} to ${fmt(maxY, 2)}</span></div>`;
}
function sampleRingOpen(ring) { return ring.length >= 3 ? sampleRing(ring) : ring; }

// ---------------------------------------------------------------- identity helpers for hosts
const identities = new WeakMap();
let identitySeq = 0;
const identity = (value) => {
  if (value === null || typeof value !== 'object') return `=${String(value)}`;
  if (!identities.has(value)) identities.set(value, ++identitySeq);
  return `#${identities.get(value)}`;
};
/**
 * The context identity createFeatureEdits checks on apply: the store document
 * object, the catalog object and the selected setup ID. Pass the result as
 * `context()`; it changes exactly when outstanding tokens become stale.
 */
export function contextKeyFor({ document, catalog, setupId } = {}) {
  return `doc${identity(document)}|catalog${identity(catalog)}|setup${JSON.stringify(setupId ?? null)}`;
}
/** Stable key for a durable target object, independent of key order. */
function targetKey(target) {
  if (!target || typeof target !== 'object' || Array.isArray(target)) throw new TypeError('A correction target is an object of durable IDs');
  return JSON.stringify(Object.keys(target).sort().map((key) => [key, target[key]]));
}
function checkDescriptor(descriptor) {
  const ok = descriptor && typeof descriptor === 'object' && descriptor.version === 1 && descriptor.target && typeof descriptor.target === 'object'
    && (descriptor.token === null || typeof descriptor.token === 'string')
    && ['facts', 'corrections', 'actions', 'limitations'].every((key) => Array.isArray(descriptor[key]));
  if (!ok) throw new TypeError('Feature corrections need a version 1 descriptor from createFeatureEdits().describe()');
  return descriptor;
}
const describeFailure = (target, error) => ({ version: 1, target: clone(target), token: null, facts: [], corrections: [], actions: [], limitations: [],
  unavailable: { code: 'DESCRIBE_FAILED', reason: String(error?.message ?? error) } });

// ---------------------------------------------------------------- controller (no DOM)
const MAX_ENTRIES = 8;
let draftSeq = 0;

/**
 * State machine for one inspector slot.
 * config: { describe(target), apply(intent), context(), onApplied?(result, info) }
 */
function createCorrectionsController(config = {}) {
  const { describe, apply, context } = config;
  if (typeof describe !== 'function' || typeof apply !== 'function' || typeof context !== 'function') {
    throw new TypeError('Feature corrections need describe(target), apply(intent) and context() from the host');
  }
  const entries = new Map();
  const listeners = new Set();
  let currentKey = null; let inflight = null; let disposed = false; let version = 0;

  const bump = () => { version += 1; };
  const emit = (kind) => { bump(); for (const listener of [...listeners]) listener(kind); };
  const current = () => (currentKey === null ? null : entries.get(currentKey) ?? null);
  const corrections = (entry) => entry?.descriptor?.corrections ?? [];

  function ensure(key, target) {
    let entry = entries.get(key);
    if (!entry) {
      entry = { key, target: clone(target), descriptor: null, context: null, needsDescribe: true, draft: null, receipt: null, notice: null, retired: null, ui: {} };
      entries.set(key, entry);
    } else { entries.delete(key); entries.set(key, entry); }
    // Only plain cached descriptors are dropped. A draft or an undismissed receipt is never evicted.
    for (const [oldKey, old] of entries) {
      if (entries.size <= MAX_ENTRIES) break;
      if (oldKey !== key && oldKey !== currentKey && !old.draft && !old.receipt) entries.delete(oldKey);
    }
    return entry;
  }

  function markStale(draft, cause, reason) {
    draft.phase = 'stale';
    draft.stale = { cause, reason };
  }

  /** Files a fresh descriptor. An open draft never takes its token: a changed context makes it stale instead. */
  function receive(descriptor, ctx) {
    const entry = ensure(targetKey(descriptor.target), descriptor.target);
    const draft = entry.draft;
    if (draft?.phase === 'applying') {
      if (ctx !== draft.context) draft.movedWhileApplying = true;
    } else if (draft?.phase === 'editing') {
      if (ctx !== draft.context) markStale(draft, 'context', 'The project, setup or recognition changed after this correction was opened.');
      else if (descriptor.token === null) markStale(draft, 'unavailable', descriptor.unavailable?.reason ?? 'This selection can\u2019t be corrected now.');
    }
    // A receipt describes the project as it was when its result arrived. Once the
    // context moves on (Undo, another edit, reopen), it is kept but becomes historical.
    if (entry.receipt && ctx !== entry.receipt.context) entry.receipt.historical = true;
    entry.descriptor = descriptor; entry.context = ctx; entry.needsDescribe = false;
    bump();
    return entry;
  }

  function describeNow(entry) {
    let descriptor;
    try { descriptor = checkDescriptor(describe(clone(entry.target))); } catch (error) { descriptor = describeFailure(entry.target, error); }
    // Descriptors are filed under the target that was asked for.
    if (targetKey(descriptor.target) !== entry.key) descriptor = describeFailure(entry.target, 'The description was for a different item.');
    return receive(descriptor, context());
  }

  function newDraft(entry, action, preset = {}) {
    const draft = {
      id: ++draftSeq, actionId: action.id, action, token: entry.descriptor.token, context: entry.context,
      raw: {}, edited: new Set(), touched: new Set(), showErrors: false,
      phase: 'editing', stale: null, error: null, movedWhileApplying: false, typed: false,
      ui: { open: {}, scratch: {}, errors: {}, escaped: false },
    };
    for (const field of action.fields ?? []) {
      draft.raw[field.key] = initialRaw(field, own(preset, field.key) ? preset[field.key] : undefined);
      if (field.type === 'ring' && !draft.raw[field.key].length) draft.ui.open[`rect:${field.key}:`] = true;
    }
    if (action.id === 'reset-field' && own(draft.raw, 'scope') && own(draft.raw, 'field') && !own(preset, 'scope')) {
      // Start on the scope that actually has a value of yours to reset.
      const rows = entry.descriptor.corrections;
      const fieldDef = action.fields.find((field) => field.key === 'field');
      const scopes = (action.fields.find((field) => field.key === 'scope')?.options ?? []).map((option) => option.value);
      const usable = scopes.filter((scope) => optionsFor(fieldDef, { ...draft, raw: { ...draft.raw, scope } }, rows).length);
      if (usable.length && !usable.includes(draft.raw.scope)) draft.raw.scope = usable[0];
      const options = optionsFor(fieldDef, draft, rows);
      if (!draft.raw.field && options.length === 1) draft.raw.field = options[0].value;
    }
    for (const key of Object.keys(preset)) draft.edited.add(key);
    return draft;
  }

  function editable() {
    const entry = current();
    return entry?.draft?.phase === 'editing' ? entry : null;
  }
  function edit(key, mutate, kind = 'value') {
    const entry = editable();
    if (!entry) return false;
    const draft = entry.draft;
    if (!own(draft.raw, key)) return false;
    mutate(draft);
    draft.edited.add(key);
    draft.typed = true;
    draft.ui.escaped = false;
    draft.error = draft.error?.code === 'INVALID_EDIT' || draft.error?.code === 'NO_CHANGE' ? null : draft.error;
    emit(kind);
    return true;
  }
  const ringRows = (draft, key, ring) => (ring === null || ring === undefined ? draft.raw[key] : draft.raw[key]?.[ring]);
  const fieldOf = (draft, key) => (draft.action.fields ?? []).find((field) => field.key === key);

  const api = {
    get version() { return version; },
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },

    /** Call on every host render. Describes only on target or context change; a draft keeps the token it was opened with. */
    show(target) {
      if (disposed) return null;
      const key = targetKey(target);
      const entry = ensure(key, target);
      if (currentKey !== key) { currentKey = key; bump(); }
      if (!entry.descriptor || entry.needsDescribe || entry.context !== context()) describeNow(entry);
      return entry.descriptor;
    },

    open(actionId, preset = {}) {
      const entry = current();
      if (!entry?.descriptor || inflight?.key === entry.key) return false;
      if (entry.draft && (entry.draft.phase === 'applying' || hasWork(entry.draft))) return false;
      // Starting fresh is not a replay: no values exist yet, so read the current descriptor.
      if (entry.needsDescribe || entry.context !== context()) describeNow(entry);
      const action = entry.descriptor.actions.find((item) => item.id === actionId);
      if (!entry.descriptor.token || !action?.available) {
        entry.draft = null;
        entry.notice = unavailableNotice(entry, action, actionId);
        emit('structure');
        return false;
      }
      entry.draft = newDraft(entry, action, preset);
      entry.receipt = null; entry.notice = null; entry.retired = null;
      emit('structure');
      return true;
    },
    setValue(key, value) {
      const entry = editable(); const field = entry && fieldOf(entry.draft, key);
      if (!field) return false;
      const structural = field.type === 'select' || field.type === 'tool-id';
      return edit(key, (draft) => {
        draft.raw[key] = field.type === 'point2' || field.type === 'ring' || field.type === 'rings' ? initialRaw(field, value) : str(value);
        if (key === 'scope' && own(draft.raw, 'field')) {
          const options = optionsFor(fieldOf(draft, 'field'), draft, corrections(entry));
          if (!options.some((option) => option.value === draft.raw.field)) draft.raw.field = options.length === 1 ? options[0].value : '';
        }
      }, structural ? 'structure' : 'value');
    },
    setPoint(key, index, value) {
      return edit(key, (draft) => { draft.raw[key] = [...draft.raw[key]]; draft.raw[key][index] = str(value); });
    },
    setCell(key, ring, vertex, coord, value) {
      const entry = editable(); const rows = entry && ringRows(entry.draft, key, ring);
      if (!rows?.[vertex]) return false;
      return edit(key, () => { rows[vertex][coord] = str(value); });
    },
    editRing(key, ring, op, arg) {
      const entry = editable(); if (!entry) return false;
      const draft = entry.draft; const rows = ringRows(draft, key, ring); const slot = `${key}:${ring ?? ''}`;
      if (!rows) return false;
      if (op === 'add-vertex') return edit(key, () => { rows.splice(arg ?? rows.length, 0, ['', '', '']); }, 'structure');
      if (op === 'remove-vertex') return edit(key, () => { rows.splice(arg, 1); }, 'structure');
      if (op === 'rectangle') {
        const box = draft.ui.scratch[`rect:${slot}`] ?? {};
        const [x, y, w, h] = ['x', 'y', 'w', 'h'].map((name) => parseNumber(box[name]));
        if ([x, y, w, h].some((n) => n.value === undefined) || w.value <= 0 || h.value <= 0) {
          draft.ui.errors[`rect:${slot}`] = 'Enter X and Y of a corner, and a width and height above 0.';
          emit('structure'); return false;
        }
        delete draft.ui.errors[`rect:${slot}`];
        const corners = [[x.value, y.value], [x.value + w.value, y.value], [x.value + w.value, y.value + h.value], [x.value, y.value + h.value]];
        return edit(key, () => { rows.splice(0, rows.length, ...corners.map(vertexRaw)); draft.ui.open[`rect:${slot}`] = false; }, 'structure');
      }
      if (op === 'paste') {
        const parsed = parsePasted(draft.ui.scratch[`paste:${slot}`] ?? '');
        if (parsed.error) { draft.ui.errors[`paste:${slot}`] = parsed.error; emit('structure'); return false; }
        delete draft.ui.errors[`paste:${slot}`];
        return edit(key, () => { rows.splice(0, rows.length, ...parsed.points.map(vertexRaw)); draft.ui.open[`paste:${slot}`] = false; }, 'structure');
      }
      return false;
    },
    editRings(key, op, index) {
      const entry = editable(); if (!entry || !Array.isArray(entry.draft.raw[key])) return false;
      if (op === 'add') return edit(key, (draft) => { draft.raw[key].push([['', '', ''], ['', '', ''], ['', '', '']]); }, 'structure');
      if (op === 'remove') return edit(key, (draft) => { draft.raw[key].splice(index, 1); }, 'structure');
      return false;
    },
    setScratch(name, part, value) {
      const entry = editable(); if (!entry) return false;
      const scratch = entry.draft.ui.scratch;
      if (part === null || part === undefined) scratch[name] = str(value);
      else scratch[name] = { ...(scratch[name] ?? {}), [part]: str(value) };
      entry.draft.ui.escaped = false;
      return true;
    },
    /**
     * Escape: close an open rectangle or paste panel first (its typed values stay);
     * then discard only a draft with no work in it. Typed values, including
     * rectangle or paste entries not yet used, are kept: Cancel discards them.
     */
    escape() {
      const entry = current(); const draft = entry?.draft;
      if (!draft || draft.phase === 'applying') return null;
      const panels = Object.keys(draft.ui.open).filter((name) => /^(rect|paste):/.test(name) && draft.ui.open[name]);
      if (panels.length) {
        for (const name of panels) draft.ui.open[name] = false;
        emit('structure');
        return { closed: panels };
      }
      if (hasWork(draft)) {
        draft.ui.escaped = true;
        emit('value');
        return { kept: true };
      }
      entry.draft = null; entry.retired = null;
      emit('structure');
      return { cancelled: true };
    },
    touch(key) {
      const entry = editable(); if (!entry || entry.draft.touched.has(key)) return false;
      entry.draft.touched.add(key); emit('value'); return true;
    },
    toggle(name) {
      const entry = current(); if (!entry) return false;
      const bag = name.startsWith('draft.') ? entry.draft?.ui.open : entry.ui;
      if (!bag) return false;
      const key = name.replace(/^draft\./, '');
      bag[key] = !bag[key];
      emit('structure');
      return true;
    },
    dismiss(what) {
      const entry = current(); if (!entry || !['receipt', 'notice', 'retired'].includes(what)) return false;
      entry[what] = null; emit('structure'); return true;
    },
    /** Moves an add-* receipt to the entity it created and returns that target for the host to select. */
    follow() {
      const entry = current();
      const target = entry?.receipt?.historical ? null : createdTarget(entry?.receipt);
      if (!target) return null;
      const next = ensure(targetKey(target), target);
      next.receipt = entry.receipt; entry.receipt = null;
      bump();
      return clone(target);
    },

    /** Discards the draft. Not possible while it is being applied: the edit can't be withdrawn. */
    cancel() {
      const entry = current();
      if (!entry?.draft || entry.draft.phase === 'applying') return false;
      entry.draft = null; entry.retired = null;
      emit('structure');
      return true;
    },

    /** Explicit refresh: retire the old values and start again from a fresh descriptor. Never replays. */
    refresh() {
      const entry = current();
      if (!entry || entry.draft?.phase === 'applying') return false;
      const old = entry.draft;
      entry.retired = old?.edited.size ? retire(old, corrections(entry)) : null;
      entry.draft = null; entry.notice = null;
      describeNow(entry);
      if (old) {
        const action = entry.descriptor.actions.find((item) => item.id === old.actionId);
        if (entry.descriptor.token && action?.available) entry.draft = newDraft(entry, action);
        else entry.notice = unavailableNotice(entry, action, old.actionId);
      }
      emit('structure');
      return true;
    },

    async submit() {
      const entry = current(); const draft = entry?.draft;
      if (!draft) return { status: 'blocked', code: 'NO_DRAFT' };
      if (draft.phase === 'applying' || inflight) return { status: 'blocked', code: 'BUSY', reason: 'Another correction is still being applied.' };
      if (draft.phase === 'stale') return { status: 'blocked', code: 'STALE', reason: draft.stale?.reason };
      const evaluation = evaluateDraft(draft, corrections(entry));
      if (evaluation.problems.length) { draft.showErrors = true; emit('structure'); return { status: 'blocked', code: 'LOCAL', problems: evaluation.problems }; }
      const intent = { token: draft.token, action: draft.actionId, values: evaluation.values };
      draft.phase = 'applying'; draft.error = null; draft.movedWhileApplying = false;
      inflight = { draftId: draft.id, key: entry.key };
      emit('structure');
      let result;
      try { result = await apply(intent); } catch (error) { result = { status: 'unavailable', code: 'HOST_ERROR', reason: String(error?.message ?? error) }; }
      inflight = null;
      if (disposed) return result;
      // The owner is found by key, never by "whatever is selected now".
      const owner = entries.get(entry.key);
      if (owner?.draft === draft) settle(owner, draft, result);
      emit('structure');
      return result;
    },

    view() {
      const others = [...entries.values()].filter((entry) => entry.key !== currentKey && entry.draft)
        .map((entry) => ({ target: clone(entry.target), phase: entry.draft.phase, label: entry.draft.action.label }));
      return { entry: current(), busy: Boolean(inflight), busyHere: Boolean(inflight && inflight.key === currentKey), others, version };
    },
    inspect() {
      const entry = current();
      return { target: clone(entry?.target), descriptorToken: entry?.descriptor?.token ?? null, context: entry?.context ?? null,
        draft: entry?.draft ? { id: entry.draft.id, action: entry.draft.actionId, token: entry.draft.token, context: entry.draft.context, phase: entry.draft.phase,
          stale: clone(entry.draft.stale), error: clone(entry.draft.error), raw: clone(entry.draft.raw) } : null,
        receipt: clone(entry?.receipt) ?? null, notice: clone(entry?.notice) ?? null, retired: clone(entry?.retired) ?? null, busy: Boolean(inflight), entries: entries.size };
    },
    evaluate() { const entry = current(); return entry?.draft ? evaluateDraft(entry.draft, corrections(entry)) : null; },
    dispose() { disposed = true; entries.clear(); listeners.clear(); currentKey = null; },
  };

  function settle(owner, draft, result) {
    if (result?.status === 'applied') {
      owner.draft = null; owner.retired = null; owner.notice = null;
      // Bound to the context seen when the result arrived. That may already include a
      // change a store subscriber made during the commit, so the copy never claims more.
      owner.receipt = { actionId: draft.actionId, label: draft.action.label, result: clone(result), context: context(), historical: false };
      owner.needsDescribe = true;
      if (owner.key === currentKey) describeNow(owner);
      try { config.onApplied?.(clone(result), { target: clone(owner.target), action: draft.actionId }); } catch { /* host callback errors don't undo a saved edit */ }
      return;
    }
    const code = typeof result?.code === 'string' ? result.code : 'UNKNOWN_RESULT';
    const reason = typeof result?.reason === 'string' ? result.reason : 'The host returned an unrecognized result.';
    draft.error = { code, reason };
    if (code === 'STALE_EDIT') markStale(draft, 'STALE_EDIT', reason);
    else if (draft.movedWhileApplying) markStale(draft, 'context', 'The project changed while this correction was being checked.');
    else draft.phase = 'editing';
    // The held descriptor's token is no longer usable: the next open or render describes again.
    if (draft.phase === 'stale') owner.needsDescribe = true;
  }

  function retire(draft, rows) {
    const evaluation = evaluateDraft(draft, rows);
    const items = (draft.action.fields ?? []).filter((field) => draft.edited.has(field.key)).map((field) => {
      const state = evaluation.states[field.key];
      const value = state?.parsed && !state.parsed.empty && !state.parsed.error ? fmtValue(state.parsed.value, field.key) : describeRaw(draft.raw[field.key]);
      return { key: field.key, label: fieldLabel(field.key, field.label), text: value };
    });
    return { action: draft.actionId, label: draft.action.label, items };
  }

  return api;
}

/** User work worth keeping: typed field values, and rectangle or paste entries not yet used. Preset values aren't typed work. */
function hasWork(draft) {
  if (draft.typed) return true;
  return Object.values(draft.ui.scratch).some((value) => (value && typeof value === 'object'
    ? Object.values(value).some((part) => String(part ?? '').trim() !== '')
    : String(value ?? '').trim() !== ''));
}

function unavailableNotice(entry, action, actionId) {
  return { code: 'ACTION_UNAVAILABLE', actionId, label: action?.label ?? null,
    reason: action?.reason ?? entry.descriptor.unavailable?.reason ?? 'This correction isn’t offered for the current selection.' };
}

/** The durable target an add-* command created. Other identities in the result echo the original target. */
function createdTarget(receipt) {
  const result = receipt?.result;
  if (!result?.operationId) return null;
  if (receipt.actionId === 'add-hole' && result.featureId) return { featureId: result.featureId, operationId: result.operationId };
  if (/^add-.*-region$/.test(receipt.actionId) && result.regionId) return { regionId: result.regionId, operationId: result.operationId };
  return null;
}

function describeRaw(value) {
  if (Array.isArray(value)) return `${value.length} ${value.length === 1 ? 'row' : 'rows'} as typed`;
  return String(value ?? '').trim() || 'blank';
}

function parsePasted(input) {
  const text = String(input ?? '').trim();
  if (!text) return { error: 'Paste one vertex per line, like 10, 20.' };
  let rows;
  if (text.startsWith('[')) {
    try { rows = JSON.parse(text); } catch { return { error: 'That looks like JSON but couldn\u2019t be read.' }; }
    if (!Array.isArray(rows) || !rows.every((row) => Array.isArray(row))) return { error: 'Use an array of [x, y] pairs.' };
  } else {
    rows = text.split(/\r?\n/).map((line) => line.trim()).filter(Boolean).map((line) => line.split(/[\s,;]+/).filter(Boolean));
  }
  const points = [];
  for (const [index, row] of rows.entries()) {
    if (row.length < 2 || row.length > 3) return { error: `Line ${index + 1}: use X, Y or X, Y, arc.` };
    const values = row.map((cell) => parseNumber(cell));
    if (values.some((v) => v.value === undefined)) return { error: `Line ${index + 1}: ${row.join(', ')} isn\u2019t a pair of numbers.` };
    points.push(values.map((v) => v.value));
  }
  if (points.length < 3) return { error: 'A boundary needs at least 3 vertices.' };
  return { points };
}

// ---------------------------------------------------------------- rendering (pure)
const tag = (label, tone = '') => html`<span class="fc-tag ${tone}">${label}</span>`;
const nameOf = (view, kind, id) => {
  const named = typeof view.label === 'function' ? view.label(kind, id) : null;
  return typeof named === 'string' && named ? named : shortId(id);
};

function head(entry, view) {
  const draft = entry?.draft;
  const manual = entry?.descriptor ? manualCount(entry.descriptor) : 0;
  const state = draft?.phase === 'applying' ? tag('Applying\u2026', 'accent') : draft?.phase === 'stale' ? tag('Out of date', 'warn')
    : draft ? tag('Editing', 'accent') : manual ? tag(`${manual} manual`, 'accent') : '';
  return html`<div class="fc-head"><h3 class="fc-title">Corrections</h3><span class="fc-grow"></span>${state}${view.busy && !view.busyHere ? tag('Another correction is applying', '') : ''}</div>`;
}
const manualCount = (descriptor) => descriptor.corrections.filter((row) => row.origin === 'user' || row.origin === 'tool').length
  + descriptor.facts.filter((fact) => fact.origin === 'user').length;

function noticeBlock(tone, title, body, actions = '') {
  return html`<div class="fc-notice ${tone}">${icon(tone === 'bad' ? 'stop' : tone === 'ok' ? 'check' : tone === 'unk' ? 'info' : 'alert')}
    <div class="fc-grow"><div class="fc-notice-title">${title}</div>${body}${actions ? html`<div class="fc-notice-actions">${actions}</div>` : ''}</div></div>`;
}

function validationBlock(validation, view, heading) {
  if (!validation || typeof validation !== 'object') return '';
  const copy = VALIDATION_COPY[validation.status] ?? { tone: 'unk', icon: 'minus', title: `Validation: ${validation.status}` };
  const ops = Array.isArray(validation.operationIds) ? validation.operationIds : [];
  return html`<div class="fc-check ${copy.tone}"><span class="fc-ci">${icon(copy.icon)}</span><div class="fc-grow">
      ${heading ? html`<div class="fc-kicker">${heading}</div>` : ''}
      <div class="fc-check-title">${copy.title}</div>
      ${validation.reason ? html`<div class="fc-check-text">${validation.reason}</div>` : ''}
      ${validation.scope || ops.length ? html`<div class="fc-check-scope">${SCOPE_COPY[validation.scope] ?? validation.scope ?? ''}${ops.length ? html` Operation${ops.length === 1 ? '' : 's'}: ${ops.map((id, i) => html`${i ? ', ' : ''}<span title="${id}">${nameOf(view, 'operation', id)}</span>`)}.` : ''}</div>` : ''}
      <div class="fc-fine">${NOT_APPROVAL}</div>
    </div></div>`;
}

/**
 * The receipt says only what the apply result and context() prove: it was saved,
 * and the project revision when the result arrived. Undo is the host's whole-history
 * Undo, so it is never claimed to target this correction.
 */
function receiptBlock(entry, view) {
  const { result, actionId, label, historical } = entry.receipt;
  const copy = ACTION_COPY[actionId];
  const done = copy?.done ?? label;
  const undo = historical
    ? 'The project has changed since. Undo now reverts the latest change, which may not be this one.'
    : actionId === 'suppress-operation'
      ? 'There is no unsuppress action here. Undo reverts the latest project change; if nothing else has changed since this suppression, that brings the operation back.'
      : 'Undo reverts the latest project change; if nothing else has changed since this correction, that is this one.';
  return html`<div class="fc-receipt${historical ? ' historical' : ''}" data-fc-focus="receipt" tabindex="-1">
    <div class="fc-receipt-head">${icon(historical ? 'info' : 'check')}<span class="fc-grow"><b>${historical ? `Earlier: ${done.toLowerCase()}` : done}</b><span class="fc-muted"> \u00b7 saved; project revision ${result.revision} when the result arrived</span></span>
      <button type="button" class="fc-icon-btn" data-fc-act="dismiss" data-what="receipt" aria-label="Dismiss" data-fc-focus="act:dismiss">${icon('x')}</button></div>
    ${validationBlock(result.validation, view, historical ? 'Result at that time' : null)}
    <div class="fc-receipt-foot"><span class="fc-fine">${undo}</span>
      ${!historical && view.canSelect && createdTarget(entry.receipt) ? html`<button type="button" class="fc-link" data-fc-act="goto" data-fc-focus="act:goto">${actionId === 'add-hole' ? 'Open the new hole' : 'Open the new region'}${icon('chevronRight')}</button>` : ''}</div>
  </div>`;
}

function unavailableBlock(descriptor) {
  const code = descriptor.unavailable?.code ?? 'TARGET_UNAVAILABLE';
  const copy = codeCopy(code);
  return noticeBlock(copy.tone, copy.title,
    html`${copy.next ? html`<div>${copy.next}</div>` : ''}<div class="fc-detail">${descriptor.unavailable?.reason ?? ''} <span class="fc-code">${code}</span></div>`,
    copy.retry ? html`<button type="button" class="fc-btn sm" data-fc-act="refresh" data-fc-focus="act:refresh">${icon('refresh')}Check again</button>` : '');
}

/**
 * Recognition records carry model-frame positions (location, axis) that this
 * panel can't convert to setup coordinates. Only frame-free values are shown;
 * the host's geometry summary owns converted positions.
 */
function sourceFact(fact) {
  const record = fact.value && typeof fact.value === 'object' && !Array.isArray(fact.value) ? fact.value : {};
  const parts = [
    typeof record.diameter === 'number' && Number.isFinite(record.diameter) ? `\u2300 ${fmt(record.diameter)} mm` : null,
    typeof record.depth === 'number' && Number.isFinite(record.depth) ? `${fmt(record.depth)} mm deep` : null,
    typeof record.bottom === 'string' ? OPTION_COPY.bottom[record.bottom] ?? prettify(record.bottom) : null,
  ].filter(Boolean);
  return html`<div class="fc-fact">
    <div class="fc-fact-name"><span class="fc-grow">Recognized feature</span>${tag('Read-only')}</div>
    ${parts.length ? html`<div class="fc-fact-line fc-num">${parts.join(' \u00b7 ')}</div>` : ''}
    <div class="fc-fine">Position isn\u2019t repeated here.</div>
  </div>`;
}
const recordRows = (record) => html`<dl class="fc-props">${Object.entries(record).filter(([, value]) => value === null || typeof value !== 'object')
  .map(([key, value]) => html`<dt>${prettify(key)}</dt><dd class="fc-num">${fmtValue(value, key)}</dd>`)}</dl>`;

function manualFact(fact, view) {
  const def = fact.value ?? {};
  if (def.kind === 'hole') {
    return html`<div class="fc-fact user"><div class="fc-fact-name"><span class="fc-grow">Hole you entered</span>${tag('Manual', 'accent')}</div>
      <dl class="fc-props">
        ${Array.isArray(def.center) ? html`<dt>Center</dt><dd class="fc-num">${fmtValue(def.center, 'center')}</dd>` : ''}
        ${typeof def.diameter === 'number' ? html`<dt>Diameter</dt><dd class="fc-num">${fmtValue(def.diameter, 'diameter')}</dd>` : ''}
        ${typeof def.top_z === 'number' ? html`<dt>Z range</dt><dd class="fc-num">${fmt(def.top_z)} to ${fmt(def.bottom_z)} mm</dd>` : ''}
        ${def.bottom ? html`<dt>Bottom</dt><dd>${fmtValue(def.bottom, 'bottom')}</dd>` : ''}
        <dt>Exit clearance</dt><dd>${typeof def.exit_clear_mm === 'number' ? html`<span class="fc-num">${fmt(def.exit_clear_mm)} mm</span> <span class="fc-muted">declared</span>` : html`<span class="fc-muted">not declared</span>`}</dd>
      </dl><div class="fc-fine">Setup ${def.setupId ?? ''} coordinates, ${def.units ?? 'mm'}.</div></div>`;
  }
  if (def.kind === 'polygon') {
    const outer = Array.isArray(def.outer) ? def.outer : []; const holes = Array.isArray(def.holes) ? def.holes : [];
    return html`<div class="fc-fact user"><div class="fc-fact-name"><span class="fc-grow">Region you entered</span>${tag('Manual', 'accent')}</div>
      <div class="fc-fact-split"><div class="fc-preview mini">${ringPreview(outer.map((p) => [p[0], p[1], p[2] ?? 0]), holes.map((r) => r.map((p) => [p[0], p[1], p[2] ?? 0])), { compact: true })}</div>
      <dl class="fc-props"><dt>Boundary</dt><dd>${outer.length} vertices</dd><dt>Inner</dt><dd>${holes.length || 'none'}</dd><dt>Space</dt><dd>Setup ${def.setupId ?? ''}, ${def.units ?? 'mm'}</dd></dl></div></div>`;
  }
  return html`<div class="fc-fact user"><div class="fc-fact-name"><span class="fc-grow">${fact.label}</span>${tag('Manual', 'accent')}</div>${recordRows(def)}</div>`;
}

function correctionRow(entry, row, resetAvailable) {
  const [originText, tone] = ORIGIN_COPY[row.origin] ?? [row.origin ?? 'No value', ''];
  const canShortcut = resetAvailable && row.canReset && resetOptions(entry).includes(row.key);
  return html`<li class="fc-corr">
    <div class="fc-corr-line"><span class="fc-corr-name">${fieldLabel(row.key)}</span><span class="fc-corr-scope">${row.scope}</span><span class="fc-grow"></span>
      <span class="fc-corr-val fc-num">${fmtValue(row.value, row.key)}</span>${tag(originText, tone)}</div>
    ${own(row, 'automaticValue') || canShortcut ? html`<div class="fc-corr-sub">${own(row, 'automaticValue') && row.origin !== 'auto' ? html`<span>Detected ${fmtValue(row.automaticValue, row.key)}</span>` : html`<span>${canShortcut ? 'Nothing detected' : ''}</span>`}
      ${canShortcut ? html`<button type="button" class="fc-link" data-fc-act="reset" data-scope="${row.scope}" data-field="${row.key}" data-fc-focus="act:reset:${row.scope}:${row.key}">${own(row, 'automaticValue') ? 'Reset to detected' : 'Clear your value'}</button>` : ''}</div>` : ''}
  </li>`;
}
const resetOptions = (entry) => (entry.descriptor.actions.find((action) => action.id === 'reset-field')?.fields ?? []).find((field) => field.key === 'field')?.options?.map((option) => option.value) ?? [];

function evidenceBlock(entry, view) {
  const d = entry.descriptor;
  const source = d.facts.filter((fact) => fact.origin === 'source');
  const manualFacts = d.facts.filter((fact) => fact.origin !== 'source');
  const mine = d.corrections.filter((row) => row.origin === 'user' || row.origin === 'tool');
  const detected = d.corrections.filter((row) => row.origin !== 'user' && row.origin !== 'tool');
  const resetAvailable = Boolean(d.actions.find((action) => action.id === 'reset-field')?.available) && !entry.draft;
  // The descriptor's validation is the editor's latest edit anywhere, so it is not shown as this item's status.
  if (addOnly(d) || (!d.token && !d.facts.length && !d.corrections.length)) return '';
  return html`
    <div class="fc-block">
      <div class="fc-sub">From recognition</div>
      ${source.length ? source.map((fact) => sourceFact(fact)) : html`<p class="fc-para">No recognized feature is linked to this selection.</p>`}
    </div>
    <div class="fc-block">
      <div class="fc-sub">Your intent</div>
      ${manualFacts.map((fact) => manualFact(fact, view))}
      ${mine.length ? html`<ul class="fc-corrs">${mine.map((row) => correctionRow(entry, row, resetAvailable))}</ul>` : ''}
      ${!manualFacts.length && !mine.length ? html`<p class="fc-para">Nothing corrected here yet. Machining uses the detected values.</p>` : ''}
      ${detected.length ? html`<button type="button" class="fc-disclose" data-fc-act="toggle" data-name="detected" aria-expanded="${String(Boolean(entry.ui.detected))}" data-fc-focus="act:toggle:detected">${icon(entry.ui.detected ? 'chevronDown' : 'chevronRight')}Detected values in use \u00b7 ${detected.length}</button>
        ${entry.ui.detected ? html`<ul class="fc-corrs quiet">${detected.map((row) => correctionRow(entry, row, false))}</ul>` : ''}` : ''}
    </div>`;
}
const addOnly = (descriptor) => Object.keys(descriptor.target ?? {}).length === 0;

/** Plain requirement, a next step, and the backend's own wording behind Details. */
function unavailableExplain(entry, actionId, reason, slot) {
  const copy = UNAVAILABLE_COPY[actionId];
  const open = Boolean(entry.ui[`why:${slot}`]);
  return html`${copy ? html`<div>${copy.text}</div>${copy.next ? html`<div class="fc-next">${copy.next}</div>` : ''}` : ''}
    ${reason && copy ? html`<button type="button" class="fc-disclose small" data-fc-act="toggle" data-name="why:${slot}" aria-expanded="${String(open)}" data-fc-focus="act:why:${slot}">${icon(open ? 'chevronDown' : 'chevronRight')}Details</button>
      ${open ? html`<div class="fc-detail">${reason}</div>` : ''}` : reason ? html`<div>${reason}</div>` : ''}`;
}

function actionsBlock(entry, view) {
  const d = entry.descriptor;
  const actions = [...d.actions].sort((a, b) => rank(a.id) - rank(b.id));
  const isAdd = (action) => (ACTION_COPY[action.id]?.group ?? 'here') === 'add';
  const here = actions.filter((action) => action.available && !isAdd(action));
  const adds = actions.filter((action) => action.available && isAdd(action));
  const unavailable = addOnly(d) ? [] : actions.filter((action) => !action.available);
  const row = (action) => html`<li><button type="button" class="fc-action" data-fc-act="open" data-action="${action.id}" data-fc-focus="act:open:${action.id}">
      <span class="fc-action-icon">${icon(ACTION_COPY[action.id]?.icon ?? 'dot')}</span>
      <span class="fc-grow"><span class="fc-action-title">${action.label}</span><span class="fc-action-text">${ACTION_COPY[action.id]?.text ?? ''}</span></span>${icon('chevronRight', 'fc-chev')}</button></li>`;
  const addsOpen = addOnly(d) || Boolean(entry.ui.add);
  return html`<div class="fc-block">
    ${here.length ? html`<div class="fc-sub">This selection</div><ul class="fc-actions">${here.map(row)}</ul>` : ''}
    ${adds.length ? (addOnly(d) ? html`<div class="fc-sub">Add what recognition missed</div><ul class="fc-actions">${adds.map(row)}</ul>`
      : html`<button type="button" class="fc-disclose" data-fc-act="toggle" data-name="add" aria-expanded="${String(addsOpen)}" data-fc-focus="act:toggle:add">${icon(addsOpen ? 'chevronDown' : 'chevronRight')}Add what recognition missed</button>
        ${addsOpen ? html`<ul class="fc-actions">${adds.map(row)}</ul>` : ''}`) : ''}
    ${unavailable.length ? html`<button type="button" class="fc-disclose" data-fc-act="toggle" data-name="unavailable" aria-expanded="${String(Boolean(entry.ui.unavailable))}" data-fc-focus="act:toggle:unavailable">${icon(entry.ui.unavailable ? 'chevronDown' : 'chevronRight')}Not available here \u00b7 ${unavailable.length}</button>
      ${entry.ui.unavailable ? html`<ul class="fc-unavail">${unavailable.map((action) => html`<li><div class="fc-unavail-title">${action.label}</div>
        <div class="fc-unavail-text">${unavailableExplain(entry, action.id, action.reason, action.id)}</div></li>`)}</ul>` : ''}` : ''}
  </div>`;
}

function othersBlock(view) {
  const others = view.others ?? [];
  if (!others.length) return '';
  const name = (target) => (target.featureId ? nameOf(view, 'feature', target.featureId) : target.regionId ? nameOf(view, 'region', target.regionId)
    : target.operationId ? nameOf(view, 'operation', target.operationId) : 'Add missed geometry');
  return html`<div class="fc-elsewhere">${icon('info')}<div class="fc-grow">${others.length === 1 ? 'Unfinished correction' : 'Unfinished corrections'} on
    ${others.map((other, index) => html`${index ? ', ' : ' '}${view.canSelect
      ? html`<button type="button" class="fc-link" data-fc-act="goto-draft" data-index="${index}" data-fc-focus="act:goto-draft:${index}">${name(other.target)}</button>`
      : html`<b>${name(other.target)}</b>`} <span class="fc-muted">(${other.label}${other.phase === 'stale' ? ', out of date' : other.phase === 'applying' ? ', applying' : ''})</span>`)}.
    It stays open until you apply or cancel it.</div></div>`;
}
const rank = (id) => { const index = ACTION_ORDER.indexOf(id); return index < 0 ? ACTION_ORDER.length : index; };

function limitationsBlock(entry) {
  const list = entry.descriptor.limitations;
  const open = Boolean(entry.ui.limits);
  return html`<div class="fc-block fc-limits">
    <button type="button" class="fc-disclose" data-fc-act="toggle" data-name="limits" aria-expanded="${String(open)}" data-fc-focus="act:toggle:limits">${icon(open ? 'chevronDown' : 'chevronRight')}What corrections can\u2019t do</button>
    ${open ? html`<ul class="fc-bullets">${list.map((item) => html`<li>${item}</li>`)}<li>${NOT_APPROVAL}</li></ul>` : ''}
  </div>`;
}

// ---------------------------------------------------------------- draft form
const LAYOUT = {
  'add-hole': [[null, ['center']], ['Size and depth', ['diameter', 'top_z', 'bottom_z', 'bottom']], [null, ['exit_clear_mm']], ['Machining', ['toolId']]],
  'correct-hole': [[null, ['center']], ['Size and depth', ['diameter', 'top_z', 'bottom_z', 'bottom']], [null, ['exit_clear_mm']], ['Machining', ['toolId']]],
  'add-pocket-region': [[null, ['outer', 'holes']], ['Levels', ['top_z', 'floor_z']], ['Machining', ['toolId']]],
  'add-contour-region': [[null, ['outer', 'holes']], ['Levels', ['top_z', 'floor_z']], ['Machining', ['toolId']]],
  'assign-operation': [[null, ['toolId', 'kind']], ['Region geometry', ['outer', 'holes', 'top_z', 'floor_z'], 'geometry']],
};

function draftForm(entry, view, iid) {
  const draft = entry.draft;
  const action = draft.action;
  const copy = ACTION_COPY[draft.actionId] ?? {};
  const evaluation = evaluateDraft(draft, entry.descriptor.corrections);
  const ctx = { entry, draft, view, iid, evaluation, base: `${iid}-${draft.id}` };
  const fields = action.fields ?? [];
  const layout = LAYOUT[draft.actionId] ?? [[null, fields.map((field) => field.key)]];
  const placed = new Set(layout.flatMap(([, keys]) => keys));
  const groups = [...layout, [null, fields.filter((field) => !placed.has(field.key)).map((field) => field.key)]];
  const locked = draft.phase !== 'editing';
  return html`<form class="fc-draft" data-fc-form novalidate data-phase="${draft.phase}" aria-labelledby="${ctx.base}-title">
    <div class="fc-draft-head"><span class="fc-action-icon">${icon(copy.icon ?? 'dot')}</span><div class="fc-grow">
      <h4 class="fc-draft-title" id="${ctx.base}-title">${action.label}</h4><p class="fc-draft-text">${copy.text ?? ''}</p></div></div>
    ${draft.phase === 'stale' ? staleBlock(draft) : draft.error ? errorBlock(entry, draft) : ''}
    ${entry.retired ? retiredBlock(entry) : ''}
    ${draft.actionId === 'suppress-operation' ? suppressImpact(action, view) : ''}
    ${draft.actionId === 'reset-field' ? resetEffect(entry, draft) : ''}
    <fieldset class="fc-fields" ${locked ? raw('disabled') : ''}>
      <legend class="fc-sr">${action.label}</legend>
      ${groups.map(([title, keys, collapsible]) => {
        const present = keys.map((key) => fields.find((field) => field.key === key)).filter(Boolean).filter((field) => evaluation.states[field.key]?.visible);
        if (!present.length) return '';
        if (collapsible) {
          const open = Boolean(draft.ui.open[collapsible]) || present.some((field) => evaluation.states[field.key].changed);
          return html`<div class="fc-group"><button type="button" class="fc-disclose" data-fc-act="toggle" data-name="draft.${collapsible}" aria-expanded="${String(open)}" data-fc-focus="act:toggle:${collapsible}">${icon(open ? 'chevronDown' : 'chevronRight')}${title}</button>
            ${open ? present.map((field) => fieldBlock(ctx, field)) : ''}</div>`;
        }
        return html`<div class="fc-group">${title ? html`<div class="fc-group-title">${title}</div>` : ''}${present.map((field) => fieldBlock(ctx, field))}</div>`;
      })}
      ${geometryResetNote(ctx)}
    </fieldset>
    <div class="fc-foot" data-fc-live="foot">${footer(ctx)}</div>
  </form>`;
}

function staleBlock(draft) {
  return noticeBlock('warn', CODE_COPY.STALE_EDIT.title,
    html`<div>${draft.stale?.reason ?? ''}</div><div class="fc-next">Nothing was applied. Refresh starts this correction again from the current project. What you typed stays visible for reference and is not applied.</div>`,
    html`<button type="button" class="fc-btn sm primary" data-fc-act="refresh" data-fc-focus="act:refresh">${icon('refresh')}Refresh</button><button type="button" class="fc-btn sm" data-fc-act="cancel" data-fc-focus="act:discard">Discard</button>`);
}
function errorBlock(entry, draft) {
  const error = draft.error;
  const copy = codeCopy(error.code);
  const saved = html`<div class="fc-next">${error.code === 'HOST_ERROR' ? '' : 'Nothing was saved. '}${copy.next ?? ''}</div>`;
  const offerRefresh = ['ACTION_UNAVAILABLE', 'TARGET_UNAVAILABLE', 'SOURCE_UNAVAILABLE', 'SETUP_UNAVAILABLE'].includes(error.code);
  const body = error.code === 'ACTION_UNAVAILABLE' && UNAVAILABLE_COPY[draft.actionId]
    ? unavailableExplain(entry, draft.actionId, error.reason, `error:${draft.id}`)
    : html`<div>${error.reason}</div>`;
  return noticeBlock(copy.tone, copy.title, html`${body}${saved}<div class="fc-code">${error.code}</div>`,
    offerRefresh ? html`<button type="button" class="fc-btn sm" data-fc-act="refresh" data-fc-focus="act:refresh">${icon('refresh')}Refresh</button>` : '');
}
function retiredBlock(entry) {
  const { items, label } = entry.retired;
  return html`<div class="fc-retired"><div class="fc-retired-head"><span class="fc-grow">Not applied \u00b7 typed before the refresh</span>
      <button type="button" class="fc-icon-btn" data-fc-act="dismiss" data-what="retired" aria-label="Dismiss previous entries" data-fc-focus="act:dismiss-retired">${icon('x')}</button></div>
    <div class="fc-fine">For reference only. ${label}: enter values again to use them.</div>
    <dl class="fc-props">${items.map((item) => html`<dt>${item.label}</dt><dd class="fc-num">${item.text}</dd>`)}</dl></div>`;
}
function suppressImpact(action, view) {
  const features = action.affectedFeatureIds ?? []; const regions = action.affectedRegionIds ?? [];
  return html`<div class="fc-impact"><p class="fc-para">The whole operation stops making toolpaths, for everything it machines. It stays in the project.</p>
    <p class="fc-para">There is no unsuppress action here. Only Undo brings it back, and Undo first reverts any edits made after it.</p>
    ${features.length || regions.length ? html`<div class="fc-group-title">It stops machining</div><ul class="fc-chips">
      ${features.map((id) => html`<li title="${id}">${icon('hole')}${nameOf(view, 'feature', id)}</li>`)}
      ${regions.map((id) => html`<li title="${id}">${icon('pocket')}${nameOf(view, 'region', id)}</li>`)}</ul>` : ''}</div>`;
}
function resetEffect(entry, draft) {
  const row = entry.descriptor.corrections.find((item) => item.scope === draft.raw.scope && item.key === draft.raw.field);
  if (!row) return '';
  return html`<div class="fc-effect"><span>${fieldLabel(row.key)} on the ${row.scope}</span>
    <span class="fc-num">${fmtValue(row.value, row.key)} \u2192 ${own(row, 'automaticValue') ? fmtValue(row.automaticValue, row.key) : html`<span class="fc-muted">no detected value</span>`}</span>
    ${HOLE_GEOMETRY.has(row.key) ? html`<span class="fc-fine">Resetting hole geometry also clears any exit clearance declared on the feature and operation.</span>` : ''}</div>`;
}
function geometryResetNote(ctx) {
  if (ctx.draft.actionId !== 'correct-hole') return '';
  const changed = [...HOLE_GEOMETRY].some((key) => ctx.evaluation.states[key]?.include);
  if (!changed) return '';
  return html`<div class="fc-callout">${icon('info')}<span>Changing position, size, depth or bottom clears the old exit clearance.${ctx.draft.raw.bottom === 'through' ? ' Declare a new one above, or the hole stays unresolved.' : ''}</span></div>`;
}

function footer(ctx) {
  const { draft, evaluation, view } = ctx;
  const copy = ACTION_COPY[draft.actionId] ?? {};
  const resetRow = draft.actionId === 'reset-field' && ctx.entry.descriptor.corrections.find((row) => row.scope === draft.raw.scope && row.key === draft.raw.field);
  const applyLabel = resetRow && !own(resetRow, 'automaticValue') ? 'Clear value' : copy.apply ?? 'Apply';
  const busy = draft.phase === 'applying';
  const blocked = evaluation.problems.length > 0 || draft.phase !== 'editing' || view.busy;
  const missing = evaluation.problems.filter((problem) => problem.missing).map((problem) => fieldLabel(problem.key));
  const invalid = evaluation.problems.filter((problem) => !problem.missing && !problem.nothing);
  const hint = busy ? 'Applying. The project is checked before it is saved; a native check can take a moment.'
    : draft.phase === 'stale' ? 'Refresh or discard to continue.'
      : draft.ui.escaped ? 'What you entered is kept. Use Cancel to discard it.'
      : view.busy ? 'Another correction is still being applied.'
        : missing.length ? `Still needed: ${missing.join(', ')}.`
          : invalid.length ? `Fix ${invalid.length === 1 ? 'one value' : `${invalid.length} values`} above.`
            : evaluation.problems.some((problem) => problem.nothing) ? 'Change at least one value to apply.'
              : `Saves ${Object.keys(evaluation.values).length ? Object.keys(evaluation.values).map((key) => fieldLabel(key)).join(', ') : 'this change'} as intent.`;
  return html`<p class="fc-foot-hint">${hint}</p><div class="fc-foot-buttons">
    <button type="button" class="fc-btn" data-fc-act="cancel" data-fc-focus="act:cancel" ${busy ? raw('disabled title="An edit being applied can\u2019t be withdrawn"') : ''}>${draft.phase === 'stale' ? 'Discard' : 'Cancel'}</button>
    <button type="submit" class="fc-btn primary" data-fc-focus="act:apply" ${blocked ? raw('aria-disabled="true"') : ''} ${busy || draft.phase === 'stale' ? raw('disabled') : ''}>${busy ? html`${icon('refresh', 'fc-spin')}Applying\u2026` : applyLabel}</button></div>`;
}

function fieldStatus(ctx, field) {
  const state = ctx.evaluation.states[field.key];
  const showError = state?.error && (ctx.draft.showErrors || ctx.draft.touched.has(field.key));
  if (showError) return html`<span class="fc-error" id="${ctx.base}-${field.key}-err">${state.error}</span>`;
  if (state?.changed && hasCurrent(field)) return html`<span class="fc-changed">Changed from ${fmtValue(field.value, field.key)}</span>`;
  const current = currentHint(ctx.entry, field);
  return current ? html`<span class="fc-hint">${current}</span>` : '';
}
function currentHint(entry, field) {
  if (!hasCurrent(field) || field.key === 'scope' || field.key === 'field') return null;
  const rows = entry.descriptor.corrections.filter((row) => row.key === field.key || (field.key === 'center' && row.key === 'centers'));
  const row = rows.find((item) => item.origin === 'user' || item.origin === 'tool') ?? rows[0];
  if (!row) return null;
  const now = `${(ORIGIN_COPY[row.origin] ?? ['Current'])[0]}: ${fmtValue(row.value, row.key)}`;
  return own(row, 'automaticValue') && row.origin !== 'auto' ? `${now} \u00b7 detected ${fmtValue(row.automaticValue, row.key)}` : now;
}

function fieldBlock(ctx, field) {
  const state = ctx.evaluation.states[field.key];
  const id = `${ctx.base}-${field.key}`;
  const help = FIELD_COPY[field.key]?.help;
  const invalid = state?.error && (ctx.draft.showErrors || ctx.draft.touched.has(field.key));
  // Prefilled current values are edits, not omissions: only empty, non-required fields say "optional".
  // A new through hole is saved without clearance but can't be generated: say so up front, without blocking Apply.
  const neededForThrough = field.key === 'exit_clear_mm' && ctx.draft.actionId === 'add-hole' && ctx.draft.raw.bottom === 'through';
  const label = html`<span class="fc-label-text">${fieldLabel(field.key, field.label)}</span>${neededForThrough ? html`<span class="fc-opt needed">needed to generate a through hole</span>`
    : field.required || hasCurrent(field) ? '' : html`<span class="fc-opt">optional</span>`}`;
  const status = html`<div class="fc-status" data-fc-live="field:${field.key}">${fieldStatus(ctx, field)}</div>`;
  const helpText = help ? html`<p class="fc-help" id="${id}-help">${help}</p>` : '';
  const cls = `fc-field${state?.changed ? ' changed' : ''}${invalid ? ' invalid' : ''}`;
  const described = `${id}-help ${id}-err`;
  switch (field.type) {
    case 'number':
      return html`<div class="${cls}" data-fc-field="${field.key}"><label class="fc-label" for="${id}">${label}</label>
        ${numberInput(ctx, { id, key: field.key, value: ctx.draft.raw[field.key], unit: field.unit ?? unitOf(field.key), focus: `v:${field.key}`, described, invalid, input: 'value' })}
        ${status}${helpText}</div>`;
    case 'point2': {
      const [x, y] = ctx.draft.raw[field.key];
      return html`<div class="${cls}" data-fc-field="${field.key}" role="group" aria-labelledby="${id}-label"><div class="fc-label" id="${id}-label">${label}</div>
        <div class="fc-pair">${numberInput(ctx, { id: `${id}-x`, key: field.key, value: x, unit: 'mm', prefix: 'X', focus: `p:${field.key}:0`, described, invalid, input: 'point', index: 0, aria: `${fieldLabel(field.key)} X` })}
          ${numberInput(ctx, { id: `${id}-y`, key: field.key, value: y, unit: 'mm', prefix: 'Y', focus: `p:${field.key}:1`, described, invalid, input: 'point', index: 1, aria: `${fieldLabel(field.key)} Y` })}</div>
        ${status}<p class="fc-help" id="${id}-help">${help ?? ''} Setup coordinates: millimetres from the work origin, seen from above.</p></div>`;
    }
    case 'select': return selectField(ctx, field, { id, cls, label, status, helpText });
    case 'tool-id': return toolField(ctx, field, { id, cls, label, status, helpText });
    case 'ring': return ringField(ctx, field, { id, cls, label, status });
    case 'rings': return ringsField(ctx, field, { id, cls, label, status });
    default:
      return html`<div class="fc-field" data-fc-field="${field.key}"><div class="fc-label">${label}</div><p class="fc-para">This value can\u2019t be edited in this panel.</p>${status}</div>`;
  }
}

function numberInput(ctx, { id, key, value, unit, prefix, focus, described, invalid, input, index, ring, vertex, coord, aria }) {
  return html`<div class="fc-input-wrap">${prefix ? html`<span class="fc-prefix" aria-hidden="true">${prefix}</span>` : ''}
    <input class="fc-input" id="${id}" type="text" inputmode="decimal" autocomplete="off" spellcheck="false" value="${value ?? ''}"
      data-fc-input="${input}" data-key="${key}" data-fc-focus="${focus}"${attr('data-index', index)}${attr('data-ring', ring)}${attr('data-vertex', vertex)}${attr('data-coord', coord)}
      ${attr('aria-label', aria)}${attr('aria-describedby', described)}${invalid ? raw(' aria-invalid="true"') : ''}>${unit ? html`<span class="fc-unit">${unit}</span>` : ''}</div>`;
}

function selectField(ctx, field, { id, cls, label, status, helpText }) {
  const options = optionsFor(field, ctx.draft, ctx.entry.descriptor.corrections);
  const value = ctx.draft.raw[field.key];
  if (field.key === 'kind' && options.length <= 1) {
    return html`<div class="${cls}" data-fc-field="${field.key}"><div class="fc-label">${label}</div>
      <div class="fc-static">${options[0] ? optionText(field.key, options[0]) : 'Unchanged'}<span class="fc-muted"> \u00b7 the only strategy with native geometry here</span></div></div>`;
  }
  if (!options.length) {
    return html`<div class="${cls}" data-fc-field="${field.key}"><div class="fc-label">${label}</div><p class="fc-para">${field.key === 'field' ? `No value of yours to reset on the ${ctx.draft.raw.scope || 'selection'}.` : 'No options are offered.'}</p>${status}</div>`;
  }
  const segmented = options.length <= 4 && options.every((option) => optionText(field.key, option).length <= 12);
  if (segmented) {
    return html`<div class="${cls}" data-fc-field="${field.key}"><div class="fc-label" id="${id}-label">${label}</div>
      <div class="fc-seg" role="radiogroup" aria-labelledby="${id}-label">${options.map((option) => html`<button type="button" role="radio" aria-checked="${String(option.value === value)}"
        data-fc-act="choose" data-key="${field.key}" data-value="${option.value}" data-fc-focus="seg:${field.key}:${option.value}">${optionText(field.key, option)}</button>`)}</div>
      ${status}${helpText}</div>`;
  }
  return html`<div class="${cls}" data-fc-field="${field.key}"><label class="fc-label" for="${id}">${label}</label>
    <div class="fc-select-wrap"><select class="fc-select" id="${id}" data-fc-input="select" data-key="${field.key}" data-fc-focus="v:${field.key}">
      ${value ? '' : html`<option value="" selected>Choose\u2026</option>`}
      ${options.map((option) => html`<option value="${option.value}"${option.value === value ? raw(' selected') : ''}>${optionText(field.key, option)}</option>`)}
    </select>${icon('chevronDown')}</div>${status}${helpText}</div>`;
}

function toolField(ctx, field, { id, cls, label, status, helpText }) {
  const options = field.options ?? [];
  const value = ctx.draft.raw[field.key];
  // Choices are the project's saved tool snapshot. A current value outside it stays visible, but no new free-text ID can be typed.
  const known = options.some((option) => option.value === value);
  const optionLabel = (option) => (option.label && option.label !== option.value ? `${option.label} (${option.value})` : String(option.value));
  const mine = ctx.entry.descriptor.corrections.find((row) => row.key === field.key && row.canReset && (row.origin === 'user' || row.origin === 'tool'));
  const resetHint = !mine ? '' : own(mine, 'automaticValue') ? ' To go back to the detected tool, cancel and use Reset to detected.' : ' To remove your tool choice, cancel and use Clear your value.';
  return html`<div class="${cls}" data-fc-field="${field.key}"><label class="fc-label" for="${id}">${label}</label>
    <div class="fc-select-wrap"><select class="fc-select" id="${id}" data-fc-input="select" data-key="${field.key}" data-fc-focus="v:${field.key}" aria-describedby="${id}-help">
      ${hasCurrent(field) ? '' : html`<option value=""${value ? '' : raw(' selected')}>No tool saved</option>`}
      ${value && !known ? html`<option value="${value}" selected>${value} (not in this project\u2019s library)</option>` : ''}
      ${options.map((option) => html`<option value="${option.value}"${option.value === value ? raw(' selected') : ''}>${optionLabel(option)}</option>`)}
    </select>${icon('chevronDown')}</div>${status}
    <p class="fc-help" id="${id}-help">${FIELD_COPY.toolId.help}${resetHint}</p></div>`;
}

function ringField(ctx, field, { id, cls, label, status }) {
  const holesField = (ctx.draft.action.fields ?? []).find((item) => item.type === 'rings');
  return html`<div class="${cls}" data-fc-field="${field.key}" role="group" aria-labelledby="${id}-label">
    <div class="fc-label" id="${id}-label">${label}</div>
    <p class="fc-help">Setup coordinates in mm, seen from above with +Y up. X and Y are measured from the work origin. List corners in order; the last one connects back to the first.</p>
    <div class="fc-preview" data-fc-live="preview">${previewFor(ctx.draft, field.key, holesField?.key)}</div>
    ${ringEditor(ctx, field, null, ctx.draft.raw[field.key], 'Vertices')}
    ${status}</div>`;
}
function previewFor(draft, outerKey, holesKey) {
  const outer = previewPoints(draft.raw[outerKey]);
  const holes = holesKey ? (draft.raw[holesKey] ?? []).map(previewPoints) : [];
  const findings = ringFindings(outer, holes);
  return html`${ringPreview(outer, holes)}
    ${findings.area !== null ? html`<div class="fc-preview-cap"><span>Area ${fmt(findings.area, 2)} mm\u00b2</span></div>` : ''}
    ${findings.notes.length ? html`<ul class="fc-findings">${findings.notes.map((note) => html`<li>${icon('alert')}${note}</li>`)}</ul>` : ''}
    <div class="fc-fine">Preview only. The native engine decides whether this region can be machined.</div>`;
}

function ringsField(ctx, field, { id, cls, label, status }) {
  const rings = ctx.draft.raw[field.key] ?? [];
  return html`<div class="${cls}" data-fc-field="${field.key}" role="group" aria-labelledby="${id}-label">
    <div class="fc-label" id="${id}-label">${label}</div>
    <p class="fc-help">${FIELD_COPY.holes.help} Same coordinates as the boundary.</p>
    ${rings.map((rows, index) => html`<div class="fc-subring">${ringEditor(ctx, field, index, rows, `Inner boundary ${index + 1}`)}</div>`)}
    <button type="button" class="fc-btn sm" data-fc-act="ring-add" data-key="${field.key}" data-fc-focus="act:ring-add:${field.key}">${icon('plus')}Add inner boundary</button>
    ${status}</div>`;
}

function ringEditor(ctx, field, ring, rows, title) {
  const slot = `${field.key}:${ring ?? ''}`;
  const { open, scratch, errors } = ctx.draft.ui;
  const arcs = Boolean(open[`arcs:${slot}`]) || rows.some((row) => String(row[2] ?? '').trim() !== '');
  const rectOpen = Boolean(open[`rect:${slot}`]);
  const pasteOpen = Boolean(open[`paste:${slot}`]);
  const ringAttr = ring === null ? '' : String(ring);
  const rect = scratch[`rect:${slot}`] ?? {};
  const cell = (row, vertex, coord, name) => html`<td>${numberInput(ctx, { id: `${ctx.base}-${field.key}-${ringAttr}-${vertex}-${coord}`, key: field.key, value: row[coord],
    focus: `c:${slot}:${vertex}:${coord}`, input: 'cell', ring: ringAttr, vertex, coord, aria: `${title} vertex ${vertex + 1} ${name}` })}</td>`;
  return html`<div class="fc-ring">
    <div class="fc-ring-head"><span class="fc-ring-title">${title}</span><span class="fc-muted">${rows.length} ${rows.length === 1 ? 'vertex' : 'vertices'}</span><span class="fc-grow"></span>
      <button type="button" class="fc-link" data-fc-act="toggle" data-name="draft.rect:${slot}" aria-expanded="${String(rectOpen)}" data-fc-focus="act:rect-toggle:${slot}">Rectangle</button>
      <button type="button" class="fc-link" data-fc-act="toggle" data-name="draft.paste:${slot}" aria-expanded="${String(pasteOpen)}" data-fc-focus="act:paste-toggle:${slot}">Paste</button>
      ${ring !== null ? html`<button type="button" class="fc-link" data-fc-act="ring-remove" data-key="${field.key}" data-ring="${ringAttr}" data-fc-focus="act:ring-remove:${slot}">Remove</button>` : ''}</div>
    ${rectOpen ? html`<div class="fc-tool-panel"><div class="fc-tool-title">${rows.length ? 'Replace with a rectangle' : 'Start from a rectangle'}</div>
      <div class="fc-rect">${[['x', 'Corner X'], ['y', 'Corner Y'], ['w', 'Width'], ['h', 'Height']].map(([part, name]) => html`<label class="fc-mini"><span>${name}</span>
        <span class="fc-input-wrap"><input class="fc-input" type="text" inputmode="decimal" autocomplete="off" value="${rect[part] ?? ''}" data-fc-input="scratch" data-name="rect:${slot}" data-part="${part}" data-fc-focus="rect:${slot}:${part}"><span class="fc-unit">mm</span></span></label>`)}</div>
      ${errors[`rect:${slot}`] ? html`<div class="fc-error">${errors[`rect:${slot}`]}</div>` : ''}
      <button type="button" class="fc-btn sm" data-fc-act="rect" data-key="${field.key}" data-ring="${ringAttr}" data-fc-focus="act:rect:${slot}">Use rectangle</button></div>` : ''}
    ${pasteOpen ? html`<div class="fc-tool-panel"><div class="fc-tool-title">Paste vertices</div>
      <p class="fc-help">One vertex per line: X, Y or X, Y, arc. A JSON array of pairs also works.</p>
      <textarea class="fc-textarea fc-mono" rows="4" spellcheck="false" data-fc-input="scratch" data-name="paste:${slot}" data-fc-focus="paste:${slot}" aria-label="Paste vertices for ${title}" placeholder="10, 10&#10;40, 10&#10;40, 30">${scratch[`paste:${slot}`] ?? ''}</textarea>
      ${errors[`paste:${slot}`] ? html`<div class="fc-error">${errors[`paste:${slot}`]}</div>` : ''}
      <button type="button" class="fc-btn sm" data-fc-act="paste" data-key="${field.key}" data-ring="${ringAttr}" data-fc-focus="act:paste:${slot}">Use these vertices</button></div>` : ''}
    ${rows.length ? html`<table class="fc-verts${arcs ? ' arcs' : ''}"><thead><tr><th scope="col"><span class="fc-sr">Vertex</span>#</th><th scope="col">X <span class="fc-u">mm</span></th><th scope="col">Y <span class="fc-u">mm</span></th>${arcs ? html`<th scope="col">Arc</th>` : ''}<th><span class="fc-sr">Remove</span></th></tr></thead>
      <tbody>${rows.map((row, vertex) => html`<tr><td class="fc-vi">${vertex + 1}</td>${cell(row, vertex, 0, 'X')}${cell(row, vertex, 1, 'Y')}${arcs ? cell(row, vertex, 2, 'arc') : ''}
        <td><button type="button" class="fc-icon-btn sm" data-fc-act="vertex-remove" data-key="${field.key}" data-ring="${ringAttr}" data-vertex="${vertex}" aria-label="Remove vertex ${vertex + 1}" data-fc-focus="act:vremove:${slot}:${vertex}">${icon('x')}</button></td></tr>`)}</tbody></table>` : ''}
    <div class="fc-ring-foot"><button type="button" class="fc-link" data-fc-act="vertex-add" data-key="${field.key}" data-ring="${ringAttr}" data-fc-focus="act:vadd:${slot}">${icon('plus')}Add vertex</button>
      <span class="fc-grow"></span><button type="button" class="fc-link quiet" data-fc-act="toggle" data-name="draft.arcs:${slot}" aria-expanded="${String(arcs)}" data-fc-focus="act:arcs:${slot}">${arcs ? 'Hide arcs' : 'Arcs'}</button></div>
    ${arcs ? html`<p class="fc-help">Arc bends the edge to the next vertex: 0 is straight, 1 is a half circle. Positive bends counter-clockwise, negative clockwise.</p>` : ''}
  </div>`;
}

/** Full HTML for the current state. Every interpolation is escaped. */
function renderCorrections(view, iid = 'fc') {
  const entry = view.entry;
  if (!entry?.descriptor) {
    return flat(html`<div class="fc" data-fc-root>${head(null, view)}${othersBlock(view)}<div class="fc-empty">${icon('target')}<span>Select a feature, region or operation to correct it.</span></div></div>`);
  }
  const d = entry.descriptor; const draft = entry.draft;
  const notice = entry.notice ? (() => {
    const copy = codeCopy(entry.notice.code);
    const title = entry.notice.label ? `${entry.notice.label}: ${copy.title.toLowerCase()}` : copy.title;
    const body = entry.notice.actionId && UNAVAILABLE_COPY[entry.notice.actionId]
      ? unavailableExplain(entry, entry.notice.actionId, entry.notice.reason, 'notice') : html`<div>${entry.notice.reason}</div>`;
    return noticeBlock(copy.tone, title, body,
      html`<button type="button" class="fc-btn sm" data-fc-act="dismiss" data-what="notice" data-fc-focus="act:dismiss-notice">OK</button>`);
  })() : '';
  return flat(html`<div class="fc" data-fc-root${draft ? raw(` data-phase="${esc(draft.phase)}"`) : ''}>
    ${head(entry, view)}
    <div class="fc-sr" role="status" aria-live="polite">${announce(entry)}</div>
    ${othersBlock(view)}
    ${entry.receipt ? receiptBlock(entry, view) : ''}
    ${notice}
    ${d.token ? '' : unavailableBlock(d)}
    ${draft ? draftForm(entry, view, iid) : ''}
    ${evidenceBlock(entry, view)}
    ${!draft && d.token ? actionsBlock(entry, view) : ''}
    ${limitationsBlock(entry)}
  </div>`);
}
function announce(entry) {
  const draft = entry.draft;
  if (draft?.phase === 'applying') return 'Applying correction.';
  if (draft?.phase === 'stale') return 'This correction is out of date. Refresh or discard it.';
  if (draft?.error) return `${codeCopy(draft.error.code).title}.${draft.error.code === 'HOST_ERROR' ? '' : ' Nothing was saved.'}`;
  if (entry.receipt && !entry.receipt.historical) return `${ACTION_COPY[entry.receipt.actionId]?.done ?? 'Correction saved'}.`;
  return '';
}

/** Small regions that change while typing. They never contain inputs. */
function renderLive(view, name, iid = 'fc') {
  const entry = view.entry; const draft = entry?.draft;
  if (!draft) return '';
  const ctx = { entry, draft, view, evaluation: evaluateDraft(draft, entry.descriptor.corrections), base: `${iid}-${draft.id}` };
  if (name === 'foot') return flat(footer(ctx));
  if (name === 'preview') {
    const outer = (draft.action.fields ?? []).find((field) => field.type === 'ring');
    const holes = (draft.action.fields ?? []).find((field) => field.type === 'rings');
    return outer ? flat(previewFor(draft, outer.key, holes?.key)) : '';
  }
  if (name.startsWith('field:')) {
    const field = (draft.action.fields ?? []).find((item) => item.key === name.slice(6));
    return field ? flat(fieldStatus(ctx, field)) : '';
  }
  return '';
}

// ---------------------------------------------------------------- DOM binding
let instanceSeq = 0;

/**
 * Inspector component. Host calls show(target) on render, then mount(slot)
 * after placing an empty slot element. Typing never asks the host to render.
 */
export function createFeatureCorrections(config = {}) {
  const controller = createCorrectionsController(config);
  const iid = `fc${++instanceSeq}`;
  const view = () => ({ ...controller.view(), label: config.label, canSelect: typeof config.onSelect === 'function' });
  let root = null; let painted = -1; let pendingFocus = null;
  // The component-owned focus and caret, kept across a host re-render that removes the slot.
  // Cleared as soon as the user moves focus somewhere else, so a remount never steals it back.
  // Bound to the exact item and draft, so a field with the same name in another
  // item's parked draft is never focused.
  let owned = null;
  const scope = () => { const entry = controller.view().entry; return entry ? `${entry.key}#${entry.draft?.id ?? ''}` : null; };
  const remember = (target) => {
    const key = target?.getAttribute?.('data-fc-focus');
    if (key) owned = { key, start: target.selectionStart, end: target.selectionEnd, scope: scope() };
  };
  const focusLost = () => {
    const doc = globalThis.document; const active = doc?.activeElement;
    return !active || active === doc.body || active.isConnected === false;
  };

  controller.subscribe((kind) => {
    if (root) { if (kind === 'value') patch(); else paint(); }
    try { config.onChange?.(kind); } catch { /* host observer only */ }
  });

  const focusKey = () => {
    const active = globalThis.document?.activeElement;
    if (!active || !root || (typeof root.contains === 'function' && !root.contains(active))) return null;
    const key = active.getAttribute?.('data-fc-focus');
    return key ? { key, start: active.selectionStart, end: active.selectionEnd } : null;
  };
  const find = (key) => {
    const escaped = globalThis.CSS?.escape ? globalThis.CSS.escape(key) : key.replace(/["\\]/g, '\\$&');
    return root?.querySelector?.(`[data-fc-focus="${escaped}"]`) ?? null;
  };
  function paint(fallback = null) {
    if (!root) return;
    const focus = pendingFocus ? { key: pendingFocus } : focusKey() ?? fallback;
    pendingFocus = null;
    const current = view();
    root.innerHTML = renderCorrections(current, iid);
    // Seed the live-region cache: a blur that changes nothing must not replace
    // the Apply button between mousedown and click.
    for (const el of root.querySelectorAll?.('[data-fc-live]') ?? []) el.__fcHtml = renderLive(current, el.getAttribute('data-fc-live'), iid);
    painted = controller.version;
    if (focus) {
      const target = find(focus.key);
      if (target?.focus) {
        target.focus({ preventScroll: false });
        if (Number.isInteger(focus.start) && typeof target.setSelectionRange === 'function') { try { target.setSelectionRange(focus.start, focus.end); } catch { /* non-text input */ } }
        remember(target);
      }
    }
  }
  function patch() {
    if (!root) return;
    const current = view();
    for (const el of root.querySelectorAll?.('[data-fc-live]') ?? []) {
      const next = renderLive(current, el.getAttribute('data-fc-live'), iid);
      if (el.__fcHtml !== next) { el.__fcHtml = next; el.innerHTML = next; }
    }
    const evaluation = controller.evaluate();
    const draft = current.entry?.draft;
    if (evaluation && draft) {
      for (const el of root.querySelectorAll?.('[data-fc-field]') ?? []) {
        const key = el.getAttribute('data-fc-field'); const state = evaluation.states[key];
        const invalid = Boolean(state?.error && (draft.showErrors || draft.touched.has(key)));
        el.classList?.toggle('changed', Boolean(state?.changed));
        el.classList?.toggle('invalid', invalid);
        for (const input of el.querySelectorAll?.('[data-fc-input]') ?? []) {
          if (invalid) input.setAttribute('aria-invalid', 'true'); else input.removeAttribute?.('aria-invalid');
        }
      }
    }
    painted = controller.version;
  }

  const ringOf = (data) => (data.ring === undefined || data.ring === '' ? null : Number(data.ring));
  const focusNow = (key) => { const target = key && find(key); target?.focus?.(); };
  function cancelDraft() {
    const action = controller.inspect().draft?.action;
    pendingFocus = action ? `act:open:${action}` : null;
    controller.cancel();
  }
  const handlers = {
    click(event) {
      const el = event.target?.closest?.('[data-fc-act]');
      if (!el || el.disabled) return;
      const data = el.dataset ?? {};
      const act = data.fcAct;
      let after = null;
      const run = {
        open: () => { if (controller.open(data.action)) after = firstFieldFocus(); },
        reset: () => { if (controller.open('reset-field', { scope: data.scope, field: data.field })) after = 'act:apply'; },
        cancel: cancelDraft,
        refresh: () => { controller.refresh(); after = controller.inspect().draft ? firstFieldFocus() : 'act:refresh'; },
        dismiss: () => controller.dismiss(data.what),
        goto: () => { const target = controller.follow(); if (target) config.onSelect?.(target); },
        'goto-draft': () => { const other = controller.view().others[Number(data.index)]; if (other) config.onSelect?.(other.target); },
        toggle: () => { pendingFocus = el.getAttribute('data-fc-focus'); controller.toggle(data.name); },
        choose: () => { pendingFocus = el.getAttribute('data-fc-focus'); controller.setValue(data.key, data.value); },
        'vertex-add': () => { const rows = ringRaw(data); pendingFocus = `c:${data.key}:${data.ring ?? ''}:${rows?.length ?? 0}:0`; controller.editRing(data.key, ringOf(data), 'add-vertex'); },
        'vertex-remove': () => { pendingFocus = `act:vadd:${data.key}:${data.ring ?? ''}`; controller.editRing(data.key, ringOf(data), 'remove-vertex', Number(data.vertex)); },
        rect: () => { pendingFocus = `c:${data.key}:${data.ring ?? ''}:0:0`; controller.editRing(data.key, ringOf(data), 'rectangle'); },
        paste: () => { pendingFocus = `c:${data.key}:${data.ring ?? ''}:0:0`; controller.editRing(data.key, ringOf(data), 'paste'); },
        'ring-add': () => { const count = ringRaw({ key: data.key })?.length ?? 0; pendingFocus = `c:${data.key}:${count}:0:0`; controller.editRings(data.key, 'add'); },
        'ring-remove': () => { pendingFocus = `act:ring-add:${data.key}`; controller.editRings(data.key, 'remove', Number(data.ring)); },
      }[act];
      if (!run) return;
      event.preventDefault?.();
      run();
      pendingFocus = null;
      focusNow(after);
    },
    input(event) {
      const el = event.target; const data = el?.dataset;
      if (!data?.fcInput) return;
      remember(el);
      const value = el.value;
      if (data.fcInput === 'value') controller.setValue(data.key, value);
      else if (data.fcInput === 'point') controller.setPoint(data.key, Number(data.index), value);
      else if (data.fcInput === 'cell') controller.setCell(data.key, ringOf(data), Number(data.vertex), Number(data.coord), value);
      else if (data.fcInput === 'scratch') controller.setScratch(data.name, data.part ?? null, value);
    },
    change(event) {
      const el = event.target; const data = el?.dataset;
      if (data?.fcInput === 'select') controller.setValue(data.key, el.value);
    },
    submit(event) {
      event.preventDefault?.();
      pendingFocus = null;
      controller.submit().then(() => {
        const state = controller.inspect();
        if (!root) return;
        if (state.receipt && !state.draft) { pendingFocus = 'receipt'; paint(); }
      });
    },
    keydown(event) {
      if (event.key !== 'Escape') return;
      const draft = controller.view().entry?.draft;
      if (!draft || draft.phase === 'applying') return;
      const panel = Object.keys(draft.ui.open).find((name) => /^(rect|paste):/.test(name) && draft.ui.open[name]);
      const action = draft.actionId;
      pendingFocus = panel ? `act:${panel.startsWith('rect') ? 'rect' : 'paste'}-toggle:${panel.replace(/^(rect|paste):/, '')}` : null;
      const result = controller.escape();
      pendingFocus = null;
      if (!result) return;
      event.preventDefault?.();
      // Handled here: the host must not also treat it as "deselect".
      if (result.closed || result.kept) event.stopPropagation?.();
      if (result.cancelled) focusNow(`act:open:${action}`);
    },
    focusin(event) { remember(event.target); },
    keyup(event) { remember(event.target); },
    mouseup(event) { remember(event.target); },
    focusout(event) {
      const left = event.target;
      const key = left?.dataset?.key;
      if (left?.dataset?.fcInput && key) controller.touch(key);
      setTimeout(() => {
        const doc = globalThis.document; const active = doc?.activeElement;
        if (left?.isConnected === false) return; // removed by a re-render, not moved by the user
        if (doc?.hasFocus?.() === false) return; // the window lost focus; it returns to the same place
        if (root && active && typeof root.contains === 'function' && root.contains(active)) return;
        owned = null; // the user moved focus elsewhere: never take it back
      }, 0);
    },
  };
  function ringRaw(data) {
    const draft = controller.view().entry?.draft;
    const rows = draft?.raw[data.key];
    return data.ring === undefined || data.ring === '' ? rows : rows?.[Number(data.ring)];
  }
  function firstFieldFocus() {
    const draft = controller.view().entry?.draft;
    if (!draft) return null;
    const evaluation = controller.evaluate();
    const field = (draft.action.fields ?? []).find((item) => evaluation.states[item.key]?.visible);
    if (!field) return 'act:apply';
    if (field.type === 'point2') return `p:${field.key}:0`;
    if (field.type === 'ring') return draft.raw[field.key].length ? `c:${field.key}::0:0` : `rect:${field.key}::x`;
    if (field.type === 'select' && (field.options ?? []).length <= 4) return `seg:${field.key}:${draft.raw[field.key] || field.options?.[0]?.value}`;
    return `v:${field.key}`;
  }

  const component = {
    /** Call on every host render with durable IDs. Describes only on target or context change. */
    show(target) { controller.show(target); },
    /**
     * Attach to the slot element. Same element: repaints only if state changed.
     * New element: if the host's re-render removed the focused input and focus
     * hasn't moved anywhere else, the input and caret are restored.
     */
    mount(el) {
      if (!el) return;
      if (el !== root) {
        detach();
        root = el;
        for (const [type, handler] of Object.entries(handlers)) root.addEventListener(type, handler);
        // Restore only into the same item and draft, and only if focus went nowhere.
        // Either way the claim ends here: a later remount never revives it.
        const restore = owned && focusLost() && owned.scope === scope() ? owned : null;
        owned = null;
        paint(restore);
      } else if (painted !== controller.version) paint();
    },
    unmount() { detach(); },
    dispose() { detach(); owned = null; controller.dispose(); },
  };
  function detach() {
    if (!root) return;
    for (const [type, handler] of Object.entries(handlers)) root.removeEventListener(type, handler);
    root = null; painted = -1;
  }
  internals.set(component, { controller, html: () => renderCorrections(view(), iid), inspect: controller.inspect });
  return component;
}
const internals = new WeakMap();

/** For the focused tests only; not host API. */
export const __testing = {
  internals: (component) => internals.get(component),
  createCorrectionsController, renderCorrections, renderLive, evaluateDraft, targetKey,
  parseNumber, parsePasted, ringFindings, esc, fmt,
};
