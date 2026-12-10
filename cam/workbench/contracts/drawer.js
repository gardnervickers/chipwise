// The tool library as a drawer over the left pane, opened from a toolpath's
// Tool step while the viewport stays live. Every tool is drawn to one scale,
// so a 3 mm and a 12 mm look different at a glance. Tools this job already
// uses come first, then the rest of the job's library, then the shop's.
// Choosing one is a finishing act: the drawer closes and the Tool step folds.
// When the plan says which tools fit the toolpath, the drawer opens on just
// those, best first; one chip shows the whole library.
import { template } from '../src/lib/format.ts';
import { choicesOf } from './shop.js';

// Where a record sits in the drawer: used by a toolpath, in the job, or only
// kept in the shop.
const rank = (record, used) => used.has(record.id) ? 0 : record.mine ? 2 : 1;

// The tools that fit, in the plan's order (best first), with the one in use
// kept at the end when it is not among them.
export function fitting(records, fits, current) {
  const at = new Map(fits.map((id, i) => [id, i]));
  const out = records.filter((r) => at.has(r.id)).sort((a, b) => at.get(a.id) - at.get(b.id));
  const mine = records.find((r) => r.id === current && !at.has(r.id));
  return mine ? [...out, mine] : out;
}

// The toolpath's own tool types come first, in its order (a drill before an
// end mill for holes), then by where each sits.
export function rankTools(records, used, types = []) {
  const kind = (r) => types.includes(r.type) ? types.indexOf(r.type) : types.length;
  return records.map((r, i) => [r, i]).sort(([a, i], [b, j]) => kind(a) - kind(b) || rank(a, used) - rank(b, used) || i - j).map(([r]) => r);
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
