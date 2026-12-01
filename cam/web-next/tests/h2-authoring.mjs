import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';

export async function checkFinishLimits(page,jobUrl,opId,face) {
  await page.locator(`[id="tree-${opId}"]`).click();
  const inspector = page.locator('#inspector');
  const row = (key) => inspector.locator(`[data-action="open-panel"][data-value="${key}"]`);
  const edit = async (id,value) => {
    const input = inspector.locator('#'+id);
    await input.fill(String(value));
    await input.press('Tab');
  };
  const path = jobUrl.pathname + '/ops/' + encodeURIComponent(opId);
  const apply = async () => {
    const [response] = await Promise.all([
      page.waitForResponse((res) => res.request().method() === 'PATCH' && new URL(res.url()).pathname === path),
      inspector.getByRole('button',{name:'Apply and plan',exact:true}).click(),
    ]);
    assert.ok(response.ok(),await response.text());
    return response.request().postDataJSON().params;
  };

  await row('boundary').click();
  const source = inspector.locator('#boundary-mode');
  assert.deepEqual(new Set(await source.locator('option').allTextContents()),
    new Set(['Whole part','Edge loop','Silhouette','Rectangle']));
  await source.selectOption('rectangle');
  const mode = inspector.locator('#boundary-cutter');
  assert.deepEqual(new Set(await mode.locator('option').allTextContents()),
    new Set(['Cutter inside','Centre inside','Follow line','Cutter outside']));
  await mode.selectOption('inside');
  const rectangle = {minX:12,maxX:48,minY:12,maxY:42};
  for (const [key,value] of Object.entries(rectangle)) await edit(key,value);
  await edit('boundary-offset',2);
  assert.deepEqual((await apply()).boundary,{source:{kind:'rectangle',...rectangle},mode:'inside',offset:2});
  await row('boundary').click();
  assert.equal(await source.inputValue(),'rectangle');
  assert.equal(await mode.inputValue(),'inside');
  assert.equal(Number(await inspector.locator('#boundary-offset').inputValue()),2);
  await inspector.getByRole('button',{name:'Cancel',exact:true}).click();

  await row('limits').click();
  await inspector.getByText(/preview from the mesh/i).waitFor();
  await edit('height-top',-1);
  await edit('height-bottom',-12);
  await edit('param-slopeMax',65);
  await inspector.locator('[data-action="add-zone"]').click();
  await inspector.locator('#zone-face-choices > summary').click();
  await inspector.locator(`[data-action="zone-face"][data-value="${face}"]`).click();
  const clearance = inspector.locator('[data-bind="zone-field:0:clearance"]');
  await clearance.fill('1.5');
  await clearance.press('Tab');
  const params = await apply();
  assert.deepEqual(params.height,{top:-1,bottom:-12});
  assert.equal(params.slopeMax,65);
  assert.equal(params.avoid.length,1);
  assert.deepEqual(params.avoid[0].faces,[face]);
  assert.equal(params.avoid[0].clearance,1.5);
  const job = await (await page.request.get(jobUrl.href)).json();
  const saved = job.setups.flatMap(({ops}) => ops).find(({id}) => id === opId);
  assert.deepEqual(saved.params.height.value,params.height);
  assert.deepEqual(saved.params.avoid.value,params.avoid);
  assert.equal(saved.params.boundary.value.offset,2);
}

async function checkFacesPanel(page) {
  await page.setViewportSize({width:1440,height:900});
  await page.getByRole('button',{name:'Try a sample: Mold',exact:true}).click();
  await page.locator('#step-paths[aria-current="step"]').waitFor({timeout:90_000});
  const duration = page.locator('.tree-duration').filter({hasText:'tool changes'});
  await duration.waitFor();
  assert.ok(await duration.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el.parentNode);
    const lines = [...range.getClientRects()];
    return lines.every((r) => r.top === lines[0].top && r.right <= el.closest('.tree').getBoundingClientRect().right);
  }), 'the mold operation count and both times fit on one line at 1440 px');
  const jobId = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')).jobId);
  const url = new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url());
  const snapshot = async () => (await page.request.get(url.href)).json();
  const before = await snapshot();
  const finish = before.setups.flatMap(({ops}) => ops).find((op) => op.kind === 'parallel' && op.planFaces?.length === 0);
  assert.ok(finish,'the mold sample needs an automatic parallel finish');
  assert.ok(finish.targets.faces.length,'recognized faces should still be present on this sample');
  await page.locator(`[id="tree-${finish.id}"]`).click();

  const inspector = page.locator('#inspector');
  const faces = inspector.locator('[data-action="open-panel"][data-value="faces"]');
  const apply = inspector.getByRole('button',{name:'Apply and plan',exact:true});
  const pick = async (id) => {
    const list = inspector.locator('details').filter({has:page.getByText('From a list',{exact:true})});
    if (!await list.evaluate((el) => el.open)) await list.locator('summary').click();
    await list.locator(`[data-bind="target-row:${id}"]`).check();
  };
  const readOp = (job) => job.setups.flatMap(({ops}) => ops).find(({id}) => id === finish.id);
  const auto = faces.getByText('Whole part (auto)',{exact:true});
  await auto.waitFor();
  const endpoint = url.pathname + '/ops/' + encodeURIComponent(finish.id);
  const writes = [];
  const record = (request) => {
    if (request.method() === 'PATCH' && new URL(request.url()).pathname === endpoint) writes.push(request.postDataJSON());
  };
  page.on('request',record);
  try {
    await faces.click();
    assert.equal(await inspector.locator('[data-action="remove-pick"]').count(),0);
    await pick('face-17');
    await inspector.locator('[data-action="remove-pick"][data-value="face-17"]').click();
    await pick('face-28');
    await inspector.getByRole('button',{name:'Cancel',exact:true}).click();
    await auto.waitFor();
    await faces.click();
    await pick('face-17');
    await page.keyboard.press('Escape');
    await auto.waitFor();
    assert.equal((await snapshot()).rev,before.rev);
    assert.deepEqual(writes,[]);

    await faces.click();
    const selected = ['face-17','face-28'];
    for (const id of selected) await pick(id);
    const [response] = await Promise.all([
      page.waitForResponse((res) => res.request().method() === 'PATCH' && new URL(res.url()).pathname === endpoint),
      apply.click(),
    ]);
    assert.ok(response.ok(),await response.text());
    const {job} = await response.json();
    assert.equal(job.rev,before.rev+1);
    assert.deepEqual(writes,[{targets:{faces:selected}}]);
    await faces.filter({hasText:/2 faces/i}).waitFor();
    assert.deepEqual(readOp(await snapshot()).planFaces,selected);
    const [undo] = await Promise.all([
      page.waitForResponse((res) => new URL(res.url()).pathname === '/api/undo'),
      page.getByRole('button',{name:'Undo',exact:true}).click(),
    ]);
    assert.ok(undo.ok(),await undo.text());
    await auto.waitFor();
    const restored = await snapshot();
    assert.equal(restored.rev,before.rev+2);
    assert.deepEqual(readOp(restored).planFaces,[]);
    assert.deepEqual(readOp(restored).targets,finish.targets);
    await checkFinishLimits(page,url,finish.id,'face-17');
  } finally {
    page.off('request',record);
  }
}

