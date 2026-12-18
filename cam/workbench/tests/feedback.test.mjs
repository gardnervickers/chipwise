// Feedback on an edit: the clock never reads a guess, the view says whose
// path it shows, and what an edit changed is said toolpath by toolpath,
// with a change in which toolpaths cut ahead of any time.
import assert from 'node:assert/strict';
import test from 'node:test';
import { Timeline } from '../contracts/timeline.js';
import { clockReading, clockTiming, consequences, liveWords, partialJob, plainTargets, selectionKey, settled, summary, timingLabel } from '../contracts/feedback.js';

const op = (id, n, more = {}) => ({id, n, kind:'k', name:id[0].toUpperCase() + id.slice(1), enabled:true, status:'generated', time:60, targets:{faces:[id.length]}, ...more});
const job = (rev, setups, more = {}) => ({jobId:'j', rev, planRevision:rev, planning:false, readiness:{state:'ready'},
  setups:setups.map((ops, k) => ({id:`s${k + 1}`, ops})), ...more});
const docOf = (j) => ({setups:j.setups, ops:new Map(j.setups.flatMap((s) => s.ops.map((o) => [o.id, o]))),
  opSetup:new Map(j.setups.flatMap((s) => s.ops.map((o) => [o.id, s.id])))});
const nameOf = (j) => (x) => { const o = typeof x === 'string' ? j.setups.flatMap((s) => s.ops).find((p) => p.id === x) : x; return `${o.n} · ${o.name}`; };

test('a fallback clock does not report an upstream time regression and keeps its basis in a mixed job', () => {
  const a = op('rough', 1, {timing:'controller', time:167, playbackTime:167});
  const b = op('face', 2, {timing:'controller', time:12, playbackTime:12});
  const before = job(1, [[a], [b]]);
  const after = job(2, [[{...a, timing:'feed', time:212, playbackTime:212}], [b]]);
  after.readiness.state = 'blocked';
  for (const j of [before, after]) for (const s of j.setups) {
    s.timing = s.ops[0].timing;
    s.time = s.ops[0].time;
  }
  const edit = consequences(before, after);
  assert.equal(edit.ops.get(a.id)?.time, undefined);
  assert.equal(edit.total.delta, null);
  assert.deepEqual(summary(edit, nameOf(after)), ['Job 2:59 controller estimate → 3:44 mixed estimate']);
  const sims = new Map([['s1', {timeline:{ops:[{id:a.id,t0:0,t1:212}], total:212, timing:'feed'}}]]);
  const timeline = Timeline.fromDocument(docOf(after), sims);
  const timing = clockTiming(timeline, 's1');
  assert.equal(timingLabel(timing), 'path estimate');
  assert.equal(clockTiming(timeline, 's2'), 'controller');
  assert.equal(clockTiming(timeline), 'mixed');
  assert.deepEqual(clockReading(timeline, {partial:true}), {total:224, at:null, tag:'partial'});
});

// The reported case: a settled 10:30 job; only the last toolpath is edited.
// The laid-out clock holds Face and Adaptive made and Parallel at its old
// length, the playhead inside Adaptive at 7:24.
const regen = () => {
  const j = job(8, [[op('face', 1, {playbackTime:42}), op('adaptive', 2, {playbackTime:402}), op('parallel', 3, {playbackTime:186})]]);
  const preview = {pending:new Set(['parallel']), seconds:(id) => ({face:42, adaptive:402})[id], guess:(o) => o.playbackTime ?? 20};
  return Timeline.fromDocument(docOf(j), new Map(), {preview});
};

test('regenerating a settled plan keeps its time, tagged, with no playhead time over it', () => {
  const clock = regen();
  assert.equal(clock.fence, 444);
  const reading = clockReading(clock, {t:444, current:false, previous:630, making:true});
  assert.deepEqual(reading, {total:630, at:null, tag:'previous'});
  // An edit sent and not yet planned (no span waiting) reads the same.
  const plain = Timeline.fromDocument(docOf(job(8, [[op('face', 1, {playbackTime:42}), op('adaptive', 2, {playbackTime:402})]])));
  assert.deepEqual(clockReading(plain, {t:100, current:false, previous:630}), {total:630, at:null, tag:'previous'});
  // Per setup, its own settled time before.
  assert.deepEqual(clockReading(clock, {setup:'s1', current:false, previous:630}), {total:630, at:null, tag:'previous'});
});

