// Kinds, with their saved aliases, that a new operation of the same family
// follows so it cuts before finishing, holes and chamfers.
export const roughingKinds = new Set(['facing','face','adaptive','pocket','roughing','rough3d','restRough','rest-rough','rest_rough']);

export const roughing = {
  afterExtras:'chipClearance',
  reservedExtras:['strategy', 'chipClearance'],
  field(op, field, _fields, matchesVisibility) {
    // Roughing has one strategy, Adaptive Wavefront; a saved choice is ignored.
    if (field.key === 'strategy') return null;
    if (field.key !== 'chipClearance') return field;
    // The parameter record keeps the checkbox visible when its value is false.
    return field.editable && matchesVisibility(field.visibleWhen, (key) => op.params?.[key])
      ? {...field, tier:'advanced'} : null;
  },
};
