import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import test from 'node:test';
import { fillAddDialog, opPanel } from '../operations.js';
import { readyClaim } from '../ready-claim.js';
import { setupPanel } from '../setup.js';
import { wearControls, wearPatch, wearSummary } from '../wear.js';
import { makeOp, machines, materials, operationKinds, tools } from './fixtures.mjs';

// Use the same vendored entry as the browser's import map.
const three = new URL('../vendor/three.module.min.js',import.meta.url).href;
const hooks = registerHooks({
  resolve(specifier, context, nextResolve) {
    return nextResolve(specifier === 'three' ? three : specifier,context);
  },
});
globalThis.document = {querySelector:() => null};
globalThis.location = new URL('http://127.0.0.1/');
const { canDownload, dock, postPanel, readiness, readinessDetails, setupInspector, stockCaption, tree, viewportControls } = await import('../views.js').finally(() => {
  hooks.deregister();
  delete globalThis.document;
  delete globalThis.location;
});

test('jobs with no strategies retain authoring and setup sheets without waiting for toolpaths', () => {
  const op = {...makeOp(1,'adaptive'),status:'unavailable',reason:'no strategy available yet for roughing'};
  const programMessage = 'no toolpaths yet: no strategies are available';
  const state = {
    job:{jobId:'sample',rev:1,programEmpty:true,programMessage,file:{name:'sample.step',size:[100,70,40]},
      settings:{material:materials[0].id,machine:{profileId:machines[0].id},post:'linuxcnc',prefs:{pocketRoughing:'adaptive'}},
      setups:[{id:'setup-1',name:'Setup 1',ops:[op]}],
      readiness:{state:'blocked',blockers:[{kind:'noToolpaths',text:programMessage,target:{}}]}},
    op:op.id, materials, machines, operationKinds, tools, features:[], step:'paths', selected:{},
    posts:[{id:'linuxcnc',name:'LinuxCNC',optionsSchema:{properties:{g28:{type:'boolean'}}}}],
    setupSections:new Set(), materialSearch:'', toolSearch:'',
    postFiles:[], postOptions:{options:{},programNumber:'O1001'},
  };

  assert.equal(readiness(state)[0],'blocked');
  assert.match(readiness(state)[1],/Posting blocked · 1 blocker/);
  assert.ok(tree(state).includes(programMessage));
  assert.match(tree(state),/\+ Add operation/);
  assert.match(fillAddDialog(state,'setup-1'),/data-action="new-op"\s+data-value="contour"[^>]*>Contour/);
  const operation = opPanel(state);
  assert.match(operation,/class="op-status off">No strategy/);
  assert.ok(operation.includes(op.reason));
  assert.match(operation,/Feeds &amp; speeds/);
  assert.doesNotMatch(operation,/param-strategy|param-finishStrategy|op-engine/);
  const setup = setupPanel(state);
  assert.match(setup,/Fixtures &amp; keep-out|Fixtures & keep-out/);
  assert.match(dock(state),/id="play"[^>]*disabled/);
  assert.equal(stockCaption(state),'Part · No path');
  assert.doesNotMatch(setup,/prefs.pocketRoughing|job-engine/);

  const details = readinessDetails(state);
  assert.ok(details.includes(programMessage));
  assert.match(details,/data-action="verify"[^>]*disabled/);

  state.step = 'post';
  const post = postPanel(state);
  assert.ok(post.includes(programMessage));
  assert.match(post,/id="download"[^>]*disabled/);
  assert.match(post,/setup-sheet\.html/);
  assert.doesNotMatch(post,/Waiting for verification|Generating G-code|post-opt-comments/);
  assert.equal(canDownload(state), false);
});

