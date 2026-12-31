// Changing an existing toolpath on the cube: every edit goes to one preview
// job, the job itself changes only on Apply, Discard leaves it as it was, and
// one Undo takes back everything Apply committed. The oracles are the job's
// saved document, read from the server, and the values typed. A preview is
// not exported, so it is checked through its job readout.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, assertBaseUntouched, discardPreview, documentOf, expectOk, inputsOf, jobWhen, previewFoot, previewStarted, readJob, shownPreview } from './preview.mjs';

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

// A STEP with one top setup and the given toolpath, planned.
const cube = (page, add) => sample(page, add, '../../../fixtures/step-units/cube-mm.step');
async function sample(page, add, step) {
  const jobs = new URL('/api/jobs', url).href;
  const buffer = await readFile(new URL(step, import.meta.url));
  const opened = await expectOk(await page.request.post(jobs, {multipart:{
    file:{name:step.split('/').at(-1), mimeType:'application/step', buffer},
  }}));
  const {jobId} = await opened.json();
  for (let i = 0; i < 90; i++) {
    const current = await readJob(page, url, jobId);
    if (current.file?.modelBounds || current.file?.bounds) break;
    assert.ok(!current.readError, current.readError);
    await page.waitForTimeout(100);
  }
  const create = {action:'add', body:{setup:'top', ...add}};
  const commands = [
    {action:'settings', body:{machine:{profileId:'generic-mill'}}},
    {action:'setup', body:{side:'top'}},
  ];
  // Explicit picks are checked against the planned setup.
  if (!add.targets) commands.push(create);
  const send = async (commands) => expectOk(await page.request.post(`${jobs}/${jobId}/commands`, {data:{commands}}));
  await send(commands);
  if (add.targets) {
    await jobWhen(page, url, jobId, (job) => job.setups.length === 1);
    await send([create]);
  }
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
    const {jobId, start, op:face} = await cube(page, {kind:'facing', toolId:'fm25', name:'Coupon face'});
    const params = (job) => job.setups[0].ops.find((op) => op.id === face.id).params;
    const rpm0 = face.params.rpm.value, step0 = face.params.stepover.value;
    assert.ok(rpm0 > 0 && step0 > 0, JSON.stringify(face.params));
    // Values worked out from the job's own, so no tool or material is assumed.
    const rpm1 = Math.round(rpm0 * 0.9), rpm2 = Math.round(rpm0 * 0.8);
    const step1 = Math.round(step0 * 8) / 10;
    assert.ok(step1 > 0 && step1 !== step0);
    const original = await documentOf(page, url, jobId);

    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon face/}).dblclick();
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
    await toolTab.waitFor({state:'hidden'});
    await page.getByRole('button', {name:'Add toolpath', exact:true}).click();
    await page.waitForFunction(() => window.__workbench.S.adding === 'top');
    await page.keyboard.press('Escape');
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
    await page.getByRole('button', {name:/Coupon face/}).dblclick();
    await shows(page, spindle, shown0);
  } finally {
    await browser.close();
  }
});

// Where a preview's commands stand, read from the page: the properties pane,
// its foot, the foot's label and buttons in order, the pane's body, the
// timeline and the window.
const layout = (page) => page.evaluate(() => {
  const box = (el) => el ? el.getBoundingClientRect().toJSON() : null;
  const pane = document.querySelector('aside.right');
  const foot = pane.querySelector('[role="group"][aria-label="Preview"]');
  const body = pane.querySelector('.pbody');
  const last = body?.lastElementChild;
  return {pane:box(pane), foot:box(foot), parts:[...foot.children].map(box), body:box(body), last:box(last),
    timeline:box(document.querySelector('footer.timeline')), height:innerHeight, width:innerWidth};
});

// The foot fills the pane's width at its bottom, inside the window, below
// the pane's body: Preview at the left, then Discard and Apply at the right.
function flush(l, what) {
  const near = (a, b, tolerance = 1.5) => Math.abs(a - b) <= tolerance;
  assert.ok(near(l.foot.bottom, l.pane.bottom) && near(l.foot.right, l.pane.right) && near(l.foot.left, l.pane.left), `${what}: the foot is flush with the pane's bottom, ${JSON.stringify(l)}`);
  assert.ok(l.foot.top >= 0 && l.foot.bottom <= l.height + 0.5 && l.foot.right <= l.width + 0.5, `${what}: the foot is in the window`);
  const [tag, discard, apply] = l.parts;
  assert.ok(tag.right <= discard.left && discard.right <= apply.left, `${what}: Preview, Discard, Apply in order`);
  assert.ok(l.foot.right - apply.right <= 16 && discard.left - tag.right > apply.left - discard.right, `${what}: Discard and Apply at the right`);
  if (l.body) assert.ok(l.body.bottom <= l.foot.top + 0.5, `${what}: the body ends above the foot`);
}

test('a preview\'s Discard and Apply stand once, at the foot of the properties pane, whatever it shows and at any width', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op:face} = await cube(page, {kind:'facing', toolId:'fm25', name:'Coupon face'});
    // Short enough that the toolpath's inspector scrolls.
    await page.setViewportSize({width:1400, height:400});
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon face/}).dblclick();
    await set(page.getByLabel('Spindle', {exact:true}), Math.round(face.params.rpm.value * 0.9));
    const preview = await previewStarted(page);
    const pane = page.getByRole('complementary', {name:'Properties'});
    const foot = previewFoot(page);
    const S = (key) => page.evaluate((k) => window.__workbench.S[k] ?? null, key);
    // One Discard and one Apply on the page, both in the foot: none in the top bar.
    const once = async (what) => {
      for (const name of ['Discard', 'Apply']) {
        assert.equal(await page.getByRole('button', {name, exact:true}).count(), 1, `${what}: one ${name}`);
        assert.equal(await foot.getByRole('button', {name, exact:true}).count(), 1, `${what}: ${name} in the foot`);
      }
    };

    // A long inspector scrolls above the foot, to its end.
    await once('toolpath');
    await page.locator('aside.right .pbody details:not([open]) > summary').evaluateAll((all) => all.forEach((s) => s.click()));
    const tall = await page.locator('aside.right .pbody').evaluate((el) => { el.scrollTop = el.scrollHeight; return el.scrollHeight > el.clientHeight; });
    assert.ok(tall, 'the inspector is longer than the pane');
    let l = await layout(page);
    flush(l, 'toolpath');
    assert.ok(l.last.bottom <= l.foot.top + 0.5, 'the inspector\'s end shows above the foot');

    // Another pane: the add pane.
    await page.locator('.addrow').first().click();
    await pane.getByRole('heading', {name:/Add a toolpath/}).waitFor();
    await once('adding');
    flush(await layout(page), 'adding');
    await pane.getByRole('button', {name:'Close', exact:true}).click();

    // Nothing open: the pane keeps only the foot, and nothing is selected for it.
    await page.getByRole('button', {name:/Coupon face/}).dblclick();
    await pane.getByRole('button', {name:/^Close/}).click();
    await page.waitForFunction(() => !window.__workbench.S.selected);
    await page.waitForTimeout(300);
    assert.equal(await S('selected'), null, 'no toolpath is opened for the foot');
    assert.equal(await pane.locator('.phead').count(), 0);
    await once('nothing open');
    flush(await layout(page), 'nothing open');

    // Narrow, nothing open: only the foot, over the view's lower right, clear of the timeline.
    await page.setViewportSize({width:700, height:600});
    l = await layout(page);
    flush(l, 'narrow, nothing open');
    assert.ok(Math.abs(l.pane.height - l.foot.height) <= 2, 'narrow, the pane is only its foot');
    assert.ok(l.foot.bottom <= l.timeline.top + 0.5, 'narrow, the foot leaves the timeline clear');
    await once('narrow, nothing open');

    // Narrow, a toolpath open: at the foot of the pane over the view.
    await page.getByRole('button', {name:/Coupon face/}).dblclick();
    await pane.getByRole('tab', {name:'Tool', exact:true}).waitFor();
    flush(await layout(page), 'narrow, toolpath');
    await once('narrow, toolpath');

    // By keyboard: Tab goes from Discard to Apply; Enter on Discard ends the preview.
    const discard = foot.getByRole('button', {name:'Discard', exact:true});
    await discard.focus();
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement?.textContent), 'Apply');
    await page.keyboard.press('Shift+Tab');
    const discarding = page.waitForResponse((r) => r.request().method() === 'DELETE' && new URL(r.url()).pathname === `/api/jobs/${preview.jobId}/preview`);
    await page.keyboard.press('Enter');
    await expectOk(await discarding);
    await page.waitForFunction(() => !window.__workbench.S.preview);
    assert.equal(await foot.count(), 0, 'no foot without a preview');
    assert.equal(await S('selected'), face.id, 'the toolpath stays open');
  } finally {
    await browser.close();
  }
});

