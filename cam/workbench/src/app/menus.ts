// What the top bar's menus do: posting (the program number and comment
// kept per job), the issue actions, and the toolpath right-click menu.
import { api } from '../api.ts';
import { downloads as sheetDownloads, programNumberProblem, setSheetUrl } from '../../contracts/menus.js';
import { S, redraw } from './state.ts';
import { download, enqueue } from './session.ts';
import { closeMenu, openMenu, showIssue } from './select.ts';
import { opAct } from './edits.ts';

// ---------- the post ----------

// The job's program number, kept for the job between posts, so two jobs
// need not both post as O1001.
const PROGRAM_KEY = 'chipwise.wb.program.';
const COMMENT_KEY = 'chipwise.wb.comment.';

function read(key: string) {
  try { return localStorage.getItem(key + S.jobId); } catch { return null; }
}
function write(key: string, value: string) {
  try { localStorage.setItem(key + S.jobId, value); } catch { /* storage unavailable */ }
}

export function programNumber(): string { return read(PROGRAM_KEY) || 'O1001'; }
export function programComment(): string { return read(COMMENT_KEY) ?? ''; }

// Typed text is kept only once it is a number posts take; until then the
// box shows what was typed and says what is wrong.
export function setProgramNumber(text: string) {
  const value = text.trim().toUpperCase();
  S.programError = programNumberProblem(value);
  if (!S.programError) write(PROGRAM_KEY, value);
  redraw();
}

export function setProgramComment(text: string) { write(COMMENT_KEY, text); }

export function setPost(id: string) {
  if (id !== S.job?.settings?.post) void enqueue('Change post', (jobId) => api.settings(jobId, {post:id}));
}

// The setup sheet: a draft until posted, then the sheet of exactly that post.
setSheetUrl((job: any, params: any) => api.sheetUrl(job.jobId, 'html', params));
export const sheetUrl = (params: Record<string, unknown> = {}) => api.sheetUrl(S.jobId!, 'html', params);

// What a post hands over: each program, then the setup sheet as a file
// (and to open as a page).
export const downloads = (posted: any): {name: string, url: string, open?: string}[] => sheetDownloads(S.job, posted);

// The programs a post will write, one for each setup with toolpaths: the
// server names them <part>-setup<n> and numbers them up from the program
// number, counting every setup of the job.
export function plannedPrograms(): {setup: any, name: string, number: string, ops: number}[] {
  const job = S.job;
  if (!job) return [];
  const post = S.manifest?.library('posts').find((p: any) => p.id === job.settings?.post);
  const ext = String(post?.ext ?? '.ngc').replace(/^\./, '');
  const stem = (job.file?.name ?? 'job').replace(/\.(step|stp)$/i, '').replace(/[^A-Za-z0-9_-]/g, '-');
  const typed = programNumber();
  const base = Number(typed.replace(/^O/i, '')) || 1001;
  return job.setups.map((setup: any, i: number) => {
    const ops = (setup.ops ?? []).filter((o: any) => o.enabled !== false).length;
    return {setup, ops, name:`${stem}-setup${i + 1}.${ext}`, number:`O${base + i}`};
  }).filter((p: any) => p.ops > 0);
}

export async function runPost() {
  if (S.programError) { document.getElementById('post-program')?.focus(); return; }
  const job = S.job;
  if (!job || S.post?.busy) return;
  S.post = {busy:true};
  redraw();
  try {
    // No post options: the server posts with the job's own, the ones the
    // replay checked, so the post never refuses or holds what the job's
    // readiness called postable.
    const result = await api.post(job.jobId, {programNumber:programNumber(), comment:programComment() || null,
      fileName:job.file.name.replace(/\.(step|stp)$/i, ''), split:'perSetup', post:job.settings.post});
    S.post = {result};
    if (result?.export?.eligible !== false) { download(downloads(result)); result.downloaded = true; }
  } catch (error: any) {
    S.post = {error:error.message};
  }
  redraw();
}

// A held program's "held" goes to what holds it: one held file's, or the
// first of the post's.
export function showHeld(index: number | null = null) {
  const exp = S.post?.result?.export;
  const issue = index != null ? exp?.held?.[index]?.heldBy : exp?.heldBy?.[0];
  if (issue) showIssue(issue);
}

export const toIssues = () => openMenu('issues');
export const toPost = () => openMenu('post');

// ---------- issues ----------

export function showItem(issue: any, item: any) {
  showIssue({...issue, target:{...issue.target, ...item.target}, at:item.at ?? null}, item);
}

// A fix either applies the server's command batch (undo reverts it) or
// opens the setting it names.
export function applyFix(issue: any, fix: any) {
  if (fix.commands) { closeMenu(); void enqueue(fix.label, (id) => api.commands(id, fix.commands)); return; }
  showIssue(issue);
  if (fix.field) setTimeout(() => (document.querySelector(`.right [id$="-${CSS.escape(fix.field)}"]`) as HTMLElement | null)?.focus(), 60);
}

