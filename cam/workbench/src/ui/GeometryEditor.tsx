// One selection of the Geometry tab, under the name its workflow gives it:
// the face sets and edge chains a toolpath cuts, each lit on the part while
// pointed at, opened by its name or taken away on its own. A choice starts one
// new item, of a kind the workflow offers; it is picked on the part in its
// own colour, under the list, and joins the toolpath only when added. Saved
// items stay listed even where the workflow adds none. Controlled: the state
// and every transition live in lib/geometryEdit.ts, and the app picks,
// saves and draws.
import '../styles/geometry.css';
import { useId } from 'preact/hooks';
import type { Closure } from '../lib/chainRoute.ts';
import type { selectionMeaning } from '../lib/geometryFlow.ts';
import { faceKey, applyDraft, clearPlacement, closeDraft, commitLabel, copyChains, contourPickLabels, directed, draftParts, emptyContourPick, extendDraft, featureChains, linkChains,
  flipChainSide, flipDraftSide, heldFaces, loopLabels, misplaced, offsetDraft, pickFaces, placeDraft, placementWords, ready, redoPick, removeRow, reverseDraft, reverseRow, rowLabel, rowParts, rowsOf, startDraft, takesChain,
  replacesFaces, sectorAngle, undoPick, withClosure, wrappedExtent, type SeatCompletion, type WrappedEnds,
  type Caps, type Chain, type ContourPick, type Draft, type Editor, type ExtensionKey, type FaceId, type Items, type Known, type LoopFilter, type Row, type TargetEdit } from '../lib/geometryEdit.ts';
import { hasChainSource } from '../../contracts/chains.js';
import { Required, configField } from './Config.tsx';
import { Icon, IconButton, NumberBox, cx } from './kit.tsx';

// What pointing at a row or a choice shows on the part: a saved item, or
// the route Auto close would take.
export interface GeometryHover {
  faces?: FaceId[], chain?: Chain, faceContours?: boolean, closing?: boolean, limit?: 'stock' | 'limit',
}

export interface GeometryEditorProps {
  targets: any, items: Items, caps: Caps, editor: Editor, known?: Known,
  // Toolpaths whose chains this one can use (contracts/chains.js chainSources).
  sources?: {id: string, label: string}[],
  faceSources?: import('../lib/reuseFaces.ts').FaceSource[],
  // The routes Auto close can take for an open draft.
  closures?: Closure[],
  wallRuns?: Chain[],
  onWallRun?: (run: Chain) => void,
  onWallPicking?: (enabled: boolean) => void,
  // The additional coplanar faces available as a single pick.
  coplanar?: FaceId[],
  seats?: SeatCompletion, ends?: WrappedEnds,
  boundary?: {error?:string, pending?:boolean} | null,
  saving?: boolean, picking?: boolean, onResume?: () => void,
  chainRoles?: readonly string[],
  chainTitle?: string,
  meaning?: ReturnType<typeof selectionMeaning>,
  faceDetail?: (ids: readonly FaceId[]) => string | null,
  onContourPick?: (mode: ContourPick) => void,
  onEditor: (next: Editor) => void,
  onLoops: (loops: LoopFilter) => void,
  // A change to the targets; `applied` is the draft it saves, if any.
  onTargets: (edit: TargetEdit & {applied?: Draft}) => void,
  onHover: (hover: GeometryHover | null) => void,
}

type DraftActionsProps = Pick<GeometryEditorProps,
  'targets' | 'items' | 'caps' | 'editor' | 'seats' | 'boundary' | 'saving' | 'onEditor' | 'onTargets' | 'onHover'> & {onAlign?: () => void, staleAlignment?: boolean};

