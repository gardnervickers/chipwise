// CHIPWISE_WB_URL points at the isolated workbench’s /wb/ URL.
import assert from 'node:assert/strict';
import { setupDraft, withBlankJob } from './blank.mjs';
import test from 'node:test';
import { discardPreview, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

const enabled = {skip:!url && 'set CHIPWISE_WB_URL', timeout:35000};
test('import and machine selection leave setup and operation choices to the user', enabled,
  () => withBlankJob('../../../samples/manifold.step', async ({page}) => {
    await page.locator('.addrow').first().click();
    await page.locator('.kindpick').first().waitFor();
  }));

test('operation rows browse on click and open a movable editor on double-click or Enter', enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId, edit}) => {
    await edit(['First face', 'Second face'].map(name =>
      ({action:'add', body:{kind:'facing', setup:'top', name, toolId:'em6'}})));
    await page.goto(`${url}#job=${jobId}`);
    const rows = page.locator('.orow');
    const first = rows.filter({hasText:'First face'});
    const second = rows.filter({hasText:'Second face'});
    const editor = page.getByRole('dialog', {name:/First face/});
    const grip = editor.getByRole('button', {name:'Move operation settings'});
    const view = page.locator('.view');
    const frame = page.locator('.op-editor');

    await first.click();
    assert.equal(await first.getAttribute('aria-pressed'), 'true');
    assert.equal(await second.getAttribute('aria-pressed'), 'false');
    assert.equal(await editor.count(), 0);
    await page.getByRole('button', {name:'Model', exact:true}).click();
    assert.equal(await page.evaluate(() => window.__workbench.viewport.modelOnly), true);
    await page.getByRole('button', {name:'Simulate', exact:true}).click();
    assert.equal(await page.evaluate(() => window.__workbench.viewport.modelOnly), false);
    const stage = await view.boundingBox();
    await first.dblclick();
    await editor.waitFor();
    const geometry = editor.getByRole('tab', {name:'Geometry', exact:true});
    assert.equal(await geometry.evaluate(el => el.scrollWidth <= el.clientWidth), true, 'the Geometry label fits');
    assert.deepEqual(await view.boundingBox(), stage, 'the editor occupies no layout column');
    const start = await frame.boundingBox();
    assert.ok(stage.x + stage.width - start.x - start.width <= 12);
    assert.ok(stage.x < start.x, 'the model has clear canvas left of the editor');
    await page.waitForFunction(() => window.__workbench.viewport.camera.view?.offsetX > 0);

    const handle = await grip.boundingBox();
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2);
    await page.mouse.down();
    await page.mouse.move(handle.x + handle.width / 2 - 90, handle.y + handle.height / 2 + 30, {steps:5});
    await page.mouse.up();
    let moved = await frame.boundingBox();
    assert.ok(moved.x < start.x - 70);
    assert.ok(moved.y >= start.y, 'the card remains inside the view when dragged');
    await grip.press('ArrowLeft');
    assert.ok((await frame.boundingBox()).x < moved.x, 'the grip also works by keyboard');
    await grip.press('Home');
    assert.equal((await frame.boundingBox()).x, start.x);

    await grip.press('Escape');
    await editor.waitFor({state:'hidden'});
    assert.equal(await first.evaluate(el => el === document.activeElement), true);
    await second.press('Enter');
    const next = page.getByRole('dialog', {name:/Second face/});
    await next.waitFor();
    await page.setViewportSize({width:680, height:740});
    await page.waitForFunction(() => window.__workbench.viewport.camera.view?.offsetY > 0);
    moved = await frame.boundingBox();
    const compact = await view.boundingBox();
    assert.ok(moved.y > compact.y + 70);
    assert.ok(moved.y + moved.height <= compact.y + compact.height);
    assert.ok(moved.x >= compact.x && moved.x + moved.width <= compact.x + compact.width);
    await next.getByRole('tab', {name:'Passes', exact:true}).click();
    await next.getByRole('button', {name:'Close (Esc)'}).click();
    await next.waitFor({state:'hidden'});
    await page.setViewportSize({width:1024, height:710});
    assert.equal(await page.getByRole('heading', {name:'Operations', exact:true})
      .evaluate(el => el.scrollWidth <= el.clientWidth), true, 'the Operations heading fits');
  }));