test('one click replaces a numeric setting and a second click can position the caret', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'facing', toolId:'fm25', name:'Coupon face'});
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon face/}).dblclick();
    await page.getByRole('tab', {name:'Passes', exact:true}).click();
    const step = page.getByLabel('Stepover', {exact:true});
    const selected = (field) => field.evaluate((el) => el.value.slice(el.selectionStart, el.selectionEnd));
    const before = await step.inputValue();
    assert.ok(Number(before) > 0);
    await step.click();
    assert.equal(await selected(step), before);
    await page.keyboard.insertText('2');
    assert.equal(await step.inputValue(), '2');
    await step.press('Escape');

    await page.getByRole('tab', {name:'Tool', exact:true}).click();
    const spindle = page.getByLabel('Spindle', {exact:true});
    const rpm = await spindle.inputValue();
    assert.ok(Number(rpm) > 0);
    await spindle.click();
    assert.equal(await selected(spindle), rpm);
    await spindle.click();
    assert.equal(await selected(spindle), '');
    await spindle.press('Tab');
    await page.keyboard.press('Shift+Tab');
    assert.equal(await selected(spindle), rpm);
  } finally {
    await browser.close();
  }
});

test('flat finish keeps allowances in place while its first settings arrive', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await sample(page, {kind:'flatFinish', name:'Seats', toolId:'em6',
      targets:{faces:['face-54']}}, '../../../samples/manifold.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Seats/}).first().dblclick();
    await page.getByRole('tab', {name:'Passes', exact:true}).click();
    const wall = page.getByLabel('Leave on walls', {exact:true});
    await wall.waitFor();
    // Replay a first planning snapshot on the same inspector, then deliver
    // its real calculated parameters. No server timing assumptions.
    const result = await page.evaluate(async id => {
      const {S, redraw} = window.__workbench;
      const row = S.doc.ops.get(id);
      const saved = {...row};
      const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const box = key => document.getElementById('f-' + id + '-' + key);
      const layout = () => Array.from(box('leaveWalls').closest('.fields').querySelectorAll('input,select'),
        el => [el.id, el.tagName, el.getBoundingClientRect().top]);
      S.planned.delete(id);
      Object.assign(row, {status:'planning', params:{leaveWalls:{value:0.12, source:'override'}}});
      redraw();
      await frame();
      const input = box('leaveWalls');
      input.focus();
      const before = layout();
      const waiting = box('pattern').disabled;
      Object.assign(row, saved, {params:{...saved.params, ...row.params}});
      redraw();
      await frame();
      return {before, after:layout(), waiting, focused:document.activeElement === input,
        ready:!box('pattern').disabled, pattern:box('pattern').value};
    }, op.id);
    assert.equal(result.waiting, true);
    assert.equal(result.ready, true);
    assert.equal(result.pattern, 'zigzag');
    assert.deepEqual(result.before, result.after);
    assert.equal(result.focused, true);
  } finally { await browser.close(); }
});

test('clearing the last floor set never promotes old face outlines into editable chains', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await sample(page, {kind:'flatFinish', name:'Seats', toolId:'em6',
      targets:{faces:['face-54','face-46','face-47','face-3']}}, '../../../samples/manifold.step');
    assert.ok(op.resolvedTargets.chains.length > 1);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Seats/}).first().dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    const removeFloor = page.getByRole('button', {name:/^Remove Floor · 4 faces(?: · |$)/});
    await removeFloor.waitFor();
    const [response] = await Promise.all([
      page.waitForResponse(r => r.request().method() === 'POST' && r.url().endsWith('/commands')),
      removeFloor.click(),
    ]);
    await expectOk(response);
    await page.waitForFunction(id => {
      const op = window.__workbench.S.doc.ops.get(id);
      return op?.targetsAuthored && op.targets?.empty && !op.targets?.faces?.length;
    }, op.id);
    assert.equal(await page.locator('.geo-item.chain').count(), 0);
    const preview = await previewStarted(page);
    const settled = await jobWhen(page, url, preview.jobId, job => !job.planning);
    assert.deepEqual(settled.setups[0].ops[0].targets, {empty:true});
    assert.equal(await page.locator('.geo-item.chain').count(), 0);
  } finally {
    await browser.close();
  }
});

test('bottom Add appends and the toolbar inserts after the selected operation', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await cube(page, {kind:'facing', toolId:'em6', name:'First cut'});
    await expectOk(await page.request.post(new URL(`/api/jobs/${jobId}/commands`, url).href, {data:{commands:[
      {action:'add', body:{setup:'top', kind:'adaptive', name:'Second cut', enabled:false}},
    ]}}));
    const original = await jobWhen(page, url, jobId, job => job.setups[0].ops.length === 2);
    const second = original.setups[0].ops[1].id;
    await page.goto(`${url}#job=${jobId}`);
    for (const append of [true, false]) {
      await page.getByRole('button', {name:/First cut/}).dblclick();
      await (append ? page.locator('.addrow').first() : page.getByRole('button', {name:'Add', exact:true})).click();
      assert.equal(await page.locator('.add-place').innerText(), append ? 'Setup 1 · At end' : 'Setup 1 · After First cut');
      await page.locator('.cmdrow .kindpick').filter({hasText:'Finish faces'}).click();
      await page.locator('.method .kindpick').filter({hasText:'Flat finish'}).click();
      const preview = await previewStarted(page);
      const draft = await jobWhen(page, url, preview.jobId, j => j.setups[0].ops.length === 3);
      const order = draft.setups[0].ops.map(o => o.id);
      assert.equal(order[0], op.id);
      assert.equal(order[append ? 1 : 2], second);
      await discardPreview(page, url, preview);
    }
  } finally {
    await browser.close();
  }
});

test('a new toolpath offers the job cutter without choosing it or moving the header controls', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, start} = await cube(page, {kind:'facing', toolId:'em6', name:'First cut'});
    const tool = start.toolLibrary.find(t => t.id === 'em6');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/First cut/}).dblclick();
    const kind = page.getByRole('button', {name:'Change toolpath kind'});
    // Measure the existing operation's button once it is reachable.
    await kind.click({trial:true});
    const before = await kind.boundingBox();
    await page.locator('.addrow').first().click();
    await page.locator('.cmdrow .kindpick').filter({hasText:'Finish faces'}).click();
    await page.locator('.method .kindpick').filter({hasText:'Flat finish'}).click();
    const reuse = page.getByRole('group', {name:'In this job'}).getByRole('button');
    await reuse.waitFor();
    assert.match(await page.locator('.toolpick').innerText(), /No tool yet/);
    assert.equal(await reuse.count(), 1);
    assert.ok((await reuse.innerText()).includes(`T${tool.number} ·`));
    assert.equal((await kind.boundingBox()).x, before.x);
    await reuse.click();
    await page.getByRole('tab', {name:'Tool', exact:true}).click();
    await page.waitForFunction((n) => document.querySelector('.toolpick')?.textContent.includes(`T${n} ·`), tool.number);
    assert.equal(await page.getByRole('dialog', {name:'Tool library'}).count(), 0);
    await page.getByRole('tab', {name:'Geometry', exact:true}).click();
    await page.getByRole('button', {name:'Selection', exact:true}).click();
    await page.locator('.geo-choice').getByRole('button', {name:'Floor faces', exact:true}).click();
    await page.getByRole('button', {name:'Add face set'}).waitFor();
    assert.equal((await kind.boundingBox()).x, before.x);
  } finally {
    await browser.close();
  }
});

test('completing a draft pocket reports planning while its automatic enable is in flight', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await sample(page, {kind:'facing', name:'Face stock', toolId:'em6'},
      '../../../fixtures/coupons/pocket.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.locator('.addrow').first().click();
    await page.getByRole('searchbox', {name:'Search toolpaths'}).fill('Adaptive Roughing');
    await page.locator('.method .kindpick').filter({hasText:'Adaptive Roughing'}).click();
    const preview = await previewStarted(page);
    await page.getByRole('group', {name:'In this job'}).getByRole('button').click();
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      const op = S.doc.ops.get(S.selected);
      return op?.kind === 'adaptive' && op.toolId === 'em6' && op.enabled === false && !S.job.planning;
    });
    const {id, name} = await page.evaluate(() => {
      const {S} = window.__workbench;
      const op = S.doc.ops.get(S.selected);
      return {id:op.id, name:op.name};
    });
    const editor = page.getByRole('dialog', {name, exact:true});
    const switchedOff = editor.getByText('This toolpath is switched off.', {exact:true});
    await editor.getByRole('tab', {name:'Geometry', exact:true}).click();
    await editor.getByRole('button', {name:'Selection', exact:true}).click();
    await editor.getByRole('button', {name:'Pockets', exact:true}).click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.some(feature => feature.floorFaces?.length);
    });
    const {x, y, pocket} = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect();
      const x = r.left + r.width / 2 - (viewport.camera.view?.offsetX ?? 0);
      const y = r.top + r.height / 2 - (viewport.camera.view?.offsetY ?? 0);
      const face = viewport.pick(x, y).face;
      return {x, y, pocket:S.features.get(viewport.active).find(f => f.floorFaces?.includes(face))?.id};
    });
    assert.ok(pocket, 'the viewport hit must be the recognized pocket');

    const endpoint = new URL(`/api/jobs/${preview.jobId}/commands`, url).href;
    const commandOf = request => request.method() === 'POST' && request.url() === endpoint &&
      request.postDataJSON()?.commands?.find(command => command.target === id && command.body?.targets?.features?.length);
    const release = Promise.withResolvers();
    await page.route(endpoint, async route => {
      if (commandOf(route.request())) await release.promise;
      await route.continue();
    });
    try {
      const [request] = await Promise.all([page.waitForRequest(r => Boolean(commandOf(r))), page.mouse.click(x, y)]);
      await editor.getByRole('button', {name:/^Stop cutting Pocket/}).waitFor();
      const command = commandOf(request);
      assert.deepEqual(command.body.targets.features, [pocket]);
      assert.equal(command.body.enabled, true, 'the picked target and automatic enable are one command');
      assert.equal(await page.evaluate(id => window.__workbench.S.doc.ops.get(id).enabled, id), false,
        'the browser still holds the incomplete server draft while its last input is pending');
      assert.equal(await switchedOff.count(), 0);
      await editor.getByText('Draft · Planning', {exact:true}).waitFor();
    } finally {
      release.resolve();
    }

    const find = job => job.setups[0].ops.find(op => op.id === id);
    await jobWhen(page, url, preview.jobId, job => find(job)?.status === 'generated');
    await page.locator('.pickchip').getByRole('button', {name:'Done', exact:true}).click();
    await applyPreview(page, url, preview);
    await editor.waitFor({state:'hidden'});
    await page.locator('.orow').filter({has:page.getByText(name, {exact:true})}).dblclick();
    await editor.getByRole('button', {name:'Switch off', exact:true}).click();
    await jobWhen(page, url, jobId, job => find(job)?.enabled === false);
    await switchedOff.waitFor();
    await editor.getByRole('button', {name:'Switch on', exact:true}).waitFor();
  } finally {
    await browser.close();
  }
});

