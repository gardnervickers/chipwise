import assert from 'node:assert/strict';

export async function checkFeeds(page) {
  const button = (name) => page.getByRole('button',{name,exact:true});
  const original = await page.locator('.ops [aria-selected="true"]').getAttribute('id');
  const jobId = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')).jobId);
  const job = await (await page.request.get(new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href)).json();
  const contour = job.setups.flatMap((setup) => setup.ops).find(({kind}) => kind === 'contour');
  assert.ok(contour,'bracket needs an outside profile');
  await page.locator(`[id="tree-${contour.id}"]`).click();
  const inspector = page.locator('.op-inspector');
  await inspector.locator('[data-action="open-panel"][data-value="depth"]').click();
  await page.locator('#param-breakthrough:enabled').waitFor();
  await page.locator('#inspector').getByRole('button',{name:'Cancel',exact:true}).click();
  const profileKeys = ['leadInType','leadInSize','leadOutType','leadOutSize','profileStart','stickout'];
  for (const key of profileKeys) assert.equal(await inspector.locator(`#param-${key}`).isVisible(),false);
  await inspector.getByText('More parameters',{exact:true}).click();
  for (const key of profileKeys) {
    const input = inspector.locator(`#param-${key}`);
    assert.equal(await input.isVisible(),true);
    assert.equal(await input.isEnabled(),true);
  }
  const stickout = inspector.locator('#param-stickout');
  assert.equal(await stickout.inputValue(),'');
  assert.ok(Number(await stickout.getAttribute('placeholder')) > 0);
  const facing = job.setups.flatMap(({ops}) => ops).find((op) => op.kind === 'facing' && op.status === 'generated');
  assert.ok(facing,'bracket needs a generated facing operation with cutting data');
  await page.locator(`[id="tree-${facing.id}"]`).click();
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
    const catalog = await (await page.request.get(new URL('/api/operation-kinds',page.url()).href)).json();
    const choice = (id) => add.locator(`[data-action="new-op"][data-value="${id}"]`);
    for (const id of ['pencil','restRough','rest']) {
      assert.notEqual(catalog.find((kind) => kind.id === id)?.available,false,id);
      assert.equal(await choice(id).isEnabled(),true,id);
    }
    const unavailable = catalog.filter(({available}) => available === false);
    assert.ok(unavailable.length,'Kinds without a strategy must be listed as unavailable');
    for (const {id,reason} of unavailable) {
      assert.ok(reason);
      assert.equal(await choice(id).isDisabled(),true,id);
      assert.match(await choice(id).textContent(),/\(unavailable\)/);
      assert.equal(await add.locator(`#why-op-${id}`).isVisible(),true,id);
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
