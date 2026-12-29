import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { expectOk, jobWhen, previewStarted, readJob } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

test('finish Geometry controls machine over openings per toolpath and Machine group',
  {skip:!url && 'set CHIPWISE_WB_URL', timeout:120000}, async () => {
    const {chromium} = require('playwright');
    const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
      args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
    try {
      const page = await browser.newPage({viewport:{width:1512, height:982}});
      page.setDefaultTimeout(15000);
      const jobs = new URL('/api/jobs', url).href;
      const buffer = await readFile(new URL('../../../fixtures/coupons/holes.step', import.meta.url));
      const {jobId} = await (await expectOk(await page.request.post(jobs, {multipart:{
        file:{name:'holes.step', mimeType:'application/step', buffer},
      }}))).json();
      const job = `${jobs}/${jobId}`;
      for (let i = 0; i < 90; i++) {
        const current = await readJob(page, url, jobId);
        if (current.file?.modelBounds || current.file?.bounds) break;
        assert.ok(!current.readError, current.readError);
        await page.waitForTimeout(100);
      }
      await expectOk(await page.request.post(`${job}/commands`, {data:{commands:[
        {action:'settings', body:{machine:{profileId:'generic-mill'}}},
        {action:'setup', body:{side:'top'}},
        {action:'add', body:{kind:'parallel', setup:'top', toolId:'em6', name:'Parallel openings'}},
        {action:'add', body:{kind:'waterline', setup:'top', toolId:'em6', name:'Waterline openings'}},
      ]}}));
      const initial = await jobWhen(page, url, jobId, (snapshot) => snapshot.surfaceFaces?.length >= 3);
      const [first, second, third] = initial.surfaceFaces;
      const groupOverrides = [
        {selector:{faces:[first]}, role:'machine', params:{}},
        {selector:{faces:[second]}, role:'machine', params:{}},
        {selector:{faces:[third]}, role:'avoid', params:{additionalClearance:0.15}},
      ];
      const key = 'machineOverOpenings';
      const label = 'Machine over holes and pockets';
      const parallel = (snapshot) => snapshot.setups.flatMap((setup) => setup.ops).find((op) => op.name === 'Parallel openings');
      await expectOk(await page.request.patch(`${job}/ops/${parallel(initial).id}`, {
        data:{rev:initial.rev, groupOverrides},
      }));
      await jobWhen(page, url, jobId, (snapshot) => parallel(snapshot)?.geometryGroups?.length === 3);
      await page.goto(`${url}#job=${jobId}`);
      const pane = page.locator('.pbody');
      const checkbox = page.getByRole('checkbox', {name:label, exact:true});
      const operationField = pane.locator('.fld').filter({has:checkbox});
      const operationCheck = operationField.getByRole('checkbox', {name:label, exact:true});
      const open = async (name) => {
        await page.getByRole('button', {name:new RegExp(name)}).dblclick();
        await page.getByRole('tab', {name:'Geometry', exact:true}).click();
        await operationCheck.waitFor();
        assert.ok(await operationCheck.isChecked());
      };
      await open('Waterline openings');
      await open('Parallel openings');
      await operationCheck.hover();
      const figure = pane.getByRole('tooltip').locator('svg');
      await figure.waitFor();
      assert.deepEqual(await figure.locator('text').allTextContents(), ['Off', 'On']);

      const groups = pane.locator('.surface-assignments .feature-allowance');
      const row = (index) => groups.nth(index);
      const groupCheck = (index) => row(index).getByRole('checkbox', {name:label, exact:true});
      await row(0).getByRole('button', {expanded:false}).click();
      assert.ok(await groupCheck(0).isChecked());
      await groupCheck(0).click();
      const preview = await previewStarted(page);
      const planned = async (predicate) => {
        const snapshot = await jobWhen(page, url, preview.jobId, (job) => predicate(parallel(job)));
        await page.waitForFunction(({rev, op}) => {
          const {S} = window.__workbench;
          return S.job?.rev === rev && !S.job.planning && S.edits.size === 0 && !S.pending.has(op);
        }, {rev:snapshot.rev, op:parallel(snapshot).id});
        return parallel(snapshot);
      };
      await planned((op) => op?.groupOverrides[0].params[key] === false);
      assert.equal(await groupCheck(0).isChecked(), false);
      await row(0).getByRole('button', {name:'Move later'}).click();
      await planned((op) => op?.groupOverrides[1].params[key] === false);
      assert.equal(await groupCheck(1).isChecked(), false);
      await row(1).getByRole('button', {name:`Use toolpath value for ${label.toLowerCase()}`}).click();
      await planned((op) => op?.geometryGroups[1].params[key] === true && !Object.hasOwn(op.groupOverrides[1].params, key));
      assert.ok(await groupCheck(1).isChecked());

      await operationCheck.uncheck();
      let op = await planned((op) => op?.params[key]?.value === false);
      assert.equal(await groupCheck(1).isChecked(), false);
      assert.deepEqual(op.groupOverrides.map(({selector}) => selector.faces), [[second], [first], [third]]);
      assert.deepEqual(op.groupOverrides[2].params, groupOverrides[2].params);
      assert.equal(op.geometryGroups[0].params[key], false);
      await operationField.getByRole('button', {name:'Back to On', exact:true}).click();
      op = await planned((op) => op?.params[key]?.value === true);
      assert.ok(await operationCheck.isChecked());
      assert.ok(await groupCheck(1).isChecked());
      assert.deepEqual(op.groupOverrides.slice(0, 2).map(({params}) => params), [{}, {}]);
    } finally {
      await browser.close();
    }
  });
