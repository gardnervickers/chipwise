import assert from 'node:assert/strict';
import test from 'node:test';
import {shownFields} from '../../contracts/fields.js';
import {withImportedJob} from './blank.mjs';
import {jobWhen} from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('contour extensions follow an open chain while slot end shapes also require an open guide mode', {
  skip:!url && 'set CHIPWISE_WB_URL',
}, async () => {
  const response = await fetch(new URL('/api/manifest', url));
  assert.ok(response.ok);
  const {toolpathKinds} = await response.json();
  const visible = (kind, openChain, values = {}) => {
    const {fields} = toolpathKinds.find(k => k.id === kind).schema;
    return shownFields(fields, values, {context:{openChain}}).map(f => f.key);
  };
  for (const key of ['stockExit', 'tangentialExtension', 'tangentialEndDifferent']) {
    assert.ok(visible('contour', true).includes(key), key);
    assert.ok(!visible('contour', false).includes(key), key);
    const pinned = {[key]:{source:'override', value:key === 'tangentialEndDifferent' ? false : 0}};
    assert.ok(visible('contour', false, pinned).includes(key), 'retain editable ' + key);
  }
  assert.ok(!visible('contour', true).includes('tangentialEndExtension'));
  assert.ok(visible('contour', true, {tangentialEndDifferent:true}).includes('tangentialEndExtension'));
  for (const key of ['slotStartEnd', 'slotFinishEnd']) {
    for (const slotGuideMode of ['centerline', 'rims']) {
      assert.ok(visible('slot', true, {slotGuideMode}).includes(key), slotGuideMode);
      assert.ok(!visible('slot', false, {slotGuideMode}).includes(key), slotGuideMode);
    }
    assert.ok(!visible('slot', true, {slotGuideMode:'outline'}).includes(key), key);
  }
});

test('required inputs navigate between draft tabs and retire as the operation changes', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:90000,
}, () => withImportedJob('../../../fixtures/coupons/pocket.step', async ({page, jobId, edit}) => {
  page.setDefaultTimeout(12000);
  await edit([
    {action:'settings', body:{machine:{profileId:'generic-mill'}}},
    {action:'setup', body:{side:'top'}},
    {action:'add', body:{kind:'facing', setup:'top', toolId:'em6', name:'Face stock'}},
  ]);
  await jobWhen(page, url, jobId, j => j.setups[0]?.ops?.length === 1);
  await page.goto(`${url}#job=${jobId}`);
  await page.locator('.addrow').first().click();
  await page.getByRole('searchbox', {name:'Search toolpaths'}).fill('Adaptive Roughing');
  await page.locator('.method .kindpick').filter({hasText:'Adaptive Roughing'}).click();
  const needs = page.locator('.pbody .config-needs button');
  await needs.nth(1).waitFor();
  assert.equal(await needs.count(), 2);
  await needs.nth(1).press('Enter');
  await page.locator('.geometry-area .geometry-role-head:focus').waitFor();
  await needs.first().click();
  await page.locator('.toolpick:focus').waitFor();
  await page.getByRole('group', {name:'In this job'}).getByRole('button').click();
  await needs.nth(1).waitFor({state:'detached'});
  assert.equal(await needs.count(), 1);
  await needs.first().click();
  await page.locator('.geometry-scope button').first().click();
  await needs.first().waitFor({state:'detached'});
}));

test('post separates a missing program number from a malformed one without requiring a comment', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:60000,
}, () => withImportedJob('../../../fixtures/step-units/cube-mm.step', async ({page, jobId}) => {
  await page.goto(`${url}#job=${jobId}`);
  await page.getByRole('button', {name:'Post', exact:true}).click();
  const number = page.getByLabel('Program number', {exact:true});
  const prompt = page.getByRole('button', {name:'Go to required input, Program number'});
  assert.equal(await prompt.count(), 0);
  await number.fill('');
  await prompt.click();
  await page.locator('#post-program:focus').waitFor();
  assert.ok(await number.evaluate(el => el.required));
  await number.fill('O0');
  await prompt.waitFor({state:'detached'});
  assert.equal(await number.getAttribute('aria-invalid'), 'true');
  await number.fill('O12');
  assert.equal(await number.getAttribute('aria-invalid'), 'false');
  assert.ok(!await page.getByLabel('Comment', {exact:true}).evaluate(el => el.required));
}));
