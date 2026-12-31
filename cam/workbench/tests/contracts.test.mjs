// Contracts: the document, job clock, status and proposals read only what
// the manifest and the snapshot carry.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { Manifest } from '../contracts/manifest.js';
import { buildDocument, findEntity } from '../contracts/document.js';
import { Timeline } from '../contracts/timeline.js';
import { clearanceGroups, collisions, hasPlan, issues, pill, rechecking, restAt, restOn, stopBetween, stopId } from '../contracts/status.js';
import { featureTargets, selectionKinds, machinedBy } from '../contracts/features.js';
import { clock, rotaryDirection, rotaryIndexLabel, template } from '../src/lib/format.ts';

const root = fileURLToPath(new URL('..', import.meta.url));

const manifest = new Manifest({
  commands:[{id:'c1', methods:[{kind:'k1'}, {kind:'k2'}, {kind:'k3', available:false}]}],
  toolpathKinds: [
    {id:'k1', name:'Spiral', schema:{targets:{featureKinds:['f1']}, fields:[{key:'a', tier:'essential'}, {key:'b', tier:'hidden'}]}},
    {id:'k2', name:'Contour', schema:{fields:[]}},
    {id:'k3', name:'Wrapped', available:false, reason:'Needs a rotary axis.'},
    {id:'k4', name:'Inspector-only cut', schema:{targets:{featureKinds:['f1']}}},
  ],
  featureKinds: [
    {id:'f1', label:'Bore', dimensions:'Ø{dia} · {depth} deep', address:'features', generic:false},
    {id:'f2', label:'Flat', dimensions:'', address:'faces', generic:true},
    {id:'f3', label:'Corner', dimensions:'', address:'edges', generic:true},
  ],
  entityKinds: {
    stock: {label:'Stock', summary:'{size.0} × {size.1} mm · {material}', fields:[
      {key:'material', read:'material', library:'materials'},
    ]},
    machine: {label:'Machine', summary:'{profile}', fields:[{key:'profile', read:'machine.profileId', choices:[{value:'m1', label:'Mill one'}]}]},
    fixture: {label:'Fixture', summary:'{kind}', fields:[{key:'kind', read:'workholding.value', choices:[{value:'vise', label:'Vise'}]}]},
    setup: {label:'Setup', fields:[]},
  },
  libraries: {materials:[{id:'al', name:'Aluminium 6061'}]},
});

function job(extra = {}) {
  return {
    rev: 4, planRevision: 4, planning: false, programEmpty: false,
    settings: {material:'al', machine:{profileId:'m1'}},
    setups: [
      {id:'s1', name:'Top', stockSize:[50, 40, 20], workholding:{value:'vise'}, playbackTime:30, ops:[
        {id:'a', kind:'k1', name:'Spiral', playbackTime:10, targets:{features:['h1']}},
        {id:'b', kind:'k2', name:'Contour', enabled:false, playbackTime:5, targets:{faces:[7]}},
        {id:'c', kind:'k2', name:'Contour', playbackTime:20, targets:{faces:[3]}},
      ]},
      {id:'s2', name:'Bottom', workholding:{value:'vise'}, ops:[
        {id:'d', kind:'k2', name:'Contour', playbackTime:6, refusal:{title:'Tool too long'}},
      ]},
    ],
    readiness: {state:'ready', blockers:[], notes:[]},
    verification: {pct:100, current:true},
    ...extra,
  };
}

test('format helpers', () => {
  assert.equal(clock(65), '1:05');
  assert.equal(clock(3725), '1:02:05');
  assert.equal(template('Ø{dia} · {depth} deep', {dia:6}), 'Ø6');
  assert.equal(template('{a.0} × {a.1}', {a:[1.25, 2]}), '1.3 × 2');
});

