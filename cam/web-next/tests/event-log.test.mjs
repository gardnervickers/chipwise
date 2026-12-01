import assert from 'node:assert/strict';
import test from 'node:test';
import { ClientEventLog, SeekLog } from '../event-log.js';
import { scrubberEnd, scrubberTime, selectionHead } from '../simulation.js';

test('scrubbing the last move records the rendered endpoint under one seek id', (t) => {
  t.mock.method(performance,'now',() => 100);
  const entries = [];
  const sink = {record:(revision,event,fields) => entries.push({revision,event,...fields})};
  const seek = new SeekLog();
  const total = 981234.1234567893;
  const timeline = {count:2,t0:[0,430],t1:[430,total],total};
  const range = {t0:0,t1:total};
  const max = scrubberEnd(total);
  const head = selectionHead(timeline,range,scrubberTime(max,max,0,total));
  seek.begin(sink,7,head,timeline.count,'scrub');
  assert.deepEqual(entries,[{
    revision:7,event:'seek_requested',seek_id:1,target_time:total,move_index:1,move_total:2,origin:'scrub',elapsed_ms:0,
  }]);
  seek.drawn(head);
  assert.equal(entries[1].event,'seek_completed');
  assert.deepEqual({...entries[1],event:'seek_requested',elapsed_ms:0},entries[0]);
});

test('only the outstanding seek can time out', (t) => {
  t.mock.timers.enable({apis:['setTimeout']});
  const entries = [];
  const sink = {record:(_,event,{seek_id}) => entries.push([event,seek_id])};
  const seek = new SeekLog();
  seek.begin(sink,7,{index:0,time:12},2,'scrub');
  seek.begin(sink,7,{index:1,time:24},2,'scrub');
  t.mock.timers.runAll();
  assert.deepEqual(entries,[['seek_requested',1],['seek_superseded',1],['seek_requested',2],['seek_timeout',2]]);
});

test('event batches and buffered records are bounded during page exit', () => {
  const batches = [];
  const log = new ClientEventLog(async (events) => { batches.push(events); });
  for (let index=1;index<=150;index++) log.record(index,'load_error',{stage:'job'});
  log.flush(true);
  assert.deepEqual(batches.map(({length}) => length),[32,32,32,32]);
  assert.equal(batches[0][0].revision,23);
  assert.equal(batches.at(-1).at(-1).revision,150);
});
