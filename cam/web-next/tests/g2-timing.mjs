import assert from 'node:assert/strict';

export async function checkCycleTime(page) {
  const jobId = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')).jobId);
  const response = await page.request.get(new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href);
  assert.ok(response.ok());
  const snapshot = await response.json();
  const ops = snapshot.setups.flatMap(({ops}) => ops).filter(({timeBreakdown}) => timeBreakdown);
  assert.ok(ops.length > 1);
  assert.equal(await page.locator('.op .time-share').count(),ops.filter(({dominatesTime}) => dominatesTime).length);
  for (const badge of await page.locator('.op .time-share').all()) {
    assert.match(await badge.textContent(),/% of job/);
    assert.match(await badge.getAttribute('title'),/% of estimated job time/);
  }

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

  const [first,second] = snapshot.setups.find(({ops}) => ops.length > 1).ops;
  const treeOp = (id) => page.locator(`[id="tree-${id}"]`);
  const [reordered] = await Promise.all([
    page.waitForResponse((res) => res.url().endsWith('/ops/reorder') && res.request().method() === 'POST'),
    treeOp(second.id).dragTo(treeOp(first.id),{ targetPosition:{x:15,y:3} }),
  ]);
  assert.ok(reordered.ok(),`reorder returned ${reordered.status()}`);
  assert.deepEqual((await reordered.json()).job.setups[0].ops.slice(0,2).map(({id}) => id),[second.id,first.id]);
  await page.locator('#readiness:is([data-state=ready],[data-state=blocked])').waitFor();
  await page.getByRole('group',{name:'Edit history'}).getByRole('button',{name:'Undo',exact:true}).click();
  await page.locator('#readiness[data-state=ready]').waitFor();
}