test('with no plan before, the clock reads a real subtotal: the toolpaths made before the first one waiting', () => {
  const clock = regen();
  // The playhead past the subtotal is on placeholder lengths: no time for it.
  assert.deepEqual(clockReading(clock, {t:444 + 60, current:false}), {total:444, at:null, tag:'so far'});
  assert.deepEqual(clockReading(clock, {t:300, current:false}), {total:444, at:300, tag:'so far'});
  // Never a total that includes the placeholder of a new toolpath.
  const j = job(2, [[op('face', 1, {playbackTime:51}), op('adaptive', 2, {playbackTime:null})], [op('drill', 3, {playbackTime:12})]]);
  const fresh = Timeline.fromDocument(docOf(j), new Map(), {preview:{pending:new Set(['adaptive']), seconds:(id) => ({face:51, drill:12})[id], guess:(o) => o.playbackTime ?? 20}});
  assert.equal(fresh.total, 51 + 20 + 12);
  assert.deepEqual(clockReading(fresh, {t:10, current:false}), {total:51, at:10, tag:'so far'});
  // A setup with nothing waiting whose plan is not settled yet reads its
  // own times, said to be simulating; the setup waiting reads its made prefix.
  assert.deepEqual(clockReading(fresh, {setup:'s2', current:false, making:true}), {total:12, at:null, tag:'simulating'});
  assert.deepEqual(clockReading(fresh, {setup:'s1', current:false}), {total:51, at:null, tag:'so far'});
  // Nothing made yet: nothing to read.
  const none = Timeline.fromDocument(docOf(j), new Map(), {preview:{pending:new Set(['face', 'adaptive', 'drill']), seconds:() => 0, guess:(o) => o.playbackTime ?? 20}});
  assert.deepEqual(clockReading(none, {t:0, current:false}), {total:null, at:null, tag:null});
});

test('an earlier plan\'s simulation past the first change is not read as this plan\'s time', () => {
  const j = job(3, [[op('face', 1, {playbackTime:51}), op('adaptive', 2, {playbackTime:400})]]);
  const sim = {ops:[{id:'face', t0:0, t1:51}, {id:'adaptive', t0:51, t1:444}], total:444};
  const clock = Timeline.fromDocument(docOf(j), new Map([['s1', {timeline:sim, same:new Set(['face'])}]]));
  assert.equal(clock.total, 444);
  assert.deepEqual(clockReading(clock, {t:200, current:false}), {total:51, at:null, tag:'so far'});
  assert.deepEqual(clockReading(clock, {t:200, current:false, previous:451}), {total:451, at:null, tag:'previous'});
});

test('a settled plan that leaves out a toolpath with no toolpath reads as partial', () => {
  const plain = Timeline.fromDocument(docOf(job(2, [[op('face', 1, {playbackTime:31}), op('flat', 2, {status:'refused', playbackTime:null})]])));
  assert.deepEqual(clockReading(plain, {t:10, partial:true}), {total:31, at:10, tag:'partial'});
  // While a new plan is made, the time before it still stands as previous.
  assert.deepEqual(clockReading(plain, {t:10, partial:true, current:false, previous:468}), {total:468, at:null, tag:'previous'});
  const j = job(2, [[op('face', 1), op('flat', 2, {status:'refused'})], [op('drill', 3)]]);
  assert.equal(partialJob(j), true);
  assert.equal(partialJob(j, 's1'), true);
  assert.equal(partialJob(j, 's2'), false);
  // A skip, or a refused toolpath switched off, leaves nothing out.
  for (const flat of [{status:'skipped'}, {status:'refused', enabled:false}]) assert.equal(partialJob(job(2, [[op('face', 1), op('flat', 2, flat)]])), false);
  for (const status of ['noTool', 'blocked', 'unavailable', 'uncertain']) assert.equal(partialJob(job(2, [[op('flat', 1, {status})]])), true);
});

test('a settled plan reads the playhead over its own total', () => {
  const plain = Timeline.fromDocument(docOf(job(2, [[op('face', 1, {playbackTime:51}), op('adaptive', 2, {playbackTime:393})]])));
  assert.deepEqual(clockReading(plain, {t:100, previous:630}), {total:444, at:100, tag:null});
  assert.deepEqual(clockReading(plain, {setup:'s1'}), {total:444, at:null, tag:null});
  // A setup's time keeps its tool changes, as the clock lays them out.
  const j = job(2, [[op('face', 1, {timeBreakdown:{toolChange:8}}), op('adaptive', 2, {timeBreakdown:{toolChange:8}})]]);
  const sim = {timeline:{ops:[{id:'face', t0:0, t1:51}, {id:'adaptive', t0:51, t1:444}], total:444}};
  const changes = Timeline.fromDocument(docOf(j), new Map([['s1', sim]]));
  assert.equal(changes.total, 460);
  assert.deepEqual(clockReading(changes, {setup:'s1'}), {total:460, at:null, tag:null});
});

test('the view names the toolpath whose path it shows', () => {
  const name = '3 · Parallel';
  assert.deepEqual(liveWords({name, step:'calc', hasPath:true}), {tone:'busy', name, state:'Previous path · calculating'});
  assert.equal(liveWords({name, step:'queued', hasPath:false}).state, 'waiting');
  assert.equal(liveWords({name, step:'sending', hasPath:true}).state, 'Previous path · waiting');
  assert.equal(liveWords({name, step:'simulating', hasPath:true}).state, 'New path · simulating');
  // Refused: what is drawn is another toolpath's, and that one is named.
  const refused = liveWords({name, status:'refused', reason:'21.95 mm of stock above the floor', shown:'1 · Face'});
  assert.deepEqual(refused, {tone:'warn', name, state:'No toolpath', reason:'21.95 mm of stock above the floor', shown:'1 · Face'});
  for (const status of ['noTool', 'blocked', 'unavailable', 'uncertain']) assert.equal(liveWords({name, status}).state, 'No toolpath');
  assert.equal(liveWords({name, status:'skipped', shown:null}).state, 'No cuts');
  assert.equal(liveWords({name, status:'generated'}), null);
});

