// The Geometry tab's item editor: face sets over the host's flat face list,
// edge chains, and the one draft applied or cancelled as a whole. Every
// edit keeps the other items and every target it does not own.
import assert from 'node:assert/strict';
import test from 'node:test';
import { planEdgePick } from '../src/lib/chainRoute.ts';

import { CHANGED, applyDraft, asModel, capsOf, clearPlacement, closeDraft, commitLabel, copyChains, coplanarWith, draftParts, extendDraft, faceContourEdges, featureChains,
  flipChainSide, flipDraftSide, heldEdges, heldFaces, itemsOf, linkChains, misplaced, offsetDraft, pickChain, pickFaces, pickWallRun, placeDraft, placementWords, ready, redoPick, removeRow,
  replacesGeometry, reverseDraft, reverseRow, reversedChain, rowLabel, rowParts, rowsOf, sceneOf, sectorAngle, startDraft, undoPick, withClosure } from '../src/lib/geometryEdit.ts';

test('display rounding never turns a partial face into a full turn or an empty selection', () => {
  assert.equal(sectorAngle(179.999999), '180°');
  assert.equal(sectorAngle(359.98), '>359.9°');
  assert.equal(sectorAngle(.02), '<0.1°');
});

// What a guide toolpath and an area toolpath take, as the host serves them.
const faceRole = {inputs:['faces']};
const guide = capsOf(faceRole, { chainKinds:['open', 'closed'], chainExtensions:true, chainClosures:[]});
const contour = capsOf(undefined, {chainKinds:['open', 'closed'], chainExtensions:true, chainClosures:[], chainPlacement:true});
const area = capsOf(faceRole, { chainKinds:['open', 'closed'], chainExtensions:false, chainClosures:['tangent', 'closest', 'parallel', 'join']});
const closedOnly = capsOf(undefined, {chainKinds:['closed']});

const open3 = {edges:['edge-4', 'edge-5', 'edge-6'], closed:false, reversed:false};
const loop4 = {edges:['edge-0', 'edge-1', 'edge-2', 'edge-3'], closed:true, reversed:false};
// Targets this editor does not own, which every edit must carry through.
const others = {features:['pocket:1.2'], edges:['edge-40'], stockChains:[{edges:['edge-90'], closed:true, reversed:false}], filter:{kind:'x'}};

const multiset = (ids) => ids.map(String).sort();

test('Face Contours saves the selected faces and filter as one recipe', () => {
  const targets = {faces:[3], features:['pocket:3'], chains:[loop4], filter:'allPockets'};
  const items = itemsOf(targets, null);
  const draft = pickFaces(startDraft(items, 'faceContours'), ['face-3', 'face-9'], new Set());
  assert.equal(commitLabel(draft, targets), 'Replace geometry');
  assert.equal(ready(draft, capsOf(undefined, {chainKinds:['closed']})), false);
  assert.equal(ready(draft, capsOf({inputs:['faceContours']}, {chainKinds:['closed']})), true);
  const saved = applyDraft(targets, items, {...draft, loops:'inner'}).targets;
  assert.deepEqual(saved, {faceContours:{faces:[3, 9], loops:'inner'}});
  const withStock = applyDraft({...targets, stockChains:[loop4]}, items, draft).targets;
  assert.deepEqual(withStock.stockChains, [loop4]);
  assert.deepEqual(targets.faces, [3]);

  const resolved = itemsOf(saved, [loop4]);
  assert.deepEqual(rowsOf(resolved, {faces:new Set(['face-3'])}), [
    {kind:'faceContours', index:0, faces:[3, 9], loops:'inner', missing:1},
  ]);
  const repair = startDraft(resolved, 'faceContours', 0, {faces:new Set(['face-3'])});
  assert.deepEqual(repair.faces, [3]);
  assert.equal(repair.loops, 'inner');
  assert.deepEqual(sceneOf(resolved, {draft:repair, hideSaved:false}).saved.chains, []);
  assert.deepEqual(applyDraft(saved, resolved, repair).targets, {faceContours:{faces:[3], loops:'inner'}});
  assert.deepEqual(removeRow(saved, resolved, rowsOf(resolved)[0]).targets, {});
});

test('the Face Contours preview uses the physical outer trim and its actual apertures', () => {
  const face = {wires:[['rim-a'], ['rim-b'], ['aperture']], outerWireCount:2};
  assert.deepEqual(faceContourEdges(face, 'all'), ['rim-a', 'rim-b', 'aperture']);
  assert.deepEqual(faceContourEdges(face, 'outer'), ['rim-a', 'rim-b']);
  assert.deepEqual(faceContourEdges(face, 'inner'), ['aperture']);
  assert.equal(faceContourEdges({wires:face.wires}, 'outer'), null);
  assert.deepEqual(faceContourEdges({wires:[['rim']], outerWireCount:1}, 'inner'), []);
});

test('flipping a contour only changes the cutter side and preserves pinned edits', () => {
  const first = {...open3, waypoints:['edge-4'], side:'inside', offset:0.5, startExtension:2, endExtension:5};
  const items = itemsOf({chains:[first, loop4]}, null);
  let draft = startDraft(items, 'chain', 0);
  draft = pickChain(draft, {...open3, waypoints:['edge-4', 'edge-5']});
  draft = flipDraftSide(draft);
  assert.equal(placementWords(draft.chain).effectiveSide, 'outside');
  assert.deepEqual(undoPick(draft).chain, {...first, flipSide:true});
  assert.deepEqual(redoPick(undoPick(draft)).chain, draft.chain);
  assert.deepEqual(reverseRow({chains:[first, loop4]}, items, 0, flipChainSide).targets.chains,
    [{...first, flipSide:true}, loop4]);
});

test('the list reads the host face sets, however its faces are spelled', () => {
  const targets = {faces:[3, 'face-7', '9', 12], faceSetSizes:[2, 1, 1]};
  assert.deepEqual(itemsOf(targets, null).faceSets, [[3, 'face-7'], ['9'], [12]]);
  // Sizes that do not partition the list read as one set of every face.
  for (const sizes of [[2, 1], [2, 2, 1], [4, 0], [2, -1, 3]]) assert.deepEqual(itemsOf({...targets, faceSetSizes:sizes}, null).faceSets, [targets.faces]);
  assert.deepEqual(itemsOf({faces:[1, 2]}, null).faceSets, [[1, 2]]);
  assert.deepEqual(itemsOf({faceSetSizes:[1]}, null).faceSets, []);
  // Duplicate host ids are kept, not deduplicated away.
  assert.deepEqual(multiset(itemsOf({faces:['face-1', 'face-1']}, null).faceSets.flat()), ['face-1', 'face-1']);
});

test('the part lights each face as the model spells it', () => {
  const model = ['face-3', 'face-7', 'face-12'];
  assert.deepEqual(asModel([3, '7', 'face-12', 40], model), ['face-3', 'face-7', 'face-12', 40]);
  assert.deepEqual(asModel(['face-3', 'face-12'], [3, 12]), [3, 12]);
  assert.deepEqual(asModel([], model), []);
});

