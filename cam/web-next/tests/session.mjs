import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';

const key = 'chipwise.cam.open-job.v1';

export async function checkReload(page) {
  const step = await page.locator('[aria-current="step"]').getAttribute('id');
  const selected = page.locator('[role="option"][aria-selected="true"]');
  const op = step === 'step-paths' ? await selected.getAttribute('id') : null;
  const jobId = await page.evaluate((key) => JSON.parse(sessionStorage.getItem(key)).jobId,key);
  const snapshotPath = '/api/jobs/' + encodeURIComponent(jobId);
  const before = await (await page.request.get(new URL(snapshotPath,page.url()).href)).json();
  const created = [];
  const recordCreate = (request) => {
    if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/jobs') created.push(request);
  };
  page.on('request',recordCreate);
  try {
    await Promise.all([
      page.waitForResponse((response) => response.request().method() === 'GET' && new URL(response.url()).pathname === snapshotPath),
      page.reload(),
    ]);
    await page.locator(`#app:not(.empty) #${step}[aria-current="step"]:enabled`).waitFor();
    await page.locator('#import-progress').waitFor({state:'hidden'});
    const after = await (await page.request.get(new URL(snapshotPath,page.url()).href)).json();
    assert.equal(after.rev,before.rev);
    assert.deepEqual(after.settings,before.settings);
    if (op) assert.equal(await selected.getAttribute('id'),op);
    assert.equal(created.length,0,'reload should reopen the same server job');
  } finally {
    page.off('request',recordCreate);
  }

  // Exercise the migration with the same available steps used to render the workflow.
  const migrated = await page.context().newPage();
  try {
    await migrated.addInitScript(({key,jobId}) => {
      sessionStorage.setItem(key,JSON.stringify({jobId,step:'sim'}));
    },{key,jobId});
    await migrated.goto(page.url());
    await migrated.locator('#step-paths[aria-current="step"]').waitFor();
    assert.equal(await migrated.locator('#step-sim').count(),0);
    assert.equal(await migrated.evaluate((key) => JSON.parse(sessionStorage.getItem(key)).jobId,key),jobId);
  } finally {
    await migrated.close();
  }

  // A second tab can carry a reference into a different or cleaned workspace.
  const missing = await page.context().newPage();
  try {
    missing.setDefaultTimeout(20_000);
    await missing.addInitScript((key) => {
      sessionStorage.setItem(key,JSON.stringify({jobId:'00000000-0000-0000-0000-000000000000'}));
    },key);
    await missing.goto(page.url());
    await missing.getByText(/The previous job is no longer available in this workspace/).waitFor();
    assert.equal(await missing.evaluate((key) => sessionStorage.getItem(key),key),null);
    await missing.getByRole('button',{name:/Try a sample: Bracket/i}).waitFor();
  } finally {
    await missing.close();
  }
}

export async function checkRestoredFindingJump(page) {
  const response = await page.request.post(new URL('/api/jobs',page.url()).href,{data:{sample:'bracket',simFixture:'pocket'}});
  assert.equal(response.status(),202);
  const {jobId} = await response.json();
  const fixture = await page.context().newPage();
  try {
    await fixture.addInitScript(({key,jobId}) => {
      sessionStorage.setItem(key,JSON.stringify({jobId,step:'paths',op:'op-2'}));
    },{key,jobId});
    await fixture.goto(page.url());
    await fixture.locator('#tree-op-2').click();
    await fixture.locator('#play:enabled').waitFor();
    const jump = fixture.locator('#inspector [data-action="problem"][data-value="2"]');
    await jump.click();
    await fixture.waitForFunction(() => Number(document.querySelector('#program-position').value) > 0);
    const expected = await fixture.locator('#program-position').inputValue();

    // Restore the job's verification before the manifest has arrived, then click its finding.
    const manifest = (url) => url.pathname.endsWith('/sim');
    let release;
    const gate = new Promise((resolve) => { release = resolve; });
    const hold = async (route) => { await gate; await route.continue(); };
    await fixture.route(manifest,hold);
    try {
      await fixture.reload({waitUntil:'commit'});
      await fixture.locator('#readiness[data-state=blocked]').waitFor();
      await fixture.locator('#play:disabled').waitFor();
      await jump.click();
      await fixture.locator('#inspector .finding-location.sel').waitFor();

      // The Post shortcut searches this setup even with a different operation last selected.
      await fixture.locator('#tree-op-1').click();
      await fixture.locator('#step-post').click();
      await fixture.keyboard.press('[');
      await fixture.locator('#tree-op-2[aria-selected="true"]').waitFor();
      release();
      await fixture.waitForFunction((value) => document.querySelector('#program-position').value === value,expected);
    } finally {
      release();
      await fixture.unroute(manifest,hold);
    }
  } finally {
    await fixture.close();
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  await withWorkbench(async ({browser,url}) => {
    const context = await browser.newContext();
    const page = await context.newPage();
    await page.goto(url);
    await page.getByRole('button',{name:'Try a sample: Bracket'}).click();
    await page.locator('#readiness:is([data-state=ready], [data-state=incomplete])').waitFor();
    await checkReload(page);
    await checkRestoredFindingJump(page);
    console.log('Workbench session restore and finding jump passed');
  });
}