// The action row is outside the scrolling Geometry panel. Keep the draft's
// target edit here, including the explicit choice between partial and full seats.
export function GeometryDraftActions(p: DraftActionsProps) {
  const {targets, items, caps, editor, seats, saving} = p;
  const draft = editor.draft;
  if (!draft) return null;
  const partial = seats && extentOf(seats);
  const apply = (complete = false) => {
    const next = complete && seats ? pickFaces(draft, seats.extra, heldFaces(items, draft)) : draft;
    const set = (next: Draft) => p.onEditor({...editor, draft:next});
    if (!next) { set({...draft, message:'In another face set'}); return; }
    const result = applyDraft(targets, items, next);
    if ('error' in result) set({...next, message:result.error});
    else {
      // Keep the submitted pick available for undo if the save is refused.
      if (next !== draft) set(next);
      p.onTargets({...result, applied:next});
    }
  };
  const cancel = () => { p.onHover(null); p.onEditor({...editor, draft:null}); };
  const showFull = () => p.onHover({faces:seats!.extra});
  const hideFull = () => p.onHover(null);
  return <fieldset class="geometry-confirm" aria-label="Geometry selection" disabled={saving}
    onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); cancel(); } }}>
    <span class="geometry-confirm-state" role="status">{saving ? 'Saving selection…' : p.staleAlignment ? 'Job changed. Pick the floor again.' : draft.alignment
      ? `Proposed floor · Face ${faceKey(draft.alignment.face)}` : 'Selection pending'}</span>
    <div class="acts">
      <button type="button" class="btn quiet" onClick={cancel}>Cancel</button>
      {draft.alignment ? <button type="button" class="btn primary" disabled={!p.onAlign}
        onClick={p.onAlign}>{draft.alignment.replace ? 'Align tool and replace floor' : 'Align tool and use this floor'}</button>
      : partial ? <>
        <button type="button" class="btn" onClick={() => apply()}>Use {partial.partial} only</button>
        <button type="button" class="btn" onClick={() => apply(true)}
          onPointerEnter={showFull} onPointerLeave={hideFull} onFocus={showFull} onBlur={hideFull}>Use full 360°</button>
      </> : <button type="button" class="btn primary" disabled={!ready(draft, caps) || Boolean(p.boundary?.pending || p.boundary?.error)} onClick={() => apply()}>{commitLabel(draft, targets)}</button>}
    </div>
  </fieldset>;
}

const CLOSURES: Record<string, string> = {tangent:'Tangent', closest:'Closest boundary', parallel:'Parallel', join:'Join the ends'};

function itemRole(p: GeometryEditorProps, kind: Row['kind'], index: number) {
  if (kind === 'chain') return p.chainRoles?.[index] ?? p.chainTitle ?? p.meaning?.boundary;
  if (kind === 'faceContours') return p.meaning?.boundary;
  const name = p.meaning?.name;
  if (!name) return;
  return p.items.faceSets.length > 1 ? `${name} set ${index + 1}` : name;
}