test('manifest hides hidden fields and explains unavailable kinds', () => {
  assert.deepEqual(manifest.fields('k1').map((f) => f.key), ['a']);
  assert.equal(manifest.availability('k3').available, false);
  assert.match(manifest.availability('k3').why, /rotary/);
  assert.equal(manifest.availability('nope').available, false);
  assert.equal(manifest.feature('unknown_kind').label, 'Unknown kind');
});

test('document builds entities with labelled summaries', () => {
  const doc = buildDocument(manifest, job());
  assert.equal(doc.stock.summary, '50 × 40 mm · Aluminium 6061');
  assert.equal(doc.machine.summary, 'Mill one');
  assert.equal(doc.setups.length, 2);
  assert.equal(doc.setups[0].fixture.summary, 'Vise');
  assert.equal(doc.opSetup.get('d'), 's2');
  assert.equal(findEntity(doc, 'fixture:s2'), doc.setups[1].fixture);
  assert.equal(findEntity(doc, 'stock'), doc.stock);
});

test('job clock lays setups end to end and skips switched-off ops', () => {
  const clock = Timeline.fromDocument(buildDocument(manifest, job()));
  assert.deepEqual(clock.spans.map((s) => [s.op, s.t0, s.t1]), [['a', 0, 10], ['c', 10, 30], ['d', 30, 36]]);
  assert.equal(clock.total, 36);
  assert.equal(clock.at(31).setup, 's2');
  assert.equal(clock.at(31).local, 1);
  assert.equal(clock.index(-5), 0);
  assert.equal(clock.stillToGo(0), null);
});

test('job clock prefers simulation timing and measures removal', () => {
  const sims = new Map([['s1', {timeline:{total:40, ops:[{id:'a', t0:0, t1:15}, {id:'c', t0:15, t1:40}]}}]]);
  const clock = Timeline.fromDocument(buildDocument(manifest, job()), sims);
  assert.equal(clock.total, 46);
  const volume = (amounts, left) => ({removedBetween: (iv) => iv.map((_, k) => amounts[k]), remaining: () => left});
  clock.measure(new Map([['s1', volume([300, 100], 50)], ['s2', volume([100], 10)]]));
  assert.equal(clock.measured, true);
  assert.equal(clock.toRemove, 500);
  assert.equal(clock.stillToGo(0), 1);
  assert.equal(clock.stillToGo(40), 0.2);
  assert.equal(clock.stillToGo(46), 0);
});

test('job clock waits through tool changes so its total is the machine time', () => {
  const changes = job();
  changes.setups[0].time = 46;
  changes.setups[0].ops[0].timeBreakdown = {toolChange:8};
  changes.setups[0].ops[2].timeBreakdown = {toolChange:8};
  const doc = buildDocument(manifest, changes);
  assert.equal(doc.setups[0].time, 46, 'the server time, tool changes included');
  const sims = new Map([['s1', {timeline:{total:30, ops:[{id:'a', t0:0, t1:10}, {id:'c', t0:10, t1:30}]}}]]);
  for (const clock of [Timeline.fromDocument(doc), Timeline.fromDocument(doc, sims)]) {
    assert.deepEqual(clock.spans.map((s) => [s.op, s.t0, s.t1]), [['a', 8, 18], ['c', 26, 46], ['d', 46, 52]]);
    assert.equal(clock.setups[0].t1 - clock.setups[0].t0, doc.setups[0].time);
    // Waiting for the first tool, then cutting, then waiting for the next.
    assert.equal(clock.at(4).local, 0);
    assert.equal(clock.at(12).local, 4);
    assert.equal(clock.at(22).local, 10);
    assert.equal(clock.at(30).local, 14);
    assert.equal(clock.at(47).local, 1);
  }
});

