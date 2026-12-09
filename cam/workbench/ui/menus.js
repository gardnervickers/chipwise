// Menus that drop from the top strip: posting and file actions.
import { h } from '../format.js';

// A program number as posts take it: O and up to five digits, or digits.
export function programNumberProblem(text) {
  return /^O?\d{1,5}$/i.test(String(text).trim()) && Number(String(text).trim().replace(/^O/i, '')) > 0 ? '' : 'Use a number from 1 to 99999, with or without the O.';
}

export function postMenu({manifest, job, result, busy, error, program = 'O1001', programError = '', comment = ''}) {
  const posts = manifest.library('posts');
  let out = `<h3>Post G-code</h3>
    <div class="fld"><label for="post-choice">Post</label><select id="post-choice" data-menu="post">${posts.map((p) =>
      `<option value="${h(p.id)}" ${p.id === job.settings.post ? 'selected' : ''}>${h(p.name)}</option>`).join('')}</select></div>
    <div class="fld${programError ? ' invalid' : ''}"><label for="post-program">Program number</label><div class="box"><input type="text" id="post-program"
      data-menu-program value="${h(program)}" inputmode="numeric" autocomplete="off"></div>${programError ? `<div class="msg">${h(programError)}</div>` : ''}</div>
    <div class="fld"><label for="post-comment" title="A line at the top of each program, such as a part number">Comment</label><div class="box"><input type="text"
      id="post-comment" data-menu-comment value="${h(comment)}" maxlength="80" autocomplete="off"></div></div>`;
  const posted = result?.rev === job.rev ? result : null;
  const eligible = posted && posted.export?.eligible !== false;
  const status = postStatus(job, posted);
  // The button sits right under the post choice and the status follows it,
  // so a status that comes or goes never moves the button under a click.
  out += `<p class="row"><button class="btn primary" data-menu="run-post" ${busy || job.programEmpty ? 'disabled' : ''}
      title="Posts every setup and downloads the programs and the setup sheet">${busy ? 'Posting…' : posted ? 'Post again' : 'Post and download'}</button>
    ${posted ? '' : `<a class="link" href="${h(sheetUrl(job))}" target="_blank" rel="noopener" title="A draft until you post">Preview setup sheet</a>`}
    <button class="link" data-menu="save" title="Download this job to open again later">Save job</button></p>`;
  if (status?.held) {
    // What holds the post, in one line that goes to it; the rest are in Issues.
    const more = status.more ? ` <button class="link" data-menu="to-issues">and ${status.more} more</button>` : '';
    out += `<p class="note ${status.tone}" data-post-status>${h(status.lead)}<button class="link" data-menu="held" title="Show it">${h(status.held.text)}</button>${more}</p>`;
  } else if (status?.warned) {
    // The warnings are one click away in Issues, under "Worth a look".
    const [lead, count, rest] = status.text.match(/^(.*?)(\d+ warnings?)(.*)$/).slice(1);
    out += `<p class="note ${status.tone}" data-post-status>${h(lead)}<button class="link" data-menu="to-issues">${h(count)}</button>${h(rest)}</p>`;
  } else if (status) out += `<p class="note ${status.tone}" data-post-status>${h(status.text)}</p>`;
  if (error) out += `<p class="note bad">${h(error)}</p>`;
  if (posted) {
    // A held setup's program is not handed over: its "held" goes to what
    // holds it. With nothing handed over, the setup sheet is held too.
    const held = (posted.export?.held ?? []).map((f, i) => `<div class="kv"><span>${h(f.name)}</span>
      <button class="link" data-menu="held" data-held="${i}" title="Show what holds it">held</button></div>`);
    const files = eligible ? downloads(job, posted) : [];
    out += `<div class="stack">${files.map((f) => `<div class="kv"><span>${h(f.name)}</span>
      <span>${f.open ? `<a class="link" href="${h(f.open)}" target="_blank" rel="noopener">Open</a> · ` : ''}<a class="link" href="${h(f.url)}" download="${h(f.name)}">Download</a></span></div>`).join('')}${held.join('')}</div>`;
    if (eligible && posted.downloaded) out += `<p class="note">Downloaded ${files.length} files.</p>`;
  }
  return out;
}

