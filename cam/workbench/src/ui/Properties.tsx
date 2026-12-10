// The properties pane: whatever is open, drawn from the manifest.
import { S, version } from '../app/state.ts';
import { JobPanel } from './panels/JobPanel.tsx';
export function propertiesOpen() { return Boolean(S.panel || S.adding || S.sel || (S.selected && S.doc)); }
export function Properties() { version.value; return S.panel ? <JobPanel /> : <div class="phead"><h2>{S.selected}</h2></div>; }
