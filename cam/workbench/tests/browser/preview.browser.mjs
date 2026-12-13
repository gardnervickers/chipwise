// Changing an existing toolpath on the cube: every edit goes to one preview
// job, the job itself changes only on Apply, Discard leaves it as it was, and
// one Undo takes back everything Apply committed. The oracles are the job's
// saved document, read from the server, and the values typed. A preview is
// not exported, so it is checked through its job readout.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, assertBaseUntouched, discardPreview, documentOf, expectOk, inputsOf, jobWhen, previewStarted, readJob, shownPreview } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

async function launch() {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1400, height:850}});
  page.setDefaultTimeout(20000);
  page.on('pageerror', (error) => console.error(error));
  return {browser, page};
}

// The cube with one top setup and the given toolpath, planned.
async function cube(page, add) {
  const jobs = new URL('/api/jobs', url).href;
  const buffer = await readFile(new URL('../../../fixtures/step-units/cube-mm.step', import.meta.url));
  const opened = await expectOk(await page.request.post(jobs, {multipart:{
    file:{name:'cube-mm.step', mimeType:'application/step', buffer},
  }}));
  const {jobId} = await opened.json();
  for (let i = 0; i < 90; i++) {
    const current = await readJob(page, url, jobId);
    if (current.file?.modelBounds || current.file?.bounds) break;
    assert.ok(!current.readError, current.readError);
    await page.waitForTimeout(100);
  }
  await expectOk(await page.request.post(`${jobs}/${jobId}/commands`, {data:{commands:[
    {action:'settings', body:{machine:{profileId:'generic-mill'}}},
    {action:'setup', body:{side:'top'}},
    {action:'add', body:{setup:'top', ...add}},
  ]}}));
  const start = await jobWhen(page, url, jobId, (job) => job.setups[0]?.ops.length === 1);
  return {jobId, start, op:start.setups[0].ops[0]};
}

const set = async (input, value) => { await input.fill(String(value)); await input.press('Enter'); };
const shows = async (page, input, value) => page.waitForFunction(([el, v]) => el.value === v, [await input.elementHandle(), value]);
// The settings saved for one toolpath, and the document without them.
const settingsOf = (document, id) => document.ops?.[id]?.params ?? {};
const setAside = (document, id) => ({...document, ops:{...document.ops, [id]:{...document.ops?.[id], params:null}}});

test('edits to a toolpath preview until Apply, Discard keeps the job, and one Undo takes Apply back', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, start, op:face} = await cube(page, {kind:'facing', name:'Coupon face'});
    const params = (job) => job.setups[0].ops.find((op) => op.id === face.id).params;
    const rpm0 = face.params.rpm.value, step0 = face.params.stepover.value;
    assert.ok(rpm0 > 0 && step0 > 0, JSON.stringify(face.params));
    // Values worked out from the job's own, so no tool or material is assumed.
    const rpm1 = Math.round(rpm0 * 0.9), rpm2 = Math.round(rpm0 * 0.8);
    const step1 = Math.round(step0 * 8) / 10;
    assert.ok(step1 > 0 && step1 !== step0);
    const original = await documentOf(page, url, jobId);

    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon face/}).click();
    const toolTab = page.getByRole('tab', {name:'Tool', exact:true});
    const passesTab = page.getByRole('tab', {name:'Passes', exact:true});
    const spindle = page.getByLabel('Spindle', {exact:true});
    const stepover = page.getByLabel('Stepover', {exact:true});
    const shown0 = await spindle.inputValue();

    // The first edit forks a preview of the job; the workspace does not list it.
    await set(spindle, rpm1);
    const first = await previewStarted(page);
    assert.equal(first.baseId, jobId);
    assert.equal(first.baseRev, start.rev);
    await jobWhen(page, url, first.jobId, (job) => params(job).rpm.value === rpm1);
    await assertBaseUntouched(page, url, first, original);
    const listed = await (await expectOk(await page.request.get(new URL('/api/jobs', url).href))).json();
    assert.ok(!listed.some((job) => job.jobId === first.jobId), 'the preview is not a job of the workspace');

    // A second edit, to another field, goes to the same preview.
    await passesTab.click();
    await set(stepover, step1);
    await jobWhen(page, url, first.jobId, (job) => params(job).stepover.value === step1 && params(job).rpm.value === rpm1);
    assert.equal((await shownPreview(page)).jobId, first.jobId, 'one preview takes every edit');
    await assertBaseUntouched(page, url, first, original);

    // Discard: the job and the pane are as they were.
    await discardPreview(page, url, first);
    assert.deepEqual(await documentOf(page, url, jobId), original);
    assert.equal((await readJob(page, url, jobId)).rev, start.rev);
    await toolTab.click();
    await shows(page, spindle, shown0);

    // Again, in a fresh preview; the same field edited twice keeps the last value.
    await set(spindle, rpm1);
    const second = await previewStarted(page);
    assert.notEqual(second.jobId, first.jobId);
    assert.equal(second.baseRev, start.rev);
    await passesTab.click();
    await set(stepover, step1);
    await toolTab.click();
    await set(spindle, rpm2);
    const previewed = await jobWhen(page, url, second.jobId, (job) => params(job).rpm.value === rpm2 && params(job).stepover.value === step1);
    assert.equal(params(previewed).rpm.source, 'override');
    assert.equal(params(previewed).stepover.source, 'override');
    assert.equal((await shownPreview(page)).jobId, second.jobId);
    await assertBaseUntouched(page, url, second, original);
    // The preview holds the original inputs with exactly the two typed values.
    const expected = inputsOf(start).map((op) => op.id === face.id ? {...op, set:{...op.set, rpm:rpm2, stepover:step1}} : op);
    assert.deepEqual(inputsOf(previewed), expected);
    assert.equal((await page.request.get(new URL(`/api/jobs/${second.jobId}/file`, url).href)).status(), 409, 'a preview cannot be exported');

    // Apply commits exactly what was previewed, as one change.
    await applyPreview(page, url, second);
    const applied = await jobWhen(page, url, jobId);
    assert.equal(applied.rev, start.rev + 1);
    assert.deepEqual(inputsOf(applied), inputsOf(previewed), 'Apply commits what was previewed');
    // The saved job holds the face's original settings plus the two typed
    // values, and nothing else the operator authored changed.
    const saved = await documentOf(page, url, jobId);
    assert.deepEqual(settingsOf(saved, face.id), {...settingsOf(original, face.id), rpm:rpm2, stepover:step1});
    assert.deepEqual(setAside(saved, face.id), setAside(original, face.id), 'Apply changes nothing but the edited toolpath\'s settings');

    // One Undo takes back every edit the preview held.
    await page.locator('.topbar').getByRole('button', {name:/^Undo/}).click();
    const undone = await jobWhen(page, url, jobId, (job) => job.rev === start.rev + 2);
    assert.deepEqual(await documentOf(page, url, jobId), original, 'one Undo restores the original document');
    assert.equal(params(undone).rpm.value, rpm0);
    assert.equal(params(undone).stepover.value, step0);
    assert.ok(undone.history?.redo);
    assert.equal(await shownPreview(page), null, 'Undo edits the job, not a preview');
    await shows(page, spindle, shown0);
  } finally {
    await browser.close();
  }
});