test('selections compare as values: order-free, empty is none, a chain keeps its direction', () => {
  // Two toolpaths that each say "1 face" on different pockets differ.
  assert.notEqual(selectionKey({faces:[11]}), selectionKey({faces:[12]}));
  assert.equal(selectionKey({faces:[1, 2], features:['p']}), selectionKey({features:['p'], faces:[2, 1]}));
  assert.equal(selectionKey({faces:[]}), selectionKey(null));
  assert.equal(selectionKey({}), selectionKey(undefined));
  assert.notEqual(selectionKey({chains:[{edges:[1, 2]}]}), selectionKey({chains:[{edges:[2, 1]}]}));
  assert.equal(selectionKey({chains:[{edges:[1]}, {edges:[2]}]}), selectionKey({chains:[{edges:[2]}, {edges:[1]}]}));
});

test('a face or edge named for its list is the same as its number, across host snapshots', () => {
  assert.equal(selectionKey({faces:['face-46']}), selectionKey({faces:[46]}));
  assert.equal(selectionKey({faces:['face-46', 47], edges:['edge-3']}), selectionKey({edges:[3], faces:[47, 46]}));
  assert.equal(selectionKey({faces:['face-46', 46]}), selectionKey({faces:[46]}));
  assert.notEqual(selectionKey({faces:['face-46']}), selectionKey({faces:[47]}));
  // Only the list's own name: a feature id stays itself, as do other strings.
  assert.notEqual(selectionKey({features:['hole-4']}), selectionKey({features:[4]}));
  assert.notEqual(selectionKey({faces:['edge-46']}), selectionKey({faces:[46]}));
  assert.notEqual(selectionKey({faces:['face-46a']}), selectionKey({faces:[46]}));
  assert.deepEqual(plainTargets({faces:['face-1', 2], features:['pocket-3'], chains:[{edges:[5, 4]}]}),
    {faces:[1, 2], features:['pocket-3'], chains:[{edges:[5, 4]}]});
  // The same pocket in two snapshots is no selection change.
  const before = job(5, [[op('adaptive', 1, {targets:{faces:['face-46']}})]]);
  const after = job(6, [[op('adaptive', 1, {targets:{faces:[46]}})]]);
  assert.equal(consequences(before, after).ops.size, 0);
});

test('a reorder that stops a toolpath cutting says so, and gives the job time no delta', () => {
  // Drag Parallel before Adaptive: Adaptive is skipped, the clock falls.
  const before = job(5, [[op('face', 1, {time:51}), op('adaptive', 2, {time:393}), op('parallel', 3, {time:186})]]);
  const after = job(6, [[op('face', 1, {time:51}), op('parallel', 2, {time:374}), op('adaptive', 3, {status:'skipped', time:0, reason:'No material remaining.'})]]);
  const cq = consequences(before, after);
  assert.equal(cq.known, true);
  // Two neighbours swapped: either could have been dragged, both moved.
  assert.deepEqual(cq.ops.get('adaptive'), {moved:true, cuts:'stopped'});
  assert.deepEqual(cq.ops.get('parallel'), {moved:true, time:{before:186, after:374}});
  assert.equal(cq.ops.has('face'), false);
  assert.equal(cq.membership, true);
  assert.deepEqual(cq.total, {before:630, after:425, delta:null, partialBefore:false, partialAfter:false});
  // Who left the program comes first; the job time follows without a delta.
  assert.deepEqual(summary(cq, nameOf(after)), ['3 · Adaptive no cuts, not in the program', 'Job 10:30 → 7:05', 'Order changed']);
});

// The reported case: Face on T7, Adaptive and Parallel on T5, an 8 s tool
// change. Its time is in the server's time of the first T5 toolpath; the
// tree and inspector show playbackTime, the toolpath's own moves.
const t5 = (id, n, own, change, more = {}) => op(id, n, {playbackTime:own, time:own + change, ...more});

