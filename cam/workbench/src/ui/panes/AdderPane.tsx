// "Add a toolpath" in the properties pane, for one setup: Fusion's toolpath
// toolbar made into a searchable list. The manifest's commands, each opening
// to the methods that carry it out, with a picture of the path and a line on
// what each is for. A chip counts the features of this setup still waiting
// for that kind of toolpath; clicking it adds the toolpath targeting them.
// With a toolpath to switch, the same list changes that toolpath's kind.
// The card beside the pane describes the row under the pointer or focus.
import '../../styles/adder.css';
import { Fragment } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { adderModel, axisModes, fitSentence, fitWords, isExperimental, pickerName, suggestionShown, suggestionSkipped } from '../../../contracts/adder.js';
import { S, version, viewport } from '../../app/state.ts';
import { addSuggestion, adderArgs, leaveAdding, pickKind, setAddFilter, setAddView, setKindCard, tickSuggestion, toggleCommand, toggleSuggestion } from '../../app/select.ts';
import type { KindCardAt } from '../../app/select.ts';
import { featureById } from '../../app/picking.ts';
import { applyChange, closeChange, offerFor, setCarry, type Change } from '../../app/construct.ts';
import { changeCommands, geometryWords, incomplete, needsLine } from '../../../contracts/construct.js';
import { Check, Flask, Icon, IconButton, LabTag, Seg, cx } from '../kit.tsx';
import { Glyph } from '../Glyph.tsx';

const setupOf = () => S.job?.setups.find((x) => x.id === S.adding) ?? null;

// Lights on the part the features a fit chip would cut.
const lightFits = (fit: any[] = []) => viewport.setHighlight(fit.flatMap((f) => featureById(f.id)?.faces ?? []));

// Where the card goes for a row: level with it, left of the pane, clear of
// the timeline along the bottom.
function cardFor(kind: string, row: HTMLElement): KindCardAt | null {
  const app = row.closest('#app'), pane = row.closest('.right');
  if (!app || !pane) return null;
  const a = app.getBoundingClientRect(), p = pane.getBoundingClientRect(), r = row.getBoundingClientRect();
  const floor = (app.querySelector('.timeline')?.getBoundingClientRect().top ?? a.bottom) - a.top - 12;
  return {kind, top:r.top - a.top - 8, right:a.right - p.left + 12, floor};
}
const showCard = (kind: string, e: Event) => {
  const row = (e.currentTarget as HTMLElement).closest('.kindrow') as HTMLElement | null;
  if (row) setKindCard(cardFor(kind, row));
};

function Axes({kind}: {kind: any}) {
  const modes = axisModes(kind);
  if (!modes.length) return null;
  return <span class="axes" title={modes.map((m: any) => m.words).join(', ')}>{modes.map((m: any) => <i key={m.tag}>{m.tag}</i>)}</span>;
}

function FitChip({kind, fit, rank}: {kind: string, fit: any[], rank: any}) {
  const manifest = S.manifest;
  return <button type="button" class="fitchip" title={`Add it for ${fitSentence(manifest, fit, rank)}`}
    onClick={() => pickKind(kind, fit.map((f) => f.id))}
    onPointerEnter={() => lightFits(fit)} onPointerLeave={() => lightFits()}
    onFocus={(e) => { lightFits(fit); showCard(kind, e); }} onBlur={() => lightFits()}>{fitWords(manifest, fit, rank)}</button>;
}

// One row: a command (adds its best method) or one of its methods.
function KindRow({row, label, sub, cmd, method, current, children}: {row: any, label: string, sub: string, cmd: string, method?: boolean, current: string | null, children?: any}) {
  const {kind, fit, targetIds, rank, available, why} = row;
  const exp = method && isExperimental(kind);
  const now = method && kind.id === current;
  // Switching a toolpath: no fit chips, and the method it is now is marked.
  const chip = available && fit.length > 0 && current == null;
  return <div class={cx('kindrow', method ? 'method' : 'cmdrow', exp && 'exp', now && 'current')} onPointerEnter={(e) => showCard(kind.id, e)}>
    <button type="button" class="kindpick" data-cmd={cmd} data-method={method ? '' : undefined} aria-current={now ? 'true' : undefined}
      disabled={!available} title={available ? undefined : why} onClick={() => pickKind(kind.id, targetIds)} onFocus={(e) => showCard(kind.id, e)}>
      <Glyph name={kind.picker?.glyph} />
      <span class="kt"><span class="kn"><b>{label}</b>{method && <Axes kind={kind} />}{exp && <LabTag />}</span><small>{sub}</small></span>
    </button>
    {chip && <FitChip kind={kind.id} fit={fit} rank={rank} />}
    {children}
  </div>;
}

