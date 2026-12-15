import assert from 'node:assert/strict';
import test from 'node:test';
import { chainPath, rimAt, rimRanges } from '../contracts/chains.js';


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

test('linked sources are compatible and acyclic, and detaching preserves receiver constraints', async () => {
  const {chainSources,overrideChains} = await import('../contracts/chains.js');
  const chains = [chainPath(edges,['edge-0'])];
  const a = {id:'a',name:'source',targets:{chains}};
  const b = {id:'b',name:'receiver',targets:{chainSource:'a'},resolvedTargets:{chains}};
  const c = {id:'c',name:'indirect',targets:{chainSource:'b'},resolvedTargets:{chains}};
  const automatic = {id:'default',name:'automatic outline',targets:null,resolvedTargets:{chains}};
  const derived = {id:'derived',name:'face contour recipe',targets:{faceContours:{faces:[1],loops:'outer'}},resolvedTargets:{chains}};
  const job = {setups:[{ops:[a,b,c,automatic,derived]}]};
  assert.deepEqual(chainSources(job,b,['open']),[{id:'a',label:'Setup 1 · source'}, {id:'derived',label:'Setup 1 · face contour recipe'}]);
  assert.deepEqual(chainSources(job,b,['closed']),[]);
  assert.deepEqual(overrideChains({features:['p0'],chainSource:'a',openClosure:'closest'}, chains),{features:['p0'],openClosure:'closest',chains});
  assert.deepEqual(overrideChains({openClosure:'closest',chainSource:'a'},[]),{});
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

