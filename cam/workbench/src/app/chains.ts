// Edge chains and loops picked on the part for a toolpath: the draft being
// drawn, its actions, and saving it to the toolpath's targets.
import { hasPlan } from '../../contracts/status.js';
import { api } from '../api.ts';
import { chainPath, chainsFor, overrideChains, rimAt, rimRanges } from '../../contracts/chains.js';
import { S, toast, viewport } from './state.ts';
import { enqueue } from './session.ts';
import { edgeLines, ladderOf, pickName, setTargets, showChain, targetsOf } from './picking.ts';
import { withPending } from './edits.ts';
import { num } from '../lib/format.ts';
import { update } from './view.ts';
import type { Job } from '../types.ts';

export function activeChain(op: any) {
  return op && S.chain?.op === op.id && !S.chain.paused ? S.chain : null;
}

export function displayedChain(op: any) {
  if (activeChain(op)) return S.chain.path;
  return op && S.chainFocus?.op === op.id ? chainsFor(withPending(op))[S.chainFocus.index] : null;
}

// An asynchronous plan may refuse a previously accepted edit. Restore that
// exact saved chain as an edit draft only while the same revision is in view.
export function checkChainReview(job: Job) {
  const review = S.chainReview;
  if (!review) return;
  if (job.rev === review.rev && !hasPlan(job) && !job.planError) return;
  S.chainReview = null;
  const op = S.doc.ops.get(review.draft.op);
  if (job.rev !== review.rev || !op?.refusal || S.selected !== op.id || S.chain) return;
  const current = chainsFor(op)[review.index];
  if (!current) return;
  S.chain = {...review.draft, paused:Boolean(S.live || S.valuePick || S.orientPick), index:review.index, path:current, original:JSON.stringify(current),
    message:op.refusal.title || op.reason || 'The planner refused this chain.'};
  if (!S.chain.paused) showChain(S.chain.path);
}

export function pauseChain() {
  S.chainFocus = null;
  // Loop picking with nothing in hand just stops; a draft waits to resume.
  if (S.chain?.mode === 'loop' && !S.chain.path && !S.chain.saving) S.chain = null;
  if (S.chain) S.chain.paused = true;
  viewport.setLines();
}

export function chainAction(op: any, name: string, data: any = {}) {
  S.chainReview = null;
  const targets = targetsOf(op);
  const chains = [...chainsFor({...op, targets})];
  const index = Number(data.index);
  const spec = S.manifest!.kind(op.kind)?.schema?.targets;
  S.chainFocus = null;
  if (name === 'chain-link' || name === 'chain-detach') {
    if (name === 'chain-detach' && !chains.length) return;
    const next = name === 'chain-detach' ? overrideChains(targets, chains) : {...targets, chainSource:data.value};
    if (name === 'chain-link') delete next.chains;
    if (name === 'chain-link' && !data.value) delete next.chainSource;
    S.chain = null;
    viewport.setLines();
    setTargets(op, next);
    return;
  }
  if (name === 'chain-feature' || name === 'chain-clear') {
    const next = {...targets};
    delete next.chains;
    delete next.openClosure;
    delete next.chainSource;
    S.chain = null;
    viewport.setLines();
    if (name === 'chain-clear') void enqueue('Restore automatic target selection', (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets:null}}]));
    else setTargets(op, next);
    return;
  }
  if (name === 'chain-show') {
    pauseChain();
    S.valuePick = S.orientPick = S.live = null;
    const chain = chains[index];
    if (chain) {
      S.chainFocus = {op:op.id, index};
      showChain(chain, [], true);
      update();
    }
    return;
  }
  if (name === 'chain-remove' || name === 'chain-reverse') {
    if (!chains[index]) return;
    if (name === 'chain-remove') chains.splice(index, 1);
    else {
      chains[index] = {...chains[index], reversed:!chains[index].reversed};
      S.chainFocus = {op:op.id, index};
      showChain(chains[index]);
    }
    setTargets(op, overrideChains(targets, chains));
    return;
  }
  if (name === 'chain-closure' && spec?.chainClosures?.includes(data.value)) {
    setTargets(op, {...targets, openClosure:data.value});
    return;
  }
  if (name === 'chain-extension' && S.chain?.path && !S.chain.path.closed && spec?.chainExtensions) {
    const value = Number(data.value);
    if (!['startExtension', 'endExtension'].includes(data.key) || !Number.isFinite(value) || value < 0) {
      toast('Enter a finite, nonnegative extension in mm.', true);
      update();
      return;
    }
    S.chain.path = {...S.chain.path, [data.key]:value};
  } else if (name === 'chain-start' || name === 'chain-edit' || name === 'chain-pick-style') {
    S.valuePick = S.live = S.orientPick = null;
    S.cutLive = op.id;
    const editIndex = name === 'chain-edit' ? index : name === 'chain-pick-style' ? S.chain?.index : undefined;
    const path = name === 'chain-edit' ? chains[editIndex!] : null;
    const mode = data.value ?? (spec?.chainKinds?.includes('closed') ? 'loop' : 'manual');
    S.chain = {op:op.id, index:editIndex, mode, path, message:'',
      original:editIndex == null ? null : JSON.stringify(chains[editIndex])};
  } else if (name === 'chain-resume' && S.chain?.op === op.id) {
    S.chain.paused = false;
    S.valuePick = S.live = S.orientPick = null;
  } else if (name === 'chain-cancel') {
    S.chain = null;
  } else if (name === 'chain-join' && S.chain?.path && !S.chain.path.closed) {
    S.chain.join = !S.chain.join;
  } else if (name === 'chain-arc' && S.chain?.ranges?.length > 1) {
    S.chain.invalid = false;
    S.chain.arc = 1 - S.chain.arc;
    setRange(op);
  } else if (name === 'chain-apply' && S.chain?.op === op.id && S.chain.path && S.chain.into === 'stock') {
    // A stock contour: the loop stands in for the stock outline.
    const draft = S.chain;
    if (!draft.path.closed) return;
    const stockChains = [...(targets.stockChains ?? []), draft.path];
    draft.saving = true;
    update();
    void enqueue('Add stock contour', (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets:{...targets, stockChains}}}])).then((result) => {
      if (S.chain !== draft) return;
      S.chain = result ? {op:op.id, mode:'loop', into:'stock', path:null, message:''} : draft;
      draft.saving = false;
      showChain(null);
      update();
    });
    return;
  } else if (name === 'chain-apply' && S.chain?.op === op.id && S.chain.path) {
    const path = S.chain.path;
    if (S.chain.invalid) return;
    if (!spec?.chainKinds?.includes(path.closed ? 'closed' : 'open')) return;
    if (S.chain.index == null) chains.push(path);
    else {
      if (JSON.stringify(chains[S.chain.index]) !== S.chain.original) {
        toast('This chain changed during the edit. Cancel and pick it again.', true);
        return;
      }
      chains[S.chain.index] = path;
    }
    const draft = S.chain;
    draft.saving = true;
    draft.message = 'Saving chain…';
    const next = overrideChains(targets, chains);
    // Closing an open chain joins its ends with a line.
    if (draft.join && spec.chainClosures?.includes('join')) next.openClosure = 'join';
    update();
    void enqueue('Save edge chain', async (id) => {
      try { return await api.commands(id, [{action:'edit', target:op.id, body:{targets:next}}]); }
      catch (error: any) { draft.message = error.message; throw error; }
    }).then((result) => {
      if (S.chain !== draft) return;
      draft.saving = false;
      if (result) {
        // The next click starts another loop or chain of the same kind.
        S.chain = draft.mode !== 'range' && draft.index == null ? {op:op.id, mode:draft.mode, path:null, message:''} : null;
        showChain(null);
        S.chainReview = {rev:result.rev, index:draft.index ?? chains.length - 1, draft};
        checkChainReview(S.job!);
      }
      update();
    });
    return;
  }
  showChain(S.chain?.path);
  update();
}