test('compact operation tabs open at their first controls and keep linking dependencies together',
  {...enabled, timeout:90000}, () => withBlankJob('../../../fixtures/coupons/deep-pocket.step', async ({page, jobId, edit}) => {
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:0, top:0, bottom:0}, workholding:'none'}},
      {action:'add', body:{kind:'parallel', setup:'top', toolId:'bm6', name:'Pocket finish',
        params:{stepover:1}}},
    ]);
    const op = (job) => job.setups[0].ops.find(row => row.name === 'Pocket finish');
    await jobWhen(page, url, jobId, job => op(job)?.status === 'generated', 100);
    await page.setViewportSize({width:1024, height:680});
    await page.goto(`${url}#job=${jobId}`);
    await page.locator('.orow').filter({hasText:'Pocket finish'}).dblclick();
    const editor = page.getByRole('dialog', {name:/Pocket finish/});
    const pane = editor.locator('.pbody');
    const tab = name => editor.getByRole('tab', {name, exact:true});
    const fits = () => pane.evaluate(el => el.scrollWidth <= el.clientWidth + 1);
    const scroll = () => pane.evaluate(el => el.scrollTop);
    const unitGap = input => input.evaluate(el => {
      const {paddingRight, borderRightWidth} = getComputedStyle(el);
      const valueEnd = el.getBoundingClientRect().right - parseFloat(paddingRight) - parseFloat(borderRightWidth);
      return el.parentElement.querySelector('.u').getBoundingClientRect().left - valueEnd;
    });

    await editor.getByRole('region', {name:'Feeds & speeds'}).getByLabel('Spindle', {exact:true}).waitFor();
    assert.ok(await fits(), 'Tool fits the editor without horizontal scrolling');
    await tab('Heights').click();
    const levels = editor.getByRole('region', {name:'Height levels'});
    await levels.locator('.hrow').first().waitFor();
    const clearance = levels.locator('details').filter({has:page.locator('summary b', {hasText:/^Clearance height$/})});
    const clearanceSummary = clearance.locator('summary');
    assert.equal(await clearance.getAttribute('open'), null);
    await clearanceSummary.click();
    const pick = clearance.getByRole('button', {name:'Pick on the part', exact:true});
    const picking = clearance.getByRole('button', {name:'Picking on the part…', exact:true});
    await pick.click();
    await picking.waitFor();
    await page.keyboard.press('Escape');
    await pick.waitFor();
    await pick.click();
    await picking.waitFor();
    await picking.click();
    await pick.waitFor();
    await clearanceSummary.click();
    await pick.waitFor({state:'hidden'});
    for (const row of await levels.locator('details').all()) {
      if (await row.getAttribute('open') === null) await row.locator('summary').click();
    }
    await pane.evaluate(el => { el.scrollTop = el.scrollHeight; });
    assert.ok(await scroll() > 0, 'the expanded height controls scroll within the editor');
    assert.ok(await fits(), 'Heights fits the editor without horizontal scrolling');
    await tab('Passes').click();
    const stepover = editor.getByRole('region', {name:'Cut parameters'}).getByLabel('Stepover', {exact:true});
    await stepover.waitFor();
    assert.equal(await scroll(), 0);
    assert.ok(await unitGap(stepover) >= 5, 'stepover value has space before its unit');
    assert.ok(await fits(), 'Passes fits the editor without horizontal scrolling');

    await tab('Linking').click();
    const transfers = editor.getByRole('region', {name:'Between cuts'});
    const ramps = transfers.getByRole('checkbox', {name:'Allow cutting ramps', exact:true});
    const angle = transfers.getByLabel('Ramp angle', {exact:true});
    const feed = transfers.getByLabel('Ramp feed', {exact:true});
    assert.equal(await ramps.isChecked(), false);
    assert.equal(await angle.count(), 0);
    assert.equal(await feed.count(), 0);
    await ramps.check();
    await angle.waitFor();
    await feed.waitFor();
    assert.ok(await unitGap(feed) >= 5, 'ramp feed value has space before its unit');
    const preview = await previewStarted(page);
    await jobWhen(page, url, preview.jobId, job => op(job)?.params.allowFinishRamps?.value === true);
    assert.ok(await fits(), 'expanded Linking fits the editor without horizontal scrolling');
    await discardPreview(page, url, preview);
    await angle.waitFor({state:'detached'});
    await ramps.waitFor();
    assert.equal(await ramps.isChecked(), false);
    assert.equal(await angle.count(), 0);
    assert.equal(await feed.count(), 0);
  }));