test('Apply refuses a preview whose job changed elsewhere, keeping that change', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, start, op:profile} = await cube(page, {kind:'contour', name:'Coupon profile'});
    const opOf = (job) => job.setups[0].ops.find((op) => op.id === profile.id);
    const original = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon profile/}).click();

    // An explicit tool from the ones the drawer offers for this toolpath.
    await page.locator('.toolpick').click();
    await page.locator('.drow').first().waitFor();
    const other = await page.locator('.drow').evaluateAll((rows, current) => rows.map((row) => row.dataset.dpick).find((id) => id !== current), profile.toolId);
    assert.ok(other, 'another tool fits the profile');
    await page.locator(`.drow[data-dpick="${other}"]`).dblclick();
    const preview = await previewStarted(page);
    assert.equal(preview.baseRev, start.rev);
    const child = await jobWhen(page, url, preview.jobId, (job) => opOf(job).toolId === other && opOf(job).toolSource === 'override');
    assert.deepEqual(inputsOf(child), inputsOf(start).map((op) => op.id === profile.id ? {...op, toolSource:'override', toolId:other} : op), 'the preview changes only the tool');
    await assertBaseUntouched(page, url, preview);

    // The job changes elsewhere after the preview forked.
    await expectOk(await page.request.fetch(new URL(`/api/jobs/${jobId}/ops/${profile.id}`, url).href, {
      method:'PATCH', data:{enabled:false}, headers:{'If-Match':String(start.rev)},
    }));
    const elsewhere = await documentOf(page, url, jobId);

    const applying = page.waitForResponse((r) => r.request().method() === 'POST' && new URL(r.url()).pathname === `/api/jobs/${jobId}/preview/apply`);
    await page.getByRole('button', {name:'Apply', exact:true}).click();
    assert.equal((await applying).status(), 409, 'Apply refuses a preview of an older job');
    if (await shownPreview(page)) await discardPreview(page, url, preview);
    const kept = await documentOf(page, url, jobId);
    assert.deepEqual(kept, elsewhere, 'the other change stands and the preview is not applied');
    // A switched-off toolpath is not planned, so its readout names no
    // automatic tool; the saved choice is the oracle for the tool.
    assert.notEqual(kept.ops?.[profile.id]?.toolId, other, 'the previewed tool is not kept');
    assert.equal(kept.ops?.[profile.id]?.toolId ?? null, original.ops?.[profile.id]?.toolId ?? null);
    assert.equal(kept.engine.operations.find((op) => op.id === profile.id).enabled, false);
    assert.equal(opOf(await readJob(page, url, jobId)).enabled, false);
  } finally {
    await browser.close();
  }
});
