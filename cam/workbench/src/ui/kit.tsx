// Small parts every pane uses: buttons, segmented choices, inputs that keep
// what is being typed while the pane redraws, icons.
import type { ComponentChildren, ButtonHTMLAttributes } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { typing } from '../lib/typing.ts';

export const cx = (...names: (string | false | null | undefined)[]) => names.filter(Boolean).join(' ');

// Typing in a box that commits as it goes: `live` says whether typed text is
// whole enough to send once the typing pauses, and `onRestore` puts back what
// the job had when the typing began.
export interface Live {live?: (text: string) => boolean, onRestore?: () => void}
type CommitText = (text: string) => void | false;

// A text box whose value comes from the job but whose typing is its own:
// a redraw while it has focus leaves the typed text and caret alone, and
// leaving it (or Enter) commits. Esc puts the job's value back. A live box
// also commits a whole value once the typing pauses, and Esc drops only what
// has not been sent. A plain commit can return false to restore the job value.
export function Input({value, onCommit, live, onRestore, class:className, ...rest}: {value: string, onCommit: CommitText, class?: string, [attr: string]: any} & Live) {
  const ref = useRef<HTMLInputElement>(null);
  const props = useRef({value, onCommit, live, onRestore});
  props.current = {value, onCommit, live, onRestore};
  const [typed] = useState(() => typing(() => {
    const p = props.current;
    return {value:p.value, send:p.onCommit, ready:p.live, restore:p.onRestore};
  }));
  useEffect(() => typed.drop, []);
  useLayoutEffect(() => {
    const el = ref.current;
    if (el && document.activeElement !== el && el.value !== value) el.value = value;
  });
  const text = (e: Event) => (e.currentTarget as HTMLInputElement).value;
  // Start a numeric edit by replacing the displayed value. Later clicks
  // move the caret normally, including after a live redraw.
  return <input ref={ref} class={cx('input', className as string)} defaultValue={value}
    onFocus={rest.inputMode === 'decimal' ? (e) => e.currentTarget.select() : undefined} {...rest}
    onChange={live ? undefined : (e) => {
      if (onCommit(text(e)) === false) e.currentTarget.value = value;
    }}
    onInput={live ? (e) => typed.input(text(e)) : undefined}
    onCompositionStart={live ? (e) => typed.compose(true, text(e)) : undefined}
    onCompositionEnd={live ? (e) => typed.compose(false, text(e)) : undefined}
    onBlur={live ? (e) => { e.currentTarget.value = typed.done(text(e)); } : undefined}
    onKeyDown={(e) => {
      const el = e.currentTarget as HTMLInputElement;
      // Enter and Esc inside an input method finish or drop its character.
      if (e.isComposing) return;
      if (e.key === 'Enter') el.blur();
      if (e.key === 'Escape') { el.value = live ? typed.cancel() : value; el.blur(); e.stopPropagation(); }
    }} />;
}

// A number box with its unit inside, right-aligned.
export function NumberBox({value, unit, onCommit, placeholder, disabled, id, label, describedBy, invalid, required, live, onRestore}: {value: string, unit?: string, onCommit: CommitText,
  placeholder?: string, disabled?: boolean, id?: string, label?: string, describedBy?: string, invalid?: boolean, required?: boolean} & Live) {
  const width = unit ? Math.max(30, unit.length * 6.5 + 14) : 0;
  return <div class={cx('box', unit && 'unit')} style={unit ? {'--unit-w':`${width}px`} as any : undefined}>
    <Input value={value} onCommit={onCommit} live={live} onRestore={onRestore} inputMode="decimal" placeholder={placeholder} disabled={disabled} id={id} aria-label={label} aria-describedby={describedBy} aria-invalid={invalid} required={required} class="num" />
    {unit && <span class="u">{unit}</span>}
  </div>;
}

export interface Choice<T extends string = string> {value: T, label: ComponentChildren, disabled?: boolean, title?: string}

export function Seg<T extends string>({value, choices, onPick, label, full}: {value: T | null | undefined, choices: Choice<T>[], onPick: (v: T) => void, label?: string, full?: boolean}) {
  return <div class={cx('seg', full && 'full')} role="group" aria-label={label}>
    {choices.map((c) => <button type="button" key={c.value} aria-pressed={c.value === value} disabled={c.disabled} title={c.title}
      onClick={() => c.value !== value && onPick(c.value)}>{c.label}</button>)}
  </div>;
}

export function Select<T extends string>({value, choices, onPick, disabled, id, label, required}: {value: T | null | undefined, choices: Choice<T>[], onPick: (v: T) => void, disabled?: boolean, id?: string, label?: string, required?: boolean}) {
  return <select class="input" id={id} aria-label={label} disabled={disabled} required={required} value={value ?? ''}
    onChange={(e) => onPick((e.currentTarget as HTMLSelectElement).value as T)}>
    {choices.map((c) => <option key={c.value} value={c.value} disabled={c.disabled} title={c.title}>{c.label}</option>)}
  </select>;
}

