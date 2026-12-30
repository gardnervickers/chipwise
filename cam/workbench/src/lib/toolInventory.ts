// The server sends a type-specific schema. Keep draft preparation separate
// from job assignment so selecting a type or duplicating never writes a job.
import { get, set } from './format.ts';

export interface Field {
  key: string;
  label: string;
  unit: string;
  input: 'text' | 'angle' | 'positive' | 'nonnegative' | 'signed' | 'integer' | 'choice' | 'segments';
  required: boolean;
  options: string[];
  form?: string;
}

export interface ToolType {
  id: string;
  label: string;
  group: string;
  planner: boolean;
  disabled: boolean;
  geometry: Field[];
  recipe: Field[];
}

export interface Inventory {types: ToolType[], about: Field[]}
export type Values = Record<string, any>;
export interface Draft {sourceId?: string, version?: string, values: Values}

export function geometry(kind: ToolType, values: Values) {
  return kind.geometry.filter(f => !f.form || (f.form.startsWith('!')
    ? values.barrel?.form !== f.form.slice(1)
    : values.barrel?.form === f.form));
}

// Only copy active fields. In particular a conical barrel's maximum diameter
// comes from its profile and must be recomputed when that profile changes.
export function toolBody(schema: Inventory, kind: ToolType, values: Values) {
  const body: Values = {type:kind.id};
  for (const f of [...schema.about, ...geometry(kind, values)]) {
    const value = get(values, f.key);
    if (value != null && value !== '') set(body, f.key, value);
  }
  const recipe = Object.fromEntries(Object.entries(values.recipe ?? {}).filter(([,v]) => v != null && v !== ''));
  if (Object.keys(recipe).length) body.recipe = recipe;
  if (values.presets?.length) body.presets = values.presets;
  return body;
}

export function beginTool(schema: Inventory, kind: ToolType, source?: Values, copy = false): Draft {
  const values = toolBody(schema, kind, source ?? {});
  if (source && copy) values.name = source.name + ' (copy)';
  return {sourceId:copy ? undefined : source?.sourceId,
    version:copy ? undefined : source?.version, values:structuredClone(values)};
}

export function toolMatches(kind: ToolType | undefined, row: Values, query: string) {
  const text = [kind?.label,kind?.group,row.type,row.name,row.description,row.vendor,row.product_id,
    row.folder,row.notes,row.diameter,row.number && 'T'+row.number,row.barrel?.form]
    .filter(v => v != null).join(' ').toLowerCase().replaceAll('_',' ');
  return query.toLowerCase().trim().split(/\s+/).every(term => text.includes(term));
}
