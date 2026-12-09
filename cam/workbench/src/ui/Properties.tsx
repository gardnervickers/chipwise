// The properties pane: whatever is open, drawn from the manifest.
import { S } from '../app/state.ts';
export function propertiesOpen() { return Boolean(S.panel || S.adding || S.sel || (S.selected && S.doc)); }
export function Properties() { return <div class="phead"><h2>{S.selected}</h2></div>; }
