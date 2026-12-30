import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { jobWhen } from './preview.mjs';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));
const url = process.env.CHIPWISE_WB_URL;

export async function setupDraft(page) {
  await page.getByRole('button', {name:'Add setup', exact:true}).click();
  const dialog = page.getByRole('dialog', {name:'Create setup'});
  await dialog.waitFor();
  return dialog;
}

export async function addSetupInWorkbench(page, side = 'top') {
  const dialog = await setupDraft(page);
  await dialog.getByLabel('Model side up').selectOption(side);
  await dialog.getByRole('button', {name:'Create setup', exact:true}).click();
  await dialog.waitFor({state:'hidden'});
}

// Import a model without choosing a machine or creating a setup.
export async function withImportedJob(step, run) {
  const { chromium } = require('playwright');
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
    args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
  try {
    const page = await browser.newPage({viewport:{width:1400,height:850}});
    page.setDefaultTimeout(5000);
    const jobs = new URL('/api/jobs', url).href;
    const buffer = await readFile(new URL(step, import.meta.url));
    const opened = await page.request.post(jobs, {multipart:{
      file:{name:step.split('/').at(-1), mimeType:'application/step', buffer},
    }});
    assert.ok(opened.ok(), await opened.text());
    const {jobId} = await opened.json();
    const job = `${jobs}/${jobId}`;
    const edit = async (commands) => {
      const result = await page.request.post(`${job}/commands`, {data:{commands}});
      assert.ok(result.ok(), await result.text());
      return result.json();
    };

    // Wait for the model so a machine can be chosen.
    for (let i = 0; i < 90; i++) {
      const current = await (await page.request.get(job)).json();
      if (current.file?.modelBounds || current.file?.bounds) break;
      assert.ok(!current.readError, current.readError);
      await page.waitForTimeout(100);
    }
    const imported = await (await page.request.get(job)).json();
    assert.deepEqual(imported.setups, []);
    assert.equal(imported.settings.machine.profileId, null);
    await run({page, job, jobId, edit});
  } finally {
    await browser.close();
  }
}

// Import a model, choose a machine and explicitly add the first setup.
export async function withBlankJob(step, run) {
  return withImportedJob(step, async ({page, job, jobId, edit}) => {
    const machine = await edit([{action:'settings', body:{machine:{profileId:'generic-mill'}}}]);
    const requests = [];
    page.on('request', req => requests.push(req.url()));
    await page.goto(`${url}#job=${jobId}`);
    assert.equal(await page.locator('.srow').count(), 0);
    await addSetupInWorkbench(page);
    // Create setup closes on the authored response. Fixture batches can
    // supply model picks, so begin only after that setup's plan is available.
    const current = await jobWhen(page, url, jobId, row => row.rev > machine.rev);
    assert.equal(current.setups.length, 1);
    assert.deepEqual(current.setups[0].ops, []);
    assert.equal(await page.getByRole('button', {name:/suggest|restore toolpaths/i}).count(), 0);
    await run({page, job, jobId, edit, requests});
    assert.deepEqual(requests.filter(u => /\/(suggest|proposals|auto-toolpaths)\b/.test(u)), []);
  });
}