test('Adaptive Roughing accepts Reserve holes while Setup model is planning and keeps it after Apply and reload', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await sample(page, {kind:'facing', name:'First cut', toolId:'em6'},
      '../../../fixtures/coupons/pocket-hole.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.locator('.addrow').first().click();
    await page.getByRole('searchbox', {name:'Search toolpaths'}).fill('Adaptive Roughing');
    await page.locator('.method .kindpick').filter({hasText:'Adaptive Roughing'}).click();
    const preview = await previewStarted(page);
    await page.getByRole('group', {name:'In this job'}).getByRole('button').click();
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      const op = S.doc.ops.get(S.selected);
      return op?.kind === 'adaptive' && op.toolId === 'em6' && op.enabled === false && !S.job.planning;
    });
    const id = await page.evaluate(() => window.__workbench.S.selected);
    await page.getByRole('tab', {name:'Heights', exact:true}).click();
    const retraction = page.getByLabel('Between passes', {exact:true});
    assert.equal(await retraction.inputValue(), '');
    assert.equal(await retraction.locator('option:checked').textContent(), 'Follow toolpath linking');
    const geometry = page.getByRole('tab', {name:'Geometry', exact:true});
    await geometry.click();
    const scope = page.getByRole('button', {name:'Setup model', exact:true});
    await page.getByRole('button', {name:'Selection', exact:true}).click();
    await page.getByRole('button', {name:'Pockets', exact:true}).waitFor();
    await scope.hover();
    const tip = page.getByRole('tooltip').filter({hasText:'extra stock'});
    await tip.locator('svg').waitFor();
    assert.equal(await scope.getAttribute('aria-describedby'), await tip.getAttribute('id'));
    const reserve = page.getByRole('checkbox', {name:'Reserve holes', exact:true});
    assert.equal(await reserve.isChecked(), false);

    // Keep the real command response on screen even on a fast host. Only
    // delay the next job read, so the second edit reaches the real server.
    const release = Promise.withResolvers();
    await page.route(`**/api/jobs/${preview.jobId}`, async route => {
      if (route.request().method() === 'GET') await release.promise;
      await route.continue();
    });
    try {
      await scope.click();
      await page.waitForFunction(id => {
        const {S} = window.__workbench;
        const op = S.doc.ops.get(id);
        return S.job.planning && op?.status === 'planning' && op.targets?.whole && !S.pending.has(id);
      }, id);
      assert.ok(await reserve.isVisible(), 'the first plan keeps Reserve holes editable');
      await page.getByRole('button', {name:'Boundary', exact:true}).click();
      await page.getByText('Boundary settings', {exact:true}).click();
      await page.getByLabel('Limit', {exact:true}).click({trial:true});
      const avoid = page.getByRole('button', {name:'Pick on the part', exact:true});
      await avoid.click();
      await page.waitForFunction(id => window.__workbench.S.live?.op === id, id);
      await page.keyboard.press('Escape');
      await avoid.waitFor();
      const [edit] = await Promise.all([
        page.waitForResponse(r => r.request().method() === 'PATCH' && r.url().endsWith(`/ops/${id}`)),
        reserve.check(),
      ]);
      await expectOk(edit);
    } finally {
      release.resolve();
    }
    const find = job => job.setups[0].ops.find(op => op.id === id);
    const rough = find(await jobWhen(page, url, preview.jobId));
    assert.equal(rough.params.reserveHoles.value, true);
    assert.equal(rough.params.reserveHoles.source, 'override');
    assert.deepEqual(rough.targets, {whole:true});
    assert.equal(find(await assertBaseUntouched(page, url, preview)), undefined);
    await applyPreview(page, url, preview);
    const saved = settingsOf(await documentOf(page, url, jobId), id);
    assert.equal(saved.reserveHoles, true);
    assert.equal(saved.heights?.retraction, undefined);
    await page.reload();
    await page.locator('.orow').filter({hasText:rough.name}).dblclick();
    await geometry.click();
    assert.equal(await scope.getAttribute('aria-pressed'), 'true');
    assert.ok(await reserve.isChecked());
  } finally {
    await browser.close();
  }
});

test('Adaptive Geometry isolates the three pick roles and discards their changes together', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'adaptive', name:'Rough cube', toolId:'em6', targets:{whole:true}});
    const original = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Rough cube/}).dblclick();
    await page.getByRole('tab', {name:'Geometry', exact:true}).click();
    const roles = page.locator('.geometry-roles');
    const machining = roles.getByRole('button', {name:'Machining area', exact:true});
    const stock = roles.getByRole('button', {name:'Stock contours', exact:true});
    const boundary = roles.getByRole('button', {name:'Boundary', exact:true});
    const chip = page.locator('.pickchip');
    const selection = page.getByRole('group', {name:'Geometry selection', exact:true});
    const top = async () => {
      await page.waitForFunction(() => {
        const {S, viewport} = window.__workbench;
        return S.features.get(viewport.active)?.length > 0;
      });
      return page.evaluate(() => {
        const {S, viewport} = window.__workbench;
        const {min, max} = S.job.setups[0].partBounds;
        const point = viewport.project([(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, max[2]]);
        const r = viewport.canvas.getBoundingClientRect();
        return {x:r.left + point.x, y:r.top + point.y};
      });
    };
    const pickTop = async () => {
      const {x, y} = await top();
      await page.mouse.move(x, y);
      await page.mouse.click(x, y);
    };
    assert.equal(await machining.getAttribute('aria-expanded'), 'true');
    assert.equal(await stock.getAttribute('aria-expanded'), 'false');
    assert.equal(await boundary.getAttribute('aria-expanded'), 'false');
    await roles.getByRole('button', {name:'Selection', exact:true}).click();
    await roles.getByRole('button', {name:'Faces', exact:true}).click();
    await chip.filter({hasText:'Picking faces'}).waitFor();
    await pickTop();
    assert.match(await chip.innerText(), /1 picked/);
    await stock.click();
    await chip.waitFor({state:'hidden'});
    assert.equal(await machining.getAttribute('aria-expanded'), 'true');
    assert.equal(await stock.getAttribute('aria-expanded'), 'true');
    await roles.getByRole('button', {name:'Resume picking', exact:true}).waitFor();
    await selection.getByRole('button', {name:'Cancel', exact:true}).click();
    await roles.getByRole('button', {name:'Pick contour', exact:true}).click();
    await chip.filter({hasText:'Picking stock contours'}).waitFor();
    await pickTop();
    const preview = await previewStarted(page);
    const current = job => job.setups[0].ops[0];
    const outlined = current(await jobWhen(page, url, preview.jobId, job => current(job).targets?.stockChains?.length));
    assert.equal(outlined.targets.whole, true);
    assert.ok(outlined.targets.stockChains[0].edges.length > 1);
    await boundary.click();
    await chip.waitFor({state:'hidden'});
    assert.equal(await stock.getAttribute('aria-expanded'), 'true');
    await roles.getByRole('button', {name:'Pick loop', exact:true}).click();
    await chip.filter({hasText:'Pick boundary loop'}).waitFor();
    await pickTop();
    const limited = current(await jobWhen(page, url, preview.jobId, job => current(job).params.boundary?.value?.source?.kind === 'edgeLoop'));
    assert.deepEqual(limited.targets, outlined.targets);
    assert.equal(limited.params.boundary.value.mode, 'inside');
    await roles.getByLabel('Tool containment', {exact:true}).selectOption('center');
    await jobWhen(page, url, preview.jobId, job => current(job).params.boundary?.value?.mode === 'center');
    await set(roles.getByLabel('Additional offset', {exact:true}), 0.1);
    const adjusted = current(await jobWhen(page, url, preview.jobId, job => {
      const boundary = current(job).params.boundary?.value;
      return boundary?.mode === 'center' && boundary.offset === 0.1;
    }));
    assert.deepEqual(adjusted.params.boundary.value.source, limited.params.boundary.value.source);
    assert.deepEqual(adjusted.targets, outlined.targets);
    await assertBaseUntouched(page, url, preview, original);
    await discardPreview(page, url, preview);
    assert.deepEqual(await documentOf(page, url, jobId), original);
  } finally {
    await browser.close();
  }
});

