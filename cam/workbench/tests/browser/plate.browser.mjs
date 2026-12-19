import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { hasPlan } from '../../contracts/status.js';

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
        if (hasPlan(snap) || (!snap.planning && !snap.setups?.length && snap.file?.modelBounds)) return snap;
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
      assert.ok(drill.refusal.detail.includes(plate.name), drill.refusal.detail);
      assert.ok(!drill.refusal.detail.includes(plate.id), drill.refusal.detail);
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

    const gap = page.getByLabel('Fixture plate Gap below stock');
    assert.equal(Number(await gap.inputValue()), 0);
    const changeGap = async (mm) => {
      const done = page.waitForResponse(r => r.url() === job + '/fixtures' && r.request().method() === 'PUT');
      await gap.fill(String(mm));
      await gap.press('Enter');
      const response = await done;
      assert.ok(response.ok(), await response.text());
      snapshot = await settled();
      const item = snapshot.setups[0].fixtures.items.find(i => i.id === plate.id);
      assert.equal(item.zMax, bottom - mm);
      assert.equal(item.zMin, bottom - mm - 5);
      assert.equal(Number(await top.inputValue()), item.zMax);
      assert.equal(Number(await base.inputValue()), item.zMin);
      return snapshot.setups[0].ops[0];
    };
    assert.equal((await changeGap(0.1)).refusal.code, 'breakthrough_fixture');
    const cleared = await changeGap(5);
    assert.equal(cleared.status, 'generated');
    assert.ok(!cleared.refusal && !cleared.errors?.length);
    const support = snapshot.setups[0].workholdingAdequacy;
    assert.equal(support.supportContactMm2, 0);
    assert.match(support.summary, /No support contact/);
    // The viewport reads this GLB in setup coordinates.
    const glb = await (await page.request.get(job + '/mesh?what=fixtures&setup=top')).body();
    const doc = JSON.parse(glb.toString('utf8', 20, 20 + glb.readUInt32LE(12)));
    const face = doc.meshes.flatMap(m => m.primitives).find(p => p.extras?.fixtureId === plate.id);
    const positions = doc.accessors[face.attributes.POSITION];
    assert.deepEqual([positions.min[2], positions.max[2]], [bottom - 10, bottom - 5]);
    const saved = await (await page.request.get(job + '/file')).json();
    assert.equal(saved.fixtures.items.find(i => i.id === plate.id).stockBottomGap, 5);
    await changeGap(0);
    protectedPlate();

    // A spacer across the middle of the coupon supports it between the
    // through holes. Moving it under an exit blocks that drill independently.
    const center = [0, 1].map(i => (stock.min[i] + stock.max[i])/2);
    const spacer = {id:'spacer', kind:'box', center, size:[6,24], zMin:bottom - 5, zMax:bottom};
    const withSpacer = (x) => edit('PUT','/fixtures',{items:[...saved.fixtures.items, {...spacer, center:[x,center[1]]}]});
    await withSpacer(center[0]);
    const supported = snapshot.setups[0];
    assert.equal(supported.workholdingAdequacy.supportContactMm2, 144);
    assert.ok(!supported.ops[0].refusal && !supported.ops[0].errors?.length);
    await withSpacer(center[0] - 13);
    const obstructed = snapshot.setups[0].ops[0];
    assert.equal(obstructed.refusal.code, 'breakthrough_fixture');
    assert.match(obstructed.refusal.detail, /spacer/);
    assert.equal(obstructed.errors[0].code, 'collision');
    await edit('PUT','/fixtures',{items:[plate]});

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
