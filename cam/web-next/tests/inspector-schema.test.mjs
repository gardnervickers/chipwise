import assert from 'node:assert/strict';
import test from 'node:test';
import { opPanel } from '../operations.js';
import { machines, makeOp, materials, operationKinds, tools } from './fixtures.mjs';

function stateFor(op, catalog) {
  return {
    job:{settings:{material:materials[0].id,machine:{profileId:machines[0].id}},setups:[{ops:[op]}]},
    op:op.id, features:[], machines, materials, tools, operationKinds:catalog,
  };
}

test('catalog metadata defines the inspector controls for a new client and native kind', () => {
  const facing = operationKinds.find(({id}) => id === 'facing');
  const numeric = (key,tier) => ({
    key,native:key,label:key,unit:'',type:'number',valueKind:'Positive',default:null,
    choices:null,editable:true,tier,
  });
  const span = {...numeric('testSpan','essential'),label:'Measured span',unit:'in',default:1.25};
  const profile = {...numeric('testProfile','essential'),label:'Cut profile',type:'choice',valueKind:'Text',
    choices:[{value:'fine',label:'Fine cut'},{value:'coarse',label:'Coarse cut'}],default:'coarse'};
  const travel = numeric('testTravel','essential');
  const pitch = numeric('testPitch','essential');
  const wear = operationKinds.find(({id}) => id === 'contour').schema.fields.find(({key}) => key === 'compensation');
  const catalog = {...facing,id:'catalogProbe',nativeKind:'catalog_probe',schema:{...facing.schema,fields:[
    numeric('testDetail','advanced'),profile,travel,pitch,span,
    numeric('testSaved','hidden'),{...wear,label:'Cutter adjustment'},
  ]}};
  catalog.editableParams = catalog.schema.fields.filter(({editable}) => editable).map(({key}) => key);
  const op = makeOp(1,catalog.id);
  op.params = {compensation:{value:'computer',source:'job'}};
  const state = stateFor(op,[catalog]);
  const primaryKeys = (html) => [...html.split('Feeds &amp; speeds')[0].matchAll(/id="param-([^"]+)"/g)].map(([,key]) => key);

  const initial = opPanel(state);
  assert.deepEqual(primaryKeys(initial),['testProfile','testTravel','testPitch']);
  assert.match(initial,/<select id="param-testProfile"[^>]*aria-label="Cut profile"[^>]*>[\s\S]*?<option value="fine">Fine cut<\/option>[\s\S]*?<option value="coarse" selected>Coarse cut<\/option>/);
  assert.match(initial,/<input type="number" id="param-testSpan"[^>]*aria-label="Measured span \(in\)"[^>]*placeholder="1.25"/);
  assert.match(initial.split('More parameters')[1],/id="param-testDetail"/);
  assert.match(initial,/data-value="compensation"[^>]*>\s*<span>Cutter adjustment<\/span>/);
  assert.doesNotMatch(initial,/id="param-testSaved"|id="param-compensation"/);

  op.kind = catalog.nativeKind;
  assert.equal(opPanel(state),initial);
  catalog.schema.fields = catalog.schema.fields.filter((field) => field !== span);
  catalog.schema.fields.splice(catalog.schema.fields.indexOf(profile),0,span);
  op.params.testSaved = {value:7,source:'override'};
  const reordered = opPanel(state);
  assert.deepEqual(primaryKeys(reordered),['testSpan','testProfile','testTravel']);
  assert.match(reordered.split('More parameters')[1],/id="param-testSaved"[^>]*value="7"/);
});

test('saved facing parameters expose scalar extras with their catalog editability', () => {
  const op = makeOp(1,'facing',{},{
    ra:0.8,legacyReading:17,chipClearance:true,tabCount:3,
    material:'steel-1018',tool:'T2',wcs:'G55',rigidTap:true,
  });
  const html = opPanel(stateFor(op,operationKinds));
  const more = html.split('More parameters')[1];
  assert.match(more,/id="param-ra"[^>]*data-bind="param:op-1:ra"[^>]*value="0\.8"/);
  assert.match(more,/id="param-legacyReading"[^>]* disabled[^>]*value="17"/);
  assert.doesNotMatch(more,/data-bind="param:op-1:legacyReading"/);
  assert.doesNotMatch(html,/id="param-(chipClearance|tabCount|material|tool|wcs|rigidTap)"/);
});

test('an operation without a catalog entry has an unavailable inspector', () => {
  const op = makeOp(1,'facing');
  for (const catalog of [undefined,operationKinds.filter(({id}) => id !== op.kind)]) {
    const html = opPanel(stateFor(op,catalog));
    assert.match(html,/op-status off">Unavailable/);
    assert.doesNotMatch(html,/Cutting parameters|Feeds &amp; speeds|id="param-/);
  }
});
