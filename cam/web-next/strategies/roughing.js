// Kinds, with their saved aliases, that a new operation of the same family
// follows so it cuts before finishing, holes and chamfers.
export const roughingKinds = new Set(['facing','face','adaptive','pocket','roughing','rough3d','restRough','rest-rough','rest_rough']);

export const roughing = {
  afterExtras:'chipClearance',
  reservedExtras:['strategy', 'chipClearance'],
  field(op, field, _fields, matchesVisibility) {
    if (field.key !== 'chipClearance') return field;
    // The parameter record keeps the checkbox visible when its value is false.
    return field.editable && matchesVisibility(field.visibleWhen, (key) => op.params?.[key])
      ? {...field, tier:'advanced'} : null;
  },
};
