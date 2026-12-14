// One selection of the Geometry tab, under the name its workflow gives it:
// the face sets and edge chains a toolpath cuts, each lit on the part while
// pointed at, opened by its name or taken away on its own. Add starts one
// new item, of a kind the workflow offers; it is picked on the part in its
// own colour, under the list, and joins the toolpath only when added. Saved
// items stay listed even where the workflow adds none. Controlled: the state
// and every transition live in lib/geometryEdit.ts, and the app picks,
// saves and draws.
import '../styles/geometry.css';
import type { ComponentChildren } from 'preact';
import { useId, useRef, useState } from 'preact/hooks';
import { addChoices, applyDraft, clearPlacement, closeDraft, commitLabel, copyChains, directed, draftParts, extendDraft, featureChains, linkChains,
  misplaced, offsetDraft, placeDraft, placementWords, ready, redoPick, removeRow, reverseDraft, reverseRow, rowLabel, rowParts, rowsOf, startDraft, takesChain,
  splitFaces, undoPick, withClosure,
  type Caps, type Chain, type Draft, type Editor, type ExtensionKey, type FaceId, type ItemKind, type Items, type Known, type Row, type TargetEdit } from '../lib/geometryEdit.ts';
import { hasChainSource } from '../../contracts/chains.js';
import { IconButton, NumberBox, cx } from './kit.tsx';

// What pointing at a row or a choice shows on the part: a saved item, or
// the route Auto close would take.
export interface GeometryHover {faces?: FaceId[], chain?: Chain, closing?: boolean}

export interface GeometryEditorProps {
  targets: any, items: Items, caps: Caps, editor: Editor, known?: Known,
  // The kinds of item the selection adds, in order; with `addHere` false
  // its Add sits in the selection's head instead (AddGeometry).
  adds: ItemKind[], addHere?: boolean,
  // Toolpaths whose chains this one can use (contracts/chains.js chainSources).
  sources?: {id: string, label: string}[],
  // The closed route Auto close would take for the open draft, or null.
  closing?: Chain | null,
  saving?: boolean, picking?: boolean, onResume?: () => void,
  onEditor: (next: Editor) => void,
  // A change to the targets; `applied` is the draft it saves, if any.
  onTargets: (edit: TargetEdit & {applied?: Draft}) => void,
  onSplit?: (draft: Draft) => void,
  onHover: (hover: GeometryHover | null) => void,
  // Other picks of this toolpath (features), listed with the rest.
  children?: ComponentChildren,
}

const CLOSURES: Record<string, string> = {tangent:'Tangent', closest:'Closest boundary', parallel:'Parallel', join:'Join the ends'};