test('replay dangers sit on the job clock; warnings, accepted ones and stock left stay off', () => {
  const changes = job();
  changes.setups[0].ops[2].timeBreakdown = {toolChange:8};
  const problems = [
    {id:42, kind:'gouge', severity:'error', t:12, op:'c', xyz:[1, 2, 3], text:'Cutter removes material inside the part'},
    {kind:'collision', severity:'error', t:4, op:'a', text:'Holder contacts remaining stock'},
    {kind:'rapid_into_stock', severity:'error', t:30, op:'c', text:'Cutter contacts stock during a rapid'},
    {kind:'gouge', severity:'warning', t:5, op:'a', text:'Apparent gouge is within the STEP mesh deflection'},
    {kind:'gouge', severity:'error', t:6, op:'a', accepted:true, text:'Accepted'},
    {kind:'left', severity:'note', t:7, op:'a', text:'Stock left'},
    {kind:'limit', severity:'error', t:0, text:'Over travel'},
  ];
  const sims = new Map([['s1', {timeline:{total:30, problems, ops:[{id:'a', t0:0, t1:10}, {id:'c', t0:10, t1:30}]}}]]);
  const clock = Timeline.fromDocument(buildDocument(manifest, changes), sims);
  const dangers = clock.dangers();
  assert.deepEqual(dangers.map((d) => [d.kind, d.op, d.t]), [['collision', 'a', 4], ['gouge', 'c', 20], ['rapid_into_stock', 'c', 38]]);
  assert.equal(dangers[1].problem, 42);
  assert.deepEqual(dangers[1].at, {xyz:[1, 2, 3]});
  assert.equal(new Set(dangers.map((d) => d.key)).size, 3);
  assert.equal(Timeline.fromDocument(buildDocument(manifest, job())).dangers().length, 0, 'no replay, no dangers');
});

test('playing on from a replay danger passes it however often the clock is made again, to the job end', () => {
  const problems = [
    {id:1, kind:'gouge', severity:'error', t:12, op:'c', text:'gouge'},
    {id:2, kind:'collision', severity:'error', t:12, op:'c', text:'shank'},
    // Just past the last toolpath's end: on the clock at the job's end.
    {id:3, kind:'rapid_into_stock', severity:'error', t:30 + 5e-10, op:'c', text:'rapid'},
  ];
  const clockOf = (rev, changes = job()) => Timeline.fromDocument(buildDocument(manifest, changes),
    new Map([['s1', {rev, timeline:{total:30, problems:problems.map((p) => ({...p})), ops:[{id:'a', t0:0, t1:10}, {id:'c', t0:10, t1:30}]}}]]), {only:'s1'});
  // Every frame a fresh document and clock, as a snapshot or replay brings them.
  const play = (from, rest, rev = 4) => {
    const seen = [];
    let t = from;
    for (let frame = 0; frame < 20; frame++) {
      const clock = clockOf(rev);
      const step = clock.step(t, 7, 1, clock.dangers(), rest);
      if (step.stop) { seen.push(step.stop.text); t = step.stop.t; rest = restAt(rest, step.stop); continue; }
      if (step.t !== t) rest = null;
      t = step.t;
      if (!step.playing) return {seen, t, rest, clock};
    }
    assert.fail(`playback never ended: ${seen}`);
  };
  const end = play(0, null);
  assert.deepEqual(end.seen, ['gouge', 'shank', 'rapid']);
  assert.equal(end.t, end.clock.total, 'the last danger is at the job end, and playback reaches it');
  assert.equal(stopBetween(end.clock.dangers(), end.t, end.clock.total, end.rest), null, 'Play at the end starts over');
  // Paused on the gouge, a tool change laid out before its toolpath moves it.
  const first = clockOf(4).dangers()[0];
  const changed = job();
  changed.setups[0].ops[2].timeBreakdown = {toolChange:8};
  const moved = clockOf(4, changed).dangers();
  const rest = restOn(moved, restAt(null, first));
  assert.equal(rest.t, 20);
  assert.equal(stopBetween(moved, rest.t, 21, rest).text, 'shank');
  // The same findings from a new replay are stopped at again.
  assert.equal(restOn(clockOf(5).dangers(), restAt(null, first)), null);
  assert.deepEqual(play(12, restAt(null, first), 5).seen, ['gouge', 'shank', 'rapid']);
  // A finding at the shown one's index, changed by the check, is stopped at.
  problems[0] = {...problems[0], id:9, text:'gouge, checked again'};
  assert.deepEqual(play(12, restAt(null, first)).seen, ['gouge, checked again', 'shank', 'rapid']);
});