function Command({entry, current}: {entry: any, current: string | null}) {
  const {command, best, rows, shown, expanded} = entry;
  const methods = rows.filter((r: any) => r.available).map((r: any) => r.method.label).join(' · ');
  return <div class={cx('cmd', expanded && 'open')}>
    <KindRow row={best} label={command.label} sub={best.available ? methods : best.why} cmd={command.id} current={current}>
      {rows.length > 1 ? <button type="button" class="expand" aria-expanded={expanded} aria-label="Methods" title="Methods"
        onClick={() => toggleCommand(command.id)}><Icon name="down" /></button> : <span class="expand" />}
    </KindRow>
    {shown.length > 0 && <div class="methods">
      {shown.map((row: any) => <KindRow key={row.kind.id} row={row} label={row.method.label} cmd={command.id} method current={current}
        sub={row.available ? row.kind.picker?.summary ?? '' : row.why} />)}
    </div>}
  </div>;
}

// The suggested set for a setup, ticked by default: what each toolpath is
// and what it cuts, and one button that adds the ticked ones.
function Suggestion({suggestion}: {suggestion: any}) {
  const {rows:all, off = new Set(), error} = suggestion;
  const filter = S.addFilter ?? '';
  const note = (text: string, warn = false) => <div class="sugset"><p class={cx('note', warn && 'warn')}>{text}</p></div>;
  if (error) return note(error, true);
  if (!all) return note('Finding what this setup can cut…');
  if (!all.length) return note('Nothing left on this setup to suggest.');
  const rows = suggestionShown(all, filter);
  if (!rows.length) return note('No suggested toolpath matches.');
  const n = rows.filter((r: any) => !off.has(r.id)).length;
  return <div class="sugset">
    {rows.map((r: any) => <div class="sugrow" key={r.id}>
      <Check checked={!off.has(r.id)} onChange={(on) => tickSuggestion(r.id, on)}><span><b>{r.label}</b>{r.why && <small>{r.why}</small>}</span></Check>
    </div>)}
    <button type="button" class="btn primary wide" disabled={!n} onClick={() => addSuggestion(suggestionSkipped(all, off, filter))}>
      {n === 1 ? 'Add 1 toolpath' : `Add ${n} toolpaths`}</button>
  </div>;
}

const toolName = (id: string) => {
  const t = (S.job?.toolLibrary ?? []).find((tool: any) => tool.id === id);
  return t ? `T${t.number} · ${t.description ?? t.name}` : id;
};

// One item that can carry: ticked to copy it to the new toolpath. One the
// new kind cannot take is shown off, naming what stays behind. Geometry
// with no picks reads as its kind's scope.
function Carry({on, set, label, value, off, why, note}: {on?: boolean, set: (on: boolean) => void, label: string, value: string, off?: boolean, why?: string, note?: string}) {
  const c = S.change as Change;
  return <div class={cx('carry', off && 'off')}>
    <Check checked={!off && Boolean(on)} disabled={off || c.busy} onChange={set}>
      <span><b>{label}</b><small>{off ? why : value}</small></span>
    </Check>
    {!off && note && <p class="note">{note}</p>}
  </div>;
}

