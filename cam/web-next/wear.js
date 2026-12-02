import { contour } from './strategies/contour.js';
import { h, hint, note, section, segmented } from './ui.js';

function registerNumber(s, op) {
  return op.toolNumber ?? s.tools?.find(({id}) => id === op.toolId)?.number;
}

export function wearSummary(s, op, mode = op.params?.compensation?.value ?? 'computer') {
  if (mode !== 'wear') return 'Computer';
  const number = registerNumber(s,op);
  return number == null ? 'Wear' : `Wear, D${number}`;
}

export function wearControls(s, op, mode) {
  const modes = segmented('Compensation',[['computer','Computer'],['wear',contour.panelFields.compensation.choiceLabels.wear]],mode,'wear-mode');
  const settings = `<section class="sect">${modes}${hint(mode === 'wear'
    ? 'Wear applies to finish and spring passes. Roughing uses computer compensation.'
    : 'The program includes the full cutter offset.')}</section>`;
  if (mode !== 'wear') return settings;
  const number = registerNumber(s,op);
  // The panel is available before posting. The native post supports twice MAX_WEAR_RADIUS_MM on diameter.
  return settings + section('At the control',`<dl class="wear-readouts">
    <dt>Register</dt><dd>${number == null ? 'Tool number unavailable' : `D${h(number)}`}</dd>
    <dt>Enter for nominal</dt><dd>0.000 mm</dd>
    <dt>Allowed on diameter</dt><dd>±0.200 mm</dd>
    <dt>+0.020 mm leaves</dt><dd>0.010 mm more per wall</dd></dl>` +
    note(`Enter only the signed wear value in the ${number == null ? '' : `D${number} `}tool-table diameter field. The path already includes the full cutter diameter. The program stops if the entry is outside the allowed range.`,'warn'));
}

export function wearPatch(mode) {
  return {params:{compensation:mode}};
}
