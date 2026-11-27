import assert from 'node:assert/strict';
import { mkdir, readFile, stat } from 'node:fs/promises';
import { resolve } from 'node:path';
import { chromium } from 'playwright';

const url = process.env.CHIPWISE_WEB_URL || 'http://127.0.0.1:8737/';
const executablePath = process.env.CHROMIUM_PATH;
const output = process.env.CHIPWISE_SCREENSHOTS;
const extended = process.env.CHIPWISE_MOCK_EXTENDED === '1';
const singleProcess = process.env.CHROMIUM_SINGLE_PROCESS === '1';
const cdp = process.env.CHIPWISE_CHROMIUM_CDP;
const browser = cdp ? await chromium.connectOverCDP(cdp) : await chromium.launch({
  headless:true, executablePath,
  args:['--disable-crashpad-for-testing','--enable-unsafe-swiftshader',
    ...(singleProcess ? ['--single-process','--use-gl=angle','--use-angle=swiftshader-webgl','--disable-gpu-sandbox'] : ['--use-angle=swiftshader'])],
});
const context = await browser.newContext({ viewport:{width:1600,height:1000}, acceptDownloads:true });
const page = await context.newPage();
page.setDefaultTimeout(20_000);
const errors = [];
page.on('pageerror',(error) => errors.push(error.message));

async function screenshot(name) {
  if (!output) return;
  await mkdir(output,{recursive:true});
  await page.screenshot({path:resolve(output,name+'.png')});
}

function control(name) {
  return page.getByRole('button',{name,exact:true});
}
async function ready() {
  await page.locator('#readiness').getByText('READY TO POST',{exact:true}).waitFor();
}
async function pressNumber(id,value) {
  await page.locator(id).fill(String(value));
  await page.locator(id).press('Enter');
}
async function patchBody(path,edit) {
  const [request] = await Promise.all([
    page.waitForRequest((request) => request.method() === 'PATCH' && path.test(new URL(request.url()).pathname)),
    edit(),
  ]);
  await ready();
  return request.postDataJSON();
}
async function summary() {
  await page.getByRole('tab',{name:'Job summary (text)'}).click();
  await page.locator('#job-summary').waitFor();
  return page.locator('#job-summary');
}

