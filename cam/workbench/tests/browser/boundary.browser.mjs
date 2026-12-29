// A straight lip across a rectangular pocket splits the stock into two
// unequal areas. Selecting the other side needs no new STEP edge.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { applyPreview, expectOk, inputsOf, jobWhen, previewStarted, readJob, shownPreview } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

for (const rotated of [false,true]) test('opposite stock returns on a pocket lip' + (rotated ? ' at 30°' : ''), {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000}, async () => {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1512, height:982}});
    page.setDefaultTimeout(10000);
    page.on('pageerror', (error) => console.error(error));
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL('../../../fixtures/coupons/pocket.step', import.meta.url));
    const {jobId} = await (await expectOk(await page.request.post(jobs, {multipart:{
      file:{name:'pocket.step', mimeType:'application/step', buffer},
    }}))).json();
    const job = jobs + '/' + jobId;
    await jobWhen(page, url, jobId, (j) => j.file?.modelBounds || j.file?.bounds);
    await expectOk(await page.request.post(job + '/commands', {data:{commands:[
      {action:'settings', body:{machine:{profileId:'generic-mill'}, stock:{mode:'offset', sides:1, top:0, bottom:0}}},
      {action:'setup', body:{side:'top', fixture:'none', ...rotated ? {axes:{
        z:{direction:[0,0,1]}, x:{direction:[Math.sqrt(3)/2, .5, 0]},
      }} : {}}},
      {action:'add', body:{kind:'adaptive', setup:'top', toolId:'em6', name:'Pocket lip'}},
    ]}}));
    const before = await jobWhen(page, url, jobId, j => j.setups.length);
    await page.goto(url + '#job=' + jobId);
    await page.getByRole('button', {name:/Pocket lip/}).dblclick();
    await page.getByRole('tab', {name:/Geometry/}).click();
    await page.getByRole('button', {name:'Selection', exact:true}).click();
    const choose = page.locator('.pbody .geo-choice').getByRole('button', {name:'Edges', exact:true});
    await choose.click();
    await page.waitForFunction(() => {
      const {S, viewport} = window.__workbench;
      return S.features.get(viewport.active)?.some((f) => f.id.startsWith('edge-'));
    });
    const canvas = await page.locator('canvas').first().boundingBox();
    await page.mouse.move(canvas.x + canvas.width / 2, canvas.y + canvas.height / 2);
    await page.mouse.wheel(0, rotated ? -80 : -230);
    await page.waitForTimeout(200);
    // Pocket width 20 mm, two R3 corners, so the top lip is 14 mm long.
    const lip = await page.evaluate(() => {
      const {S, viewport} = window.__workbench;
      const edges = S.features.get(viewport.active).filter((f) => f.id.startsWith('edge-'));
      const z = Math.max(...edges.flatMap(e => e.points.map(p => p[2])));
      const r = viewport.canvas.getBoundingClientRect();
      for (const edge of edges) {
        const a = edge.points[0], b = edge.points.at(-1);
        if (Math.abs(Math.hypot(a[0]-b[0],a[1]-b[1])-14) > .001 || Math.abs(a[2]-z) > .001) continue;
        const mid = a.map((v,i) => (v+b[i])/2);
        if (!viewport.seen(mid)) continue;
        const p = viewport.project(mid);
        return {x:r.left+p.x, y:r.top+p.y, id:edge.id};
      }
    });
    assert.ok(lip);
    const pick = async () => {
      await page.mouse.move(lip.x, lip.y);
      await page.mouse.click(lip.x, lip.y);
      await page.locator('.geo .draft').getByText('1 edge', {exact:true}).waitFor();
    };
    const confirm = page.getByRole('group', {name:'Geometry selection', exact:true});
    const status = page.locator('.geo-boundary');
    const method = page.getByLabel('Open ends', {exact:true});
    const flip = page.getByRole('button', {name:'Reverse stock side'});
    const boundary = () => page.waitForResponse(r => r.url().endsWith('/boundary-preview') && r.ok()).then(r => r.json());
    const initial = boundary();
    await pick();
    const first = await initial;
    await status.filter({hasText:/Teal/}).waitFor();
    const reversed = boundary();
    await flip.click();
    const second = await reversed;
    await status.filter({hasText:/Teal/}).waitFor();
    const area = ({components:[{outer}]}) => outer.reduce((sum, [x,y], i) => {
      const [u,v] = outer[(i+1)%outer.length];
      return sum + (x*v-y*u)/2;
    }, 0);
    const areas = [area(first), area(second)].sort((a,b) => a-b);
    const {min, max} = before.setups[0].stockBounds;
    assert.ok(Math.abs(areas[0] + areas[1] - (max[0]-min[0])*(max[1]-min[1])) < .01);
    if (rotated) assert.ok(Math.abs(max[0]-min[0] - (42*Math.sqrt(3)/2 + 16)) < .001);
    else assert.ok(Math.abs(areas[0]-42*9) < .001 && Math.abs(areas[1]-42*23) < .001);
    const selected = r => r.returns[0].points.slice(0, r.returns[0].end+1);
    assert.deepEqual(selected(first), selected(second).reverse());
    const lit = () => page.evaluate(() => {
      const {lineOverlay} = window.__workbench.viewport;
      return lineOverlay.group.children.some(m => m.material === lineOverlay.fill);
    });
    assert.ok(await lit());
    await method.selectOption('join');
    await page.locator('.geo-boundary.refused').waitFor();
    assert.equal(await lit(), false);
    assert.ok(await confirm.locator('.primary').isDisabled());
    await confirm.getByRole('button', {name:'Cancel'}).click();
    assert.equal(await shownPreview(page), null);
    const after = await readJob(page, url, jobId);
    assert.equal(after.rev, before.rev);
    assert.deepEqual(inputsOf(after), inputsOf(before));
    await choose.click();
    await pick();
    await method.selectOption('parallel');
    const final = page.waitForResponse(r => r.url().endsWith('/boundary-preview') &&
      r.request().postDataJSON().targets.chains[0].reversed && r.ok()).then(r => r.json());
    await flip.click();
    const shown = await final;
    assert.deepEqual(shown.components, second.components);
    await confirm.locator('.primary').click();
    const preview = await previewStarted(page);
    const child = await jobWhen(page, url, preview.jobId, j => j.setups[0].ops[0].targets?.openClosure === 'parallel');
    const saved = child.setups[0].ops[0].targets.chains[0];
    assert.deepEqual(saved.edges, [lip.id]);
    assert.ok(saved.reversed);
    const applied = await applyPreview(page, url, preview);
    assert.deepEqual(inputsOf(applied), inputsOf(child));
    const op = applied.setups[0].ops[0];
    const route = job + '/ops/' + op.id + '/boundary-preview';
    const savedArea = await (await expectOk(await page.request.post(route, {data:{targets:op.targets, rev:applied.rev}}))).json();
    assert.deepEqual(savedArea.components, shown.components);
    assert.deepEqual(savedArea.returns, shown.returns);
    assert.equal((await page.request.post(route, {data:{targets:op.targets, rev:before.rev}})).status(), 409);
  } finally { await browser.close(); }
});
