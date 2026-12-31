// Menus that drop from the top bar (file, post, issues) and the toolpath
// right-click menu. Each menu is a popover under the button that opened it.
import { stockAfterSpan } from '../app/plan.ts';
import { previousTimes } from '../app/feedback.ts';
import { withPending } from '../app/edits.ts';
import { wrappedEndPicks } from '../app/geometry.ts';
import { openTab, opPickStep } from '../app/inspect.ts';
import { wrappedExtent } from '../lib/geometryEdit.ts';
import { dialAvailable } from '../app/angle.ts';
import { draftOf } from '../app/construct.ts';
import '../styles/menus.css';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { adaptiveCoverage } from '../../contracts/adaptive.js';
import { postStatus } from '../../contracts/menus.js';
import { S, startSig, version } from '../app/state.ts';
import { attach, compareModel, saveJob, showStart } from '../app/session.ts';
import { closeMenu, select, showIssue } from '../app/select.ts';
import { showShop } from '../app/shop.ts';
import { accept, ago, applyFix, closeCtx, ctxAct, downloads, issueSections, issuesHead, plannedPrograms, pressOutside, programComment,
  programNumber, runPost, setPost, setProgramComment, setProgramNumber, sheetUrl, showHeld, showItem, toIssues, toPost, toneOf } from '../app/menus.ts';
import { configFields, Required, ConfigNeeds } from './Config.tsx';
import { Icon, Select, cx } from './kit.tsx';

export function Menus() {
  version.value;
  useEffect(() => {
    addEventListener('pointerdown', pressOutside, true);
    return () => removeEventListener('pointerdown', pressOutside, true);
  }, []);
  return <>
    {S.menu && <Popover name={S.menu} />}
    {S.ctxMenu && <OpMenu />}
  </>;
}

// ---------- the popover ----------

// Placed under the top-bar button that opened it: the file menu from its
// left edge, the issues centred under the pill, the post menu from its
// right edge. Kept inside the window.
function Popover({name}: {name: string}) {
  version.value;
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{left: number, top: number} | null>(null);
  useLayoutEffect(() => {
    const place = () => {
      const anchor = document.querySelector('.topbar [aria-expanded="true"]') as HTMLElement | null;
      const el = ref.current;
      if (!anchor || !el) return;
      const a = anchor.getBoundingClientRect();
      const w = el.offsetWidth;
      const want = name === 'file' ? a.left : name === 'post' ? a.right - w : a.left + a.width / 2 - w / 2;
      const left = Math.round(Math.max(8, Math.min(innerWidth - w - 8, want)));
      const top = Math.round(a.bottom + 6);
      setPos((p) => p?.left === left && p.top === top ? p : {left, top});
    };
    place();
    addEventListener('resize', place);
    return () => removeEventListener('resize', place);
  });
  const body = name === 'file' ? <FileMenu /> : name === 'post' ? <PostMenu /> : name === 'issues' ? <IssuesMenu /> : null;
  if (!body) return null;
  return <div ref={ref} class={cx('menu', 'pop', `pop-${name}`)} role="dialog" aria-label={name === 'file' ? 'File' : name === 'post' ? 'Post G-code' : 'Issues'}
    style={pos ? {left:`${pos.left}px`, top:`${pos.top}px`} : {visibility:'hidden'}}
    onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); closeMenu(); } }}>
    {body}
  </div>;
}

// ---------- file ----------

