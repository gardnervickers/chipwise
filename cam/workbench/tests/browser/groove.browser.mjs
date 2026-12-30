// Start with the open blank. Select the floor through the throat in the
// viewport, then check both the generated preview and persisted operation.
import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { applyPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json',import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('Groove accepts a real floor pick with a headed mill', {
  skip: !url && 'set CHIPWISE_WB_URL', timeout: 90000,
}, async () => {
  const {chromium} = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader','--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1600,height:1000}});
  try {
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/groove-rail.step',import.meta.url));
    const opened = await expectOk(await page.request.post(jobs,{multipart:{
      file:{name:'groove-rail.step',mimeType:'application/step',buffer},
    }}));
    const {jobId} = await opened.json();
    await jobWhen(page,url,jobId);
    const edit = async commands => expectOk(await page.request.post(`${jobs}/${jobId}/commands`,{data:{commands}}));
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    page.setDefaultTimeout(12000);
    await edit([
      {action:'bodies', body:{stock:'0.1'}},
      {action:'settings',body:{machine:{profileId:'generic-mill'},workholding:'none'}},
      {action:'setup',body:{side:'top',fixture:'none',origin:{custom:[0,0,0]}}},
    ]);
    await jobWhen(page,url,jobId,j=>j.setups.length===1);
    await expectOk(await page.request.put(`${jobs}/${jobId}/tools/keyseat`, {
      data:{name:'9 mm keyseat',type:'slot_mill',diameter:9,
        flute_length:2, flutes:4, neck_diameter:3, neck_length:8, shank_diameter:9, stickout:18,
        overall_length:42, holder_diameter:20, holder_length:28},
    }));
    await edit([
      {action:'add', body:{kind:'groove', name:'T rail', setup:'top', toolId:'keyseat',
        params:{leaveWalls:0.2, leaveFloors:0.3, leaveRoof:0.15,stepover:2,stepdown:1}}},
    ]);
    const op = j => j.setups[0].ops[0];
    const base = await jobWhen(page,url,jobId,j => op(j)?.name === 'T rail');
    assert.notEqual(op(base).status,'generated');
    await page.goto(`${url}#job=${jobId}`);
    const open = async () => {
      await page.getByRole('button',{name:/T rail/}).dblclick();
      await page.getByRole('tab',{name:'Geometry',exact:true}).click();
    };
    await open();
    const select = page.getByRole('button',{name:'Selection',exact:true});
    if (await select.isVisible()) await select.click();
    const faces = page.locator('.pbody .geo-choice').getByRole('button',{name:'Faces',exact:true});
    if (await faces.isVisible() && await faces.getAttribute('aria-pressed') !== 'true') await faces.click();
    await page.waitForFunction(() => {
      const {viewport,S} = window.__workbench;
      return !viewport.transition && S.features.has(viewport.active);
    });
    const pick = await page.evaluate(() => {
      const {viewport} = window.__workbench;
      const r=viewport.canvas.getBoundingClientRect();
      // The floor spans Y ±6 at Z3. The lips occlude part of it.
      for (const u of [0,-5,5,-10,10,11,-11,12,-12]) for (const v of [0,1,-1,2,-2,3,-3,4,-4,5,-5]) {
        const p=viewport.project([u,v,3]);
        const x=p.x+r.left, y=p.y+r.top;
        if (document.elementFromPoint(x,y)!==viewport.canvas) continue;
        const hit=viewport.pick(x,y);
        if (hit?.face && Math.abs(hit.point.z-3)<0.001) return {x,y,face:hit.face};
      }
    });
    assert.ok(pick, 'floor visible through the prepared throat');
    await page.mouse.move(pick.x,pick.y);
    await page.mouse.click(pick.x,pick.y);
    await page.getByRole('button',{name:'Add face set',exact:true}).click();
    const preview = await previewStarted(page);
    const proposal = op(await jobWhen(page,url,preview.jobId,j => op(j)?.targets?.faces?.length===1,220));
    assert.deepEqual(proposal.targets.faces,[pick.face]);
    assert.equal(proposal.status,'generated',proposal.reason);
    assert.equal(proposal.params.leaveRoof.value,0.15);
    await applyPreview(page,url,preview);
    const saved = await documentOf(page,url,jobId);
    assert.equal(saved.engine.operations[0].kind,'groove');
    assert.equal(saved.ops[proposal.id].params.leaveRoof,0.15);
    await page.reload();
    await open();
    const ready = op(await jobWhen(page,url,jobId));
    assert.deepEqual(ready.targets.faces,[pick.face]);
    assert.equal(ready.toolId,'keyseat');
    assert.equal(ready.status,'generated',ready.reason);
    await page.getByRole('tab',{name:'Tool',exact:true}).click();
    await page.locator('.toolpick').click();
    await page.getByRole('dialog',{name:'Tool library'}).getByRole('button',{name:'New tool'}).click();
    await page.locator('#shop-tools-neck_diameter').waitFor();
    assert.equal(Number(await page.getByLabel('Head thickness',{exact:true}).inputValue()),2);
    assert.equal(Number(await page.getByLabel('Neck diameter',{exact:true}).inputValue()),3);
    assert.deepEqual(errors,[]);
  } catch (error) {
    console.log((await page.locator('body').innerText()).slice(-1900));
    throw error;
  } finally {
    await browser.close();
  }
});
