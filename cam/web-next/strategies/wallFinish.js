import { finishAllowances, fmt, h, link } from '../ui.js';

export const wallFinish = {
  note(s) {
    const allowance = finishAllowances(s.job.settings.prefs?.finishAllowance);
    return `<p>Job finish allowance ${h(fmt(allowance.walls,' mm'))}. ${link('Change roughing allowance…','settings',{value:'prefs'})}</p>`;
  },
};
