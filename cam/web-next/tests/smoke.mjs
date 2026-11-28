import assert from 'node:assert/strict';
import { mkdir, readFile, stat } from 'node:fs/promises';
import { resolve } from 'node:path';
import { chromium } from 'playwright';
import { checkReload, checkRestoredFindingJump, checkWorkspaceReopen } from './session.mjs';
import { checkFeeds } from './g2-feeds.mjs';
import { checkPlaybackEnd, checkSetupSheetHtml, checkVerifiedStockLegend } from './g2-playback.mjs';
import { checkReadinessOperationDraft, checkReadinessStockSummary, checkStockReview } from './g2-stock.mjs';
import { checkCycleTime } from './g2-timing.mjs';
import { checkReadinessDrawer, checkSetupWorkflow } from './g2-workflow.mjs';
import { checkH2Authoring } from './h2-authoring.mjs';
import { checkLiveTabs } from './i2-tabs.mjs';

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
  await page.locator('#readiness[data-state=ready]').waitFor();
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
async function disclosure(id) {
  const details = page.locator(id);
  if (!await details.evaluate((node) => node.open)) await details.locator(':scope > summary').click();
}
async function setupSection(section) {
  await page.locator('#step-setup').click();
  await disclosure(`#setup-${section}`);
  await page.locator(`#setup-${section}[open]`).waitFor();
}
async function jobAction(name) {
  await disclosure('#job-menu');
  await control(name).click();
}
async function testToolSelection() {
  await setupSection('tools');
  const writes = [];
  const toolPatch = (request) => request.method() === 'PATCH' && new URL(request.url()).pathname.endsWith('/settings') && request.postDataJSON().tools;
  const recordWrite = (request) => { if (toolPatch(request)) writes.push(request.postDataJSON().tools); };
  page.on('request',recordWrite);
  try {
    // Deliver one burst of checkbox events; browser frame timing varies across GPU runners.
    await page.getByRole('checkbox',{name:/Use only checked tools/}).check();
    await control('Select none').click();
    const selected = await page.locator('.tool-list input').evaluateAll((inputs) => {
      const first = inputs.slice(0,2).map((input) => input.id);
      // Each edit re-renders the list, so click the current element for each ID.
      first.forEach((id) => document.getElementById(id).click());
      return first.map((id) => id.slice('allowed-'.length));
    });
    assert.equal(selected.length,2);
    await page.waitForFunction(() => ['ready','blocked'].includes(document.querySelector('#readiness').dataset.state));
    const allowedWrites = writes.filter((write) => Array.isArray(write.allowed));
    assert.deepEqual(allowedWrites.map((write) => write.allowed),[selected]);
    await control('Select all').click();
    await ready();
    assert.equal(await page.locator('.tool-list input:not(:checked)').count(),0);
    await Promise.all([
      page.waitForRequest(toolPatch),
      page.getByRole('checkbox',{name:/Use only checked tools/}).uncheck(),
    ]);
    await ready();
  } finally {
    page.off('request',recordWrite);
  }
}
async function summary() {
  await jobAction('Job summary (text)');
  const text = page.locator('#job-summary');
  await text.waitFor();
  return text.textContent();
}
async function closeDialog() {
  await page.getByRole('dialog').press('Escape');
  await page.getByRole('dialog').waitFor({state:'hidden'});
}

async function downloadProgram(pattern) {
  const [file] = await Promise.all([page.waitForEvent('download'),page.locator('#download').click()]);
  assert.equal(file.suggestedFilename(),'bracket-setup1.ngc');
  assert.equal(await file.failure(),null);
  const program = await readFile(await file.path(),'utf8');
  assert.match(program,/\bG(?:20|21|90)\b/i);
  if (pattern) assert.match(program,pattern);
  return file.suggestedFilename();
}
async function downloadSetupSheet() {
  const [file] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('link',{name:'Download setup sheet (text)',exact:true}).click(),
  ]);
  assert.equal(file.suggestedFilename(),'bracket-setup-sheet.txt');
  assert.equal(await file.failure(),null);
  const text = await readFile(await file.path(),'utf8');
  assert.match(text,/bracket/i);
  return text;
}

