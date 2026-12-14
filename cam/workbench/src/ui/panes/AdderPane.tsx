// "Add a toolpath" in the properties pane, for one setup: Fusion's toolpath
// toolbar made into a searchable list. The manifest's commands, each opening
// to the methods that carry it out, with a picture of the path and a line on
// what each is for.
// With a toolpath to switch, the same list changes that toolpath's kind.
// The card beside the pane describes the row under the pointer or focus.
import '../../styles/adder.css';
import { Fragment } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { adderModel, axisModes, isExperimental, pickerName } from '../../../contracts/adder.js';
import { S, version } from '../../app/state.ts';
import { adderArgs, leaveAdding, pickKind, setAddFilter, setAddLab, setKindCard, toggleCommand } from '../../app/select.ts';
import type { KindCardAt } from '../../app/select.ts';
import { applyChange, closeChange, offerFor, setCarry, type Change } from '../../app/construct.ts';
import { changeCommands, geometryWords, incomplete, insertionPoint, needsLine } from '../../../contracts/construct.js';
import { Check, Flask, Icon, IconButton, LabTag, cx } from '../kit.tsx';
import { Glyph } from '../Glyph.tsx';

const setupOf = () => S.job?.setups.find((x) => x.id === S.adding) ?? null;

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

function KindRow({row, label, sub, cmd, method, current, group, children}: {row: any, label: string, sub: string, cmd: string, method?: boolean, group?: boolean, current: string | null, children?: any}) {
  const {kind, available, why} = row;
  const exp = method && isExperimental(kind);
  const now = method && kind.id === current;
  return <div class={cx('kindrow', method ? 'method' : 'cmdrow', exp && 'exp', now && 'current')} onPointerEnter={(e) => group ? setKindCard(null) : showCard(kind.id, e)}>
    <button type="button" class="kindpick" data-cmd={cmd} data-method={method ? '' : undefined} aria-current={now ? 'true' : undefined}
      disabled={!available} title={available ? undefined : why} onClick={() => group ? toggleCommand(cmd) : pickKind(kind.id)} onFocus={(e) => group ? setKindCard(null) : showCard(kind.id, e)}>
      <Glyph name={kind.picker?.glyph} />
      <span class="kt"><span class="kn"><b>{label}</b>{method && <Axes kind={kind} />}{exp && <LabTag />}</span><small>{sub}</small></span>
    </button>
    {children}
  </div>;
}

function Command({entry, current}: {entry: any, current: string | null}) {
  const {command, first, rows, shown, expanded} = entry;
  const methods = rows.filter((r: any) => r.available).map((r: any) => r.method.label).join(' · ');
  return <div class={cx('cmd', expanded && 'open')}>
    <KindRow row={first} group={rows.length > 1} label={command.label} sub={first.available ? methods : first.why} cmd={command.id} current={current}>
      {rows.length > 1 ? <button type="button" class="expand" aria-expanded={expanded} aria-label="Methods" title="Methods"
        onClick={() => toggleCommand(command.id)}><Icon name="down" /></button> : <span class="expand" />}
    </KindRow>
    {shown.length > 0 && <div class="methods">
      {shown.map((row: any) => <KindRow key={row.kind.id} row={row} label={row.method.label} cmd={command.id} method current={current}
        sub={row.available ? row.kind.picker?.summary ?? '' : row.why} />)}
    </div>}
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
  const args = adderArgs();
  const {commands, hiddenLab} = adderModel(args);
  const switching = S.switching && S.doc?.ops.get(S.switching);
  if (S.switching && !switching) return <div class="phead">
    <h2>Toolpath no longer available</h2>
    <IconButton icon="close" label="Close" onClick={() => leaveAdding()} />
  </div>;
  const index = S.job!.setups.indexOf(setup);
  const place = `Setup ${index + 1} · ${insertionPoint(setup, S.addAfter).label}`;
  const filter = S.addFilter ?? '';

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
      // Enter adds only an unambiguous method; Esc closes the pane.
      if (e.key === 'Enter') {
        e.preventDefault();
        const [only] = commands;
        if (commands.length !== 1 || !only.first.available) return;
        if (only.rows.length > 1 && only.shown.length !== 1) { toggleCommand(only.command.id, true); return; }
        const choice = only.shown[0] ?? only.first;
        if (choice.available) pickKind(choice.kind.id);
      }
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
      <h2>{switching ? `Change ${switching.name}` : <>Add a toolpath<small class="add-place" title={place}>{place}</small></>}</h2>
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
          <button type="button" class="btn small labtoggle" aria-pressed={S.addLab !== false} title="List experimental toolpaths"
            onClick={() => setAddLab(S.addLab === false)}><Flask />Experimental</button>
        </div>
      </div>
      <div class="cmds">
        {commands.map((entry: any) => <Command key={entry.command.id} entry={entry} current={args.current} />)}
        {!commands.length && <p class="note empty">No match.</p>}
      </div>
      {hiddenLab > 0 && <p class="note hidden-lab"><Flask />{hiddenLab} experimental hidden</p>}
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
  const p = kind.picker ?? {};
  const exp = isExperimental(kind);
  const rows: [string, string][] = ([['Good for', p.goodFor], ['Avoid', p.avoid], ['Axes', axisModes(kind).map((m: any) => m.words).join(', ')],
  ] as [string, string][]).filter(([, v]) => v);
  const top = Math.max(16, Math.min(at.top, at.floor - height));
  return <div class={cx('kindcard', exp && 'exp')} ref={ref} style={{top:`${top}px`, right:`${at.right}px`}} role="tooltip">
    <h3>{pickerName(kind)}{exp && <LabTag />}</h3>
    <div class="big"><Glyph name={p.glyph} /></div>
    {p.summary && <p>{p.summary}</p>}
    {rows.length > 0 && <dl>{rows.map(([k, v]) => <Fragment key={k}><dt>{k}</dt><dd>{v}</dd></Fragment>)}</dl>}
    {exp && <div class="labnote">Experimental: it may change between builds.</div>}
  </div>;
}
