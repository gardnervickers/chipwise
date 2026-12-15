import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';

const options = {skip:!process.env.CHIPWISE_WB_URL && 'set CHIPWISE_WB_URL', timeout:45000};

test('an open bore target follows the opposite setup as stock changes', options, async () => {
  await withBlankJob('../../../fixtures/coupons/holes.step', async ({page, job, edit}) => {
    page.setDefaultTimeout(12000);
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:0, top:0, bottom:0}, workholding:'none'}},
      {action:'setup', body:{side:'bottom', fixture:'none'}},
    ]);
    const steppedHole = async setup => {
      const choice = await page.request.get(`${job}/features?setup=${setup}`);
      assert.ok(choice.ok(), await choice.text());
      const stepped = (await choice.json()).filter(f => f.kind === 'hole' && f.holeKinds?.includes('stepped'));
      assert.equal(stepped.length, 1);
      return {features:[stepped[0].id]};
    };
    await edit([
      {action:'add', body:{kind:'counterbore', setup:'top', toolId:'em6', name:'Open seat', targets:await steppedHole('top')}},
      {action:'add', body:{kind:'bore', setup:'bottom', toolId:'em4', name:'Back pilot', targets:await steppedHole('bottom'),
        params:{heights:{drillTipThroughBottom:true, breakThroughDepth:0.2}}}},
    ]);
    await page.getByRole('button', {name:/Back pilot/}).first().click();
    const panel = page.locator('.machining-target');
    await panel.locator('summary').press('Space');
    await page.getByRole('tab', {name:'Heights'}).click();
    const expectDepth = async (exit, travel) => {
      await panel.getByText(`${travel} mm`, {exact:true}).waitFor();
      await panel.locator('.target-provisional').waitFor({state:'hidden'});
      const facts = await panel.locator('dl > div').evaluateAll(rows =>
        Object.fromEntries(rows.map(row => [row.querySelector('dt').textContent, parseFloat(row.querySelector('dd').textContent)])));
      assert.equal(facts['Modeled exit Z'], -7);
      assert.equal(facts['Stock exit Z'], exit);
      assert.equal(facts['Tip travel'], travel);
      assert.equal(facts['Tip Z'], -travel);
      assert.ok(await panel.evaluate(el => el.scrollWidth <= el.clientWidth));
    };
    // The 10 mm plate has a 3 mm seat. Only the physical exit follows the
    // seat across edits. Keep the same bore and inspector open throughout.
    await expectDepth(-7, 7.2);
    const snapshot = await (await page.request.get(job)).json();
    const seat = snapshot.setups[0].ops[0];
    for (const enabled of [false, true]) {
      const response = await page.request.patch(`${job}/ops/${seat.id}`, {data:{enabled}});
      assert.ok(response.ok(), await response.text());
      if (enabled) await expectDepth(-7, 7.2);
      else await expectDepth(-10, 10.2);
    }
    assert.deepEqual(errors, []);
  });
});
