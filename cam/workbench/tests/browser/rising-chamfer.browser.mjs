// An indexed spot and drill prepare the hole. Only a real viewport pick
// supplies the edge to the chamfer. Check both preview and persisted chain.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('a turned saddle rim can be picked and saved as one closed chamfer', {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  const page = await browser.newPage({viewport:{width:1600, height:1000}});
  try {
    page.setDefaultTimeout(8000);
    page.on('pageerror', (error) => console.error(error));
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../samples/shaft.step', import.meta.url));
    const opened = await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'shaft.step', mimeType:'application/step', buffer},
    }}));
    const {jobId} = await opened.json();
    await jobWhen(page,url,jobId);
    const orientation = {kind:'tool_axis',axis:[0,-1,0]};
    // Publish the setup before binding the hole feature to the index.
    const commands = [
      {action:'settings',body:{machine:{profileId:'pm728vt'},workholding:'none',stock:{mode:'cylinder',axis:'x',diameter:24,ends:1}}},
      {action:'setup',body:{side:'top'}},
    ];
    await expectOk(await page.request.post(`${jobs}/${jobId}/commands`, {data:{commands}}));
    await jobWhen(page,url,jobId,j => j.setups.some(s => s.id === 'top'));
    for (const [kind,toolId] of [['spot','spot1'],['drilling','drill5'],['chamfer','cm6']]) {
      const endpoint = `${jobs}/${jobId}/ops`;
      const started = await expectOk(await page.request.post(endpoint, {data:{kind,toolId,setup:'top',name:kind === 'chamfer'?'Saddle break':kind}}));
      const {op} = await started.json();
      const edit = kind === 'chamfer'?{params:{chamferWidth:0.25}}:{targets:{features:['holes:10']}};
      await expectOk(await page.request.patch(`${endpoint}/${op.id}`, {data:{orientation,...edit}}));
    }
    const ready = await jobWhen(page,url,jobId,j => j.setups.flatMap(s => s.ops).length === 3);
    assert.deepEqual(ready.setups.flatMap(s => s.ops).map(o => o.status),['generated','generated','skipped']);

    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button',{name:/Saddle break/}).dblclick({timeout:20000});
    await page.getByRole('tab',{name:/Geometry/}).click();
    await page.getByRole('button',{name:'Selection',exact:true}).click();
    await page.locator('.pbody .geo-choice').getByRole('button',{name:'Chains',exact:true}).click();
    await page.waitForFunction(() => {
      const {S,viewport} = window.__workbench;
      return S.features.get(viewport.active)?.some(f => f.id.startsWith('edge-'));
    });

    // Locate a visible point on the low Y rim. The normal pointer handler
    // must propose that edge before a real click can commit it.
    const candidates = await page.evaluate(() => {
      const {S,viewport} = window.__workbench;
      const r = viewport.canvas.getBoundingClientRect();
      const edges = S.features.get(viewport.active).filter(f => f.id.startsWith('edge-')&&f.points?.length>3);
      const y = Math.min(...edges.flatMap(f => f.points.map(p => p[1])));
      return edges.filter(f => f.points.every(p => p[1]<y+0.4)).flatMap(f => f.points.map(p => {
        const projected = viewport.project(p);
        return {id:f.id,x:r.left+projected.x,y:r.top+projected.y,seen:viewport.seen(p)};
      }));
    });
    assert.ok(candidates.length, 'the negative Y saddle is available as a STEP edge');
    let clicked;
    for (const point of candidates.filter(p => p.seen)) {
      await page.mouse.move(point.x,point.y);
      await page.waitForTimeout(100);
      const aim = await page.evaluate(() => window.__workbench.S.geoAim?.plan?.path);
      if (aim?.includes(point.id)) {
        await page.mouse.click(point.x,point.y);
        clicked = point;
        break;
      }
    }
    assert.ok(clicked, JSON.stringify(candidates.slice(0,6)));
    await page.getByRole('group',{name:'Geometry selection',exact:true}).getByRole('button',{name:'Add chain'}).click();

    const preview = await previewStarted(page);
    const find = job => job.setups.flatMap(s => s.ops).find(o => o.name === 'Saddle break');
    const check = job => find(job)?.targets?.chains?.length === 1;
    const proposed = find(await jobWhen(page,url,preview.jobId,check,75));
    assert.deepEqual(proposed.targets.chains[0].edges,[clicked.id]);
    assert.equal(proposed.status,'generated', JSON.stringify(proposed));
    if (process.env.CHIPWISE_RIM_CAPTURE) {
      await page.screenshot({path:process.env.CHIPWISE_RIM_CAPTURE});
    }
    await applyPreview(page,url,preview);
    await jobWhen(page,url,jobId,check,75);
    const saved = await documentOf(page,url,jobId);
    const row = saved.engine.operations.find(op => op.id === proposed.id);
    assert.deepEqual(row.targets.chains[0].edges,[clicked.id]);
    assert.equal(row.targets.chains[0].closed, true);
    assert.deepEqual(row.orientation.axis, [0, -1, 0]);
    assert.equal(saved.ops[row.id].toolId, 'cm6');
    assert.equal(saved.ops[row.id].params.chamferWidth, 0.25);
    if (process.env.CHIPWISE_RIM_DOCUMENT) console.log('DOCUMENT',JSON.stringify(saved));
  } catch (error) {
    console.log((await page.locator('body').innerText()).slice(-1900));
    throw error;
  } finally {
    await browser.close();
  }
});
