// The tool library as a drawer over the left pane, opened from a toolpath's
// Tool step while the viewport stays live. Every tool is drawn to one scale,
// so a 3 mm and a 12 mm look different at a glance. Tools this job already
// uses come first, then the rest of the job's library, then the shop's.
// Choosing one is a finishing act: the drawer closes and the Tool step folds.
// When the plan says which tools fit the toolpath, the drawer opens on just
// those in tool library order. One chip shows all compatible types.
import { template } from '../src/lib/format.ts';
import { choicesOf } from './shop.js';

// The drawing may estimate a missing dimension. The numbers a machinist
// compares must come from the actual tool record.
export function fluteLength(tool) {
  const length = tool?.flute_length ?? tool?.fluteLength;
  return Number.isFinite(length) && length > 0 ? length : null;
}

// One physical mount per tool in a setup. A different setup may mount the
// same tool at another length. Count only operations that request it.
export function sharesMount(ops, op) {
  return Boolean(op.toolId && op.enabled !== false && ops.some(other =>
    other.id !== op.id && other.enabled !== false && other.toolId === op.toolId));
}

export function toolsInUse(setups) {
  const used = new Set();
  for (const setup of setups) for (const op of setup.ops) {
    if (op.enabled !== false && op.toolId) used.add(op.toolId);
  }
  return used;
}

// The authored method limits the drawer, including a search, a saved shop
// tool or the current selection. Geometry fits are only an initial shortlist.
export function drawerTools(library, types, candidates) {
  const records = types?.length ? library.filter(t => types.includes(t.type)) : library;
  if (!candidates?.length) return {records, fits:[]};
  const ids = new Set(records.map(t => t.id));
  const fits = candidates.filter(id => ids.has(id));
  return {records, fits};
}

// A shortcut to an explicit tool edit. Keep the library order, including
// distinct cutters of the same size. An empty candidate list carries no
// positive evidence about reach; retain the normal type filter in that case.
export function jobToolChoices(library, setups, types, candidates) {
  const used = toolsInUse(setups);
  const {records} = drawerTools(library, types);
  return records.filter(t => used.has(t.id) && (!candidates?.length || candidates.includes(t.id)));
}

// Filtering never reorders the library. Keep the current cutter visible
// even if a later change to the geometry rules it out.
export function fitting(records, fits, current) {
  const allowed = new Set(fits);
  return records.filter(r => allowed.has(r.id) || r.id === current);
}

// The fields a drawer offers as filter chips: the section's choice fields,
// with only the values its records carry.
export function chipFields(section, records) {
  const fields = section.groups.flatMap((g) => g.fields).filter((f) => f.type === 'choice');
  return fields.map((f) => ({key:f.key, label:f.label,
    choices:choicesOf(f, records).filter((c) => records.some((r) => r[f.key] === c.value))})).filter((f) => f.choices.length > 1);
}

// The words a record can be found by: its title, summary and every word it
// carries, split at spaces and punctuation. Bare numbers such as a tool's
// slot or flute count are left out, so "6" means the size named in the name.
function words(section, record) {
  const text = [template(section.title, record), template(section.summary, record),
    ...Object.values(record).filter((v) => typeof v === 'string')];
  return text.join(' ').toLowerCase().split(/[^a-z0-9.]+/).filter(Boolean);
}

// A record matches when every word of the query starts one of its words; a
// number matches only that number, so "6" finds 6 mm tools and not 60 mm ones.
export function matches(section, record, query, filters = {}, used = new Set()) {
  for (const [key, values] of Object.entries(filters)) {
    if (key === '' ? values.size && !used.has(record.id) : values.size && !values.has(record[key])) return false;
  }
  const mine = words(section, record);
  return query.toLowerCase().split(/[^a-z0-9.]+/).filter(Boolean).every((w) =>
    /^[\d.]+$/.test(w) ? mine.some((m) => m === w || Number(m) === Number(w)) : mine.some((m) => m.startsWith(w)));
}
