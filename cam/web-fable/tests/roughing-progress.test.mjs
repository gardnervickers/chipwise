import assert from 'node:assert/strict';
import { test } from 'node:test';
import { api } from '../js/api.js';
import { watchForceProgress } from '../js/roughing-progress.js';

const pending = () => ({ goal:'force', phase:'loading', abort:new AbortController() });

test('force progress pins the job revision and limit while other GETs remain unpinned', async t => {
  const requests = [];
  t.mock.method(globalThis,'fetch',async (url, options) => {
    requests.push([url, options.method, options.headers['If-Match'], options.signal]);
    return Response.json(null);
  });
  const signal = new AbortController().signal;
  api.setRev(88);
  await api.roughingProgress('a/b','rough 1',17,signal,0.125);
  await api.job('a/b');
  assert.deepEqual(requests,[
    ['/api/jobs/a%2Fb/ops/rough%201/roughing-options/progress?maxCuttingForceN=0.125','GET','"17"',signal],
    ['/api/jobs/a%2Fb','GET',undefined,undefined],
  ]);
});

test('progress reports real per-pass counts and ignores unchanged or incomplete data', async t => {
  t.mock.timers.enable({apis:['setTimeout']});
  const plan = {stage:'planning',index:2,total:5,candidate:'Offset clearing'};
  const check = {stage:'checking',index:1,total:3,candidate:'Shallower cut'};
  const reports = [null,{...plan,index:6},plan,plan,check,null];
  const paints = [], run = pending();
  watchForceProgress(run, async () => reports.shift(), p => paints.push(p));
  t.mock.timers.tick(699); assert.equal(reports.length,6);
  t.mock.timers.tick(1); await Promise.resolve();
  for (let i=0; i<5; i++) {t.mock.timers.tick(850); await Promise.resolve();}
  assert.deepEqual(paints,[
    {title:'Planning path 2 of 5',candidate:'Offset clearing'},
    {title:'Checking path 1 of 3',candidate:'Shallower cut'},
    {title:'Waiting for the comparison result…',candidate:''},
  ]);
  t.mock.timers.tick(5000); await Promise.resolve();
  assert.equal(paints.length,3);
});

test('closing, editing, and finishing abort pending progress and ignore a late reply', async t => {
  t.mock.timers.enable({apis:['setTimeout']});
  for (const end of ['close','success']) {
    const run = pending(), paints = [];
    let current, resolve;
    const stop = watchForceProgress(run, signal => {
      current = signal;
      return new Promise(done => {resolve = done;});
    }, p => paints.push(p));
    t.mock.timers.tick(700);
    assert.equal(current.aborted,false);
    if (end === 'close') run.abort.abort();
    else {run.phase='ready'; stop();}
    assert.equal(current.aborted,true);
    resolve({stage:'checking',index:1,total:2,candidate:'Old path'});
    await Promise.resolve();
    assert.deepEqual(paints,[]);
  }
  const run = pending();
  const read = t.mock.fn();
  watchForceProgress(run,read,()=>{});
  run.abort.abort();
  watchForceProgress({...pending(),goal:'fast'},read,()=>{});
  t.mock.timers.tick(5000);
  assert.equal(read.mock.callCount(),0);
});

test('an older server without progress keeps running the original comparison', async t => {
  t.mock.timers.enable({apis:['setTimeout']});
  const read = t.mock.fn(async () => {throw Object.assign(new Error('unsupported'),{status:404});});
  const paint = t.mock.fn(), run = pending();
  watchForceProgress(run,read,paint);
  t.mock.timers.tick(700); await Promise.resolve();
  t.mock.timers.tick(5000); await Promise.resolve();
  assert.equal(read.mock.callCount(),1);
  assert.equal(paint.mock.callCount(),0);
  assert.equal(run.abort.signal.aborted,false);
});
