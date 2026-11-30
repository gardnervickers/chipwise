// Thin client for the chipwise-cam local API (cam/API.md). Same-origin; serve.mjs proxies /api.
const jobPath = (id, tail = '') => `/api/jobs/${encodeURIComponent(id)}${tail}`;
let rev = null;

export class ApiError extends Error {
  constructor(message, status) { super(message); this.status = status; }
}

async function call(path, { method = 'GET', body, as = 'json', expectedRev = method === 'GET' ? null : rev, signal } = {}) {
  const headers = {};
  const form = body instanceof FormData;
  if (body !== undefined && !form) headers['Content-Type'] = 'application/json';
  if (expectedRev != null && path.includes('/api/jobs/')) headers['If-Match'] = `"${expectedRev}"`;
  let response;
  try {
    response = await fetch(path, {
      method, headers, signal, cache: 'no-store',
      body: body === undefined || form ? body : JSON.stringify(body),
    });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw new ApiError('The Chipwise server is not reachable.', 0);
  }
  if (!response.ok) {
    const text = await response.text();
    let message = text;
    try { message = JSON.parse(text).error || text; } catch { /* plain text */ }
    throw new ApiError(message || response.statusText, response.status);
  }
  if (as === 'json') {
    const text = await response.text();
    return text ? JSON.parse(text) : undefined;
  }
  return response[as]();
}

export function decodePaths({ ops }) {
  return ops.map(({ id, segments, kinds, feedMmMin }) => {
    const raw = atob(segments);
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    const segs = new Float32Array(bytes.buffer, 0, Math.floor(bytes.length / 24) * 6);
    const feeds = Array.isArray(feedMmMin) && feedMmMin.length === segs.length / 6 ? feedMmMin : null;
    return { id, segs, kinds, feedMmMin: feeds };
  });
}

/** EventSource replays retained planning history when reconnecting. A verified revision
 * already has its plan and geometry installed. A verification completion can still
 * carry updated results for that same revision. */
export function completedPlanProgress(event, job, verification) {
  if (!verification?.current || event.rev !== job?.rev || event.rev !== verification.rev) return false;
  if (event.type === 'rev') return event.state === 'planning' || event.state === 'ready';
  if (event.type === 'verify') return event.pct < 100;
  return event.type === 'phase';
}

export const api = {
  setRev(value) { if (value != null) rev = value; },
  create(input) {
    rev = null;
    if (typeof input === 'string') return call('/api/jobs', { method: 'POST', body: { sample: input } });
    const form = new FormData();
    form.append('file', input);
    return call('/api/jobs', { method: 'POST', body: form });
  },
  events: (id) => new EventSource(jobPath(id, '/events')),
  job: (id) => call(jobPath(id)),
  mesh: (id, what) => call(jobPath(id, `/mesh?what=${what}`), { as: 'arrayBuffer' }),
  features: (id) => call(jobPath(id, '/features')),
  paths: async (id) => decodePaths(await call(jobPath(id, '/toolpaths'))),
  settings: (id, body) => call(jobPath(id, '/settings'), { method: 'PATCH', body }),
  editOp: (id, op, body, expectedRev) => call(jobPath(id, `/ops/${encodeURIComponent(op)}`), { method: 'PATCH', body, expectedRev }),
  async previewOp(id, op, body, expectedRev, signal) {
    const r = await call(jobPath(id, `/ops/${encodeURIComponent(op)}/preview`), { method: 'POST', body, expectedRev, signal });
    return {...r, paths:decodePaths(r.toolpaths)};
  },
  roughingOptions: (id, op, expectedRev, signal, maxCuttingForceN = null) => call(jobPath(id, `/ops/${encodeURIComponent(op)}/roughing-options`),
    { method: 'POST', body: maxCuttingForceN === null ? {} : { maxCuttingForceN }, expectedRev, signal }),
  roughingProgress: (id, op, expectedRev, signal, maxCuttingForceN) => call(jobPath(id,
    `/ops/${encodeURIComponent(op)}/roughing-options/progress?maxCuttingForceN=${encodeURIComponent(maxCuttingForceN)}`), { expectedRev, signal }),
  deleteOp: (id, op) => call(jobPath(id, `/ops/${encodeURIComponent(op)}`), { method: 'DELETE' }),
  duplicateOp: (id, op) => call(jobPath(id, `/ops/${encodeURIComponent(op)}/duplicate`), { method: 'POST', body: {} }),
  reorder: (id, body) => call(jobPath(id, '/ops/reorder'), { method: 'POST', body }),
  history: (id, action) => call(`/api/${action}`, { method: 'POST', body: { jobId: id } }),
  verification: (id) => call(jobPath(id, '/verify')),
  accept: (id, problem) => call(jobPath(id, `/verify/problems/${problem}/accept`), { method: 'POST', body: {} }),
  post: (id, body) => call(jobPath(id, '/post'), { method: 'POST', body }),
  text: (url) => call(url, { as: 'text' }),
  buffer: (url) => call(url, { as: 'arrayBuffer' }),
  sheetUrl: (id, ext) => jobPath(id, `/setup-sheet.${ext}`),
  library: (name) => call(`/api/${name}`),
};