test('flat finish can fit and clear a boundary box independently of its floor selection', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'flatFinish', name:'Finish cube', toolId:'em6', targets:{whole:true}});
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Finish cube/}).dblclick();
    await page.getByRole('tab', {name:'Geometry', exact:true}).click();
    const roles = page.locator('.geometry-roles');
    await roles.getByRole('button', {name:'Boundary', exact:true}).click();
    await roles.getByRole('button', {name:'Fit box', exact:true}).click();
    await page.locator('.pickchip').filter({hasText:'Fit boundary box'}).waitFor();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.length > 0;
    });
    const {x, y} = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const {min, max} = S.job.setups[0].partBounds;
      const p = viewport.project([0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1]), max[2]]);
      const canvas = viewport.canvas.getBoundingClientRect();
      return {x:canvas.left + p.x, y:canvas.top + p.y};
    });
    await page.mouse.click(x, y);
    const preview = await previewStarted(page);
    const current = job => job.setups[0].ops[0];
    const boxed = current(await jobWhen(page, url, preview.jobId,
      job => current(job).params.containment?.value?.edges?.length));
    assert.equal(boxed.targets.whole, true);
    assert.equal(boxed.params.boundary?.value ?? null, null);
    await roles.getByRole('button', {name:'None', exact:true}).click();
    const cleared = current(await jobWhen(page, url, preview.jobId,
      job => !current(job).params.containment?.value));
    assert.deepEqual(cleared.targets, boxed.targets);
    await discardPreview(page, url, preview);
  } finally {
    await browser.close();
  }
});

test('Adaptive return feed inherits cutting feed, persists a pin, and clears back to inheritance', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await sample(page, {
      kind:'adaptive', name:'Rough pocket', toolId:'em6', targets:{whole:true},
    }, '../../../fixtures/coupons/pocket.step');
    const key = 'noEngagementFeed', native = 'no_engagement_feed_mm_min';
    const params = job => job.setups[0].ops.find(row => row.id === op.id).params;
    const savedOp = async () => {
      const saved = await (await expectOk(await page.request.get(new URL(`/api/jobs/${jobId}/file`, url).href))).json();
      return saved.engine.operations.find(row => row.id === op.id);
    };
    const originalFeed = op.params.feed.value;
    const recipe = (await savedOp()).recipe;
    assert.ok(recipe?.feed > 0);
    assert.equal(op.params[key].value, originalFeed);
    assert.equal(op.params[key].source, 'calc');
    assert.equal(op.params.stayDown.value, 30);

    const linking = page.getByRole('tab', {name:'Linking', exact:true});
    const feed = page.getByLabel('No-engagement feed', {exact:true});
    const field = page.locator('.fld').filter({has:feed});
    const open = async () => {
      await page.getByRole('button', {name:/Rough pocket/}).dblclick();
      await linking.click();
    };
    await page.goto(`${url}#job=${jobId}`);
    await open();
    await shows(page, feed, String(originalFeed));
    await field.getByText('mm/min · auto', {exact:true}).waitFor();
    await field.hover();
    const help = page.getByRole('tooltip').filter({hasText:'fastest of the cutting, lead-in and lead-out feeds'});
    await help.locator('svg').waitFor();
    assert.equal(await feed.getAttribute('aria-describedby'), await help.getAttribute('id'));
    const pin = Math.round(originalFeed * 0.8);
    await set(feed, pin);
    const first = await previewStarted(page);
    await jobWhen(page, url, first.jobId, job => params(job)[key]?.value === pin);
    await applyPreview(page, url, first);
    assert.equal(settingsOf(await documentOf(page, url, jobId), op.id)[key], pin);
    assert.deepEqual((await savedOp()).recipe, recipe);

    await page.reload();
    await open();
    await shows(page, feed, String(pin));
    await page.getByRole('tab', {name:'Tool', exact:true}).click();
    const cutting = Math.round(originalFeed * 0.9);
    await set(page.getByLabel('Cutting', {exact:true}), cutting);
    const second = await previewStarted(page);
    const pinned = params(await jobWhen(page, url, second.jobId, job => params(job).feed?.value === cutting))[key];
    assert.equal(pinned.value, pin);
    assert.equal(pinned.calc, cutting);
    await linking.click();
    await shows(page, feed, String(pin));
    await set(feed, '');
    await jobWhen(page, url, second.jobId, job => params(job)[key]?.source === 'calc');
    await shows(page, feed, String(cutting));
    await set(feed, pin);
    await jobWhen(page, url, second.jobId, job => params(job)[key]?.source === 'override');
    await field.getByRole('button', {name:`Back to ${cutting} mm/min`}).click();
    await jobWhen(page, url, second.jobId, job => params(job)[key]?.source === 'calc');
    await page.getByRole('tab', {name:'Heights', exact:true}).click();
    const retraction = page.getByLabel('Between passes', {exact:true});
    await retraction.selectOption('minimum');
    await jobWhen(page, url, second.jobId, job => params(job).heights?.value?.retraction === 'minimum');
    await linking.click();
    await shows(page, page.getByLabel('Stay down within', {exact:true}), '');
    const applied = await applyPreview(page, url, second);
    assert.equal(params(applied)[key].value, cutting);
    const saved = settingsOf(await documentOf(page, url, jobId), op.id);
    assert.equal(saved[key], undefined);
    assert.equal(saved.heights?.retraction, 'minimum');
    const reset = await savedOp();
    assert.equal(reset.overrides?.[native], undefined);
    assert.deepEqual(reset.recipe, recipe);
    await page.reload();
    await open();
    await page.getByRole('tab', {name:'Heights', exact:true}).click();
    assert.equal(await retraction.inputValue(), 'minimum');
  } finally {
    await browser.close();
  }
});

for (const recognized of [true, false]) test(`Pockets reports ${recognized ? 'a recognized pocket' : 'a single face'}, then Avoid counts its own selections`, {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const add = {kind:'adaptive', name:'Rough pocket', toolId:'em6'};
    const {jobId, op} = recognized
      ? await sample(page, add, '../../../fixtures/coupons/pocket.step')
      : await cube(page, add);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Rough pocket/}).dblclick();
    await page.getByRole('tab', {name:'Geometry', exact:true}).click();
    await page.getByRole('button', {name:'Selection', exact:true}).click();
    const pockets = page.getByRole('button', {name:'Pockets', exact:true});
    await pockets.click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.has(viewport.active);
    });
    // Pick the floor or, on the cube, the top face (canvas centre hits a side).
    const {x, y, face, pocket} = await page.evaluate((recognized) => {
      const {S, viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect();
      const features = S.features.get(viewport.active);
      const points = features.flatMap(f => f.points ?? []);
      const mid = i => (Math.min(...points.map(p => p[i])) + Math.max(...points.map(p => p[i]))) / 2;
      const aim = recognized ? {x:r.width / 2 - (viewport.camera.view?.offsetX ?? 0), y:r.height / 2 - (viewport.camera.view?.offsetY ?? 0)}
        : viewport.project([mid(0), mid(1), Math.max(...points.map(p => p[2]))]);
      const x = r.left + aim.x, y = r.top + aim.y;
      const face = viewport.pick(x, y).face;
      return {x, y, face, pocket:features.find(f => f.floorFaces?.includes(face))?.id};
    }, recognized);
    assert.equal(!!pocket, recognized);
    const chip = page.locator('.pickchip');
    const count = chip.locator('small');
    const row = recognized ? page.getByRole('button', {name:/^Stop cutting Pocket/})
      : page.getByRole('button', {name:'Edit 1 face', exact:true});
    const picked = recognized ? '1 picked' : '1 face picked';
    await page.mouse.click(x, y);
    await row.waitFor();
    assert.equal(await count.innerText(), picked);
    assert.equal(await chip.locator('b').innerText(), 'Picking pockets');
    assert.equal(await pockets.getAttribute('aria-pressed'), 'true');
    assert.equal(await page.getByRole('button', {name:'Faces', exact:true}).getAttribute('aria-pressed'), 'false');
    const preview = await previewStarted(page);
    const kind = recognized ? 'features' : 'faces';
    const planned = await jobWhen(page, url, preview.jobId, j => j.setups[0].ops[0].targets?.[kind]?.length);
    const targets = planned.setups[0].ops[0].targets;
    if (recognized) {
      assert.deepEqual(targets.features, [pocket]);
      assert.ok(!targets.faces?.length);
    } else {
      assert.deepEqual(targets.faces, [face]);
      assert.ok(!targets.features?.length);
    }
    assert.equal(await count.innerText(), picked);
    await chip.getByRole('button', {name:'Done'}).click();
    await page.getByRole('button', {name:'Pick on the part'}).click();
    assert.equal(await count.innerText(), 'Nothing picked');
    const release = Promise.withResolvers();
    await page.route(`**/ops/${op.id}`, async route => {
      await release.promise;
      await route.continue();
    }, {times:1});
    try {
      await page.mouse.click(x, y);
      await page.getByLabel('Clearance', {exact:true}).waitFor();
      assert.equal(await count.innerText(), '1 picked');
      assert.ok(await row.isVisible(), 'the independent machining selection remains');
    } finally {
      release.resolve();
    }
    await discardPreview(page, url, preview);
  } finally {
    await browser.close();
  }
});

