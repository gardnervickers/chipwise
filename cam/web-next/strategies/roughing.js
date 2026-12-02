export const roughing = {
  afterExtras:'chipClearance',
  reservedExtras:['strategy', 'chipClearance'],
  field(op, field) {
    if (field.key !== 'chipClearance') return field;
    return field.editable && op.params?.chipClearance ? {...field, tier:'advanced'} : null;
  },
};