function FileMenu() {
  version.value;
  const file = useRef<HTMLInputElement>(null);
  const job = S.job;
  const recent = startSig.value.recent.slice(0, 6);
  const open = (id: string) => {
    closeMenu();
    if (id !== S.jobId) attach(id).catch((error) => showStart(error.message));
  };
  return <div class="mlist" role="menu">
    <button role="menuitem" class="mi" onClick={() => { closeMenu(); showStart(); }}><Icon name="open" /><span>Open another part</span></button>
    <button role="menuitem" class="mi" disabled={!job} onClick={() => { closeMenu(); void saveJob(); }}><Icon name="save" /><span>Save the job</span><kbd>Ctrl+S</kbd></button>
    <button role="menuitem" class="mi" disabled={!job} onClick={() => file.current?.click()} title="Compare a changed model with this job, then move the job onto it">
      <Icon name="file" /><span>New version of the model</span></button>
    <input ref={file} type="file" accept=".step,.stp" hidden onChange={(e) => {
      const input = e.currentTarget as HTMLInputElement;
      const f = input.files?.[0];
      // Cleared, so the same file can be chosen again.
      input.value = '';
      if (f) { closeMenu(); void compareModel(f); }
    }} />
    {recent.length > 0 && <>
      <hr />
      <div class="label mlabel">Recent</div>
      {recent.map((j: any) => <button key={j.jobId} role="menuitem" class={cx('mi', 'rec', j.jobId === S.jobId && 'on')} onClick={() => open(j.jobId)}>
        <span class="rt"><b>{j.file ?? 'Job'}</b><small>{j.jobId === S.jobId ? 'Open · ' : ''}{j.toolpaths} toolpath{j.toolpaths === 1 ? '' : 's'} · {ago(j.edited)}</small></span>
      </button>)}
    </>}
    <hr />
    <button role="menuitem" class="mi" onClick={() => { closeMenu(); showShop(); }}><Icon name="shop" /><span>Shop</span></button>
  </div>;
}

// ---------- post ----------

function PostMenu() {
  version.value;
  const [typed, setTyped] = useState(programNumber);
  const job = S.job;
  if (!job) return null;
  const posts = S.manifest?.library('posts') ?? [];
  const {busy, result, error} = S.post ?? {};
  const posted = result?.rev === job.rev ? result : null;
  const eligible = posted && posted.export?.eligible !== false;
  const status = postStatus(job, posted);
  const programs = plannedPrograms();
  const fields = configFields([
    {id:'post-choice', label:'Post processor', value:job.settings?.post, required:true},
    {id:'post-program', label:'Program number', value:typed, required:true},
    {id:'post-comment', label:'Comment'},
  ]);
  const number = fields.get('post-program')!;
  const post = fields.get('post-choice')!;
  const problem = !number.missing && S.programError;
  return <>
    <div class="mhead"><h3>Post G-code</h3></div>
    <div class="sec">
      <ConfigNeeds fields={fields} />
      <div class="fields">
        <div class="fld" data-missing={post.missing || undefined}><label for={post.id}>{post.label}<Required field={post} /></label>
          <Select id={post.id} required={post.required} value={job.settings?.post} choices={posts.map((p: any) => ({value:p.id, label:p.name}))} onPick={setPost} /></div>
        <div class={cx('fld', problem && 'invalid')} data-missing={number.missing || undefined}><label for={number.id}>{number.label}<Required field={number} /></label>
          <input id={number.id} class="input num" required={number.required} value={typed} inputMode="numeric" autocomplete="off" aria-invalid={Boolean(problem)}
            onInput={e => { setTyped(e.currentTarget.value); setProgramNumber(e.currentTarget.value); }} />
          {problem && <div class="msg">{problem}</div>}</div>
        <div class="fld"><label for="post-comment" title="A line at the top of each program, such as a part number">{fields.get('post-comment')!.label}</label>
          <input id="post-comment" class="input" defaultValue={programComment()} maxLength={80} autocomplete="off"
            onInput={(e) => setProgramComment((e.currentTarget as HTMLInputElement).value)} /></div>
      </div>
    </div>
    <div class="sec">
      <div class="label">{posted ? 'Posted' : 'Writes'}</div>
      {posted ? <Posted posted={posted} eligible={Boolean(eligible)} />
        : <div class="files">
          {programs.map((p) => <div class="frow" key={p.name}>
            <Icon name="file" /><span class="fname" title={p.name}>{p.name}</span><span class="fmeta">{p.setup.name} · {p.number}</span>
          </div>)}
          {!programs.length && <p class="note">No toolpaths to post.</p>}
          <div class="frow">
            <Icon name="file" /><span class="fname plain">Setup sheet</span>
            <a class="link fmeta" href={sheetUrl()} target="_blank" rel="noopener" title="A draft until you post">Preview</a>
          </div>
        </div>}
    </div>
    <CoverageReview />
    {(status || error) && <div class="sec tight">
      {status && <PostStatus status={status} />}
      {error && <p class="note bad">{error}</p>}
    </div>}
    <div class="mfoot">
      <button class="btn primary wide" disabled={busy || job.programEmpty} onClick={() => void runPost()}
        title="Posts every setup and downloads the programs and the setup sheet">
        {busy ? <><span class="spinner ink" />Posting…</> : <><Icon name="post" />{posted ? 'Post again' : 'Post'}</>}
      </button>
    </div>
  </>;
}

