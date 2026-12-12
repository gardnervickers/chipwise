// The start screen: drop a STEP file or a saved job, a sample, or a recent
// job. With a job open it is a card over the dimmed workbench.
import '../styles/menus.css';
import { useRef, useState } from 'preact/hooks';
import { S, SAMPLES, startSig, version } from '../app/state.ts';
import { attach, compareModel, create, hideStart, showStart } from '../app/session.ts';
import { ago } from '../app/menus.ts';
import { Mark } from './TopBar.tsx';
import { Icon, IconButton, cx } from './kit.tsx';

export function Start() {
  version.value;
  const st = startSig.value;
  const [over, setOver] = useState(false);
  const pick = useRef<HTMLInputElement>(null);
  const model = useRef<HTMLInputElement>(null);
  if (!st.open) return null;
  const job = S.job;
  const name = job?.file?.name;
  const busy = st.progress;
  const chosen = (input: HTMLInputElement, then: (f: File) => void) => {
    const f = input.files?.[0];
    // Cleared, so the same file can be chosen again.
    input.value = '';
    if (f) then(f);
  };
  const open = (id: string) => {
    if (id === S.jobId) hideStart();
    else attach(id).catch((error) => showStart(error.message));
  };
  return <div class="start" onClick={(e) => { if (e.target === e.currentTarget && S.job) hideStart(); }}>
    <div class="card" role="dialog" aria-label="Open a part" aria-busy={busy}>
      <div class="shead">
        <Mark />
        <h1>Open a part</h1>
        {job && <IconButton icon="close" label="Back to the job" onClick={hideStart} />}
      </div>
      {/* The workbench takes the drop itself (see App); the zone only shows it. */}
      <div class={cx('drop', over && 'over', busy && 'busy')} role="button" tabIndex={busy ? -1 : 0} aria-disabled={busy}
        onClick={() => !busy && pick.current?.click()} onKeyDown={(e) => { if ((e.key === 'Enter' || e.key === ' ') && !busy) { e.preventDefault(); pick.current?.click(); } }}
        onDragOver={() => setOver(true)} onDragLeave={() => setOver(false)} onDrop={() => setOver(false)}>
        <svg viewBox="0 0 28 28" aria-hidden="true"><path d="M14 4v13M9 12l5 5 5-5M5 19v4h18v-4" /></svg>
        <span>{st.missing ? `Drop ${st.missing.name} here` : 'Drop a .step or a saved job here'}, or <span class="link">choose a file</span></span>
      </div>
      <input ref={pick} type="file" accept={st.missing ? '.step,.stp' : '.step,.stp,.json'} hidden onChange={(e) => chosen(e.currentTarget as HTMLInputElement, (f) => void create(f))} />
      {(busy || st.note) && <div class="sstatus">
        {busy && <div class="progress"><i /></div>}
        {st.note && <p class={cx('note', !busy && 'bad')} role={busy ? 'status' : 'alert'}>{st.note}</p>}
      </div>}
      {st.missing && <div class="sver"><button class="btn" disabled={busy} onClick={() => showStart()}>Cancel saved job</button></div>}
      {name && !st.missing && !job?.readError && <div class="sver">
        <button class="btn" disabled={busy} onClick={() => model.current?.click()} title="Compare a changed model with this job, then move the job onto it">
          <Icon name="file" />New version of {name}</button>
        <input ref={model} type="file" accept=".step,.stp" hidden onChange={(e) => chosen(e.currentTarget as HTMLInputElement, (f) => { hideStart(); void compareModel(f); })} />
      </div>}
      <div class="ssec">
        <div class="label">Samples</div>
        <div class="samples">
          {SAMPLES.map(([id, label]) => <button key={id} class="btn" data-sample={id} disabled={busy} onClick={() => void create(id)}><Icon name="cube" />{label}</button>)}
        </div>
      </div>
      {st.recent.length > 0 && <div class="ssec">
        <div class="label">Recent</div>
        <div class="recent scroll">
          {st.recent.map((j: any) => <button key={j.jobId} class={cx('row', j.jobId === S.jobId && 'on')} disabled={busy} onClick={() => open(j.jobId)}>
            <b>{j.file ?? 'Job'}{j.jobId === S.jobId && <span class="tag info">Open</span>}</b>
            <small>{j.toolpaths} toolpath{j.toolpaths === 1 ? '' : 's'} · {ago(j.edited)}</small>
          </button>)}
        </div>
      </div>}
    </div>
  </div>;
}
