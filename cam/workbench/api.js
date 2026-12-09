// Transport. Every route the workbench calls is named here and nowhere else.
const base = new URL(globalThis.document?.querySelector('meta[name="chipwise-api"]')?.content ||
  globalThis.location?.origin || 'http://127.0.0.1/');
export const url = (path) => new URL(path, base).href;
const job = (id, tail = '') => `/api/jobs/${encodeURIComponent(id)}${tail}`;
const op = (id, opId, tail = '') => job(id, `/ops/${encodeURIComponent(opId)}${tail}`);
const query = (path, params) => {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v != null) q.set(k, v);
  return q.size ? `${path}${path.includes('?') ? '&' : '?'}${q}` : path;
};

export class ApiError extends Error {
  constructor(message, status = 0, details) {
    super(message);
    this.status = status;
    this.details = details;
  }
}

const revisions = new Map();

export async function request(path, { method = 'GET', body, format = 'json', signal, rev } = {}) {
  const multipart = body instanceof FormData;
  const headers = {};
  if (body !== undefined && !multipart) headers['Content-Type'] = 'application/json';
  const jobId = path.match(/^\/api\/jobs\/([^/?]+)/)?.[1] || body?.jobId;
  if (method !== 'GET' && jobId) {
    const expected = rev ?? revisions.get(decodeURIComponent(jobId));
    if (expected != null) headers['If-Match'] = String(expected);
    // Edits are answered before their plan, so the next edit can replace that plan.
    headers.Prefer = 'respond-async';
  }
  let response;
  try {
    response = await fetch(url(path), {
      method, signal, cache: 'no-store', headers,
      body: body === undefined || multipart ? body : JSON.stringify(body),
    });
  } catch (error) {
    if (error.name === 'AbortError') throw error;
    throw new ApiError(`The Chipwise server is not reachable at ${base.host}`);
  }
  if (!response.ok) {
    const text = await response.text();
    let message = text, details;
    try {
      const payload = JSON.parse(text);
      message = payload.message || payload.error?.message || payload.error || text;
      details = payload.details;
    } catch { /* plain-text error */ }
    throw new ApiError(message || response.statusText, response.status, details);
  }
  if (response.status === 204) return undefined;
  if (format === 'json') {
    const text = await response.text();
    return text ? JSON.parse(text) : undefined;
  }
  return response[format]();
}

// A toolpath made while its plan is still being made also carries what the
// published toolpath will say of it: its collision notes, and for a refused
// edit, `refused` and its `refusal` with no path.
const BUILT = ['playbackTime', 'time', 'errors', 'refused', 'refusal'];

export function decodeToolpaths({ ops }) {
  return ops.map(({ id, segments, kinds, motions, toolAxis, ...rest }) => {
    const bytes = Uint8Array.from(atob(segments ?? ''), (c) => c.charCodeAt(0));
    const result = Object.fromEntries(BUILT.filter((key) => rest[key] !== undefined).map((key) => [key, rest[key]]));
    return { id, positions: new Float32Array(bytes.buffer, 0, Math.floor(bytes.length / 4)), kinds, motions, toolAxis, result };
  });
}