export function accept(key: string | number) {
  void enqueue('Accept finding', (id) => api.accept(id, String(key)));
}

// ---------- the toolpath right-click menu ----------

export function closeCtx() { if (S.ctxMenu) { S.ctxMenu = null; redraw(); } }

export function ctxAct(name: string) {
  const op = S.ctxMenu?.op;
  S.ctxMenu = null;
  redraw();
  if (op) opAct(name, op);
}

// ---------- presses outside an open menu ----------

// A press on another control while a menu is open only closes the menu, so
// a menu that shrank never hands its click to what lay under it. The top
// bar's own buttons still act, and the view stays live under the menu.
export function pressOutside(e: PointerEvent) {
  const t = e.target as HTMLElement;
  if (S.ctxMenu && !t.closest('.ctx')) closeCtx();
  if (!S.menu || e.button !== 0) return;
  // The buttons that open menus toggle them themselves.
  if (t.closest('.menu, .topbar [aria-expanded], #gl, .toast') ||
      S.menu === 'display' && t.closest('.layers')) return;
  if (t.closest('.topbar') || !t.closest('button, input, select, label, a, [role="button"]')) { closeMenu(); return; }
  e.preventDefault();
  e.stopPropagation();
  closeMenu();
  const swallow = (c: Event) => { c.preventDefault(); c.stopPropagation(); };
  addEventListener('click', swallow, {capture:true, once:true});
  setTimeout(() => removeEventListener('click', swallow, {capture:true}), 600);
}

// ---------- the issues list ----------

// Everything open on the job, worst first. Only what blocks posting is
// prominent; things worth a look follow, and notes stay folded. Inside each
// section issues are grouped by setup.
export const SECTIONS = [
  {severity:'blocks-post', tone:'bad', title:'Fix before posting', folded:false},
  {severity:'warn', tone:'warn', title:'Worth a look', folded:false},
  {severity:'unresolved', tone:'warn', title:'Unresolved checks', folded:false},
  {severity:'info', tone:'info', title:'Notes', folded:true},
];

const sectionOf = (i: any) => SECTIONS.find((s) => s.severity ===
  (i.status === 'unresolved' && i.severity === 'info' ? i.status : i.severity)) ?? SECTIONS.at(-1)!;
export const toneOf = (issue: any) => sectionOf(issue).tone;

export function issueSections(list: any[]) {
  return SECTIONS.map((sec) => {
    const issues = list.filter((i) => sectionOf(i) === sec);
    const groups: {setup: any, issues: any[]}[] = [];
    for (const i of issues) {
      const id = i.setup?.id ?? '';
      let g = groups.find((x) => (x.setup?.id ?? '') === id);
      if (!g) groups.push(g = {setup:i.setup ?? null, issues:[]});
      g.issues.push(i);
    }
    return {...sec, count:issues.length, groups};
  }).filter((s) => s.count);
}

// The list's head. Warnings never hold the post, but the head never reads
// as if nothing stood: it says what the post goes past, toolpaths left out
// first. The empty list only says "clear" when the server says the job is
// ready. A preview is never posted: its head says what is open, never that
// the job can post.
export function issuesHead(list: any[], state: string | undefined, preview = false): {ready: boolean, blocking: number, text: string} {
  if (!list.length) {
    const ready = !state || state === 'ready';
    return {ready, blocking:0, text:ready ? preview ? 'Nothing open.' : 'Nothing open. The job is clear to post.'
      : state === 'checking' || state === 'working' ? 'Nothing found so far. Still checking the job.'
      : 'Nothing listed here, but the job is not ready to post yet.'};
  }
  const open = list.filter((i) => !i.accepted);
  const blocking = open.filter((i) => i.severity === 'blocks-post').length;
  const warned = open.filter((i) => i.severity === 'warn').length;
  const leftOut = open.filter((i) => i.severity === 'warn' && i.kind === 'leftOut').length;
  const out = `${leftOut === 1 ? '1 toolpath is' : `${leftOut} toolpaths are`} not in the program`;
  const warnings = `${warned} ${warned === 1 ? 'warning' : 'warnings'}`;
  const text = blocking ? `${blocking} to fix before posting`
    : leftOut ? preview ? out : `Can post, but ${out}`
    : warned ? preview ? warnings : `Can post with ${warnings}`
    : open.some(i => i.status === 'unresolved') ? 'Verification has unresolved checks'
    : preview ? 'Nothing to fix' : 'Nothing blocks posting';
  return {ready:!blocking, blocking, text};
}

// How long ago a job was edited.
export function ago(ms: number) {
  const min = Math.round((Date.now() - ms) / 60000);
  if (min < 1) return 'just now';
  if (min < 60) return `${min} min ago`;
  const hr = Math.round(min / 60);
  if (hr < 24) return `${hr} h ago`;
  return new Date(ms).toLocaleDateString();
}