test('a simulation of the toolpaths made so far leads its setup, the rest follow behind the fence', () => {
  const doc = buildDocument(manifest, job());
  const sims = new Map([['s1', {timeline:{total:12, partial:true, ops:[{id:'a', t0:0, t1:12}]}}]]);
  const preview = {pending:new Set(['c', 'd']), seconds:() => 0, guess:(op) => op.playbackTime};
  const clock = Timeline.fromDocument(doc, sims, {preview});
  assert.deepEqual(clock.spans.map((s) => [s.op, s.t0, s.t1, Boolean(s.pending)]),
    [['a', 0, 12, false], ['c', 12, 32, true], ['d', 32, 38, true]]);
  assert.equal(clock.fence, 12);
  assert.equal(clock.at(6).local, 6);
  // Without a plan being made the simulation is the whole setup.
  const whole = Timeline.fromDocument(doc, sims);
  assert.deepEqual(whole.spans.map((s) => s.op), ['a', 'd']);
});

test('status pill shows the worst open issue without gating on verification', () => {
  assert.equal(pill(job()).text, 'Ready to post');
  assert.equal(pill(job({planRevision:3, readiness:{blockers:[]}})).tone, 'busy');  // a server without readiness.state
  const blocked = job({readiness:{state:'blocked', blockers:[{text:'Stock too small', target:{entity:'stock'}}, {text:'x'}]}});
  assert.equal(pill(blocked).text, '2 to fix before posting');
  // The loaded issues list groups blockers; the pill counts as it does.
  assert.equal(pill(blocked, {blocking:[{title:'The cutter could not be confirmed clear'}]}).text, 'The cutter could not be confirmed clear');
  assert.equal(pill(job({verification:{error:'boom'}})).retry, true);
  assert.equal(rechecking(job({verification:{pct:40, current:false}})), true);
  assert.equal(rechecking(job()), false);
  assert.deepEqual(issues(job()).map((i) => i.target), [{op:'d'}]);
});

test('repeated clearance rows preserve stops and never merge distinct causes with the same words', () => {
  const at = (t, cause) => ({text:'Check clearance', t, findingEvidence:{id:'at-'+t, code:cause}});
  const errors = [at(1,'stock'),at(2,'stock'),at(3,'part'),at(4,'stock')];
  assert.deepEqual(clearanceGroups(errors).map(g => g.indices), [[0,1],[2],[3]]);
  assert.deepEqual(errors.map(row => row.t), [1,2,3,4]);
});

test('collisions land on the job clock and playback stops at the first one it reaches', () => {
  const doc = {ops:new Map([
    ['a', {id:'a', errors:[{text:'A rapid move would touch stock', t:4, at:{frame:'setup', xyz:[1, 2, 3]}}, {text:'Later', t:99}]}],
    ['b', {id:'b', enabled:false, errors:[{text:'Off', t:1}]}],
    ['c', {id:'c', errors:[{text:'No time'}]}],
  ]), opSetup:new Map([['a', 's1'], ['b', 's1'], ['c', 's2']])};
  const clock = {span:(id) => ({a:{t0:10, t1:20}, c:{t0:30, t1:40}})[id]};
  const list = collisions(doc, clock);
  assert.deepEqual(list.map((c) => [c.op, c.index, c.t, c.setup]), [['a', 0, 14, 's1'], ['a', 1, 20, 's1'], ['c', 0, null, 's2']]);
  assert.equal(stopBetween(list, 12, 15).index, 0);
  assert.equal(stopBetween(list, 14, 15, restAt(null, list[0])), null, 'resuming from a stop goes on past it');
  assert.equal(stopBetween(list, 0, 13), null);
  const coincident = [{key:'x', t:0}, {key:'y', t:0}, {key:'z', t:1}];
  let rest = null;
  for (const want of [0, 1, 2]) {
    const stop = stopBetween(coincident, rest?.t ?? 0, 2, rest);
    assert.equal(stop, coincident[want]);
    rest = restAt(rest, stop);
  }
  assert.equal(stopBetween(coincident, 1, 2, rest), null);
  const job = {setups:[{id:'s1', ops:[{id:'a', name:'Rough', errors:[{text:'Hit', at:{xyz:[1, 2, 3]}}]}]}]};
  assert.deepEqual(issues(job).map((i) => [i.severity, i.text, i.at.setup]), [['blocks-post', 'Rough: Hit', 's1']]);
});

