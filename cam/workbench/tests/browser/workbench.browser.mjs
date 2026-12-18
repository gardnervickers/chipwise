// CHIPWISE_WB_URL points at the isolated workbench’s /wb/ URL.
import assert from 'node:assert/strict';
import { withBlankJob } from './blank.mjs';
import test from 'node:test';
import { discardPreview, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

const enabled = {skip:!url && 'set CHIPWISE_WB_URL', timeout:35000};
test('import and machine selection leave setup and operation choices to the user', enabled,
  () => withBlankJob('../../../samples/manifold.step', async ({page}) => {
    await page.locator('.addrow').first().click();
    await page.locator('.kindpick').first().waitFor();
  }));

test('the workbench keeps typed text and opens setup, tool, post and shop controls', enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step', async ({page, job, jobId, edit}) => {
    await page.goto('about:blank');
    await edit([
      {action:'add', body:{kind:'facing', setup:'top', name:'Facing smoke', toolId:'em6'}},
    ]);

    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button', {name:/Facing smoke/}).click();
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
    const add = page.getByLabel('Add a setup', {exact:true});
    const [adding] = await Promise.all([
      page.waitForRequest((request) => request.url() === `${job}/setups` && request.method() === 'POST'),
      add.selectOption('left'),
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
    await page.getByRole('button', {name:/First pass/}).click();
    const calculate = page.getByRole('button', {name:'Calculate…', exact:true});
    const results = page.getByRole('group', {name:'Calculated cutting values'});
    await calculate.waitFor();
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
    await cut(/Upper face/).click();
    const position = () => page.evaluate(() => {
      const {marker} = window.__workbench.viewport;
      return marker.visible ? marker.position.toArray() : null;
    });
    await cut('Zoom to location').waitFor();
    assert.deepEqual(await position(), [4,8,-3]);
    await cut('Zoom to location').click();
    await cut(/Lower face/).click();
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
    await cut(/Blocked pass/).click();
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
    await cut(/Another pass/).click();
    assert.equal(await page.evaluate(() => window.__workbench.viewport.entryAttempt), null);
  }));
