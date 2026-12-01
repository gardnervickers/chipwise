import assert from 'node:assert/strict';
import { pathToFileURL } from 'node:url';
import { withWorkbench } from './browser.mjs';

async function checkFacesPanel(page) {
  await page.getByRole('button',{name:'Try a sample: Mold',exact:true}).click();
  await page.locator('#step-paths[aria-current="step"]').waitFor({timeout:90_000});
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
    assert.deepEqual(readOp(job).planFaces,selected);
    await faces.filter({hasText:/2 faces/i}).waitFor();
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