// The kind picked for a toolpath: Replace it, or Add after it, with what is
// ticked carried as copies. The host's refusal stays here, nothing retried.
function ChangeCard({change}: {change: Change}) {
  const found = offerFor(change);
  if (!found) return null;
  const {op, offer} = found;
  const to = S.manifest!.kindLabel(change.kind);
  const {needs} = changeCommands(S.manifest, S.doc.opSetup.get(op.id), op, change.kind, offer, {carry:change.carry});
  const g = offer.geometry;
  const s = offer.settings;
  const {carry} = change;
  return <div class="changecard">
    <h3>{to}</h3>
    {op.toolSource === 'override' && <Carry on={carry.tool} set={(tool) => setCarry({tool})} label="Tool"
      value={offer.tool ? toolName(offer.tool) : ''} off={!offer.tool} why={`${to} takes no tool`} />}
    {g && <Carry on={carry.geometry} set={(geometry) => setCarry({geometry})} label="Geometry" value={g.whole ? g.label : geometryWords(g.targets)}
      off={!g.whole && !g.targets} why={`Not in ${to}: ${g.dropped.join(', ')}`} note={g.dropped.length ? `Leaves out ${g.dropped.join(', ')}` : ''} />}
    {op.orientation && <Carry on={carry.direction} set={(direction) => setCarry({direction})} label="Tool direction" value="From the toolpath"
      off={!offer.direction} why={`${to} cuts along setup Z`} />}
    {(s.kept.length > 0 || s.reset.length > 0) && <Carry on={carry.settings} set={(settings) => setCarry({settings})} label="Settings"
      value={s.kept.join(', ')} off={!s.kept.length} why={`${to} has none of them`} note={s.reset.length ? `Not in ${to}: ${s.reset.join(', ')}` : ''} />}
    {incomplete(needs) && <p class="note">{needsLine(needs)}</p>}
    {change.error && <p class="note warn" role="alert">{change.error}</p>}
    <div class="acts">
      <button type="button" class="btn primary" disabled={change.busy} onClick={() => applyChange('replace')}>Replace</button>
      <button type="button" class="btn" disabled={change.busy} onClick={() => applyChange('after')}>Add after</button>
      <button type="button" class="btn quiet" disabled={change.busy} onClick={closeChange}>Back</button>
    </div>
  </div>;
}

export function AdderPane() {
  version.value;
  const body = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const setup = setupOf();
  // The search box takes the keys as the pane opens; switching starts at the kind it is now.
  useEffect(() => {
    if (!S.focusFilter) return;
    search.current?.focus({preventScroll:true});
    if (S.switching) body.current?.querySelector('.kindrow.current')?.scrollIntoView({block:'center'});
  }, [S.focusFilter]);
  if (!setup || !S.manifest) return null;
  const args = adderArgs(setup);
  const {commands, hiddenLab} = adderModel(args);
  const switching = S.switching && S.doc?.ops.get(S.switching);
  const index = S.job!.setups.indexOf(setup);
  const filter = S.addFilter ?? '';
  const view = S.addView === 'fits' ? 'fits' : 'all';

  const suggesting = !switching && args.suggestion;
  const change = switching && S.change?.op === switching.id ? S.change as Change : null;
  if (change) return <>
    <div class="phead">
      <h2>{`Change ${switching.name}`}</h2>
      <IconButton icon="close" label="Close" onClick={() => leaveAdding()} />
    </div>
    <div class="pbody adder"><ChangeCard change={change} /></div>
  </>;
  const picks = () => [...body.current?.querySelectorAll<HTMLButtonElement>('.kindpick:not(:disabled)') ?? []];
  const onKey = (e: KeyboardEvent) => {
    const el = e.target as HTMLElement;
    if (el === search.current) {
      // Enter adds the first row the search leaves; Esc closes the pane.
      if (e.key === 'Enter') { e.preventDefault(); if (suggesting) return; const first = commands.find((c: any) => c.best.available); if (first) pickKind(first.best.kind.id, first.best.targetIds); }
      if (e.key === 'ArrowDown') { e.preventDefault(); picks()[0]?.focus(); }
      if (e.key === 'Escape') { e.preventDefault(); leaveAdding(); }
      return;
    }
    if (!el.classList.contains('kindpick')) return;
    // Arrow keys walk the rows; Up from the first goes back to the search.
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const rows = picks();
      const at = rows.indexOf(el as HTMLButtonElement) + (e.key === 'ArrowDown' ? 1 : -1);
      if (at < 0) search.current?.focus(); else rows[Math.min(at, rows.length - 1)]?.focus();
    }
    // Right opens a command to its methods, Left closes it again.
    const cmd = el.dataset.cmd;
    if (cmd && (e.key === 'ArrowRight' || e.key === 'ArrowLeft')) {
      e.preventDefault();
      toggleCommand(cmd, e.key === 'ArrowRight');
      if (e.key === 'ArrowLeft' && el.dataset.method != null) body.current?.querySelector<HTMLElement>(`.cmdrow .kindpick[data-cmd="${CSS.escape(cmd)}"]`)?.focus();
    }
  };

  return <>
    <div class="phead">
      <h2>{switching ? `Change ${switching.name}` : <>Add a toolpath<small>Setup {index + 1}</small></>}</h2>
      <IconButton icon="close" label="Close" onClick={() => leaveAdding()} />
    </div>
    <div class="pbody adder" ref={body} onKeyDown={onKey} onScroll={() => setKindCard(null)} onPointerLeave={() => setKindCard(null)}>
      <div class="addhead" onPointerEnter={() => setKindCard(null)}>
        <div class="box search">
          <Icon name="search" />
          <input ref={search} type="search" class="input" placeholder="Search" aria-label="Search toolpaths" autocomplete="off" spellcheck={false}
            value={filter} onInput={(e) => setAddFilter((e.currentTarget as HTMLInputElement).value)} />
        </div>
        <div class="addfilters">
          <Seg value={view} label="Show" onPick={(v) => setAddView(v)}
            choices={[{value:'all', label:'All'}, {value:'fits', label:'Fits this part'}]} />
          <button type="button" class="btn small labtoggle" aria-pressed={S.addLab !== false} title="List experimental toolpaths"
            onClick={() => setAddView(null, S.addLab === false)}><Flask />Experimental</button>
        </div>
        {!switching && <button type="button" class={cx('btn small wide sugbtn', args.suggestion && 'on')} aria-expanded={Boolean(args.suggestion)}
          onClick={() => toggleSuggestion(setup.id)}>Suggest a set for this setup<Icon name="down" /></button>}
      </div>
      {suggesting ? <Suggestion suggestion={suggesting} /> : <div class="cmds">
        {commands.map((entry: any) => <Command key={entry.command.id} entry={entry} current={args.current} />)}
        {!commands.length && <p class="note empty">{view === 'fits' ? 'No feature on this setup is waiting for a toolpath.' : 'No match.'}</p>}
      </div>}
      {!suggesting && hiddenLab > 0 && <p class="note hidden-lab"><Flask />{hiddenLab} experimental hidden</p>}
    </div>
  </>;
}