test('readiness details lists operations the planner switched off', () => {
  const ops = [{...makeOp(1,'contour'),status:'generated'},
    {...makeOp(2,'testUnknownOperation'),enabled:false,status:'disabled',switchedOff:'No strategy available yet.'},
    {...makeOp(3,'facing'),enabled:false,status:'disabled'}];
  const state = {step:'paths',selected:{},verified:true,blocked:false,verification:{rev:2,problems:[]},
    job:{rev:2,settings:{},file:{},setups:[{id:'top',ops}],
      readiness:{state:'incomplete',unfinished:['1 operation switched off'],blockers:[],
        notes:[{kind:'switchedOff',text:'1 operation switched off',severity:'warning'}]}}};
  const [status,html] = readiness(state);
  assert.equal(status,'incomplete');
  assert.match(html,/Part incomplete · 1 operation switched off</);
  assert.doesNotMatch(html,/Ready to post/);
  const details = readinessDetails(state);
  assert.match(details,/Switched off <span>1<[\s\S]*No strategy available yet\.[\s\S]*Blockers <span>0</);
  assert.match(details,/Notes and warnings <span>0</);
  ops[1].switchedOff = undefined;
  state.job.readiness.notes = [];
  assert.match(readiness(state)[1],/Part incomplete · 1 operation switched off/);
  state.job.readiness = {state:'ready',unfinished:[]};
  assert.match(readiness(state)[1],/Ready to run</);
  assert.doesNotMatch(readinessDetails(state),/Switched off/);
});

function checkedJob(rev,{state = 'ready',unfinished = [],notes = [],blockers = []} = {}) {
  return {
    step:'paths', selected:{}, verified:true, verification:{rev,current:true,problems:[]},
    job:{jobId:'part',rev,planRevision:rev,planning:false,verification:{current:true},file:{name:'part.step'},settings:{post:'linuxcnc'},
      setups:[{id:'top',ops:[makeOp(1)]}],readiness:{state,unfinished,blockers,notes}},
    posts:[], postOptions:{options:{}}, postFiles:[{name:'part.ngc',textLines:['M2']}],
    postResult:{rev,export:{state,eligible:state === 'ready' || state === 'incomplete'}},
  };
}

