// The top bar: the file (which opens the file menu), the job's status, and
// the commands that act on the whole job.
import { pill, rechecking } from '../../contracts/status.js';
import { planText } from '../../contracts/progress.js';
import { S, version } from '../app/state.ts';
import { canRedo, canUndo, redo, saveJob, undo } from '../app/session.ts';
import { applyPreview, discardPreview, showHold } from '../app/preview.ts';
import { applyHold, draftStatus } from '../app/construct.ts';
import { planning } from '../app/plan.ts';
import { statusClick, toggleMenu } from '../app/select.ts';
import { showShop } from '../app/shop.ts';
import { Icon, IconButton, cx } from './kit.tsx';

export const Mark = () => <svg viewBox="0 0 26 26" aria-hidden="true"><rect x="1" y="1" width="24" height="24" rx="6" fill="#dff0ff" /><path d="M7 18.5 12 7.5h3l-2.2 5h4.4l-1.3 3h-4.4l-1.3 3z" fill="#0f2647" /></svg>;

// The pill: what the job needs next, or what is being worked on.
function statusPill() {
  // The issues list, once loaded for this revision, counts what to fix the
  // way its menu heads it.
  const listed = S.issues && S.issues.asked === S.job?.rev && !S.issues.loading && !S.issues.error
    ? (S.issues.issues ?? []).filter((i: any) => !i.accepted && i.severity === 'blocks-post') : null;
  const plan = planning();
  const p = pill(S.job, {offline:S.offline, planning:Boolean(plan), blocking:listed, preview:Boolean(S.preview), draft:S.preview ? draftStatus() : null});
  let text = p.text;
  if (p.tone === 'busy' && plan) text = planText(plan, S.phase?.rev === S.job?.rev ? S.phase : null, (id: string) => S.doc.ops.get(id)?.name);
  S.pill = p;
  return {...p, text};
}

// A preview open: what it is, then Discard and Apply, at the right where
// Shop and Post stand otherwise. Apply waits for every draft's inputs: held,
// it stays in reach and a press opens what holds it.
function PreviewBar() {
  const p = S.preview!;
  const hold = p.applying ? null : applyHold();
  return <div class="previewbar" role="group" aria-label="Preview">
    <span class="previewtag" title={p.labels.join(', ') || undefined}>Preview</span>
    <button class="btn small" disabled={p.applying} onClick={discardPreview}>Discard</button>
    <button class="btn small primary" disabled={p.applying} aria-disabled={hold ? 'true' : undefined} title={hold?.why}
      onClick={() => { if (hold) showHold(hold); else void applyPreview(); }}>{p.applying ? 'Applying…' : 'Apply'}</button>
  </div>;
}

export function TopBar() {
  version.value;
  const job = S.job;
  const p = statusPill();
  const preview = S.preview;
  const back = !preview && !job?.history?.undo && S.swapBack?.from === job?.jobId ? S.swapBack : null;
  return <header class={cx('topbar', preview && 'previewing')}>
    <div class="brand"><Mark /></div>
    <button class="filebtn" onClick={() => toggleMenu('file')} aria-expanded={S.menu === 'file'} title="Open, save or change the part">
      <span>{job?.file?.name ?? 'Chipwise'}</span><Icon name="down" />
    </button>
    <div class="sep" />
    <IconButton icon="undo" label={canUndo() && job?.history?.undo ? `Undo ${job.history.undo}` : back ? `Undo: back to the job on ${back.name}` : 'Undo'} disabled={!canUndo() && !back} onClick={() => void undo()} />
    <IconButton icon="redo" label={canRedo() && job?.history?.redo ? `Redo ${job.history.redo}` : 'Redo'} disabled={!canRedo()} onClick={() => void redo()} />
    {!preview && <IconButton icon="save" label="Save the job (Ctrl+S)" disabled={!job} onClick={() => void saveJob()} />}
    <div class="grow" />
    <button class={cx('pill', p.tone)} onClick={statusClick} aria-live="polite" aria-expanded={S.menu === 'issues'}>
      <i /><span>{p.text}</span>
    </button>
    {rechecking(job) && <span class="recheck"><span class="spinner" />Checking</span>}
    <div class="grow" />
    {preview ? <PreviewBar /> : <>
      <button class="btn quiet" onClick={() => showShop()} title="Machines, tools, materials and posts"><Icon name="shop" />Shop</button>
      <button class={cx('btn', p.post ? 'primary' : '')} disabled={!job} onClick={() => toggleMenu('post')} aria-expanded={S.menu === 'post'}><Icon name="post" />Post</button>
    </>}
  </header>;
}