test('roughing stepover sets the bite until an independent limit is pinned', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await sample(page, {kind:'adaptive', name:'Rough pocket', toolId:'em6'},
      '../../../fixtures/coupons/pocket.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Rough pocket/}).dblclick();
    await page.getByRole('tab', {name:'Passes', exact:true}).click();
    const step = page.getByLabel('Stepover', {exact:true});
    const bite = page.getByLabel('Radial engagement', {exact:true});
    const limit = page.getByText('Radial engagement limits stepover to 0.6 mm', {exact:true});
    await set(step, 1.2);
    const preview = await previewStarted(page);
    await shows(page, bite, '20');
    await set(bite, 10);
    await limit.waitFor();
    assert.ok((await step.getAttribute('aria-describedby')).split(' ').includes(await limit.getAttribute('id')));
    assert.equal(await step.inputValue(), '1.2');
    await set(step, 1.5);
    await page.getByRole('button', {name:'Back to 25 %', exact:true}).click();
    await shows(page, bite, '25');
    await limit.waitFor({state:'hidden'});
    const order = page.getByLabel('Roughing order', {exact:true});
    const actual = page.getByText('Level first · no depth-first candidates', {exact:true});
    await order.selectOption('compare');
    await actual.waitFor();
    assert.equal(await order.inputValue(), 'compare');
    await order.selectOption('levelFirst');
    await actual.waitFor({state:'hidden'});
    await applyPreview(page, url, preview);
    const saved = settingsOf(await documentOf(page, url, jobId), op.id);
    assert.equal(saved.stepover, 1.5);
    assert.ok(!('radialEngagementPct' in saved));
  } finally {
    await browser.close();
  }
});

test('Face Contours keeps its picks, undo and explicit confirmation in a short panel', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    await page.setViewportSize({width:1100, height:480});
    const {jobId} = await cube(page, {kind:'contour', name:'Rims', toolId:'em6'});
    const original = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Rims/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    await page.getByRole('button', {name:'Selection', exact:true}).click();
    await page.getByRole('button', {name:'Face Contours', exact:true}).click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.length && S.geometryEditors.get(S.selected)?.editor.draft?.kind === 'faceContours';
    });
    const filter = page.getByLabel('Loops', {exact:true});
    const selection = page.getByRole('group', {name:'Geometry selection', exact:true});
    const confirm = selection.getByRole('button', {name:'Add Face Contours', exact:true});
    assert.equal(await confirm.isDisabled(), true);
    // Deliver a viewport pick and a filter change before Preact commits
    // another render. The select still has the previous render's handler.
    const picked = await filter.evaluate((select) => {
      const {S, viewport} = window.__workbench;
      const {min, max} = S.job.setups[0].partBounds;
      const top = viewport.project([(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, max[2]]);
      const r = viewport.canvas.getBoundingClientRect();
      const detail = {x:r.left + top.x, y:r.top + top.y};
      viewport.dispatchEvent(new CustomEvent('click', {detail}));
      const faces = S.geometryEditors.get(S.selected).editor.draft.faces;
      select.value = 'outer';
      select.dispatchEvent(new Event('change', {bubbles:true}));
      return faces;
    });
    assert.equal(picked.length, 1);
    const state = () => page.evaluate(() => {
      const {faces, loops} = window.__workbench.S.geometryEditors.get(window.__workbench.S.selected).editor.draft;
      return {faces, loops};
    });
    assert.deepEqual(await state(), {faces:picked, loops:'outer'});
    await page.getByRole('button', {name:'Undo pick'}).click();
    assert.deepEqual(await state(), {faces:[], loops:'outer'});
    assert.equal(await confirm.isDisabled(), true);
    await page.getByRole('button', {name:'Redo pick'}).click();
    await filter.selectOption('all');
    assert.deepEqual(await state(), {faces:picked, loops:'all'});
    assert.equal(await selection.getByRole('status').textContent(), 'Selection pending');
    assert.equal(await shownPreview(page), null);
    const before = await confirm.boundingBox();
    const scrolled = await page.locator('.right .pbody').evaluate(el => {
      el.scrollTop = el.scrollHeight;
      return el.scrollTop;
    });
    assert.ok(scrolled > 0, 'the geometry options extend below the short panel');
    assert.deepEqual(await confirm.boundingBox(), before);
    await page.mouse.click(before.x + before.width / 2, before.y + before.height / 2);
    const preview = await previewStarted(page);
    const saved = await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return S.geometryEditors.get(S.selected)?.editor.draft?.message || !S.geometryEditors.get(S.selected)?.editor.draft;
    });
    assert.equal(await saved.jsonValue(), true);
    const changed = await jobWhen(page, url, preview.jobId, (job) => job.setups[0].ops[0].targets?.faceContours?.faces?.length === 1);
    assert.equal(changed.setups[0].ops[0].targets.faceContours.loops, 'all');
    await selection.waitFor({state:'detached'});
    // A saved recipe used to hide every other selection method. Trying a
    // different method can be cancelled without deleting the saved recipe.
    const choices = page.locator('.pbody .geo-choice');
    for (const name of ['Edges','Wall faces']) {
      await choices.getByRole('button', {name, exact:true}).click();
      const replace = selection.getByRole('button', {name:'Replace Face Contours', exact:true});
      await replace.waitFor();
      assert.equal(await replace.isDisabled(), true);
      await selection.getByRole('button', {name:'Cancel', exact:true}).click();
      await selection.waitFor({state:'detached'});
      assert.equal(await choices.getByRole('button', {name:'Face Contours', exact:true}).getAttribute('aria-pressed'), 'true');
    }
    assert.equal(await page.evaluate(() => window.__workbench.S.job.rev), changed.rev);
    await assertBaseUntouched(page, url, preview, original);
  } finally {
    await browser.close();
  }
});

test('adding the last coplanar face keeps the draft commit target in place', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await sample(page, {kind:'flatFinish', name:'Pads', toolId:'em6',
      targets:{faces:['face-6','face-28']}}, '../../../samples/bracket.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Pads/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    const extra = page.getByRole('button', {name:'Add 1 coplanar face', exact:true});
    const editFloor = page.getByRole('button', {name:/^Edit Floor · 2 faces(?: · |$)/});
    const selection = page.getByRole('group', {name:'Geometry selection', exact:true});
    const apply = selection.getByRole('button', {name:'Preview changes', exact:true});
    await extra.hover();
    assert.deepEqual(await page.evaluate(() => window.__workbench.S.geoHover.faces), ['face-26']);
    await editFloor.waitFor();
    await extra.click();
    assert.equal(await page.locator('.geo-item.draft .tally-count').textContent(), '3 faces');
    assert.equal(await page.evaluate(() => window.__workbench.S.preview), null);
    await selection.getByRole('button', {name:'Cancel', exact:true}).click();
    await editFloor.waitFor();
    await extra.click();
    await page.getByRole('button', {name:'Undo pick'}).click();
    await extra.waitFor();
    const before = await apply.boundingBox();
    await extra.click();
    await extra.waitFor({state:'detached'});
    assert.deepEqual(await apply.boundingBox(), before);
    await page.mouse.click(before.x + before.width / 2, before.y + before.height / 2);
    const preview = await previewStarted(page);
    const changed = await jobWhen(page, url, preview.jobId, (j) => j.setups[0]?.ops[0]?.targets?.faces?.length === 3);
    assert.deepEqual(changed.setups[0].ops[0].targets.faces.slice().sort(), ['face-26','face-28','face-6']);
  } finally {
    await browser.close();
  }
});

