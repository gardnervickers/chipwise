// Transport and wire formats for design-spec §8. All endpoint paths live here.
const base = new URL(document.querySelector('meta[name="chipwise-api"]')?.content || location.origin);
const url = (path) => new URL(path, base).href;
const jobPath = (id, tail = '') => `/api/jobs/${encodeURIComponent(id)}${tail}`;
const opPath = (id, op) => jobPath(id, `/ops/${encodeURIComponent(op)}`);
const recordEvents = (path, events) => fetch(url(path),{
  method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(events),keepalive:true,
});
function withSetup(path, setup, rev) {
  const query = new URLSearchParams();
  if (setup != null) query.set('setup',setup);
  if (rev != null) query.set('rev',rev);
  return query.size ? path + (path.includes('?') ? '&' : '?') + query : path;
}
const revisions = new Map();

export class ApiError extends Error {
  constructor(message, status = 0, details) {
    super(message);
    this.status = status;
    this.details = details;
  }
}

async function request(path, { method = 'GET', body, format = 'json', signal, rev } = {}) {
  const multipart = body instanceof FormData;
  const headers = {};
  if (body !== undefined && !multipart) headers['Content-Type'] = 'application/json';
  const jobId = path.match(/^\/api\/jobs\/([^/]+)/)?.[1] || body?.jobId;
  if (method !== 'GET' && jobId) {
    const expected = rev ?? revisions.get(decodeURIComponent(jobId));
    if (expected != null) headers['If-Match'] = String(expected);
    // An edit is answered before its plan, so the next edit can replace that plan.
    headers.Prefer = 'respond-async';
  }
  let response;
  try {
    response = await fetch(url(path), {
      method, signal, cache: 'no-store',
      headers,
      body: body === undefined || multipart ? body : JSON.stringify(body),
    });
  } catch (error) {
    if (error.name === 'AbortError') throw error;
    throw new ApiError(`Server not reachable at ${base.host}`);
  }
  if (!response.ok) {
    const text = await response.text();
    let message = text;
    let details;
    try {
      const payload = JSON.parse(text);
      message = payload.message || payload.error?.message || payload.error || text;
      details = payload.details;
    } catch { /* Keep a plain-text server error. */ }
    throw new ApiError(message || response.statusText, response.status, details);
  }
  if (response.status === 204) return undefined;
  if (format === 'json' && response.status === 202) {
    const text = await response.text();
    return text ? JSON.parse(text) : undefined;
  }
  return response[format]();
}

export function readToolpaths({ ops }) {
  return ops.map(({ id, segments, kinds, lineMap, motions, toolAxis }) => {
    const bytes = Uint8Array.from(atob(segments), (character) => character.charCodeAt(0));
    const view = new DataView(bytes.buffer);
    const moves = [];
    for (let offset = 0; offset + 24 <= bytes.length; offset += 24) {
      const xyz = Array.from({ length: 6 }, (_, axis) => view.getFloat32(offset + axis * 4, true));
      const index = moves.length;
      moves.push({ op: id, from: xyz.slice(0, 3), xyz: xyz.slice(3), kind: kinds[index], line: lineMap[index] });
    }
    let start = 0;
    const playback = motions?.map((motion) => {
      const first = moves[start];
      start += motion.segments;
      return { ...first, ...motion, xyz:moves[start-1].xyz };
    });
    return { id, moves, motions:playback, toolAxis };
  });
}

export const api = {
  setRevision(id, rev) { if (id && rev != null) revisions.set(id,rev); },
  create(input, signal, saved) {
    if (!input) return request('/api/jobs', { method:'POST', body:{ saved }, signal });
    if (typeof input === 'string') return request('/api/jobs', { method:'POST', body:{ sample:input }, signal });
    const form = new FormData();
    form.append('file', input);
    if (saved) form.append('saved', JSON.stringify(saved));
    return request('/api/jobs', { method:'POST', body:form, signal });
  },
  events(id, progress) { return new EventSource(url(progress || jobPath(id, '/events'))); },
  recordEvents: (id, events) => recordEvents(jobPath(id,'/events'),events),
  labEventLog: () => request('/api/event-log'),
  recordLabEvents: (session, events) => recordEvents('/api/lab/events/' + encodeURIComponent(session),events),
  job: (id) => request(jobPath(id)),
  mesh: (id, what, setup, signal, rev) => request(withSetup(jobPath(id, `/mesh?what=${what}`),setup,rev), {format:'arrayBuffer',signal}),
  simulationUrl(id, rev, setup, resolution) {
    const query = new URLSearchParams({rev,setup,resolution});
    return url(jobPath(id, `/sim?${query}`));
  },
  features: (id, setup, signal, rev) => request(withSetup(jobPath(id, '/features'),setup,rev), {signal}),
  async paths(id, ops, signal, setup, rev) {
    return readToolpaths(await request(withSetup(jobPath(id, `/toolpaths?ops=${ops.join(',')}`),setup,rev), {signal}));
  },
  settings: (id, body) => request(jobPath(id, '/settings'), { method:'PATCH', body }),
  saveTool: (id, tool, body) => request(jobPath(id, `/tools/${encodeURIComponent(tool)}`), { method:'PUT', body }),
  fixtures: (id, body) => request(jobPath(id, '/fixtures'), { method:'PUT', body }),
  addOp: (id, body) => request(jobPath(id, '/ops'), { method:'POST', body }),
  bulkFeeds: (id, body) => request(jobPath(id, '/ops/bulk-feeds'), { method:'PATCH', body }),
  axisPreview: (id, op, body, rev) => request(opPath(id, op) + '/axis-preview', { method:'POST', body, rev }),
  editOp: (id, op, body) => request(opPath(id, op), { method:'PATCH', body }),
  duplicate: (id, op) => request(`${opPath(id, op)}/duplicate`, { method:'POST', body:{} }),
  deleteOp: (id, op) => request(opPath(id, op), { method:'DELETE' }),
  reorder: (id, body) => request(jobPath(id, '/ops/reorder'), { method:'POST', body }),
  suggest: (id, body) => request(jobPath(id, '/suggest'), { method:'POST', body }),
  addSetup: (id, body) => request(jobPath(id, '/setups'), { method:'POST', body }),
  verify: (id) => request(jobPath(id, '/verify'), { method:'POST', body:{} }),
  verification: (id) => request(jobPath(id, '/verify')),
  accept: (id, problem) => request(jobPath(id, `/verify/problems/${encodeURIComponent(problem)}/accept`), { method:'POST', body:{} }),
  posts: () => request('/api/posts'),
  post: (id, body) => request(jobPath(id, '/post'), { method:'POST', body }),
  program: (file) => request(file.url, { format:'text' }),
  summary: (id) => request(jobPath(id, '/summary.txt'), { format:'text' }),
  setupSheet(id, ext, download = false, post) {
    const query = new URLSearchParams();
    if (download) query.set('download','1');
    if (post) query.set('post',post);
    return url(jobPath(id, `/setup-sheet.${ext}?${query}`));
  },
  sheetData: (id, post) => request(jobPath(id, `/setup-sheet.json?post=${encodeURIComponent(post)}`)),
  save: (id) => request(jobPath(id, '/file'), { format:'text' }),
  library: (name) => request(`/api/${name}`),
  history: (id, action) => request(`/api/${action}`, { method:'POST', body:{ jobId:id } }),
};
