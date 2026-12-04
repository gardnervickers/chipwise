// Kinds, with their saved aliases, that a new operation of the same family
// follows so it cuts before finishing, holes and chamfers.
export const roughingKinds = new Set(['facing','face','adaptive','pocket','roughing','rough3d','restRough','rest-rough','rest_rough']);

export const roughing = {
  afterExtras:'chipClearance',
  reservedExtras:['strategy', 'chipClearance'],
  field(op, field, _fields, matchesVisibility) {
    // A strategy choice shows only while a strategy can plan the operation;
    // a job with no strategies has nothing to choose between.
    if (field.key === 'strategy') return op.status !== 'unavailable' && op.params?.strategy?.value != null ? field : null;
    if (field.key !== 'chipClearance') return field;
    // The parameter record keeps the checkbox visible when its value is false.
    return field.editable && matchesVisibility(field.visibleWhen, (key) => op.params?.[key])
      ? {...field, tier:'advanced'} : null;
  },
};