// One line on where posting stands, so the panel never says two things:
// posted (and what the part still lacks), held and why, or not posted yet
// and why. Null when there is nothing to add.
export function postStatus(job, posted) {
  const r = job.readiness ?? {};
  const lacks = (r.unfinished ?? []).join(', ');
  if (posted) {
    if (posted.export?.eligible === false) {
      const [held, ...rest] = posted.export.heldBy ?? [];
      const lead = 'Posted, but held by ';
      if (held) return {tone:'warn', text:`${lead}${held.text}${rest.length ? ` and ${rest.length} more` : ''}`, lead, held, more:rest.length};
      return {tone:'warn', text:`Posted, but held. ${posted.export.blockedReasons?.[0] ?? 'Verification has open findings. Review them before downloading.'}`};
    }
    // Some setups posted, others held back by what is in them.
    const kept = posted.export?.held ?? [];
    if (kept.length) {
      const total = (posted.files?.length ?? 0) + kept.length;
      const lead = `Posted ${posted.files?.length ?? 0} of ${total} setups. Held by `;
      const [held, ...rest] = posted.export.heldBy?.length ? posted.export.heldBy : kept.map((f) => f.heldBy);
      return {tone:'warn', text:`${lead}${held.text}${rest.length ? ` and ${rest.length} more` : ''}`, lead, held, more:rest.length};
    }
    if (r.state === 'incomplete' && lacks) return {tone:'warn', text:`Posted. The part is not finished: ${lacks}.`};
    // The warnings it was posted past are in Issues under "Worth a look".
    const warned = posted.export?.warnings?.length ?? 0;
    if (warned) return {tone:'warn', text:`Posted with ${plural(warned, 'warning')}.`, warned};
    return {tone:'', text:'Posted.'};
  }
  if (job.planning) return {tone:'warn', text:'Still planning.'};
  if (r.state === 'blocked') return {tone:'bad', text:`Fix before posting: ${r.blockers?.[0]?.text ?? 'see the findings.'}`};
  if (r.state === 'checking') return {tone:'', text:'Still checking the toolpaths. You can post now; the setup sheet says what was checked.'};
  if (r.state === 'incomplete') return {tone:'warn', text:`Ready to post, but the part won't be finished${lacks ? `: ${lacks}` : ''}.`};
  if (r.warnings > 0) return {tone:'warn', text:`Can post with ${plural(r.warnings, 'warning')}.`, warned:r.warnings};
  return null;
}

const plural = (n, one) => `${n} ${one}${n === 1 ? '' : 's'}`;

let sheet = () => '#';
export function setSheetUrl(fn) { sheet = fn; }
const sheetUrl = (job, params) => sheet(job, params);

// What a post hands over: each program, then the setup sheet for exactly
// that post as a file (and to open as a page).
export function downloads(job, posted) {
  const base = (job.file?.name ?? 'job').replace(/\.(step|stp)$/i, '');
  const files = (posted.files ?? []).map((f) => ({name:f.name, url:f.url}));
  const key = posted.postKey ? {post:posted.postKey} : {};
  files.push({name:`${base}-setup-sheet.html`, url:sheetUrl(job, {...key, download:1}), open:sheetUrl(job, key)});
  return files;
}

// Everything open on the job, worst first. Only what blocks posting is
// prominent; things worth a look follow, and notes stay folded. Inside each
// section issues are grouped by setup, and each names its toolpath. A row
// selects what it is about; fix buttons apply the server's command batch.
const SECTIONS = [
  {severity:'blocks-post', tone:'bad', title:'Fix before posting'},
  {severity:'warn', tone:'warn', title:'Worth a look'},
  {severity:'info', tone:'', title:'Notes', folded:true},
];

function fixButtons(fixes, at) {
  return (fixes ?? []).map((f, j) =>
    `<button class="btn small${f.commands ? ' fix' : ''}" data-menu="fix" data-index="${at}" data-fix="${j}"
      title="${f.commands ? 'Applies this change. Undo reverts it.' : 'Opens the setting'}">${h(f.label)}</button>`).join('');
}