async function checkPostedPathCache() {
  const isPaths = (response) => new URL(response.url()).pathname.endsWith('/toolpaths') && response.ok();
  await page.locator('#step-sim').click();
  const [postedPaths] = await Promise.all([
    page.waitForResponse(isPaths),
    page.reload(),
  ]);
  assert.ok((await postedPaths.json()).ops.some(({lineMap}) => lineMap.some((line) => line != null)));
  // Let the viewport apply the posted paths before making a display-only edit.
  await page.locator('#move-number:not(:disabled)').waitFor();
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const path = new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href;
  const job = await (await page.request.get(path)).json();
  const op = job.setups[0].ops[0];
  const [freshPaths, edited] = await Promise.all([
    page.waitForResponse(isPaths),
    page.request.patch(`${path}/ops/${encodeURIComponent(op.id)}`,{
      data:{rev:job.rev,name:op.name + ' reviewed'},
    }),
  ]);
  assert.equal(edited.status(),200);
  assert.equal((await edited.json()).job.planRevision,job.planRevision);
  assert.ok((await freshPaths.json()).ops.every(({lineMap}) => lineMap.every((line) => line == null)));
}

async function checkSpindlePower() {
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const snapshot = await (await page.request.get(new URL(`/api/jobs/${jobId}`,page.url()).href)).json();
  const op = snapshot.setups.flatMap(({ops}) => ops).find(({kind,readouts}) => kind === 'facing' && readouts.powerPct > 0);
  assert.ok(op,'the current facing plan should report spindle power');
  await page.locator('#step-paths').click();
  await page.locator(`[id="tree-${op.id}"]`).click();
  const power = page.locator('.feed-readouts div').filter({hasText:'Spindle power'}).locator('dd');
  assert.equal(await power.textContent(),`${op.readouts.powerPct}%`);
  return op.readouts.powerPct;
}