test('Adaptive floor picks stay with their toolpath across operation switches', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op:rough} = await cube(page, {kind:'adaptive', name:'First roughing', toolId:'em6'});
    const jobUrl = new URL(`/api/jobs/${jobId}`, url).href;
    await expectOk(await page.request.post(`${jobUrl}/ops`, {data:{
      kind:'adaptive', setup:'top', name:'Second roughing', toolId:'em6',
    }}));
    const start = await jobWhen(page, url, jobId, (job) => job.setups[0].ops.length === 2);
    const second = start.setups[0].ops.find(({id}) => id !== rough.id);
    const original = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    const open = async (name) => {
      await page.getByRole('button', {name}).dblclick();
      await page.getByRole('tab', {name:'Geometry', exact:true}).click();
      await page.getByRole('button', {name:'Selection', exact:true}).click();
    };
    const startSet = () => page.locator('.geo-choice').getByRole('button', {name:'Faces', exact:true}).click();
    const selection = page.getByRole('group', {name:'Geometry selection', exact:true});
    const draft = () => page.evaluate(() => {
      const {S} = window.__workbench;
      return S.geometryEditors.get(S.selected)?.editor.draft ?? null;
    });
    await open(/First roughing/);
    await page.locator('#cube [data-v=top]').click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.length > 0;
    });
    await startSet();
    const [x, y] = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const {min, max} = S.job.setups[0].partBounds;
      const p = viewport.project([(min[0] + max[0]) / 2, (min[1] + max[1]) / 2, max[2]]);
      const r = viewport.canvas.getBoundingClientRect();
      return [r.left + p.x, r.top + p.y];
    });
    await page.mouse.click(x, y);
    const first = await draft();
    assert.equal(first.faces.length, 1);

    await open(/Second roughing/);
    assert.equal(await draft(), null);
    await startSet();
    await page.mouse.click(x, y);
    const secondDraft = await draft();
    assert.equal(secondDraft.faces.length, 1);
    await open(/First roughing/);
    assert.deepEqual(await draft(), first);
    await page.getByRole('button', {name:'Undo pick'}).click();
    assert.deepEqual((await draft()).faces, []);
    await page.getByRole('button', {name:'Redo pick'}).click();
    assert.deepEqual((await draft()).faces, first.faces);
    await open(/Second roughing/);
    assert.deepEqual(await draft(), secondDraft);
    await selection.getByRole('button', {name:'Cancel', exact:true}).click();
    assert.equal(await draft(), null);
    await open(/First roughing/);
    assert.deepEqual((await draft()).faces, first.faces);
    assert.deepEqual(await documentOf(page, url, jobId), original);
    const before = await readJob(page, url, jobId);
    assert.deepEqual([before.rev, before.planRevision], [start.rev, start.planRevision]);

    await page.getByRole('button', {name:'Apply', exact:true}).click();
    const changed = await jobWhen(page, url, jobId, (job) => job.rev > start.rev);
    const faceIds = (faces) => faces.map((face) => String(face).replace(/^face-/, ''));
    assert.deepEqual(faceIds(changed.setups[0].ops.find(({id}) => id === rough.id).targets.faces), faceIds(first.faces));
    assert.deepEqual(changed.setups[0].ops.find(({id}) => id === second.id).targets, second.targets);
  } finally {
    await browser.close();
  }
});

test('Apply from Passes saves a picked floor in one edit', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, start} = await sample(page, {kind:'flatFinish', name:'Pads', toolId:'em6',
      targets:{faces:['face-6','face-28']}}, '../../../samples/bracket.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Pads/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    await page.getByRole('button', {name:'Add 1 coplanar face', exact:true}).click();
    await page.getByRole('tab', {name:/Passes/}).click();
    const writes = [];
    page.on('request', request => {
      if (request.method() === 'POST' && new URL(request.url()).pathname.endsWith('/commands')) writes.push(request.postDataJSON());
    });
    await page.getByRole('button', {name:'Apply', exact:true}).click();
    const changed = await jobWhen(page, url, jobId, job => job.rev > start.rev);
    assert.equal(changed.rev, start.rev + 1);
    assert.deepEqual(changed.setups[0].ops[0].targets.faces.slice().sort(), ['face-26','face-28','face-6']);
    assert.equal(writes.length, 1);
    assert.equal(writes[0].commands.length, 1);
    await page.waitForFunction(() => {
      const {S} = window.__workbench;
      return !S.preview && !S.geometryEditors.get(S.selected)?.editor.draft && !S.selected;
    });
  } finally {
    await browser.close();
  }
});

test('remove a deselected floor without changing the toolpath settings', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await sample(page, {kind:'flatFinish', name:'Seats', toolId:'em6',
      targets:{faces:['face-6','face-26','face-28']}, params:{stepover:1.75,leaveWalls:0.2}}, '../../../samples/bracket.step');
    const original = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Seats/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    await page.getByRole('button', {name:'Edit Floor · 3 faces', exact:true}).click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.length && S.geometryEditors.get(S.selected)?.editor.draft?.faces.length === 3;
    });
    // The wide shoulder between two pilots in setup coordinates, projected through the current view.
    const [x,y] = await page.evaluate(() => {
      const {viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect(), p = viewport.project([102,52,-11]);
      return [r.left+p.x, r.top+p.y];
    });
    const commit = page.getByRole('button', {name:'Preview changes', exact:true});
    const fixed = await commit.boundingBox();
    await page.mouse.click(x,y);
    await page.waitForFunction(() => window.__workbench.S.geometryEditors.get(window.__workbench.S.selected)?.editor.draft?.faces.length === 2);
    assert.deepEqual(await commit.boundingBox(), fixed);
    await commit.click();
    const preview = await previewStarted(page);
    const result = await jobWhen(page, url, preview.jobId, (job) => job.setups[0].ops[0]?.targets?.faces?.length === 2);
    assert.equal(result.setups[0].ops.length, 1);
    const [kept] = result.setups[0].ops;
    assert.equal(kept.id, op.id);
    assert.deepEqual(kept.targets.faces, ['face-6','face-28']);
    assert.equal(kept.toolId, 'em6');
    assert.equal(kept.params.stepover.value, 1.75);
    assert.equal(kept.params.leaveWalls.value, 0.2);
    await assertBaseUntouched(page, url, preview, original);
    await discardPreview(page, url, preview);
    assert.deepEqual(await documentOf(page, url, jobId), original);
  } finally {
    await browser.close();
  }
});

test('a floor shows the inherited entry without starting an edit', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'flatFinish', toolId:'em6', name:'Coupon floor'});
    const before = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon floor/}).dblclick();
    await page.getByRole('tab', {name:/Linking/}).click();
    const entry = page.getByLabel('Entry', {exact:true});
    assert.equal(await entry.locator('option:checked').innerText(), 'Automatic');
    await entry.hover();
    const tip = page.getByRole('tooltip');
    await tip.locator('svg').waitFor();
    assert.equal(await tip.getAttribute('id'), await entry.getAttribute('aria-describedby'));
    await page.getByRole('tab', {name:'Passes', exact:true}).click();
    await tip.waitFor({state:'hidden'});
    assert.equal(await shownPreview(page), null);
    assert.deepEqual(await documentOf(page, url, jobId), before);
  } finally {
    await browser.close();
  }
});

test('a relative floor allowance is edited and cleared within the same shared toolpath', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, start, op} = await sample(page, {kind:'flatFinish', name:'Shared finish', toolId:'em6',
      targets:{faces:['face-6','face-26','face-28']}}, '../../../samples/bracket.step');
    const original = await documentOf(page, url, jobId);
    const groups = op.geometryGroups;
    assert.ok(groups.length > 1, JSON.stringify(groups));
    const [first, other] = groups;
    const snapshotOp = (job) => job.setups[0].ops.find((row) => row.id === op.id);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Shared finish/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    const section = page.getByRole('region', {name:'Surface Manager'});
    await section.getByText('Surface Manager', {exact:true}).click();
    const rows = section.getByRole('button', {name:/Floor.*Inherited/});
    await rows.first().click();
    const floor = section.getByRole('textbox', {name:'Additional axial stock', exact:true});
    assert.equal(Number(await floor.inputValue()), 0);
    assert.equal(await shownPreview(page), null);
    const field = await floor.elementHandle();
    const patch = Promise.withResolvers();
    const release = Promise.withResolvers();
    await page.route(`**/ops/${op.id}`, async (route) => {
      patch.resolve();
      await release.promise;
      await route.continue();
    }, {times:1});
    let preview;
    try {
      await set(floor, 0.2);
      preview = await previewStarted(page);
      await patch.promise;
      assert.ok(await field.evaluate((input) => input.isConnected && input.disabled),
        'the selected allowance field stays mounted while its save is pending');
    } finally {
      release.resolve();
    }
    const pinned = await jobWhen(page, url, preview.jobId, (job) => snapshotOp(job).groupOverrides.length === 1);
    await page.waitForFunction(({rev, jobId}) => {
      const {S} = window.__workbench;
      return S.job?.jobId === jobId && S.job.rev === rev && !S.job.planning;
    }, pinned);
    assert.ok(await field.evaluate((input) => input.isConnected && !input.disabled),
      'the same selected allowance stays mounted as its approved setting becomes explicit');
    assert.equal(pinned.setups[0].ops.length, 1);
    assert.deepEqual(snapshotOp(pinned).groupOverrides, [{selector:first.selector, params:{additionalAxialStock:0.2}}]);
    assert.equal(snapshotOp(pinned).geometryGroups.find((group) => group.order === 0).params.additionalAxialStock,
      first.inherited.additionalAxialStock + 0.2);
    assert.deepEqual(snapshotOp(pinned).geometryGroups.find((group) => JSON.stringify(group.selector) === JSON.stringify(other.selector)), other);
    await assertBaseUntouched(page, url, preview, original);
    // Clearing returns this specific feature to inheritance.
    await section.getByRole('button', {name:'Clear additional axial stock', exact:true}).click();
    await jobWhen(page, url, preview.jobId, (job) => snapshotOp(job).groupOverrides.length === 0);
    await set(floor, 0.2);
    await jobWhen(page, url, preview.jobId, (job) => snapshotOp(job).groupOverrides.length === 1);
    await applyPreview(page, url, preview);
    const saved = await documentOf(page, url, jobId);
    assert.deepEqual(saved.engine.operations.find((entry) => entry.id === op.id).groupOverrides,
      [{selector:first.selector, params:{additionalAxialStock:0.2}}]);
    await page.locator('.topbar').getByRole('button', {name:/^Undo/}).click();
    await jobWhen(page, url, jobId, (job) => job.rev === start.rev + 2);
    assert.deepEqual(await documentOf(page, url, jobId), original);
  } finally {
    await browser.close();
  }
});

