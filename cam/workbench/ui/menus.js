// Menus that drop from the top strip: posting and file actions.
import { h } from '../format.js';

export function postMenu({manifest, job, result, busy, error}) {
  const posts = manifest.library('posts');
  const ready = job.readiness?.state === 'ready';
  let out = `<h3>Post G-code</h3>
    <div class="fld"><label for="post-choice">Post</label><select id="post-choice" data-menu="post">${posts.map((p) =>
      `<option value="${h(p.id)}" ${p.id === job.settings.post ? 'selected' : ''}>${h(p.name)}</option>`).join('')}</select></div>`;
  if (!ready) {
    const first = job.readiness?.blockers?.[0]?.text;
    out += `<p class="note warn">${h(first ?? (job.planning ? 'Still planning.' : 'Not ready to post yet.'))}</p>`;
  }
  const posted = result?.rev === job.rev ? result : null;
  const eligible = posted && posted.export?.eligible !== false;
  out += `<p class="row"><button class="btn primary" data-menu="run-post" ${busy || job.programEmpty ? 'disabled' : ''}
      title="Posts every setup and downloads the programs and the setup sheet">${busy ? 'Posting…' : posted ? 'Post again' : 'Post and download'}</button>
    ${posted ? '' : `<a class="link" href="${h(sheetUrl(job))}" target="_blank" rel="noopener" title="A draft until you post">Preview setup sheet</a>`}
    <button class="link" data-menu="save" title="Download this job to open again later">Save job</button></p>`;
  if (error) out += `<p class="note bad">${h(error)}</p>`;
  if (posted) {
    const files = downloads(job, posted);
    out += `<div class="stack">${files.map((f) => `<div class="kv"><span>${h(f.name)}</span>
      ${eligible ? `<span>${f.open ? `<a class="link" href="${h(f.open)}" target="_blank" rel="noopener">Open</a> · ` : ''}<a class="link" href="${h(f.url)}" download="${h(f.name)}">Download</a></span>` : '<span class="note">held</span>'}</div>`).join('')}</div>`;
    if (eligible && posted.downloaded) out += `<p class="note">Downloaded ${files.length} files. The links download them again.</p>`;
    if (!eligible) out += `<p class="note warn">${h(posted.export?.reason ?? 'Verification has open findings. Review them before downloading.')}</p>`;
  }
  return out;
}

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

// Everything open on the job, worst first. Rows select what they are about.
export function issuesMenu({issues, loading, state}) {
  const tone = {'blocks-post':'bad', warn:'warn', info:''};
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
  const blocking = open.some((i) => i.severity === 'blocks-post');
  return `<h3>${open.length} open issue${open.length === 1 ? '' : 's'}</h3>${blocking ? '' : post}<div class="issues">${list.map((i, k) =>
    `<div class="issue ${tone[i.severity] ?? ''}${i.accepted ? ' accepted' : ''}">
      <button class="row" data-menu="issue" data-index="${k}"><i></i><span>${h(i.text)}</span></button>
      ${i.acceptable ? `<button class="link" data-menu="accept" data-index="${k}" title="Mark it reviewed. It stays in the setup sheet.">Accept</button>` : i.accepted ? '<span class="note">accepted</span>' : ''}</div>`).join('')}</div>`;
}
