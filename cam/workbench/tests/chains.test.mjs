import assert from 'node:assert/strict';
import test from 'node:test';
import {chainPath, rimAt, rimRanges} from '../contracts/chains.js';
import {withoutCarriedTargets} from '../contracts/proposals.js';
import {chainEditor} from '../ui/inspector.js';

const edge = (id, a, b, faces = ['face-1']) => ({id, vertices:[a,b], faces});
const edges = [
  edge('edge-0',0,1), edge('edge-1',1,2), edge('edge-2',3,2), edge('edge-3',3,0),
  edge('edge-4',4,4), edge('edge-5',2,5,['face-2']),
];

test('manual chain preview uses B-rep connectivity, including periodic single edges', () => {
  assert.deepEqual(chainPath(edges,['edge-1','edge-0','edge-2']), {edges:['edge-0','edge-1','edge-2'],closed:false,reversed:false});
  assert.deepEqual(chainPath(edges,['edge-4']), {edges:['edge-4'],closed:true,reversed:false});
  assert.throws(() => chainPath(edges,['edge-0','edge-4']), /connected/);
  assert.throws(() => chainPath(edges,['edge-1','edge-2','edge-5']), /branches/);
  assert.throws(() => chainPath(edges,['missing']), /endpoints/);
  assert.throws(() => chainPath(edges,['edge-0','edge-0']), /once/);
});

test('picking a face rim keeps the seed on its actual ring and previews both routes', () => {
  const rim = rimAt(edges, 'face-1', edges[1]);
  assert.deepEqual(rim, {edges:['edge-0','edge-1','edge-2','edge-3'],closed:true,reversed:false});
  assert.deepEqual(rimRanges(rim.edges,'edge-1','edge-3'), [['edge-1','edge-2','edge-3'],['edge-1','edge-0','edge-3']]);
  assert.deepEqual(rimAt(edges,'face-1',edges[4]).edges,['edge-4']);
  assert.throws(() => rimAt(edges,'face-2',edges[1]), /does not belong/);
  assert.throws(() => rimRanges(rim.edges,'edge-1','edge-4'), /same rim/);
});

test('manifest controls chain authoring and the closure of open areas', () => {
  const targets = {chains:[chainPath(edges,['edge-0'])],openClosure:'parallel'};
  assert.equal(chainEditor([],[],{},null),'');
  assert.match(chainEditor(['open'], [], targets, null), /Open chain/);
  assert.doesNotMatch(chainEditor(['open'], [], targets, null), /data-chain-closure/);
  assert.match(chainEditor(['open'], ['tangent','parallel'], targets, null), /value="parallel" selected/);
  assert.match(chainEditor(['closed'],[],{}, {mode:'manual',path:targets.chains[0]}), /data-action="chain-apply" disabled/);
  assert.equal(withoutCarriedTargets([{action:'add',body:{targets}}]),null);
});

test('a shuffled and oppositely picked set has the same canonical start and direction', () => {
  const edges = [edge('edge-12',40,2),edge('edge-3',9,40),edge('edge-22',2,9)];
  const forward = {edges:['edge-12','edge-3','edge-22'],closed:true,reversed:false};
  assert.deepEqual(chainPath(edges,['edge-22','edge-3','edge-12']),forward);
  assert.deepEqual(chainPath(edges.slice().reverse(),['edge-3','edge-12','edge-22']),forward);
  assert.deepEqual(chainPath(edges,['edge-3','edge-12']).edges,['edge-12','edge-3']);
});

test('imported face wires can distinguish different rims meeting at a vertex', () => {
  const faceEdges = [edge('edge-0',1,2),edge('edge-1',2,1),edge('edge-2',1,3),edge('edge-3',3,1)];
  const wires = [['edge-0','edge-1'],['edge-2','edge-3']];
  assert.deepEqual(rimAt(faceEdges,'face-1',faceEdges[2],wires).edges,wires[1]);
  assert.throws(() => rimAt(faceEdges,'face-1',faceEdges[2]), /branches/);
});

test('a feature-derived loop is editable and clearing the final loop is explicit', () => {
  const source = {features:['pocket-1']};
  const resolved = {chains:[{edges:['edge-0'],closed:true,reversed:false}]};
  const html = chainEditor(['closed'],[],source,null,resolved);
  assert.match(html,/Edge chains · 1 loop/);
  assert.match(html,/chain-edit/);
  assert.doesNotMatch(html,/chain-remove/);
  assert.match(html,/data-action="chain-clear"/);
  const override = chainEditor(['closed'],[],{...source,...resolved},null,resolved);
  assert.match(override,/Use feature geometry/);
});

test('linked sources are compatible and acyclic, and detaching preserves receiver constraints', async () => {
  const {chainSources,overrideChains} = await import('../contracts/chains.js');
  const chains = [chainPath(edges,['edge-0'])];
  const a = {id:'a',name:'source',targets:{chains}};
  const b = {id:'b',name:'receiver',targets:{chainSource:'a'},resolvedTargets:{chains}};
  const c = {id:'c',name:'indirect',targets:{chainSource:'b'},resolvedTargets:{chains}};
  const job = {setups:[{ops:[a,b,c]}]};
  assert.deepEqual(chainSources(job,b,['open']),[{id:'a',label:'Setup 1 · source'}]);
  assert.deepEqual(chainSources(job,b,['closed']),[]);
  assert.deepEqual(overrideChains({features:['p0'],chainSource:'a',openClosure:'closest'}, chains),{features:['p0'],openClosure:'closest',chains});
  assert.deepEqual(overrideChains({openClosure:'closest',chainSource:'a'},[]),{});
  assert.equal(withoutCarriedTargets([{action:'add',body:{targets:{chainSource:'a'}}}]),null);
});