test('every advertised sketch renders on a real inspector row without clipping or editing', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'flatFinish', toolId:'em6', name:'Coupon floor'});
    const before = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon floor/}).dblclick();
    await page.getByRole('tab', {name:/Linking/}).click();
    const entry = page.getByLabel('Entry', {exact:true});
    await entry.hover();
    await page.getByRole('tooltip').locator('svg').waitFor();
    // The card is generic. Exercise the complete live contract through a
    // single host field instead of requiring a job per toolpath kind.
    const result = await page.evaluate(async () => {
      const {S, redraw} = window.__workbench;
      const drawings = new Map();
      for (const k of S.manifest.kinds.values()) {
        for (const f of S.manifest.fields(k.id)) {
          for (const h of [f.help, ...Object.values(f.partHelp ?? {})]) {
            if (h?.figure) drawings.set(h.figure, h);
          }
        }
      }
      const field = S.manifest.fields('flatFinish').find(f => f.key === 'floorEntry');
      const original = field.help;
      const issues = [];
      const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const inside = (small, big) => small.top >= big.top && small.left >= big.left &&
        small.right <= big.right && small.bottom <= big.bottom;
      try {
        for (const [name, h] of drawings) {
          field.help = h;
          redraw();
          await frame();
          const card = document.querySelector('.field-help:not([hidden])');
          const svg = card?.querySelector('svg');
          if (!svg || card.querySelector('strong').textContent !== h.title) {
            issues.push(name + ' missing');
            continue;
          }
          if (!inside(card.getBoundingClientRect(), {top:0,left:0,right:innerWidth,bottom:innerHeight})) issues.push(name + ' off screen');
          for (const text of svg.querySelectorAll('text')) {
            if (!inside(text.getBoundingClientRect(), svg.getBoundingClientRect())) issues.push(name + ' clipped ' + text.textContent);
          }
          if (document.querySelector('.field-help[hidden] svg')) issues.push('hidden diagram');
        }
      } finally {
        field.help = original;
        redraw();
      }
      return {issues, drawn:[...drawings.keys()]};
    });
    assert.ok(result.drawn.includes('tabSections') && result.drawn.includes('rampDirection'));
    assert.deepEqual(result.issues, []);
    await page.keyboard.press('Escape');
    await page.getByRole('tooltip').waitFor({state:'hidden'});
    assert.equal(await shownPreview(page), null);
    assert.deepEqual(await documentOf(page, url, jobId), before);
  } finally {
    await browser.close();
  }
});

test('feed and height help follows the focused control and yields to editing', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'adaptive', toolId:'em6', name:'Coupon roughing'});
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon roughing/}).dblclick();
    await page.getByRole('tab', {name:/^Tool$/}).click();
    const ramp = page.getByLabel('Ramp', {exact:true});
    const tip = page.getByRole('tooltip');
    await ramp.hover();
    await tip.locator('svg').waitFor();
    assert.equal(await tip.getAttribute('id'), await ramp.getAttribute('aria-describedby'));
    const box = await tip.boundingBox();
    const control = await ramp.boundingBox();
    assert.ok(box.x + box.width < control.x && box.y < control.y && box.y + box.height > control.y);
    await ramp.click();
    await tip.waitFor({state:'hidden'});
    await page.getByRole('tab', {name:/Heights/}).click();
    const level = page.locator('.hrow').filter({has:page.locator('summary b', {hasText:'Bottom height'})});
    if (!await level.evaluate(el => el.open)) await level.locator('summary').click();
    const reference = level.getByLabel('From', {exact:true});
    await reference.focus();
    await tip.locator('svg').waitFor();
    assert.equal(await tip.getAttribute('id'), await reference.getAttribute('aria-describedby'));
    assert.equal(await tip.locator('strong').innerText(), 'Bottom height');
    await page.keyboard.press('Escape');
    await tip.waitFor({state:'hidden'});
    assert.equal(await shownPreview(page), null);
  } finally {
    await browser.close();
  }
});

test('inspecting the tab profiles keeps the active preview and the chosen shape', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await cube(page, {kind:'contour', toolId:'em6', name:'Coupon profile'});
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon profile/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    const tabs = page.getByRole('checkbox', {name:'Holding tabs'});
    const help = page.getByRole('tooltip');
    await tabs.hover();
    await help.waitFor();
    assert.equal(await shownPreview(page), null);
    // The checkbox follows the child job once its first edit returns.
    assert.equal(await tabs.isChecked(), false);
    await tabs.click();
    const preview = await previewStarted(page);
    await page.getByRole('checkbox', {name:'Holding tabs', checked:true}).waitFor();
    const shape = page.getByLabel('Shape', {exact:true});
    await shape.hover();
    await help.locator('svg').waitFor();
    assert.equal(await help.getAttribute('id'), await shape.getAttribute('aria-describedby'));
    assert.deepEqual(await help.locator('text').allTextContents(), await shape.locator('option').allTextContents());
    const box = await help.boundingBox();
    assert.ok(box.x >= 0 && box.x + box.width <= (await shape.boundingBox()).x);
    const value = await shape.inputValue();
    assert.ok(value);
    await page.mouse.move(100, 100);
    await shape.focus();
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('Tab');
    await help.locator('svg').waitFor();
    await page.keyboard.press('Escape');
    await help.waitFor({state:'hidden'});
    assert.ok(await shape.evaluate(el => el === document.activeElement));
    assert.equal(await shape.inputValue(), value);
    assert.equal((await shownPreview(page)).jobId, preview.jobId);
  } finally {
    await browser.close();
  }
});

test('automatic contour tabs keep their placement and live bottom reference after Apply', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, op} = await cube(page, {kind:'contour', toolId:'em6', name:'Window cut'});
    const profile = j => j.setups[0].ops.find(x => x.id === op.id);
    const edit = async () => {
      await page.goto(`${url}#job=${jobId}`);
      await page.getByRole('button', {name:/Window cut/}).dblclick();
      await page.getByRole('tab', {name:/Geometry/}).click();
    };
    await edit();
    const tabs = page.getByRole('checkbox', {name:'Holding tabs'});
    const plane = page.getByLabel('Tab plane', {exact:true});
    const placement = page.getByLabel('Placement', {exact:true});
    assert.equal(await plane.count(), 0);
    await tabs.check();
    const preview = await previewStarted(page);
    await plane.waitFor();
    assert.equal(await plane.inputValue(), 'bottom');
    await plane.selectOption('center');
    const centered = j => profile(j).readouts.heights?.bottom?.defaultFrom === 'stockCenter';
    await jobWhen(page, url, preview.jobId, centered, 80);
    await placement.selectOption('spacing');
    await page.getByRole('textbox', {name:/Distance between tabs/}).waitFor();
    assert.equal(await page.getByRole('textbox', {name:/^Count/}).count(), 0);
    await placement.selectOption('auto');
    const count = page.getByRole('textbox', {name:/^Count/});
    await set(count, 3);
    await jobWhen(page, url, preview.jobId, j => centered(j) && profile(j).params.tabCount?.value === 3, 80);
    await applyPreview(page, url, preview);
    await page.reload();
    await edit();
    assert.equal(await plane.inputValue(), 'center');
    assert.equal(await count.inputValue(), '3');
    await page.getByRole('tab', {name:/Heights/}).click();
    const bottom = page.locator('details.hrow').filter({has:page.locator('summary b', {hasText:'Bottom height'})});
    assert.equal(await bottom.getByRole('combobox', {name:'From'}).inputValue(), 'stockCenter');
    assert.match(await bottom.locator('summary').textContent(), /Default · stock center/);
    assert.equal(await page.getByRole('textbox', {name:/Breakthrough/}).count(), 0);
  } finally {
    await browser.close();
  }
});

