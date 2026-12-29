import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { jobWhen } from './preview.mjs';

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
    await page.getByRole('button', {name:/Back pilot/}).first().dblclick();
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

test('the exterior stop follows the modeled grip through edit and undo', options, async () => {
  await withBlankJob('../../../fixtures/coupons/drilled-plate.step', async ({page, job, jobId, edit}) => {
    page.setDefaultTimeout(10000);
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:2, top:0, bottom:0}}},
      {action:'setupSettings', target:'top', body:{fixture:'vise', vise:{gripDepth:6.145}}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em4', name:'Exterior clearing',
        params:{heights:{bottom:{from:'stockTop', offset:-6}}, leaveWalls:0.25, leaveFloors:0.25, stepover:0.6, stepdown:1.5}}},
    ]);
    const expectStop = async (grip, tip) => {
      const current = await jobWhen(page, process.env.CHIPWISE_WB_URL, jobId,
        j => j.setups[0]?.setupSettings?.vise?.gripDepth === grip && j.setups[0]?.ops.length, 75);
      const op = current.setups[0].ops[0];
      assert.equal(op.status, 'generated', op.reason);
      const side = op.readouts.machiningTarget.exterior;
      assert.equal(side.requestedFloorZ, -6);
      assert.equal(side.bottomAllowance, 0.25);
      assert.ok(Math.abs(side.tipZ - tip) < 1e-6, JSON.stringify(side));
      assert.equal(side.viseLimited, grip > 1);
      await page.getByRole('button', {name:/Exterior clearing/}).first().dblclick();
      const panel = page.locator('.machining-target');
      await panel.locator('summary').waitFor();
      if (!await panel.evaluate(el => el.open)) await panel.locator('summary').press('Space');
      await panel.locator('.target-provisional').waitFor({state:'hidden'});
      await panel.getByText('Deepest planned cut Z · whole operation').waitFor();
      const rows = await panel.locator('dl > div').evaluateAll(rows =>
        Object.fromEntries(rows.map(row => [row.querySelector('dt').textContent, parseFloat(row.querySelector('dd').textContent)])));
      assert.equal(rows['Tip target Z'], tip);
      assert.equal(rows['Deepest planned cut Z · whole operation'], tip);
      assert.equal(rows['Vise limit Z'], grip > 1 ? -2.855 : undefined);
      assert.ok(await panel.evaluate(el => el.scrollWidth <= el.clientWidth));
      const sheet = await page.request.get(job + '/setup-sheet.txt');
      assert.ok(sheet.ok());
      const text = (await sheet.text()).replace(/\s+/g, ' ');
      assert.ok(text.includes('Exterior tip target Z' + tip.toFixed(3)));
      assert.equal(text.includes('Vise limits the exterior floor'), side.viseLimited);
      return side;
    };
    const before = await expectStop(6.145, -2.605);
    await page.getByRole('button', {name:'Review grip depth and clearance'}).click();
    const grip = page.getByLabel('Grip depth', {exact:true});
    await grip.fill('0.5');
    await grip.press('Enter');
    await expectStop(0.5, -5.75);
    await page.locator('.topbar').getByRole('button', {name:/^Undo/}).click();
    assert.deepEqual(await expectStop(6.145, -2.605), before);
  });
});

test('a retained parallel finish identifies omitted cuts independently of its depth', options, async () => {
  await withBlankJob('../../../fixtures/coupons/deep-pocket.step', async ({page, job, jobId, edit}) => {
    await edit([
      {action:'settings', body:{stock:{mode:'offset', sides:0, top:0, bottom:0}, workholding:'none'}},
      {action:'add', body:{kind:'parallel', setup:'top', toolId:'bm6', name:'Pocket finish',
        params:{stepover:1}}},
    ]);
    const current = await jobWhen(page, process.env.CHIPWISE_WB_URL, jobId, j => j.setups[0].ops.length);
    const op = current.setups[0].ops[0];
    assert.equal(op.status, 'generated', op.reason);
    const gaps = op.readouts.cutOmissions;
    assert.ok(gaps?.count > 0);
    assert.ok(gaps.causes.some(c => c.code === 'plan.entry_blocked'));
    assert.ok(gaps.tracesPart[0].tips.length > 1);
    assert.deepEqual(gaps.intervals, [], 'a sampled rejection cannot supply exact stations');
    await page.getByRole('button', {name:/Pocket finish/}).first().dblclick();
    await page.getByText(gaps.count + ' cut sections omitted', {exact:true}).waitFor();
    await page.getByText(/no clear entry was found/i).first().waitFor();
    const sheet = await page.request.get(job + '/setup-sheet.txt');
    assert.ok(sheet.ok());
    assert.match((await sheet.text()).replace(/\s+/g, ' '), /Sample on an omitted cut at part X/);
  });
});