// The card beside the pane for the row under the pointer or focus: the
// picture large, what it is for, what to avoid, its axes, and the features
// of this setup still waiting for it.
export function KindCard() {
  version.value;
  const ref = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(0);
  const at = S.adding ? S.kindCard as KindCardAt | null : null;
  const setup = at && setupOf();
  const kind = setup && S.manifest?.kind(at.kind);
  useLayoutEffect(() => {
    const h = ref.current?.offsetHeight ?? 0;
    if (h !== height) setHeight(h);
  });
  if (!at || !kind) return null;
  const {fits, rank} = adderModel(adderArgs(setup));
  const fit = fits.get(kind.id) ?? [];
  const p = kind.picker ?? {};
  const exp = isExperimental(kind);
  const rows: [string, string][] = ([['Good for', p.goodFor], ['Avoid', p.avoid], ['Axes', axisModes(kind).map((m: any) => m.words).join(', ')],
    ['Here', fit.length ? `${fitSentence(S.manifest, fit, rank)} with no toolpath for this yet` : '']] as [string, string][]).filter(([, v]) => v);
  const top = Math.max(16, Math.min(at.top, at.floor - height));
  return <div class={cx('kindcard', exp && 'exp')} ref={ref} style={{top:`${top}px`, right:`${at.right}px`}} role="tooltip">
    <h3>{pickerName(kind)}{exp && <LabTag />}</h3>
    <div class="big"><Glyph name={p.glyph} /></div>
    {p.summary && <p>{p.summary}</p>}
    {rows.length > 0 && <dl>{rows.map(([k, v]) => <Fragment key={k}><dt>{k}</dt><dd>{v}</dd></Fragment>)}</dl>}
    {exp && <div class="labnote">Experimental: it may change between builds.</div>}
  </div>;
}