// A danger is the same finding when all it says but its job-clock time is
// the same: a list made again of copies, or laid out at another time, holds
// it; a new plan, another finding at its key, or a moved finding does not.
test('a shown danger stays passed when its list is made again, and nothing else does', () => {
  const a = {key:'a', t:6};
  assert.equal(stopBetween([{...a}], 6, 6.1, restAt(null, a)), null, 'a copy of the shown stop is passed');
  assert.equal(stopBetween([a], 6, 6.1, restAt(null, a)), null);
  const hit = {key:'r:0', rev:4, op:'r', index:0, t:6, local:2, at:null, text:'Holder hits clamp'};
  const rest = restAt(null, hit);
  assert.equal(stopBetween([{...hit, t:9.5}], 9.5, 10, restOn([{...hit, t:9.5}], rest)), null, 'laid out later, still passed');
  for (const [why, other] of [
    ['another finding at a reused key', {...hit, text:'Shank hits stock'}],
    ['the same words from a new plan', {...hit, rev:5}],
    ['the finding moved along its toolpath', {...hit, local:2.5}],
  ]) {
    assert.notEqual(stopId(other), stopId(hit), why);
    assert.equal(stopBetween([other], 6, 6.1, rest), other, why);
    assert.equal(restOn([other], rest), null, why);
  }
  // Resting elsewhere, the shown stop is a stop again.
  assert.equal(stopBetween([{...hit}], 5, 6.1, rest).key, 'r:0');
  // The playhead never goes back for a stop just behind it, and never
  // passes one just after it: no window.
  const close = {...hit, key:'r:1', index:1, local:2 + 1e-12, t:6 + 1e-12};
  assert.equal(stopBetween([{...hit}, close], 6, 6.1, rest), close);
  assert.equal(stopBetween([{...hit, t:6 - 1e-12}], 6, 6.1, null), null);
});

test('stops at one time play in order, and one new or changed there is never passed', () => {
  const at = (key, text = key) => ({key, t:3, text});
  const [x, y, z] = [at('x'), at('y'), at('z')];
  let rest = restAt(restAt(null, x), y);
  // Made again: x and y shown, z next.
  assert.equal(stopBetween([at('x'), at('y'), at('z')], 3, 4, rest).key, 'z');
  // A new finding sorted ahead of those shown, and x changed: both stop, in order.
  const fresh = [at('w'), at('x', 'moved'), at('y'), at('z')];
  const seen = [];
  for (let stop; (stop = stopBetween(fresh, 3, 4, rest));) { seen.push(stop.text); rest = restAt(rest, stop); }
  assert.deepEqual(seen, ['w', 'moved', 'z']);
  assert.equal(z.t, rest.t);
});

