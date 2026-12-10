// The properties pane on the right: whatever is open, drawn from the
// manifest. A job panel, the add pane, a selection on the part, or the open
// toolpath, in that order.
import { S, version } from '../app/state.ts';
import { OpPane } from './OpPane.tsx';
import { AdderPane } from './panes/AdderPane.tsx';
import { SelectionPane } from './panes/SelectionPane.tsx';
import { JobPanel } from './panels/JobPanel.tsx';

export function propertiesOpen() {
  return Boolean(S.doc && (S.panel || S.adding || S.sel || S.doc.ops.has(S.selected)));
}

export function Properties() {
  version.value;
  const op = S.doc?.ops.get(S.selected);
  if (S.panel) return <JobPanel />;
  if (S.adding) return <AdderPane />;
  if (S.sel && !S.selected) return <SelectionPane />;
  if (op) return <OpPane key={op.id} op={op} />;
  return null;
}