try {
  await page.goto(url);
  await page.getByRole('heading',{name:'Open a STEP file to start'}).waitFor();
  assert.equal(await page.getByRole('button',{name:/Try a sample:/}).count(),3);
  await screenshot('00-empty');
  await control('Try a sample: Bracket').click();
  await page.locator('#step-paths[aria-current="step"]').waitFor();
  await ready();
  await screenshot('01-workbench');

  await control('Change coolant').click();
  const floodRecommendation = page.locator('#setup-coolant').getByText(/^The (?:.+ )?material profile recommends flood\./);
  await floodRecommendation.waitFor();
  assert.equal(await page.locator('#coolant').inputValue(),'auto');
  await page.locator('#coolant').selectOption('off');
  await page.waitForFunction(() => document.querySelector('#coolant')?.value === 'off');
  await ready();
  await page.locator('#coolant').selectOption('auto');
  await floodRecommendation.waitFor();
  await ready();
  await control('Close (Esc)').click();

  await control('Change material').click();
  const titanium = page.locator('#material option').filter({hasText:/Ti-6Al-4V|Titanium/i}).first();
  const titaniumLabel = (await titanium.textContent()).trim();
  const titaniumId = await titanium.getAttribute('value');
  await page.locator('#material').selectOption(titaniumId);
  await page.waitForFunction((id) => document.querySelector('#material')?.value === id,titaniumId);
  await ready();
  await control('Edit fixtures').click();
  await control('+ Keep-out at part corner…').click();
  const corner = page.getByRole('dialog',{name:'Keep-out at part corner'});
  await corner.waitFor();
  await corner.getByRole('spinbutton',{name:'Size X (mm)'}).fill('18');
  await corner.getByRole('spinbutton',{name:'Size Y (mm)'}).fill('16');
  await corner.getByRole('button',{name:'Add keep-out',exact:true}).click();
  await page.getByRole('rowheader',{name:/K1.*Keep-out/}).waitFor();
  const fixtureReadiness = page.locator('#readiness .state').filter({hasText:/^(READY TO POST|NOT READY)$/});
  await fixtureReadiness.waitFor();
  const fixtureLeavesStock = (await fixtureReadiness.textContent()) === 'NOT READY';
  if (fixtureLeavesStock) {
    await page.locator('#readiness').getByText(/Unaddressed stock/).first().waitFor();
  }
  assert.equal(await page.getByRole('spinbutton',{name:'K1 size X (mm)'}).inputValue(),'18');
  await page.locator('#inspector .pbody').evaluate((panel) => { panel.scrollTop = 0; });
  await screenshot('03-job-setup');
  const text = await summary();
  await page.waitForFunction(({label,id}) => {
    const text = document.querySelector('#job-summary')?.textContent || '';
    return /keep.?out/i.test(text) && (text.includes(label) || text.includes(id) || /titanium|ti-6al-4v/i.test(text));
  }, { label:titaniumLabel,id:titaniumId });
  assert.match(await text.textContent(), /K1|keep.?out/i);

  if (fixtureLeavesStock) {
    await control('Undo: Add keep-out').click();
    await ready();
  }

  if (extended) {
    await control('Undo: Add keep-out').click();
    await ready();
    await page.waitForFunction(() => !document.querySelector('#job-summary').textContent.includes('K1 keep-out'));
    await control('Redo: Add keep-out').click();
    await ready();
    await page.waitForFunction(() => document.querySelector('#job-summary').textContent.includes('K1 keep-out'));

    await page.locator('#step-paths').click();
    await control('Choose geometry…').click();
    const geometry = page.getByRole('dialog',{name:'Choose geometry'});
    await geometry.getByRole('combobox',{name:'Show geometry'}).selectOption('allTopFaces');
    await geometry.getByRole('button',{name:'Select all shown'}).click();
    await geometry.getByRole('button',{name:'Select checked geometry'}).click();
    await control('+ Finish pass').click();
    await ready();
    await page.getByRole('spinbutton',{name:'Surface finish Ra (µm)'}).waitFor();
    await pressNumber('#param-ra',.9);
    await ready();
    await pressNumber('#param-feed',900000);
    await page.locator('#readiness').getByText('NOT READY',{exact:true}).waitFor();
    await page.locator('#param-feed[aria-invalid=true]').waitFor();
    assert.equal(await page.locator('#param-feed').inputValue(),'900000');
    await screenshot('02-inspector');
    await page.getByRole('button',{name:'Reset Feed to calculated'}).click();
    await ready();

    const opPath = /\/ops\/[^/]+$/;
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-linking').selectOption('oneWay')),
      {params:{linking:'oneWay'}});
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-passAngle',0)),
      {params:{passAngle:0}});
    await page.getByText('Every pass runs in +X, with retracts between passes.',{exact:true}).waitFor();

    await control('Change roughing allowance…').click();
    const settingsPath = /\/settings$/;
    assert.deepEqual(await patchBody(settingsPath,() => pressNumber('#finishAllowance-walls',.35)),
      {prefs:{finishAllowance:{walls:.35,floors:.2}}});
    assert.deepEqual(await patchBody(settingsPath,() => pressNumber('#finishAllowance-floors',.25)),
      {prefs:{finishAllowance:{walls:.35,floors:.25}}});
    assert.deepEqual(await patchBody(settingsPath,() => pressNumber('#maxEngagementPct',9)),
      {prefs:{maxEngagementPct:9}});
    assert.deepEqual(await patchBody(settingsPath,() => page.locator('#pocketRoughing').selectOption('offset')),
      {prefs:{pocketRoughing:'offset'}});
    assert.deepEqual(await patchBody(settingsPath,() => page.locator('#pocketRoughing').selectOption('adaptive')),
      {prefs:{pocketRoughing:'adaptive'}});
    await control('Close (Esc)').click();

    await page.getByRole('option',{name:/Contour: outside/}).click();
    assert.deepEqual(await patchBody(opPath,() => page.getByRole('checkbox',{name:'Holding tabs',exact:true}).check()),
      {params:{holdingTabs:true}});
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-tabWidth',3.5)),{params:{tabWidth:3.5}});
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-tabPlacement').selectOption('typed')),
      {params:{tabPlacement:'typed'},reset:['tabCount']});
    assert.deepEqual(await patchBody(opPath,() => control('+ Typed position').click()),
      {params:{tabPositions:[[0,0]]},reset:['tabCount']});
    await page.getByRole('spinbutton',{name:'Tab 1 X (mm)'}).waitFor();

    await page.getByRole('option',{name:/Chamfer all top edges/}).click();
    const holeEdges = page.getByRole('checkbox',{name:/All hole edges/});
    const outerEdges = page.getByRole('checkbox',{name:/All top outer profile edges/});
    const combined = await patchBody(opPath,() => holeEdges.check());
    assert.deepEqual(combined.targets.filter,['allOuterTopEdges','allHoleEdges']);
    assert.equal(await outerEdges.isChecked(),true);
    const holesOnly = await patchBody(opPath,() => outerEdges.uncheck());
    assert.equal(holesOnly.targets.filter,'allHoleEdges');
    assert.equal(await holeEdges.isChecked(),true);

    await control('+ Add operation…').first().click();
    await page.getByRole('dialog',{name:'Add operation'}).getByRole('button',{name:'Parallel',exact:true}).click();
    await ready();
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-finishStrategy').selectOption('waterline')),
      {params:{finishStrategy:'waterline'}});
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-floorZ',-6)),{params:{floorZ:-6}});
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-finishStrategy').selectOption('')),
      {reset:['finishStrategy']});

    await control('Edit fixtures').click();
    await control('+ Clamp').click();
    await page.getByRole('rowheader',{name:/C1.*Clamp/}).waitFor();
    await ready();
    await page.locator('#tree-op-8').click();
    await pressNumber('#param-clearance',8);
    await page.locator('#readiness').getByText('NOT READY',{exact:true}).waitFor();
  }

  await page.locator('#step-sim').click();
  await page.getByRole('heading',{name:'Simulation',exact:true}).waitFor();
  await control('Run verification').click();
  await page.getByText('Current · checked the latest program',{exact:true}).waitFor();
  await page.locator('#move-number:not(:disabled)').waitFor();
  const positionBefore = Number(await page.locator('#program-position').inputValue());
  await pressNumber('#move-number',3);
  await page.waitForFunction((before) => Number(document.querySelector('#program-position').value) > before,positionBefore);
  assert.equal(await page.locator('#move-number').inputValue(),'3');
  await control('Play').click();
  await control('Pause').click();
  const inspector = page.getByRole('complementary',{name:'Inspector'});
  if (extended) {
    const repairButton = {name:'Fix: Raise clearance to Z 25',exact:true};
    const collision = inspector.locator('li').filter({has:page.getByRole('button',repairButton)});
    const repair = collision.getByRole('button',repairButton);
    const position = await page.getByRole('slider',{name:'Program position'}).inputValue();
    await collision.getByRole('button',{name:'Show location',exact:true}).click();
    await collision.filter({hasText:'Holder hits C1'}).and(inspector.locator('li.sel')).waitFor();
    assert.equal(await page.getByRole('slider',{name:'Program position'}).inputValue(),position);
    assert.equal(await collision.getByRole('button',{name:'Jump to move',exact:true}).count(),0);
    const [fix] = await Promise.all([
      page.waitForRequest((request) => request.method() === 'PATCH' && request.url().endsWith('/ops/op-8')),
      repair.click(),
    ]);
    assert.deepEqual(fix.postDataJSON(),{params:{clearance:25}});
    await ready();
    await repair.waitFor({state:'detached'});
  }
  const group = inspector.locator('.problem-group').filter({hasText:/Material left · [2-9][0-9]* locations/}).first();
  if (extended || await group.count()) {
    await group.locator('summary').click();
    if (extended) {
      await group.getByRole('button',{name:'Jump to move',exact:true}).click();
      await group.locator('li.sel').getByRole('button',{name:'Accept (mark OK)',exact:true}).click();
      await ready();
      await group.getByText('Accepted',{exact:true}).waitFor();
    }
    const location = group.getByRole('button',{name:'Show location',exact:true}).first();
    await location.click();
    await group.locator('li.sel').getByText(extended ? /^XYZ 24\.125, 6, -12$/ : /^XYZ /).waitFor();
  }
  await control('Show verified stock').click();
  await screenshot('04-simulate');
  await ready();
  await control('Post G-code →').click();
  await page.getByRole('heading',{name:'Program preview'}).waitFor();
  await page.locator('#download:enabled').waitFor();
  const post = page.getByRole('group',{name:'Postprocessor'}).getByRole('radio',{name:/LinuxCNC/i});
  assert.equal(await post.isChecked(),true);
  await screenshot('05-post');
  const [file] = await Promise.all([page.waitForEvent('download'),page.locator('#download').click()]);
  assert.equal(file.suggestedFilename(),'bracket-setup1.ngc');
  assert.equal(await file.failure(),null);
  const program = await readFile(await file.path(),'utf8');
  assert.match(program,/\bG(?:20|21|90)\b/i);
  const sheet = page.getByRole('link',{name:'Setup sheet',exact:true});
  assert.match(await sheet.getAttribute('href'),/\/setup-sheet\.html$/);
  assert.equal(await sheet.getAttribute('target'),'_blank');
  const [textSheet] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('link',{name:'Download setup sheet (text)',exact:true}).click(),
  ]);
  assert.equal(textSheet.suggestedFilename(),'bracket-setup-sheet.txt');
  const setupText = await readFile(await textSheet.path(),'utf8');
  assert.match(setupText,/bracket/i);
  await summary();
  await page.waitForFunction((text) => document.querySelector('#job-summary')?.textContent === text,setupText);

  if (extended) {
    await page.getByText('Individual program files',{exact:true}).click();
    const [second] = await Promise.all([page.waitForEvent('download'),control('Download bracket-setup2.ngc').click()]);
    assert.equal(second.suggestedFilename(),'bracket-setup2.ngc');
    assert.equal(await second.failure(),null);

    // Hold the response so the previous program cannot appear current while an edit is pending.
    let release;
    const paused = new Promise((resolve) => { release = resolve; });
    const settingsRoute = async (route) => {
      if (route.request().method() === 'PATCH') await paused;
      await route.continue();
    };
    await page.route('**/api/jobs/*/settings',settingsRoute);
    try {
      await page.getByRole('radio',{name:/Example post plugin/}).check({noWaitAfter:true});
      await page.locator('#download:disabled').waitFor();
      assert.match(await page.locator('#download-state').textContent(),/Waiting for current program/);
    } finally {
      release();
      await page.unroute('**/api/jobs/*/settings',settingsRoute);
    }
    await page.getByRole('textbox',{name:'Tool prefix'}).waitFor();
    await page.locator('#download:enabled').waitFor();
    assert.match(await page.locator('#download').textContent(),/\.tap/);
    await page.getByRole('radio',{name:/LinuxCNC/}).check();
    await page.locator('#download:enabled').waitFor();
    const [saved] = await Promise.all([page.waitForEvent('download'),control('Save job').click()]);
    assert.match(saved.suggestedFilename(),/\.chipwise\.json$/);
    const savedFile = await saved.path();
    assert.ok((await stat(savedFile)).size > 0);
    await page.reload();
    await page.locator('#open-file').setInputFiles({name:saved.suggestedFilename(),mimeType:'application/json',buffer:await readFile(savedFile)});
    await page.locator('#step-paths[aria-current="step"]').waitFor();
    await ready();
    await summary();
    await page.waitForFunction(() => /Ti-6Al-4V.*K1 keep-out/s.test(document.querySelector('#job-summary').textContent));
  }
  assert.deepEqual(errors,[]);
  console.log(`Chipwise CAM smoke passed · ${file.suggestedFilename()}${extended ? ' · extended mock scenarios' : ''}`);
} catch (error) {
  await screenshot('failure').catch(() => {});
  if (errors.length) console.error('Browser errors:',errors);
  throw error;
} finally {
  await context.close();
  await browser.close();
}