export function GeometryEditor(p: GeometryEditorProps) {
  const {targets, items, caps, editor, known = {}, sources = [], saving} = p;
  const draft = editor.draft;
  const busy = Boolean(draft || saving);
  const rows = rowsOf(items, known);
  const joined = targets?.openClosure === 'join';
  const head = useId();
  const setDraft = (next: Draft | null) => p.onEditor({...editor, draft:next});
  const edit = (row: Row) => { p.onHover(null); setDraft(startDraft(items, row.kind, row.index, known)); };
  const editing = (row: Row) => draft?.kind === row.kind && draft.index === row.index;
  const choices = p.addHere === false ? [] : addOptions(p.adds, caps);
  const chains = p.adds.includes('chain') && caps.chains.length > 0;
  const openSaved = rows.some((r) => r.kind === 'chain' && !r.chain!.closed);
  const copy = Boolean(items.link && items.chains.length);
  const fromFeature = items.origin === 'own' && hasChainSource(targets);
  const reset = Boolean(items.link) || items.origin !== 'feature' && items.chains.length > 1;
  const save = (next: any) => p.onTargets({targets:next});
  if (!rows.length && !draft && !choices.length && !items.link && !p.children) return null;
  return <section class="geo">
    {rows.length > 0 && <div class="geo-head">
      <span class="grow" />
      <IconButton icon="eye" small label={editor.hideSaved ? 'Show existing' : 'Hide existing'} pressed={editor.hideSaved}
        onClick={() => p.onEditor({...editor, hideSaved:!editor.hideSaved})} />
    </div>}
    {(rows.length > 0 || p.children) && <ul class="geo-items">
      {rows.map((row) => editing(row)
        ? <DraftRow key={`${row.kind}${row.index}`} {...p} draft={draft!} row={row} />
        : <SavedRow key={`${row.kind}${row.index}`} row={row} joined={joined} caps={caps} busy={busy}
          onHover={p.onHover} onEdit={() => edit(row)} onReverse={() => { const e = reverseRow(targets, items, row.index); if (e) p.onTargets(e); }}
          onRemove={() => { p.onHover(null); p.onTargets(removeRow(targets, items, row)); }} />)}
      {p.children}
    </ul>}
    {draft && !rows.some(editing) && <DraftRow {...p} draft={draft} row={null} />}
    {!draft && choices.length > 0 && <AddGeometry choices={choices} disabled={busy} onPick={(kind) => setDraft(startDraft(items, kind))} />}
    {(chains && sources.length > 0 || items.link) && <div class="fld">
      <label for={`${head}-from`}>Chains from</label>
      <select id={`${head}-from`} class="input" value={items.link ?? ''} disabled={busy}
        onChange={(e) => { const v = (e.currentTarget as HTMLSelectElement).value; if (v || items.link) save(linkChains(targets, v)); }}>
        <option value="">This toolpath</option>
        {sources.map((s) => <option key={s.id} value={s.id}>{s.label}</option>)}
        {items.link && !sources.some((s) => s.id === items.link) && <option value={items.link}>Missing toolpath</option>}
      </select>
    </div>}
    {(copy || fromFeature || reset) && <div class="acts">
      {copy && <button type="button" class="btn small quiet" disabled={busy} onClick={() => save(copyChains(targets, items))}>Make local copy</button>}
      {fromFeature && chains && <button type="button" class="btn small quiet" disabled={busy} onClick={() => save(featureChains(targets))}>Use feature geometry</button>}
      {reset && <button type="button" class="btn small quiet" disabled={busy} onClick={() => p.onTargets({targets:null})}>Reset to automatic</button>}
    </div>}
    {openSaved && caps.closures.length > 0 && <div class="fld">
      <label for={`${head}-ends`}>Open ends</label>
      <select id={`${head}-ends`} class="input" value={targets?.openClosure ?? caps.closures[0]} disabled={busy}
        onChange={(e) => { const next = withClosure(targets, caps, (e.currentTarget as HTMLSelectElement).value); if (next) save(next); }}>
        {caps.closures.map((key) => <option key={key} value={key}>{CLOSURES[key] ?? key}</option>)}
      </select>
    </div>}
  </section>;
}

// A saved item: its name opens it for editing. Its shape and count, then
// what is set on it on a second line, so nothing that matters is cut off.
// While another item is picked it stays readable and lights on the part
// when pointed at or focused; only opening it waits.
function SavedRow({row, joined, caps, busy, onHover, onEdit, onReverse, onRemove}: {row: Row, joined: boolean, caps: Caps, busy: boolean,
  onHover: (h: GeometryHover | null) => void, onEdit: () => void, onReverse: () => void, onRemove: () => void}) {
  const show = () => onHover(row.kind === 'faces' ? {faces:row.faces} : {chain:row.chain});
  const hide = () => onHover(null);
  const lit = {onFocus:show, onBlur:hide};
  const what = row.kind === 'faces' ? 'face' : 'edge';
  const label = rowLabel(row, caps, joined);
  const {main, detail} = rowParts(row, caps, joined);
  return <li class={cx('geo-item', row.kind, row.chain?.closed && 'closed')} onPointerEnter={show} onPointerLeave={hide}>
    <span class="sw" aria-hidden="true" />
    <button type="button" class="what" aria-disabled={busy || undefined} onClick={() => { if (!busy) onEdit(); }} {...lit}>
      <span class="main">{main}</span>{detail.length > 0 && <span class="detail">{detail.join(' · ')}</span>}
    </button>
    {row.missing > 0 && <span class="warn">{row.missing === 1 ? `1 ${what}` : `${row.missing} ${what}s`} missing</span>}
    {row.kind === 'chain' && misplaced(caps, row.chain!) && <span class="warn">Side not available</span>}
    <span class="tools">
      {row.kind === 'chain' && directed(caps, row.chain!) && !row.missing && <IconButton icon="flip" small label={`Reverse ${label}`} disabled={busy} onClick={onReverse} {...lit} />}
      <IconButton icon="close" small class="x" label={`Remove ${label}`} disabled={busy} onClick={onRemove} {...lit} />
    </span>
  </li>;
}