function CoverageReview() {
  const scopes: {id: string, name: string, text: string}[] = [];
  const incomplete: typeof scopes = [];
  const current = !previousTimes();
  const goTo = (id: string, geometry: boolean) => {
    closeMenu();
    select(id);
    const step = geometry && opPickStep();
    if (step) openTab(step);
  };
  for (const setup of S.job!.setups) for (const raw of setup.ops) {
    const op = withPending(raw);
    if (op.enabled === false) continue;
    const extent = wrappedEndPicks(op, null);
    if (extent?.missing.length) scopes.push({id:op.id, name:op.name, text:wrappedExtent(extent)});
    const coverage = current && adaptiveCoverage(op);
    if (coverage) incomplete.push({id:op.id, name:op.name, text:coverage.title});
  }
  if (!scopes.length && !incomplete.length) return null;
  return <div class="sec">
    {[scopes, incomplete].map((rows) => {
      if (!rows.length) return null;
      const geometry = rows === scopes;
      const title = geometry ? 'Selected geometry' : 'Incomplete cuts';
      return <details key={title} open>
        <summary>{title} · {rows.length}</summary>
        <ul class="coverage-review">{rows.map(({id, name, text}) => <li key={id}>
          <button type="button" class="link" onClick={() => goTo(id, geometry)}>{name}</button>
          <span>{text}</span>
        </li>)}</ul>
      </details>;
    })}
  </div>;
}

// One line on where posting stands: what holds it goes to what holds it,
// and the warnings are one click away in Issues.
function PostStatus({status}: {status: any}) {
  version.value;
  if (status.held) {
    return <p class={cx('note', status.tone)}>{status.lead}<button class="link" onClick={() => showHeld()} title="Show it">{status.held.text}</button>
      {status.more ? <> <button class="link" onClick={toIssues}>and {status.more} more</button></> : null}</p>;
  }
  if (status.warned) {
    const m = String(status.text).match(/^(.*?)(\d+ warnings?)(.*)$/);
    if (m) return <p class={cx('note', status.tone)}>{m[1]}<button class="link" onClick={toIssues}>{m[2]}</button>{m[3]}</p>;
  }
  return <p class={cx('note', status.tone)}>{status.text}</p>;
}

// The files a post handed over, and the setups it held back. With nothing
// handed over, the setup sheet is held too.
function Posted({posted, eligible}: {posted: any, eligible: boolean}) {
  version.value;
  const files = eligible ? downloads(posted) : [];
  const held: any[] = posted.export?.held ?? [];
  return <div class="files">
    {files.map((f) => <div class="frow" key={f.name}>
      <Icon name="file" /><span class="fname" title={f.name}>{f.name}</span>
      <span class="fmeta">{f.open && <><a class="link" href={f.open} target="_blank" rel="noopener">Open</a><i>·</i></>}
        <a class="link" href={f.url} download={f.name}>Download</a></span>
    </div>)}
    {held.map((f, i) => <div class="frow held" key={f.name}>
      <Icon name="warn" /><span class="fname" title={f.name}>{f.name}</span>
      <button class="link fmeta" onClick={() => showHeld(i)} title="Show what holds it">Held</button>
    </div>)}
    {eligible && posted.downloaded && <p class="note">Downloaded {files.length} files.</p>}
  </div>;
}

