import assert from 'node:assert/strict';

export async function checkFeeds(page) {
  const button = (name) => page.getByRole('button',{name,exact:true});
  const original = await page.locator('.ops [aria-selected="true"]').getAttribute('id');
  await page.getByRole('option',{name:/Machine 1 × Ø20 mm/}).click();
  const arc = page.getByLabel('Arc and helix feeds');
  await arc.getByText('Arc tool centre').waitFor();
  await arc.getByText('Outer edge equivalent').waitFor();
  assert.match(await page.locator('.feed-readouts').first().textContent(),/mm\/tooth.*m\/min.*%/s);

  await button('Bulk edit…').click();
  const bulk = page.getByRole('dialog',{name:'Bulk edit feeds & speeds'});
  assert.equal(await bulk.locator('#bulk-ops input:checked').count(),1);
  const unchecked = bulk.locator('#bulk-ops input:not(:checked)').first();
  await unchecked.check();
  assert.equal(await bulk.locator('#bulk-ops input:checked').count(),2);
  const tool = bulk.locator('#bulk-scope option').filter({hasText:/All ops using T7\b/}).first();
  await bulk.locator('#bulk-scope').selectOption(await tool.getAttribute('value'));
  assert.equal(await bulk.locator('#bulk-ops').isVisible(),false);
  await bulk.getByRole('button',{name:'Cancel',exact:true}).click();

  const writes = [];
  const track = (request) => {
    if (request.method() === 'POST' && new URL(request.url()).pathname.endsWith('/ops')) writes.push(request);
  };
  page.on('request',track);
  try {
    await button('+ Add operation…').first().click();
    const add = page.getByRole('dialog',{name:'Add operation',exact:true});
    for (const [name,reason] of [
      ['Pencil','internal surface intersections'],
      ['Rest rough','3D roughing pass driven by remaining stock'],
      ['Rest pocket','pocket pass driven by remaining stock'],
    ]) {
      assert.equal(await add.getByRole('button',{name:`${name} (unavailable)`,exact:true}).isDisabled(),true);
      assert.equal(await add.getByText(reason,{exact:false}).isVisible(),true);
    }
    await add.getByRole('button',{name:'Parallel',exact:true}).click();
    const pick = page.getByRole('dialog',{name:'Pick targets for Parallel'});
    const submit = pick.getByRole('button',{name:'Add operation',exact:true});
    assert.equal(await submit.isDisabled(),true);
    await pick.getByRole('checkbox').first().check();
    assert.equal(await submit.isEnabled(),true);
    await pick.getByRole('button',{name:'Cancel',exact:true}).click();
    assert.equal(writes.length,0);
  } finally {
    page.off('request',track);
  }
  await page.locator(`[id="${original}"]`).click();
}
