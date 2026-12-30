// The top bar: the file (which opens the file menu), the job's status, and
// the commands that act on the whole job.
import { pill, rechecking } from '../../contracts/status.js';
import { planText } from '../../contracts/progress.js';
import { S, redraw, version, viewport } from '../app/state.ts';
import { canRedo, canUndo, redo, saveJob, undo } from '../app/session.ts';
import { draftStatus } from '../app/construct.ts';
import { pauseForEdit, planning } from '../app/plan.ts';
import { statusClick, toggleMenu } from '../app/select.ts';
import { showShop } from '../app/shop.ts';
import { closeInspection } from '../app/stockInspection.ts';
import { Icon, IconButton, cx } from './kit.tsx';

export const Mark = () => <svg viewBox="0 0 32 32" fill="currentColor" aria-hidden="true"><path d="M1 16 10 2h9L10 16l9 14h-9zM14 16l9-14h8l-9 14 9 14h-8z" /></svg>;

// The pill: what the job needs next, or what is being worked on.
function statusPill() {
  // The issues list, once loaded for this revision, counts what to fix the
  // way its menu heads it.
  const listed = S.issues && S.issues.asked === S.job?.rev && !S.issues.loading && !S.issues.error
    ? (S.issues.issues ?? []).filter((i: any) => !i.accepted && i.severity === 'blocks-post') : null;
  const plan = planning();
  const p = pill(S.job, {offline:S.offline, planning:Boolean(plan || S.edits.size), blocking:listed, preview:Boolean(S.preview), draft:S.preview ? draftStatus() : null});
  let text = p.text;
  const stockUnresolved = listed && S.issues.issues?.some((i: any) => i.code === 'replay.stock_uncertain' && i.status === 'unresolved');
  if (stockUnresolved && p.post && p.tone === '') text = 'Stock clearance unresolved';
  if (p.tone === 'busy' && S.edits.size) text = 'Updating…';
  else if (p.tone === 'busy' && plan) text = planText(plan, S.phase?.rev === S.job?.rev ? S.phase : null, (id: string) => S.doc.ops.get(id)?.name);
  S.pill = p;
  return {...p, text};
}

// A preview open, Shop and Post give way to its Discard and Apply, at the
// foot of the properties pane (PreviewFoot.tsx).
export function TopBar() {
  version.value;
  const job = S.job;
  const p = statusPill();
  const preview = S.preview;
  const back = !preview && !job?.history?.undo && S.swapBack?.from === job?.jobId ? S.swapBack : null;
  const modelOnly = Boolean(viewport?.modelOnly);
  const display = (model: boolean) => {
    if (model) {
      pauseForEdit();
      if (S.inspection) closeInspection();
    }
    if (viewport.setModelOnly(model)) redraw();
  };
  return <header class={cx('topbar', preview && 'previewing')}>
    <div class="brand"><Mark /><span>Chipwise</span></div>
    <button class="filebtn" onClick={() => toggleMenu('file')} aria-expanded={S.menu === 'file'} title="Open, save or change the part">
      <span>{job?.file?.name ?? 'File'}</span><Icon name="down" />
    </button>
    <div class="sep" />
    <IconButton icon="undo" label={canUndo() && job?.history?.undo ? `Undo ${job.history.undo}` : back ? `Undo: back to the job on ${back.name}` : 'Undo'} disabled={!canUndo() && !back} onClick={() => void undo()} />
    <IconButton icon="redo" label={canRedo() && job?.history?.redo ? `Redo ${job.history.redo}` : 'Redo'} disabled={!canRedo()} onClick={() => void redo()} />
    {!preview && <IconButton icon="save" label="Save the job (Ctrl+S)" disabled={!job} onClick={() => void saveJob()} />}
    <div class="grow" />
    {job && <div class="seg view-mode" role="group" aria-label="Viewport mode">
      <button aria-label="Model" title="Show the model" aria-pressed={modelOnly} onClick={() => display(true)}><Icon name="cube" /><span>Model</span></button>
      <button aria-label="Simulate" title="Show the simulation" aria-pressed={!modelOnly} onClick={() => display(false)}><Icon name="play" /><span>Simulate</span></button>
    </div>}
    <button class={cx('pill', p.tone)} onClick={statusClick} aria-live="polite" aria-expanded={S.menu === 'issues'}>
      <i /><span>{p.text}</span>
    </button>
    {rechecking(job) && <span class="recheck"><span class="spinner" />Checking</span>}
    <div class="grow" />
    {!preview && <>
      <button class="btn quiet" onClick={() => showShop()} title="Machines, tools, materials and posts"><Icon name="shop" />Shop</button>
      <button class={cx('btn', p.post ? 'primary' : '')} disabled={!job} onClick={() => toggleMenu('post')} aria-expanded={S.menu === 'post'}><Icon name="post" />Post</button>
    </>}
  </header>;
}