test('applying a face set replaces only that set and keeps every other target', () => {
  const targets = {...others, faces:['face-1', 'face-2', 'face-3', 'face-4', 'face-5'], faceSetSizes:[2, 1, 2], chains:[open3]};
  const items = itemsOf(targets, null);
  let draft = startDraft(items, 'faces', 1);
  draft = pickFaces(draft, ['face-8'], heldFaces(items, draft));
  draft = pickFaces(draft, ['face-3'], heldFaces(items, draft));
  const out = applyDraft(targets, items, draft);
  assert.deepEqual(itemsOf(out.targets, null).faceSets, [['face-1', 'face-2'], ['face-8'], ['face-4', 'face-5']]);
  assert.deepEqual(out.targets.faceSetSizes, [2, 1, 2]);
  for (const key of Object.keys(others)) assert.deepEqual(out.targets[key], others[key], key);
  assert.deepEqual(out.targets.chains, [open3]);
  // A new set joins after the others.
  const added = applyDraft(targets, items, pickFaces(startDraft(items, 'faces'), ['face-20', 'face-21'], heldFaces(items, null)));
  assert.deepEqual(itemsOf(added.targets, null).faceSets.at(-1), ['face-20', 'face-21']);
  assert.deepEqual(added.targets.faceSetSizes, [2, 1, 2, 2]);
  assert.deepEqual(multiset(added.targets.faces), multiset([...targets.faces, 'face-20', 'face-21']));
});

test('a face set that changed under the edit is not overwritten', () => {
  const items = itemsOf({faces:[1, 2, 3], faceSetSizes:[2, 1]}, null);
  const draft = pickFaces(startDraft(items, 'faces', 0), [9], new Set());
  const moved = itemsOf({faces:[1, 3], faceSetSizes:[1, 1]}, null);
  assert.deepEqual(applyDraft({faces:[1, 3]}, moved, draft), {error:CHANGED});
  // An empty draft has nothing to apply: removing a set is its own action.
  assert.equal(ready(startDraft(items, 'faces'), guide), false);
  assert.ok(applyDraft({faces:[1, 2, 3]}, items, startDraft(items, 'faces')).error);
});

test('removing the last face set drops the face list and nothing else', () => {
  const targets = {...others, faces:[5, 6]};
  const out = removeRow(targets, itemsOf(targets, null), {kind:'faces', index:0});
  assert.equal('faces' in out.targets, false);
  assert.deepEqual(out, {targets:others});
  // With two sets, removing one keeps the other's faces exactly, and no sizes for one set.
  const two = {faces:[5, 6, 7], faceSetSizes:[1, 2]};
  assert.deepEqual(removeRow(two, itemsOf(two, null), {kind:'faces', index:0}), {targets:{faces:[6, 7]}});
  const three = {faces:[5, 6, 7, 8], faceSetSizes:[1, 2, 1]};
  assert.deepEqual(removeRow(three, itemsOf(three, null), {kind:'faces', index:1}), {targets:{faces:[5, 8], faceSetSizes:[1, 1]}});
});

test('coplanarity compares oriented STEP supports, independent of the setup origin and display Z', () => {
  const a = {shape:'plane', normal:[0, .6, .8], planePoint:[200, -904, 320]};
  // Tangential shift with one last-place difference in the STEP centroid.
  const b = {...a, planePoint:[-130, -824, 260.000001]};
  assert.ok(coplanarWith([a])(b) && coplanarWith([b])(a));
  for (const other of [
    {...b, planePoint:[-130, -824, 260.00001]},
    {...a, planePoint:[200, -904.01, 320]},
    {...a, normal:[0, -.6, -.8]},
    {...a, normal:[.00001, .6, .8]},
    {...a, shape:'cylinder'}, {...a, shape:'other'}, {...a, normal:[0, 0, 0]},
    {...a, planePoint:null}, {...a, planePoint:[0, 0]}, {...a, normal:[null, .6, .8]},
  ]) {
    assert.equal(coplanarWith([a])(other), false);
    assert.equal(coplanarWith([other])(a), false);
  }
});

test('face picks toggle, refuse faces another set holds, and undo one pick at a time', () => {
  const items = itemsOf({faces:['a', 'b'], faceSetSizes:[1, 1]}, null);
  const held = heldFaces(items, null);
  assert.deepEqual([...held].sort(), ['a', 'b']);
  let draft = startDraft(items, 'faces');
  assert.equal(pickFaces(draft, ['b'], held), null);
  assert.equal(pickFaces(draft, ['c', 'b'], held), null);
  assert.equal(pickFaces(draft, [], held), null);
  draft = pickFaces(draft, ['c', 'd'], held);
  assert.deepEqual(draft.faces, ['c', 'd']);
  draft = pickFaces(draft, ['e'], held);
  // A click on faces all in the draft takes them away.
  const less = pickFaces(draft, ['c', 'd'], held);
  assert.deepEqual(less.faces, ['e']);
  const back = undoPick(less);
  assert.deepEqual(back.faces, ['c', 'd', 'e']);
  assert.deepEqual(undoPick(back).faces, ['c', 'd']);
  const start = undoPick(undoPick(back));
  assert.deepEqual(start.faces, []);
  assert.equal(start.steps.length, 0);
  assert.equal(undoPick(start), start);
  // Editing a set frees its own faces for re-picking.
  const own = startDraft(items, 'faces', 1);
  assert.deepEqual([...heldFaces(items, own)], ['a']);
});

test('a chain draft carries its extensions while open and drops them when closed', () => {
  const items = itemsOf({}, null);
  let draft = pickChain(startDraft(items, 'chain'), {edges:['edge-4'], closed:false, reversed:true});
  assert.equal(draft.chain.reversed, true);
  draft = extendDraft(draft, 'startExtension', '2,5');
  draft = extendDraft(draft, 'endExtension', '4');
  assert.deepEqual([draft.chain.startExtension, draft.chain.endExtension], [2.5, 4]);
  draft = pickChain(draft, {edges:['edge-4', 'edge-5'], closed:false, reversed:true});
  assert.deepEqual([draft.chain.startExtension, draft.chain.endExtension], [2.5, 4]);
  // A planner that sets an extension itself is not overridden.
  assert.equal(pickChain(draft, {...open3, startExtension:1}).chain.startExtension, 1);
  const closed = pickChain(draft, loop4);
  assert.equal('startExtension' in closed.chain || 'endExtension' in closed.chain, false);
  // Undo goes back one pick: to the open chain with its extensions, then
  // to the one-edge chain, keeping the extensions set since.
  assert.deepEqual(undoPick(closed).chain, draft.chain);
  assert.deepEqual(undoPick(undoPick(closed)).chain, {edges:['edge-4'], closed:false, reversed:true, startExtension:2.5, endExtension:4});
  // The pick that takes the last edge away leaves no chain to apply.
  assert.equal(pickChain(draft, null).chain, null);
  assert.equal(ready(pickChain(draft, null), guide), false);
});

