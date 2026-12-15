import test from 'node:test';
import assert from 'node:assert/strict';
import { PAUSE_MS, settled, typing, wholeNumber } from '../src/lib/typing.ts';
import { readFeed } from '../src/lib/values.ts';

const number = {key:'stepover', type:'number'};

// A box over a job whose value only moves when a reply lands.
function box({value = '0', ready = (t) => wholeNumber(number, t), pause} = {}) {
  const job = {value, sent:[], restored:0};
  const t = typing(() => ({value:job.value, ready, send:(text) => job.sent.push(text), restore:() => { job.restored++; }}), pause);
  return {job, t};
}

test('a whole number is sent once the typing pauses, and leaving does not send it again', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  const {job, t} = box({value:'12.5'});
  t.input('4'); ctx.mock.timers.tick(PAUSE_MS - 1);
  t.input('45'); ctx.mock.timers.tick(PAUSE_MS - 1);
  assert.deepEqual(job.sent, [], 'each keystroke restarts the pause');
  ctx.mock.timers.tick(1);
  assert.deepEqual(job.sent, ['45']);
  t.done('45');
  assert.deepEqual(job.sent, ['45'], 'no second send on blur, reply or not');
  // A materially different case: a signed angle with another pause.
  const angle = box({value:'0', pause:350});
  angle.t.input('-'); angle.t.input('-4'); angle.t.input('-45');
  ctx.mock.timers.tick(349);
  assert.deepEqual(angle.job.sent, []);
  ctx.mock.timers.tick(1);
  assert.deepEqual(angle.job.sent, ['-45']);
});

test('Enter or leaving sends at once, and the pending send never follows', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  const {job, t} = box();
  t.input('8');
  t.done('8');
  assert.deepEqual(job.sent, ['8']);
  ctx.mock.timers.tick(PAUSE_MS * 3);
  assert.deepEqual(job.sent, ['8']);
  // Leaving with the text the box began with sends nothing.
  const same = box({value:'3'});
  same.t.input('30'); same.t.input('3'); same.t.done('3');
  ctx.mock.timers.tick(PAUSE_MS);
  assert.deepEqual(same.job.sent, []);
});

test('leaving a refocused box after the last answer arrives never writes its stale display back', () => {
  const {job, t} = box({value:'10'});
  t.input('20');
  t.done('20');
  // A redraw before the reply restored 10. Focus holds that text across the reply.
  job.value = '20';
  assert.equal(t.done('10'), '20');
  assert.deepEqual(job.sent, ['20']);
  t.input('10');
  t.done('10');
  assert.deepEqual(job.sent, ['20', '10']);
});

test('incomplete, blank or out-of-range typing waits for Enter or leaving', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  for (const text of ['', ' ', '-', '+', '.', '1.', '1,', '1e', 'abc', '1..2']) {
    const {job, t} = box();
    t.input(text);
    ctx.mock.timers.tick(PAUSE_MS * 2);
    assert.deepEqual(job.sent, [], `"${text}" is not sent mid-typing`);
    t.done(text);
    assert.deepEqual(job.sent, [text], 'leaving hands it to the field as before');
  }
  // A blank over a blank is no change.
  const blank = box({value:''});
  blank.t.input('4'); blank.t.input(''); ctx.mock.timers.tick(PAUSE_MS); blank.t.done('');
  assert.deepEqual(blank.job.sent, []);
  // A bound: zero and over the maximum wait; the maximum itself goes.
  const bounded = box({ready:(t) => wholeNumber(number, t, 10, 'mm')});
  for (const text of ['0', '10.5']) { bounded.t.input(text); ctx.mock.timers.tick(PAUSE_MS); }
  assert.deepEqual(bounded.job.sent, []);
  bounded.t.input('10'); ctx.mock.timers.tick(PAUSE_MS);
  assert.deepEqual(bounded.job.sent, ['10']);
});

test('typing back the starting value before the reply puts the job back; another value is still sent', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  const {job, t} = box({value:'0'});
  t.input('45'); ctx.mock.timers.tick(PAUSE_MS);
  // No reply yet: the job still reads 0.
  t.input('0'); ctx.mock.timers.tick(PAUSE_MS);
  assert.deepEqual(job.sent, ['45']);
  assert.equal(job.restored, 1, 'back to the start restores, it is not skipped as unchanged');
  t.done('0');
  assert.equal(job.restored, 1);
  // The reply for 45 lands, then 50 goes; typing 45 again must still send
  // although the job reads 45, since 50 is on its way.
  const later = box({value:'0'});
  later.t.input('45'); ctx.mock.timers.tick(PAUSE_MS);
  later.job.value = '45';
  later.t.input('50'); ctx.mock.timers.tick(PAUSE_MS);
  later.t.input('45'); ctx.mock.timers.tick(PAUSE_MS);
  assert.deepEqual(later.job.sent, ['45', '50', '45']);
  assert.equal(later.job.restored, 0);
});

test('Esc drops only what has not gone, and the blur after it sends nothing', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  const {job, t} = box({value:'2'});
  t.input('3'); ctx.mock.timers.tick(PAUSE_MS);
  t.input('35');
  const shown = t.cancel();
  assert.equal(shown, '3', 'the box shows what was last sent');
  t.done(shown);
  ctx.mock.timers.tick(PAUSE_MS * 2);
  assert.deepEqual(job.sent, ['3']);
  // Nothing sent yet: back to the job's value.
  const fresh = box({value:'2'});
  fresh.t.input('9');
  const back = fresh.t.cancel();
  fresh.t.done(back);
  ctx.mock.timers.tick(PAUSE_MS);
  assert.equal(back, '2');
  assert.deepEqual(fresh.job.sent, []);
});

test('an input method holds the pause until its character is done', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  const {job, t} = box();
  t.input('1');
  t.compose(true, '1');
  t.input('12'); ctx.mock.timers.tick(PAUSE_MS * 2);
  assert.deepEqual(job.sent, []);
  t.compose(false, '12'); ctx.mock.timers.tick(PAUSE_MS);
  assert.deepEqual(job.sent, ['12']);
});

test('a box that goes away sends nothing more', (ctx) => {
  ctx.mock.timers.enable({apis:['setTimeout']});
  const {job, t} = box();
  t.input('7');
  t.drop();
  ctx.mock.timers.tick(PAUSE_MS * 2);
  t.done('7');
  t.input('8'); ctx.mock.timers.tick(PAUSE_MS);
  assert.deepEqual(job.sent, []);
});

test('whole numbers: a feed share or a plain feed is whole; a share still being typed is not', () => {
  const params = {feed:{value:4000, source:'calc', calc:4000}};
  const feed = {key:'feed', type:'number', table:'feeds'};
  const whole = (t) => settled(t, readFeed(feed, t, params));
  assert.ok(whole('50%'));
  assert.ok(whole('3500'));
  assert.ok(whole(' 12,5 % '));
  for (const t of ['', '%', '50.%', '5,', 'x']) assert.ok(!whole(t), t);
});
