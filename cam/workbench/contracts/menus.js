// Menus that drop from the top strip: posting and file actions.

// A program number as posts take it: O and up to five digits, or digits.
export function programNumberProblem(text) {
  return /^O?\d{1,5}$/i.test(String(text).trim()) && Number(String(text).trim().replace(/^O/i, '')) > 0 ? '' : 'Use a number from 1 to 99999, with or without the O.';
}

// One line on where posting stands, so the panel never says two things:
// posted (and what the part still lacks), held and why, or not posted yet
// and why. Null when there is nothing to add.
export function postStatus(job, posted) {
  const r = job.readiness ?? {};
  const lacks = (r.unfinished ?? []).join(', ');
  // Material left is said, and holds nothing: it may be meant.
  const left = r.stockLeft?.count > 0 ? r.stockLeft.text : null;
  if (posted) {
    // Posted while the check of this plan is still running: not held, only
    // not checked yet.
    if (posted.export?.state === 'checking') return {tone:'', text:'Posted. The toolpaths are still being checked; the setup sheet says what was checked.'};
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
    return {tone:'', text:left ? `Posted. ${left}.` : 'Posted.'};
  }
  if (job.planning) return {tone:'warn', text:'Still planning.'};
  if (r.state === 'blocked') return {tone:'bad', text:`Fix before posting: ${r.blockers?.[0]?.text ?? 'see the findings.'}`};
  if (r.state === 'checking') return {tone:'', text:'Still checking the toolpaths. You can post now; the setup sheet says what was checked.'};
  if (r.state === 'incomplete') return {tone:'warn', text:`Ready to post, but the part won't be finished${lacks ? `: ${lacks}` : ''}.`};
  if (r.warnings > 0) return {tone:'warn', text:`Can post with ${plural(r.warnings, 'warning')}.`, warned:r.warnings};
  return left ? {tone:'', text:`Ready to post. ${left}.`} : null;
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