const blocker = {kind:'limit',text:'Exceeded travel'};
const failedPlan = checkedJob(3,{state:'blocked'});
failedPlan.verified = false;
failedPlan.job.planRevision = null;
const planningSnapshot = checkedJob(4,{state:'checking'});
Object.assign(planningSnapshot.job,{planning:true,planRevision:null});
planningSnapshot.postResult.export = {state:'ready',eligible:true};
const verifyingSnapshot = checkedJob(4,{state:'checking'});
verifyingSnapshot.job.verification.current = false;
verifyingSnapshot.postResult.export = {state:'ready',eligible:true,confirmationKey:'earlier-verification'};
const checkingSnapshot = checkedJob(4,{state:'checking'});
checkingSnapshot.postResult.export = {state:'ready',eligible:true};
const knownBlocker = checkedJob(4,{state:'blocked',blockers:[blocker]});
knownBlocker.job.verification.current = false;
for (const [name,s,state,label,detail] of [
  ['bracket r57',checkedJob(57,{state:'incomplete',unfinished:['6 operations switched off','7 places with material left']}),
    'incomplete','Part incomplete · 6 operations switched off, 7 places with material left',
    '6 operations switched off, 7 places with material left'],
  ['challenge r49',checkedJob(49,{state:'incomplete',unfinished:['1 place with material left']}),
    'incomplete','Part incomplete · 1 place with material left','1 place with material left'],
  ['bracket r54',checkedJob(54,{state:'blocked',unfinished:['1 place with material left'],
    blockers:[blocker,{kind:'fixture',text:'Clamp collision'},{...blocker,accepted:true}]}),
    'blocked','Posting blocked · 2 blockers'],
  ['pending edit with previous blockers',{...checkedJob(3,{state:'blocked',blockers:[blocker]}),pending:true},
    'checking','Re-checking…'],
  ['previous verification revision',{...checkedJob(3),verification:{rev:2,current:true,problems:[]}},
    'checking','Re-checking…'],
  ['failed plan',failedPlan,'blocked','Posting blocked · 1 blocker','Planning failed'],
  ['replanning after failure',{...failedPlan,planning:true},'checking','Re-checking…'],
  ['server planning over a stale verification',planningSnapshot,'checking','Re-checking…'],
  ['server verifying again at the same revision',verifyingSnapshot,'checking','Re-checking…'],
  ['server checking with current client verification',checkingSnapshot,'checking','Re-checking…'],
  ['export checking',{...checkedJob(4),postResult:{rev:4,export:{state:'checking',eligible:true}}},'checking','Re-checking…'],
  ['known blocker while verification is pending',knownBlocker,'blocked','Posting blocked · 1 blocker'],
  ['known blocker while planning',{...knownBlocker,planning:true,job:{...knownBlocker.job,planning:true,planRevision:null}},'blocked','Posting blocked · 1 blocker'],
  ['blocked snapshot without rows',{...checkedJob(4,{state:'blocked'}),postResult:null},'blocked','Posting blocked · 1 blocker'],
  ['blocked post',{...checkedJob(4),postResult:{rev:4,export:{state:'blocked',eligible:false,blockedReasons:['Failed export check']}}},
    'blocked','Posting blocked · 1 blocker'],
  ['previous blocked post',{...checkedJob(4),postResult:{rev:3,export:{state:'blocked',eligible:false}}},
    'ready','Ready to run'],
  ['blocked post eligible by override',{...checkedJob(4),postResult:{rev:4,export:{state:'blocked',eligible:true}}},
    'blocked','Posting blocked · 1 blocker'],
  ['stock changed since acceptance',{...checkedJob(4,{state:'blocked',blockers:[blocker]}),
    verification:{rev:4,current:true,problems:[{id:1,kind:'left',stockReviewChanged:true}]}},
    'blocked','Checked stock changed since acceptance · 1 blocker'],
  ['current revision with only accepted blockers',checkedJob(5,{blockers:[{...blocker,accepted:true}]}),
    'ready','Ready to run'],
]) {
  test(`readiness claim agrees across the header, details and post for ${name}`, () => {
    const claim = readyClaim(s);
    assert.equal(claim.state,state);
    assert.equal(claim.label,label);
    if (detail) assert.equal(claim.detail,detail);
    const [stripState,header] = readiness(s);
    assert.equal(stripState,state);
    const details = readinessDetails(s);
    const post = postPanel(s);
    for (const html of [header,details,post]) {
      const text = html.replace(/<[^>]*>/g,' ');
      assert.ok(text.includes(label),text);
      if (state !== 'ready') assert.doesNotMatch(text,/\b(?:ready|verified)\b/i);
    }
    if (state === 'incomplete') {
      assert.match(details,/data-action="go-post"[^>]*>/);
      assert.doesNotMatch(details,/data-action="go-post"[^>]*disabled/);
      assert.match(post,/id="download"[^>]*>/);
      assert.doesNotMatch(post,/id="download"[^>]*disabled/);
    }
    if (state === 'checking') {
      assert.match(post,/id="download"[^>]*disabled/);
      assert.doesNotMatch(post,/id="post-anyway"/);
    }
    if (name === 'blocked post eligible by override') assert.equal(canDownload(s),true);
  });
}

test('coverage labels use the server phrases in order', () => {
  const unfinished = ['1 operation switched off','2 operations stopped above the vise','3 features without their own cut'];
  const {detail} = readyClaim(checkedJob(5,{state:'incomplete',unfinished,
    notes:[{kind:'left',count:4}]}));
  assert.equal(detail,'1 operation switched off, 2 operations stopped above the vise, 3 features without their own cut');
});

test('real-bracket readiness detail equals the setup sheet coverage summary', () => {
  const fixture = file => JSON.parse(readFileSync(new URL(
    `../../../crates/chipwise-report/tests/fixtures/real-bracket/${file}.json`,import.meta.url),'utf8'));
  const job = fixture('job');
  const sheet = fixture('setup-sheet');
  assert.equal(sheet.status.label,'POSTED — PART INCOMPLETE');
  const expected = /^The program leaves part of the job undone: ([^.]+)\./.exec(sheet.status.sentences[0]);
  assert.ok(expected,sheet.status.sentences[0]);
  const claim = readyClaim({...checkedJob(job.rev),job,verification:fixture('verify'),postResult:fixture('post')});
  assert.equal(claim.state,'incomplete');
  assert.equal(claim.detail,expected[1]);
});