export function GeometryEditor(p: GeometryEditorProps) {
  const {targets, items, caps, editor, known = {}, sources = [], saving} = p;
  const draft = editor.draft;
  const busy = Boolean(draft || saving);
  const rows = rowsOf(items, known);
  const joined = targets?.openClosure === 'join';
  const head = useId();
  const setDraft = (next: Draft | null) => p.onEditor({...editor, draft:next});
  const edit = (row: Row) => { p.onHover(null); setDraft(startDraft(items, row.kind, row.index, known)); };
  const editing = (row: Row) => draft?.index === row.index && (draft.kind === row.kind || draft.fromFaceContours && row.kind === 'faceContours');
  const chains = !items.faceContours && caps.chains.length > 0;
  const openSaved = rows.find((r) => r.kind === 'chain' && !r.chain!.closed);
  const openDraft = draft?.chain && !draft.chain.closed;
  const copy = Boolean(items.link && items.chains.length);
  // A guided surface keeps its faces when its two explicit guides are cleared.
  const guided = p.meaning?.purpose === 'guidedSurface';
  const clearChains = items.origin === 'own' && (guided || hasChainSource(targets));
  const reset = Boolean(items.link) || !items.faceContours && !p.chainRoles && items.chains.length > 1;
  const save = (next: any) => p.onTargets({targets:next});
  if (!rows.length && !draft && !items.link && (!chains || sources.length === 0)) return null;
  return <section class="geo">
    {rows.length > 0 && <div class="geo-head">
      <span class="grow" />
      <IconButton icon="eye" small label={editor.hideSaved ? 'Show existing' : 'Hide existing'} pressed={editor.hideSaved}
        onClick={() => p.onEditor({...editor, hideSaved:!editor.hideSaved})} />
    </div>}
    {rows.length > 0 && <ul class="geo-items">
      {rows.map((row) => editing(row)
        ? <DraftRow key={`${row.kind}${row.index}`} {...p} draft={draft!} row={row} />
        : <SavedRow key={`${row.kind}${row.index}`} row={row} joined={joined} caps={caps} busy={busy}
          role={itemRole(p, row.kind, row.index)}
          face={row.kind === 'faces' && row.faces && !row.missing ? p.faceDetail?.(row.faces) : undefined}
          onHover={p.onHover} onEdit={() => edit(row)} onReverse={() => {
            if (caps.closures.length) { p.onHover(null); setDraft(reverseDraft(startDraft(items, 'chain', row.index, known))); return; }
            const e = reverseRow(targets, items, row.index, caps.contourSide ? flipChainSide : undefined); if (e) p.onTargets(e); }}
          onRemove={(p.chainRoles || items.link) && row.kind === 'chain' ? undefined : () => { p.onHover(null); p.onTargets(removeRow(targets, items, row)); }} />)}
    </ul>}
    {!draft && <AddCoplanar {...p} />}
    {!draft && p.ends && <EndSelection {...p} ends={p.ends} />}
    {!draft && p.seats && <CompleteSeats {...p} seats={p.seats} />}
    {draft && !rows.some(editing) && <DraftRow {...p} draft={draft} row={null} />}
    {(chains && sources.length > 0 || items.link) && <div class="fld">
      <label for={`${head}-from`}>{replacesFaces(items) ? 'Replace faces with chains from' : 'Chains from'}</label>
      <select id={`${head}-from`} class="input" value={items.link ?? ''} disabled={busy}
        onChange={(e) => { const v = (e.currentTarget as HTMLSelectElement).value; if (v || items.link) save(linkChains(targets, v, items)); }}>
        <option value="">This toolpath</option>
        {sources.map((s) => <option key={s.id} value={s.id}>{s.label}</option>)}
        {items.link && !sources.some((s) => s.id === items.link) && <option value={items.link}>Missing toolpath</option>}
      </select>
    </div>}
    {(copy || clearChains || reset) && <div class="acts">
      {items.link && targets?.chainUses?.length > 0 && <button type="button" class="btn small quiet" disabled={busy} onClick={() => save(linkChains(targets, items.link!))}>Reset local chain settings</button>}
      {copy && <button type="button" class="btn small quiet" disabled={busy} onClick={() => save(copyChains(targets, items))}>Make local copy</button>}
      {clearChains && chains && <button type="button" class="btn small quiet" disabled={busy} onClick={() => save(featureChains(targets))}>{guided ? 'Clear guides' : 'Use feature geometry'}</button>}
      {reset && <button type="button" class="btn small quiet" disabled={busy} onClick={() => p.onTargets({targets:null})}>Clear selection</button>}
    </div>}
    {(openDraft || !draft && openSaved) && caps.closures.length > 0 && <div class="fld">
      <label for={`${head}-ends`}>Open ends</label>
      <select id={`${head}-ends`} class="input" value={draft?.openClosure ?? targets?.openClosure ?? caps.closures[0]} disabled={saving}
        onChange={(e) => {
          const next = withClosure(targets, caps, (e.currentTarget as HTMLSelectElement).value);
          if (next) setDraft({...(draft ?? startDraft(items, 'chain', openSaved!.index, known)), openClosure:next.openClosure, message:undefined});
        }}>
        {caps.closures.map((key) => <option key={key} value={key}>{CLOSURES[key] ?? key}</option>)}
      </select>
    </div>}
    {p.boundary && <p class={cx('geo-boundary', p.boundary.error && 'refused')} role="status">
      {p.boundary.error || (p.boundary.pending ? 'Resolving boundary…' :
        (draft?.openClosure ?? targets?.openClosure) === 'join'
          ? 'Teal shows the joined area and closing segments before tool offsets.'
          : 'Teal shows the selected stock side and closing segments before tool offsets.')}
    </p>}
  </section>;
}