test('a reorder moves the tool change to another toolpath without moving its time', () => {
  const before = job(5, [[t5('face', 1, 23, 0), t5('adaptive', 2, 355, 8), t5('parallel', 3, 82, 0)]]);
  before.setups[0].time = 23 + 355 + 82 + 8;
  // Parallel now first on T5: the change is in its time. Each toolpath's
  // own time changes only by what it cuts.
  const after = job(6, [[t5('face', 1, 23, 0), t5('parallel', 2, 145, 8), t5('adaptive', 3, 54, 0)]]);
  after.setups[0].time = 23 + 145 + 54 + 8;
  const cq = consequences(before, after);
  assert.deepEqual(cq.ops.get('parallel'), {moved:true, time:{before:82, after:145}});
  assert.deepEqual(cq.ops.get('adaptive'), {moved:true, time:{before:355, after:54}});
  // The job keeps every tool change.
  assert.deepEqual(cq.total, {before:468, after:230, delta:-238, partialBefore:false, partialAfter:false});
  assert.deepEqual(summary(cq, nameOf(after), 'parallel'), ['2 · Parallel 1:22 → 2:25', 'Job 7:48 → 3:50 (−3:58)', 'Order changed']);
  // Cutting the same, only the tool change moving: no toolpath changed.
  const swapped = job(6, [[t5('face', 1, 23, 0), t5('parallel', 2, 82, 8), t5('adaptive', 3, 355, 0)]]);
  swapped.setups[0].time = before.setups[0].time;
  const same = consequences(before, swapped);
  assert.deepEqual([...same.ops.values()], [{moved:true}, {moved:true}]);
  assert.equal(same.total.delta, 0);
  assert.deepEqual(summary(same, nameOf(swapped)), ['Order changed']);
  // Without setup times, the job's time is the toolpaths' server times,
  // tool changes included.
  delete before.setups[0].time; delete after.setups[0].time;
  assert.deepEqual(consequences(before, after).total, {before:468, after:230, delta:-238, partialBefore:false, partialAfter:false});
});

test('an ordinary edit compares the toolpath\'s own time; a host without playbackTime its server time', () => {
  const before = job(5, [[t5('face', 1, 23, 0), t5('parallel', 2, 186, 8)]]);
  const after = job(6, [[t5('face', 1, 23, 0), t5('parallel', 2, 222, 8)]]);
  assert.deepEqual(consequences(before, after).ops.get('parallel'), {time:{before:186, after:222}});
  const plainBefore = job(5, [[op('parallel', 1, {time:194})]]), plainAfter = job(6, [[op('parallel', 1, {time:230})]]);
  assert.deepEqual(consequences(plainBefore, plainAfter).ops.get('parallel'), {time:{before:194, after:230}});
});

test('a toolpath with no toolpath makes the job time partial, never a gain', () => {
  // Replacing roughing with a finish the host refuses: the job time falls
  // only because the refused toolpath is left out.
  const before = job(5, [[op('face', 1, {time:51}), op('adaptive', 2, {time:393})]]);
  const refused = job(6, [[op('face', 1, {time:51}), op('adaptive', 2, {status:'refused', time:0, reason:'21.95 mm of stock above the floor'})]]);
  let cq = consequences(before, refused);
  assert.deepEqual(cq.ops.get('adaptive'), {cuts:'stopped', missing:true});
  assert.deepEqual(cq.total, {before:444, after:51, delta:null, partialBefore:false, partialAfter:true});
  assert.deepEqual(summary(cq, nameOf(refused)), ['2 · Adaptive no toolpath', 'Job 7:24 → 0:51 partial']);
  // A proposed toolpath the host refuses: added, no toolpath, partial.
  const proposed = job(6, [[op('face', 1, {time:51}), op('adaptive', 2, {time:393}), op('flat', 3, {status:'noTool', time:0})]]);
  cq = consequences(before, proposed);
  assert.deepEqual(cq.ops.get('flat'), {added:true, missing:true});
  assert.deepEqual(summary(cq, nameOf(proposed)), ['3 · Flat no toolpath', 'Job 7:24 → 7:24 partial']);
  // Recovering from a refusal: the earlier time was partial, so the rise
  // is no loss either.
  cq = consequences(refused, before);
  assert.deepEqual(cq.ops.get('adaptive'), {cuts:'started'});
  assert.deepEqual(summary(cq, nameOf(before)), ['2 · Adaptive now cuts', 'Job 0:51 partial → 7:24']);
  // Refused before and after, other toolpaths changing: both partial, no delta.
  const still = job(7, [[op('face', 1, {time:60}), op('adaptive', 2, {status:'refused', time:0})]]);
  cq = consequences(refused, still);
  assert.equal(cq.membership, false);
  assert.deepEqual(summary(cq, nameOf(still)), ['Job 0:51 partial → 1:00 partial']);
  // Unchanged and refused: nothing to say.
  assert.deepEqual(summary(consequences(refused, {...refused, rev:7}), nameOf(refused)), []);
});

test('a roughing selection change shows on the finish downstream, with the job delta', () => {
  // Both say "1 face"; only the roughing pocket changes. The finish grows.
  const before = job(5, [[op('adaptive', 1, {time:444, targets:{faces:[11]}}), op('parallel', 2, {time:186, targets:{faces:[11]}})]]);
  const after = job(6, [[op('adaptive', 1, {time:180, targets:{faces:[12]}}), op('parallel', 2, {time:422, targets:{faces:[11]}})]]);
  const cq = consequences(before, after);
  assert.deepEqual(cq.ops.get('adaptive'), {selection:true, time:{before:444, after:180}});
  assert.deepEqual(cq.ops.get('parallel'), {time:{before:186, after:422}});
  assert.equal(cq.membership, false);
  assert.deepEqual(cq.total, {before:630, after:602, delta:-28, partialBefore:false, partialAfter:false});
  // The toolpath being edited leads with its own time; its selection is
  // its own edit, so only others' selections are listed.
  assert.deepEqual(summary(cq, nameOf(after), 'adaptive'), ['1 · Adaptive 7:24 → 3:00', 'Job 10:30 → 10:02 (−0:28)']);
  assert.deepEqual(summary(cq, nameOf(after), 'parallel'), ['2 · Parallel 3:06 → 7:02', 'Job 10:30 → 10:02 (−0:28)', '1 · Adaptive selection changed']);
});

