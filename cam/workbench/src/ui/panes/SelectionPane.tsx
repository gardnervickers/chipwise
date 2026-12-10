// The properties pane for a selection made on the part with nothing open:
// what is picked, which toolpaths already cut it, and the planner's
// suggestions for it, best first. Pointing at a chip lights its feature.
import '../../styles/adder.css';
import { machinedBy } from '../../../contracts/proposals.js';
import { S, litSig, version, viewport } from '../../app/state.ts';
import { addProposal, select, setSelection } from '../../app/select.ts';
import { featureById, selectionFaces } from '../../app/picking.ts';
import { featureLabel } from '../../app/inspect.ts';
import { clock } from '../../lib/format.ts';
import { IconButton, cx } from '../kit.tsx';

const lightFeature = (id: string | null) => viewport.setHighlight(selectionFaces(), id ? featureById(id)?.faces ?? [] : []);

const OptionIcon = () => <svg viewBox="0 0 34 34" aria-hidden="true"><circle cx="17" cy="17" r="10" /><path d="M17 7v20M7 17h20" stroke-dasharray="2 3" /></svg>;

// One toolpath that can be added, aimed at the selection. Its machine time
// sits in a column of its own, kept from the start, so the list does not
// move as the times arrive. Only the suggested options are timed.
function Option({p, timing = false}: {p: any, timing?: boolean}) {
  const plan = p.provider === 'plan';
  const time = Number.isFinite(p.seconds) ? clock(p.seconds) : timing && p.available ? '…' : '';
  const sub = p.available ? plan ? `${p.commands.length} toolpaths` : p.hint ?? '' : p.why;
  return <button type="button" class={cx('opt timed', plan && 'plan')} disabled={!p.available} title={p.available ? undefined : p.why} onClick={() => addProposal(p.id)}>
    <OptionIcon />
    <span><b>{p.label}{p.score >= 100 && !plan && <span class="tag info">Suggested</span>}</b><small>{sub}</small></span>
    <span class="t num">{time}</span>
  </button>;
}

export function SelectionPane() {
  version.value;
  const lit = litSig.value;
  const sel = S.sel;
  if (!sel || !S.manifest || !S.job) return null;
  const picked = sel.ids.map(featureById).filter(Boolean);
  const by = [...new Map(picked.flatMap((f: any) => machinedBy(S.job, f)).map(({op}: any) => [op.id, S.doc?.ops.get(op.id) ?? op])).values()] as any[];
  const names = picked.map((f: any) => featureLabel(S.manifest, f));
  const first = names.at(-1);
  // Plans come first, so Enter takes the first of them; a plan that does
  // not fit is simply not offered.
  const options: any[] = sel.options ?? [];
  const plans = options.filter((o) => o.provider === 'plan' && o.available);
  const single = options.filter((o) => o.provider !== 'plan');
  const suggested = [...plans, ...single.filter((o) => o.available && o.score > 0)];
  const fits = single.filter((o) => o.available && !(o.score > 0));
  const unfit = single.filter((o) => !o.available);
  return <>
    <div class="phead">
      <h2>{first ? `${first.name}${first.dims ? ` ${first.dims}` : ''}` : 'Selection'}{names.length > 1 && <small>+ {names.length - 1} more</small>}</h2>
      <IconButton icon="close" label="Close" onClick={() => setSelection(null)} />
    </div>
    <div class="pbody selpane">
      <div class="sec">
        <span class="label">Selected</span>
        <div class="chips">
          {picked.map((f: any, k: number) => <span key={f.id} class={cx('chip', lit.includes(f.id) && 'lit')}
            onPointerEnter={() => lightFeature(f.id)} onPointerLeave={() => lightFeature(null)}>
            <button type="button" onFocus={() => lightFeature(f.id)} onBlur={() => lightFeature(null)}>{names[k].name}</button>
            <button type="button" class="x" aria-label={`Take ${names[k].name} out`} title="Take it out"
              onClick={() => { lightFeature(null); setSelection(sel.setup, sel.ids.filter((id: string) => id !== f.id)); }}>×</button>
          </span>)}
        </div>
      </div>
      {by.length > 0 && <div class="sec">
        <span class="label">Machined by</span>
        <div class="stack">
          {by.map((op) => <button type="button" key={op.id} class="opt" onClick={() => { setSelection(null); select(op.id); }}>
            <span class="n">{op.n}</span><span><b>{op.name}</b><small>{op.toolDescription ?? ''}</small></span>
          </button>)}
        </div>
      </div>}
      <div class="sec">
        <span class="label">{by.length ? 'Add a toolpath' : 'Not machined yet · add a toolpath'}</span>
        {suggested.length > 0 && <div class="stack">{suggested.map((o) => <Option key={o.id} p={o} timing={sel.timing} />)}</div>}
        {fits.length > 0 && <details class="more" open={!suggested.length}>
          <summary>{suggested.length ? 'Other toolpaths' : 'Choose a toolpath'}<span class="count">{fits.length}</span></summary>
          <div class="stack">{fits.map((o) => <Option key={o.id} p={o} />)}</div>
        </details>}
        {unfit.length > 0 && !sel.checking && <details class="more">
          <summary>Won't fit<span class="count">{unfit.length}</span></summary>
          <div class="stack">{unfit.map((o) => <Option key={o.id} p={o} />)}</div>
        </details>}
        {sel.checking && <p class="note checking">Checking which toolpaths fit…</p>}
      </div>
    </div>
  </>;
}
