// The Shop: machines, tools, materials and posts on hand. Every section is
// drawn from the manifest's description of it: where its records come from,
// which fields to show in which groups, and how a record is chosen for the
// job or edited.
import { sentence } from '../src/lib/format.ts';

// Choices listed by the manifest, or {from:'records'}: the values the
// section's records already carry.
export function choicesOf(f, records) {
  if (Array.isArray(f.choices)) return f.choices;
  if (f.choices?.from !== 'records') return [];
  const seen = [...new Set(records.map((r) => r[f.key]).filter((v) => v != null && v !== ''))].sort();
  return seen.map((value) => ({value, label:sentence(String(value))}));
}

// ---------- drawings, to scale ----------

export const dims = (t) => {
  const d = +t.diameter || 6;
  const hd = +t.holder_diameter || Math.max(d*1.6, 20);
  const hl = +t.holder_length || 40;
  const stick = +t.stickout || (+t.overall_length ? +t.overall_length*.6 : d*4);
  const fl = Math.min(+t.flute_length || +t.fluteLength || stick*.6, stick);
  const shank = +t.shank_diameter || d;
  return {d, hd, hl, stick, fl, shank};
};

