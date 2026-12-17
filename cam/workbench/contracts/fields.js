// One control per field, drawn from its schema. A field with a widget uses
// that widget; every other field renders from its type.

// Until the spec ships `widget`, panel and compound fields name their control
// by their native value type (tool, boundary, height, avoid, containment).
export function widgetOf(field) {
  if (field.widget) return field.widget;
  if ((field.type === 'panel' || field.type === 'compound') && field.native) return field.native;
  return null;
}

// Selection limits are empty until authored. Geometry switches with a
// declared default also have a known state before any cut is calculated.
export function geometryInput(field) {
  return field.step === 'geometry' && (
    field.type === 'compound' && field.family === 'finish-limits' ||
    field.type === 'bool' && typeof field.default === 'boolean'
  );
}

export function stateOf(raw) {
  if (raw && typeof raw === 'object' && !Array.isArray(raw) && ('value' in raw || 'source' in raw)) return raw;
  return {value:raw};
}

// A spec visibility predicate over sibling values: {key, equals}, {key, in},
// {key, truthy}, {all:[...]} or {authoredOr:predicate}.
export function matchesVisibility(predicate, valueFor, authored = false) {
  if (!predicate) return true;
  if (predicate.authoredOr) return authored || matchesVisibility(predicate.authoredOr, valueFor);
  if (predicate.all) return predicate.all.every((term) => matchesVisibility(term, valueFor, authored));
  const value = valueFor(predicate.key);
  if ('equals' in predicate) return value === predicate.equals;
  if ('in' in predicate) return [predicate.in].flat().includes(value);
  return predicate.truthy === true && Boolean(value);
}

// The fields whose visibility predicates hold for these values.
export function shownFields(fields, values, ctx) {
  const valueFor = (key) => {
    if (!(key in values)) return ctx.context?.[key];
    const state = stateOf(values[key]);
    return state.awaitingInitialValue ? state.visibilityDefault : state.value;
  };
  return fields.filter((f) => matchesVisibility(f.visibleWhen, valueFor, stateOf(values[f.key]).source === 'override'));
}

// A simple truthy visibility rule under a checkbox also places the visible
// field beneath that checkbox. Keep compound predicates in their normal order.
export function fieldGroups(fields) {
  const byKey = new Map(fields.map((field) => [field.key, {field, children:[]}]));
  const roots = [];
  for (const row of byKey.values()) {
    const rule = row.field.visibleWhen;
    const parent = rule?.truthy === true ? byKey.get(rule.key) : undefined;
    if (parent && parent !== row && parent.field.type === 'bool' && !parent.field.visibleWhen) {
      parent.children.push(row.field);
    } else {
      roots.push(row);
    }
  }
  return roots;
}
