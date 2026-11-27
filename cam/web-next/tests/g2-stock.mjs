import assert from 'node:assert/strict';

export async function checkStockReview(page) {
  const group = page.locator('#inspector-problem-group-left');
  const selected = group.locator('.finding-location.sel');
  await selected.getByRole('button',{name:'Zoom to region',exact:true}).click();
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