function AddCoplanar({coplanar, items, editor, saving, onEditor, onHover}: GeometryEditorProps) {
  if (!coplanar?.length) return null;
  const preview = () => onHover({faces:coplanar});
  const hide = () => onHover(null);
  const add = () => {
    const draft = editor.draft ?? startDraft(items, 'faces', 0);
    const next = pickFaces(draft, coplanar, heldFaces(items, draft));
    hide();
    if (next) onEditor({...editor, draft:next});
  };
  return <button type="button" class="btn small geo-coplanar" disabled={saving} onPointerEnter={preview} onPointerLeave={hide}
    onFocus={preview} onBlur={hide} onClick={add}>Add {coplanar.length} coplanar {coplanar.length === 1 ? 'face' : 'faces'}</button>;
}

function EndSelection({ends, items, editor, saving, onEditor, onHover}: GeometryEditorProps & {ends: WrappedEnds}) {
  const {diameter, missing, selected} = ends;
  const hide = () => onHover(null);
  const action = (faces: FaceId[], label: string) => {
    const show = () => onHover({faces});
    const toggle = () => {
      const draft = editor.draft ?? startDraft(items, 'faces', 0);
      const next = pickFaces(draft, faces, heldFaces(items, draft));
      hide();
      if (next) onEditor({...editor, draft:next});
    };
    return <button type="button" class="btn small" disabled={saving} onPointerEnter={show} onPointerLeave={hide}
      onFocus={show} onBlur={hide} onClick={toggle}>{label}</button>;
  };
  return <div class="geo-opts">
    <strong class={selected.length === 1 ? 'warn' : ''} role="status">{wrappedExtent(ends)}</strong>
    <span>Ends require a Ø{Number(diameter.toFixed(3))} mm flat end mill and 0 mm left on walls.</span>
    {missing.length > 0 && action(missing, missing.length === 2 ? 'Include both ends' : 'Add missing end')}
    {selected.length > 0 && action(selected, 'Use floor only')}
  </div>;
}

function extentOf(seats: SeatCompletion) {
  const {spans} = seats;
  const count = spans.length;
  const name = seats.cylinders ? 'cylinder' : 'seat';
  const label = count === 1 ? name : name + 's';
  const lo = sectorAngle(Math.min(...spans)), hi = sectorAngle(Math.max(...spans));
  const extent = lo === hi ? lo : `${lo}–${hi}`;
  const detail = `${count === 1 ? 'Partial' : count + ' partial'} ${label} · ${extent} ${lo === hi && count > 1 ? 'each' : 'selected'}`;
  return {label, detail, partial:lo === hi ? lo : 'partial'};
}

function CompleteSeats({seats, items, editor, known, saving, onEditor, onHover}: GeometryEditorProps & {seats:SeatCompletion}) {
  const {extra} = seats;
  const {label, detail} = extentOf(seats);
  const preview = () => onHover({faces:extra});
  const hide = () => onHover(null);
  const add = () => {
    const draft = editor.draft ?? startDraft(items, 'faces', items.faceSets.length === 1 ? 0 : null, known);
    const next = pickFaces(draft, extra, heldFaces(items, draft));
    hide();
    if (next) onEditor({...editor, draft:next});
  };
  return <div class="geo-opts">
    <span>{detail}</span>
    <button type="button" class="btn small" disabled={saving} onPointerEnter={preview} onPointerLeave={hide}
      onFocus={preview} onBlur={hide} onClick={add}>Complete {label} (+{extra.length})</button>
  </div>;
}

