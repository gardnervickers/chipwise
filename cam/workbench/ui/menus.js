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
  out += `<p class="row"><button class="btn primary" data-menu="run-post" ${busy || job.programEmpty ? 'disabled' : ''}>${busy ? 'Posting…' : 'Post'}</button>
    <a class="link" href="${h(sheetUrl(job))}" target="_blank" rel="noopener">Setup sheet</a>
    <button class="link" data-menu="save">Save job</button></p>`;
  if (error) out += `<p class="note bad">${h(error)}</p>`;
  if (result?.rev === job.rev) {
    const eligible = result.export?.eligible !== false;
    out += `<div class="stack">${(result.files ?? []).map((f) => `<div class="kv"><span>${h(f.name)}</span>
      ${eligible ? `<a class="link" href="${h(f.url)}" download="${h(f.name)}">Download</a>` : '<span class="note">held</span>'}</div>`).join('')}</div>`;
    if (!eligible) out += `<p class="note warn">${h(result.export?.reason ?? 'Verification has open findings. Review them before downloading.')}</p>`;
  }
  return out;
}

let sheet = () => '#';
export function setSheetUrl(fn) { sheet = fn; }
const sheetUrl = (job) => sheet(job);

// Everything open on the job, worst first. Rows select what they are about.
export function issuesMenu({issues, loading}) {
  const tone = {'blocks-post':'bad', warn:'warn', info:''};
  if (loading && !issues) return '<h3>Issues</h3><p class="note">Loading…</p>';
  const list = issues ?? [];
  const post = '<p class="row"><button class="btn primary" data-menu="to-post">Post G-code</button></p>';
  if (!list.length) return `<h3>Issues</h3><p class="note">Nothing open. The job is clear to post.</p>${post}`;
  const open = list.filter((i) => !i.accepted);
  const blocking = open.some((i) => i.severity === 'blocks-post');
  return `<h3>${open.length} open issue${open.length === 1 ? '' : 's'}</h3>${blocking ? '' : post}<div class="issues">${list.map((i, k) =>
    `<div class="issue ${tone[i.severity] ?? ''}${i.accepted ? ' accepted' : ''}">
      <button class="row" data-menu="issue" data-index="${k}"><i></i><span>${h(i.text)}</span></button>
      ${i.acceptable ? `<button class="link" data-menu="accept" data-index="${k}" title="Mark it reviewed. It stays in the setup sheet.">Accept</button>` : i.accepted ? '<span class="note">accepted</span>' : ''}</div>`).join('')}</div>`;
}
