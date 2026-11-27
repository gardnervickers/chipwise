import assert from 'node:assert/strict';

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