export function Check({checked, onChange, children, disabled}: {checked: boolean, onChange: (on: boolean) => void, children: ComponentChildren, disabled?: boolean}) {
  return <label class="check"><input type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange((e.currentTarget as HTMLInputElement).checked)} />{children}</label>;
}

// Icons, drawn with strokes in a 16 box so they take the text colour.
const PATHS: Record<string, string> = {
  undo:'M5.5 4 2.5 7l3 3M2.5 7h7a4 4 0 0 1 0 8H8',
  redo:'M10.5 4l3 3-3 3M13.5 7h-7a4 4 0 0 0 0 8H8',
  save:'M3 2.5h8l2.5 2.5v8.5h-10.5zM5.5 2.5v3.5h4.5v-3.5M5 13.5v-4.5h6v4.5',
  post:'M8 2.5v8M4.5 7 8 10.5 11.5 7M3 13.5h10',
  open:'M2.5 5V3.5h4l1.5 1.5h5.5v8h-11zM2.5 7h11',
  home:'M2.5 8 8 3l5.5 5M4 7v6h8V7',
  fit:'M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10',
  plus:'M8 3v10M3 8h10',
  close:'M4 4l8 8M12 4 4 12',
  chev:'M6 3.5 10.5 8 6 12.5',
  down:'M4 6l4 4 4-4',
  edit:'M10.5 2.8 13.2 5.5 6 12.7 2.8 13.2 3.3 10z',
  swap:'M2.5 5h11l-3-3M13.5 11h-11l3 3',
  power:'M8 2.5v5M4.6 4.6a5 5 0 1 0 6.8 0',
  trash:'M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.7 8.5h5.6l.7-8.5',
  copy:'M5.5 5.5h7v7h-7zM3.5 10.5v-7h7',
  play:'M4.5 2.5v11l9-5.5z',
  pause:'M4 2.5h3v11H4zM9 2.5h3v11H9z',
  previous:'M4 3v10M12 3 5 8l7 5z',
  next:'M12 3v10M4 3l7 5-7 5z',
  layers:'M8 2.5 14 6 8 9.5 2 6zM2 9l6 3.5L14 9',
  target:'M8 2v3M8 11v3M2 8h3M11 8h3M8 5.2a2.8 2.8 0 1 0 .01 0',
  shop:'M2.5 6.5h11l-1 7h-9zM5.5 6.5V5a2.5 2.5 0 0 1 5 0v1.5',
  machine:'M3 13.5h10M4.5 13.5V4h7v9.5M6.5 4V2.5h3V4M8 8v2.5',
  lock:'M8 1.5v2.2M8 12.3v2.2M1.5 8h2.2M12.3 8h2.2M8 4.3a3.7 3.7 0 1 0 .01 0',
  cube:'M8 2 13.5 5v6L8 14 2.5 11V5zM2.5 5 8 8l5.5-3M8 8v6',
  eye:'M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8zM8 6.2a1.8 1.8 0 1 0 .01 0',
  check:'M3 8.5 6.5 12 13 4.5',
  dots:'M4 8h.01M8 8h.01M12 8h.01',
  flip:'M8 2.5v11M5 5 8 2.5 11 5M5 11l3 2.5 3-2.5',
  search:'M7 2.5a4.5 4.5 0 1 0 .01 0M10.3 10.3 13.5 13.5',
  zoomIn:'M7 2.5a4.5 4.5 0 1 0 .01 0M10.3 10.3 13.5 13.5M5 7h4M7 5v4',
  zoomOut:'M7 2.5a4.5 4.5 0 1 0 .01 0M10.3 10.3 13.5 13.5M5 7h4',
  file:'M4 1.5h5.5L12.5 4.5v10h-8.5zM9.5 1.5v3h3',
  warn:'M8 2 14.5 13.5h-13zM8 6.5v3.5M8 11.8v.01',
  panel:'M2.5 3h11v10h-11zM6.5 3v10',
};

export function Icon({name, title}: {name: keyof typeof PATHS | string, title?: string}) {
  return <svg viewBox="0 0 16 16" aria-hidden={title ? undefined : true} role={title ? 'img' : undefined}>{title && <title>{title}</title>}<path d={PATHS[name] ?? ''} /></svg>;
}

export function IconButton({icon, label, onClick, pressed, disabled, small, class:className, ...rest}: {icon: string, label: string, onClick?: (e: MouseEvent) => void,
  pressed?: boolean, disabled?: boolean, small?: boolean, class?: string} & Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'icon' | 'onClick' | 'class'>) {
  return <button type="button" class={cx('ico', small && 'small', className)} aria-label={label} title={label} aria-pressed={pressed} disabled={disabled} onClick={onClick} {...rest}>
    <Icon name={icon} />
  </button>;
}

// The experimental mark: a small flask.
export const Flask = () => <svg class="flask" viewBox="0 0 10 10" aria-hidden="true" style={{width:'10px', height:'10px', fill:'none', stroke:'currentColor', strokeWidth:1.2}}><path d="M4 1v3L1.5 8.5h7L6 4V1M3.5 1h3" /></svg>;
export const LabTag = () => <span class="tag lab"><Flask />Experimental</span>;