function setRange(op: any) {
  const draft = S.chain;
  const ids = draft.ranges[draft.arc];
  // Open ranges run from the first picked edge toward the last.
  const canonical = chainPath(ladderOf(S.doc.opSetup.get(op.id)).edges, ids);
  draft.path = withChainExtensions({...canonical, reversed:!canonical.closed && canonical.edges[0] !== ids[0]}, draft.path);
  draft.message = '';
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

// What a click in loop mode would take here, or null.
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

function withChainExtensions(path: any, previous: any) {
  if (path.closed || !previous) return path;
  for (const key of ['startExtension', 'endExtension']) if (previous[key]) path[key] = previous[key];
  return path;
}

export function chainPick(op: any, edge: any, face: any, chosen: any = null) {
  const draft = S.chain;
  if (draft.saving) return;
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  const edges = ladder?.edges ?? [];
  const wires = ladder?.faceOf.get(face)?.wires;
  if (!edge && draft.mode !== 'loop') { draft.invalid = true; draft.message = 'Pick a visible edge.'; update(); return; }
  try {
    draft.invalid = false;
    if (draft.mode === 'range') {
      if (!draft.rim) {
        draft.rim = rimAt(edges, face, edge, wires).edges;
        draft.first = edge.id;
        draft.message = 'First edge of the range';
      } else {
        draft.ranges = rimRanges(draft.rim, draft.first, edge.id);
        draft.arc = 0;
        setRange(op);
      }
    } else if (draft.mode === 'loop') {
      const path = chosen ?? loopAt(ladder, edge, face).path;
      const saved = chainsFor(withPending(op)).some((c: any) => c.edges.length === path.edges.length && c.edges.every((id: string) => path.edges.includes(id)));
      if (saved) { draft.message = 'This loop is already picked.'; update(); return; }
      draft.path = path;
      draft.message = '';
      // A loop is whole as clicked: it joins the toolpath straight away.
      if (draft.index == null) { chainAction(op, 'chain-apply', {}); return; }
    } else {
      // A picked run leaves again when clicked; otherwise what it adds joins the chain.
      const ids = draft.path?.edges ?? [];
      const run = edge.edges ?? [edge.id];
      const build = (add: string[]) => {
        const next = add.every((id) => ids.includes(id)) ? ids.filter((id: string) => !add.includes(id)) : [...ids, ...add.filter((id) => !ids.includes(id))];
        return next.length ? withChainExtensions({...chainPath(edges, next), reversed:draft.path?.reversed ?? false}, draft.path) : null;
      };
      try { draft.path = build(run); } catch (error) { if (run.length === 1) throw error; draft.path = build([edge.id.replace(/^chain:/, '')]); }
      if (draft.path?.closed) draft.join = false;
      draft.message = '';
    }
  } catch (error: any) {
    draft.invalid = true;
    draft.message = error.message;
  }
  showChain(draft.path, draft.path ? [] : edgeLines({edges:draft.first ? [draft.first] : []}));
  update();
}