// A saved item: its name opens it for editing. Its shape and count, then
// what is set on it on a second line, so nothing that matters is cut off.
// While another item is picked it stays readable and lights on the part
// when pointed at or focused; only opening it waits.
function SavedRow({row, joined, caps, busy, role, face, onHover, onEdit, onReverse, onRemove}: {row: Row, joined: boolean, caps: Caps, busy: boolean, face?: string | null,
  role?: string, onHover: (h: GeometryHover | null) => void, onEdit: () => void, onReverse: () => void, onRemove?: () => void}) {
  const show = () => onHover(row.kind === 'chain' ? {chain:row.chain} : {faces:row.faces, faceContours:row.kind === 'faceContours'});
  const hide = () => onHover(null);
  const lit = {onFocus:show, onBlur:hide};
  const what = row.kind === 'chain' ? 'edge' : 'face';
  const {main, detail} = rowParts(row, caps, joined);
  const summary = face && row.faces && row.faces.length > 1 ? `${main} · ${face}` : face;
  const label = role ? [role, summary ?? rowLabel(row, caps, joined)].join(' · ') : rowLabel(row, caps, joined);
  return <li class={cx('geo-item', row.kind, row.chain?.closed && 'closed')} onPointerEnter={show} onPointerLeave={hide}>
    <span class="sw" aria-hidden="true" />
    <button type="button" class="what" aria-label={`Edit ${label}`} title={`Edit ${label}`}
      aria-disabled={busy || undefined} onClick={() => { if (!busy) onEdit(); }} {...lit}>
      <span class="main">{role ?? main}</span>{(role || detail.length > 0) && <span class="detail">{[...(role ? [summary ?? main] : []), ...detail].join(' · ')}</span>}
      <span class="ico small"><Icon name="edit" /></span>
    </button>
    {row.missing > 0 && <span class="warn">{row.missing === 1 ? `1 ${what}` : `${row.missing} ${what}s`} missing</span>}
    {row.kind === 'chain' && misplaced(caps, row.chain!) && <span class="warn">Side not available</span>}
    <span class="tools">
      {row.kind === 'chain' && directed(caps, row.chain!) && !row.missing && (!caps.contourSide || caps.placement && row.chain!.side !== 'on') &&
        <IconButton icon="flip" small label={caps.contourSide ? `Flip cutter side for ${label}` : `Reverse ${label}`} disabled={busy} onClick={onReverse} {...lit} />}
      {onRemove && <IconButton icon="close" small class="x" label={`Remove ${label}`} disabled={busy} onClick={onRemove} {...lit} />}
    </span>
  </li>;
}

