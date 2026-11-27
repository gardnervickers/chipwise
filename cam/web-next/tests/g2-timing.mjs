import assert from 'node:assert/strict';

export async function checkCycleTime(page) {
  const jobId = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')).jobId);
  const response = await page.request.get(new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href);
  assert.ok(response.ok());
  const snapshot = await response.json();
  const ops = snapshot.setups.flatMap(({ops}) => ops).filter(({timeBreakdown}) => timeBreakdown);
  assert.ok(ops.length > 1);
  assert.equal(await page.locator('.op .time-share').count(),ops.filter(({dominatesTime}) => dominatesTime).length);

  const selected = await page.locator('[role=option][aria-selected=true]').getAttribute('id');
  const largest = ops.reduce((longest,op) => op.time > longest.time ? op : longest);
  await page.locator(`[id="tree-${largest.id}"]`).click();
  const breakdown = page.locator('.op-cycle');
  await breakdown.getByText(/Cycle time/).click();
  for (const label of ['Cutting','Rapids','Ramps / plunges','Linking','Tool change']) {
    await breakdown.getByText(label,{exact:true}).waitFor();
  }
  if (largest.dominatesTime) await breakdown.getByText(/of the job’s estimated cycle time/).waitFor();
  await breakdown.getByText(/Cycle time/).click();
  await page.locator(`[id="${selected}"]`).click();
}