test('extensions are finite nonnegative lengths on open chains only', () => {
  const draft = pickChain(startDraft(itemsOf({}, null), 'chain'), open3);
  for (const bad of ['-1', 'x', 'Infinity', 'NaN']) assert.equal(extendDraft(draft, 'endExtension', bad), null, bad);
  // A typed zero is kept as typed; an empty box clears the field.
  assert.ok(Object.is(extendDraft(draft, 'endExtension', '0').chain.endExtension, 0));
  assert.equal('endExtension' in extendDraft(extendDraft(draft, 'endExtension', '3'), 'endExtension', '').chain, false);
  assert.equal(extendDraft(pickChain(draft, loop4), 'startExtension', '1'), null);
  // A host that takes no extensions refuses an extended chain.
  const extended = extendDraft(draft, 'startExtension', '1');
  assert.equal(ready(extended, guide), true);
  assert.equal(ready(extended, area), false);
});

// Where a chain's choices sit on the part, worked out from geometry alone.
// The chain is a straight run from point A to point B along +X in plan; it
// travels A→B unless reversed. Left of travel is +Y going A→B and −Y going
// B→A. For a closed chain inside and outside are fixed, and a centred
// offset's plus is outside, whichever way it runs.
function onPart(c) {
  if (c.closed) return {side:c.side ?? null, shift:c.offset ?? null};
  const leftY = c.reversed ? -1 : 1;
  const [atA, atB] = c.reversed ? [c.endExtension, c.startExtension] : [c.startExtension, c.endExtension];
  const sideY = c.side === 'inside' ? leftY : c.side === 'outside' ? -leftY : c.side === 'on' ? 0 : null;
  // A centred offset moves the path toward +left; a sided one toward its side.
  // (+ 0 so a zero shift compares equal whichever way it was multiplied.)
  const shiftY = c.offset == null || c.side == null ? null : (c.side === 'on' ? c.offset * leftY : c.offset * sideY) + 0;
  return {atA:atA ?? null, atB:atB ?? null, sideY, shiftY, unsided:c.side == null ? c.offset ?? null : null};
}

test('reversing keeps every end, side and offset where it is on the part', () => {
  const run = {edges:['edge-4', 'edge-5'], closed:false};
  for (const chain of [
    {...run, reversed:false, startExtension:5, side:'inside', offset:1.5},
    {...run, reversed:true, endExtension:2, side:'outside', offset:-0.4},
    {...run, reversed:false, startExtension:1, endExtension:3, side:'on', offset:-2},
    {...run, reversed:true, side:'on', offset:0},
    {...run, reversed:false, side:'on'},
    {...run, reversed:false, startExtension:4},      // no placement at all
    {...run, reversed:false, offset:0.7},            // an offset with no side: its sign is not read
    {...loop4, side:'inside', offset:0.25},
    {...loop4, reversed:true, side:'on', offset:-1},
  ]) {
    const back = reversedChain(chain);
    assert.equal(back.reversed, !chain.reversed);
    assert.deepEqual(onPart(back), onPart(chain), JSON.stringify(chain));
    assert.deepEqual(reversedChain(back), chain, JSON.stringify(chain));
    // Nothing absent is added, nothing present is dropped.
    assert.deepEqual(Object.keys(back).filter((k) => !/Extension$/.test(k)).sort(), Object.keys(chain).filter((k) => !/Extension$/.test(k)).sort());
  }
  // A centred zero stays zero, not minus zero.
  assert.ok(Object.is(reversedChain({...run, side:'on', offset:0}).offset, 0));
  assert.equal('offset' in reversedChain({...run, side:'on'}), false);
  // The extension on the start end moves to the end field, absence too.
  const one = reversedChain({...run, startExtension:5});
  assert.deepEqual([one.startExtension, one.endExtension], [undefined, 5]);
  assert.equal('startExtension' in one, false);
});

test('a reversed draft keeps its ends and side through later picks and undo', () => {
  const caps = contour;
  let draft = pickChain(startDraft(itemsOf({}, null), 'chain'), {edges:['edge-4'], closed:false, reversed:false});
  draft = pickChain(draft, {edges:['edge-4', 'edge-5'], closed:false, reversed:false});
  draft = extendDraft(draft, 'startExtension', '5');
  draft = placeDraft(draft, 'inside');
  draft = offsetDraft(draft, '1');
  const before = onPart(draft.chain);
  const flipped = reverseDraft(draft);
  assert.deepEqual(onPart(flipped.chain), before);
  assert.deepEqual([flipped.chain.side, flipped.chain.endExtension], ['outside', 5]);
  // The planner keeps the travel when the chain grows; the choices stay on it.
  const grown = pickChain(flipped, {edges:['edge-4', 'edge-5', 'edge-6'], closed:false, reversed:true});
  assert.deepEqual([grown.chain.side, grown.chain.offset, grown.chain.endExtension], ['outside', 1, 5]);
  assert.equal(ready(grown, caps), true);
  // Undo walks back one pick at a time, in the direction chosen.
  const one = undoPick(grown);
  assert.deepEqual(one.chain.edges, ['edge-4', 'edge-5']);
  assert.deepEqual(onPart(one.chain), before);
  const two = undoPick(one);
  assert.deepEqual(two.chain.edges, ['edge-4']);
  assert.equal(two.chain.reversed, true);
  assert.equal(undoPick(two).chain, null);
  assert.equal(undoPick(undoPick(two)).steps.length, 0);
});

test('a saved chain reverses in place, every other chain and target kept', () => {
  const placedOpen = {...open3, startExtension:3, side:'inside', offset:0.5};
  const targets = {...others, faces:[1], chains:[loop4, placedOpen], openClosure:'closest'};
  const out = reverseRow(targets, itemsOf(targets, null), 1);
  assert.deepEqual(out.targets.chains[0], loop4);
  assert.deepEqual(onPart(out.targets.chains[1]), onPart(placedOpen));
  for (const key of [...Object.keys(others), 'faces', 'openClosure']) assert.deepEqual(out.targets[key], targets[key], key);
});

test('auto close takes only a closed route for an open draft', () => {
  const open = pickChain(startDraft(itemsOf({}, null), 'chain'), {...open3, startExtension:2});
  assert.equal(closeDraft(open, open3), null);
  const closed = closeDraft(open, {edges:[...open3.edges, 'edge-7'], closed:true});
  assert.equal(closed.chain.closed, true);
  assert.equal('startExtension' in closed.chain, false);
  assert.equal(closeDraft(closed, loop4), null);
  assert.deepEqual(undoPick(closed).chain, open.chain);
  // Closed-only toolpaths apply a draft only once it is closed.
  assert.equal(ready(open, closedOnly), false);
  assert.equal(ready(closed, closedOnly), true);
});

