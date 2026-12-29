// Building toolpaths from explicit choices: drafts for new ones, and the
// change of one toolpath into another kind with only what is ticked carried.
import assert from 'node:assert/strict';
import test from 'node:test';

import { Manifest } from '../contracts/manifest.js';
import { kindChoice } from '../contracts/features.js';
import { changeCommands, changeOffer, draftEdit, draftNeeds, explicitTargets, geometryWords, incomplete, insertionPoint, needsLine, newToolpath, pickedTargets, scopeOf, selectedScope, scopeSummary, scopeTargets, selectionReset } from '../contracts/construct.js';

const BOTH = {tool:true, geometry:true}, TOOL = {tool:true, geometry:false}, GEOMETRY = {tool:false, geometry:true}, NONE = {tool:false, geometry:false};

const tool = {key:'toolId', label:'Tool', widget:'tool', editable:true};
const field = (key, label) => ({key, label, editable:true});
const tilts = [{chart:'tilted', axis:'fixed', machine:'xyza-table'}];
const MODEL = {id:'model', label:'Setup model'};
const geometry = (label, inputs, {scope, chainKinds, featureModes, stockOutline = false} = {}) => ({
  label, absence:scope ? 'scope' : 'required', scope,
  roles:[{id:'primary', label, inputs, chainKinds, featureModes}, ...(stockOutline ? [{id:'stockOutline', inputs:['chain'], chainKinds:['closed']}] : [])],
});
const manifest = new Manifest({
  toolpathKinds: [
    {id:'rough', name:'Rough', nativeKind:'roughing', schema:{fields:[tool, field('stepdown', 'Stepdown'), field('strategy', 'Strategy')],
      targets:{featureKinds:['pocket'], faces:['planarUp'], edges:[], minCount:0,
        geometry:geometry('Machining boundary', ['faces','chain'], {scope:MODEL, chainKinds:['closed'], featureModes:['pockets'], stockOutline:true})}, app_supported:tilts}},
    {id:'rough_hsm', name:'Rough (HSM)', picker:{name:'Rough HSM'}, create:{kind:'rough', params:{strategy:'hsm'}}},
    {id:'finish', name:'Finish', nativeKind:'finish', schema:{fields:[tool, field('stepdown', 'Stepdown'), field('spiral', 'Spiral pitch')],
      targets:{featureKinds:['pocket'], faces:['floor'], edges:['openChain'], minCount:0,
        geometry:geometry('Contours', ['faces','chain'], {scope:MODEL, chainKinds:['open', 'closed']})}}},
    // A minimum of zero offers no scope unless the schema names one.
    {id:'swarf', name:'Swarf', nativeKind:'swarf', schema:{fields:[tool, field('stepdown', 'Depth per pass')],
      targets:{featureKinds:[], faces:['surface'], edges:[], minCount:0, geometry:geometry('Surfaces', ['faces'], {featureModes:['faces']})}, app_supported:tilts}},
    {id:'drill', name:'Drill', nativeKind:'drill', schema:{fields:[tool],
      targets:{featureKinds:['hole'], faces:[], edges:[], minCount:0, geometry:geometry('Holes', [], {scope:{id:'holes', label:'Eligible holes'}, featureModes:['holes']})}}},
    // Same words as Rough's scope, another id: another scope.
    {id:'trace', name:'Trace', nativeKind:'trace', schema:{fields:[tool],
      targets:{featureKinds:[], faces:[], edges:['openChain'], minCount:0,
        geometry:geometry('Curves', ['chain'], {scope:{id:'trace-model', label:'Setup model'}, chainKinds:['open', 'closed'], stockOutline:true})}}},
    {id:'probe', name:'Probe', nativeKind:'probe', schema:{fields:[field('clearance', 'Clearance')], targets:{featureKinds:[], faces:[], edges:[], minCount:0}}},
  ],
  featureKinds: [
    {id:'pocket', label:'Pocket', address:'features', generic:false},
    {id:'fillet', label:'Fillet', address:'features', generic:false},
    {id:'hole', label:'Hole', address:'features', generic:false},
  ],
});
const job = {setups:[{id:'s1', ops:[
  {id:'face', kind:'probe', name:'Probe'},
  {id:'r1', kind:'rough', name:'Rough', toolId:'t9', toolSource:'override', orientation:{kind:'rotary', a:90}},
]}]};

