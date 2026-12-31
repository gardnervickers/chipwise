import assert from 'node:assert/strict';
import test from 'node:test';

import { adaptiveCoverage, exteriorDepth } from '../contracts/adaptive.js';

function roughing({exterior = {}, params = {}, warning} = {}) {
  return {status:'generated', params, warning, readouts:{
    heights:{bottom:{defaultLabel:'Feature floor', z:-14.0002},
      used:{bottom:{z:-13.75}}, levels:{modelBottom:-18}},
    machiningTarget:{exterior:{bottomAllowance:0.25, requestedFloorZ:-14.0002,
      floorZ:-14.0002, tipZ:-13.7502, viseLimited:false, ...exterior}},
  }};
}

test('Adaptive reports the limit, intentional allowance and actual cut separately', () => {
  const op = roughing();
  assert.deepEqual(exteriorDepth(op), {
    inherited:true, aboveModel:true, viseLimited:false,
    title:'Floor limit Z -14 mm',
    detail:'Feature floor · Model bottom Z -18 mm · Exterior tip target Z -13.7502 mm · 0.25 mm floor stock · Deepest cut Z -13.75 mm',
  });
  assert.equal(adaptiveCoverage(op), null);
});

test('the Adaptive vise-limited exterior reports the requested floor independently', () => {
  const exterior = {requestedFloorZ:-18, floorZ:-12, tipZ:-11.75, viseLimited:true};
  const op = roughing({exterior});
  assert.equal(exteriorDepth(op).title, 'Vise-limited exterior floor Z -12 mm');
  assert.match(exteriorDepth(op).detail, /Requested Z -18 mm/);

  const explicit = roughing({exterior, params:{heights:{value:{bottom:{from:'modelBottom'}}}}});
  assert.equal(exteriorDepth(explicit).inherited, false);
  assert.equal(exteriorDepth(explicit).title, 'Vise-limited exterior floor Z -12 mm');
});

test('Adaptive groups a recognized hole across levels and retains unclassified gaps', () => {
  const bore = {center:[36, 38.5], diameterMm:8};
  const first = {bore, reason:'no_ramp_room', levelZMm:-5.25, text:'The cutter fits but there is too little room to ramp.'};
  const next = {...first, levelZMm:-13.7502};
  const unknown = {levelZMm:-13.7502, text:'The planner found no cutting move.'};
  const warning = {kind:'adaptive_coverage', regions:[first, unknown, next]};
  const coverage = adaptiveCoverage(roughing({warning}));
  assert.equal(coverage.title, 'Stock left in 2 areas');
  assert.equal(coverage.holes, 1);
  assert.equal(coverage.why, 'Some ramps need more room');
  assert.deepEqual(coverage.areas, [{bore, levels:[first, next]}, {bore:null, levels:[unknown]}]);
  assert.equal(adaptiveCoverage(roughing({warning:{...warning, regions:[first, next]}})).title,
    'Stock left in 1 hole');
  const truncated = adaptiveCoverage(roughing({warning:{...warning, additionalRegions:7}}));
  assert.equal(truncated.additional, 7);
  assert.equal(truncated.title, 'Stock left in some areas');
});

test('an old coverage diagnostic labels a local miss without changing a skipped operation', () => {
  const warning = {kind:'adaptive_coverage', reason:'no_cutting_front',
    text:'Stock left: no entry or first cut found for this stock'};
  const op = roughing({warning});
  assert.match(adaptiveCoverage(op).detail, /for an area of remaining stock/);
  assert.equal(adaptiveCoverage({...op, status:'skipped'}), null);
});
