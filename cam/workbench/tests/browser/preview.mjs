// An edit to an existing toolpath forks a preview: a child job seeded from
// the open one that takes every edit until Apply or Discard. The base job
// changes only on Apply, as one history entry; Discard deletes the child.
//
//   POST   /api/jobs/{base}/preview        (If-Match base rev) -> {jobId, rev}
//   POST   /api/jobs/{base}/preview/apply  (If-Match base rev) {jobId, rev}
//   DELETE /api/jobs/{child}/preview
//
// The page shows the preview as window.__workbench.S.preview. A preview
// cannot be exported: GET /file on it is refused, so a preview is read
// through its job readout.
import assert from 'node:assert/strict';
import { hasPlan } from '../../contracts/status.js';

const path = (response) => new URL(response.url()).pathname;
const api = (url, rest) => new URL(`/api/jobs${rest}`, url).href;

// A success may have no body (DELETE answers 204), so the body is read only
// to explain a failure.
export async function expectOk(response) {
  if (response.ok()) return response;
  const text = await response.text().catch((error) => error.message);
  assert.fail(`${response.request?.()?.method() ?? ''}${response.url()} answered ${response.status()}: ${text.slice(0, 400)}`);
}

export async function readJob(page, url, id) {
  return (await expectOk(await page.request.get(api(url, `/${id}`)))).json();
}

// What was set on each toolpath, as a job's readout shows it: values the
// operator chose, not ones the plan worked out.
export const inputsOf = (job) => job.setups.flatMap((setup) => setup.ops.map((op) => ({
  setup:setup.id, id:op.id, kind:op.kind, name:op.name, enabled:op.enabled !== false,
  toolSource:op.toolSource, toolId:op.toolSource === 'override' ? op.toolId : null, orientation:op.orientation ?? null, targets:op.targets ?? null,
  set:Object.fromEntries(Object.entries(op.params ?? {}).filter(([, p]) => p?.source === 'override').map(([key, p]) => [key, p.value])),
})));

// Wait for publication, including a plan reused by this edit. Each caller
// checks the authored change against the current job, not the plan's age.
export async function jobWhen(page, url, id, check = () => true, tries = 750) {
  for (let i = 0; i < tries; i++) {
    const job = await readJob(page, url, id);
    if (job.planError) throw new Error(JSON.stringify(job.planError));
    if (hasPlan(job) && check(job)) return job;
    await page.waitForTimeout(200);
  }
  throw new Error(`job ${id} did not reach the expected state`);
}

// A base job's document as the operator authored it, read from the saved
// file rather than from anything the page holds. Edits to a toolpath are
// saved under `ops[id]` (settings by their client keys, a chosen tool as
// `toolId`). Each engine operation also carries what its last plan worked
// out (calculated feeds, loads, readouts, status, tools used), which moves
// with any edit; only its authored fields are kept.
const AUTHORED = ['id', 'setup', 'kind', 'command', 'method', 'name', 'enabled', 'order', 'orientation', 'overrides', 'targets', 'unresolved_targets', 'groupOverrides'];
export async function documentOf(page, url, id) {
  const saved = await (await expectOk(await page.request.get(api(url, `/${id}/file`)))).json();
  const operations = saved.engine.operations.map((op) => Object.fromEntries(AUTHORED.filter((key) => key in op).map((key) => [key, op[key]])));
  return {...saved, engine:{...saved.engine, operations}};
}

export const shownPreview = (page) => page.evaluate(() => {
  const preview = window.__workbench.S.preview;
  return preview ? {baseId:preview.baseId, baseRev:preview.baseRev, jobId:preview.jobId} : null;
});

export async function previewStarted(page) {
  await page.waitForFunction(() => window.__workbench.S.preview?.jobId);
  const preview = await shownPreview(page);
  assert.notEqual(preview.jobId, preview.baseId, 'the preview is a job of its own');
  return preview;
}

// The base job as it was when the preview forked.
export async function assertBaseUntouched(page, url, preview, document) {
  const base = await readJob(page, url, preview.baseId);
  assert.equal(base.rev, preview.baseRev, 'the base job waits for Apply');
  if (document) assert.deepEqual(await documentOf(page, url, preview.baseId), document, 'the base document waits for Apply');
  return base;
}

// A preview's commands, at the foot of the properties pane.
export const previewFoot = (page) => page.getByRole('complementary', {name:'Properties'}).getByRole('group', {name:'Preview'});

const closed = (page, base) => page.waitForFunction((id) => {
  const {S} = window.__workbench;
  return !S.preview && S.job?.jobId === id;
}, base);

// Apply commits the latest child to its base as one change.
export async function applyPreview(page, url, preview) {
  const applying = page.waitForResponse((r) => r.request().method() === 'POST' && path(r) === `/api/jobs/${preview.baseId}/preview/apply`);
  await previewFoot(page).getByRole('button', {name:'Apply', exact:true}).click();
  const response = await expectOk(await applying);
  assert.equal(response.request().postDataJSON()?.jobId, preview.jobId, 'Apply names the child it commits');
  await closed(page, preview.baseId);
  const base = await readJob(page, url, preview.baseId);
  assert.equal(base.rev, preview.baseRev + 1, 'Apply is one change to the base job');
  assert.ok(base.history?.undo, 'Apply can be undone');
  return base;
}

// Discard deletes the child and leaves the base as it was.
export async function discardPreview(page, url, preview) {
  const discarding = page.waitForResponse((r) => r.request().method() === 'DELETE' && path(r) === `/api/jobs/${preview.jobId}/preview`);
  await previewFoot(page).getByRole('button', {name:'Discard', exact:true}).click();
  await expectOk(await discarding);
  await closed(page, preview.baseId);
  assert.equal((await page.request.get(api(url, `/${preview.jobId}`))).status(), 404, 'Discard deletes the preview job');
}

// The job the page is editing: the preview while one is open.
export const editing = async (page, base) => (await shownPreview(page))?.jobId ?? base;