test('picker settings are copied into a new draft and yield to an explicit transfer', () => {
  const initialParams = {heights:{retraction:'minimum'}, stepdown:2};
  const m = new Manifest({toolpathKinds:[
    {...manifest.kind('rough'), picker:{initialParams}},
    manifest.kind('finish'),
  ]});
  const added = newToolpath(m, job, 's1', 'rough').body;
  assert.deepEqual(added.params, initialParams);
  added.params.heights.retraction = 'full';
  assert.equal(initialParams.heights.retraction, 'minimum');
  const op = {id:'old', kind:'finish', params:{stepdown:{value:4, source:'override'}}};
  const offer = changeOffer(m, op, 'rough');
  const made = (settings) => changeCommands(m, 's1', op, 'rough', offer, {carry:{settings}}).commands[0].body;
  assert.deepEqual(made(false).params, initialParams);
  assert.deepEqual(made(true).params, {...initialParams, stepdown:4});
  assert.equal(newToolpath(m, job, 's1', 'finish').body.params, undefined);
});

test('a new toolpath takes nothing from other toolpaths and is a switched-off draft until it has a tool and geometry', () => {
  // The setup's last toolpath has a tool and a tilt; the new one takes neither.
  assert.deepEqual(newToolpath(manifest, job, 's1', 'rough'), {body:{kind:'rough', setup:'s1', enabled:false}, needs:BOTH});
  // A fit chip's features are its geometry; it still needs a tool.
  const aimed = newToolpath(manifest, job, 's1', 'finish', [{id:'p1', kind:'pocket'}]);
  assert.deepEqual(aimed.body, {kind:'finish', setup:'s1', targets:{features:['p1']}, enabled:false});
  assert.deepEqual(aimed.needs, TOOL);
  // A kind with no tool and nothing to pick needs nothing: it is added on.
  assert.deepEqual(newToolpath(manifest, job, 's1', 'probe'), {body:{kind:'probe', setup:'s1'}, needs:NONE});
});

test('a preset adds its kind, name and settings without choosing its place in the job', () => {
  const {body} = newToolpath(manifest, job, 's1', 'rough_hsm');
  assert.deepEqual(body, {kind:'rough', setup:'s1', params:{strategy:'hsm'}, name:'Rough HSM', enabled:false});
  const named = {setups:[{id:'s1', ops:[{id:'x', kind:'probe', name:'Rough HSM'}]}]};
  assert.equal(newToolpath(manifest, named, 's1', 'rough_hsm').body.name, 'Rough HSM 2');
  // First in the setup, or alone of its planner: no place to take.
  assert.equal(newToolpath(manifest, {setups:[{id:'s1', ops:[]}]}, 's1', 'rough_hsm').body.after, undefined);
});

test('the insertion label and command follow the same operation across reorders, renames and deletion', () => {
  const changed = structuredClone(job);
  const setup = changed.setups[0];
  const check = (after, label) => {
    assert.deepEqual(insertionPoint(setup, 'face'), {after, label});
    assert.equal(newToolpath(manifest, changed, setup.id, 'finish', [], 'face').body.after, after ?? undefined);
  };
  check('face', 'After Probe');
  setup.ops.reverse();
  setup.ops[1].name = 'Datum';
  check('face', 'After Datum');
  changed.setups.push({id:'other', ops:[setup.ops.pop()]});
  check(null, 'At end');
  changed.setups.pop();
  check(null, 'At end');
});

test('a new toolpath goes after the toolpath selected in its setup, else last', () => {
  assert.equal(newToolpath(manifest, job, 's1', 'finish', [], 'face').body.after, 'face');
  assert.equal(newToolpath(manifest, job, 's1', 'rough_hsm', [], 'r1').body.after, 'r1');
  // One from another setup, or gone, places nothing.
  assert.equal(newToolpath(manifest, job, 's1', 'finish', [], 'elsewhere').body.after, undefined);
  assert.equal(newToolpath(manifest, job, 's1', 'rough_hsm', [], 'elsewhere').body.after, undefined);
});

