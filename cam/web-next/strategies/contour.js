function roughs(op) {
  const passes = op.readouts?.contourPasses;
  return passes?.roughing || passes?.slotting;
}

const workholdingKeys = ['holdingTabs', 'tabCount', 'tabWidth', 'tabHeight', 'tabPlacement', 'tabPositions'];

export const contour = {
  workholdingKeys,
  reservedExtras:workholdingKeys,
  // Top-edge picks prefer the planned contour rim when the part reports one.
  contourRimEdges:true,
  field(op, field, _fields, matchesVisibility) {
    // Planned pass readouts determine the labels and primary fields.
    if (field.key === 'feed' && !roughs(op)) return {...field, label:'Feed'};
    if (field.key === 'stepdown' && roughs(op)) return {...field, label:'Finish stepdown'};
    if (!matchesVisibility(field.visibleWhen, (key) => op.params?.[key]?.value)) return null;
    // A saved placement may need a choice the picker no longer offers.
    if (field.key === 'tabPlacement' && op.params?.tabPlacement?.value === 'positions' &&
        !field.choices.some(({value}) => value === 'positions')) {
      return {...field, choices:[...field.choices, {value:'positions', label:'Explicit positions'}]};
    }
    return field;
  },
  primary(op) {
    return roughs(op) ? ['side', 'roughingStepdown', 'roughingStepover'] : [];
  },
  panelFields: {
    breakthrough:{label:'Breakthrough', unit:'mm', default:0},
    compensation:{choiceLabels:{wear:'Wear (G41/G42)'}},
  },
};