test('manual contour tabs use the picked index and survive Apply with typed positions', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const {browser, page} = await launch();
  try {
    const step = await readFile(new URL('../../../fixtures/coupons/drilled-plate.step', import.meta.url));
    const saved = await readFile(new URL('../../../acceptance/trials/parts/replays/rotary-window-tabs.chipwise.json', import.meta.url), 'utf8');
    const opened = await expectOk(await page.request.post(new URL('/api/jobs', url).href, {multipart:{
      file:{name:'drilled-plate.step', mimeType:'application/step', buffer:step}, saved,
    }}));
    const {jobId} = await opened.json();
    const op = job => job.setups[0].ops.at(-1);
    const edit = async () => {
      await page.goto(`${url}#job=${jobId}`);
      await page.getByRole('button', {name:/Window contour · A180/}).dblclick();
      await page.getByRole('tab', {name:'Geometry'}).click();
    };
    await edit();
    const placement = page.getByLabel('Placement', {exact:true});
    await placement.selectOption('positions');
    const preview = await previewStarted(page);
    await jobWhen(page, url, preview.jobId, j => op(j).params.tabPlacement.value === 'positions', 80);
    await page.getByRole('button', {name:'Pick on the part', exact:true}).click();
    await page.getByRole('button', {name:/Picking on the part/}).waitFor();
    // The setup sees Y -15. In the opposite index the same point is Y +15.
    const {x, y} = await page.evaluate(() => {
      const {viewport} = window.__workbench;
      const p = viewport.project([1, -15, 5]), r = viewport.canvas.getBoundingClientRect();
      return {x:r.left + p.x, y:r.top + p.y};
    });
    await page.mouse.click(x, y);
    const field = name => page.getByRole('textbox', {name, exact:true});
    const picked = Number(await field('X of tab 1').inputValue());
    assert.ok(Math.abs(picked - 1) < 0.3, `perspective pick at X 1 landed at ${picked}`);
    assert.equal(Number(await field('Y of tab 1').inputValue()), 15);
    await page.getByRole('button', {name:'Add position'}).click();
    await set(field('X of tab 2'), 10);
    await set(field('Y of tab 2'), 15);
    const planned = await jobWhen(page, url, preview.jobId, j => op(j).status === 'generated' && op(j).params.tabPositions.value.length === 2, 80);
    assert.deepEqual(op(planned).params.tabPositions.value, [[picked, 15], [10, 15]]);
    await applyPreview(page, url, preview);
    await page.reload();
    await edit();
    assert.equal(await placement.inputValue(), 'positions');
    assert.equal(Number(await field('X of tab 1').inputValue()), picked);
    assert.equal(Number(await field('X of tab 2').inputValue()), 10);
  } finally {
    await browser.close();
  }
});

test('Apply refuses a preview whose job changed elsewhere, keeping that change', {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId, start, op:profile} = await cube(page, {kind:'contour', toolId:'em6', name:'Coupon profile'});
    const opOf = (job) => job.setups[0].ops.find((op) => op.id === profile.id);
    const original = await documentOf(page, url, jobId);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Coupon profile/}).dblclick();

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
    await previewFoot(page).getByRole('button', {name:'Apply', exact:true}).click();
    assert.equal((await applying).status(), 409, 'Apply refuses a preview of an older job');
    await previewFoot(page).getByRole('button', {name:'Apply', exact:true}).waitFor();
    assert.equal(await page.evaluate(() => window.__workbench.S.selected), profile.id);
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

test('an open wall chain follows the slot floor and keeps editable ends', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const {browser, page} = await launch();
  try {
    const {jobId} = await sample(page, {kind:'contour', name:'Slot walls', toolId:'em6'}, '../../../fixtures/coupons/slots.step');
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Slot walls/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    await page.getByRole('button', {name:'Selection', exact:true}).click();
    await page.getByRole('button', {name:'Edges', exact:true}).click();
    await page.getByLabel('Pick mode').selectOption('open');
    const wallMode = page.getByRole('button', {name:'Open wall chain', exact:true});
    await wallMode.waitFor();
    assert.equal(await wallMode.getAttribute('aria-pressed'), 'false');
    await page.locator('#cube [data-v=top]').click();
    // The open slot is 28 by 12, with the mouth at setup X=2.
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      const a = viewport.project([16,14,-12]), b = viewport.project([16,14,-1]);
      return S.features.get(viewport.active)?.length && Math.hypot(a.x-b.x, a.y-b.y) < 2;
    });
    // From above, the lower lip projects directly under the upper one.
    // The manual picker can reach both without panning or orbiting.
    const [edgeX, edgeY] = await page.evaluate(() => {
      const {viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect(), p = viewport.project([16,8,-12]);
      return [r.left+p.x, r.top+p.y];
    });
    await page.mouse.move(edgeX,edgeY);
    await page.locator('.lens .rung').filter({hasText:'Tab'}).waitFor();
    const aimed = () => page.evaluate(() => window.__workbench.S.geoAim.plan.path[0]);
    const first = await aimed();
    await page.keyboard.press('Tab');
    const second = await aimed();
    assert.notEqual(first, second);
    if (first === 'edge-18') await page.keyboard.press('Shift+Tab');
    assert.equal(await aimed(), 'edge-18');
    await page.mouse.click(edgeX,edgeY);
    const draft = () => page.evaluate(() => window.__workbench.S.geometryEditors.get(window.__workbench.S.selected).editor.draft);
    const firstEdge = (await draft()).chain;
    assert.deepEqual(firstEdge.edges, ['edge-18']);
    const fieldTop = () => page.getByLabel('Start extension').evaluate(el =>
      el.getBoundingClientRect().top - el.closest('.draft').getBoundingClientRect().top);
    const manualTop = await fieldTop();
    await wallMode.click();
    assert.equal(await wallMode.getAttribute('aria-pressed'), 'true');
    await page.mouse.move(edgeX,edgeY);
    const aimRun = () => page.evaluate(() => window.__workbench.S.geoAim?.wallRun?.edges ?? null);
    assert.deepEqual(await aimRun(), ['edge-20','edge-21','edge-18']);
    await page.mouse.down();
    await page.mouse.move(edgeX,edgeY + 3);
    await page.mouse.up();
    const edgeRun = (await draft()).chain;
    assert.deepEqual(edgeRun.edges, ['edge-20','edge-21','edge-18']);
    assert.deepEqual(edgeRun.waypoints, ['edge-18']);
    assert.equal(await fieldTop(), manualTop);
    assert.equal(edgeRun.side, edgeRun.reversed ? 'inside' : 'outside');
    await page.getByRole('button', {name:'Undo pick'}).click();
    assert.deepEqual((await draft()).chain, firstEdge);
    await page.getByRole('button', {name:'Redo pick'}).click();
    assert.deepEqual((await draft()).chain, edgeRun);
    await page.getByRole('group', {name:'Geometry selection', exact:true}).getByRole('button', {name:'Cancel', exact:true}).click();
    const [x,y] = await page.evaluate(() => {
      const {viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect(), p = viewport.project([16,14,-12]);
      return [r.left+p.x, r.top+p.y];
    });
    await page.getByRole('button', {name:'Edges', exact:true}).click();
    await page.getByLabel('Pick mode').selectOption('open');
    await wallMode.click();
    await page.mouse.click(x,y);
    const choice = page.getByRole('button', {name:'Open wall chain · 3 edges'});
    await choice.click();
    assert.deepEqual((await draft()).chain, {edges:['edge-20','edge-21','edge-18'], reversed:true, closed:false, side:'inside'});
    await page.getByRole('group', {name:'Geometry selection', exact:true}).getByRole('button', {name:'Cancel', exact:true}).click();
    await page.getByRole('button', {name:'Face Contours', exact:true}).click();
    await page.mouse.click(x,y);
    await choice.hover();
    assert.equal((await draft()).kind, 'faceContours');
    await choice.click();
    const chain = (await draft()).chain;
    assert.deepEqual(chain, {edges:['edge-20','edge-21','edge-18'], reversed:true, closed:false, side:'inside'});
    await page.getByRole('button', {name:'Undo pick'}).click();
    assert.deepEqual((await draft()).faces, ['face-3']);
    await page.getByRole('button', {name:'Redo pick'}).click();
    assert.deepEqual((await draft()).chain, chain);
    await set(page.getByLabel('Start extension'), 3);
    await set(page.getByLabel('End extension'), 4);
    await page.getByRole('button', {name:'Add chain', exact:true}).click();
    const preview = await previewStarted(page);
    const child = await jobWhen(page, url, preview.jobId, job => job.setups[0].ops[0].targets?.chains?.length === 1);
    const targets = child.setups[0].ops[0].targets;
    assert.ok(!targets.faceContours);
    assert.deepEqual(targets.chains, [{...chain, startExtension:3, endExtension:4}]);
    const clearance = page.getByLabel('Beyond stock bounds', {exact:true});
    await clearance.waitFor({timeout:5000});
    assert.equal(Number(await clearance.inputValue()), 0);
    await set(clearance, 2);
    await jobWhen(page, url, preview.jobId, job => job.setups[0].ops[0].params.stockExit?.value === 2);
    const applied = (await applyPreview(page, url, preview)).setups[0].ops[0];
    assert.equal(applied.params.stockExit.value, 2);
    assert.deepEqual(applied.targets, targets);
  } finally { await browser.close(); }
});

test('an unavailable WebGL context offers retry before accepting any imports', {skip:!url && 'set CHIPWISE_WB_URL'}, async () => {
  const {browser, page} = await launch();
  try {
    await page.addInitScript(() => {
      if (sessionStorage.getItem('retried')) return;
      sessionStorage.setItem('retried', 'yes');
      const get = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function(type, ...args) {
        return type.includes('webgl') ? null : get.call(this, type, ...args);
      };
    });
    await page.goto(url);
    await page.getByRole('alert').filter({hasText:'3D view unavailable'}).waitFor();
    assert.equal(await page.locator('input[type=file]').count(), 0);
    await page.getByRole('button', {name:'Retry'}).click();
    await page.getByRole('dialog', {name:'Open a part'}).waitFor();
  } finally { await browser.close(); }
});