test('a tool the plan chose is no choice, and a scope counts only where the kind\'s schema offers one', () => {
  const op = (more) => ({kind:'rough', targets:{}, toolId:'t1', toolSource:'auto', ...more});
  assert.deepEqual(draftNeeds(manifest, op()), BOTH);
  assert.deepEqual(draftNeeds(manifest, op({toolSource:'override'})), GEOMETRY);
  assert.deepEqual(draftNeeds(manifest, op({toolSource:'override', toolId:null})), BOTH);
  assert.deepEqual(draftNeeds(manifest, op({toolSource:'override', targets:{whole:true}})), NONE);
  // Swarf offers no scope, though its minimum is zero: it needs a pick.
  assert.deepEqual(draftNeeds(manifest, op({kind:'swarf', toolSource:'override', targets:{whole:true}})), GEOMETRY);
  assert.deepEqual(draftNeeds(manifest, op({kind:'swarf', toolSource:'override', targets:{faces:['face-3']}})), NONE);
  // Nothing to pick and no tool: nothing to choose.
  assert.deepEqual(draftNeeds(manifest, {kind:'probe', targets:{}}), NONE);
  // The scope is the catalog's, by id and label; a preset reads its base's.
  assert.deepEqual(scopeOf(manifest, 'rough_hsm'), {picks:true, whole:true, label:'Setup model', id:'model'});
  assert.deepEqual(scopeOf(manifest, 'drill'), {picks:true, whole:true, label:'Eligible holes', id:'holes'});
  assert.deepEqual(scopeOf(manifest, 'swarf'), {picks:true, whole:false, label:''});
  assert.deepEqual(scopeOf(manifest, 'probe'), {picks:false, whole:false, label:''});
  assert.equal(needsLine(BOTH), 'Needs a tool and geometry');
  assert.equal(needsLine(GEOMETRY), 'Needs geometry');
  assert.equal(needsLine(NONE), '');
  assert.equal(incomplete(NONE), false);
  assert.equal(incomplete(TOOL), true);
});

test('picks count as the host counts them: empty lists and stock contours are not picks', () => {
  for (const t of [{}, null, {features:[]}, {faces:[], edges:[]}, {stockChains:[{edges:['e1']}]}, {filter:'allTopFaces'}]) assert.equal(explicitTargets(t), false, JSON.stringify(t));
  for (const t of [{features:['p1']}, {faces:['3']}, {edges:['e1']}, {chains:[{edges:['e1']}]}, {chainSource:'r1'}]) assert.equal(explicitTargets(t), true, JSON.stringify(t));
});

const source = {id:'a', kind:'rough', name:'Rough', toolId:'t5', toolSource:'override', targets:{features:['p1']}, orientation:{kind:'rotary', a:30},
  params:{stepdown:{value:3, source:'override'}, strategy:{value:'spiral', source:'override'}, stepover:{value:2, source:'calc'}}};

test('changing kind carries nothing unticked: the result is a draft in the old one\'s place', () => {
  const offer = changeOffer(manifest, source, 'finish');
  assert.deepEqual(offer.tool, 't5');
  assert.deepEqual(offer.geometry, {targets:{features:['p1']}, dropped:[]});
  // Finish cannot tilt, so the direction is not offered.
  assert.equal(offer.direction, null);
  assert.deepEqual(offer.settings, {params:{stepdown:3}, kept:['Stepdown'], reset:['Strategy']});
  const {commands, needs} = changeCommands(manifest, 's1', source, 'finish', offer);
  assert.deepEqual(commands, [{action:'add', body:{kind:'finish', setup:'s1', after:'a', enabled:false}}, {action:'delete', target:'a'}]);
  assert.deepEqual(needs, BOTH);
});