test('coolant the post cannot run is marked and never recommended', () => {
  const state = {
    job:{jobId:'sample',rev:1,file:{name:'sample.step',size:[100,70,40]},
      settings:{material:'pom',machine:{profileId:machines[0].id},post:'linuxcnc',coolant:'auto',
        coolantStatus:{value:'off',source:'auto',recommended:'air',reason:'Automatic coolant uses off.',
          unsupported:{air:'The LinuxCNC post does not declare air blast'}}},
      setups:[{id:'setup-1',name:'Setup 1',ops:[]}]},
    materials, machines, tools, features:[], step:'setup', selected:{}, posts:[{id:'linuxcnc',name:'LinuxCNC'}],
    setupSections:new Set(['coolant','material']), materialSearch:'', toolSearch:'',
    materialChange:{before:'Al 6061-T6',prior:{}},
  };
  let html = setupPanel(state);
  assert.match(html,/<option value="air" disabled>Air blast \(M7\) · not supported</);
  assert.match(html,/<option value="mist">Mist \(M7\)</);
  assert.match(html,/Recalculating operations…\s+Automatic coolant uses off\./);
  assert.doesNotMatch(html,/Recommended coolant/);

  state.job.settings.coolant = 'air';
  state.job.settings.coolantStatus = {...state.job.settings.coolantStatus,value:'air',source:'job'};
  html = setupPanel(state);
  assert.match(html,/<option value="air" selected disabled>/);
  assert.match(html,/does not declare air blast\. Select a supported coolant mode\./);

  state.job.settings.coolantStatus.unsupported = {};
  html = setupPanel(state);
  assert.match(html,/Recommended coolant: Air blast \(M7\)\./);
  assert.doesNotMatch(html,/not supported/);

  delete state.job.settings.coolantStatus;
  assert.doesNotMatch(setupPanel(state),/Recommended coolant/);
});

test('stock display and job review are independent of the focused operation', () => {
  const top = {id:'top',ops:[{id:'face',n:1}]};
  const bottom = {id:'bottom',ops:[{id:'drill',n:2}]};
  const state = {step:'paths',simSetup:'top',op:'face',selected:{},layers:{Stock:true},paths:[],
    job:{rev:2,settings:{simulation:{tolerance:.0001}},file:{},setups:[top,bottom],readiness:{state:'ready'}},
    simulation:{tool:true,trail:false,view:'part'},colour:'Deviation',simResolution:192,verified:true,
    verification:{rev:2,problems:[{id:5,setup:'bottom',op:'drill',text:'Check the second setup'}]}};
  const controls = viewportControls(state);
  assert.match(controls,/id="view-display"[\s\S]*?data-action="verified-stock"/);
  assert.match(controls,/id="tolerance"[^>]*value="0.0001"/);
  assert.match(controls,/id="view-camera"[\s\S]*?data-action="sim-view"/);
  assert.match(controls,/Stock deviation colours/);
  const drawer = readinessDetails(state);
  assert.match(drawer,/Check the second setup/);
  assert.match(drawer,/data-action="verify"[^>]*>Run verification/);
  state.verified = false;
  state.job.verification = {error:'The check failed'};
  state.job.readiness = {state:'blocked',blockers:[{kind:'verification',text:'The check failed'}]};
  assert.doesNotMatch(viewportControls(state),/Stock deviation colours/);
  assert.doesNotMatch(readinessDetails(state),/Check the second setup|data-action="verify"[^>]*disabled/);
  assert.match(readinessDetails(state),/The check failed/);
  assert.equal(readiness(state)[0],'blocked');
  assert.match(readiness(state)[1],/Posting blocked · 1 blocker[\s\S]*Readiness details/);
});