test('while the edit is still being planned only what is known is compared', () => {
  const before = job(5, [[op('adaptive', 1, {time:444}), op('parallel', 2, {time:186})]]);
  const after = job(6, [[op('adaptive', 1, {time:444, targets:{faces:[9]}, status:'planning'}), op('parallel', 2, {time:186})]], {planRevision:5, planning:true});
  assert.equal(settled(after), false);
  const cq = consequences(before, after);
  assert.equal(cq.known, false);
  assert.deepEqual(cq.ops.get('adaptive'), {selection:true});
  assert.deepEqual(cq.total, {before:630, after:null, delta:null, partialBefore:false, partialAfter:false});
  // No time is compared while it is planned: nothing to say yet.
  assert.deepEqual(summary(cq, nameOf(after), 'adaptive'), []);
  // A base without a settled plan gives no times at all; a selection is
  // known without a plan.
  const cqUnsettled = consequences({...before, planning:true}, after);
  assert.deepEqual(cqUnsettled.total, {before:null, after:null, delta:null, partialBefore:false, partialAfter:false});
  assert.deepEqual(summary(cqUnsettled, nameOf(after)), ['1 · Adaptive selection changed']);
});

test('switching off, removing and adding change which toolpaths cut', () => {
  const before = job(5, [[op('face', 1, {time:51}), op('contour', 2, {time:90})], [op('drill', 3, {time:30})]]);
  const off = job(6, [[op('face', 1, {time:51}), op('contour', 2, {time:0, enabled:false})], [op('drill', 3, {time:30})]]);
  let cq = consequences(before, off);
  assert.deepEqual(cq.ops.get('contour'), {cuts:'stopped'});
  assert.equal(cq.total.delta, null);
  const removed = job(6, [[op('face', 1, {time:51})], [op('drill', 2, {time:30})]]);
  cq = consequences(before, removed);
  assert.deepEqual(cq.removed.map((o) => o.id), ['contour']);
  assert.equal(cq.membership, true);
  assert.deepEqual(summary(cq, nameOf(before)), ['2 · Contour removed', 'Job 2:51 → 1:21']);
  // Dragged far: only it moved. Dragged to the end: only it moved.
  const five = ['a1', 'b2', 'c3', 'd4', 'e5'];
  const row = (ids) => job(6, [ids.map((id, k) => op(id, k + 1))]);
  const movedIn = (ids) => [...consequences(row(five), row(ids)).ops].filter(([, c]) => c.moved).map(([id]) => id);
  assert.deepEqual(movedIn(['e5', 'a1', 'b2', 'c3', 'd4']), ['e5']);
  assert.deepEqual(movedIn(['b2', 'c3', 'd4', 'e5', 'a1']), ['a1']);
  assert.deepEqual(movedIn(['a1', 'c3', 'b2', 'd4', 'e5']), ['c3', 'b2']);
  assert.deepEqual(movedIn(five), []);
  // Moving a toolpath to another setup moves it.
  const across = job(6, [[op('face', 1, {time:51})], [op('contour', 2, {time:90}), op('drill', 3, {time:30})]]);
  assert.deepEqual(consequences(before, across).ops.get('contour'), {moved:true});
  const added = job(6, [[op('face', 1, {time:51}), op('contour', 2, {time:90}), op('chamfer', 3, {time:20})], [op('drill', 4, {time:30})]]);
  cq = consequences(before, added);
  assert.deepEqual(cq.ops.get('chamfer'), {added:true});
  assert.equal(cq.total.delta, null);
  // A time within rounding is no change.
  const same = job(6, [[op('face', 1, {time:51.3}), op('contour', 2, {time:90})], [op('drill', 3, {time:30})]]);
  cq = consequences(before, same);
  assert.equal(cq.ops.size, 0);
  assert.deepEqual(summary(cq, nameOf(same)), []);
});

// ---------- the workbench's state ----------

globalThis.document = {addEventListener() {}, querySelector() {}};
globalThis.history = {replaceState() {}};
const {S, setViewport} = await import('../src/app/state.ts');
const feedback = await import('../src/app/feedback.ts');
const paths = new Map([['s1', new Set(['face', 'adaptive', 'parallel'])]]);
const viewport = {
  active:'s1', lit:[[], [], []], setups:new Map([['s1', {paths:{seconds:(id) => paths.get('s1').has(id) ? 30 : 0}}]]),
  setHighlight(faces = [], hover = [], draft = []) { this.lit = [faces, hover, draft]; },
};
setViewport(viewport);

function attachJob(j) {
  Object.assign(S, {jobId:j.jobId, job:j, doc:docOf(j), gen:null, progress:null, phase:null, ready:0, cut:null,
    planned:new Map(), pending:new Map(), preview:null, selected:null, current:null, planDone:`${j.jobId}:${j.rev}`});
  S.timeline = Timeline.fromDocument(S.doc);
}