test('ticked items carry as copies; Add after keeps the old toolpath', () => {
  const offer = changeOffer(manifest, source, 'finish');
  const carry = {tool:true, geometry:true, settings:true, direction:true};
  const {commands, needs} = changeCommands(manifest, 's1', source, 'finish', offer, {mode:'after', carry});
  assert.deepEqual(commands, [{action:'add', body:{kind:'finish', setup:'s1', after:'a', toolId:'t5', targets:{features:['p1']}, params:{stepdown:3}}}]);
  assert.deepEqual(needs, NONE);
  // The copy is the new toolpath's own.
  commands[0].body.targets.features.push('p2');
  assert.deepEqual(source.targets, {features:['p1']});
  // To a kind that tilts, the direction carries when ticked, also as a copy.
  const swarf = changeCommands(manifest, 's1', source, 'swarf', changeOffer(manifest, source, 'swarf'), {carry:{direction:true}});
  assert.deepEqual(swarf.commands[0].body.orientation, {kind:'rotary', a:30});
  assert.notEqual(swarf.commands[0].body.orientation, source.orientation);
});

test('what the new kind leaves out is named, and geometry it cannot take is not carried', () => {
  const features = [{id:'p1', kind:'pocket'}, {id:'f1', kind:'fillet'}, {id:'f2', kind:'fillet'}];
  const mixed = {...source, targets:{features:['p1', 'f1', 'f2']}};
  assert.deepEqual(changeOffer(manifest, mixed, 'finish', features).geometry, {targets:{features:['p1']}, dropped:['Fillet ×2']});
  // Only fillets: nothing left to carry, said so; ticking it carries nothing.
  const only = {...source, targets:{features:['f1']}};
  const offer = changeOffer(manifest, only, 'finish', features);
  assert.deepEqual(offer.geometry, {targets:null, dropped:['Fillet']});
  const {commands, needs} = changeCommands(manifest, 's1', only, 'finish', offer, {carry:{tool:true, geometry:true}});
  assert.equal(commands[0].body.targets, undefined);
  assert.deepEqual(needs, GEOMETRY);
  assert.equal(commands[0].body.enabled, false);
  // Chains go only where the new kind takes their kind; the rest are named.
  const open = {edges:['e1'], closed:false}, closed = {edges:['e2'], closed:true};
  const chained = {...source, kind:'finish', targets:{chains:[open, closed, open]}};
  assert.deepEqual(changeOffer(manifest, chained, 'rough').geometry, {targets:{chains:[closed]}, dropped:['Open chain ×2']});
  assert.deepEqual(changeOffer(manifest, chained, 'swarf').geometry, {targets:null, dropped:['Open chain ×2', 'Closed chain']});
});

test('a toolpath on its scope carries that scope only to a kind with the same scope id, and names it otherwise', () => {
  const whole = {...source, targets:{whole:true}};
  const offer = changeOffer(manifest, whole, 'finish');
  assert.deepEqual(offer.geometry, {whole:true, label:'Setup model', targets:null, dropped:[]});
  const done = changeCommands(manifest, 's1', whole, 'finish', offer, {carry:{tool:true, geometry:true}});
  assert.deepEqual(done.needs, NONE);
  assert.equal(done.whole, true);
  assert.equal(done.commands[0].body.enabled, undefined);
  // Unticked, the new one asks again.
  assert.deepEqual(changeCommands(manifest, 's1', whole, 'finish', offer, {carry:{tool:true}}).needs, GEOMETRY);
  // Swarf offers no scope, Drill another, Trace another by id under the
  // same words: nothing carries, the scope is named, and the result needs
  // geometry even ticked.
  for (const kind of ['swarf', 'drill', 'trace']) {
    const other = changeOffer(manifest, whole, kind);
    assert.deepEqual(other.geometry, {targets:null, dropped:['Setup model']}, kind);
    const made = changeCommands(manifest, 's1', whole, kind, other, {carry:{tool:true, geometry:true}});
    assert.deepEqual([made.whole, made.needs, made.commands[0].body.targets, made.commands[0].body.enabled], [false, GEOMETRY, undefined, false], kind);
  }
  // A draft with no picks and its scope not chosen has no scope to carry.
  assert.equal(changeOffer(manifest, {...whole, targets:{empty:true}}, 'finish').geometry, null);
  // A kind with nothing to pick had no scope: nothing to carry or name.
  assert.equal(changeOffer(manifest, {...source, kind:'probe', targets:{}}, 'rough').geometry, null);
});

