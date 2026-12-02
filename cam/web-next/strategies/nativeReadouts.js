// These native cycles report their strategy values on the job. Older plans can
// also carry cutting readouts described by another kind's inspector schema.
export const nativeReadouts = {
  strategyFields(op, fields, catalog) {
    const saved = fields.filter(({key}) => op.params?.[key]);
    const own = catalog.find(({id, nativeKind}) => id === op.kind || nativeKind === op.kind);
    const declared = new Set(own.schema.fields.map(({key}) => key));
    for (const key of Object.keys(op.params || {})) {
      if (declared.has(key)) continue;
      for (const entry of catalog) {
        // Conditional switches belong to their own strategy's controls.
        const field = entry.schema?.fields.find((candidate) => candidate.key === key && candidate.type !== 'bool' &&
          ['essential', 'standard', 'advanced'].includes(candidate.tier));
        if (field) {
          saved.push({...field, editable: false});
          break;
        }
      }
    }
    return saved;
  },
};