test('the open toolpath says it shows its previous path until its new one is made', () => {
  const j = job(7, [[op('face', 1, {playbackTime:51}), op('adaptive', 2, {playbackTime:393}), op('parallel', 3, {playbackTime:186})]]);
  attachJob(j);
  S.selected = 'parallel'; S.current = 'face';
  assert.equal(feedback.liveStatus(), null);
  // Edited: sent but its plan not started.
  S.job = {...j, rev:8, planning:true};
  assert.equal(feedback.liveStatus().state, 'Previous path · waiting');
  // A value typed and not yet sent.
  S.job = j; S.pending.set('parallel:angle', {value:45});
  assert.equal(feedback.liveStatus().state, 'Previous path · waiting');
  S.pending.clear();
  // Being made: the planner is on it.
  S.job = {...j, rev:8, planning:true};
  S.gen = {rev:8, paths:new Map([['face', {}]]), prints:new Map(), placed:new Set(), guess:new Map(), scale:new Map()};
  S.progress = {rev:8, pass:0, done:new Set(['face', 'adaptive']), current:'parallel', index:2, total:3};
  assert.deepEqual(feedback.liveStatus(), {tone:'busy', name:'3 · Parallel', state:'Previous path · calculating'});
  // A new toolpath with no path yet says only where it is.
  paths.get('s1').delete('parallel');
  assert.equal(feedback.liveStatus().state, 'calculating');
  paths.get('s1').add('parallel');
  // Made, not yet simulated.
  S.gen.paths.set('parallel', {result:{}});
  S.gen.prints.set('parallel', 'new');
  assert.equal(feedback.liveStatus().state, 'Provisional path · simulating');
  // Matching geometry does not publish the operation or its warnings.
  S.cut = {prints:new Map([['parallel', 'new']])};
  assert.equal(feedback.liveStatus().state, 'Provisional path');
  // Refused in the plan being made: said at once, with whose path shows.
  S.gen.paths.set('parallel', {result:{refused:true, refusal:{title:'1.56 mm engagement over 1.50 mm'}}});
  assert.deepEqual(feedback.liveStatus(), {tone:'warn', name:'3 · Parallel', state:'Provisional · no toolpath', reason:'1.56 mm engagement over 1.50 mm', shown:'1 · Face'});
  // Settled and skipped: no cuts, and the playhead's toolpath named.
  const skipped = job(8, [[op('face', 1, {playbackTime:51}), op('adaptive', 2, {playbackTime:393}), op('parallel', 3, {status:'skipped', reason:'No material remaining.'})]]);
  attachJob(skipped);
  S.selected = 'parallel'; S.current = 'adaptive';
  assert.deepEqual(feedback.liveStatus(), {tone:'', name:'3 · Parallel', state:'No cuts', reason:'No material remaining.', shown:'2 · Adaptive'});
});

test('a newer phase supersedes both the displayed path and its field warnings before generation starts', () => {
  const face = op('face', 1, {params:{stepover:{warning:'Flank contact exceeds the limit'}}});
  const j = job(10, [[face]]);
  attachJob(j);
  S.selected = face.id;
  const warning = () => feedback.planWarning(face.params.stepover.warning);
  assert.equal(warning(), 'Flank contact exceeds the limit');
  S.phase = {rev:11, phase:'planning', pct:0};
  assert.equal(warning(), 'Previous plan · Flank contact exceeds the limit');
  assert.equal(feedback.liveStatus().state, 'Previous path · waiting');
  S.job = {...j, rev:11, planning:true};
  assert.equal(warning(), 'Previous plan · Flank contact exceeds the limit');
  S.job = {...j, rev:11, planRevision:11};
  assert.equal(warning(), 'Flank contact exceeds the limit');
  assert.equal(feedback.liveStatus().state, 'Previous path · loading');
  S.planDone = 'j:11';
  assert.equal(feedback.liveStatus(), null);
});

test('a closed inspector still identifies the path at the playhead while a new revision loads', () => {
  const j = job(7, [[op('face', 1, {playbackTime:42})]], {jobId:'load'});
  attachJob(j);
  S.current = 'face';
  assert.equal(feedback.clockState(null, 3).at, 3);
  S.ready = 8;
  assert.equal(feedback.liveStatus().state, 'Previous path · loading');
  assert.equal(feedback.previousTimes(), true);
  S.job = {...j, rev:8, planRevision:7}; // The server reused plan 7.
  S.planKey = 'load:8';
  assert.equal(feedback.liveStatus().state, 'Previous path · loading');
  assert.deepEqual(feedback.clockState(null, 3), {total:42, at:null, tag:'previous'});
  S.planDone = 'load:8';
  assert.equal(feedback.liveStatus(), null);
  assert.equal(feedback.clockState(null, 3).at, 3);
});

