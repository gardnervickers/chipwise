import { stateOf } from '../../contracts/fields.js';
import { num } from './format.ts';

type Field = {key: string, label: string, unit?: string, fromToolRecipe?: boolean};
type Row = {key: string, label: string, unit: string, value: number, before?: number, source: 'Recipe' | 'Kept override' | 'Override'};

// Compare snapshots of the operation. Library recipes are starting values
// and can differ from the operation's copied recipe and resolved parameters.
export function toolRecipeRows(fields: Field[], values: Record<string, any>, previous?: Record<string, any>): Row[] {
  const rows: Row[] = [];
  for (const field of fields) {
    const {value, source, valid, awaitingInitialValue} = stateOf(values[field.key]);
    if (!Number.isFinite(value) || valid === false || awaitingInitialValue) continue;
    const before = stateOf(previous?.[field.key]);
    const comparable = before.valid !== false && Number.isFinite(before.value);
    const row = {key:field.key, label:field.label, unit:field.unit ?? '', value};
    if (source === 'recipe') {
      rows.push({...row, source:'Recipe', before:comparable && before.source === 'recipe' && before.value !== value
        ? before.value : undefined});
    } else if (source === 'override' && field.fromToolRecipe) {
      rows.push({...row, source:comparable && before.source === source && before.value === value ? 'Kept override' : 'Override'});
    }
  }
  return rows;
}

export function recipeValue({value, before, unit}: Row) {
  const precision = before !== undefined && num(before, 3) === num(value, 3);
  const current = precision ? String(value) : num(value, 3);
  const prior = precision ? String(before) : num(before, 3);
  return `${before === undefined ? '' : `${prior} → `}${current}${unit ? ` ${unit}` : ''}`;
}