export const api = {
  setRevision(id, rev) { if (id && rev != null) revisions.set(id, rev); },
  create(input, saved) {
    if (typeof input === 'string') return request('/api/jobs', { method: 'POST', body: { sample: input } });
    if (!input) return request('/api/jobs', { method: 'POST', body: { saved } });
    const form = new FormData();
    form.append('file', input);
    if (saved) form.append('saved', JSON.stringify(saved));
    return request('/api/jobs', { method: 'POST', body: form });
  },
  events: (id) => new EventSource(url(job(id, '/events'))),
  // A page that has the job on screen says so, so the server plans it
  // ahead of saved jobs that other tabs only resumed.
  job: (id) => request(query(job(id), { view: globalThis.document?.visibilityState === 'visible' ? 1 : null })),
  mesh: (id, what, setup, rev, signal) => request(query(job(id, '/mesh'), { what, setup, rev }), { format: 'arrayBuffer', signal }),
  features: (id, setup, rev, signal) => request(query(job(id, '/features'), { setup, rev }), { signal }),
  async toolpaths(id, setup, rev, signal) {
    return decodeToolpaths(await request(query(job(id, '/toolpaths'), { setup, rev }), { signal }));
  },
  // Toolpaths finished so far while a revision is being planned (or one of them).
  async built(id, rev, op, signal) {
    return decodeToolpaths(await request(query(job(id, '/built'), { rev, op }), { signal }));
  },
  simUrl: (id, rev, setup, resolution) => url(query(job(id, '/sim'), { rev, setup, resolution })),
  settings: (id, body) => request(job(id, '/settings'), { method: 'PATCH', body }),
  fixtures: (id, body) => request(job(id, '/fixtures'), { method: 'PUT', body }),
  addOp: (id, body) => request(job(id, '/ops'), { method: 'POST', body }),
  editOp: (id, opId, body) => request(op(id, opId), { method: 'PATCH', body }),
  deleteOp: (id, opId) => request(op(id, opId), { method: 'DELETE' }),
  // Another method of the same command, in place: the id, order and shared settings stay.
  changeMethod: (id, opId, body) => request(op(id, opId, '/method'), { method: 'POST', body }),
  duplicateOp: (id, opId) => request(op(id, opId, '/duplicate'), { method: 'POST', body: {} }),
  suggestIndexes: (id, body) => request(job(id, '/setups/suggest-indexes'), { method: 'POST', body }),
  axisPreview: (id, opId, body) => request(op(id, opId, '/axis-preview'), { method: 'POST', body }),
  splitIndexes: (id, opId, body) => request(op(id, opId, '/split-indexes'), { method: 'POST', body }),
  reorder: (id, body) => request(job(id, '/ops/reorder'), { method: 'POST', body }),
  suggest: (id, body) => request(job(id, '/suggest'), { method: 'POST', body }),
  proposals: (id, body, signal) => request(job(id, '/proposals'), { method: 'POST', body, signal }),
  optionTime: (id, body, signal) => request(job(id, '/proposals/time'), { method: 'POST', body, signal }),
  issues: (id) => request(job(id, '/issues')),
  accept: (id, key) => request(job(id, `/verify/problems/${encodeURIComponent(key)}/accept`), { method: 'POST', body: {} }),
  commands: (id, commands) => request(job(id, '/commands'), { method: 'POST', body: { commands } }),
  addSetup: (id, body) => request(job(id, '/setups'), { method: 'POST', body }),
  editSetup: (id, setup, body) => request(job(id, `/setups/${encodeURIComponent(setup)}`), { method: 'PATCH', body }),
  autoToolpaths: (id, setup, skip = []) => request(job(id, `/setups/${encodeURIComponent(setup)}/auto-toolpaths`), { method: 'POST', body: { keepEdited: true, skip } }),
  suggestedToolpaths: (id, setup) => request(job(id, `/setups/${encodeURIComponent(setup)}/auto-toolpaths/preview`)),
  previewSetup: (id, setup, body) => request(job(id, `/setups/${encodeURIComponent(setup)}/preview`), { method: 'POST', body }),
  deleteSetup: (id, setup, body) => request(job(id, `/setups/${encodeURIComponent(setup)}`), { method: 'DELETE', body }),
  bodies: (id) => request(job(id, '/bodies')),
  pickBodies: (id, body) => request(job(id, '/bodies'), { method: 'PUT', body }),
  // A newer version of the model: what it keeps and loses, and with
  // `apply` the job moved onto it as a new job.
  reimport(id, file, apply) {
    const form = new FormData();
    form.append('file', file);
    if (apply) form.append('apply', 'true');
    return request(job(id, '/model'), { method: 'POST', body: form });
  },
  verify: (id) => request(job(id, '/verify'), { method: 'POST', body: {} }),
  verification: (id) => request(job(id, '/verify')),
  post: (id, body) => request(job(id, '/post'), { method: 'POST', body }),
  sheetUrl: (id, ext, params = {}) => url(query(job(id, `/setup-sheet.${ext}`), params)),
  saveFile: (id) => request(job(id, '/file'), { format: 'text' }),
  restoreFile: (id, body) => request(job(id, '/file'), { method: 'PUT', body }),
  history: (id, action) => request(`/api/${action}`, { method: 'POST', body: { jobId: id } }),
  shop: () => request('/api/shop'),
  shopSave: (route, body) => request(route, { method: 'PUT', body }),
  shopRemove: (route) => request(route, { method: 'DELETE' }),
  saveTool: (id, toolId, body) => request(job(id, `/tools/${encodeURIComponent(toolId)}`), { method: 'PUT', body }),
  library: (name) => request(`/api/${name}`),
  // Contracts served by the workbench adapters. Each returns 404 on a server
  // that predates it, and the client falls back to building it locally.
  manifest: () => request('/api/manifest'),
};