test('the workbench keeps typed text and opens setup, tool, post and shop controls', enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, job, jobId, edit}) => {
    await page.goto('about:blank');
    await edit([
      {action:'add', body:{kind:'facing', setup:'top', name:'Facing smoke', toolId:'em6'}},
    ]);

    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Facing smoke/}).dblclick();
    const spindle = page.getByLabel('Spindle', {exact:true});
    // Keep the edit incomplete while we force a redraw. A complete number can
    // legitimately start a preview before Escape on a busy browser.
    await spindle.fill('1234.');
    await page.evaluate(() => window.__workbench.redraw());
    assert.equal(await spindle.inputValue(), '1234.');
    assert.equal(await spindle.evaluate((input) => document.activeElement === input), true);
    await spindle.press('Escape');
    assert.equal(await page.evaluate(() => window.__workbench.S.preview), null);

    await page.locator('.toolpick').click();
    await page.getByRole('dialog', {name:'Tool library'}).waitFor({state:'visible'});
    await page.keyboard.press('Escape');

    await page.locator('.addrow').first().click();
    await page.locator('.kindpick').first().waitFor({state:'visible'});
    await page.locator('.srow').first().click();
    await page.locator('.srow.on').waitFor();
    const add = await setupDraft(page);
    await add.getByLabel('Model side up').selectOption('left');
    const [adding] = await Promise.all([
      page.waitForRequest((request) => request.url() === `${job}/setups` && request.method() === 'POST'),
      add.getByRole('button', {name:'Create setup', exact:true}).click(),
    ]);
    assert.deepEqual(adding.postDataJSON(), {side:'left', threeAxis:true});
    await page.locator('.srow').nth(1).waitFor();

    await page.getByRole('button', {name:'Post', exact:true}).click();
    await page.getByRole('dialog', {name:'Post G-code'}).waitFor({state:'visible'});
    await page.keyboard.press('Escape');
    await page.getByRole('button', {name:'Shop', exact:true}).click();
    await page.getByRole('dialog', {name:'Shop'}).waitFor({state:'visible'});
  }));

test('cutter recipes are copied once and Calculate only changes an explicit preview', enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, job, jobId, edit, requests}) => {
    const add = name => edit([{action:'add', body:{kind:'facing', setup:'top', name, toolId:'em6'}}]);
    const byName = (snapshot, name) => snapshot.setups[0].ops.find(op => op.name === name);
    const calls = () => requests.filter(u => u.includes('/calculate?')).length;
    await add('First pass');
    const original = await jobWhen(page, url, jobId, row => byName(row, 'First pass')?.status === 'generated', 60);
    const first = byName(original, 'First pass');
    assert.equal(first.recipe.name, 'Default');
    assert.equal(first.params.rpm.value, first.recipe.rpm);
    await page.reload();
    await page.getByRole('button', {name:/First pass/}).dblclick();
    const calculate = page.getByRole('button', {name:'Calculate…', exact:true});
    const results = page.getByRole('group', {name:'Calculated cutting values'});
    await calculate.waitFor();
    // The published replay has only the envelope. Its T number must join
    // the job's cutter library to show a fluted head and solid shank.
    await page.waitForFunction(() => window.__workbench.viewport.tool.children.length);
    assert.deepEqual(await page.evaluate(() => window.__workbench.viewport.tool.children[0].children
      .map(mesh => [mesh.geometry.type,mesh.material.transparent])), [
      ['BufferGeometry',false], ['LatheGeometry',false], ['LatheGeometry',true],
    ]);
    assert.equal(calls(), 0);
    await calculate.click();
    await results.waitFor();
    await results.getByRole('button', {name:'Cancel'}).click();
    assert.equal(calls(), 1);
    assert.equal((await (await page.request.get(job)).json()).rev, original.rev);

    await calculate.click();
    await results.getByRole('button', {name:'Use values'}).click();
    const child = await previewStarted(page);
    const preview = await jobWhen(page, url, child.jobId, row => byName(row, 'First pass')?.params.rpm.source === 'override', 60);
    assert.notEqual(byName(preview, 'First pass').params.rpm.value, first.recipe.rpm);
    await discardPreview(page, url, child);
    assert.equal((await (await page.request.get(job)).json()).rev, original.rev);

    await page.getByRole('button', {name:'Edit this tool in the Shop'}).click();
    const shop = page.getByRole('dialog', {name:'Shop'});
    const rpm = shop.getByLabel('Spindle', {exact:true});
    await rpm.fill('4150');
    await rpm.press('Enter');
    const feed = shop.getByLabel('Cutting', {exact:true});
    await feed.fill('715');
    await feed.press('Enter');
    const edited = await jobWhen(page, url, jobId, row => {
      const recipe = row.toolLibrary.find(tool => tool.id === 'em6')?.recipe;
      return recipe?.rpm === 4150 && recipe.feed === 715;
    }, 60);
    assert.deepEqual(byName(edited, 'First pass').recipe, first.recipe);
    await add('Next pass');
    const final = await jobWhen(page, url, jobId, row => byName(row, 'Next pass')?.recipe?.feed === 715, 60);
    assert.equal(byName(final, 'Next pass').params.rpm.value, 4150);
    assert.equal(byName(final, 'First pass').params.rpm.value, first.recipe.rpm);
    assert.equal(calls(), 2);
  }));

