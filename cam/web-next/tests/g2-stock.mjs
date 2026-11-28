import assert from 'node:assert/strict';
import { stockGroupSummary } from '../ui.js';

export async function checkReadinessOperationDraft(page) {
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const response = await page.request.get(new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href);
  assert.ok(response.ok());
  const snapshot = await response.json();
  const notes = snapshot.readiness.notes;
  const index = notes.findIndex((issue) => issue.targets.length === 1 && issue.target.fix?.patch.kind);
  assert.ok(index >= 0,'expected a native stock repair suggestion on the bracket');
  const {target} = notes[index];
  const patch = target.fix.patch;
  assert.ok(patch.targets || target.regionSize,'expected targeted geometry or a stock region');
  await page.getByRole('button',{name:'Readiness details',exact:true}).click();
  const readiness = page.getByRole('dialog',{name:'Readiness details'});
  await readiness.locator(`[data-action="readiness-add-op"][data-value="note:${index}"]`).click();
  const dialog = page.getByRole('dialog',{name:'Add operation',exact:true});
  const tool = dialog.getByRole('combobox',{name:'Suggested tool',exact:true});
  await tool.waitFor();
  assert.equal(await tool.inputValue(),patch.toolId || '');
  if (target.nearestFeature?.name) assert.ok((await dialog.textContent()).includes(target.nearestFeature.name));
  if (target.xyz) assert.match(await dialog.textContent(),/X .*?, Y .*?, Z .*? mm/);
  await dialog.getByRole('button',{name:'Cancel',exact:true}).click();
  await page.locator('#step-paths[aria-current="step"]').waitFor();
}

export async function checkReadinessStockSummary(page) {
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const endpoint = new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href;
  const [report,job] = await Promise.all([page.request.get(endpoint+'/verify'),page.request.get(endpoint)]);
  assert.ok(report.ok() && job.ok());
  const {problemGroups} = await report.json();
  const groups = problemGroups.filter((group) => group.kind === 'left' && group.blocksPost && !group.accepted);
  assert.ok(groups.length,'expected real server remaining-stock blockers');
  const {readiness} = await job.json();
  const dialog = page.getByRole('dialog',{name:'Readiness details'});
  const summaries = await dialog.locator('.issue-summary').allTextContents();
  for (const issue of readiness.blockers.filter(({kind}) => kind === 'left')) {
    const related = groups.filter(({id}) => issue.targets.some(({problem}) => problem === id));
    if (related.length > 1) {
      assert.equal(related.length,issue.count);
      assert.ok((await dialog.locator('.issue-occurrences').allTextContents()).includes(`×${issue.count}`));
      assert.ok(summaries.includes(stockGroupSummary({count:related.length},related.flatMap(({locations}) => locations))));
    } else {
      assert.equal(related.length,1);
      assert.ok(summaries.includes(stockGroupSummary(related[0])));
    }
  }
}

export async function checkStockReview(page) {
  const group = page.locator('#inspector-problem-group-left');
  const selected = group.locator('.finding-location.sel');
  await selected.getByRole('button',{name:'Zoom to region',exact:true}).click();
  await page.getByRole('figure',{name:'Finding location on the part'}).waitFor();
  const context = page.getByRole('figure',{name:'Finding axes and scale'});
  await context.waitFor();
  assert.match(await context.locator('figcaption').textContent(),/^\d+(?:\.\d+)? mm$/);
  assert.match(await group.locator(':scope > summary').textContent(),/\d+ regions? · (?:Largest footprint|Footprint).* at X .*?, Y .*? · up to .*? mm thick/);
  assert.match(await selected.textContent(),/XYZ .* · .* × .* mm footprint · Up to .* mm thick/);

  const blocking = group.locator('.finding-location').filter({has:page.locator('.finding-status',{hasText:'Blocks posting'})});
  const count = await blocking.count();
  assert.ok(count > 0);
  for (let remaining = count; remaining > 0; remaining--) {
    await (remaining === count ? selected : blocking.first()).getByRole('button',{name:'Accept this region…',exact:true}).click();
    const review = page.getByRole('dialog',{name:/Accept remaining stock region for Top/});
    await review.getByText(/clears the posting blocker for this region/).waitFor();
    const [response] = await Promise.all([
      page.waitForResponse((res) => res.request().method() === 'POST' && /\/verify\/problems\/[a-f\d]{64}\/accept$/.test(new URL(res.url()).pathname)),
      review.getByRole('button',{name:'Accept region',exact:true}).click(),
    ]);
    assert.equal(response.status(),200);
    const {rev} = await response.json();
    await page.getByText(`Verified · revision ${rev}`,{exact:true}).waitFor();
    assert.equal(await blocking.count(),remaining-1);
  }
}
