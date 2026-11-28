import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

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

async function checkQueuedStockEdits(page, path) {
  const before = await (await page.request.get(path)).json();
  const stock = page.locator('#setup-stock');
  const summary = stock.locator('summary span');
  const values = {top:before.settings.stock.top + 1,bottom:before.settings.stock.bottom + .5};
  const height = Number((before.file.size[2] + values.top + values.bottom).toFixed(2));
  const writes = [];
  let release;
  const held = new Promise((resolve) => { release = resolve; });
  const holdVerification = async (route) => {
    if (route.request().method() !== 'POST') return route.continue();
    const response = await route.fetch();
    await held;
    await route.fulfill({response});
  };
  const track = (request) => {
    if (request.method() === 'PATCH' && request.url() === path + '/settings') writes.push(request.postDataJSON().stock);
  };
  await page.route('**/verify',holdVerification);
  page.on('request',track);
  try {
    await page.locator('#step-sim').click();
    await page.locator('#verification-settings > summary').click();
    await Promise.all([
      page.waitForRequest((request) => request.method() === 'POST' && request.url() === path + '/verify'),
      button(page,'Run verification').click(),
    ]);
    await page.locator('#step-setup').click();
    for (const [name,value] of Object.entries(values)) {
      const input = stock.locator(`#${name}`);
      await input.fill(String(value));
      await input.press('Enter');
    }
    assert.deepEqual(writes,[]);
    assert.ok((await summary.textContent()).endsWith(`× ${height} mm`));
    release();
    await settled(page);
    assert.deepEqual(writes,[{top:values.top},{bottom:values.bottom}]);
    const current = await (await page.request.get(path)).json();
    assert.equal(current.rev,before.rev+2);
    assert.equal(current.settings.stock.top,values.top);
    assert.equal(current.settings.stock.bottom,values.bottom);

    await button(page,'Undo').click();
    await settled(page);
    assert.equal(Number(await stock.locator('#bottom').inputValue()),before.settings.stock.bottom);
    await page.locator('#view').focus();
    await page.keyboard.press('Control+Shift+Z');
    await settled(page);
    assert.equal(Number(await stock.locator('#bottom').inputValue()),values.bottom);
  } finally {
    release();
    page.off('request',track);
    await page.unroute('**/verify',holdVerification);
  }
}

async function checkSavedReopen(page, path) {
  const draft = await (await page.request.get(path + '/file')).json();
  const [reopen] = await Promise.all([
    page.waitForResponse((response) => response.url().endsWith('/api/jobs') && response.request().method() === 'POST'),
    page.locator('#open-file').setInputFiles({name:'portable.chipwise.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(draft))}),
  ]);
  if (reopen.status() === 404) {
    const dialog = page.getByRole('dialog',{name:'Open the STEP for this saved job'});
    await dialog.getByText(/bracket\.step/).waitFor();
    await dialog.getByText(draft.engine.step.sha256,{exact:true}).waitFor();
    await page.locator('#open-file').setInputFiles({name:'wrong.step',mimeType:'application/step',buffer:Buffer.from('wrong')});
    await dialog.getByRole('alert').getByText(/does not match/).waitFor();
    await page.locator('#open-file').setInputFiles({name:'bracket.step',mimeType:'application/step',
      buffer:await readFile(new URL('../../samples/bracket.step',import.meta.url))});
  } else {
    assert.equal(reopen.status(),202,await reopen.text());
    assert.deepEqual(reopen.request().postDataJSON(),{saved:draft});
  }
  await page.locator('#step-paths[aria-current=step]').waitFor();
  await settled(page);
  const newPath = await snapshotPath(page);
  assert.notEqual(newPath,path);
  const restored = await (await page.request.get(newPath + '/file')).json();
  assert.deepEqual(restored.settings.stock,draft.settings.stock);
  assert.deepEqual(restored.fixtures,draft.fixtures);
}

export async function checkSetupWorkflow(context, url) {
  const page = await context.newPage();
  page.setDefaultTimeout(30_000);
  try {
    const created = await page.request.post(new URL('/api/jobs',url).href,{data:{sample:'bracket'}});
    assert.equal(created.status(),202);
    const {jobId} = await created.json();
    await page.addInitScript((jobId) => {
      if (!sessionStorage.getItem('chipwise.cam.open-job.v1')) {
        sessionStorage.setItem('chipwise.cam.open-job.v1',JSON.stringify({jobId,step:'paths'}));
      }
    },jobId);
    await page.goto(url);
    await page.locator('#step-paths[aria-current=step]').waitFor();
    await settled(page);
    const path = await snapshotPath(page);
    await checkReadinessRefresh(page,path);

    await page.locator('#step-setup').click();
    const openSections = page.locator('.setup-section[open]');
    await button(page,'Expand all').click();
    assert.equal(await openSections.count(),8);
    const setupOffset = page.getByRole('combobox',{name:'Setup 1 work offset'});
    assert.match(await page.locator('.setup-touch-off').first().textContent(),/Z0|Touch/);
    await setupOffset.selectOption('G55');
    await settled(page);
    await page.locator('#step-post').click();
    assert.match(await page.getByRole('list',{name:'Work offsets by setup'}).textContent(),/Setup 1 · G55/);
    await page.getByText(/Setup offsets differ from the job setting/).waitFor();
    await page.locator('#step-setup').click();
    await setupOffset.selectOption('');
    await settled(page);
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
    await checkQueuedStockEdits(page,path);

    await page.reload();
    await page.locator('#step-setup[aria-current=step]').waitFor();
    await settled(page);
    assert.deepEqual(await openSections.evaluateAll((sections) => sections.map((section) => section.id)),
      ['setup-stock','setup-fixtures']);
    assert.equal(await workholding.inputValue(),'clamps');
    assert.equal(await page.getByRole('spinbutton',{name:'C1 centre Y (mm)',exact:true}).inputValue(),'-7.5');
    await checkSavedReopen(page,path);
  } finally {
    await page.close();
  }
}