test('applying a chain keeps the other chains and every other target', () => {
  const targets = {...others, faces:[1], chains:[open3, loop4], openClosure:'closest'};
  const items = itemsOf(targets, null);
  const edited = pickChain(startDraft(items, 'chain', 0), {edges:['edge-4', 'edge-5'], closed:false, reversed:false});
  const out = applyDraft(targets, items, edited);
  assert.deepEqual(out.targets.chains, [edited.chain, loop4]);
  for (const key of [...Object.keys(others), 'faces', 'openClosure']) assert.deepEqual(out.targets[key], targets[key], key);
  // Closing the only open chain leaves no open end to close against stock.
  const shut = applyDraft(targets, items, closeDraft(edited, {edges:['edge-4', 'edge-5', 'edge-8'], closed:true}));
  assert.equal('openClosure' in shut.targets, false);
  // A saved chain that moved under the edit is not overwritten.
  const moved = itemsOf({...targets, chains:[loop4, open3]}, null);
  assert.deepEqual(applyDraft(targets, moved, edited), {error:CHANGED});
});

test('linked chains need an explicit copy and derived chains do not become authored picks', () => {
  // Membership edits need an explicit local copy.
  const linked = {chainSource:'op-2', features:['pocket:1.2']};
  const li = itemsOf(linked, [open3, loop4]);
  assert.equal(li.origin, 'linked');
  const added = {edges:['edge-30'], closed:true, reversed:false};
  assert.match(applyDraft(linked, li, pickChain(startDraft(li, 'chain'), added)).error, /local copy/);
  assert.deepEqual(removeRow(linked, li, {kind:'chain', index:0}).targets, linked);
  const local = copyChains(linked, li);
  const localItems = itemsOf(local, null);
  const out = applyDraft(local, localItems, pickChain(startDraft(localItems, 'chain'), added));
  assert.deepEqual(out.targets, {features:['pocket:1.2'], chains:[open3, loop4, added]});
  const fromPick = {features:['pocket:1.2']};
  const fi = itemsOf(fromPick, [loop4]);
  assert.equal(fi.origin, null);
  assert.equal(rowsOf(fi).length, 0);
  assert.deepEqual(applyDraft(fromPick, fi, pickChain(startDraft(fi, 'chain'), added)).targets, {...fromPick, chains:[added]});
  const ai = itemsOf(null, [open3, loop4]);
  assert.deepEqual(ai.chains, []);
  assert.deepEqual(rowsOf(ai), []);
});

test('reversing a saved chain changes only that chain', () => {
  const targets = {...others, chains:[open3, loop4]};
  const items = itemsOf(targets, null);
  const out = reverseRow(targets, items, 1);
  assert.deepEqual(out.targets.chains, [open3, {...loop4, reversed:true}]);
  assert.equal(reverseRow(targets, items, 5), null);
});

test('a repair starts from what the model still has and names what is lost', () => {
  const targets = {faces:['face-1', 'face-2', 'face-3'], chains:[open3, loop4]};
  const known = {faces:new Set(['face-1', 'face-3']), edges:new Set(['edge-0', 'edge-1', 'edge-2', 'edge-3', 'edge-4'])};
  const items = itemsOf(targets, null);
  const rows = rowsOf(items, known);
  assert.deepEqual(rows.map((r) => [r.kind, r.missing]), [['faces', 1], ['chain', 2], ['chain', 0]]);
  // Without the model's lists nothing is known to be missing.
  assert.deepEqual(rowsOf(items).map((r) => r.missing), [0, 0, 0]);
  assert.deepEqual(startDraft(items, 'faces', 0, known).faces, ['face-1', 'face-3']);
  assert.equal(startDraft(items, 'chain', 0, known).chain, null);
  assert.deepEqual(startDraft(items, 'chain', 1, known).chain, loop4);
  // Applying the repaired chain replaces the broken one only.
  const fixed = {edges:['edge-4', 'edge-0'], closed:false, reversed:false};
  const out = applyDraft(targets, items, pickChain(startDraft(items, 'chain', 0, known), fixed));
  assert.deepEqual(out.targets.chains, [fixed, loop4]);
  assert.deepEqual(out.targets.faces, targets.faces);
});

test('labels say what an item is without ids or names', () => {
  const items = itemsOf({faces:['face-17'], chains:[open3, {...loop4, reversed:true}, {...open3, reversed:true, endExtension:2}]}, null);
  const labels = rowsOf(items).map((r) => rowLabel(r, area, false));
  assert.deepEqual(labels, ['1 face', 'Open chain · 3 edges', 'Closed chain · 4 edges', 'Open chain · 3 edges · reversed · extended']);
  // A guide follows a closed loop in a direction; an area loop has none.
  assert.equal(rowLabel(rowsOf(items)[2], guide, false), 'Closed chain · 4 edges · reversed');
  assert.equal(rowLabel(rowsOf(items)[1], area, true), 'Chain closed by a line · 3 edges');
  for (const label of labels) assert.doesNotMatch(label, /edge-|face-|\d+\.\d|op-/);
  assert.equal(draftParts(startDraft(items, 'chain')).count, 'No edges yet');
  assert.equal(draftParts(startDraft(items, 'faces')).count, 'No faces yet');
});

test('a row keeps shape and count apart from what is set on it; a draft names only its shape and count', () => {
  const busy = {...open3, reversed:true, endExtension:2, side:'outside', offset:-0.25};
  const parts = rowParts({kind:'chain', chain:busy}, contour, false);
  assert.deepEqual(parts, {main:'Open chain · 3 edges', detail:['reversed', 'extended', 'right', 'offset -0.25 mm']});
  assert.deepEqual(rowParts({kind:'chain', chain:loop4}, contour, false), {main:'Closed chain · 4 edges', detail:[]});
  assert.deepEqual(rowParts({kind:'faces', faces:[1, 2]}, contour, false), {main:'2 faces', detail:[]});
  // The whole label (for screen readers) is both parts.
  assert.equal(rowLabel({kind:'chain', index:0, chain:busy, missing:0}, contour, false), 'Open chain · 3 edges · reversed · extended · right · offset -0.25 mm');
  const draft = pickChain(startDraft(itemsOf({}, null), 'chain'), {...busy, edges:['edge-4']});
  const heading = (d, missing) => { const {title, count, picked, shape} = draftParts(d, missing); return [title, count, picked, shape]; };
  assert.deepEqual(heading(draft), ['New chain', '1 edge', 1, 'Open']);
  assert.deepEqual(heading(closeDraft(draft, {edges:['edge-4', 'edge-5'], closed:true})), ['New chain', '2 edges', 2, 'Closed']);
  // The count follows picks, the shape what the chain is, the title what is done.
  const saved = itemsOf({faces:['face-1', 'face-2', 'face-3'], faceSetSizes:[2, 1], chains:[loop4]}, null);
  assert.deepEqual(heading(startDraft(saved, 'faces')), ['New face set', 'No faces yet', 0, null]);
  assert.deepEqual(heading(startDraft(saved, 'faces', 0)), ['Editing face set', '2 faces', 2, null]);
  assert.deepEqual(heading(startDraft(saved, 'faces', 1)), ['Editing face set', '1 face', 1, null]);
  assert.deepEqual(heading(startDraft(saved, 'chain', 0)), ['Editing chain', '4 edges', 4, 'Closed']);
  // A repair whose chain lost edges starts over with nothing picked.
  const lost = startDraft(saved, 'chain', 0, {edges:new Set(['edge-0'])});
  assert.deepEqual(heading(lost, 3), ['Re-pick chain', 'No edges yet', 0, null]);
  assert.deepEqual(heading(startDraft(saved, 'faces', 0, {faces:new Set(['face-2'])}), 1), ['Re-pick face set', '1 face', 1, null]);
  for (const d of [draft, lost, startDraft(saved, 'faces', 0)]) assert.doesNotMatch(Object.values(draftParts(d)).join(' '), /edge-|face-\d/);
});