// The item being picked: in place of the saved one it changes, or under the
// list when it is new. Its heading says what is being done, then its count
// and shape, with its own picks' undo and redo beside them. After the first
// pick a chain shows its options.
function DraftRow(p: GeometryEditorProps & {draft: Draft, row: Row | null}) {
  const {draft, caps, items, editor, closures = [], saving} = p;
  const id = useId();
  const set = (next: Draft | null, refused?: string) => p.onEditor({...editor, draft:next ?? (refused ? {...draft, message:refused} : draft)});
  const chain = draft.chain;
  const {title, count, picked, shape} = draftParts(draft.alignment ? {...draft, faces:[draft.alignment.face]} : draft, p.row?.missing);
  const faceLabel = draft.kind === 'faces' && !draft.alignment && p.meaning?.purpose === 'surface'
    ? p.faceDetail?.(draft.faces) : null;
  const role = itemRole(p, draft.kind, draft.index ?? (draft.kind === 'faces' ? items.faceSets.length : items.chains.length));
  const input = configField({id:id + '-t', label:role ?? title, required:!saving, present:!!picked});
  const refused = chain && !takesChain(caps, chain) ? chain.closed ? 'Open chains only' : 'Closed chains only' : '';
  const stray = Boolean(chain && misplaced(caps, chain));
  const message = draft.message || (draft.alignment && 'Floor normal differs from the tool direction') || refused || (stray ? 'This toolpath takes no side or offset.' : '')
    || (p.row?.missing ? `${p.row.missing} missing ${draft.kind === 'chain' ? 'edge' : 'face'}${p.row.missing === 1 ? '' : 's'} will be dropped` : '');
  const partial = p.seats && extentOf(p.seats);
  const cancel = () => { p.onHover(null); p.onEditor({...editor, draft:null}); };
  const preview = (route: Chain | null) => p.onHover(route && {chain:route, closing:true});
  const words = chain && placementWords(chain);
  const Tag = p.row ? 'li' : 'div';
  return <Tag class={cx('geo-item', 'draft', draft.kind, chain?.closed && 'closed')} aria-labelledby={`${id}-t ${id}-n`}>
    <fieldset disabled={saving} onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); cancel(); } }}>
      <div class="geo-row">
        <span class="sw" aria-hidden="true" />
        <div class="what">
          <div class="title"><span id={input.id}>{input.label}<Required field={input} /></span>{(saving || p.picking) && <span class="live-hint">{saving ? 'Saving…' : 'Picking'}</span>}</div>
          <div class="tally" id={`${id}-n`}><span class={cx('tally-count', !picked && 'none')}>{count}</span>{(faceLabel || shape) && <span class="tally-shape">{faceLabel ?? shape}</span>}
            <AddCoplanar {...p} />
          </div>
        </div>
        <span class="hist">
          <IconButton icon="undo" small label="Undo pick" aria-keyshortcuts="Meta+Z Control+Z" disabled={!draft.steps.length} onClick={() => set(undoPick(draft))} />
          <IconButton icon="redo" small label="Redo pick" aria-keyshortcuts="Shift+Meta+Z Shift+Control+Z" disabled={!draft.redo.length} onClick={() => set(redoPick(draft))} />
        </span>
      </div>
      {!p.picking && p.onResume && <div class="acts">
        <button type="button" class="btn small" onClick={p.onResume}>Resume picking</button>
      </div>}
      {p.ends && <EndSelection {...p} ends={p.ends} />}
      {partial && <div class="tally-count">{partial.detail}</div>}
      {draft.contourPick && <div class="fld">
        <label for={`${id}-pick-mode`}>Pick mode</label>
        <select id={`${id}-pick-mode`} class="input" value={draft.contourPick} disabled={!emptyContourPick(draft)}
          onChange={(e) => p.onContourPick?.(e.currentTarget.value as ContourPick)}>
          {Object.entries(contourPickLabels).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
        </select>
      </div>}
      {draft.kind === 'faceContours' && <div class="fld">
        <label for={`${id}-loops`}>Loops</label>
        <select id={`${id}-loops`} class="input" value={draft.loops ?? 'all'}
          onChange={(e) => p.onLoops(e.currentTarget.value as LoopFilter)}>
          {Object.entries(loopLabels).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
        </select>
      </div>}
      {p.onWallPicking && <div class="geo-opts">
        <button type="button" class="btn small" aria-pressed={Boolean(draft.wallPicking)} title="Pick a floor or a wall edge"
          onClick={() => p.onWallPicking!(!draft.wallPicking)}>
          Open wall chain
        </button>
      </div>}
      {p.wallRuns?.map((run, i, runs) =>
        <button type="button" key={run.edges.join()} class="btn small" disabled={saving}
          onPointerEnter={() => p.onHover({chain:run})} onPointerLeave={() => p.onHover(null)}
          onFocus={() => p.onHover({chain:run})} onBlur={() => p.onHover(null)}
          onClick={() => { p.onHover(null); p.onWallRun?.(run); }}>
          Open wall chain{runs.length > 1 ? ` ${i+1}` : ''} · {run.edges.length} {run.edges.length === 1 ? 'edge' : 'edges'}
        </button>)}
      {draft.kind !== 'chain' && Boolean(p.faceSources?.length) && <div class="fld">
        <label for={id+'-faces'}>Add faces from</label>
        <select id={id+'-faces'} class="input" value="" disabled={saving} onChange={e => {
          const faces = p.faceSources?.[Number(e.currentTarget.value)]?.faces;
          if (!e.currentTarget.value || !faces) return;
          e.currentTarget.value = '';
          const fresh = faces.filter(f => !draft.faces.some(d => faceKey(d) === faceKey(f)));
          if (!fresh.length) return;
          set(pickFaces(draft, fresh, heldFaces(items, draft)), 'Faces already in another set');
        }}>
          <option value="">Choose face set</option>
          {p.faceSources?.map((source, i) => <option key={i} value={i}>{source.label}</option>)}
        </select>
      </div>}
      {chain && <div class="geo-opts">
        {caps.extensions && !chain.closed && <div class="fields" role="group" aria-label="Tangential extensions">
          <span class="flabel" title="Along the chain tangent, measured from each picked end">Along tangent</span>
          {([['startExtension', 'Start extension'], ['endExtension', 'End extension']] as [ExtensionKey, string][]).map(([key, label]) =>
            <div key={key} class="fld"><label for={`${id}-${key}`}>{label}</label>
              <NumberBox id={`${id}-${key}`} unit="mm" value={String(chain[key] ?? 0)}
                onCommit={(text) => set(extendDraft(draft, key, text), 'An extension is a length of 0 mm or more.')} /></div>)}
        </div>}
        {caps.placement && words && <div class="fields">
          <div class="fld"><span class="flabel" id={`${id}-side`}>Side</span>
            <div class="seg" role="group" aria-labelledby={`${id}-side`}>{words.sides.map(([value, label]) =>
              <button type="button" key={value} aria-pressed={words.effectiveSide === value}
                onClick={() => set(placeDraft(draft, words.effectiveSide === value ? null : value))}>{label}</button>)}</div></div>
          {(chain.side != null || chain.offset != null) && <div class="fld">
            <label for={`${id}-offset`}>{words.offsetLabel}{words.plus && <small class="plus">{words.plus}</small>}</label>
            <NumberBox id={`${id}-offset`} unit="mm" value={String(chain.offset ?? 0)} disabled={chain.side == null}
              onCommit={(text) => set(offsetDraft(draft, text), 'An offset is a length in mm.')} /></div>}
        </div>}
        {directed(caps, chain) && <button type="button" class="btn small" onClick={() => set(reverseDraft(draft))}>
          {caps.contourSide ? 'Reverse chain' : caps.closures.length && (draft.openClosure ?? p.targets?.openClosure) !== 'join' ? 'Reverse stock side' : 'Reverse'}
        </button>}
        {caps.contourSide && caps.placement && chain.side !== 'on' &&
          <button type="button" class="btn small" onClick={() => set(flipDraftSide(draft))}>
            Flip cutter side
          </button>}
        {!draft.wallPicking && draft.contourPick !== 'single' && !chain.closed && caps.chains.includes('closed') && (closures.length ? closures.map(({chain:route, rim}, i) =>
          <button type="button" class="btn small" key={route.edges.join()}
            onClick={() => { preview(null); set(closeDraft(draft, route)); }}
            onPointerEnter={() => preview(route)} onPointerLeave={() => preview(null)} onFocus={() => preview(route)} onBlur={() => preview(null)}>
            {closures.length === 1 ? 'Auto close' : !rim ? 'Shortest path' : i ? `Rim ${i+1}` : 'Auto close rim'}
          </button>) : <button type="button" class="btn small" disabled>Auto close</button>)}
        {stray && <button type="button" class="btn small" onClick={() => set(clearPlacement(draft))}>Clear side and offset</button>}
      </div>}
      {message && <p class="msg" role="status">{message}</p>}
    </fieldset>
  </Tag>;
}