test('stock contours go with the scope only where the new kind takes them, and are named where they stay behind', () => {
  const contours = {...source, targets:{whole:true, stockChains:[{edges:['e3']}, {edges:['e4']}]}};
  assert.deepEqual(changeOffer(manifest, contours, 'rough_hsm').geometry, {whole:true, label:'Setup model', targets:{stockChains:[{edges:['e3']}, {edges:['e4']}]}, dropped:[]});
  assert.deepEqual(changeOffer(manifest, contours, 'finish').geometry, {whole:true, label:'Setup model', targets:null, dropped:['Stock contour ×2']});
  // Trace takes stock contours, but not Rough's scope: neither carries.
  assert.deepEqual(changeOffer(manifest, contours, 'trace').geometry, {targets:null, dropped:['Setup model', 'Stock contour ×2']});
  // With picks, they go with the picks where taken; with no pick left, both are named.
  const picked = {...source, targets:{features:['p1'], stockChains:[{edges:['e3']}]}};
  assert.deepEqual(changeOffer(manifest, picked, 'finish').geometry, {targets:{features:['p1']}, dropped:['Stock contour']});
  assert.deepEqual(changeOffer(manifest, picked, 'probe').geometry, {targets:null, dropped:['Feature', 'Stock contour']});
});

test('a host filter selection, one id or a list, is never offered as a scope or carried: all of it is named', () => {
  for (const filter of ['allTopFaces', ['allTopFaces', 'allHoleEdges']]) {
    const n = typeof filter === 'string' ? 'Geometry filter' : 'Geometry filter ×2';
    // Alone: no picks, yet not Rough's scope, even into a kind with the same one.
    const alone = {...source, targets:{filter}};
    for (const kind of ['rough_hsm', 'finish', 'drill']) {
      const offer = changeOffer(manifest, alone, kind);
      assert.deepEqual(offer.geometry, {targets:null, dropped:[n]}, kind);
      const made = changeCommands(manifest, 's1', alone, kind, offer, {carry:{tool:true, geometry:true}});
      assert.deepEqual([made.whole, made.needs, made.commands[0].body.targets, made.commands[0].body.enabled], [false, GEOMETRY, undefined, false], kind);
    }
    // With picks and stock contours the new kind would take: none of it carries.
    const mixed = {...source, targets:{filter, features:['p1'], chains:[{edges:['e2'], closed:true}], stockChains:[{edges:['e3']}]}};
    assert.deepEqual(changeOffer(manifest, mixed, 'rough_hsm').geometry, {targets:null, dropped:['Feature', 'Chain', 'Stock contour', n]});
  }
  // An empty list is no filter, as the host reads it.
  assert.deepEqual(changeOffer(manifest, {...source, targets:{filter:[], features:['p1']}}, 'finish').geometry, {targets:{filter:[], features:['p1']}, dropped:[]});
});

test('picks the new kind has no place for are named and left behind, never carried', () => {
  const faces = {...source, targets:{features:['p1'], faces:['1', '2', '3'], faceSetSizes:[1, 2], edges:['e1']}};
  // Drill takes features but no faces or edges.
  assert.deepEqual(changeOffer(manifest, faces, 'drill').geometry, {targets:{features:['p1']}, dropped:['Face set ×2', 'Edge']});
  // Swarf takes faces (in their sets) but no features or edges.
  assert.deepEqual(changeOffer(manifest, faces, 'swarf').geometry, {targets:{faces:['1', '2', '3'], faceSetSizes:[1, 2]}, dropped:['Feature', 'Edge']});
  // A kind with nothing to pick takes none of it.
  assert.deepEqual(changeOffer(manifest, faces, 'probe').geometry, {targets:null, dropped:['Feature', 'Face set ×2', 'Edge']});
  // Linked chains go only to a kind that takes chains.
  const linked = {...source, targets:{chainSource:'r1'}};
  assert.deepEqual(changeOffer(manifest, linked, 'finish').geometry, {targets:{chainSource:'r1'}, dropped:[]});
  assert.deepEqual(changeOffer(manifest, linked, 'drill').geometry, {targets:null, dropped:['Linked chains']});
});