test('the part shows saved items and the draft apart, and can hide the saved', () => {
  const targets = {faces:[1, 2, 3], faceSetSizes:[1, 2], chains:[open3, loop4]};
  const items = itemsOf(targets, null);
  const draft = pickChain(startDraft(items, 'chain', 1), {edges:['edge-0', 'edge-1'], closed:false});
  const scene = sceneOf(items, {draft, hideSaved:false});
  assert.deepEqual(scene.saved, {faces:[1, 2, 3], chains:[open3]});
  assert.deepEqual(scene.draft, {faces:[], chain:draft.chain});
  assert.deepEqual(sceneOf(items, {draft, hideSaved:true}).saved, {faces:[], chains:[]});
  const faceDraft = startDraft(items, 'faces', 1);
  assert.deepEqual(sceneOf(items, {draft:faceDraft, hideSaved:false}).saved.faces, [1]);
  assert.deepEqual([...heldEdges(items, draft)], open3.edges);
});

test('toolpath-wide chain settings pass only what the host takes', () => {
  assert.equal(withClosure({chains:[open3]}, guide, 'join'), null);
  assert.deepEqual(withClosure({chains:[open3]}, area, 'join'), {chains:[open3], openClosure:'join'});
  assert.deepEqual(linkChains({chains:[open3], faces:[1]}, 'op-3'), {faces:[1], chainSource:'op-3'});
  assert.deepEqual(linkChains({chainSource:'op-3', faces:[1]}, ''), {faces:[1]});
  assert.deepEqual(featureChains({chains:[open3], chainSource:'x', openClosure:'join', features:['p']}), {features:['p']});
});

test('a side or offset the toolpath cannot take is shown and can be cleared', () => {
  const unsupported = capsOf(undefined, {chainKinds:['open', 'closed'], chainExtensions:true});
  assert.equal(unsupported.placement, false);
  for (const saved of [{...open3, side:'inside', offset:1}, {...loop4, offset:0}, {...open3, side:'on'}]) {
    const targets = {chains:[saved, loop4], faces:[1]};
    const items = itemsOf(targets, null);
    assert.equal(misplaced(unsupported, saved), true);
    assert.equal(misplaced(contour, saved), false);
    const opened = startDraft(items, 'chain', 0);
    assert.equal(ready(opened, unsupported), false, JSON.stringify(saved));
    const cleared = clearPlacement(opened);
    assert.equal('side' in cleared.chain || 'offset' in cleared.chain, false);
    assert.equal(ready(cleared, unsupported), true);
    // Everything else on the chain and the toolpath stays.
    const out = applyDraft(targets, items, cleared);
    assert.deepEqual(out.targets.chains, [{edges:saved.edges, closed:saved.closed, reversed:saved.reversed}, loop4]);
    assert.deepEqual(out.targets.faces, [1]);
  }
  // A chain with nothing placed is left as it is.
  const plain = pickChain(startDraft(itemsOf({}, null), 'chain'), open3);
  assert.equal(clearPlacement(plain), plain);
});

test('a planned path that leaves a field unset does not unset the draft', () => {
  let draft = pickChain(startDraft(itemsOf({}, null), 'chain'), {edges:['edge-4'], closed:false, reversed:true});
  draft = pickChain(draft, {edges:['edge-4', 'edge-5'], closed:false, reversed:undefined, startExtension:undefined});
  assert.equal(draft.chain.reversed, true);
  assert.equal('startExtension' in draft.chain, false);
});

test('placement is offered only where the host advertises it', () => {
  for (const flag of [undefined, false, 'true', 1]) assert.equal(capsOf(undefined, {chainKinds:['open'], chainPlacement:flag}).placement, false, String(flag));
  assert.equal(contour.placement, true);
  const draft = placeDraft(pickChain(startDraft(itemsOf({}, null), 'chain'), open3), 'on');
  assert.equal(ready(draft, contour), true);
  assert.equal(ready(draft, guide), false);
  assert.equal(ready(offsetDraft(pickChain(startDraft(itemsOf({}, null), 'chain'), open3), '1'), guide), false);
  assert.equal(placeDraft(draft, 'left'), null);
});

test('the side and offset are named for the chain shape, plus toward the chosen side', () => {
  const words = (c) => { const w = placementWords(c); return [w.sides.map(([, l]) => l).join('/'), w.side, w.offsetLabel, w.plus]; };
  assert.deepEqual(words({...loop4, side:'inside'}), ['Inside/Outside/Center', 'Inside', 'Chain offset', '+ inside']);
  assert.deepEqual(words({...loop4, side:'outside'}), ['Inside/Outside/Center', 'Outside', 'Chain offset', '+ outside']);
  assert.deepEqual(words({...loop4, side:'on'}), ['Inside/Outside/Center', 'Center', 'Centerline offset', '+ outside']);
  assert.deepEqual(words({...open3, side:'inside'}), ['Left/Right/Center', 'Left', 'Chain offset', '+ left']);
  assert.deepEqual(words({...open3, side:'outside'}), ['Left/Right/Center', 'Right', 'Chain offset', '+ right']);
  assert.deepEqual(words({...open3, side:'on'}), ['Left/Right/Center', 'Center', 'Centerline offset', '+ left']);
  // No side: no direction is claimed for the offset.
  assert.deepEqual(words({...open3, offset:2}), ['Left/Right/Center', null, 'Chain offset', null]);
});

test('side and offset are typed inline and kept exactly as typed', () => {
  const draft = pickChain(startDraft(itemsOf({}, null), 'chain'), loop4);
  const inside = placeDraft(draft, 'inside');
  assert.equal(inside.chain.side, 'inside');
  // The pressed side again clears it.
  assert.equal('side' in placeDraft(inside, null).chain, false);
  assert.ok(Object.is(offsetDraft(inside, '0').chain.offset, 0));
  assert.equal(offsetDraft(inside, '-1,25').chain.offset, -1.25);
  assert.equal('offset' in offsetDraft(offsetDraft(inside, '2'), ' ').chain, false);
  for (const bad of ['x', 'Infinity', '1e999']) assert.equal(offsetDraft(inside, bad), null, bad);
  // Choices are not picks: they leave the undo steps alone.
  assert.equal(offsetDraft(inside, '2').steps.length, draft.steps.length);
});

