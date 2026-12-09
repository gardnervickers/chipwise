// The properties pane: whatever is open, drawn from the manifest.
import { S, version } from '../app/state.ts';
import { AdderPane } from './panes/AdderPane.tsx';
import { SelectionPane } from './panes/SelectionPane.tsx';
export function propertiesOpen() { return Boolean(S.panel || S.adding || S.sel || (S.selected && S.doc)); }
export function Properties() {
  version.value;
  if (S.adding) return <AdderPane />;
  if (S.sel) return <SelectionPane />;
  return <div class="phead"><h2>{S.selected}</h2></div>;
}
