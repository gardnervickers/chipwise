import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('fixture coordinates follow the protected setup geometry', {skip:!url && 'set CHIPWISE_WB_URL', timeout:60000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(5000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/holes.step', import.meta.url));
    const opened = await page.request.post(jobs, {multipart:{
      file:{name:'holes.step', mimeType:'application/step', buffer},
    }});
    assert.ok(opened.ok(), await opened.text());
    const {jobId} = await opened.json();
    const job = `${jobs}/${jobId}`;
    const settled = async () => {
      for (let i = 0; i < 200; i++) {
        const snap = await (await page.request.get(job)).json();
        if (!snap.planning && (snap.planRevision === snap.rev || !snap.setups?.length && snap.file?.modelBounds)) return snap;
        await page.waitForTimeout(50);
      }
      throw new Error('Plan did not settle');
    };
    let snapshot = await settled();
    const edit = async (method, path, body) => {
      const result = await page.request.fetch(job + path, {method, data:{...body, rev:snapshot.rev}});
      assert.ok(result.ok(), (await result.text()).slice(0, 400));
      snapshot = await settled();
    };
    await edit('POST','/commands',{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}}},
      {action:'setup', body:{side:'top', fixture:'plate'}},
    ]});
    const stock = snapshot.setups[0].stockBounds;
    const bottom = stock.min[2];
    const plate = {id:'test-plate', kind:'box', name:'Fixture plate', seat:'stockBottom', setup:'top',
      center:[0,0], size:[200,200], zMin:bottom - 15, zMax:bottom, appliesTo:'all'};
    await edit('PUT','/fixtures',{items:[plate]});
    await edit('POST','/ops',{kind:'drilling', setup:'top', toolId:'drill5', targets:{features:['holes:6','holes:8','holes:9.10']}});
    const protectedPlate = () => {
      const setup = snapshot.setups[0];
      const item = setup.fixtures.items.find(item => item.id === plate.id);
      assert.equal(item.zMax, bottom);
      const drill = setup.ops[0];
      assert.equal(drill.refusal.code, 'breakthrough_fixture');
      assert.match(drill.refusal.detail, /test-plate/);
      assert.equal(drill.errors[0].code, 'collision');
      assert.ok(snapshot.readiness.blockers.some(b => b.kind === 'collision'));
      return item;
    };
    assert.equal(protectedPlate().zMin, bottom - 15);
    // A saved job with an edited upper bound changes thickness only.
    await edit('PUT','/fixtures',{items:[{...plate, zMax:bottom - 10}]});
    const resolved = protectedPlate();
    assert.equal(resolved.zMin, bottom - 5);
    await page.goto(`${url}#job=${jobId}`);
    await page.locator('.srow').first().click();
    await page.getByRole('tab',{name:'Workholding'}).click();
    const top = page.getByLabel('Fixture plate Z to');
    const base = page.getByLabel('Fixture plate Z from');
    assert.equal(Number(await top.inputValue()), resolved.zMax);
    assert.ok(await top.isDisabled());
    assert.equal(Number(await base.inputValue()), resolved.zMin);
    assert.ok(await base.isEnabled());
    const panel = await page.locator('.jp-items').innerText();
    assert.match(panel, /test-plate/);
    assert.match(panel, /follows the stock bottom/);
    assert.doesNotMatch(panel, /Touches neither/);

    // No automatic workholding still leaves the explicit obstacle in place.
    await edit('PATCH','/setups/top',{fixture:'none'});
    protectedPlate();
    await page.reload();
    await page.locator('.srow').first().click();
    await page.getByRole('tab',{name:'Workholding'}).click();
    await page.getByText(/remain protected/).waitFor();
    await edit('PUT','/fixtures',{items:[]});
    assert.deepEqual(snapshot.setups[0].fixtures.items, []);
    assert.doesNotMatch(JSON.stringify(snapshot.setups[0].ops[0]), /test-plate/);
  } finally {
    await browser.close();
  }
});