test('a tool the plan chose is not offered; a setting carries only where it means the same thing', () => {
  const auto = {...source, toolSource:'auto'};
  assert.equal(changeOffer(manifest, auto, 'finish').tool, null);
  // Swarf calls its stepdown "Depth per pass": not the same setting.
  assert.deepEqual(changeOffer(manifest, source, 'swarf').settings, {params:{}, kept:[], reset:['Stepdown', 'Strategy']});
  // A kind with no tool takes none.
  assert.equal(changeOffer(manifest, source, 'probe').tool, null);
});

test('a preset is its kind with its own settings, which stay with it when you leave', () => {
  const plain = {id:'a', kind:'rough', targets:{}, params:{stepdown:{value:2, source:'override'}}};
  assert.equal(kindChoice(manifest, plain), 'rough');
  const into = changeCommands(manifest, 's1', plain, 'rough_hsm', changeOffer(manifest, plain, 'rough_hsm'), {carry:{settings:true}});
  assert.deepEqual(into.commands[0].body.params, {stepdown:2, strategy:'hsm'});
  const preset = {id:'b', kind:'rough', targets:{}, params:{strategy:{value:'hsm', source:'override'}, stepdown:{value:2, source:'override'}}};
  assert.equal(kindChoice(manifest, preset), 'rough_hsm');
  const out = changeOffer(manifest, preset, 'finish');
  assert.deepEqual(out.settings, {params:{stepdown:2}, kept:['Stepdown'], reset:[]});
});

test('a draft switches on with its last input and off with the loss of one, in that edit; a switch-on lacking inputs is refused', () => {
  const draft = {id:'d', kind:'rough', enabled:false, toolSource:'auto', toolId:'t1', targets:{}};
  // One input of two: sent as it is.
  assert.deepEqual(draftEdit(manifest, draft, {toolId:'t5'}), {body:{toolId:'t5'}});
  assert.deepEqual(draftEdit(manifest, draft, {targets:{features:['p1']}}), {body:{targets:{features:['p1']}}});
  // The last one, either way round, or with the whole part chosen.
  const tooled = {...draft, toolSource:'override', toolId:'t5'};
  assert.deepEqual(draftEdit(manifest, tooled, {targets:{features:['p1']}}), {body:{targets:{features:['p1']}, enabled:true}});
  assert.deepEqual(draftEdit(manifest, {...draft, targets:{faces:['3']}}, {toolId:'t5'}), {body:{toolId:'t5', enabled:true}});
  assert.deepEqual(draftEdit(manifest, {...draft, targets:{whole:true}}, {toolId:'t5'}), {body:{toolId:'t5', enabled:true}});
  // An edit that leaves it as incomplete as it was, or as complete, adds nothing.
  assert.deepEqual(draftEdit(manifest, draft, {params:{stepdown:2}}), {body:{params:{stepdown:2}}});
  const on = {...tooled, enabled:true, targets:{features:['p1']}};
  assert.deepEqual(draftEdit(manifest, on, {toolId:'t9'}), {body:{toolId:'t9'}});
  // Losing an input switches it off: picks emptied or reset to automatic, or the tool handed back.
  assert.deepEqual(draftEdit(manifest, on, {targets:{features:[]}}), {body:{targets:{features:[]}, enabled:false}});
  assert.deepEqual(draftEdit(manifest, on, {targets:null}), {body:{targets:null, enabled:false}});
  assert.deepEqual(draftEdit(manifest, on, {reset:['toolId']}), {body:{reset:['toolId'], enabled:false}});
  assert.deepEqual(draftEdit(manifest, on, {toolId:null}), {body:{toolId:null, enabled:false}});
  // Switched on with no picks, it runs over the whole part by choice: picks
  // added and the tool changed keep it on; a kind needing picks never does.
  const whole = {...tooled, enabled:true, targets:{whole:true}};
  assert.deepEqual(draftEdit(manifest, whole, {toolId:'t9'}), {body:{toolId:'t9'}});
  assert.deepEqual(draftEdit(manifest, whole, {targets:{features:['p1']}}), {body:{targets:{features:['p1']}}});
  assert.deepEqual(draftEdit(manifest, {...whole, kind:'swarf'}, {toolId:'t9'}), {body:{toolId:'t9', enabled:false}});
  // Switching on is refused while inputs are missing; off, or on with all of them, is the operator's.
  assert.deepEqual(draftEdit(manifest, draft, {enabled:true}), {refused:'Needs a tool and geometry'});
  assert.deepEqual(draftEdit(manifest, tooled, {enabled:true}), {refused:'Needs geometry'});
  assert.deepEqual(draftEdit(manifest, {...tooled, targets:{whole:true}}, {enabled:true}), {body:{enabled:true}});
  assert.deepEqual(draftEdit(manifest, on, {enabled:false}), {body:{enabled:false}});
  // A complete one switched off by hand stays off through other edits.
  assert.deepEqual(draftEdit(manifest, {...on, enabled:false}, {toolId:'t9'}), {body:{toolId:'t9'}});
  // A kind with no tool and nothing to pick has nothing to wait for.
  assert.deepEqual(draftEdit(manifest, {id:'p', kind:'probe', enabled:false}, {params:{clearance:5}}), {body:{params:{clearance:5}}});
});

