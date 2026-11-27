import assert from 'node:assert/strict';

const button = (page, name) => page.getByRole('button',{name,exact:true});
const drawer = (page) => page.getByRole('dialog',{name:'Readiness details',exact:true});
const settled = (page) => page.locator('#readiness:is([data-state=ready], [data-state=blocked])').waitFor();

export async function checkReadinessDrawer(page) {
  const selected = page.locator('#tree [role=option][aria-selected=true]');
  const prior = await selected.getAttribute('id');
  const other = page.locator('#tree [role=option][aria-selected=false]').first();
  const next = await other.getAttribute('id');
  await button(page,'Readiness details').click();
  const details = drawer(page);
  await details.getByRole('heading',{name:/Notes/}).waitFor();
  assert.equal(await details.evaluate((dialog) => dialog.matches(':modal')),false);
  await other.click();
  assert.equal(await selected.getAttribute('id'),next);
  assert.equal(await details.isVisible(),true);
  await details.getByRole('button',{name:'Close',exact:true}).click();
  await page.locator('#' + prior).click();
}

async function snapshotPath(page) {
  const jobId = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')).jobId);
  return new URL('/api/jobs/' + encodeURIComponent(jobId),page.url()).href;
}

async function checkReadinessRefresh(page, path) {
  const snapshot = await (await page.request.get(path)).json();
  const op = snapshot.setups.flatMap((setup) => setup.ops).find((op) => op.status === 'generated' && op.params.rpm?.value);
  assert.ok(op,'bracket needs a generated spindle operation');
  await button(page,'Readiness details').click();
  const details = drawer(page);
  const endpoint = path + '/ops/' + encodeURIComponent(op.id);
  const edited = await page.request.patch(endpoint,{data:{rev:snapshot.rev,params:{rpm:0}}});
  assert.ok(edited.ok(),await edited.text());
  await details.getByText(/Enter a positive number\./).waitFor();
  const reset = await page.request.patch(endpoint,{data:{rev:(await edited.json()).rev,reset:['rpm']}});
  assert.ok(reset.ok(),await reset.text());
  await settled(page);
  await details.getByText(/Enter a positive number\./).waitFor({state:'hidden'});
  assert.equal(await details.isVisible(),true);
  await details.getByRole('button',{name:'Close',exact:true}).click();
}

async function checkFixtureEdits(page) {
  const writes = [];
  const fixtures = '**/fixtures';
  let releaseAdd;
  let releaseEdit;
  const waitingToAdd = new Promise((resolve) => { releaseAdd = resolve; });
  const waitingToEdit = new Promise((resolve) => { releaseEdit = resolve; });
  const routeFixture = async (route) => {
    writes.push(route.request().postDataJSON());
    await (writes.length === 1 ? waitingToAdd : waitingToEdit);
    await route.continue();
  };
  await page.route(fixtures,routeFixture);
  try {
    const clamp = button(page,'+ Clamp');
    await clamp.evaluate((control) => {
      control.click();
      document.querySelector('[data-action=clamp]').dispatchEvent(new MouseEvent('click',{bubbles:true}));
    });
    assert.equal(await clamp.isDisabled(),true);
    releaseAdd();
    const center = page.getByRole('spinbutton',{name:'C1 centre Y (mm)',exact:true});
    await center.waitFor();
    await settled(page);
    assert.equal(writes.length,1,'rapid repeated clicks must not queue another clamp');
    assert.equal(writes[0].items.length,1);

    await center.fill('-7.5');
    await center.press('Enter');
    assert.equal(await center.inputValue(),'-7.5','submitted value should stay visible while the write is pending');
    assert.ok((await center.boundingBox()).width >= 64,'fixture coordinates need room for signed decimals');
    releaseEdit();
    await settled(page);
    assert.equal(writes.length,2);
    assert.equal(writes[1].items[0].center[1],-7.5);
    assert.equal(await center.inputValue(),'-7.5','fixture coordinate should show the applied value');
  } finally {
    releaseAdd();
    releaseEdit();
    await page.unroute(fixtures,routeFixture);
  }
}

export async function checkSetupWorkflow(context, url) {
  const page = await context.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(url);
    await button(page,'Try a sample: Bracket').click();
    await page.locator('#step-paths[aria-current=step]').waitFor();
    await settled(page);
    const path = await snapshotPath(page);
    await checkReadinessRefresh(page,path);

    await page.locator('#step-setup').click();
    const openSections = page.locator('.setup-section[open]');
    await button(page,'Expand all').click();
    assert.equal(await openSections.count(),8);
    await button(page,'Collapse all').click();
    assert.equal(await openSections.count(),0);
    await page.locator('#setup-stock > summary').click();
    await page.locator('#setup-fixtures > summary').click();
    assert.equal(await openSections.count(),2);

    const workholding = page.getByRole('combobox',{name:'Workholding',exact:true});
    assert.deepEqual(await workholding.locator('option').evaluateAll((options) => options.map((option) => option.value)),
      ['none','vise','clamps','plate']);
    await workholding.selectOption('clamps');
    await settled(page);
    const snapshot = await (await page.request.get(path)).json();
    assert.equal(snapshot.settings.workholding,'clamps');
    assert.equal(snapshot.setups[0].workholding.value,'clamps');
    assert.doesNotMatch(snapshot.setups[0].name,/\(vise\)/i);
    assert.equal(snapshot.setups[0].fixtures?.vise ?? null,null);
    assert.match(await page.locator('#setup-fixtures > summary').textContent(),/Clamps/);
    assert.equal(await page.locator('#vise-grip').count(),0);
    await checkFixtureEdits(page);

    await page.reload();
    await page.locator('#step-setup[aria-current=step]').waitFor();
    await settled(page);
    assert.deepEqual(await openSections.evaluateAll((sections) => sections.map((section) => section.id)),
      ['setup-stock','setup-fixtures']);
    assert.equal(await workholding.inputValue(),'clamps');
    assert.equal(await page.getByRole('spinbutton',{name:'C1 centre Y (mm)',exact:true}).inputValue(),'-7.5');
  } finally {
    await page.close();
  }
}