test('while an edit is planned the clock keeps the settled time before it, never a mixed one', () => {
  // The reported sequence: 10:30 settled, only the last toolpath edited.
  const j = job(7, [[op('face', 1, {playbackTime:42}), op('adaptive', 2, {playbackTime:402}), op('parallel', 3, {playbackTime:186})]], {jobId:'m', verification:{current:true, pct:100}});
  attachJob(j);
  const sim = (rev, partial = false) => ({rev, timeline:{ops:[{id:'face', t0:0, t1:42}, {id:'adaptive', t0:42, t1:444}, {id:'parallel', t0:444, t1:630}], total:630, ...(partial ? {partial} : {})}});
  S.timeline = Timeline.fromDocument(S.doc, new Map([['s1', sim(7)]]));
  assert.deepEqual(feedback.clockState(null, 444), {total:630, at:444, tag:null});
  S.job = {...j, verification:{current:true, pct:40}};
  assert.equal(feedback.clockState().tag, 'checking');
  // Sent, not yet planned.
  S.job = {...j, rev:8, planning:true, planRevision:7};
  assert.deepEqual(feedback.clockState(null, 444), {total:630, at:null, tag:'previous'});
  // Being made: Face and Adaptive made, Parallel waiting at its old length.
  S.gen = {rev:8, paths:new Map([['face', {}], ['adaptive', {}]]), prints:new Map(), placed:new Set(), guess:new Map(), scale:new Map()};
  S.timeline = regen();
  assert.deepEqual(feedback.clockState(null, 444), {total:630, at:null, tag:'previous'});
  assert.deepEqual(feedback.clockState('s1'), {total:630, at:null, tag:'previous'});
  // Published, its simulation loading: an earlier simulation is no
  // settled clock of this revision.
  S.gen = null;
  S.job = {...j, rev:8, verification:{current:true, pct:100}};
  S.planDone = 'm:8';
  S.timeline = Timeline.fromDocument(S.doc, new Map([['s1', sim(7)]]));
  assert.equal(feedback.clockState(null, 10).tag, 'previous');
  S.timeline = Timeline.fromDocument(S.doc, new Map([['s1', sim(8, true)]]));
  assert.equal(feedback.clockState(null, 10).tag, 'previous');
  // Settled: the new time, the playhead over it.
  const settledSim = {rev:8, timeline:{ops:[{id:'face', t0:0, t1:42}, {id:'adaptive', t0:42, t1:444}, {id:'parallel', t0:444, t1:654}], total:654}};
  S.timeline = Timeline.fromDocument(S.doc, new Map([['s1', settledSim]]));
  assert.deepEqual(feedback.clockState(null, 500), {total:654, at:500, tag:null});
  // A plan that failed leaves the settled one before on the clock.
  S.job = {...j, rev:9, planRevision:8, planError:{message:'Planning failed', op:'adaptive'}};
  assert.deepEqual(feedback.clockState(null, 500), {total:654, at:null, tag:'previous'});
  // An edit preview reads the job it started from until it has its own.
  S.preview = {baseId:'m', baseRev:8, jobId:'m-preview'};
  S.jobId = 'm-preview';
  S.job = {...j, jobId:'m-preview', rev:1, planning:true, planRevision:null};
  assert.deepEqual(feedback.clockState(null, 500), {total:654, at:null, tag:'previous'});
  // Another job never reads this one's time: with none settled before, the
  // toolpaths made so far.
  attachJob({...j, jobId:'other', rev:1, planning:true, planRevision:null});
  S.gen = {rev:1, paths:new Map([['face', {}]]), prints:new Map(), placed:new Set(), guess:new Map(), scale:new Map()};
  S.timeline = Timeline.fromDocument(S.doc, new Map(), {preview:{pending:new Set(['adaptive', 'parallel']), seconds:() => 42, guess:() => 20}});
  assert.deepEqual(feedback.clockState(null, 30), {total:42, at:30, tag:'so far'});
  assert.deepEqual(feedback.clockState(null, 50), {total:42, at:null, tag:'so far'});
});

test('a refused replacement: the clock says partial, the view names whose path shows, no name twice', () => {
  // The reported case: Adaptive replaced by a Flat finish the host refuses.
  // Only Face stock cuts: 0:31 is not the program's time.
  const base = job(5, [[op('face', 1, {playbackTime:23, time:31}), op('adaptive', 2, {playbackTime:355, time:363, name:'Adaptive Roughing'})]], {jobId:'f'});
  const now = job(6, [[op('face', 1, {playbackTime:23, time:31}), op('flat', 2, {status:'refused', playbackTime:null, time:0, name:'Flat finish', reason:'Too much stock for finishing'})]], {jobId:'f-preview'});
  attachJob(now);
  S.timeline = Timeline.fromDocument(S.doc);
  S.preview = {baseId:'f', baseRev:5, jobId:'f-preview', baseJob:base};
  S.selected = 'flat'; S.current = 'face';
  assert.deepEqual(feedback.clockState(null, 23), {total:23, at:23, tag:'partial'});
  assert.deepEqual(feedback.liveStatus(), {tone:'warn', name:'2 · Flat finish', state:'No toolpath', reason:'Too much stock for finishing', shown:'1 · Face'});
  // The open toolpath's "no toolpath" is said once, by the view; the rest
  // of the consequence is whole.
  assert.deepEqual(feedback.consequenceWords(), {kind:'preview', words:['2 · Adaptive Roughing removed', 'Job 6:34 → 0:31 partial']});
  // Opening another toolpath, the refusal is said in the consequences.
  S.selected = 'face';
  assert.deepEqual(feedback.consequenceWords().words, ['2 · Flat finish no toolpath', '2 · Adaptive Roughing removed', 'Job 6:34 → 0:31 partial']);
  // Recovered: the program is whole, no tag.
  const whole = job(7, [[op('face', 1, {playbackTime:23, time:31}), op('flat', 2, {playbackTime:120, time:128, name:'Flat finish'})]], {jobId:'f-preview', verification:{current:true, pct:100}});
  attachJob(whole);
  assert.deepEqual(feedback.clockState(null, 23), {total:143, at:23, tag:null});
  S.preview = null;
});

