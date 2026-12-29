import type { ComponentChildren } from 'preact';
import { fieldGroups } from '../../contracts/fields.js';
import { timingTitle } from '../../contracts/feedback.js';
import { clock, num } from '../lib/format.ts';
import { Figure } from './fields/FieldHelp.tsx';
import { cx } from './kit.tsx';

const icons = {
  cutter:'M6 2h8v5l-2 2v7l-2 2-2-2V9L6 7z M8 12l4-3m-4 7 4-4',
  feeds:'M3 14a7 7 0 1 1 14 0H3z M10 12l3-4 M6 10l-1-1',
  setup:'M6 3v14m8-14v14 M3 7h6m2 6h6',
  levels:'M7 3h10M7 10h7m-7 7h10 M3 4v12m-2-2 2 2 2-2m-4-8 2-2 2 2',
  cut:'M2 5h14m-2-2 2 2-2 2M18 10H4m2-2-2 2 2 2M2 15h14m-2-2 2 2-2 2',
  stock:'m3 7 7-4 7 4v7l-7 4-7-4V7Zm0 0 7 4 7-4m-7 4v7',
  entry:'M2 4h4l6 11h6m-3-3 3 3-3 3',
  transfer:'M2 15h2l3-9h6l3 9h2 M7 3h6',
};

export function OperationSection({icon, title, detail, primary, children}: {
  icon: keyof typeof icons;
  title: string;
  detail?: string;
  primary?: boolean;
  children: ComponentChildren;
}) {
  return <section class={cx('op-settings-card', `op-settings-${icon}`, primary && 'primary-settings')} aria-label={title}>
    <header class="op-settings-head">
      <svg viewBox="0 0 20 20" aria-hidden="true"><path d={icons[icon]} /></svg>
      <h3>{title}</h3>
      {detail && <span title={detail}>{detail}</span>}
    </header>
    {children}
  </section>;
}

// Keep a manifest checkbox and its visible children in the same section,
// even when the children carry a different family (e.g. ramp angle and feed).
export function fieldsByFamily(fields: any[], families: readonly string[]) {
  const matched: any[] = [], other: any[] = [];
  for (const {field, children} of fieldGroups(fields)) {
    (families.includes(field.family) ? matched : other).push(field, ...children);
  }
  return [matched, other] as const;
}

export function motionTime(seconds: number | undefined) {
  if (seconds == null || !Number.isFinite(seconds) || seconds <= 0) return '';
  return seconds >= 60 ? clock(seconds) : `${num(seconds, 2)} s`;
}

export function OperationMotion({op}: {op: any}) {
  const time = op.timeBreakdown;
  if (!time) return null;
  const rows = [
    ['Rapids', motionTime(time.rapids)], ['Linking', motionTime(time.linking)],
    ['Ramps', motionTime(time.ramps)], ['Plunges', motionTime(time.plunges)],
  ].filter(([, value]) => value);
  if (!rows.length) return null;
  return <OperationSection icon="transfer" title="Motion estimate">
    <dl class="op-settings-motion" title={timingTitle(op.timing)}>
      {rows.map(([label, value]) => <div key={label}>
        <dt>{label}</dt><dd class="num">{value}</dd>
      </div>)}
    </dl>
  </OperationSection>;
}

// Use the same illustration as the field help. It depicts the setting,
// while the viewport and numeric readouts show the actual plan.
export function OperationGuide({fields, figures}: {fields: any[], figures: readonly string[]}) {
  for (const figure of figures) {
    const help = fields.find(field => field.help?.figure === figure)?.help;
    if (help) return <div class="op-settings-guide" aria-hidden="true">
      <Figure {...help} />
    </div>;
  }
  return null;
}