test('opening or closing a chain clears what its side meant; undo brings it back', () => {
  let draft = pickChain(startDraft(itemsOf({}, null), 'chain'), open3);
  draft = offsetDraft(placeDraft(extendDraft(draft, 'endExtension', '2'), 'inside'), '0.5');
  // A path change that keeps the chain open keeps every choice.
  const longer = pickChain(draft, {edges:[...open3.edges, 'edge-7'], closed:false, reversed:false});
  assert.deepEqual([longer.chain.side, longer.chain.offset, longer.chain.endExtension], ['inside', 0.5, 2]);
  assert.equal(longer.message, undefined);
  for (const closed of [closeDraft(longer, {edges:[...longer.chain.edges, 'edge-8'], closed:true}),
    pickChain(longer, {edges:[...longer.chain.edges, 'edge-8'], closed:true, reversed:false})]) {
    assert.equal(closed.chain.closed, true);
    for (const key of ['side', 'offset', 'startExtension', 'endExtension']) assert.equal(key in closed.chain, false, key);
    assert.match(closed.message, /cleared/);
    assert.deepEqual(undoPick(closed).chain, longer.chain);
  }
  // A chain with no side or offset closes without a word.
  const plain = closeDraft(pickChain(startDraft(itemsOf({}, null), 'chain'), open3), {edges:[...open3.edges, 'edge-8'], closed:true});
  assert.equal(plain.message, undefined);
  // Fields the editor does not know travel with the path.
  const extra = pickChain(pickChain(startDraft(itemsOf({}, null), 'chain'), {...loop4, tag:'kept'}), {...loop4, edges:['edge-0']});
  assert.equal(extra.chain.tag, 'kept');
});

test('opening a saved chain and applying it unchanged writes it back as it was', () => {
  for (const saved of [{...open3, offset:0}, {...loop4, side:'on', offset:0}, {...open3, startExtension:0, side:'outside'}, {...open3}]) {
    const targets = {...others, chains:[saved, loop4]};
    const items = itemsOf(targets, null);
    const out = applyDraft(targets, items, startDraft(items, 'chain', 0));
    assert.deepEqual(out.targets.chains, [saved, loop4], JSON.stringify(saved));
    assert.equal(ready(startDraft(items, 'chain', 0), contour), true);
  }
});

test('the commit says what it does', () => {
  const items = itemsOf({faces:[1], chains:[open3]}, null);
  assert.equal(commitLabel(startDraft(items, 'chain')), 'Add chain');
  assert.equal(commitLabel(startDraft(items, 'faces')), 'Add face set');
  assert.equal(commitLabel(startDraft(items, 'chain', 0)), 'Preview changes');
  assert.equal(commitLabel(startDraft(items, 'faces', 0)), 'Preview changes');
});

test('a placed chain reads its side and offset, never its ids', () => {
  const items = itemsOf({chains:[{...loop4, side:'inside', offset:0.5}, {...open3, side:'on', offset:-1}, {...open3, offset:0}]}, null);
  const labels = rowsOf(items).map((r) => rowLabel(r, contour, false));
  assert.deepEqual(labels, ['Closed chain · 4 edges · inside · offset +0.5 mm', 'Open chain · 3 edges · center · offset -1 mm', 'Open chain · 3 edges · offset 0 mm']);
  for (const label of labels) assert.doesNotMatch(label, /edge-|face-/);
});

// ---------- the draft's own pick history ----------

const path = (...n) => ({edges:n.map((i) => `edge-${i}`), closed:false, reversed:false});

test('replacing the last contour edge retains placement while following the new route', () => {
  const edges = [
    {id:'edge-4', vertices:[0, 1], points:[[0, 0, 0], [10, 0, 0]]},
    {id:'edge-8', vertices:[2, 3], points:[[0, 0, -4], [0, 10, -4]]},
  ];
  const original = {...path(4), reversed:true, waypoints:['edge-4'], side:'inside', offset:0, endExtension:2};
  const targets = {chains:[original, loop4]};
  const items = itemsOf(targets, null);
  const draft = startDraft(items, 'chain', 0);
  const remove = planEdgePick(edges, draft.chain, [], 'edge-4', true);
  const empty = pickChain(draft, remove.chain, contour);
  assert.equal(empty.chain, null);
  assert.equal(ready(empty, contour), false);
  assert.deepEqual(undoPick(empty).chain, original);
  const replacement = planEdgePick(edges, empty.chain, [], 'edge-8', true).chain;
  const updated = pickChain(redoPick(undoPick(empty)), replacement, contour);
  const expected = {...path(8), waypoints:['edge-8'], side:'inside', offset:0, endExtension:2};
  assert.deepEqual(updated.chain, expected);
  assert.deepEqual(redoPick(undoPick(updated)).chain, expected);
  assert.deepEqual(applyDraft(targets, items, updated).targets.chains, [expected, loop4]);
  assert.deepEqual(targets.chains[0], original);
});

test('repairing an unavailable chain retains only settings supported by the replacement', () => {
  const original = {...path(4), reversed:true, side:'outside', flipSide:true, offset:-1, startExtension:2};
  const items = itemsOf({chains:[original]}, null);
  const missing = startDraft(items, 'chain', 0, {edges:new Set(['edge-8'])});
  const repaired = pickChain(missing, path(8), contour);
  assert.deepEqual(repaired.chain, {...path(8), side:'outside', flipSide:true, offset:-1, startExtension:2});
  assert.equal(placementWords(repaired.chain).side, 'Left');
  assert.deepEqual(pickChain(missing, path(8), area).chain, path(8));
  const closed = pickChain(missing, loop4, contour);
  assert.deepEqual(closed.chain, loop4);
  assert.match(closed.message, /now closed/);
  assert.deepEqual(pickChain(undoPick(closed), path(8), contour).chain, repaired.chain);
});

test('a chain pick undone can be redone, a routed path as one step, until a new pick branches', () => {
  const items = itemsOf({chains:[loop4]}, null);
  const first = pickChain(startDraft(items, 'chain'), path(4));
  // One click that routes three edges is one step.
  const routed = pickChain(first, path(4, 5, 6, 7));
  const back = undoPick(routed);
  assert.deepEqual(back.chain.edges, ['edge-4']);
  assert.deepEqual([back.steps.length, back.redo.length], [1, 1]);
  const again = redoPick(back);
  assert.deepEqual(again.chain, routed.chain);
  assert.deepEqual([again.steps.length, again.redo.length], [2, 0]);
  // Undo to the start and forward again goes through every pick in order.
  const start = undoPick(undoPick(routed));
  assert.equal(start.chain, null);
  assert.equal(undoPick(start), start, 'nothing before the first pick');
  assert.deepEqual([redoPick(start).chain.edges, redoPick(redoPick(start)).chain.edges], [['edge-4'], routed.chain.edges]);
  assert.equal(redoPick(again), again, 'nothing after the last pick');
  // A new pick after an undo drops what was undone.
  const branched = pickChain(back, path(4, 3));
  assert.deepEqual(branched.redo, []);
  assert.equal(redoPick(branched), branched);
  assert.deepEqual(undoPick(branched).chain.edges, ['edge-4']);
  // Taking the last edge away is a pick too, and undoes and redoes.
  const emptied = pickChain(first, null);
  assert.equal(redoPick(undoPick(emptied)).chain, null);
  // The history is the draft's: applying writes the item as it stands, and
  // the next draft starts with none.
  const out = applyDraft({chains:[loop4]}, items, again);
  assert.deepEqual(out.targets, {chains:[loop4, routed.chain]});
  assert.deepEqual(applyDraft({chains:[loop4]}, items, back).targets.chains[1].edges, ['edge-4']);
  for (const draft of [startDraft(items, 'chain'), startDraft(items, 'faces'), startDraft(items, 'chain', 0)]) assert.deepEqual([draft.steps, draft.redo], [[], []]);
});