test('opening a refused cut locates the witness and switching cuts clears it', enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId, job, edit}) => {
    await edit(['Upper face', 'Lower face'].map(name =>
      ({action:'add', body:{kind:'facing', setup:'top', name, toolId:'em6'}})));
    const snapshot = await jobWhen(page, url, jobId, row => row.setups[0].ops.length === 2, 60);
    // Deliver the witness at the document boundary on every refresh. A
    // late verification read can replace a mutation of the live view model.
    const op = snapshot.setups[0].ops.find(x => x.name === 'Upper face');
    op.status = 'refused';
    op.refusal = {code:'finish_stock', title:'Too much stock for finishing',
      at:{frame:'setup', setup:snapshot.setups[0].id, xyz:[4,8,-3]}};
    await page.route(location => location.origin + location.pathname === job,
      route => route.request().method() === 'GET' ? route.fulfill({json:snapshot}) : route.continue());
    await page.reload();
    const cut = name => page.getByRole('button', {name});
    await cut(/Upper face/).waitFor();
    await page.waitForFunction(() => window.__workbench.S.timeline.spans.length > 0);
    await cut(/Upper face/).dblclick();
    const position = () => page.evaluate(() => {
      const {marker} = window.__workbench.viewport;
      return marker.visible ? marker.position.toArray() : null;
    });
    await cut('Zoom to location').waitFor();
    assert.deepEqual(await position(), [4,8,-3]);
    await cut('Zoom to location').click();
    await cut(/Lower face/).dblclick();
    assert.equal(await position(), null);
  }));

test('the refused editor explains the omission and zooms to the recorded approach', enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId, job, edit}) => {
    await edit(['Blocked pass', 'Another pass'].map(name =>
      ({action:'add', body:{kind:'facing', setup:'top', name, toolId:'em6'}})));
    const snapshot = await jobWhen(page, url, jobId, row => row.setups[0].ops.length === 2, 60);
    const op = snapshot.setups[0].ops.find(x => x.name === 'Blocked pass');
    const tip = [4,8,-3], points = [[4,0,-3], tip], contact = [4,7,-3];
    op.status = 'refused';
    op.refusal = {code:'entry_blocked', title:'Approach fails clearance', detail:'The move could not clear the fixture.',
      at:{frame:'setup', xyz:tip}, contactAt:{frame:'setup', xyz:contact},
      entryAttempt:{frame:'setup', tip, axis:[0,-1,0], points, obstacle:'fixture'},
      actions:[{label:'Review cutter…', field:'toolId'}]};
    await page.route(location => location.origin + location.pathname === job,
      route => route.request().method() === 'GET' ? route.fulfill({json:snapshot}) : route.continue());
    await page.reload();
    const cut = name => page.getByRole('button', {name});
    await cut(/Blocked pass/).waitFor();
    await page.waitForFunction(() => window.__workbench.S.timeline.spans.length > 0);
    await cut(/Blocked pass/).dblclick();
    await page.getByText(/This toolpath was omitted/).waitFor();
    await page.getByText(/The move could not clear the fixture/).waitFor();
    await page.evaluate(() => window.__workbench.viewport.setMarker([8,8,0]));
    await cut('Zoom to rejected motion').click();
    const evidence = await page.evaluate(() => {
      const [path, witness] = window.__workbench.viewport.entryAttempt.children;
      return {points:Array.from(path.geometry.attributes.position.array), contact:witness.position.toArray()};
    });
    assert.deepEqual(evidence, {points:points.flat(), contact});
    await cut('Review cutter…').click();
    await page.getByRole('dialog', {name:'Tool library'}).waitFor();
    await page.keyboard.press('Escape');
    await cut(/Another pass/).dblclick();
    assert.equal(await page.evaluate(() => window.__workbench.viewport.entryAttempt), null);
  }));
