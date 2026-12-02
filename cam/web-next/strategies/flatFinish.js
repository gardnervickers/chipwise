export const flatFinish = {
  reservedExtras:['boundaryCleanup'],
  field(op, field, fields, matchesVisibility) {
    if (field.key !== 'boundaryCleanup') return field;
    const fallback = (key) => fields.find((field) => field.key === key)?.default;
    const pattern = op.params?.pattern?.value ?? fallback('pattern');
    // A saved zigzag pattern can imply linking when the plan omits that value.
    const valueFor = (key) => op.params?.[key]?.value ??
      (key === 'linking' && pattern === 'zigzag' ? 'zigzag' : fallback(key));
    return field.editable && matchesVisibility(field.visibleWhen, valueFor)
      ? {...field, tier:'advanced'} : null;
  },
};