test('the focused timeline displays its band, relative marker and actual incoming stock', () => {
  const ops = ['face','refused','off','finish'].map((id,i) => ({id,n:i+1,enabled:id !== 'off'}));
  const paths = [{id:'face',name:'Face',colorIndex:0,t0:0,t1:13},{id:'finish',name:'Finish',colorIndex:1,t0:20,t1:90}];
  const s = {step:'paths',simSetup:'top',op:'finish',job:{rev:1,setups:[{id:'top',ops}]},
    verified:true,simResolution:192,verification:{rev:1,problems:[]},timeline:{count:2,total:90,ops:paths,problems:[
      {op:'face',id:'other',t:7,title:'Other finding'},{op:'finish',id:'here',t:55,title:'Local finding'},
    ]}};
  const focused = dock(s);
  assert.match(focused,/title="Finish" style="left:0%;width:100%/);
  assert.match(focused,/title="Local finding · 0:35"/);
  assert.doesNotMatch(focused,/Other finding|title="Face"/);
  assert.match(dock({...s,op:null}),/title="Local finding · 0:55"/);
  assert.equal(stockCaption(s),'Stock before operation 4 · 2–3 not cut');
  assert.equal(stockCaption({...s,pickingStock:true}),'Stock before operation 4, see-through · 2–3 not cut');
  assert.equal(stockCaption({...s,op:'off'}),'Stock operation 3 would meet (Off) · 2 not cut');
  assert.equal(stockCaption({...s,op:null}),'Stock before operation 1');
  assert.equal(stockCaption({...s,simResolution:null,simFallback:'No WebGL'}),'Part · Stock unavailable');
  assert.equal(stockCaption({...s,verified:false}),'Part · Checking');
  assert.doesNotMatch(dock({...s,planning:true}),/Local finding|title="Finish"/);
});

test('the Post panel compares cutter assignments with the exact setup sheet', () => {
  const state = {
    job:{jobId:'bracket',rev:2,file:{name:'bracket.step'},settings:{post:'linuxcnc'},
      setups:[{ops:[{toolNumber:99}]}]},
    posts:[], verified:true,
    postOptions:{options:{},programNumber:'O1001'},
    postResult:{rev:2,postKey:'checked',programTools:[{number:36,description:'Long reach chamfer mill'}],
      export:{eligible:true}},
    postFiles:[{name:'bracket.ngc',textLines:['T36','M6','G43 H36']}],
    postSheet:{tools:[{tool:'T36'}]},
  };
  const matched = postPanel(state);
  assert.match(matched,/data-program-tool-count>1</);
  assert.match(matched,/T36 · Long reach chamfer mill/);
  assert.match(matched,/setup-sheet\.html\?post=checked/);
  assert.doesNotMatch(matched,/T99|tool lists differ/);

  state.postSheet = {tools:[{tool:'T4'}]};
  const mismatch = postPanel(state);
  assert.match(mismatch,/tool lists differ/);
  assert.match(mismatch,/T36 only in the program/);
  assert.match(mismatch,/T4 only on the sheet/);
});

test('wear mode previews the assigned D register and signed diameter correction', () => {
  const op = {...makeOp(8,'contour'),toolNumber:36};
  const state = {operationKinds,tools};
  assert.equal(wearSummary(state,op),'Computer');
  assert.equal(wearSummary(state,op,'wear'),'Wear, D36');
  const wear = wearControls(state,op,'wear');
  assert.match(wear,/aria-checked="true" data-action="wear-mode" data-value="wear"/);
  for (const value of ['D36','0.000 mm','±0.200 mm','+0.020 mm','0.010 mm more per wall',
    'signed wear value','full cutter diameter']) assert.ok(wear.includes(value),value);
  assert.equal((wear.match(/class="note warn"/g) || []).length,1);
  assert.doesNotMatch(wearControls(state,op,'computer'),/note warn|At the control/);
  assert.deepEqual(wearPatch('wear'),{params:{compensation:'wear'}});
  assert.equal(wearSummary(state,op),'Computer');
});

test('Post displays only the wear registers and range reported for the current program', () => {
  const state = {
    job:{jobId:'bracket',rev:2,file:{name:'bracket.step'},settings:{post:'linuxcnc'},
      setups:[{ops:[{toolNumber:99,params:{compensation:{value:'wear'}}}]}]},
    posts:[], verified:true, postOptions:{options:{}}, postFiles:[],
    postResult:{rev:2,cutterWear:{registers:[7,36],maxDiameterMm:.15}},
  };
  assert.match(postPanel(state),/Wear registers · D7, D36[\s\S]*±0\.150 mm/);
  assert.doesNotMatch(postPanel(state),/D99/);
  state.job.rev++;
  assert.doesNotMatch(postPanel(state),/Wear registers/);
  state.postResult = {rev:state.job.rev};
  assert.doesNotMatch(postPanel(state),/Wear registers/);
});

test('tree durations use the playback clock and show tool changes separately', () => {
  // Rounding the tool-change breakdown before subtracting it crosses a second.
  const op = {...makeOp(1),time:73.001,playbackTime:64.999,timeBreakdown:{toolChange:8}};
  const setup = {id:'top',time:73.001,playbackTime:64.999,toolChangeTime:8.002,ops:[op]};
  const state = {job:{setups:[setup]},step:'paths',simSetup:'top',op:op.id,tools};
  const rows = tree(state);
  assert.match(rows,/1:04 \+ 0:08 tool changes/);
  assert.equal((rows.match(/class="time">1:04</g) || []).length,2);
  assert.match(setupInspector(state),/1:13, 8 s tool changes/);
  state.previousPlan = {setups:[{...setup,playbackTime:112,ops:[{...op,playbackTime:112}]}]};
  assert.doesNotMatch(tree(state),/→/);
  state.verified = true;
  state.verification = {rev:state.job.rev};
  assert.match(tree(state),/1:52 → 1:04 \+ 0:08 tool changes/);
  assert.match(tree(state),/class="meta"[^>]*>1:52 → 1:04 ·/);
  op.playbackTime = .4;
  assert.match(tree(state),/class="time">0:00<\/span>/);
});

test('a refused tree row shows the short cause in place of the cutter', () => {
  const op = {...makeOp(1,'parallel'),status:'refused',reason:'Detailed planner message',
    refusal:{title:'Stock in the way at entry'}};
  const state = {job:{setups:[{ops:[op]}]},op:op.id,step:'paths',tools};
  assert.match(tree(state),/class="time">—<\/span>\s*<span class="meta attention"/);
  assert.match(tree(state),/<span class="meta attention"[^>]*>Stock in the way at entry<\/span>/);
  assert.doesNotMatch(tree(state),/Detailed planner message/);
  op.enabled = false;
  assert.doesNotMatch(tree(state),/Stock in the way at entry/);
});

test('setup inspector uses its own setup, stock transfer evidence and findings', () => {
  const refused = {...makeOp(2),status:'refused',refusal:{title:'Entry blocked'}};
  const setup = {id:'bottom',name:'Bottom (vise)',wcs:'G55',touchOff:'Z0 = stock top',
    workholding:{value:'vise'},fixtures:{vise:{gripDepth:6}},stockSize:[114,84,37],
    time:1154,toolChangeTime:24,ops:[{...makeOp(1),status:'generated'},refused]};
  const state = {simSetup:setup.id,job:{rev:2,setups:[{id:'top',ops:[]},setup]},verified:true,
    verification:{rev:2,problems:[
      {id:1,setup:'top',text:'Other setup problem'},
      {id:2,setup:'bottom',op:refused.id,text:'Same refusal',source:'operationOutcome'},
      {id:3,setup:'bottom',op:setup.ops[0].id,kind:'gouge',depth:.12,t:251,line:42,severity:'error'},
    ]}};
  let panel = setupInspector(state);
  for (const value of ['1 of 2 generated','Result of Setup 1','G55, Z0 = stock top','Vise, 6 mm grip',
    '19:14, 24 s tool changes','Entry blocked','Edit in Job setup']) assert.ok(panel.includes(value),value);
  assert.doesNotMatch(panel,/Other setup problem|Same refusal/);
  assert.match(panel,/Gouge 0.12 mm · 4:11/);
  assert.match(tree({...state,step:'paths',tools}),/class="meta attention" title="Gouge 0.12 mm"/);
  state.problem = 3;
  assert.match(setupInspector(state),/class="finding-location sel"/);
  assert.match(setupInspector(state),/Open in G-code/);

  const note = {setup:'bottom',code:'replay.stock_from_blank',text:'This setup starts from its stock box because previous setup stock transfer is unavailable.',accepted:true};
  state.verification.problems = [note];
  panel = setupInspector(state);
  assert.match(panel,/Stock box 114 × 84 × 37 mm/);
  assert.doesNotMatch(panel,/Result of Setup/);
  assert.match(panel,/transfer is unavailable\. · Accepted/);
  state.verification.problems = [{setup:'bottom',code:'replay.unavailable',text:'Simulation unavailable: invalid frame'}];
  assert.match(setupInspector(state),/<dt>Starts from<\/dt><dd>Simulation unavailable<\/dd>/);
  state.verification.rev = 1;
  panel = setupInspector(state);
  assert.match(panel,/Awaiting verification/);
  assert.doesNotMatch(panel,/invalid frame|Result of Setup/);
});

test('every setup lists its work offset and its own program', () => {
  const file = (n,setup) => ({name:`part-setup${n}.ngc`,program:`O${1000+n}`,setup,textLines:Array(1200*n).fill('G1')});
  const setups = [
    {id:'top',name:'Top (vise)',wcs:'G54',ops:[makeOp(1,'contour')]},
    {id:'bottom',name:'Bottom (vise)',wcs:'G55',ops:[makeOp(2,'facing')]},
    {id:'left',name:'Left (vise)',wcs:'G56',ops:[]}];
  const state = {
    step:'post',verified:true,verification:{rev:1,problems:[]},
    job:{jobId:'part',rev:1,file:{name:'part.step',size:[10,10,10]},settings:{post:'linuxcnc',wcs:'G54'},setups},
    posts:[{id:'linuxcnc',name:'LinuxCNC',ext:'.ngc'}],postOptions:{options:{},programNumber:'O1001'},ackChecks:new Set(),
    codeQuery:'',fileIndex:0,postFiles:[file(1,'top'),file(2,'bottom')],
    postResult:{rev:1,checks:[],files:[],sections:[],export:{state:'ready',eligible:true}},
  };
  const panel = postPanel(state);
  const rows = /<ul class="export-programs"[\s\S]*?<\/ul>/.exec(panel)[0].split('<li>').slice(1);
  assert.equal(rows.length,3);
  assert.match(rows[0],/G54[\s\S]*Setup 1 · Top \(vise\)[\s\S]*part-setup1\.ngc · O1001 · 1,200 lines/);
  assert.match(rows[1],/G55[\s\S]*Setup 2 · Bottom \(vise\)[\s\S]*part-setup2\.ngc · O1002 · 2,400 lines/);
  assert.match(rows[1],/data-action="download-file"\s+data-value="1" aria-label="Download part-setup2\.ngc"/);
  assert.match(rows[2],/G56[\s\S]*No toolpaths to post/);
  assert.doesNotMatch(rows[2],/<button/);
  assert.match(panel,/Work offsets<\/dt><dd>G54, G55, G56</);
  assert.match(panel,/Download 2 \.ngc files/);

  state.postFiles.pop();
  state.postResult.checks = [{id:'bottom-post',setup:'bottom',status:'fail',text:'Setup bottom: failed'}];
  assert.match(postPanel(state),/Not posted\. See Export checks\./);

  state.job.setups = [setups[1]];
  state.postResult.checks = [];
  const single = postPanel(state);
  assert.doesNotMatch(single,/export-programs/);
  assert.match(single,/Work offset<\/dt><dd>G55</);
});