// The item being picked: in place of the saved one it changes, or under the
// list when it is new. Its heading says what is being done, then its count
// and shape, with its own picks' undo and redo beside them. After the first
// pick a chain shows its options.
function DraftRow(p: GeometryEditorProps & {draft: Draft, row: Row | null}) {
  const {draft, caps, targets, items, editor, closing, saving} = p;
  const id = useId();
  const set = (next: Draft | null, refused?: string) => p.onEditor({...editor, draft:next ?? (refused ? {...draft, message:refused} : draft)});
  const chain = draft.chain;
  const {title, count, picked, shape} = draftParts(draft, p.row?.missing);
  const moved: FaceId[] | undefined = p.onSplit && splitFaces(targets, draft, p.known)?.moved.faces;
  const refused = chain && !takesChain(caps, chain) ? chain.closed ? 'Open chains only' : 'Closed chains only' : '';
  const stray = Boolean(chain && misplaced(caps, chain));
  const message = draft.message || refused || (stray ? 'This toolpath takes no side or offset.' : '')
    || (p.row?.missing ? `${p.row.missing} missing ${draft.kind === 'faces' ? 'face' : 'edge'}${p.row.missing === 1 ? '' : 's'} will be dropped` : '');
  const apply = () => {
    const result = applyDraft(targets, items, draft);
    if ('error' in result) set({...draft, message:result.error});
    else p.onTargets({...result, applied:draft});
  };
  const cancel = () => { p.onHover(null); p.onEditor({...editor, draft:null}); };
  const canClose = Boolean(chain && !chain.closed && closing);
  const preview = (on: boolean) => p.onHover(on && canClose ? {chain:closing!, closing:true} : null);
  const words = chain && placementWords(chain);
  const Tag = p.row ? 'li' : 'div';
  return <Tag class={cx('geo-item', 'draft', draft.kind, chain?.closed && 'closed')} aria-labelledby={`${id}-t ${id}-n`} onPointerDown={p.picking ? undefined : p.onResume}>
    <fieldset disabled={saving} onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); cancel(); } }}>
      <div class="geo-row">
        <span class="sw" aria-hidden="true" />
        <div class="what">
          <div class="title"><span id={`${id}-t`}>{title}</span>{p.picking && <span class="live-hint">Picking</span>}</div>
          <div class="tally" id={`${id}-n`}><span class={cx('tally-count', !picked && 'none')}>{count}</span>{shape && <span class="tally-shape">{shape}</span>}</div>
        </div>
        <span class="hist">
          <IconButton icon="undo" small label="Undo pick" aria-keyshortcuts="Meta+Z Control+Z" disabled={!draft.steps.length} onClick={() => set(undoPick(draft))} />
          <IconButton icon="redo" small label="Redo pick" aria-keyshortcuts="Shift+Meta+Z Shift+Control+Z" disabled={!draft.redo.length} onClick={() => set(redoPick(draft))} />
        </span>
      </div>
      {chain && <div class="geo-opts">
        {directed(caps, chain) && <button type="button" class="btn small" onClick={() => set(reverseDraft(draft))}>Reverse</button>}
        {!chain.closed && caps.chains.includes('closed') && <button type="button" class="btn small" disabled={!canClose}
          onClick={() => { if (!canClose) return; p.onHover(null); set(closeDraft(draft, closing!)); }}
          onPointerEnter={() => preview(true)} onPointerLeave={() => preview(false)} onFocus={() => preview(true)} onBlur={() => preview(false)}>Auto close</button>}
        {stray && <button type="button" class="btn small" onClick={() => set(clearPlacement(draft))}>Clear side and offset</button>}
        {caps.extensions && !chain.closed && <div class="fields">
          {([['startExtension', 'Start extension'], ['endExtension', 'End extension']] as [ExtensionKey, string][]).map(([key, label]) =>
            <div key={key} class="fld"><label for={`${id}-${key}`}>{label}</label>
              <NumberBox id={`${id}-${key}`} unit="mm" value={String(chain[key] ?? 0)}
                onCommit={(text) => set(extendDraft(draft, key, text), 'An extension is a length of 0 mm or more.')} /></div>)}
        </div>}
        {caps.placement && words && <div class="fields">
          <div class="fld"><span class="flabel" id={`${id}-side`}>Side</span>
            <div class="seg" role="group" aria-labelledby={`${id}-side`}>{words.sides.map(([value, label]) =>
              <button type="button" key={value} aria-pressed={chain.side === value}
                onClick={() => set(placeDraft(draft, chain.side === value ? null : value))}>{label}</button>)}</div></div>
          {(chain.side != null || chain.offset != null) && <div class="fld">
            <label for={`${id}-offset`}>{words.offsetLabel}{words.plus && <small class="plus">{words.plus}</small>}</label>
            <NumberBox id={`${id}-offset`} unit="mm" value={String(chain.offset ?? 0)} disabled={chain.side == null}
              onCommit={(text) => set(offsetDraft(draft, text), 'An offset is a length in mm.')} /></div>}
        </div>}
      </div>}
      {message && <p class="msg" role="status">{message}</p>}
      <div class="acts">
        {moved && <button type="button" class="btn small" disabled={saving}
          title="Move the deselected faces to a new toolpath with the same settings, immediately after this one"
          onPointerEnter={() => p.onHover({faces:moved})} onPointerLeave={() => p.onHover(null)}
          onClick={() => { p.onHover(null); p.onSplit!(draft); }}>Split off {moved.length} {moved.length === 1 ? 'face' : 'faces'}</button>}
        <span class="grow" />
        <button type="button" class="btn small quiet" onClick={cancel}>Cancel</button>
        <button type="button" class="btn small primary" disabled={!ready(draft, caps) || saving} onClick={apply}>{commitLabel(draft)}</button>
      </div>
    </fieldset>
  </Tag>;
}

