// Run against an isolated candidate workbench with the sample STEP jobs.
// Set CHIPWISE_DIAL_SCREENSHOT to save the bearing block dial before the drag.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { hasPlan } from '../../contracts/status.js';
import { applyPreview, assertBaseUntouched, documentOf, editing, expectOk, inputsOf, previewStarted, shownPreview } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('drag and type A on the bearing block, then duplicate roughing for four sides', {skip:!url && 'set CHIPWISE_WB_URL', timeout:1800000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1600, height:1000}});
    page.setDefaultTimeout(180000);
    page.on('pageerror', (error) => console.error(error));
    // This exercises the saved four-sided program. The STEP alone opens blank.
    const sample = (suffix) => readFile(new URL('../../../samples/bearing-block.' + suffix, import.meta.url));
    const opened = await expectOk(await page.request.post(new URL('/api/jobs', url).href, {multipart:{
      file:{name:'bearing-block.step', mimeType:'application/step', buffer:await sample('step')},
      saved:(await sample('job.json')).toString(),
    }}));
    const {jobId} = await opened.json();
    await page.goto(url + '#job=' + jobId);
    const api = new URL(`/api/jobs/${jobId}`, url);
    // Edits to an existing toolpath land in a preview job until Apply; `id`
    // reads that job (or the one a function names at each read) instead of the base.
    const get = async (path = '', id = jobId) => {
      return (await expectOk(await page.request.get(new URL(`/api/jobs/${id}${path}`, url).href))).json();
    };
    const readWhen = async (check, id = jobId) => {
      for (let i = 0; i < 750; i++) {
        const snapshot = await get('', typeof id === 'function' ? await id() : id);
        if (snapshot.planError) throw new Error(JSON.stringify(snapshot.planError));
        if (check(snapshot)) return snapshot;
        await page.waitForTimeout(400);
      }
      throw new Error('the job did not publish the requested edit');
    };
    const settled = (check = () => true, id = jobId) =>
      readWhen((job) => hasPlan(job) && check(job), id);
    const edit = async (method, path, body, rev) => {
      await expectOk(await page.request.fetch(api.href + path, {
        method, data:body, headers:{'If-Match':String(rev), Prefer:'respond-async'},
      }));
    };
    const isRoughing = (op) => op.kind === 'adaptive' && (op.orientation?.a ?? 0) === 0;
    // Restored operations are readable while their initial plan is still
    // running. The first mutating request needs a settled revision.
    const snapshot = await settled((job) => job.setups[0]?.ops.some(isRoughing));
    const setup = snapshot.setups[0];
    const source = setup.ops.find(isRoughing);
    assert.ok(source, 'bearing block starts with roughing at setup Z');
    const byId = (job, id) => job.setups[0].ops.find((op) => op.id === id);
    const remove = setup.ops.filter((op) => op.id !== source.id);
    if (remove.length) await edit('POST', '/commands', {
      commands:remove.map((op) => ({action:'delete', target:op.id, body:{}})),
    }, snapshot.rev);
    const start = await settled((job) => job.setups[0].ops.length === 1);
    const original = await documentOf(page, url, jobId);
    const rows = page.locator('.orow');
    await page.waitForFunction(() => document.querySelectorAll('.orow').length === 1);
    await rows.first().dblclick();
    // Opening and cancelling the picker only changes editor state. The
    // operation and dial stay unchanged, but the prompt must still repaint.
    await page.getByRole('button', {name:'From part', exact:true}).click();
    const prompt = page.getByText('Pick a face or edge', {exact:true});
    await prompt.waitFor();
    await page.getByRole('button', {name:'Cancel', exact:true}).click();
    await prompt.waitFor({state:'hidden'});
    assert.equal(await page.getByRole('button', {name:'Setup Z', exact:true}).getAttribute('aria-pressed'), 'true');
    assert.equal((await get()).rev, start.rev);
    await page.getByRole('button', {name:'Angles', exact:true}).click();
    const dial = page.locator('.angle-handle');
    await dial.waitFor({state:'visible'});
    if (process.env.CHIPWISE_DIAL_SCREENSHOT) await page.screenshot({path:process.env.CHIPWISE_DIAL_SCREENSHOT});

    await page.locator('[data-v="right"]').click();
    await page.waitForFunction(() => !window.__workbench.viewport.tween);
    const knob = await dial.boundingBox();
    const tick = await page.locator('.angle-ticks').evaluate((path) => {
      const ticks = [...path.getAttribute('d').matchAll(/M([\d.-]+) ([\d.-]+)L([\d.-]+) ([\d.-]+)/g)];
      const [,x,y,toX,toY] = ticks[1].map(Number);
      const svg = path.ownerSVGElement.getBoundingClientRect();
      return {x:svg.left + (x + toX) / 2, y:svg.top + (y + toY) / 2};
    });
    await page.mouse.move(knob.x + knob.width / 2, knob.y + knob.height / 2);
    await page.mouse.down();
    await page.mouse.move(tick.x, tick.y, {steps:20});
    assert.equal(await dial.getAttribute('aria-label'), 'A angle 90 degrees');
    assert.equal((await get()).rev, start.rev, 'planning waits for release');
    assert.equal(await shownPreview(page), null, 'the drag previews nothing before release');
    await page.mouse.up();
    const preview = await previewStarted(page);
    assert.equal(preview.baseRev, start.rev);
    await settled((job) => byId(job, source.id).orientation?.a === 90, preview.jobId);
    await assertBaseUntouched(page, url, preview, original);
    // Every typed angle goes to the open preview, or forks one.
    const type = async (id, angle) => {
      const value = page.locator('#dir-A');
      await value.fill(String(angle));
      await value.press('Enter');
      const {jobId:child} = await previewStarted(page);
      await settled((job) => byId(job, id)?.orientation?.a === angle, child);
      return child;
    };
    assert.equal(await type(source.id, 37.5), preview.jobId);
    assert.equal(await type(source.id, 0), preview.jobId);
    const previewed = await settled(undefined, preview.jobId);
    assert.deepEqual(inputsOf(previewed), inputsOf(start).map((op) => op.id === source.id ? {...op, orientation:byId(previewed, source.id).orientation} : op),
      'the preview changes only the tool direction');
    await assertBaseUntouched(page, url, preview, original);
    await applyPreview(page, url, preview);
    const turned = await settled((job) => byId(job, source.id).orientation?.a === 0);
    assert.deepEqual(inputsOf(turned), inputsOf(previewed), 'Apply commits what was previewed');

    const ids = [source.id];
    for (const angle of [90, 180, 270]) {
      await rows.nth(ids.length - 1).click({button:'right'});
      await page.getByRole('menuitem', {name:'Duplicate at angle'}).click();
      // The copy may be added to the base or to a preview of its own.
      await page.waitForFunction((n) => document.querySelectorAll('.orow').length === n, ids.length + 1);
      const copied = await readWhen((job) => job.setups[0].ops.length === ids.length + 1, () => editing(page, jobId));
      const id = copied.setups[0].ops.at(-1).id;
      ids.push(id);
      await dial.waitFor({state:'visible'});
      await type(id, angle);
      const open = await shownPreview(page);
      await assertBaseUntouched(page, url, open);
      await applyPreview(page, url, open);
    }
    const four = await settled();
    assert.deepEqual(four.setups[0].ops.map((op) => op.id), ids);
    assert.deepEqual(ids.map((id) => byId(four, id).orientation.a), [0, 90, 180, 270]);
    assert.ok(ids.every((id) => byId(four, id).status === 'generated'), JSON.stringify(four.setups[0].ops.map(({name,status,reason}) => ({name,status,reason}))));

    // A90's planner sees the material A0 removed. Compare the same unchanged
    // A90 operation after switching A0 off, leaving A90 first on the bar.
    const paths = (rev) => get(`/toolpaths?setup=${setup.id}&rev=${rev}`);
    const before = (await paths(four.rev)).ops.find((op) => op.id === ids[1]);
    await edit('PATCH', `/ops/${source.id}`, {enabled:false}, four.rev);
    const fresh = await settled((job) => byId(job, source.id).enabled === false);
    const after = (await paths(fresh.rev)).ops.find((op) => op.id === ids[1]);
    assert.ok(before && after);
    const cutSegments = (path) => path.kinds.flatMap((kind, i) =>
      kind === 'cut' ? [path.segments.slice(32 * i, 32 * (i + 1))] : []);
    assert.notDeepEqual(cutSegments(before), cutSegments(after), 'A90 cuts different material with no preceding A0 cut');
  } finally {
    await browser.close();
  }
});
