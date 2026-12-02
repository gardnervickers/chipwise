import assert from 'node:assert/strict';
import { stockGroupSummary } from '../ui.js';

export async function checkReadinessStockSummary(page) {
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const response = await page.request.get(new URL(`/api/jobs/${encodeURIComponent(jobId)}/verify`,page.url()).href);
  assert.ok(response.ok());
  const {problemGroups} = await response.json();
  const groups = problemGroups.filter((group) => group.kind === 'left' && group.blocksPost && !group.accepted);
  assert.ok(groups.length,'expected real server remaining-stock blockers');
  const summaries = await page.getByRole('dialog',{name:'Readiness details'}).locator('.issue-summary').allTextContents();
  for (const group of groups) assert.ok(summaries.includes(stockGroupSummary(group)));
}

export async function checkStockReview(page) {
  const selected = page.locator('#inspector .finding-location.sel');
  await selected.getByRole('button',{name:'Zoom to region',exact:true}).click();
  await page.getByRole('figure',{name:'Finding location on the part'}).waitFor();
  assert.match(await selected.textContent(),/XYZ .* · .* × .* mm footprint · Up to .* mm thick/);

  const details = page.getByRole('dialog',{name:'Readiness details'});
  const openDetails = () => page.locator('#readiness').getByRole('button',{name:'Readiness details'}).click();
  await openDetails();
  const group = details.locator('#readiness-problem-group-left');
  assert.match(await group.locator(':scope > summary').textContent(),/\d+ regions? · (?:Largest footprint|Footprint).* at X .*?, Y .*? · up to .*? mm thick/);
  const blocking = group.locator('.finding-location').filter({has:page.locator('.finding-status',{hasText:'Blocks posting'})});
  const accepted = group.locator('.finding-status').filter({hasText:'Accepted'});
  const previousAcceptances = await accepted.count();
  const count = await blocking.count();
  assert.ok(count > 0);
  for (let remaining = count; remaining > 0; remaining--) {
    await details.getByRole('button',{name:'Jump to first material left location'}).click();
    await selected.getByRole('button',{name:'Accept this region…',exact:true}).click();
    const review = page.getByRole('dialog',{name:/Accept remaining stock region for Top/});
    await review.getByText(/clears the posting blocker for this region/).waitFor();
    const [response] = await Promise.all([
      page.waitForResponse((res) => res.request().method() === 'POST' && /\/verify\/problems\/[a-f\d]{64}\/accept$/.test(new URL(res.url()).pathname)),
      review.getByRole('button',{name:'Accept region',exact:true}).click(),
    ]);
    assert.equal(response.status(),200);
    await openDetails();
    await accepted.nth(previousAcceptances + count - remaining).waitFor({state:'attached'});
    assert.equal(await blocking.count(),remaining-1);
  }
  await details.getByRole('button',{name:'Close',exact:true}).click();
}