test('geometry reads as the picks were made', () => {
  assert.equal(geometryWords({features:['p1', 'p2'], faces:['1', '2', '3'], faceSetSizes:[1, 2], chains:[{}]}), '2 features · 2 face sets · 1 chain');
  assert.equal(geometryWords({faces:['1', '2']}), '1 face set');
  assert.equal(geometryWords({chainSource:'r1'}), 'Linked chains');
  assert.equal(geometryWords({}), '');
});

test('projected guides count face sets and visible vertices or picked strokes', () => {
  const compact = {compact:true};
  const faces = ['1', '2'];
  assert.equal(geometryWords({faces, traceGuide:[[1,2]]}, compact), '1 set · 1 pt');
  assert.equal(geometryWords({faces, traceGuide:[[1,2], [3,4]]}, compact), '1 set · 2 pts');
  const closed = {faces, faceSetSizes:[1,1], traceGuide:[[1,2], [3,4], [0,4], [1,2]]};
  assert.equal(geometryWords(closed, compact), '2 sets · 3 pts');
  assert.equal(geometryWords(closed), '2 face sets · 3 guide points');
  assert.equal(geometryWords({faces, chains:[{}]}, compact), '1 set · 1 chain');
  assert.equal(geometryWords({faces, edges:['1','2']}, compact), '1 set · 2 edges');
  const linked = {faces, chainSource:'donor'};
  assert.equal(geometryWords(linked, {compact:true, linkedChains:2}), '1 set · 2 chains');
  assert.equal(geometryWords(linked, {linkedChains:2}), '1 face set · 2 linked chains');
});