test('a toolpath said beside the summary is left out of it, but still moved', () => {
  const before = job(5, [[op('face', 1, {time:51}), op('adaptive', 2, {time:393}), op('parallel', 3, {time:186})]]);
  const after = job(6, [[op('face', 1, {time:51}), op('parallel', 2, {time:374}), op('adaptive', 3, {status:'refused', time:0})]]);
  const cq = consequences(before, after);
  assert.deepEqual(summary(cq, nameOf(after), 'adaptive', 2, new Set(['adaptive'])), ['Job 10:30 → 7:05 partial', 'Order changed']);
  assert.deepEqual(summary(cq, nameOf(after), 'adaptive'), ['3 · Adaptive no toolpath', 'Job 10:30 → 7:05 partial', 'Order changed']);
});

test('pointing at a toolpath lights its selection, then gives back what was lit', () => {
  // Adaptive's face as the host names it in some snapshots.
  const j = job(7, [[op('face', 1, {targets:{}}), op('adaptive', 2, {targets:{faces:['face-11']}}), op('parallel', 3, {targets:{features:['pocket']}})], [op('drill', 4, {targets:{faces:[40]}})]]);
  attachJob(j);
  S.features = new Map([['s1', [{id:'pocket', faces:[12, 13]}]]]);
  viewport.setHighlight([5], [6]);
  const before = viewport.lit;
  feedback.lightOp('adaptive');
  assert.deepEqual(viewport.lit[0], [11]);
  // Another, on a different pocket, though both say one region.
  feedback.lightOp('parallel');
  assert.deepEqual(viewport.lit[0], [12, 13]);
  feedback.lightOp(null);
  assert.deepEqual(viewport.lit, before);
  // Nothing explicit, or not in the setup in view: nothing lights.
  feedback.lightOp('face');
  feedback.lightOp('drill');
  assert.deepEqual(viewport.lit, before);
  // What another lit meanwhile is not undone.
  feedback.lightOp('adaptive');
  viewport.setHighlight([99]);
  const theirs = viewport.lit;
  feedback.lightOp(null);
  assert.equal(viewport.lit, theirs);
});

test('a reorder is compared until the job changes again; a preview against its base', async () => {
  const before = job(5, [[op('face', 1, {time:51}), op('adaptive', 2, {time:393}), op('parallel', 3, {time:186})]]);
  attachJob(before);
  let answer;
  feedback.noteReorder(new Promise((resolve) => { answer = resolve; }));
  assert.equal(feedback.baseline(), null);
  const after = job(6, [[op('face', 1, {time:51}), op('parallel', 2, {time:374}), op('adaptive', 3, {status:'skipped', time:0})]]);
  S.job = after; S.doc = docOf(after);
  answer({job:after});
  await new Promise(setImmediate);
  assert.equal(feedback.baseline().kind, 'reorder');
  assert.deepEqual(feedback.opConsequence('adaptive'), {moved:true, cuts:'stopped'});
  assert.deepEqual(feedback.consequenceWords(), {kind:'reorder', words:['3 · Adaptive no cuts, not in the program', 'Job 10:30 → 7:05', 'Order changed']});
  // Undo, or any further edit, is a new revision: the comparison ends.
  S.job = {...before, rev:7};
  assert.equal(feedback.baseline(), null);
  assert.equal(feedback.consequenceWords(), null);
  // Put away.
  S.job = after;
  feedback.noteReorder(Promise.resolve({job:after}));
  await new Promise(setImmediate);
  assert.equal(feedback.baseline().kind, 'reorder');
  feedback.dismissConsequences();
  assert.equal(feedback.baseline(), null);
  // A failed reorder compares nothing.
  feedback.noteReorder(Promise.resolve(undefined));
  await new Promise(setImmediate);
  assert.equal(feedback.baseline(), null);
  // In a preview the base is the job it started from, whatever else ran.
  S.preview = {baseId:'j', baseRev:5, jobId:'p', baseJob:before};
  feedback.noteReorder(Promise.resolve({job:after}));
  await new Promise(setImmediate);
  assert.equal(feedback.baseline().kind, 'preview');
  assert.deepEqual(feedback.opConsequence('parallel'), {moved:true, time:{before:186, after:374}});
  S.preview = null;
  assert.equal(feedback.baseline(), null);
});
