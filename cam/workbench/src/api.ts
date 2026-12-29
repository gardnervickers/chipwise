// Transport. Every route the workbench calls is named here and nowhere else.
import type { Job } from './types.ts';
import type { RegionQuery, SurfaceQuery } from './lib/stockSection.ts';

const base = new URL(globalThis.document?.querySelector<HTMLMetaElement>('meta[name="chipwise-api"]')?.content ||
  globalThis.location?.origin || 'http://127.0.0.1/');
export const url = (path: string) => new URL(path, base).href;
const job = (id: string, tail = '') => `/api/jobs/${encodeURIComponent(id)}${tail}`;
const op = (id: string, opId: string, tail = '') => job(id, `/ops/${encodeURIComponent(opId)}${tail}`);
const query = (path: string, params: Record<string, unknown>) => {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v != null) q.set(k, String(v));
  return q.size ? `${path}${path.includes('?') ? '&' : '?'}${q}` : path;
};

export class ApiError extends Error {
  status: number;
  details: unknown;
  constructor(message: string, status = 0, details?: unknown) {
    super(message);
    this.status = status;
    this.details = details;
  }
}

const revisions = new Map<string, number>();

// An open preview: the copy (key) and the job it was made from (value).
// The job takes no write but the preview's own Apply; the copy takes edits
// of toolpaths only, so Apply makes no change but toolpath ones.
const previews = new Map<string, string>();
export const PREVIEW_OPEN = 'Apply or discard the preview first.';
const OP_ACTIONS = new Set(['add', 'edit', 'delete', 'duplicate', 'reorder']);
// Requests that ask without changing the job.
const ASKS = /^\/(ops\/[^/]+\/(axis-preview|boundary-preview)|verify)$/;
const TOOLPATH_EDITS = /^\/(ops(\/reorder|\/[^/]+(\/method|\/duplicate)?)?|tools\/[^/]+)$/;

export const toolpathsOnly = (commands: any[]) => commands.every((c) => OP_ACTIONS.has(c?.action));

// Why a write may not go now, or null. `tail` is the path after the job.
export function previewRefusal(jobId: string, tail: string, method: string, body?: any): string | null {
  if (method === 'GET') return null;
  const path = tail.split('?')[0];
  if (ASKS.test(path) && method === 'POST') return null;
  if (previews.has(jobId)) {
    if (path === '/preview' && method === 'DELETE') return null;
    if (path === '/commands') return toolpathsOnly(body?.commands ?? []) ? null : PREVIEW_OPEN;
    if (path === '' && method === 'POST' && body?.history) return null;
    return TOOLPATH_EDITS.test(path) ? null : PREVIEW_OPEN;
  }
  if ([...previews.values()].includes(jobId) && path !== '/preview' && path !== '/preview/apply') return PREVIEW_OPEN;
  return null;
}

// Every edit of a toolpath sent to a preview passes through the drafts in it
// (app/construct.ts), whichever control made it: a draft switches on with
// its last input and off with the loss of one, in that same edit, and a
// write it refuses throws unsent.
export type OpWrite = (jobId: string, opId: string, body: any, action: 'edit' | 'duplicate') => any;
let opWrite: OpWrite = (_job, _op, body) => body;
export function shapeOpWrites(shape: OpWrite) { opWrite = shape; }

function shapedWrite(jobId: string, tail: string, method: string, body: any) {
  const path = tail.split('?')[0];
  const one = path.match(/^\/ops\/([^/]+)(\/duplicate)?$/);
  if (one && !one[2] && method === 'PATCH') return opWrite(jobId, decodeURIComponent(one[1]), body ?? {}, 'edit');
  if (one?.[2] && method === 'POST') { opWrite(jobId, decodeURIComponent(one[1]), body ?? {}, 'duplicate'); return body; }
  if (path !== '/commands' || method !== 'POST') return body;
  return {...body, commands:(body?.commands ?? []).map((c: any) => c?.action === 'edit' || c?.action === 'duplicate'
    ? {...c, body:opWrite(jobId, c.target, c.body ?? {}, c.action)} : c)};
}

interface RequestOptions {
  method?: string;
  body?: any;
  format?: 'json' | 'text' | 'arrayBuffer';
  signal?: AbortSignal;
  rev?: number;
}