function issueRow(i, k, all) {
  const tone = SECTIONS.find((s) => s.severity === i.severity)?.tone ?? '';
  const cause = i.causedBy ? all.find((o) => o.id === i.causedBy) : null;
  const where = i.op ? `<span class="where">${h(i.op.name)}</span>` : '';
  const count = (i.count ?? 1) > 1 && !(i.items?.length) ? ` <span class="count">×${i.count}</span>` : '';
  const items = (i.items ?? []).map((it, j) =>
    `<li><button class="link" data-menu="issue-item" data-index="${k}" data-item="${j}">${h(it.text)}</button>${
      (it.fixes ?? []).length ? ` <button class="btn small fix" data-menu="item-fix" data-index="${k}" data-item="${j}">${h(it.fixes[0].label)}</button>` : ''}${
      it.accept != null && !i.acceptable ? ` <button class="link" data-menu="item-accept" data-index="${k}" data-item="${j}" title="Mark it reviewed. It stays in the setup sheet.">Accept</button>` : ''}</li>`).join('');
  const fixes = fixButtons(i.fixes, k);
  const accept = i.acceptable ? `<button class="link" data-menu="accept" data-index="${k}" title="Mark it reviewed. It stays in the setup sheet.">Accept</button>`
    : i.accepted ? '<span class="note">accepted</span>' : '';
  return `<div class="issue ${tone}${i.accepted ? ' accepted' : ''}${cause ? ' caused' : ''}">
    <button class="row" data-menu="issue" data-index="${k}" title="Show it on the part"><i></i><span><b>${h(i.title ?? i.text)}</b>${count}${where}</span></button>
    ${i.detail ? `<p class="why">${h(i.detail)}</p>` : ''}
    ${cause ? `<p class="why cause">Caused by <button class="link" data-menu="issue" data-index="${all.indexOf(cause)}">${h(cause.title)}${cause.op ? ` in ${h(cause.op.name)}` : ''}</button></p>` : ''}
    ${items ? `<details class="items"${i.severity === 'info' ? '' : ' open'}><summary>${i.items.length} ${i.items.length === 1 ? 'item' : 'items'}</summary><ul>${items}</ul></details>` : ''}
    ${fixes || accept ? `<div class="acts">${fixes}${accept}</div>` : ''}
  </div>`;
}

function section(sec, list, all) {
  const rows = list.map((i) => [i, all.indexOf(i)]);
  if (!rows.length) return '';
  let html = '';
  let setup;
  const setups = new Set(rows.map(([i]) => i.setup?.id ?? ''));
  for (const [i, k] of rows) {
    const id = i.setup?.id ?? '';
    if (setups.size > 1 && id !== setup) {
      setup = id;
      html += `<div class="sub">${i.setup ? `Setup · ${h(i.setup.name)}` : 'Whole job'}</div>`;
    }
    html += issueRow(i, k, all);
  }
  const head = `${h(sec.title)} <span class="count">${list.length}</span>`;
  return sec.folded
    ? `<details class="sec ${sec.tone}"><summary>${head}</summary><div class="issues">${html}</div></details>`
    : `<div class="sec ${sec.tone}"><h4>${head}</h4><div class="issues">${html}</div></div>`;
}

export function issuesMenu({issues, loading, state}) {
  if (loading && !issues) return '<h3>Issues</h3><p class="note">Loading…</p>';
  const list = issues ?? [];
  const post = '<p class="row"><button class="btn primary" data-menu="to-post">Post G-code</button></p>';
  // The empty list only says "clear" when the server says the job is ready.
  if (!list.length) {
    const text = !state || state === 'ready' ? 'Nothing open. The job is clear to post.'
      : state === 'checking' || state === 'working' ? 'Nothing found so far. Still checking the job.'
      : 'Nothing listed here, but the job is not ready to post yet.';
    return `<h3>Issues</h3><p class="note">${text}</p>${!state || state === 'ready' ? post : ''}`;
  }
  const open = list.filter((i) => !i.accepted);
  const blocking = open.filter((i) => i.severity === 'blocks-post').length;
  // Warnings never hold the post, but the head never reads as if nothing
  // stood: it says what the post goes past, toolpaths left out first.
  const warned = open.filter((i) => i.severity === 'warn').length;
  const leftOut = open.filter((i) => i.severity === 'warn' && i.kind === 'leftOut').length;
  const lead = blocking ? `${blocking} to fix before posting`
    : leftOut ? `Can post, but ${leftOut === 1 ? '1 toolpath is' : `${leftOut} toolpaths are`} not in the program`
    : warned ? `Can post with ${warned} ${warned === 1 ? 'warning' : 'warnings'}`
    : 'Nothing blocks posting';
  const checking = state === 'checking' || state === 'working' ? '<p class="note">Still checking…</p>' : '';
  return `<h3>${lead}</h3>${checking}${blocking ? '' : post}${SECTIONS.map((sec) =>
    section(sec, list.filter((i) => (SECTIONS.some((s) => s.severity === i.severity) ? i.severity : 'info') === sec.severity), list)).join('')}`;
}
