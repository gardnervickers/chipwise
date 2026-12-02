import assert from 'node:assert/strict';
import { mkdir, readFile, stat } from 'node:fs/promises';
import { resolve } from 'node:path';
import { openWorkbench } from './browser.mjs';
import { checkSimulationFixtures } from './playback-perf.mjs';
import { checkSimulationSetups } from './simulation-setups.mjs';
import { checkReload, checkRestoredFindingJump } from './session.mjs';
import { checkFeeds } from './g2-feeds.mjs';
import { checkPlaybackEnd, checkSetupSheetHtml, checkVerifiedStockLegend } from './g2-playback.mjs';
import { checkReadinessStockSummary, checkStockReview } from './g2-stock.mjs';
import { checkCycleTime } from './g2-timing.mjs';
import { checkReadinessDrawer, checkSetupWorkflow } from './g2-workflow.mjs';
import { checkFinishLimits, checkH2Authoring } from './h2-authoring.mjs';

const output = process.env.CHIPWISE_SCREENSHOTS;
const extended = process.env.CHIPWISE_MOCK_EXTENDED === '1';
const {browser,url,native,close} = await openWorkbench();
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
  await page.locator('#readiness:is([data-state=ready], [data-state=incomplete])').waitFor();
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
    // Small cutters take the native planner a while to rough the bracket.
    await page.waitForFunction(() => ['ready','incomplete','blocked'].includes(document.querySelector('#readiness').dataset.state),null,{timeout:90_000});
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
async function checkListScroll() {
  const size = page.viewportSize();
  try {
    for (const [width,height] of [[1440,640],[740,600]]) {
      await page.setViewportSize({width,height});
      const list = page.locator('#tree .op-list');
      await list.hover();
      for (let i = 0; i < 12; i++) await page.mouse.wheel(0,400);
      await page.waitForFunction(() => {
        const list = document.querySelector('#tree .op-list');
        return list.scrollTop > 0 && list.scrollTop + list.clientHeight >= list.scrollHeight - 1;
      });
      assert.deepEqual(await page.evaluate(() => [scrollY,document.documentElement.scrollHeight - innerHeight]),[0,0],
        'scrolling the operation list must not scroll the page');
      assert.equal(await page.locator('#tree .op').last().evaluate((op) =>
        op.getBoundingClientRect().bottom <= op.closest('.op-list').getBoundingClientRect().bottom + 1),true);
    }
  } finally {
    await page.setViewportSize(size);
    await page.locator('#tree .op-list').evaluate((list) => { list.scrollTop = 0; });
  }
}
async function summary() {
  await jobAction('Job summary (text)');
  const text = page.locator('#job-summary');
  await text.waitFor();
  return text.textContent();
}
// Moves name the operation and a step, so the server applies them to its current order.
async function checkMoveOperation() {
  const snapshot = async () => {
    const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
    return (await page.request.get(new URL(`/api/jobs/${jobId}`,page.url()).href)).json();
  };
  const op = (await page.locator('.op[role=option][aria-selected=true]').getAttribute('id')).slice('tree-'.length);
  const setupOf = (job) => job.setups.find((setup) => setup.ops.some(({id}) => id === op));
  const order = async () => setupOf(await snapshot()).ops.map(({id}) => id);
  const setup = setupOf(await snapshot()).id;
  const before = await order();
  const index = before.indexOf(op);
  const by = index < before.length-1 ? 1 : -1;
  const move = async (step) => {
    await control('Operation actions').click();
    const [request] = await Promise.all([
      page.waitForRequest((request) => request.method() === 'POST' && request.url().endsWith('/ops/reorder')),
      page.getByRole('dialog').getByRole('button',{name:step > 0 ? 'Move down' : 'Move up',exact:true}).click(),
    ]);
    await ready();
    assert.deepEqual(request.postDataJSON(),{setup,op,by:step});
  };
  await move(by);
  const after = await order();
  assert.equal(after.indexOf(op),index+by);
  assert.deepEqual([...after].sort(),[...before].sort());
  await page.locator('#inspector').getByText(/^Moved /).waitFor();
  await move(-by);
  assert.deepEqual(await order(),before);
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
  await page.locator('#step-paths').click();
  const [postedPaths] = await Promise.all([
    page.waitForResponse(isPaths),
    page.reload(),
  ]);
  // Display paths come from the canonical toolpath, so they carry no posted line numbers, even after posting.
  const unattributed = ({ops}) => ops.every(({kinds,lineMap}) => lineMap.length === kinds.length && lineMap.every((line) => line === null));
  const posted = await postedPaths.json();
  assert.ok(posted.ops.some(({kinds}) => kinds.length));
  assert.ok(unattributed(posted));
  // Let the viewport apply the posted paths before making a display-only edit.
  await page.locator('#program-position:enabled').waitFor();
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const path = new URL(`/api/jobs/${encodeURIComponent(jobId)}`,page.url()).href;
  const job = await (await page.request.get(path)).json();
  const op = job.setups[0].ops[0];
  // A display-only edit keeps the plan, and without line numbers to expire the cached paths stay current.
  let refetched = false;
  const onResponse = (response) => { if (isPaths(response)) refetched = true; };
  page.on('response',onResponse);
  const edited = await page.request.patch(`${path}/ops/${encodeURIComponent(op.id)}`,{
    data:{rev:job.rev,name:op.name + ' reviewed'},
  });
  assert.equal(edited.status(),200);
  assert.equal((await edited.json()).job.planRevision,job.planRevision);
  await page.locator('#tree').getByText(op.name + ' reviewed').first().waitFor();
  await page.locator('#program-position:enabled').waitFor();
  page.off('response',onResponse);
  assert.equal(refetched,false);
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

async function checkEmptyProgram() {
  const message = 'no toolpaths yet: no strategies are available';
  const operations = page.locator('#tree [role="option"]');
  const initialCount = await operations.count();
  assert.ok(initialCount > 0, 'Bracket opened without suggested operations');
  assert.match(await page.locator('.op-inspector').innerText(), /no strategy available yet for/);
  await page.locator('#tree').getByText(message,{exact:true}).waitFor();
  await control('Operation actions').click();
  await page.getByRole('dialog').getByRole('button',{name:'Duplicate',exact:true}).click();
  await page.waitForFunction((count) => document.querySelectorAll('#tree [role="option"]').length === count,initialCount + 1);
  await control('Undo').click();
  await page.waitForFunction((count) => document.querySelectorAll('#tree [role="option"]').length === count,initialCount);
  await control('Readiness details').click();
  await page.getByRole('dialog').getByText(message,{exact:true}).waitFor();
  assert.equal(await control('Run verification').isDisabled(),true);
  await closeDialog();
  assert.equal(await control('Play').isDisabled(),true);
  await page.locator('#step-post').click();
  await page.getByText(message,{exact:true}).waitFor();
  assert.equal(await page.locator('#download').isDisabled(),true);
  assert.ok((await downloadSetupSheet()).includes(message));
  assert.deepEqual(errors,[]);
  console.log('Chipwise CAM smoke passed · authoring and empty program');
}

async function run() {
  await page.goto(url);
  await page.getByRole('heading',{name:'Open a STEP file to start'}).waitFor();
  assert.equal(await page.getByRole('button',{name:/Try a sample:/}).count(),3);
  await screenshot('00-empty');
  await control('Try a sample: Bracket').click();
  await page.locator('#step-paths[aria-current="step"]').waitFor();
  if (native) {
    const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
    const response = await fetch(new URL(`/api/jobs/${jobId}`,page.url()),{signal:AbortSignal.timeout(10_000)});
    assert(response.ok, `Job snapshot returned HTTP ${response.status}`);
    const snapshot = await response.json();
    if (snapshot.programEmpty) return checkEmptyProgram();
    // Bracket also suggests operations without a strategy, and holes that need roughing or rigid tapping first.
    let rev = snapshot.rev;
    for (const op of snapshot.setups.flatMap(({ops}) => ops).filter((op) => ['unavailable','refused'].includes(op.status) && op.enabled)) {
      const edit = await page.request.patch(new URL(`/api/jobs/${jobId}/ops/${op.id}`,page.url()).href,{data:{rev,enabled:false}});
      assert.ok(edit.ok(),await edit.text());
      rev = (await edit.json()).rev;
    }
  }
  await ready();
  assert.equal(await page.locator('#readiness button:visible').count(),1);
  await checkReadinessDrawer(page);
  assert.equal(await page.locator('#dock').isVisible(),true);
  assert.equal(await control('Delete').count(),0);
  await control('Operation actions').click();
  await page.getByRole('dialog').getByRole('button',{name:'Duplicate'}).waitFor();
  await closeDialog();
  await checkMoveOperation();
  const cuttingControls = await page.locator('.op-inspector input:visible, .op-inspector select:visible').count();
  assert.ok(cuttingControls >= 4 && cuttingControls <= 6,`expected 4–6 visible cutting controls, saw ${cuttingControls}`);
  if (native) {
    await checkCycleTime(page);
    await checkFeeds(page);
    await checkH2Authoring(page);
  }
  await screenshot('01-workbench');
  await checkListScroll();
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
  const currentJob = async () => {
    const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
    return (await page.request.get(new URL(`/api/jobs/${jobId}`,page.url()).href)).json();
  };
  const cut = (job) => job.setups.flatMap(({ops}) => ops)
    .filter((op) => op.enabled && op.status === 'generated' && ['facing','contour'].includes(op.kind)).map(({kind}) => kind);
  const cutBefore = native ? cut(await currentJob()) : [];
  if (native) assert.ok(cutBefore.includes('facing'),'Expected a generated facing path before K1');
  await setupSection('fixtures');
  await control('+ Keep-out at part corner…').click();
  const corner = page.getByRole('dialog',{name:'Keep-out at part corner'});
  await corner.waitFor();
  await corner.getByRole('spinbutton',{name:'Size X (mm)'}).fill('18');
  await corner.getByRole('spinbutton',{name:'Size Y (mm)'}).fill('16');
  await corner.getByRole('button',{name:'Add keep-out',exact:true}).click();
  await page.getByRole('rowheader',{name:/K1.*Keep-out/}).waitFor();
  await page.locator('#readiness:is([data-state=ready], [data-state=incomplete], [data-state=blocked], [data-state=idle])').waitFor();
  if (native) {
    // The K1 corner covers part of the profile. Planning trims those paths around it and reports the leftover.
    const job = await currentJob(), {jobId} = job;
    const operations = job.setups.flatMap(({ops}) => ops);
    const leftovers = job.readiness.notes
      .filter(({kind}) => kind === 'left')
      .flatMap(({target,targets}) => targets || [target]);
    for (const kind of cutBefore) {
      const op = operations.find((op) => op.kind === kind && op.enabled);
      assert.equal(op?.status,'generated',op?.reason || `Expected K1 to leave a generated ${kind} path`);
      assert.ok(leftovers.some((target) => target?.op === op.id && target.fixture === 'K1'),
        `Expected K1 to be named in the ${kind} leftover note`);
    }
    await setupSection('fixtures');
    // Move K1 clear of the part, keeping its size for the checks below.
    const {corner,depth,...moved} = job.fixtures.items.find(({id}) => id === 'K1');
    const items = job.fixtures.items.map((item) => item.id === 'K1' ? {...moved,center:[-200,-200]} : item);
    const put = await page.request.put(new URL(`/api/jobs/${jobId}/fixtures`,page.url()).href,
      {data:{...job.fixtures,items,rev:job.rev}});
    assert.ok(put.ok(),await put.text());
    await ready();
    await setupSection('fixtures');
  }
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
    await page.getByRole('dialog').locator('[data-action="show-readiness-target"][data-value^="blocker:"]').first().click();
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
    await disclosure('#view-display');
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
    const feed = page.locator('#param-feed');
    const calculatedFeed = await feed.getAttribute('placeholder');
    assert.equal(await feed.inputValue(),'');
    assert.ok(Number(calculatedFeed) > 0);
    await pressNumber('#param-feed',900000);
    await page.locator('#readiness[data-state=blocked]').waitFor();
    await page.locator('#param-feed[aria-invalid=true]').waitFor();
    assert.equal(await page.locator('#param-feed').inputValue(),'900000');
    await screenshot('02-inspector');
    const opPath = /\/ops\/[^/]+$/;
    assert.equal(await feed.getAttribute('placeholder'),calculatedFeed);
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-feed','')),{reset:['feed']});
    assert.equal(await feed.inputValue(),'');
    assert.equal(await feed.getAttribute('placeholder'),calculatedFeed);
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-feed',525)),{params:{feed:525}});
    assert.deepEqual(await patchBody(opPath,() => page.getByRole('button',{name:'Reset Feed to calculated'}).click()),{reset:['feed']});
    await disclosure('#inspector .op-more');
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-linking').selectOption('oneWay')),
      {params:{linking:'oneWay'}});
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-passAngle',0)),
      {params:{passAngle:0}});

    await setupSection('prefs');
    const settingsPath = /\/settings$/;
    assert.deepEqual(await patchBody(settingsPath,() => pressNumber('#finishAllowance-walls',.35)),
      {prefs:{finishAllowance:{walls:.35,floors:.2}}});
    assert.deepEqual(await patchBody(settingsPath,() => pressNumber('#finishAllowance-floors',.25)),
      {prefs:{finishAllowance:{walls:.35,floors:.25}}});
    assert.deepEqual(await patchBody(settingsPath,() => pressNumber('#maxEngagementPct',9)),
      {prefs:{maxEngagementPct:9}});
    assert.equal(await page.locator('#pocketRoughing').count(),0);
    await page.locator('#step-paths').click();

    await page.getByRole('option',{name:/Counterbore/}).click();
    const arcs = page.getByLabel('Arc and helix feeds');
    await arcs.getByText('Arc tool centre',{exact:true}).waitFor();
    await arcs.getByText('200–250 mm/min',{exact:true}).waitFor();
    await arcs.getByText('Outer edge equivalent',{exact:true}).waitFor();
    await arcs.getByText('300–375 mm/min',{exact:true}).waitFor();
    await page.getByRole('option',{name:/Contour: outside/}).click();
    await disclosure('#inspector .op-more');
    assert.deepEqual(await patchBody(opPath,() => page.getByRole('checkbox',{name:'Holding tabs',exact:true}).check()),
      {params:{holdingTabs:true}});
    assert.deepEqual(await patchBody(opPath,() => pressNumber('#param-tabWidth',3.5)),{params:{tabWidth:3.5}});
    assert.deepEqual(await patchBody(opPath,() => page.locator('#param-tabPlacement').selectOption('typed')),
      {params:{tabPlacement:'typed'},reset:['tabCount']});
    assert.deepEqual(await patchBody(opPath,() => control('+ Typed position').click()),
      {params:{tabPositions:[[0,0]]},reset:['tabCount']});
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
    assert.equal(await page.locator('#param-finishStrategy').count(),0);
    await page.locator('[data-action="open-panel"][data-value="limits"]').click();
    await page.locator('[data-bind="panel-field:floorZ"]').fill('-6');
    assert.deepEqual(await patchBody(opPath,() => control('Apply and plan').click()),{params:{floorZ:-6}});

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

  await page.locator('#step-paths').click();
  await page.locator('#tree [data-action=select-setup]').first().click();
  await control('Readiness details').click();
  const details = page.getByRole('dialog',{name:'Readiness details'});
  // The mock's intermediate percentage lasts less than a Playwright polling interval.
  const progress = extended && page.evaluate(() => new Promise((resolve) => {
    const node = document.querySelector('#readiness');
    const observer = new MutationObserver(() => {
      if (node.textContent.includes('45%')) { observer.disconnect(); clearTimeout(timer); resolve(true); }
    });
    const timer = setTimeout(() => { observer.disconnect(); resolve(false); }, 5000);
    observer.observe(node,{childList:true,subtree:true});
  }));
  await control('Run verification').click();
  if (extended) assert.ok(await progress,'verification progress reaches the readiness bar');
  await details.getByRole('status').filter({hasText:/^(?:Ready to run|Part incomplete ·|Posting blocked ·|Checked stock changed since acceptance)/}).waitFor();
  await closeDialog();
  const playhead = page.getByRole('slider',{name:'Program position'});
  await page.locator('#program-position:enabled').waitFor();
  assert.equal(await playhead.getAttribute('min'),'0');
  await control('Next move').click();
  const firstMoveEnd = Number(await playhead.inputValue());
  assert.ok(firstMoveEnd > 0);
  await control('Next move').click();
  assert.ok(Number(await playhead.inputValue()) > firstMoveEnd);
  await control('Previous move').click();
  assert.equal(Number(await playhead.inputValue()),firstMoveEnd);
  const speeds = page.getByRole('combobox',{name:'Speed'});
  const rates = await speeds.locator('option').allTextContents();
  assert.deepEqual(rates.map((rate) => rate.trim().toLowerCase()),['1×','5×','25×','100×','500×','fit to 60 s']);
  await speeds.selectOption('5');
  await control('Play').click();
  await control('Pause').click();
  await checkPlaybackEnd(page);
  const inspector = page.getByRole('complementary',{name:'Inspector'});
  if (extended) {
    await inspector.locator('[data-action=problem][data-value="1"]').click();
    await page.locator('#tree-op-8[aria-selected=true]').waitFor();
    const collision = inspector.locator('.finding-location.sel');
    const repair = collision.getByRole('button',{name:'Fix: Raise clearance to Z 25',exact:true});
    await collision.getByRole('button',{name:'Show location',exact:true}).click();
    await page.getByRole('figure',{name:'Finding location on the part'}).waitFor();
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
    await control('Readiness details').click();
    await details.getByRole('button',{name:/Jump to first material left/}).click();
    const selected = inspector.locator('.finding-location.sel');
    await selected.getByRole('button',{name:'Accept this note…'}).click();
    const confirm = page.getByRole('dialog');
    await confirm.getByRole('button',{name:'Accept note #2'}).waitFor();
    // Dismissing the scope confirmation must leave the finding actionable.
    await closeDialog();
    await selected.getByRole('button',{name:'Accept this note…'}).click();
    await confirm.getByRole('button',{name:'Accept note #2'}).click();
    await ready();
    await inspector.getByText('Accepted',{exact:true}).waitFor();
    await page.locator('#tree [data-action=select-setup]').first().click();
    await inspector.locator('[data-action=problem][data-value="3"]').click();
    await selected.getByText(/XYZ 24\.13, 6, -12/).waitFor();
  }
  await disclosure('#view-display');
  await control('Show final stock').click();
  await checkVerifiedStockLegend(page);
  await screenshot('04-verified-stock');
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
  assert.equal(await retract.isChecked(),!native);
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
  const pathLink = page.locator('#post-preview [data-action=post-path]').first();
  const pathOp = await pathLink.getAttribute('data-value');
  await pathLink.click();
  await page.locator('#step-paths[aria-current=step]').waitFor();
  assert.equal(await page.locator('#tree [aria-selected=true]').getAttribute('data-value'),pathOp);
  await page.locator('#step-post').click();
  await disclosure('#post-options');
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
    const programs = page.getByRole('list',{name:'Programs by setup'}).getByRole('listitem');
    assert.deepEqual(await programs.locator('div > span').allTextContents(),['Setup 1 · Top (vise)','Setup 2 · Bottom (vise)']);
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
    await page.locator('#download:enabled').waitFor();
    await disclosure('#post-options');
    await page.getByRole('textbox',{name:'Tool prefix'}).waitFor();
    assert.match(await page.locator('#download').textContent(),/\.tap/);
    await page.getByRole('radio',{name:/LinuxCNC/}).click();
    await page.locator('#download:enabled').waitFor();
    assert.match(await page.locator('#download').textContent(),/\.ngc/);
    const [saved] = await Promise.all([page.waitForEvent('download'),jobAction('Save job')]);
    assert.match(saved.suggestedFilename(),/\.chipwise\.json$/);
    const savedFile = await saved.path();
    assert.ok((await stat(savedFile)).size > 0);
    await page.locator('#open-file').setInputFiles({name:saved.suggestedFilename(),mimeType:'application/json',buffer:await readFile(savedFile)});
    await page.locator('#step-paths[aria-current="step"]').waitFor();
    await ready();
    assert.match(await summary(),/Ti-6Al-4V.*K1 keep-out/s);
    await closeDialog();
    const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
    const jobUrl = new URL(`/api/jobs/${jobId}`,page.url());
    const job = await (await page.request.get(jobUrl.href)).json();
    const added = await page.request.post(jobUrl.href+'/ops',{data:{rev:job.rev,kind:'scallop',setup:job.setups[0].id}});
    assert.ok(added.ok(),await added.text());
    await checkFinishLimits(page,jobUrl,(await added.json()).op.id,'F1');
  }
  if (native) {
    await checkPostedPathCache();
    await checkSetupWorkflow(context,url);
  }
  assert.deepEqual(errors,[]);
  if (!native) {
    await page.close();
    await checkSimulationSetups(context,url);
    await checkSimulationFixtures(context,url);
  }
  console.log(`Chipwise CAM smoke passed · ${filename}${extended ? ' · extended mock scenarios' : ''}`);
}

try {
  await run();
} catch (error) {
  await screenshot('failure').catch(() => {});
  if (errors.length) console.error('Browser errors:',errors);
  throw error;
} finally {
  await close();
}
