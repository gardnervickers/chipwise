import assert from 'node:assert/strict';
import test from 'node:test';
import { setImmediate } from 'node:timers/promises';
import { api } from '../src/api.ts';
import { bins, trace, LoadRequests, reading, targets, thrustText } from '../src/lib/loads.ts';
import { jobState } from '../src/app/state.ts';

const sample = (start_s, end_s, spindle_pct, force_n) => ({start_s, end_s, spindle_pct, force_n});
const top = {job:'J', rev:7, setup:'top'}, side = {...top, setup:'side'};
const span = {setup:'top', t0:23, t1:28, local0:2, local1:7};

test('opt-in requests only the matching simulation, with the exact partial version', async t => {
  assert.equal(jobState('J').showLoads, false);
  const calls = [];
  t.mock.method(globalThis, 'fetch', async (url, {signal}) => {
    calls.push({url, signal});
    return Response.json({setup:'top', rev:7, built:22, samples:[]});
  });
  const requests = new LoadRequests();
  const timeline = {built:22};
  const setups = [{id:'top', timeline}, {id:'side'}];
  const sims = new Map([['top', {timeline, rev:7, partial:true}]]);
  requests.sync(targets('J', 8, setups, sims), api.loads, assert.fail);
  assert.equal(calls.length, 0);
  const wanted = targets('J', 7, setups, sims);
  const series = await new Promise(resolve => requests.sync(wanted, api.loads, resolve));
  assert.equal(calls.length, 1);
  assert.equal(new URL(calls[0].url).pathname + new URL(calls[0].url).search,
    '/api/jobs/J/sim/loads?rev=7&setup=top&built=22');
  assert.deepEqual(series.get('top'), {samples:[]});
  requests.clear();
  assert.ok(calls[0].signal.aborted);
});

test('late setup completion preserves other loads, superseded replies never install', async () => {
  const requests = new LoadRequests(), pending = [], changes = [];
  const sync = wanted => requests.sync(wanted, (_job, rev, setup, built, signal) =>
    new Promise(resolve => pending.push({signal, reply:() => resolve({rev, setup, built, samples:[]})})),
    map => changes.push(map));
  sync([top]);
  sync([top, side]);
  assert.equal(pending.length, 2);
  pending[1].reply();
  await setImmediate();
  assert.deepEqual(changes[0].get('side'), {samples:[]});
  sync([top, {...side, rev:8}]);
  pending[0].reply();
  await setImmediate();
  assert.deepEqual(changes[1].get('top'), {samples:[]});
  assert.deepEqual(changes[1].get('side'), {});
  assert.ok(pending[1].signal.aborted);
  requests.clear();
  pending[2].reply();
  await setImmediate();
  assert.ok(pending[2].signal.aborted);
  assert.equal(changes.length, 2);
});

test('wrong revision, wrong build, overlapping samples and server errors stay unavailable', async () => {
  for (const response of [{rev:9}, {setup:'other'}, {built:1},
    {samples:[sample(1,3,0,0), sample(2,4,5,5)]}, {samples:[sample(1,2,NaN,0)]},
    {samples:[{...sample(1,2,10,14), partial:'false'}]}, {samples:[{...sample(1,2,10,14), thrust_n:-1}]}, new Error('No cutter')]) {
    const data = await new Promise(resolve => new LoadRequests().sync([top], async () => {
      if (response instanceof Error) throw response;
      return {...top, samples:[], ...response};
    }, resolve));
    assert.ok(data.get('top').error);
    assert.equal(data.get('top').samples, undefined);
  }
});

test('meters follow setup-local seconds, tool changes, shared endpoints and gaps', () => {
  const samples = [sample(2,3,32,12), sample(3,4,0,0), sample(5,6,null,null),
    sample(6,7,115,70), sample(7,8,90,14)];
  for (const [t, i] of [[23,0],[24,1],[26,2],[27.5,3],[28,3]])
    assert.equal(reading(samples, span, t), samples[i]);
  for (const t of [22,25,25.5,28.1]) assert.equal(reading(samples, span, t), undefined);
  assert.equal(reading(samples, {...span, pending:true}, 23), undefined);
});

test('graphs preserve short peaks, true zero, gaps and the nonlinear span widths', () => {
  const series = new Map([
    ['top',{samples:[sample(2,3,0,0), sample(3,4,null,null), sample(5,7,25,50), sample(7,8,299,999)]}],
    ['side',{samples:[sample(0,.01,123,7), sample(.01,1,5,null)]}],
  ]);
  const {spindle, force, maxN, maxPct} = bins([span, {setup:'side',local0:0,local1:1}],
    [[0,500],[600,1000]], series, 10);
  assert.deepEqual([...spindle], [0,-1,-1,25,25,-1,123,5,5,5]);
  assert.deepEqual([...force], [0,-1,-1,50,50,-1,7,-1,-1,-1]);
  assert.equal(maxPct, 123);
  assert.equal(maxN, 50);
});

test('overlay keeps isolated peaks and breaks the line across unmodeled intervals', () => {
  assert.equal(trace(Float64Array.of(0, 100, -1, 50), 100), 'M0 25h1V3h1M3 14h1');
  assert.equal(trace(Float64Array.of(-1, -1), 0), '');
});

test('only nonzero thrust accompanies the force meter and leaves its scale unchanged', async () => {
  const samples = [
    {...sample(2,3,32,12), thrust_n:123.45},
    {...sample(3,4,0,0), thrust_n:0},
    {...sample(4,5,null,null), thrust_n:null},
    sample(5,6,45,15),
    {...sample(6,7,2,1), thrust_n:0.012},
  ];
  const series = await new Promise(resolve => new LoadRequests().sync([top], async () => ({...top, samples}), resolve));
  const at = t => thrustText(reading(series.get('top').samples, span, t));
  assert.equal(at(23.5), '123.5 N');
  for (const t of [24,25,26,28.2]) assert.equal(at(t), null);
  assert.equal(at(27.5), '<0.1 N');
  assert.equal(bins([span], [[0,1000]], series, 5).maxN, 15);
});
