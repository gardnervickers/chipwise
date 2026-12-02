import { hint } from '../ui.js';

export const facing = {
  // Five facing fields are essential. Reserve two of the three slots for stock removal.
  primary: () => ['totalDepth', 'leaveFloors'],
  note: (_s, op) => ['oneWay', 'one-way'].includes(op.params?.linking?.value)
    ? hint('Every pass runs in the same direction, with retracts between passes.') : '',
};