export async function checkH2Authoring(page) {
  const button = (name) => page.getByRole('button',{name,exact:true});
  const dialog = (name) => page.getByRole('dialog',{name,exact:true});

  await button('Tool library…').click();
  await dialog('Tool library').getByRole('button',{name:'Add tool…',exact:true}).click();
  const tool = dialog('Add tool');
  for (const label of ['Diameter','Flute length','Overall length','Holder diameter','Holder length']) {
    assert.equal(await tool.getByRole('spinbutton',{name:`${label} (mm)`,exact:true}).isVisible(),true);
  }
  await tool.getByRole('combobox',{name:'Cutter type'}).selectOption('bull_mill');
  await tool.getByRole('spinbutton',{name:'Corner radius (mm)'}).waitFor();
  await button('Cancel').click();

  await button('Tool library…').click();
  await dialog('Tool library').locator('[data-action="edit-tool"]').first().click();
  const edit = dialog('Edit tool');
  const name = await edit.getByRole('textbox',{name:'Tool name'}).inputValue();
  assert.ok(name);
  assert.ok(Number(await edit.getByRole('spinbutton',{name:'Diameter (mm)',exact:true}).inputValue()) > 0);
  await button('Cancel').click();

  await button('Tool library…').click();
  await dialog('Tool library').locator('[data-action="duplicate-tool"]').first().click();
  assert.equal(await dialog('Duplicate tool').getByRole('textbox',{name:'Tool name'}).inputValue(),`${name} copy`);
  await button('Cancel').click();

  await button('+ Add operation…').first().click();
  const deburr = dialog('Add operation').getByRole('group',{name:'Chamfer / deburr'});
  for (const name of ['All outer top edges','All hole edges','Outer top and hole edges']) {
    assert.equal(await deburr.getByRole('button',{name,exact:true}).isVisible(),true);
  }
  assert.equal(await deburr.getByRole('checkbox',{name:'Suggest deburr chamfers on all edges'}).isVisible(),true);
  await deburr.getByRole('button',{name:'Pick edges…',exact:true}).click();
  const targets = dialog('Pick targets for Chamfer / deburr');
  const edge = targets.getByRole('checkbox',{name:/Hole Ø.*edge @Z/}).first();
  await edge.check();
  if (await targets.getByRole('button',{name:'Pick in 3D…'}).isEnabled()) {
    await targets.getByRole('button',{name:'Pick in 3D…'}).click();
    await page.locator('#scene.geometry-picking').waitFor();
    assert.match(await page.locator('.ctxbar [role="status"]').textContent(),/Pick edges · 1 selected/);
    await button('Checklist…').click();
    assert.equal(await edge.isChecked(),true);
  }
  await targets.getByRole('button',{name:'Cancel',exact:true}).click();

  const mold = await page.context().newPage();
  // A surface edit waits for the native planner to finish the affected setup.
  mold.setDefaultTimeout(90_000);
  try {
    await mold.goto(page.url());
    await checkFacesPanel(mold);
  } finally {
    await mold.close();
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  assert.ok(process.env.CHIPWISE_WEB_URL,'Set CHIPWISE_WEB_URL to the native CAM server.');
  await withWorkbench(async ({browser,url}) => {
    const context = await browser.newContext({viewport:{width:1600,height:1000}});
    const page = await context.newPage();
    await page.goto(url);
    await page.getByRole('button',{name:'Try a sample: Bracket',exact:true}).click();
    await page.locator('#step-paths[aria-current="step"]').waitFor({timeout:90_000});
    await checkH2Authoring(page);
    console.log('Native bracket and mold authoring passed');
  });
}