test('only a saved whole-feature filter carries, and a manual chain displaces it', () => {
  const kind = (id, filter) => ({id, name:id, nativeKind:id, schema:{fields:[tool],
    targets:{featureKinds:['hole'], geometry:geometry('Holes', ['chain'], {chainKinds:['closed'], scope:{id:filter,label:'All',filter}})}}});
  const m = new Manifest({toolpathKinds:[kind('drill','allHoles'), kind('bore','allHoles'), kind('seat','allCounterbores')]});
  const old = {kind:'drill', toolSource:'override', toolId:'T1', enabled:true, targets:{}};
  assert.deepEqual(draftNeeds(m, old, true), GEOMETRY);
  assert.equal(changeOffer(m, old, 'bore').geometry, null);
  const all = {...old, targets:{filter:'allHoles'}};
  assert.deepEqual(selectionReset(all.targets), {empty:true});
  assert.equal(scopeSummary(m, old), '');
  assert.equal(scopeSummary(m, all), 'All');
  const resolved = {...all, resolvedTargets:{scopeSummary:'All 7 holes · Ø5 mm'}};
  assert.equal(scopeSummary(m, resolved), 'All 7 holes · Ø5 mm');
  assert.equal(scopeSummary(m, resolved, {}), '');
  const offer = changeOffer(m, all, 'bore');
  assert.equal(offer.geometry.whole, true);
  const made = changeCommands(m, 'top', all, 'bore', offer, {carry:{geometry:true}});
  assert.deepEqual(made.commands[0].body.targets, all.targets);
  assert.equal(changeOffer(m, all, 'seat').geometry.targets, null);
  const chains = [{edges:['e1'], closed:true}];
  assert.deepEqual(pickedTargets(m, all, {...all.targets, chains}), {chains});
});

test('scope changes and clearing keep stock contours without inheriting a broader selection', () => {
  const stockChains = [{closed:true, edges:['edge-7']}];
  const op = {...source, targets:{faces:[3], stockChains}};
  assert.deepEqual(scopeTargets(manifest, op.kind, op.targets), {whole:true, stockChains});
  assert.deepEqual(selectionReset(op.targets), {stockChains, empty:true});
  assert.deepEqual(pickedTargets(manifest, op, {stockChains}), {stockChains, empty:true});
  assert.deepEqual(pickedTargets(manifest, op, {faces:[4], stockChains, whole:true}), {faces:[4], stockChains});
  assert.deepEqual(pickedTargets(manifest, op, {faces:[4], stockChains, empty:true}), {faces:[4], stockChains});
  assert.deepEqual(draftNeeds(manifest, {...op, targets:{stockChains, empty:true}}), GEOMETRY);
});

test('an explicit axial All selection completes a draft without a default scope', () => {
  const op = {...source, kind:'swarf', targets:{axial:{mode:'all'}}};
  assert.equal(explicitTargets(op.targets), true);
  assert.equal(draftNeeds(manifest, op).geometry, false);
});

test('the turned surface is independent of its optional machining boundary', () => {
  const surface = {id:'turned', label:'Turned faces'};
  const rotary = geometry('Band', ['faces'], {scope:surface});
  rotary.roles.push({id:'rotaryBoundary', inputs:['chain'], chainKinds:['closed'], requires:['primary']});
  const m = new Manifest({toolpathKinds:[
    {id:'finish', name:'Finish', schema:{fields:[], targets:{geometry:rotary}}},
    {id:'rough', name:'Rough', schema:{fields:[], targets:{geometry:geometry('Band', ['faces'], {scope:surface})}}},
  ]});
  const choice = scopeOf(m, 'finish');
  const op = {kind:'finish', targets:{whole:true}};
  for (const boundary of [{chains:[{edges:['edge-4'], closed:true}]}, {chainSource:'other'}]) {
    const limited = {...op.targets, ...boundary};
    assert.deepEqual(pickedTargets(m, op, limited), limited);
    assert.deepEqual(draftNeeds(m, {...op, targets:limited}), NONE);
    assert.deepEqual(draftNeeds(m, {...op, targets:boundary}), GEOMETRY);
    assert.equal(selectedScope(choice, limited), true);
    const picked = pickedTargets(m, op, {...limited, faces:['face-2']});
    assert.deepEqual(picked, {...boundary, faces:['face-2']});
    assert.equal(selectedScope(choice, picked), false);
    assert.deepEqual(scopeTargets(m, op.kind, picked), limited);
    assert.deepEqual(scopeTargets(m, 'rough', picked), {whole:true});
  }
  // An ordinary area chain still changes the primary selection.
  const chain = {chains:[{edges:['edge-4'], closed:true}]};
  assert.deepEqual(pickedTargets(manifest, {kind:'rough'}, {...chain, whole:true}), chain);
});
