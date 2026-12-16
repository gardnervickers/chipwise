// A preview open: its commands at the foot of the properties pane, under
// whatever the pane shows and with nothing open in it, since they act on the
// whole job. Preview at the left, Discard then Apply at the right. Apply
// waits for every draft's inputs: held, it stays in reach and a press opens
// what holds it.
import { S, version } from '../app/state.ts';
import { applyPreview, discardPreview, showHold } from '../app/preview.ts';
import { applyHold } from '../app/construct.ts';
import { geometryForApply } from '../app/geometry.ts';

export function PreviewFoot() {
  version.value;
  const p = S.preview;
  const geometry = !p?.applying && geometryForApply();
  if (!p) return geometry && <div class="pfoot previewfoot" role="group" aria-label="Geometry">
    <button class="btn primary" onClick={() => void applyPreview()}>Apply</button>
  </div>;
  const reason = p.applying || geometry ? null : applyHold();
  const hold = reason?.queued ? null : reason;
  return <div class="pfoot previewfoot" role="group" aria-label="Preview">
    <span class="previewtag" title={p.labels.join(', ') || undefined}>Preview</span>
    <button class="btn" disabled={p.applying} onClick={discardPreview}>Discard</button>
    <button class="btn primary" disabled={p.applying} aria-disabled={hold ? 'true' : undefined} title={hold?.why}
      onClick={() => { if (hold) showHold(hold); else void applyPreview(); }}>{p.applying ? 'Applying…' : 'Apply'}</button>
  </div>;
}