// The kinds of item a selection adds that the toolpath takes, named.
export function addOptions(adds: ItemKind[], caps: Caps) {
  return adds.filter((kind) => addChoices(caps).includes(kind)).map((kind) => [kind, kind === 'faces' ? 'Faces' : 'Edges'] as [ItemKind, string]);
}

// Add: the one kind of item the selection takes, or a menu of them; the
// menu never chooses for you. `pressed` where it is a choice in a row.
interface AddProps {choices: [ItemKind, string][], disabled: boolean, pressed?: boolean, onPick: (kind: ItemKind) => void}
export function AddGeometry(p: AddProps) {
  if (p.choices.length === 1) return <div class="geo-add"><button type="button" class="btn small" aria-pressed={p.pressed} disabled={p.disabled}
    onClick={() => p.onPick(p.choices[0][0])}>Add</button></div>;
  return <AddMenu {...p} />;
}

function AddMenu({choices, disabled, pressed, onPick}: AddProps) {
  const [open, setOpen] = useState(false);
  const menu = useRef<HTMLDivElement>(null);
  const id = useId();
  const items = () => [...(menu.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
  const close = (refocus: boolean) => { setOpen(false); if (refocus) (menu.current?.previousElementSibling as HTMLElement | null)?.focus(); };
  return <div class="geo-add" onFocusOut={(e: FocusEvent) => { if (open && !(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)) setOpen(false); }}>
    <button type="button" class="btn small" aria-haspopup="menu" aria-expanded={open} aria-controls={id} aria-pressed={pressed} disabled={disabled}
      onClick={() => { setOpen(!open); if (!open) requestAnimationFrame(() => items()[0]?.focus()); }}>Add</button>
    {open && <div ref={menu} id={id} class="geo-menu" role="menu" onKeyDown={(e) => {
      const list = items(), at = list.indexOf(document.activeElement as HTMLButtonElement);
      if (e.key === 'Escape') { e.stopPropagation(); close(true); }
      else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); list[(at + (e.key === 'ArrowDown' ? 1 : list.length - 1)) % list.length]?.focus(); }
    }}>
      {choices.map(([kind, label]) => <button key={kind} type="button" role="menuitem" onClick={() => { setOpen(false); onPick(kind); }}>{label}</button>)}
    </div>}
  </div>;
}
