// The tap inspector can repurpose a legacy mode slot and retain saved milling
// readouts as extras. Those choices depend on the operation's parameter records.
const isMilling = (op) => op.params?.tapMode?.value === 'threadMill';
const millingFields = ['threadDirection', 'threadHand', 'radialPasses', 'springPasses'];

function modeField(op, field, fields) {
  // Saved jobs use the mode slot even when their parameter has the older spelling.
  if (!op.params?.tapMode && op.params?.mode) {
    field = fields.find(({key}) => key === 'mode') ?? {...field, key:'mode', editable:false};
  }
  return op.params?.[field.key]?.value === 'floating_holder' ? {...field, value:'floating'} : field;
}

export const tap = {
  reservedExtras:['thread_mill_alternative'],
  useExtra: (op, key) => (!isMilling(op) && millingFields.includes(key)) ||
    (key === 'mode' && Boolean(op.params?.tapMode)),
  field(op, field, fields) {
    if (field.key === 'mode' || (!isMilling(op) && millingFields.includes(field.key))) return null;
    if (field.key !== 'tapMode') return field;
    const mode = modeField(op, field, fields);
    if (mode.key === 'mode' || isMilling(op) || op.params?.thread_mill_alternative?.value) return mode;
    return {...mode, choices:mode.choices.filter(({value}) => value !== 'threadMill')};
  },
  readOnlyText: (op, key) => !isMilling(op) && ['feed', 'plunge'].includes(key),
};

export const threadMill = {
  field: (op, field, fields) => field.key === 'tapMode' ? modeField(op, field, fields) : field,
  jobPreset: (key) => key !== 'springPasses',
};