export async function request(path: string, {method = 'GET', body, format = 'json', signal, rev}: RequestOptions = {}): Promise<any> {
  const multipart = body instanceof FormData;
  const headers: Record<string, string> = {};
  if (body !== undefined && !multipart) headers['Content-Type'] = 'application/json';
  const inPath = path.match(/^\/api\/jobs\/([^/?]+)(.*)$/);
  const jobId = inPath?.[1] || body?.jobId;
  if (method !== 'GET' && jobId) {
    // Undo and redo name the job in the body.
    const refused = previewRefusal(decodeURIComponent(jobId), inPath ? inPath[2] : '', method, inPath ? body : {history:true});
    if (refused) throw new ApiError(refused, 423);
    if (inPath && previews.has(decodeURIComponent(jobId))) body = shapedWrite(decodeURIComponent(jobId), inPath[2], method, body);
    const expected = rev ?? revisions.get(decodeURIComponent(jobId));
    if (expected != null) headers['If-Match'] = String(expected);
    // Edits are answered before their plan, so the next edit can replace that plan.
    headers.Prefer = 'respond-async';
  }
  let response: Response;
  try {
    response = await fetch(url(path), {
      method, signal, cache: 'no-store', headers,
      body: body === undefined || multipart ? body : JSON.stringify(body),
    });
  } catch (error: any) {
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
const BUILT = ['playbackTime', 'time', 'timing', 'errors', 'refused', 'refusal', 'built', 'builtStart'];

export interface DecodedPath {
  id: string;
  positions: Float32Array;
  kinds: unknown;
  motions: unknown;
  toolAxis: unknown;
  result: Record<string, any>;
}

export function decodeToolpaths({ops}: {ops: any[]}): DecodedPath[] {
  return ops.map(({id, segments, kinds, motions, toolAxis, ...rest}) => {
    // TypedArray.from(string, map) materializes the entire character
    // iterator before mapping it. Copy directly into the segment buffer.
    const binary = atob(segments ?? '');
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    const result = Object.fromEntries(BUILT.filter((key) => rest[key] !== undefined).map((key) => [key, rest[key]]));
    return {id, positions: new Float32Array(bytes.buffer, 0, Math.floor(bytes.length / 4)), kinds, motions, toolAxis, result};
  });
}

type Id = string;

export const api = {
  setRevision(id: Id, rev: number) { if (id && rev != null) revisions.set(id, rev); },
  // A copy of the job to edit toolpaths in, planned like any job and read
  // and edited by its own id; Apply makes it one change of the job.
  preview: (id: Id, rev: number): Promise<{jobId: string, rev: number, job: Job}> => request(job(id, '/preview'), {method: 'POST', body: {}, rev}),
  applyPreview: (id: Id, rev: number, child: {jobId: string, rev: number}) => request(job(id, '/preview/apply'), {method: 'POST', body: child, rev}),
  discardPreview: (child: Id) => request(job(child, '/preview'), {method: 'DELETE'}),
  // Which writes go where while a preview is open (see previewRefusal).
  previewOpened(child: Id, base: Id) { previews.set(child, base); },
  previewClosed(child: Id) { previews.delete(child); },
  create(input: string | File | null, saved?: unknown) {
    if (typeof input === 'string') return request('/api/jobs', {method: 'POST', body: {sample: input}});
    if (!input) return request('/api/jobs', {method: 'POST', body: {saved}});
    const form = new FormData();
    form.append('file', input);
    if (saved) form.append('saved', JSON.stringify(saved));
    return request('/api/jobs', {method: 'POST', body: form});
  },
  recent: () => request('/api/jobs'),
  events: (id: Id) => new EventSource(url(job(id, '/events'))),
  // A page that has the job on screen says so, so the server plans it
  // ahead of saved jobs that other tabs only resumed.
  job: (id: Id, signal?: AbortSignal): Promise<Job> => request(query(job(id), {view: globalThis.document?.visibilityState === 'visible' ? 1 : null}), {signal}),
  mesh: (id: Id, what: string, setup?: string, rev?: number, signal?: AbortSignal, model?: string): Promise<ArrayBuffer> =>
    request(query(job(id, '/mesh'), {what, setup, rev, model}), {format: 'arrayBuffer', signal}),
  features: (id: Id, setup: string, rev?: number, signal?: AbortSignal) => request(query(job(id, '/features'), {setup, rev}), {signal}),
  async toolpaths(id: Id, setup: string, rev: number, signal?: AbortSignal) {
    return decodeToolpaths(await request(query(job(id, '/toolpaths'), {setup, rev}), {signal}));
  },
  // Toolpaths finished so far while a revision is being planned (or one of them).
  async built(id: Id, rev: number, opId?: string, signal?: AbortSignal) {
    return decodeToolpaths(await request(query(job(id, '/built'), {rev, op: opId}), {signal}));
  },
  loads: (id: Id, rev: number, setup: string, built: number | undefined, signal: AbortSignal) =>
    request(query(job(id, '/sim/loads'), {rev, setup, built}), {signal}),
  stockSection: (id: Id, rev: number, setup: string, plane: string, [x, y, z]: number[], span: number, clock: number, op: Id | undefined, signal: AbortSignal) =>
    request(query(job(id, '/sim/section'), {rev, setup, plane, x, y, z, span, clock, op}), {signal}),
  stockSurface: ({job:id, rev, setup, point:[x,y,z], normal:[nx,ny,nz], reach, clock}: SurfaceQuery, signal: AbortSignal) =>
    request(query(job(id, '/sim/surface'), {rev, setup, x, y, z, nx, ny, nz, reach, clock}), {signal}),
  stockRegion: ({job:id, rev, setup, clock, min:[minX,minY,minZ], max:[maxX,maxY,maxZ]}: RegionQuery, signal: AbortSignal) =>
    request(query(job(id, '/sim/region'), {rev, setup, clock, minX, minY, minZ, maxX, maxY, maxZ}), {signal}),
  simUrl: (id: Id, rev: number, setup: string, resolution?: number) => url(query(job(id, '/sim'), {rev, setup, resolution})),
  settings: (id: Id, body: any) => request(job(id, '/settings'), {method: 'PATCH', body}),
  fixtures: (id: Id, body: any) => request(job(id, '/fixtures'), {method: 'PUT', body}),
  addOp: (id: Id, body: any) => request(job(id, '/ops'), {method: 'POST', body}),
  calculateCut: (id: Id, opId: string, rev: number, signal: AbortSignal) =>
    request(query(op(id, opId, '/calculate'), {rev}), {signal}),
  editOp: (id: Id, opId: string, body: any, rev?: number) => request(op(id, opId), {method: 'PATCH', body, rev}),
  deleteOp: (id: Id, opId: string) => request(op(id, opId), {method: 'DELETE'}),
  // Another method of the same command, in place: the id, order and shared settings stay.
  changeMethod: (id: Id, opId: string, body: any) => request(op(id, opId, '/method'), {method: 'POST', body}),
  duplicateOp: (id: Id, opId: string) => request(op(id, opId, '/duplicate'), {method: 'POST', body: {}}),
  boundaryPreview: (id: Id, opId: string, targets: any, rev: number, signal: AbortSignal) =>
    request(op(id, opId, '/boundary-preview'), {method:'POST', body:{targets}, rev, signal}),
  axisPreview: (id: Id, opId: string, body: any) => request(op(id, opId, '/axis-preview'), {method: 'POST', body}),
  reorder: (id: Id, body: any) => request(job(id, '/ops/reorder'), {method: 'POST', body}),
  issues: (id: Id) => request(job(id, '/issues')),
  accept: (id: Id, key: string) => request(job(id, `/verify/problems/${encodeURIComponent(key)}/accept`), {method: 'POST', body: {}}),
  commands: (id: Id, commands: any[], rev?: number) => request(job(id, '/commands'), {method: 'POST', body: {commands}, rev}),
  addSetup: (id: Id, body: any) => request(job(id, '/setups'), {method: 'POST', body}),
  editSetup: (id: Id, setup: string, body: any) => request(job(id, `/setups/${encodeURIComponent(setup)}`), {method: 'PATCH', body}),
  deleteSetup: (id: Id, setup: string, body: any) => request(job(id, `/setups/${encodeURIComponent(setup)}`), {method: 'DELETE', body}),
  bodies: (id: Id) => request(job(id, '/bodies')),
  pickBodies: (id: Id, body: any) => request(job(id, '/bodies'), {method: 'PUT', body}),
  // A newer version of the model, or another product of the job's STEP as
  // the part: what it keeps and loses, and with `apply` the job moved onto
  // it as a new job.
  reimport(id: Id, model: {file?: File, product?: number, meshLimitMm?: number | null}, apply: boolean) {
    const form = new FormData();
    if (model.file) form.append('file', model.file);
    if (model.product != null) form.append('product', String(model.product));
    if (model.meshLimitMm !== undefined) form.append('meshLimitMm', model.meshLimitMm === null ? 'default' : String(model.meshLimitMm));
    if (apply) form.append('apply', 'true');
    return request(job(id, '/model'), {method: 'POST', body: form});
  },
  verify: (id: Id) => request(job(id, '/verify'), {method: 'POST', body: {}}),
  verification: (id: Id) => request(job(id, '/verify')),
  post: (id: Id, body: any) => request(job(id, '/post'), {method: 'POST', body}),
  sheetUrl: (id: Id, ext: string, params: Record<string, unknown> = {}) => url(query(job(id, `/setup-sheet.${ext}`), params)),
  saveFile: (id: Id): Promise<string> => request(job(id, '/file'), {format: 'text'}),
  restoreFile: (id: Id, body: any) => request(job(id, '/file'), {method: 'PUT', body}),
  history: (id: Id, action: 'undo' | 'redo') => request(`/api/${action}`, {method: 'POST', body: {jobId: id}}),
  shop: () => request('/api/shop'),
  shopSave: (route: string, body: any) => request(route, {method: 'PUT', body}),
  shopRemove: (route: string) => request(route, {method: 'DELETE'}),
  saveTool: (id: Id, toolId: string, body: any) => request(job(id, `/tools/${encodeURIComponent(toolId)}`), {method: 'PUT', body}),
  library: (name: string) => request(`/api/${name}`),
  manifest: () => request('/api/manifest'),
};
