import assert from 'node:assert/strict';
import test from 'node:test';
import { withImportedJob } from './blank.mjs';
import { expectOk, readJob } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
const enabled = {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000};

test('machine profiles can be drafted, copied, applied, edited and removed without changing a saved job', enabled,
  () => withImportedJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId}) => {
    const suffix = jobId.slice(0, 6);
    const flat = `Bench mill ${suffix}`;
    const rotary = `A rotary ${suffix}`;
    const shop = page.getByRole('dialog', {name:'Shop', exact:true});
    const details = shop.getByRole('region', {name:'Machine details'});
    const button = name => details.getByRole('button', {name, exact:true});
    const input = name => details.getByLabel(name, {exact:true});
    const closeShop = () => shop.getByRole('button', {name:'Close', exact:true}).click();
    const applying = () => page.waitForResponse(response =>
      response.request().method() === 'PATCH' && response.url().endsWith(`/${jobId}/settings`));
    async function openShop() {
      await page.getByRole('button', {name:'Shop', exact:true}).click();
      await shop.getByRole('tab', {name:/Machines/}).click();
      await shop.getByRole('button', {name:'New machine', exact:true}).waitFor();
    }

    await page.goto(`${url}#job=${jobId}`);
    await openShop();
    await shop.getByRole('button', {name:'New machine', exact:true}).click();
    const needs = details.getByRole('group', {name:'Required inputs'});
    const screenshots = process.env.CHIPWISE_MACHINE_SCREENSHOTS;
    await needs.getByRole('button', {name:/Base machine profile/}).click();
    assert.ok(await input('Base machine profile').evaluate(el => el === document.activeElement));
    await input('Machine name').fill('Draft with no writes');
    await button('Cancel').click();
    assert.equal(await shop.getByRole('button', {name:/Draft with no writes/}).count(), 0);

    await shop.getByRole('button', {name:'New machine', exact:true}).click();
    await input('Machine name').fill(flat);
    await input('Base machine profile').selectOption('generic-mill');
    await input('Maximum spindle speed (rpm)').fill('5000');
    await input('Minimum spindle speed (rpm)').fill('7000');
    await button('Save machine').click();
    await details.getByRole('alert').getByText(/Minimum spindle speed/).waitFor();
    await input('Minimum spindle speed (rpm)').fill('600');

    const write = '**/api/shop/machines/*';
    const failSave = route => route.fulfill({status:503, json:{error:'Test storage failure'}});
    await page.route(write, failSave);
    await button('Save machine').click();
    await details.getByRole('alert').getByText('Test storage failure').waitFor();
    assert.equal(await input('Machine name').inputValue(), flat);
    assert.equal(await input('Maximum spindle speed (rpm)').inputValue(), '5000');
    await page.unroute(write, failSave);
    await button('Save machine').click();
    await details.getByRole('heading', {name:flat, exact:true}).waitFor();

    // The job configuration chooser lists the very same saved machine.
    await closeShop();
    const flatCard = page.getByRole('complementary', {name:'Properties'}).getByRole('button', {name:new RegExp(flat)});
    const [flatApplied] = await Promise.all([applying(), flatCard.click()]);
    const flatJob = (await (await expectOk(flatApplied)).json()).job;
    assert.equal(flatJob.settings.machine.shopName, flat);
    assert.equal(flatJob.settings.machine.rpmMax, 5000);
    await openShop();

    await shop.getByRole('button', {name:/Generic 4-axis mill, A rotary table X Y Z A ·/}).click();
    assert.equal(await button('Delete machine').count(), 0);
    await button('Customize a copy').click();
    assert.equal(await input('Base machine profile').inputValue(), 'xyza-table');
    await input('Machine name').fill(rotary);
    await input('Corner blending').selectOption('tolerance');
    await needs.getByRole('button', {name:/Corner blending tolerance/}).waitFor();
    await input('Corner blending tolerance (mm)').fill('0.02');
    for (const viewport of [{width:1400, height:850}, {width:680, height:720}]) {
      await page.setViewportSize(viewport);
      assert.ok(await details.locator('form label').evaluateAll(labels =>
        labels.every(label => label.scrollWidth <= label.clientWidth + 1)),
      `visible machine labels fit at ${viewport.width}px`);
    }
    await page.setViewportSize({width:1400, height:850});
    if (screenshots) await page.screenshot({path:`${screenshots}/machine-editor.png`});
    await button('Save machine').click();
    await details.getByRole('heading', {name:rotary, exact:true}).waitFor();
    await details.getByText('X Y Z A', {exact:true}).waitFor();
    await details.getByText('Unspecified by profile', {exact:true}).waitFor();
    if (screenshots) await page.screenshot({path:`${screenshots}/machine-library.png`});

    const [applied] = await Promise.all([applying(), button('Use for this job').click()]);
    const selected = (await (await expectOk(applied)).json()).job;
    assert.equal(selected.settings.machine.shopName, rotary);
    assert.equal(selected.settings.machine.profileId, 'xyza-table');
    assert.equal(selected.settings.machine.cornerBlendMm, 0.02);

    await button('Edit machine').click();
    assert.equal(await input('Base machine profile').isDisabled(), true);
    await input('Corner blending tolerance (mm)').fill('0.04');
    await button('Save machine').click();
    await button('Apply to this job').waitFor();

    await button('Delete machine').click();
    await button('Cancel').click();
    await button('Delete machine').click();
    await button('Delete from Shop').click();
    await details.getByRole('status').getByText(/Shop entry was removed/).waitFor();
    const stillSelected = await readJob(page, url, jobId);
    assert.deepEqual(stillSelected.settings.machine, selected.settings.machine);
    await closeShop();

    await page.reload();
    await page.getByRole('button', {name:`Machine ${rotary}`}).waitFor();
    await openShop();
    await shop.getByRole('button', {name:new RegExp(flat)}).click();
    await details.getByRole('heading', {name:flat, exact:true}).waitFor();
    await button('Delete machine').click();
    await button('Delete from Shop').click();
    await shop.getByRole('button', {name:new RegExp(flat)}).waitFor({state:'detached'});
  }));