test('a rest moves with its newest shown stop when the clock is laid out again', () => {
  const x = {key:'x', t:0.1 + 0.2}, y = {key:'y', t:0.1 + 0.2};
  const rest = restAt(restAt(null, x), y);
  // Laid out again with float rounding: the rest takes the stops' new time.
  const again = [{key:'x', t:0.3}, {key:'y', t:0.3}, {key:'z', t:0.3}];
  const kept = restOn(again, rest);
  assert.equal(kept.t, 0.3);
  assert.equal(stopBetween(again, kept.t, 1, kept).key, 'z');
  // The two now apart: the rest follows y, the newest shown; x, now behind, is not stopped at again.
  const apart = [{key:'x', t:2}, {key:'y', t:5}];
  assert.deepEqual(restOn(apart, rest), {t:5, shown:new Set([stopId(y)])});
  // y gone: the rest falls back on x, which is ahead of nothing shown.
  assert.equal(restOn([{key:'x', t:2}, {key:'q', t:2}], rest).t, 2);
  assert.equal(stopBetween([{key:'x', t:2}, {key:'q', t:2}], 2, 3, restOn([{key:'x', t:2}, {key:'q', t:2}], rest)).key, 'q');
  // A stop with no time, or none of them left, keeps no rest.
  assert.equal(restOn([{key:'x', t:null}], rest), null);
  assert.equal(restOn([], rest), null);
  assert.equal(restOn(again, null), null);
});

test('status pill words the server readiness state and adds no rules of its own', () => {
  const at = (readiness, extra) => pill(job({readiness, planRevision:1, ...extra}));
  assert.equal(at({state:'ready', blockers:[]}).text, 'Ready to post');
  assert.equal(at({state:'ready', blockers:[]}).post, true);
  assert.deepEqual(at({state:'checking', blockers:[]}), {tone:'busy', text:'Checking toolpaths'});
  assert.equal(at({state:'checking', blockers:[]}, {planning:true}).text, 'Planning toolpaths');
  assert.equal(at({state:'incomplete', blockers:[], unfinished:['2 features have no toolpath.']}).text, '2 features have no toolpath.');
  assert.equal(at({state:'blocked', blockers:[{kind:'noToolpaths', text:'Add a toolpath'}]}).text, 'Add a toolpath');
  assert.deepEqual(at({state:'blocked', blockers:[{text:'a'}, {text:'b'}, {text:'c'}]}), {tone:'bad', text:'3 to fix before posting', target:undefined});
});

test('with warnings standing the pill says it can post, never plain ready', () => {
  const at = (readiness) => pill(job({readiness, planRevision:1}));
  assert.deepEqual(at({state:'ready', blockers:[], warnings:1}), {tone:'warn', text:'Can post with 1 warning', post:true});
  assert.equal(at({state:'incomplete', blockers:[], warnings:3, unfinished:['2 operations switched off']}).text, 'Can post with 3 warnings');
  // A toolpath left out of the program is named, not counted among them (ux40 r2 S10).
  assert.equal(at({state:'incomplete', blockers:[], warnings:3, unfinished:['1 toolpath not in the program'],
    coverage:{leftOut:1}}).text, 'Can post, but 1 toolpath is not in the program');
  // What holds the post still comes first.
  assert.equal(at({state:'blocked', blockers:[{text:'Gouge'}], warnings:2}).text, 'Gouge');
  assert.equal(at({state:'ready', blockers:[], warnings:0}).text, 'Ready to post');
});

test('selected operations address features the way the manifest says', () => {
  assert.deepEqual(featureTargets(manifest, {id:'h1', kind:'f1', faces:[1]}), {features:['h1']});
  assert.deepEqual(featureTargets(manifest, {id:'x', kind:'f2', faces:[3, 4]}), {faces:[3, 4]});
  assert.deepEqual(featureTargets(manifest, {id:'e9', kind:'f3', faces:[5]}), {edges:['e9']});
  assert.deepEqual(machinedBy(job(), {id:'x', kind:'f2', faces:[3]}).map((m) => m.op.id), ['c']);
  const features = [{id:'h1', kind:'f1', faces:[1]}, {id:'h2', kind:'f1', faces:[2]}];
  const kinds = selectionKinds(manifest, features);
  assert.deepEqual(kinds.map((k) => k.id), ['k1']);
  assert.deepEqual(selectionKinds(manifest, []), []);
  assert.deepEqual(selectionKinds(manifest, [...features].reverse()), kinds);
  const mixed = selectionKinds(manifest, [...features, {kind:'f2', faces:[5]}]);
  assert.deepEqual(mixed, []);
  assert.deepEqual(selectionKinds(manifest, [{kind:'unknown'}]), []);
});