// ---------- issues ----------

const Sev = ({tone}: {tone: string}) => <svg class={cx('sev', tone)} viewBox="0 0 16 16" aria-hidden="true">
  {tone === 'bad' ? <><circle cx="8" cy="8" r="6.2" /><path d="M5.8 5.8l4.4 4.4M10.2 5.8l-4.4 4.4" /></>
    : tone === 'warn' ? <path d="M8 2.2 14.3 13.3H1.7zM8 6.6v3.2M8 11.6v.01" />
    : <><circle cx="8" cy="8" r="6.2" /><path d="M8 7.3v3.9M8 4.9v.01" /></>}
</svg>;

function IssuesMenu() {
  version.value;
  const state = S.job?.readiness?.state;
  const iss = S.issues;
  if (!iss || (iss.loading && !iss.issues)) {
    return <><div class="mhead"><h3>Issues</h3></div><div class="sec"><div class="progress"><i /></div></div></>;
  }
  const list: any[] = iss.issues ?? [];
  const head = issuesHead(list, state, Boolean(S.preview));
  const checking = state === 'checking' || state === 'working';
  // A preview is applied before anything is posted.
  const postBtn = !S.preview && <button class="btn primary small" onClick={toPost}><Icon name="post" />Post G-code</button>;
  if (!list.length) {
    return <>
      <div class="mhead"><h3>Issues</h3>{head.ready && postBtn}</div>
      <div class="sec"><p class="note">{head.text}</p>{iss.error && <p class="note bad">{iss.error}</p>}</div>
    </>;
  }
  return <>
    <div class="mhead">
      <h3 class={head.blocking ? 'bad' : ''}>{head.text}</h3>
      {!head.blocking && postBtn}
    </div>
    {checking && <div class="sec tight"><p class="note"><span class="spinner" /> Still checking…</p></div>}
    {issueSections(list).map((sec) => <IssueSection key={sec.severity} sec={sec} all={list} />)}
  </>;
}

function IssueSection({sec, all}: {sec: ReturnType<typeof issueSections>[number], all: any[]}) {
  version.value;
  const many = sec.groups.length > 1;
  const body = sec.groups.map((g) => <div key={g.setup?.id ?? ''} class="igroup">
    {many && <div class="isub">{g.setup ? g.setup.name : 'Whole job'}</div>}
    {g.issues.map((i) => <IssueRow key={i.id ?? i.title} issue={i} all={all} setupShown={many} />)}
  </div>);
  const head = <><Sev tone={sec.tone} /><span>{sec.title}</span><span class="count">{sec.count}</span></>;
  return sec.folded
    ? <details class={cx('isec', sec.tone)}><summary class="ishead">{head}</summary>{body}</details>
    : <div class={cx('isec', sec.tone)}><div class="ishead">{head}</div>{body}</div>;
}