test('face picks undo and redo in order, toggles included; a refused click keeps the redo', () => {
  const items = itemsOf({faces:['a'], faceSetSizes:[1]}, null);
  const held = heldFaces(items, null);
  const seen = [];
  let draft = startDraft(items, 'faces');
  for (const click of [['c', 'd'], ['e'], ['c', 'd'], ['f']]) { draft = pickFaces(draft, click, held); seen.push(draft.faces); }
  assert.deepEqual(seen, [['c', 'd'], ['c', 'd', 'e'], ['e'], ['e', 'f']]);
  // All the way back, then all the way forward, through the same sets.
  const back = [];
  for (let i = 0; i < 4; i++) { draft = undoPick(draft); back.push(draft.faces); }
  assert.deepEqual(back, [['e'], ['c', 'd', 'e'], ['c', 'd'], []]);
  const forward = [];
  for (let i = 0; i < 4; i++) { draft = redoPick(draft); forward.push(draft.faces); }
  assert.deepEqual(forward, seen);
  // Two back: a face another set holds, or an empty click, is refused and
  // leaves the history whole.
  draft = undoPick(undoPick(draft));
  assert.equal(pickFaces(draft, ['a'], held), null);
  assert.equal(pickFaces(draft, [], held), null);
  assert.equal(draft.redo.length, 2);
  // Taking a face off is a pick: it branches.
  const off = pickFaces(draft, ['e'], held);
  assert.deepEqual([off.faces, off.redo], [['c', 'd'], []]);
});

test('choices made between undo and redo stay on the chain while it keeps its shape', () => {
  let draft = pickChain(startDraft(itemsOf({}, null), 'chain'), path(4));
  draft = pickChain(draft, path(4, 5, 6));
  draft = undoPick(draft);
  draft = offsetDraft(placeDraft(extendDraft(draft, 'startExtension', '2'), 'inside'), '0.5');
  // Choices are not picks: the undone pick is still there to redo.
  assert.equal(draft.redo.length, 1);
  const redone = redoPick(draft);
  assert.deepEqual(redone.chain, {...path(4, 5, 6), startExtension:2, side:'inside', offset:0.5});
  assert.deepEqual(undoPick(redone).chain, {...path(4), startExtension:2, side:'inside', offset:0.5});
});

test('reversing while picks are undone keeps their ends and side on the part when redone', () => {
  let draft = pickChain(startDraft(itemsOf({}, null), 'chain'), path(4));
  draft = pickChain(draft, path(4, 5));
  draft = pickChain(draft, path(4, 5, 6));
  draft = offsetDraft(placeDraft(extendDraft(draft, 'endExtension', '3'), 'inside'), '1');
  const before = onPart(draft.chain);
  draft = reverseDraft(undoPick(undoPick(draft)));
  assert.equal(draft.chain.reversed, true);
  draft = redoPick(redoPick(draft));
  assert.deepEqual(draft.chain.edges, path(4, 5, 6).edges);
  assert.equal(draft.chain.reversed, true);
  assert.deepEqual(onPart(draft.chain), before);
  assert.deepEqual([draft.chain.side, draft.chain.startExtension, draft.chain.endExtension], ['outside', 3, undefined]);
});

test('across closing and opening, undo and redo each bring back that shape’s own choices', () => {
  let open = pickChain(startDraft(itemsOf({}, null), 'chain'), open3);
  open = offsetDraft(placeDraft(extendDraft(open, 'endExtension', '2'), 'inside'), '0.5');
  const loop = {edges:[...open3.edges, 'edge-7'], closed:true};
  let closed = closeDraft(open, loop);
  assert.match(closed.message, /cleared/);
  closed = placeDraft(closed, 'outside');
  // Back to open: its own side, offset and extension, not the closed one's.
  let back = undoPick(closed);
  assert.deepEqual(back.chain, open.chain);
  assert.equal(back.message, undefined);
  back = placeDraft(back, 'on');
  // Forward to closed: the side chosen on it then, no extension.
  const again = redoPick(back);
  assert.deepEqual(again.chain, {...loop, reversed:false, side:'outside'});
  assert.equal(again.message, undefined);
  // And back again: the open chain as it was left, centred.
  assert.deepEqual(undoPick(again).chain, {...open3, endExtension:2, side:'on', offset:0.5});
  // Auto close after an undo is a new pick: it branches.
  assert.deepEqual(closeDraft(back, loop).redo, []);
});

test('receiver settings follow edge identity through reorder, reversal and reset', () => {
  const linked = {chainSource:'op-2', stockChains:others.stockChains};
  const original = itemsOf(linked, [open3, loop4]);
  const first = reverseRow(linked, original, 0).targets;
  assert.equal(first.chainSource, 'op-2');
  assert.equal(first.chains, undefined);
  assert.equal(first.chainUses[0].reversed, true);
  const swapped = itemsOf(first, [loop4, reversedChain(open3)]);
  assert.deepEqual(reverseRow(first, swapped, 1).targets, linked);
  const edited = {...startDraft(original, 'chain', 1), chain:{...loop4, side:'outside', offset:.25}};
  const setting = applyDraft(linked, original, edited).targets;
  assert.equal(setting.chainUses[0].offset, .25);
  assert.deepEqual(setting.chainUses[0].edges, loop4.edges);
  assert.deepEqual(linkChains(setting, 'op-3'), {...linked, chainSource:'op-3'});
  assert.match(applyDraft(setting, original, {...edited, chain:open3}).error, /source toolpath/);
});