test('extensions follow the directed start and end, including reverse', async () => {
  const {chainPreview} = await import('../contracts/chains.js');
  const line = {...edge('edge-1',1,2),points:[[0,0,0],[10,0,0]]};
  const chain = {edges:[line.id],closed:false,reversed:false,startExtension:2,endExtension:4};
  assert.deepEqual(chainPreview([line],chain).lines.slice(1,3),[[[0,0,0],[-2,0,0]],[[10,0,0],[14,0,0]]]);
  assert.deepEqual(chainPreview([line],{...chain,reversed:true}).lines.slice(1,3),[[[10,0,0],[12,0,0]],[[0,0,0],[-4,0,0]]]);
});

test('stock side in setup XY changes with travel direction', async () => {
  const {chainPreview} = await import('../contracts/chains.js');
  const line = {...edge('edge-1',1,2),points:[[0,0,0],[10,0,0]]};
  const chain = {edges:[line.id],closed:false,reversed:false};
  const labels = reverse => chainPreview([line],{...chain,reversed:reverse},true).labels;
  assert.deepEqual(labels(false).slice(0,2),[{at:[0,0,0],text:'Start'},{at:[10,0,0],text:'End'}]);
  assert.ok(labels(false).find(l => l.text === 'Stock side').at[1] > 0);
  assert.ok(labels(true).find(l => l.text === 'Stock side').at[1] < 0);
});

test('removing the last manual-only chain requires explicit automatic selection', () => {
  const html = chainEditor(['open'],[],{chains:[chainPath(edges,['edge-0'])]},null);
  assert.doesNotMatch(html,/chain-remove/);
  assert.match(html,/data-action="chain-clear"/);
});

test('area loops have no direction while followed and open chains do', async () => {
  const {chainPreview} = await import('../contracts/chains.js');
  const loop = {...edge('edge-4',4,4),points:[[0,0,0],[10,0,0],[10,10,0],[0,0,0]]};
  const chain = {edges:[loop.id],closed:true,reversed:true};
  assert.deepEqual(chainPreview([loop],chain,false,false).labels,[]);
  assert.equal(chainPreview([loop],chain,false,false).lines.length,1);
  assert.deepEqual(chainPreview([loop],chain).labels.map(l => l.text),['Seam']);
  const area = chainEditor(['open','closed'],['tangent'],{chains:[chain]},null);
  assert.doesNotMatch(area,/chain-reverse|reversed/);
  assert.match(chainEditor(['open','closed'],[],{chains:[chain]},null),/chain-reverse/);
  const draft = chainEditor(['closed'],[],{},{mode:'manual',path:chain});
  assert.doesNotMatch(draft,/edge-4/);
});

test('a saved chain whose edges left the model is marked for repair', () => {
  const chains = [chainPath(edges,['edge-0']), {edges:['edge-0','edge-404'],closed:false,reversed:false}];
  const known = new Set(edges.map(e => e.id));
  const html = chainEditor(['open'],[],{chains},null,null,[],false,'op',known);
  assert.match(html,/1 edge no longer in the model/);
  assert.match(html,/Re-pick/);
  assert.doesNotMatch(html,/edge-404/);
  // Without the model's edge list nothing is reported missing.
  assert.doesNotMatch(chainEditor(['open'],[],{chains},null),/no longer in the model/);
});

test('linking to another toolpath sits below the chains and names no raw ID', () => {
  const chains = [chainPath(edges,['edge-0'])];
  const html = chainEditor(['open'],[],{chains, chainSource:'gone'},null,null,[{id:'a',label:'Setup 1 · Trace'}]);
  assert.ok(html.indexOf('Use chains from') > html.indexOf('Open chain'));
  assert.match(html,/Missing toolpath/);
  assert.doesNotMatch(html,/Unresolved source|gone</);
});

test('an open chain names its two ends, where a line closes it', async () => {
  const {chainEnds} = await import('../contracts/chains.js');
  const a = {...edge('edge-1',1,2),points:[[0,0,0],[10,0,0]]};
  const b = {...edge('edge-2',2,3),points:[[10,0,0],[10,5,0]]};
  assert.deepEqual(chainEnds([a,b],{edges:['edge-1','edge-2'],closed:false}),[[0,0,0],[10,5,0]]);
  const html = chainEditor(['open','closed'],['tangent','join'],{},{mode:'manual',path:chainPath([a,b],['edge-1','edge-2'])});
  assert.match(html,/data-action="chain-join"/);
  assert.match(chainEditor(['open','closed'],['tangent','join'],{},{mode:'manual',join:true,path:chainPath([a,b],['edge-1','edge-2'])}),/Closed by a line/);
});