function IssueRow({issue: i, all, setupShown}: {issue: any, all: any[], setupShown: boolean}) {
  version.value;
  const tone = toneOf(i);
  const cause = i.causedBy ? all.find((o) => o.id === i.causedBy) : null;
  const where = [i.op?.name, !setupShown && i.setup?.name].filter(Boolean).join(' · ');
  const items: any[] = i.items ?? [];
  const count = (i.count ?? 1) > 1 && !items.length ? i.count : 0;
  const fixes: any[] = i.fixes ?? [];
  return <div class={cx('issue', tone, i.accepted && 'accepted', cause && 'caused')}>
    <Sev tone={tone} />
    <div class="ibody">
      <div class="iline">
        <button class="ititle" onClick={() => showIssue(i)} title="Show it on the part">{i.title ?? i.text}{count ? <span class="count"> ×{count}</span> : null}</button>
        {i.accepted && <span class="tag">Accepted</span>}
        <span class="ihov">
          <button class="btn small quiet" onClick={() => showIssue(i)}><Icon name="target" />Show</button>
          {i.acceptable && <button class="btn small quiet" onClick={() => accept(i.accept)} title="Mark it reviewed. It stays in the setup sheet."><Icon name="check" />Accept</button>}
        </span>
      </div>
      {where && <div class="where">{where}</div>}
      {i.detail && <p class="why">{i.detail}</p>}
      {cause && <p class="why">Caused by <button class="link" onClick={() => showIssue(cause)}>{cause.title}{cause.op ? ` in ${cause.op.name}` : ''}</button></p>}
      {items.length > 0 && <details class="items" open={i.severity !== 'info'}>
        <summary>{items.length} {items.length === 1 ? 'item' : 'items'}</summary>
        <ul>{items.map((it, j) => <li key={j}>
          <span class="itext">{it.text}</span>
          <span class="iacts">
            <button class="link" onClick={() => showItem(i, it)}>Show</button>
            {(it.fixes ?? []).length > 0 && <button class="btn small fix" onClick={() => applyFix(i, it.fixes[0])}>{it.fixes[0].label}</button>}
            {it.accept != null && !i.acceptable && <button class="link" onClick={() => accept(it.accept)} title="Mark it reviewed. It stays in the setup sheet.">Accept</button>}
          </span>
        </li>)}</ul>
      </details>}
      {fixes.length > 0 && <div class="acts">
        {fixes.map((f, j) => <button key={j} class={cx('btn', 'small', f.commands && 'fix')} onClick={() => applyFix(i, f)}
          title={f.commands ? 'Applies this change. Undo reverts it.' : 'Opens the setting'}>{f.label}</button>)}
      </div>}
    </div>
  </div>;
}

// ---------- the toolpath right-click menu ----------

function OpMenu() {
  version.value;
  const m = S.ctxMenu;
  const op = S.doc?.ops.get(m.op);
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{left: number, top: number} | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const left = Math.min(m.x, innerWidth - el.offsetWidth - 8);
    const top = Math.min(m.y, innerHeight - el.offsetHeight - 8);
    if (pos?.left !== left || pos?.top !== top) setPos({left, top});
  });
  useEffect(() => { (ref.current?.querySelector('button') as HTMLElement | null)?.focus(); }, [m.op, m.x, m.y]);
  if (!op) return null;
  // Arrows move between the items, as in a native menu.
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') { e.stopPropagation(); closeCtx(); return; }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    e.preventDefault();
    const items = [...ref.current!.querySelectorAll('button')];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(at + (e.key === 'ArrowDown' ? 1 : items.length - 1)) % items.length]?.focus();
  };
  // A draft switches on with its last input, and is copied once it has them.
  const draft = Boolean(draftOf(op));
  return <div ref={ref} class="ctx" role="menu" aria-label={op.name} onKeyDown={onKey}
    style={pos ? {left:`${pos.left}px`, top:`${pos.top}px`} : {left:`${m.x}px`, top:`${m.y}px`}}>
    {!draft && <button role="menuitem" onClick={() => ctxAct('toggle')}><Icon name="power" />{op.enabled === false ? 'Switch on' : 'Switch off'}</button>}
    {!draft && <button role="menuitem" onClick={() => ctxAct('duplicate')}><Icon name="copy" />Duplicate</button>}
    {dialAvailable(op) && <button role="menuitem" onClick={() => ctxAct('duplicate-angle')}><Icon name="copy" />Duplicate at angle</button>}
    {stockAfterSpan(op.id) && <button role="menuitem" onClick={() => ctxAct('stock-after')}><Icon name="layers" />Stock after toolpath</button>}
    <hr />
    <button role="menuitem" class="danger" onClick={() => ctxAct('delete')}><Icon name="trash" />Delete</button>
  </div>;
}