test('reuse picks only authored face membership and leaves independent edits', async () => {
  const {faceSources} = await import('../src/lib/reuseFaces.ts');
  const setup = {ops:[
    {id:'a', name:'First', targetsAuthored:true, targets:{faces:[7,8,9],faceSetSizes:[2,1]}},
    {id:'b', name:'Coverage', targetsAuthored:false, targets:{faces:[12]}},
    {id:'c', name:'Receiver', targetsAuthored:true, targets:{faces:[14]}}
  ]};
  const group = {selector:{faces:[23,27]},role:'avoid',params:{additionalClearance:.3}};
  const setups = [setup,{ops:[
    {id:'d',name:'Second', targetsAuthored:true, targets:{faceContours:{faces:['face-8','face-7']}}, groupOverrides:[group]}
  ]}];
  const sets = faceSources(setups, 'c');
  assert.deepEqual(sets.map(s => s.faces), [[7,8],[9],[23,27]]);
  assert.deepEqual(faceSources(setups, 'c', new Set(['7', '8', '9', '23'])).map(s => s.faces), [[7,8],[9]]);
  const draft = pickFaces(startDraft(itemsOf({}, []),'faces'), sets[2].faces, new Set());
  group.selector.faces.pop();
  assert.deepEqual(applyDraft({}, itemsOf({}, []),draft), {targets:{faces:[23,27]}});
  assert.equal(undoPick(draft).faces.length, 0);
});

test('a boundary limits one floor and explicitly replaces several floors, regardless of grouping', () => {
  const keep = {stockChains:[open3]};
  for (const grouping of [{}, {faceSetSizes:[1,2]}]) {
    const targets = {...keep, faces:[3,5,7], ...grouping};
    const items = itemsOf(targets, [], 1);
    const draft = pickChain(startDraft(items, 'chain'), loop4);
    assert.equal(commitLabel(draft, targets), 'Replace faces');
    assert.ok(replacesGeometry(draft, targets));
    assert.deepEqual(applyDraft(targets, items, draft), {targets:{...keep, chains:[loop4]}});
    assert.deepEqual(linkChains(targets, 'other', items), {...keep, chainSource:'other'});
    assert.deepEqual(sceneOf(items, {draft:null}).saved.faces, [3,5,7]);
    const changed = {...targets, faces:[3,6,7]};
    assert.deepEqual(applyDraft(changed, itemsOf(changed, [], 1), draft), {error:CHANGED});
    const mixed = itemsOf(targets, []);
    assert.deepEqual(applyDraft(targets, mixed, pickChain(startDraft(mixed, 'chain'), loop4)),
      {targets:{...targets, chains:[loop4]}});
  }
  const single = {...keep, faces:[9]};
  const items = itemsOf(single, [], 1);
  const limit = pickChain(startDraft(items, 'chain'), loop4);
  assert.equal(commitLabel(limit, single), 'Limit face');
  assert.deepEqual(applyDraft(single, items, limit), {targets:{...single, chains:[loop4]}});
});

test('adding tangent ends to a bounded floor requires explicitly replacing its local or linked contours', () => {
  for (const source of [{chains:[loop4]}, {chainSource:'previous', chainUses:[{edges:[2]}]}]) {
    const target = {faces:[4], ...source};
    const items = itemsOf(target, [loop4], 1);
    const initial = startDraft(items, 'faces', 0);
    const draft = pickFaces(initial, [6,8], heldFaces(items, initial));
    assert.equal(commitLabel(draft, target), source.chainSource ? 'Replace linked contours' : 'Replace contours');
    assert.ok(replacesGeometry(draft, target));
    assert.deepEqual(applyDraft(target, items, draft), {targets:{faces:[4,6,8]}});
    assert.deepEqual(applyDraft(target, items, undoPick(draft)), {targets:target});
    const changed = {faces:[4], chainSource:'other'};
    assert.deepEqual(applyDraft(changed, itemsOf(changed, [loop4], 1), draft), {error:CHANGED});
  }
});

test('switching away from Face Contours stages a replacement, never an addition to the resolved loops', () => {
  const targets = {faceContours:{faces:[5], loops:'inner'}, stockChains:[loop4]};
  const items = itemsOf(targets, [loop4, open3]);
  for (const kind of ['faces', 'chain']) {
    const empty = startDraft(items, kind);
    assert.ok(applyDraft(targets, items, empty).error);
    assert.deepEqual(sceneOf(items, {draft:empty}).saved.chains, []);
    assert.deepEqual([...heldEdges(items, empty)], []);
    const next = kind === 'faces' ? pickFaces(empty, [5,7], heldFaces(items, empty)) : pickChain(empty, loop4);
    assert.ok(replacesGeometry(next, targets));
    assert.equal(commitLabel(next, targets), 'Replace Face Contours');
    assert.deepEqual(applyDraft(targets, items, next).targets, {stockChains:[loop4],
      ...(kind === 'faces' ? {faces:[5,7]} : {chains:[loop4]})});
    assert.ok(applyDraft(targets, items, undoPick(next)).error);
    for (const changed of [{}, {faceContours:{faces:[5], loops:'all'}}, {...targets, chainSource:'new'}])
      assert.deepEqual(applyDraft(changed, itemsOf(changed, []), next), {error:CHANGED});
    assert.deepEqual(sceneOf(items, {draft:null}).saved.chains, [loop4,open3]);
    assert.deepEqual(targets.faceContours, {faces:[5], loops:'inner'});
  }
});

test('a wall run replaces one saved Face Contours recipe explicitly and can undo back to the selected face', () => {
  const targets = {faceContours:{faces:[5], loops:'outer'}, stockChains:[loop4]};
  const items = itemsOf(targets, [loop4]);
  const face = startDraft(items, 'faceContours');
  const chain = {...open3, side:'inside'};
  const wall = pickWallRun(face, chain);
  assert.equal(wall.kind, 'chain');
  assert.equal(commitLabel(wall, targets), 'Replace Face Contours');
  assert.deepEqual([...heldEdges(items,wall)], []);
  assert.deepEqual(sceneOf(items,{draft:wall}).saved.chains, []);
  const restored = undoPick(wall);
  assert.equal(restored.kind, 'faceContours');
  assert.deepEqual(restored.faces, [5]);
  assert.deepEqual(applyDraft(targets,items,restored).targets, targets);
  const again = redoPick(restored);
  assert.deepEqual(applyDraft(targets,items,again).targets, {stockChains:[loop4], chains:[chain]});
  const changed = {...targets, faceContours:{faces:[6], loops:'outer'}};
  assert.deepEqual(applyDraft(changed,itemsOf(changed, [loop4]),again), {error:CHANGED});
});

test('the closure method travels with the open draft, including a local linked use', () => {
  const targets = {chains:[open3], openClosure:'closest'};
  const items = itemsOf(targets, null);
  const draft = reverseDraft({...startDraft(items, 'chain', 0), openClosure:'parallel'});
  assert.deepEqual(applyDraft(targets, items, draft).targets, {chains:[{...open3, reversed:true}], openClosure:'parallel'});
  assert.equal(targets.openClosure, 'closest');
  const linked = {chainSource:'source'};
  const borrowed = itemsOf(linked, targets.chains);
  const local = {...startDraft(borrowed, 'chain', 0), openClosure:'join'};
  assert.equal(applyDraft(linked, borrowed, local).targets.openClosure, 'join');
  assert.deepEqual(linked, {chainSource:'source'});
});