try {
  await page.goto(url);
  await page.getByRole('heading',{name:'Open a STEP file to start'}).waitFor();
  assert.equal(await page.getByRole('button',{name:/Try a sample:/}).count(),3);
  await screenshot('00-empty');
  await control('Try a sample: Bracket').click();
  await page.locator('#step-paths[aria-current="step"]').waitFor();
  await ready();
  const native = await page.evaluate(async () => {
    const {jobId} = JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1'));
    const response = await fetch(`/api/jobs/${encodeURIComponent(jobId)}`);
    return Number.isInteger((await response.json()).planRevision);
  });
  if (native) {
    const prompt = page.getByRole('group',{name:'Import workholding'});
    const held = prompt.getByRole('combobox',{name:'How is the part held?'});
    assert.equal(await held.inputValue(),'vise');
    const consequence = prompt.locator('#workholding-consequence');
    assert.match(await consequence.textContent(),/Profile stops at Z.*attached/);
    await held.selectOption('plate');
    assert.match(await consequence.textContent(),/Use tabs/);
    await held.selectOption('vise');
    await prompt.getByRole('button',{name:'Use workholding'}).click();
    await prompt.waitFor({state:'hidden'});
    await ready();
    await checkWorkspaceReopen(page);
  }
  assert.equal(await page.locator('#readiness button:visible').count(),1);
  await checkReadinessDrawer(page);
  if (native) await checkReadinessOperationDraft(page);
  assert.equal(await page.locator('#dock').isVisible(),false);
  assert.equal(await control('Delete').count(),0);
  await control('Operation actions').click();
  await page.getByRole('dialog').getByRole('button',{name:'Duplicate'}).waitFor();
  await closeDialog();
  const cuttingControls = await page.locator('.op-inspector input:visible, .op-inspector select:visible').count();
  assert.ok(cuttingControls >= 4 && cuttingControls <= 6,`expected 4–6 visible cutting controls, saw ${cuttingControls}`);
  if (native) {
    await checkCycleTime(page);
    await checkFeeds(page);
    await checkH2Authoring(page);
  }
  await screenshot('01-workbench');
  if (extended) await checkRestoredFindingJump(page);

  await testToolSelection();
  await setupSection('stock');
  await page.locator('#setup-stock label[for="top"]').click();
  assert.equal(await page.getByRole('spinbutton',{name:'Top +Z (mm)',exact:true}).evaluate(
    (input) => input === document.activeElement),true,'the stock top label should focus its numeric input');

  await setupSection('coolant');
  await page.locator('#setup-coolant').getByText(/material profile recommends flood\./i).waitFor();
  assert.equal(await page.locator('#coolant').inputValue(),'auto');
  await page.locator('#coolant').selectOption('off');
  await page.waitForFunction(() => document.querySelector('#coolant')?.value === 'off');
  await ready();
  await page.locator('#coolant').selectOption('auto');
  await page.locator('#setup-coolant').getByText(/material profile recommends flood\./i).waitFor();
  await ready();
  await page.locator('#step-paths').click();
  const previousPower = native ? await checkSpindlePower() : null;

  await setupSection('material');
  const titanium = page.locator('#material option').filter({hasText:/Ti-6Al-4V|Titanium/i}).first();
  const titaniumLabel = (await titanium.textContent()).trim();
  const titaniumId = await titanium.getAttribute('value');
  await page.locator('#material').selectOption(titaniumId);
  await page.waitForFunction((id) => document.querySelector('#material')?.value === id,titaniumId);
  await ready();
  if (native) assert.notEqual(await checkSpindlePower(),previousPower);
  await setupSection('fixtures');
  await control('+ Keep-out at part corner…').click();
  const corner = page.getByRole('dialog',{name:'Keep-out at part corner'});
  await corner.waitFor();
  await corner.getByRole('spinbutton',{name:'Size X (mm)'}).fill('18');
  await corner.getByRole('spinbutton',{name:'Size Y (mm)'}).fill('16');
  await corner.getByRole('button',{name:'Add keep-out',exact:true}).click();
  await page.getByRole('rowheader',{name:/K1.*Keep-out/}).waitFor();
  await page.locator('#readiness:is([data-state=ready], [data-state=blocked])').waitFor();
  if (await page.locator('#readiness').getAttribute('data-state') === 'blocked') {
    // The native bracket leaves checked stock after adding the corner exclusion.
    await page.locator('#step-post').click();
    await page.locator('#download:disabled').waitFor();
    assert.match(await downloadSetupSheet(),/NOT READY/i);
    const postAnyway = page.locator('#post-anyway');
    await postAnyway.click();
    const consent = page.getByRole('dialog',{name:'Confirm program override'});
    await consent.waitFor();
    await closeDialog();
    assert.equal(await page.locator('#download').isDisabled(),true);
    await postAnyway.click();
    await consent.getByRole('textbox',{name:'Type POST ANYWAY'}).fill('POST ANYWAY');
    await consent.getByRole('button',{name:'Post anyway',exact:true}).click();
    await page.locator('#download:enabled').waitFor();
    await downloadProgram(/Operator override: POST ANYWAY/);
    assert.equal(await page.locator('#readiness').getAttribute('data-state'),'blocked');
    await disclosure('#post-options');
    await page.locator('#program-number').fill('O1234');
    await page.locator('#program-number').press('Enter');
    await postAnyway.waitFor();
    assert.equal(await page.locator('#download').isDisabled(),true);
    await control('Readiness details').click();
    if (native) await checkReadinessStockSummary(page);
    const show = page.getByRole('dialog').locator('[data-action="show-readiness-target"][data-value^="blocker:"]').first();
    const grouped = await show.textContent() === 'Show occurrences';
    if (!grouped) assert.match(await show.textContent(),/Show in Simulate/);
    await show.click();
    if (grouped) {
      await page.locator('#step-post[aria-current="step"]').waitFor();
      await page.getByRole('dialog').getByRole('button',{name:'Show in Simulate',exact:true}).first().click();
    }
    await page.locator('#step-sim[aria-current="step"]').waitFor();
    await checkStockReview(page);
    await ready();
    await setupSection('fixtures');
  }
  await ready();
  assert.equal(await page.getByRole('spinbutton',{name:'K1 size X (mm)'}).inputValue(),'18');
  await page.locator('#inspector .pbody').evaluate((panel) => { panel.scrollTop = 0; });
  await screenshot('03-job-setup');
  const text = await summary();
  assert.ok(text.includes(titaniumLabel) || text.includes(titaniumId) || /titanium|ti-6al-4v/i.test(text));
  assert.match(text,/K1|keep.?out/i);
  await closeDialog();

  if (extended) {
    const history = page.getByRole('group',{name:'Edit history'});
    await history.getByRole('button',{name:'Undo',exact:true}).click();
    await ready();
    assert.doesNotMatch(await summary(),/K1 keep-out/);
    await closeDialog();
    await history.getByRole('button',{name:'Redo',exact:true}).click();
    await ready();
    assert.match(await summary(),/K1 keep-out/);
    await closeDialog();
  }

  // Reload must reopen the same server job with its current material and fixture.
  await checkReload(page);
  await ready();
  assert.match(await summary(),/K1|keep.?out/i);
  await closeDialog();

  if (extended) {
    await page.locator('#step-paths').click();
    await disclosure('#view-geometry');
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
    await page.locator('#readiness[data-state=blocked]').waitFor();
    await page.locator('#param-feed[aria-invalid=true]').waitFor();
    assert.equal(await page.locator('#param-feed').inputValue(),'900000');
    await screenshot('02-inspector');
    await page.getByRole('button',{name:'Reset Feed to calculated'}).click();
    await ready();

    await disclosure('#inspector .op-more');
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
    await page.locator('#step-paths').click();

    await page.getByRole('option',{name:/Contour: outside/}).click();
    await disclosure('#inspector .op-more');
    assert.deepEqual(await patchBody(opPath,() => page.getByRole('checkbox',{name:'Holding tabs',exact:true}).check()),
      {params:{holdingTabs:true}});
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-tabWidth',3.5)),{params:{tabWidth:3.5}});
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-tabPlacement').selectOption('typed')),
      {params:{tabPlacement:'typed'},reset:['tabCount']});
    const tabPatch = await patchBody(opPath,() => control('+ Typed position').click());
    assert.equal(tabPatch.params.tabPositions.length,1);
    assert.deepEqual(tabPatch.reset,['tabCount']);
    await page.getByRole('spinbutton',{name:'Tab 1 X (mm)'}).waitFor();

    await page.getByRole('option',{name:/Chamfer all top edges/}).click();
    await disclosure('#inspector .op-more');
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

    await setupSection('fixtures');
    await control('+ Clamp').click();
    await page.getByRole('rowheader',{name:/C1.*Clamp/}).waitFor();
    await ready();
    await page.locator('#step-paths').click();
    await page.locator('#tree-op-8').click();
    await disclosure('#inspector .op-more');
    await pressNumber('#param-clearance',8);
    await page.locator('#readiness[data-state=blocked]').waitFor();
  }

  await page.locator('#step-sim').click();
  await page.getByRole('heading',{name:'Simulation',exact:true}).waitFor();
  await disclosure('#verification-settings');
  // The mock always emits a predictable intermediate percentage.
  const intermediateProgress = extended ? page.evaluate(() => new Promise((resolve) => {
    const progress = new MutationObserver(() => {
      if (['#readiness', '.sim-head .sub'].every((selector) =>
        document.querySelector(selector)?.textContent.includes('45%'))) {
        progress.disconnect();
        clearTimeout(timeout);
        resolve(true);
      }
    });
    const timeout = setTimeout(() => { progress.disconnect(); resolve(false); }, 15_000);
    progress.observe(document.querySelector('#app'), {childList:true, subtree:true});
  })) : Promise.resolve();
  await control('Run verification').click();
  await page.getByText(/^Verified · revision /).waitFor();
  if (extended) assert(await intermediateProgress, 'intermediate progress appears in readiness and simulation');
  await page.locator('#move-number:not(:disabled)').waitFor();
  const playhead = page.getByRole('slider',{name:'Program position'});
  assert.equal(await playhead.getAttribute('min'),'0');
  await pressNumber('#move-number',3);
  await page.waitForFunction(() => Number(document.querySelector('#program-position').value) > 0);
  const thirdMoveEnd = Number(await playhead.inputValue());
  await control('Next move').click();
  await page.waitForFunction(() => document.querySelector('#move-number').value === '4');
  assert.ok(Number(await playhead.inputValue()) > thirdMoveEnd);
  await control('Previous move').click();
  await page.waitForFunction(() => document.querySelector('#move-number').value === '3');
  assert.equal(Number(await playhead.inputValue()),thirdMoveEnd);
  const speeds = page.getByRole('combobox',{name:'Speed'});
  assert.deepEqual(await speeds.locator('option').evaluateAll((options) => options.map((item) => Number(item.value))),[1,2,5,10,25,50,100]);
  await speeds.selectOption('2');
  await control('Play').click();
  await control('Pause').click();
  await checkPlaybackEnd(page);
  const inspector = page.getByRole('complementary',{name:'Inspector'});
  if (extended) {
    await inspector.getByRole('button',{name:/Jump to first.*(holder|collision)/i}).click();
    const repairButton = {name:'Fix: Raise clearance to Z 25',exact:true};
    const collision = inspector.locator('li.finding-location').filter({has:page.getByRole('button',repairButton)});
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
  if (extended) {
    const family = inspector.locator('.finding-family').filter({hasText:/Material left/}).first();
    await family.getByRole('button',{name:/Jump to first/}).click();
    const selected = family.locator('li.sel');
    await selected.getByRole('button',{name:'Accept this note…'}).click();
    const confirm = page.getByRole('dialog');
    await confirm.getByRole('button',{name:'Accept note #2'}).waitFor();
    // Dismissing the scope confirmation must leave the finding actionable.
    await closeDialog();
    await selected.getByRole('button',{name:'Accept this note…'}).click();
    await confirm.getByRole('button',{name:'Accept note #2'}).click();
    await ready();
    await family.getByText('Accepted',{exact:true}).waitFor();
    await family.getByRole('button',{name:'Show location',exact:true}).first().click();
    await selected.getByText(/XYZ 24\.13, 6, -12/).waitFor();
  } else {
    const jump = inspector.getByRole('button',{name:/Jump to first/}).first();
    if (await jump.count()) {
      await jump.click();
      await inspector.locator('.finding-family details[open] .finding-location.sel').waitFor();
    }
  }
  await control('Show verified stock').click();
  if (native) await checkVerifiedStockLegend(page);
  await screenshot('04-simulate');
  await ready();
  await page.locator('#step-post').click();
  assert.equal(await page.locator('#dock').isVisible(),false);
  await page.getByRole('heading',{name:'Post G-code',exact:true}).waitFor();
  await page.locator('#download:enabled').waitFor();
  assert.equal(await page.locator('#post-preview').evaluate((el) => el.open),false);
  assert.equal(await page.locator('#post-options').evaluate((el) => el.open),false);
  await screenshot('05-post');
  await disclosure('#post-options');
  const post = page.getByRole('group',{name:'Postprocessor'}).getByRole('radio',{name:/LinuxCNC/i});
  assert.equal(await post.isChecked(),true);
  const retract = page.locator('#post-opt-g28');
  assert.equal(await retract.isChecked(),true);
  if (native) {
    const path = page.locator('#post-opt-pathMode');
    assert.equal(await path.isVisible(),false);
    await disclosure('#post-more-options');
    assert.equal(await path.inputValue(),'blend');
    assert.equal(await page.locator('#post-opt-blendTolerance').inputValue(),'0.01');
    assert.equal(await page.locator('#post-opt-naiveCamTolerance').inputValue(),'0.01');
    for (const mode of ['exact','blend']) {
      await Promise.all([
        page.waitForRequest((request) => request.method() === 'POST' && request.url().endsWith('/post') &&
          request.postDataJSON().options.pathMode === mode),
        path.selectOption(mode),
      ]);
      await page.locator('#download:enabled').waitFor();
      await downloadProgram(mode === 'exact' ? /^G61\.1\b/m : /^G64 P0\.01 Q0\.01\b/m);
    }
  }
  if (extended) {
    for (const enabled of [false,true]) {
      await Promise.all([
        page.waitForRequest((request) => request.method() === 'POST' && request.url().endsWith('/post') &&
          request.postDataJSON().options.g28 === enabled),
        retract.setChecked(enabled),
      ]);
      await page.locator('#download:enabled').waitFor();
    }
  }
  await disclosure('#post-preview');
  await page.getByRole('textbox',{name:'Search G-code'}).waitFor();
  const filename = await downloadProgram();
  const sheet = page.getByRole('link',{name:'Setup sheet',exact:true});
  assert.match(await sheet.getAttribute('href'),/\/setup-sheet\.html(?:\?|$)/);
  assert.equal(await sheet.getAttribute('target'),'_blank');
  const setupText = await downloadSetupSheet();
  await checkSetupSheetHtml(page,!native);
  // The report and the cached summary can be rendered in adjacent minutes.
  const reportContent = (text) => text.replace(/(generated\s+)\d{4}-\d{2}-\d{2}\s+\d{2}:\d{2}/i,'$1<time>');
  assert.equal(reportContent(await summary()),reportContent(setupText));
  await closeDialog();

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
      assert.match(await page.locator('#download-state').textContent(),/Waiting for current program edits to finish planning|Waiting for verification of revision/);
    } finally {
      release();
      await page.unroute('**/api/jobs/*/settings',settingsRoute);
    }
    await page.getByRole('textbox',{name:'Tool prefix'}).waitFor();
    await page.locator('#download:enabled').waitFor();
    assert.match(await page.locator('#download').textContent(),/\.tap/);
    await page.getByRole('radio',{name:/LinuxCNC/}).check();
    await page.locator('#download:enabled').waitFor();
    const [saved] = await Promise.all([page.waitForEvent('download'),jobAction('Save job')]);
    assert.match(saved.suggestedFilename(),/\.chipwise\.json$/);
    const savedFile = await saved.path();
    assert.ok((await stat(savedFile)).size > 0);
    await page.locator('#open-file').setInputFiles({name:saved.suggestedFilename(),mimeType:'application/json',buffer:await readFile(savedFile)});
    await page.locator('#step-paths[aria-current="step"]').waitFor();
    await ready();
    assert.match(await summary(),/Ti-6Al-4V.*K1 keep-out/s);
    await closeDialog();
  }
  if (native) {
    await checkPostedPathCache();
    await checkSetupWorkflow(context,url);
    await checkLiveTabs(context,url);
  }
  assert.deepEqual(errors,[]);
  console.log(`Chipwise CAM smoke passed · ${filename}${extended ? ' · extended mock scenarios' : ''}`);
} catch (error) {
  await screenshot('failure').catch(() => {});
  if (errors.length) console.error('Browser errors:',errors);
  throw error;
} finally {
  await context.close();
  await browser.close();
}