// The hard rule: the workbench draws whatever the manifest describes and
// never branches on a toolpath, feature or fixture kind id.
test('workbench code names no kind ids', () => {
  const kindsFile = join(root, '../../crates/chipwise-cam-server/tests/fixtures/operation-kind-names.txt');
  const ids = new Set(['face', 'edge', 'hole', 'pocket', 'slot', 'boss', 'chamfer', 'fillet', 'vise', 'clamps', 'plate']);
  for (const line of readFileSync(kindsFile, 'utf8').split('\n')) if (line.startsWith('kind ')) ids.add(line.slice(5));
  const files = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (['vendor', 'tests'].includes(name)) continue;
      if (statSync(path).isDirectory()) walk(path);
      else if (name.endsWith('.js')) files.push(path);
    }
  };
  walk(root);
  const offenders = [];
  for (const file of files) {
    if (file.endsWith('sim.js')) continue; // tool shapes, not kinds
    const text = readFileSync(file, 'utf8');
    for (const [, id] of text.matchAll(/['"`]([a-z_]+)['"`]/g)) {
      if (ids.has(id)) offenders.push(`${relative(root, file)}: '${id}'`);
    }
  }
  assert.deepEqual(offenders, []);
});

test('targets gain and lose features by their address', async () => {
  const { withTarget, withoutTarget } = await import('../contracts/features.js');
  const face = {id:'x', kind:'f2', faces:[3, 4]};
  const bore = {id:'h1', kind:'f1', faces:[1]};
  assert.deepEqual(withTarget(manifest, {faces:[3]}, face), {faces:[3, 4]});
  assert.deepEqual(withTarget(manifest, {faces:[3]}, bore), {faces:[3], features:['h1']});
  assert.deepEqual(withoutTarget(manifest, {faces:[3, 4, 5], features:['h1']}, face), {faces:[5], features:['h1']});
  assert.deepEqual(withoutTarget(manifest, {features:['h1']}, bore), {});
});

test('spec visibility predicates read sibling values', async () => {
  const { matchesVisibility } = await import('../contracts/fields.js');
  const values = {mode:'peck', depth:3, off:0, kind:'k9'};
  const at = (key) => values[key];
  assert.equal(matchesVisibility(undefined, at), true);
  assert.equal(matchesVisibility({authored:true}, at), false);
  assert.equal(matchesVisibility({authored:true}, at, true), true);
  assert.equal(matchesVisibility({key:'mode', equals:'peck'}, at), true);
  assert.equal(matchesVisibility({key:'mode', in:['chip', 'full']}, at), false);
  assert.equal(matchesVisibility({key:'depth', truthy:true}, at), true);
  assert.equal(matchesVisibility({key:'off', truthy:true}, at), false);
  assert.equal(matchesVisibility({all:[{key:'mode', in:['peck']}, {key:'kind', equals:'k9'}]}, at), true);
  assert.equal(matchesVisibility({all:[{key:'mode', in:['peck']}, {key:'off', truthy:true}]}, at), false);
});

