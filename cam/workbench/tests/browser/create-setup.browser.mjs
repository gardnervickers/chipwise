import assert from 'node:assert/strict';
import test from 'node:test';
import { setupDraft, withImportedJob } from './blank.mjs';
import { expectOk, jobWhen } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
const cube = '../../../fixtures/step-units/cube-mm.step';

test('Create setup keeps drafts local and commits one undoable setup after confirmation',
  {skip:!url, timeout:40000}, () => withImportedJob(cube, async ({page, job, jobId, edit}) => {
    const snapshot = async () => (await expectOk(await page.request.get(job))).json();
    await page.goto(`${url}#job=${jobId}`);
    const add = page.getByRole('button', {name:'Add setup', exact:true});
    const submit = dialog => dialog.getByRole('button', {name:'Create setup', exact:true});
    let form = await setupDraft(page);
    assert.ok(await submit(form).isDisabled());
    await form.getByRole('button', {name:'Choose machine', exact:true}).click();
    await form.waitFor({state:'hidden'});
    await page.locator('.right').getByRole('heading', {name:'Machine', exact:true}).waitFor();
    assert.equal((await snapshot()).setups.length, 0);

    await edit([{action:'settings', body:{machine:{profileId:'generic-mill'}}}]);
    await page.reload();
    const before = await snapshot();
    const sent = [];
    const isCreate = request => request.url() === `${job}/setups` && request.method() === 'POST';
    page.on('request', request => { if (isCreate(request)) sent.push(request.postDataJSON()); });

    form = await setupDraft(page);
    const side = () => form.getByLabel('Model side up', {exact:true});
    assert.equal(await side().evaluate(node => document.activeElement === node), true);
    await side().selectOption('right');
    await form.getByLabel('Workholding', {exact:true}).selectOption('plate');
    await form.getByRole('button', {name:'Cancel', exact:true}).click();
    await form.waitFor({state:'hidden'});
    assert.equal(await add.evaluate(node => document.activeElement === node), true);

    form = await setupDraft(page);
    assert.equal(await side().inputValue(), 'top');
    assert.equal(await form.getByLabel('Workholding', {exact:true}).inputValue(), 'auto');
    await side().selectOption('left');
    await page.keyboard.press('Escape');
    await form.waitFor({state:'hidden'});
    assert.equal(await add.evaluate(node => document.activeElement === node), true);
    assert.equal(sent.length, 0);
    const canceled = await snapshot();
    assert.equal(canceled.rev, before.rev);
    assert.deepEqual(canceled.history, before.history);
    assert.deepEqual(canceled.setups, []);

    form = await setupDraft(page);
    await submit(form).click();
    await form.waitFor({state:'hidden'});
    const first = await jobWhen(page, url, jobId, current => current.setups.length === 1 && !current.planning);
    assert.deepEqual(first.setups[0].frame.rotation[2], [0, 0, 1]);
    assert.equal(first.setups[0].wcs, 'G54');
    assert.equal(first.setups[0].threeAxis, true);
    assert.deepEqual(first.setups[0].ops, []);
    assert.equal(sent.length, 1);

    form = await setupDraft(page);
    const wcs = form.getByLabel('Work offset', {exact:true});
    assert.equal(await wcs.locator('option:checked').textContent(), 'Automatic (G55)');
    const offsets = await wcs.evaluate(select => Object.fromEntries(
      [...select.options].map(option => [option.value, option.disabled])));
    assert.equal(offsets.G54, true);
    await side().selectOption('bottom');
    await wcs.selectOption('G56');
    await form.getByRole('checkbox', {name:'Choose where to set zero'}).check();
    await form.getByLabel('Measured from', {exact:true}).selectOption('part');
    await form.getByLabel('X zero', {exact:true}).selectOption('center');
    await form.getByLabel('Y zero', {exact:true}).selectOption('max');
    await form.getByLabel('Z zero', {exact:true}).selectOption('partTop');
    await form.getByLabel('Workholding', {exact:true}).selectOption('none');

    const release = Promise.withResolvers();
    await page.route(`${job}/setups`, async route => {
      const response = await route.fetch();
      await release.promise;
      await route.fulfill({response});
    }, {times:1});
    try {
      await Promise.all([page.waitForRequest(isCreate), submit(form).click()]);
      await page.keyboard.press('Escape');
      assert.ok(await form.isVisible());
      assert.ok(await form.getByRole('button', {name:'Creating setup…'}).isDisabled());
      assert.ok(await form.getByRole('button', {name:'Cancel', exact:true}).isDisabled());
    } finally { release.resolve(); }
    await form.waitFor({state:'hidden'});
    const second = await jobWhen(page, url, jobId, current => current.setups.length === 2 && !current.planning);
    assert.equal(second.rev, first.rev + 1);
    assert.deepEqual(second.setups[0].frame, first.setups[0].frame);
    assert.equal(second.setups[0].wcs, first.setups[0].wcs);
    const setup = second.setups[1];
    assert.deepEqual(setup.frame.rotation[2], [0, 0, -1]);
    assert.equal(setup.wcs, 'G56');
    assert.equal(setup.workholding.value, 'none');
    assert.deepEqual(setup.setupSettings.origin, {ref:'part', x:'center', y:'max', z:'partTop'});
    assert.deepEqual(second.setups.map(item => item.ops), [[], []]);
    assert.deepEqual(sent, [
      {threeAxis:true, side:'top'},
      {threeAxis:true, side:'bottom', wcs:'G56', fixture:'none', origin:{ref:'part', x:'center', y:'max', z:'partTop'}},
    ]);
    const row = page.locator('.srow').nth(1);
    await row.waitFor();
    assert.ok(await row.evaluate(node => document.activeElement === node));
    await page.getByRole('button', {name:'Undo Add setup', exact:true}).click();
    const undone = await jobWhen(page, url, jobId, current => current.rev > second.rev && current.setups.length === 1);
    assert.equal(undone.setups[0].id, first.setups[0].id);
  }));
