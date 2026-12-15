// Closed loops bound the stock or restrict hole centers. A click takes the loop at the cursor and adds
// it at once. Face sets and edge chains a toolpath cuts are picked in the
// Geometry tab's list (geometry.ts).
import { limitLoops, withLimitLoops } from '../lib/loopTargets.ts';
import { axialSettings, withAxialSettings } from '../lib/axialSelection.ts';
import { api } from '../api.ts';
import { chainPath, rimAt } from '../../contracts/chains.js';
import { scopeOf } from '../../contracts/construct.js';
import { S } from './state.ts';
import { previewEdit } from './preview.ts';
import { ladderOf, pickName, targetsOf } from './picking.ts';
import { num } from '../lib/format.ts';
import { update } from './view.ts';

// The stock-contour picker of this toolpath, while it takes clicks.
export function activeChain(op: any) {
  return op && S.chain?.op === op.id ? S.chain : null;
}

// Another pick takes the clicks: picking stock contours stops.
export function pauseChain() {
  S.chain = null;
}

// The loop a click takes, and the face it is the rim of. Over a face, an
// edge of that face gives the rim through it; an edge of another face, or
// none, gives the face's outer rim. A rim seen edge-on belongs to whichever
// of its faces has area in plan: a wall's own rim would bound nothing.
function loopAt(ladder: any, edge: any, face: any) {
  const flat = (f: any) => ladder.box({faces:[f]}) != null;
  const sides = (edge?.faces ?? []).filter((f: any) => ladder.faceOf.get(f)?.wires && flat(f));
  const level = face != null && flat(face);
  const on = !level ? sides[0] : sides.includes(face) ? face : null;
  if (edge && on != null) return {path:rimAt(ladder.edges, on, edge, ladder.faceOf.get(on).wires), face:on};
  if (face == null) throw Error('Point at a face or an edge of the part.');
  if (!level) throw Error('A wall bounds no area. Point at a floor or a rim edge.');
  const ids = ladder.outline({faces:[face]});
  if (!ids) throw Error('This face has no closed rim.');
  return {path:chainPath(ladder.edges, ids), face};
}

// What a click would take here, or null.
export function loopPreview(op: any, edge: any, face: any) {
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  try { return ladder && loopAt(ladder, edge, face); } catch { return null; }
}

// A loop's name: the recognized feature it outlines, else its size in
// plan and, when it lies level, its height.
export function loopName(setup: string | null, chain: any) {
  const ladder = ladderOf(setup);
  if (!ladder) return null;
  const named = ladder.loopName(chain.edges);
  if (named && !S.manifest!.feature(named.kind).generic) return pickName(named);
  const box = ladder.box({edges:chain.edges});
  if (!box) return null;
  const zs = chain.edges.flatMap((id: string) => ladder.edges.find((e: any) => e.id === id)?.points.map((p: number[]) => p[2]) ?? []);
  const level = zs.length && Math.max(...zs) - Math.min(...zs) < 1e-3 ? ` at Z ${num(zs[0], 2)}` : '';
  return `Loop ${num(box.maxX - box.minX, 1)} × ${num(box.maxY - box.minY, 1)} mm${level}`;
}

// Add the highlighted loop to the active boundary.
export function chainPick(op: any, edge: any, face: any, chosen: any = null) {
  const picker = S.chain;
  if (!picker || picker.saving) return;
  let path;
  try { path = chosen ?? loopAt(ladderOf(S.doc.opSetup.get(op.id)), edge, face).path; } catch (error: any) {
    picker.message = error.message;
    update();
    return;
  }
  const targets = targetsOf(op);
  const loops = limitLoops(targets, picker.role);
  if (loops.some((c: any) => c.edges.length === path.edges.length && c.edges.every((id: string) => path.edges.includes(id)))) {
    picker.message = 'This loop is already picked.';
    update();
    return;
  }
  picker.saving = true;
  picker.message = '';
  update();
  const selection = picker.role === 'holeCenters' && !targets.axial
    ? withAxialSettings(targets, axialSettings(targets, scopeOf(S.manifest, op.kind).filter))
    : targets;
  const next = withLimitLoops(selection, picker.role, [...loops, path]);
  void previewEdit(picker.role === 'holeCenters' ? 'Add hole boundary' : 'Add stock contour', (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets:next}}])).then(() => {
    if (S.chain !== picker) return;
    picker.saving = false;
    update();
  });
}