test('an optional depth setting is grouped beneath its enabled mode', async () => {
  const { fieldGroups, shownFields } = await import('../contracts/fields.js');
  const mode = {key:'multipleDepths', type:'bool'};
  const radial = {key:'finishPasses', type:'number'};
  const depth = {key:'stepdown', visibleWhen:{key:mode.key, truthy:true}};
  const fields = [mode, radial, depth];
  const groups = (enabled) => fieldGroups(shownFields(fields, {
    multipleDepths:{value:enabled}, stepdown:{value:0.5, source:'override'},
  }, {}));
  assert.deepEqual(groups(false), [{field:mode, children:[]}, {field:radial, children:[]}]);
  assert.deepEqual(groups(true), [{field:mode, children:[depth]}, {field:radial, children:[]}]);
});

test('geometry-dependent controls stay visible while they carry explicit settings', async () => {
  const { shownFields } = await import('../contracts/fields.js');
  const fields = [
    {key:'startingStock', visibleWhen:{authoredOr:{key:'contourMode', equals:'wall'}}},
    {key:'breakthrough', visibleWhen:{authoredOr:{key:'contourMode', equals:'profile'}}},
    {key:'holdingTabs', visibleWhen:{authoredOr:{key:'contourMode', equals:'profile'}}},
    {key:'ordinary'},
  ];
  const visible = (contourMode, values = {}) =>
    shownFields(fields, values, {context:{contourMode}}).map(({key}) => key);
  assert.deepEqual(visible('profile'), ['breakthrough', 'holdingTabs', 'ordinary']);
  assert.deepEqual(visible('wall'), ['startingStock', 'ordinary']);
  assert.deepEqual(visible('profile', {startingStock:{value:0, source:'override'}}),
    ['startingStock', 'breakthrough', 'holdingTabs', 'ordinary']);
  assert.deepEqual(visible('wall', {
    breakthrough:{value:0, source:'calc'}, holdingTabs:{value:false, source:'override'},
  }), ['startingStock', 'holdingTabs', 'ordinary']);
  assert.deepEqual(visible('wall', {holdingTabs:{value:false, source:'default'}}),
    ['startingStock', 'ordinary']);
});

test('the published plan can be reused from an earlier edit', () => {
  const reused = job({rev:3, planRevision:1, planning:false, verification:{current:false, pct:0}});
  assert.equal(hasPlan(reused), true);
  assert.equal(rechecking(reused), true);
  assert.equal(hasPlan({...reused, planning:true}), false);
  assert.equal(hasPlan({...reused, planRevision:null}), false);
  assert.equal(hasPlan({...reused, planError:{message:'Failed'}}), false);
});

test('rotary direction labels show one revolution and carry rounding across zero', () => {
  assert.deepEqual([-450, -360, -37.5, 370.25, 359.99].map(rotaryDirection),
    ['270', '0', '322.5', '10.3', '0']);
  assert.equal(rotaryIndexLabel('A', -240.000000006), 'A 120° (machine -240°)');
  assert.equal(rotaryIndexLabel('c', 721.5), 'C 1.5° (machine 721.5°)');
  assert.equal(rotaryIndexLabel('B', 32.5), 'B 32.5°');
});


test('tab positions write only complete finite coordinate pairs', async () => {
  const { tabPositions } = (await import('../contracts/compound.js')).compound;
  const state = {value:[[-22.125, 3.5], [5, -21.25]]};
  assert.deepEqual(tabPositions.parts(state), {rows:state.value});
  assert.deepEqual(tabPositions.read({rows:state.value}, state), {same:true});
  const draft = {rows:[...state.value, ['6', '']]};
  assert.deepEqual(tabPositions.read(draft, state), {draft, error:undefined});
  const invalid = {rows:[['Infinity', '-1']]};
  assert.deepEqual(tabPositions.read(invalid, state),
    {draft:invalid, error:'Enter finite X and Y coordinates.'});
  assert.deepEqual(tabPositions.read({rows:[...state.value, ['6', '-2,5']]}, state),
    {value:[...state.value, [6, -2.5]]});
  assert.deepEqual(tabPositions.read({rows:[state.value[1]]}, state), {value:[[5, -21.25]]});
  assert.deepEqual(tabPositions.read({rows:[]}, state), {value:[]});
});
