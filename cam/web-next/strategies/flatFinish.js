export const flatFinish = {
  reservedExtras:['boundaryCleanup'],
  field(op, field, fields) {
    if (field.key !== 'boundaryCleanup') return field;
    const pattern = op.params?.pattern?.value ?? fields.find(({key}) => key === 'pattern')?.default;
    const linking = op.params?.linking?.value ??
      (pattern === 'zigzag' ? 'zigzag' : fields.find(({key}) => key === 'linking')?.default);
    return field.editable && ['parallel', 'zigzag'].includes(pattern) && ['oneWay', 'one-way'].includes(linking)
      ? {...field, tier:'advanced'} : null;
  },
};
