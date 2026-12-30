// The job's panels in the right pane: the machine, the material, the model
// (and a newer version of it), the bodies of the file, and one setup at a
// time in Fusion's order of tabs: where the work zero is (WCS), the stock,
// and what holds the part. Every press goes to panelAction in app/setup.ts.
import '../../styles/jobpanel.css';
import { CornerBlend } from '../CornerBlend.tsx';
import type { ComponentChildren } from 'preact';
import { useEffect, useRef, useState } from 'preact/hooks';
import { axisMap, barSize, boxRows, lineAxis, minimumExtra, needsPartBody, orientPlacement, reimportLines, rotaryWords, stockKind, stockRotation } from '../../../contracts/setuppanel.js';
import { PLACES, PRESETS, fixtureSeat, forSetup, inWork } from '../../../contracts/items.js';
import { originWords } from '../../../contracts/snaps.js';
import { stateOf, widgetOf } from '../../../contracts/fields.js';
import { S, toast, version } from '../../app/state.ts';
import { compareMeshLimit, compareModel, useModel } from '../../app/session.ts';
import { closePanel } from '../../app/select.ts';
import { machineChoice, machineRecords } from '../../app/machines.ts';
import { configField, configFields, ConfigNeeds, Required } from '../Config.tsx';
import { materialChosen, materialRecords } from '../../app/shop.ts';
import { pickName, zeroPicking } from '../../app/picking.ts';
import { edit } from '../../app/edits.ts';
import { barFields, changeItems, fixtureKindField, hoverBody, modelBounds, panelAction, panelNumber, panelStep, rotaryOf, setupNow, setupOf, stockNow } from '../../app/setup.ts';
import { get, num, plural, sentence } from '../../lib/format.ts';
import { Fields } from '../fields/Fields.tsx';
import { Icon, IconButton, Input, NumberBox, cx } from '../kit.tsx';

const AX = ['X', 'Y', 'Z'];
const mm = (v: number) => num(v, 2);
const act = (name: string, v?: any) => () => panelAction(name, v);

// ---------- small parts ----------

// A row of choices where pressing the pressed one acts again (re-arms an
// axis, stops picking a zero), unlike kit's Seg.
function Choices({value, items, name, full, label}: {value: string | null | undefined, items: [string, ComponentChildren, boolean?, string?][], name: string, full?: boolean, label?: string}) {
  return <div class={cx('seg', full && 'full', name === 'wcs' && 'jp-offsets')} role="group" aria-label={label}>
    {items.map(([v, text, off, tip]) => <button type="button" key={v} aria-pressed={v === value} disabled={off} title={tip} onClick={act(name, v)}>{text}</button>)}
  </div>;
}

const Row = ({label, children, title}: {label: ComponentChildren, children: ComponentChildren, title?: string}) =>
  <div class="jp-row"><span class="jp-lab" title={title}>{label}</span><div class="jp-ctl">{children}</div></div>;

const Axis = ({a}: {a: string}) => <span class={`jp-an a-${a.toLowerCase()}`}>{a.toUpperCase()}</span>;

function Sec({label, aside, children, class:className}: {label?: ComponentChildren, aside?: ComponentChildren, children: ComponentChildren, class?: string}) {
  return <div class={cx('sec', className)}>
    {(label || aside) && <div class="jp-head"><span class="label">{label}</span>{aside}</div>}
    {children}
  </div>;
}

// A size with − and +. While a stock handle is dragged in the view, the
// size it would set shows here as it moves.
function Stepper({label, k, value, step = 0.5, min = null, minContext = '', unit = 'mm'}: {
  label: string, k: string, value: number, step?: number, min?: number | null, minContext?: string, unit?: string,
}) {
  version.value;
  const live = S.stockDrag?.key === k ? S.stockDrag.value : value;
  const field = configField({id:'setup-' + k, label, required:true, value:live});
  const shown = field.missing ? '' : mm(live);
  return <div class={cx('jp-step', S.stockDrag?.key === k && 'live')} data-missing={field.missing || undefined}>
    <button type="button" class="ico small" aria-label={`Less ${label}`} title={`−${step} ${unit}`}
      disabled={field.missing || min != null && live - step < min - 1e-9} onClick={() => panelStep(k, live, -step)}>−</button>
    <NumberBox id={field.id} required={field.required} value={shown} unit={unit} label={label} onCommit={(text) => {
      const decimal = text.trim().replace(',', '.');
      if (!/^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(decimal)) return false;
      const n = Number(decimal);
      if (!Number.isFinite(n)) return false;
      if (min != null && n < min) {
        toast(`${label} must be at least ${num(min, 6)} ${unit}${minContext}.`);
        return false;
      }
      if (text !== shown) panelNumber(k, n);
    }} />
    <button type="button" class="ico small" aria-label={`More ${label}`} title={`+${step} ${unit}`} disabled={field.missing} onClick={() => panelStep(k, live, step)}>+</button>
    <Required field={field} />
  </div>;
}

function Head({title, sub}: {title: ComponentChildren, sub?: ComponentChildren}) {
  return <div class="phead">
    <h2>{title}{sub && <small>{sub}</small>}</h2>
    <IconButton icon="close" label="Close" onClick={closePanel} />
  </div>;
}

// ---------- machine ----------

function machineSub(m: any) {
  if (m.baseAvailable === false) return 'Base machine unavailable';
  const axes = `X Y Z${m.rotaryAxes?.length ? ' + ' + m.rotaryAxes.join(' ') : ''}`;
  const travel = m.travelX ? ` · ${m.travelX} × ${m.travelY} × ${m.travelZ}` : '';
  return `${axes}${travel} · ${Math.round(m.rpmMax)} rpm`;
}

// Changing the job's machine asks first: the card picked waits under a
// Switch / Keep row until one is pressed.
function MachinePanel() {
  version.value;
  const machines = machineRecords();
  const machine = S.job?.settings?.machine;
  const current = machineChoice();
  const saved = Array.isArray(S.shop.store.machines) && machine?.shopId && !machines.some(m => m.id === current);
  const first = machines.find(m => m.baseAvailable !== false);
  const fields = configFields([{id:'job-machine', label:'Machine', required:true, value:current}]);
  const asking = S.panel?.asking ?? null;
  const name = (id: string) => machines.find((m: any) => m.id === id)?.name ?? id;
  return <>
    <Head title={<>Machine<Required field={fields.get('job-machine')} /></>} />
    <div class="pbody"><div class="sec">
      {saved && <p class="note">{machine.shopName ?? current} · Saved in this job. The Shop profile was removed.</p>}
      <ConfigNeeds fields={fields} />
      <div class="jp-list">
      {machines.map(m => <div key={m.id} class={cx('jp-cardwrap', m.id === asking && 'ask')}>
        <button type="button" id={m === first ? 'job-machine' : undefined} disabled={m.baseAvailable === false} class={cx('jp-card', m.id === current && 'on')} aria-pressed={m.id === current} onClick={act('machine', m.id)}>
          <span><b>{m.name}</b><small>{machineSub(m)}</small></span>
          {m.id === current && <Icon name="check" />}
        </button>
        {m.id === asking && <div class="jp-ask">
          <button type="button" class="btn quiet small" title={`Keep ${name(current)}`} onClick={act('machine-no')}>Keep current</button>
          <button type="button" class="btn primary small" title={`Switch the job to ${m.name}`} onClick={act('machine-yes', m.id)}>Switch machine</button>
        </div>}
      </div>)}
    </div></div>
    {current && <Sec label="Corner blending">
      <CornerBlend profile={machine?.profileId} value={S.job!.settings.machine.cornerBlendMm} commit={(v) => panelAction('corner-blend', v)} />
    </Sec>}
    </div>
  </>;
}

// ---------- material ----------

// Materials by group, saved ones under their own group.
function MaterialPanel() {
  version.value;
  const current = materialChosen();
  const fields = configFields([{id:'job-material', label:'Material', required:true, value:current}]);
  const groups = new Map<string, any[]>();
  for (const m of materialRecords()) {
    const g = m.mine ? 'Saved' : m.group ?? 'Other';
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g)!.push(m);
  }
  return <>
    <Head title={<>Material<Required field={fields.get('job-material')} /></>} />
    <div class="pbody"><ConfigNeeds fields={fields} />{[...groups].map(([g, list], i) => <Sec key={g} label={g}><div class="jp-list">
      {list.map((m, j) => <button type="button" key={m.id} id={!i && !j ? 'job-material' : undefined} class={cx('jp-card sm', m.id === current && 'on')} aria-pressed={m.id === current} onClick={act('material', m.id)}>
        <span><b>{m.name ?? m.id}</b>{m.recommendedCoolant && <small>Coolant {m.recommendedCoolant}</small>}</span>
        {m.id === current && <Icon name="check" />}
      </button>)}
    </div></Sec>)}</div>
  </>;
}

// ---------- model ----------

// The features a re-import can name: not edges, and not a bare face,
// which a count of faces says as well; each with its hover name.
function movedFeatures() {
  return [...S.features.values()].flat()
    .filter((f: any) => S.manifest!.feature(f.kind)?.address !== 'edges' && !/ face$/i.test(f.name ?? ''))
    .map((f: any) => ({...f, name:pickName(f)}));
}

// What a detached setup or toolpath is called in the job browser.
function entityName(kind: string, id: string) {
  if (kind === 'setup') {
    const i = S.job?.setups.findIndex((s) => s.id === id) ?? -1;
    return i >= 0 ? `Setup ${i + 1}` : 'A setup';
  }
  return S.doc?.ops.get(id)?.name ?? 'A toolpath';
}

// Where a newer STEP comes in: dropped anywhere on the workbench, or chosen.
// The start screen's "New version" asks for the file through S.chooseModel.
function Drop() {
  version.value;
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (!S.chooseModel) return;
    S.chooseModel = false;
    input.current?.click();
  });
  return <label class="jp-drop">
    <Icon name="file" />
    <span>Drop the new version here, or <span class="link">choose a file</span></span>
    <input ref={input} type="file" accept=".step,.stp" hidden onChange={(e) => {
      const el = e.currentTarget as HTMLInputElement;
      void compareModel(el.files?.[0]);
      // Cleared, so choosing the same file again (saved over since) is a change.
      el.value = '';
    }} />
  </label>;
}

function MeshPrecision() {
  const file = S.job?.file;
  const current = file?.meshLimitMm ?? null;
  const [text, setText] = useState(current == null ? '' : String(current));
  const mesh = configField({id:'model-mesh-limit', label:'Mesh deflection limit (mm)', value:text, required:false});
  const limit = text.trim() === '' ? null : Number(text);
  const invalid = limit != null && !Number.isFinite(limit);
  return <Sec label="Mesh precision">
    {file?.meshDeflectionMm != null && <div class="kv"><span>Current nominal deflection</span><span>{file.meshDeflectionMm} mm</span></div>}
    <div class="kv">
      <label for={mesh.id}>{mesh.label}</label>
      <input id={mesh.id} required={mesh.required} class="input" inputMode="decimal" value={text} placeholder="Default"
        aria-describedby="model-mesh-limit-help" aria-invalid={invalid}
        onInput={e => setText(e.currentTarget.value)} />
    </div>
    <p class="note" id="model-mesh-limit-help">{invalid
      ? 'Enter a number in millimetres.'
      : 'Change the tessellation of this STEP. Applying the result replans the toolpaths. Clear the limit to restore the default.'}</p>
    <div class="acts"><button type="button" class="btn small" disabled={invalid || limit === current}
      onClick={() => void compareMeshLimit(limit)}>Compare resolution</button></div>
  </Sec>;
}

function ModelPanel() {
  version.value;
  const file = S.job?.file?.name ?? 'the model';
  const r = S.reimport;
  const setups = S.job?.setups.length ?? 0, ops = S.doc?.ops.size ?? 0;
  const keep = `${plural(setups, 'setup')} and ${plural(ops, 'toolpath')}`;
  const Lines = ({items}: {items: string[]}) => <ul class="jp-lines">{items.map((t) => <li key={t}>{t}</li>)}</ul>;
  let body: ComponentChildren, foot: ComponentChildren = null;
  if (!r) {
    body = <>
      <Sec label="New version">
        <div class="kv"><span>File</span><b>{file}</b></div>
        <div class="kv"><span>Moves over</span><span>{keep}</span></div>
        <Drop />
      </Sec>
      {S.job?.file?.modelBounds && <MeshPrecision key={S.jobId} />}
    </>;
  } else if (r.error) {
    body = <>
      <Sec><div class="callout bad">{r.error}</div><Drop /></Sec>
      {S.job?.file?.modelBounds && <MeshPrecision key={S.jobId} />}
    </>;
  } else if (!r.report) {
    body = <Sec label="Comparing">
      <div class="jp-busy"><span class="spinner" /><span>{r.name}</span></div>
    </Sec>;
  } else {
    const {changed, detached} = reimportLines(r.report, entityName, movedFeatures());
    body = <>
      <Sec label="What changed" aside={<span class="jp-now" title={r.name}>{r.name}</span>}>
        {r.meshLimitMm !== undefined && <p class="note">
          Apply the {r.meshLimitMm == null ? 'default' : r.meshLimitMm + ' mm'} limit and replan this job.
          {r.report.meshDeflectionMm != null && ` This import has ${r.report.meshDeflectionMm} mm nominal deflection.`}
        </p>}
        {changed.length ? <Lines items={changed} /> : <p class="note">Every face and edge is where it was.</p>}
      </Sec>
      <Sec label="Stays attached">
        <p class="note">{detached.length ? `${keep}, except:` : `${keep}. Zeros and toolpaths follow the new shape.`}</p>
        {detached.length > 0 && <Lines items={detached} />}
        {r.report.canApply === false && <p class="callout bad">Remove or replace the detached geometry picks before applying this model.</p>}
      </Sec>
    </>;
    foot = <div class="jp-foot">
      <button type="button" class="btn quiet" disabled={r.applying} onClick={act('notnow')}>Not now</button>
      <button type="button" class="btn primary" disabled={r.applying || r.report.canApply === false} onClick={() => void useModel()}>{r.applying ? 'Opening…' : r.meshLimitMm !== undefined ? 'Use this resolution' : r.product != null ? 'Use this part' : 'Use this version'}</button>
    </div>;
  }
  return <>
    <Head title="Model" sub={S.job?.file?.name} />
    <div class="pbody">{body}</div>
    {foot}
  </>;
}

// ---------- bodies ----------

// A body by its ID: another product of the file by its name, a solid of
// the part by its place in the list.
function bodyName(id: string) {
  const bodies = S.bodies?.bodies ?? [];
  const index = bodies.findIndex((b: any) => b.id === id);
  return bodies[index]?.name || `Body ${index + 1}`;
}

const ROLES: [string, string, string][] = [['part', 'Part', 'Every other body'], ['stock', 'Stock', 'Made from the part'], ['fixture', 'Fixture', 'Generated']];

function BodiesPanel() {
  version.value;
  const role = S.panel?.role ?? 'part';
  const sel = S.bodies?.selection ?? {};
  const roles = configFields(ROLES.map(([id, label]) => ({
    id:'job-body-' + id, label, value:sel[id], required:id === 'part',
    present:id === 'part' ? !needsPartBody(S.job, S.bodies) : sel[id] != null,
    reveal:act('role', id),
  })));
  const needsPart = roles.get('job-body-part')!.missing;
  const size = (b: any) => [0, 1, 2].map((k) => num(b.bounds.max[k] - b.bounds.min[k], 1)).join(' × ');
  const roleLabel = ROLES.find(([r]) => r === role)?.[1] ?? '';
  return <>
    <Head title={needsPart && role === 'part' ? 'Pick the part' : 'Bodies'} sub={S.bodies?.bodies?.length} />
    <div class="pbody">
      <ConfigNeeds fields={roles} />
      <Sec label="Roles"><div class="jp-roles">
        {ROLES.map(([r, label, none]) => {
          const v = sel[r];
          // In an assembly the part is the product the job read, unless
          // one of its own solids is picked.
          const read = (S.bodies?.bodies ?? []).find((b: any) => b.product == null && b.name);
          if (r === 'part' && needsPart) none = 'No part selected';
          else if (r === 'part' && v == null && read) none = read.name;
          return <div key={r} class={cx('jp-role', role === r && 'on')}>
            <button type="button" id={'job-body-' + r} data-missing={roles.get('job-body-' + r)?.missing || undefined} aria-pressed={role === r} onClick={act('role', r)}>
              <small>{label}<Required field={roles.get('job-body-' + r)} /></small><b class={cx(v == null && 'faint')}>{v != null ? bodyName(v) : none}</b>
            </button>
            {v != null && <IconButton icon="close" small label={`Clear the ${label.toLowerCase()} body`} onClick={act('unbody', r)} />}
          </div>;
        })}
      </div></Sec>
      <Sec label="Bodies in the file" aside={<span class="jp-now">Pick the {roleLabel.toLowerCase()}</span>}>
        <div class="jp-list" onMouseLeave={() => hoverBody(null)}>
          {(S.bodies?.bodies ?? []).map((b: any) => {
            // The assembly part the job read is the part while no solid is picked.
            const read = sel.part == null && b.product == null && !!b.name;
            const unavailable = role === 'part' && b.canMachine === false;
            const has = ROLES.find(([r]) => sel[r] === b.id || r === 'part' && read);
            return <button type="button" key={b.id} class={cx('jp-card sm', (sel[role] === b.id || role === 'part' && read) && 'on', S.bodyHot === b.id && 'hot')}
              disabled={unavailable} title={unavailable ? 'Only the first occurrence of a product can be machined.' : undefined}
              onMouseEnter={() => hoverBody(b.id)} onClick={act('body', b.id)}>
              <span><b>{bodyName(b.id)}</b><small class="num">{size(b)} mm · {unavailable ? 'Stock or fixture only' : b.product != null ? 'Assembly part' : `${b.faces} faces`}</small></span>
              {has && <span class="tag info">{has[1]}</span>}
            </button>;
          })}
        </div>
      </Sec>
    </div>
  </>;
}

// ---------- setup: WCS ----------

const AXIS_ROWS: Record<string, string[]> = {zx:['z', 'x'], zy:['z', 'y'], xy:['x', 'y']};

// Where an axis of the setup comes from, in words.
function axisSource(setup: any, axis: string) {
  const rows = setup.frame?.rotation ?? [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  const dir = rows['xyz'.indexOf(axis)];
  const from = setup.axes?.[axis]?.from;
  const k = [0, 1, 2].find((i) => Math.abs(dir[i]) > 0.999);
  const along = k != null ? `Model ${dir[k] > 0 ? '+' : '−'}${AX[k]}` : 'At an angle';
  if (from?.face != null) return `Face · ${along}`;
  if (from?.edge != null) return `Edge · ${along}`;
  return along;
}

// Which way A+ turns, seen from the tailstock: a setting of the machine,
// said plainly while nobody has checked it on the machine.
function Sign({sign}: {sign: any}) {
  if (!sign) return null;
  const from = sign.source === 'job' ? 'Set for this job' : sign.verified ? 'Checked on this machine' : 'From the machine profile';
  return <Sec label="A+ turns">
    <Choices full name="asign" value={String(sign.value ?? 1)} items={[['1', 'Counter-clockwise'], ['-1', 'Clockwise']]} label="A+ turns, seen from the tailstock" />
    {sign.verified ? <p class="note jp-small">Seen from the tailstock · {from}</p>
      : <div class="callout"><span>Seen from the tailstock · {from}, not yet checked: jog A+ to confirm.</span></div>}
  </Sec>;
}

function Machine3or4({rotary}: {rotary: any}) {
  return <Sec label="Axes">
    <Choices full name="axes" value={rotary.on ? '4' : '3'} label="Machine axes"
      items={[['3', '3-axis'], ['4', '4th axis (A)', !rotary.machine, rotary.machine ? '' : 'This machine has no rotary axis']]} />
  </Sec>;
}

// On the A axis: the bar it runs along, where the line comes from, and
// where X0 sits along it. Y0 and Z0 sit on the axis.
function Rotary({setup, rotary}: {setup: any, rotary: any}) {
  version.value;
  const picking = S.armed === 'a';
  const along = rotary.axis?.source === 'set' && rotary.axis.face == null && rotary.axis.edge == null ? lineAxis(rotary.axis.direction) : null;
  const bars = rotary.axis?.candidates ?? [];
  const axis = configField({id:'setup-rotary', label:'A axis', value:rotary.axis?.direction, required:true, present:!picking && !!rotary.axis});
  return <>
    <Sec label={<>A axis along<Required field={axis} /></>}>
      {bars.length > 0 && <div class="jp-bars" role="group" aria-label="Bar along">
        {bars.map((b: any) => <button type="button" key={b.axis} aria-pressed={along === b.axis} onClick={act('abar', b.axis)}
          title={`A bar along the part's ${b.axis.toUpperCase()}, ${mm(b.length)} mm long`}>
          <b>Part {b.axis.toUpperCase()}</b>
          <small class="num">Ø{mm(Math.ceil(b.barDiameter * 10) / 10)} × {mm(b.length)}</small>
        </button>)}
      </div>}
      <div class="jp-axis">
        <Axis a="a" />
        <button type="button" id={axis.id} data-missing={axis.missing || undefined} class={cx('jp-src', picking && 'on')} aria-pressed={picking} onClick={act('arm', 'a')}>
          {picking ? 'Pick a round face or an edge…' : along ? 'Or pick a round face or an edge' : rotaryWords(rotary.axis)}
        </button>
        <button type="button" class="ico small" title="Turn the part end for end" aria-label="Turn the part end for end"
          aria-pressed={Boolean(setup.rotaryReversed)} onClick={act('arev')}>⇄</button>
      </div>
      <p class="note jp-small">Y0 and Z0 sit on the A axis.</p>
    </Sec>
    <Sign sign={rotary.sign} />
    <Sec label="X0 at">
      <Choices full name="ax0" value={setup.origin?.x ?? (setup.rotaryReversed ? 'min' : 'max')} items={[['min', 'Left end'], ['center', 'Middle'], ['max', 'Right end']]} label="X0 along the A axis" />
    </Sec>
  </>;
}

function Orientation({setup}: {setup: any}) {
  version.value;
  const orient = S.orient.get(setup.id) ?? 'zx';
  const rows = AXIS_ROWS[orient] ?? [];
  // An existing setup already has a frame. A pick is only outstanding
  // while the operator is actively replacing an axis.
  const fields = configFields(rows.map(axis => ({
    id:'setup-axis-' + axis, label:axis.toUpperCase() + ' axis', required:true, present:S.armed !== axis,
  })));
  return <Sec label="Orientation" aside={<span class="jp-tools">
    <button type="button" class="btn quiet small" title="Turn 90° about Z" onClick={act('turn')}>↻ 90°</button>
    <button type="button" class="btn quiet small" title="Orientation as modelled" onClick={act('reset')}>Reset</button>
  </span>}>
    <Choices full name="orient" value={orient} label="Orient from" items={[['model', 'Model'], ['zx', 'Z + X'], ['zy', 'Z + Y'], ['xy', 'X + Y']]} />
    {rows.length > 0 && <div class="jp-axes">{rows.map((axis) => {
      const field = fields.get('setup-axis-' + axis)!;
      const on = field.missing;
      const text = on ? (axis === 'y' && S.pendingX ? 'Now pick Y…' : 'Pick a face or edge…') : axisSource(setup, axis);
      return <div class="jp-axis" key={axis}>
        <Axis a={axis} />
        <button type="button" id={field.id} data-missing={on || undefined} class={cx('jp-src', on && 'on')} aria-pressed={on} title={`Pick a face or edge for ${axis.toUpperCase()}`} onClick={act('arm', axis)}>{text}<Required field={field} /></button>
        <IconButton icon="flip" small label={`Flip ${axis.toUpperCase()}`} onClick={act('flip', axis)} />
      </div>;
    })}</div>}
  </Sec>;
}

function Zero({setup}: {setup: any}) {
  version.value;
  const origin = setup.origin ?? {};
  const picking = zeroPicking();
  const box = S.snapBox ?? 'stock';
  const src = Array.isArray(origin.custom) ? 'point' : origin.reference === 'part' ? 'part' : 'stock';
  const zero = configField({id:'setup-zero', label:'Zero', required:true, present:!picking});
  return <Sec label={<>{zero.label}<Required field={zero} /></>} class={cx('jp-zero', picking && 'live')}>
    <p class="jp-where">{originWords(origin) || 'Stock · top, front-left corner'}</p>
    <Choices full name="zero" value={picking ? box : src} label="Pick the zero from"
      items={[['stock', 'Stock box'], ['part', 'Model box'], ['point', 'Point on part']]} />
    {picking && <p class="note jp-small jp-live">Click {box === 'point' ? 'a point on the part' : 'a point on the box'} to put the zero there · Esc to stop</p>}
  </Sec>;
}

function Offsets({setup, onAxis}: {setup: any, onAxis: boolean}) {
  const shift = setup.origin?.offset ?? [0, 0, 0];
  const offset = configField({id:'wcs', label:'Work offset', required:true, value:setup.wcs ?? 'G54'});
  const choices = S.manifest!.entity('setup').fields.find((f: any) => f.key === offset.id).choices;
  return <>
    <Sec label={<>{offset.label}<Required field={offset} /></>}>
      <Choices full name={offset.id} value={String(offset.value)} label={offset.label} items={choices.map((g: any) => [g.value, g.label])} />
    </Sec>
    <Sec label="Shift the zero">
      {(onAxis ? AX.slice(0, 1) : AX).map((a, i) => <Row key={a} label={<><Axis a={a} />Shift</>}><Stepper label={`${a} shift`} k={`shift.${i}`} value={shift[i] ?? 0} /></Row>)}
    </Sec>
  </>;
}

function WcsTab({setup, rotary}: {setup: any, rotary: any}) {
  return <>
    {rotary.machine && <Machine3or4 rotary={rotary} />}
    {rotary.on ? <Rotary setup={setup} rotary={rotary} /> : <><Orientation setup={setup} /><Zero setup={setup} /></>}
    <Offsets setup={setup} onAxis={rotary.on} />
  </>;
}

// ---------- setup: stock ----------

const setupAxisOf = (modelAxis: string, rotation: any) =>
  'xyz'[axisMap(rotation).findIndex(({k}: any) => k === 'xyz'.indexOf(modelAxis))];

function Placement({axis, action, keyName, place}: {axis: string, action: string, keyName: string, place: {anchor: string, offset: number}}) {
  return <div class="jp-relrow">
    <Axis a={axis} />
    <Choices name={action} value={place.anchor} label={`${axis} placement`}
      items={[['minus', '−'], ['center', 'Center'], ['plus', '+']]} />
    <Stepper label={`${axis} placement offset`} k={keyName} value={place.offset} min={place.anchor === 'center' ? null : 0} />
  </div>;
}

function StockTab({setup, index, rotary}: {setup: any, index: number, rotary: any}) {
  version.value;
  if (index > 0) return <Sec><p class="note">Setup {index + 1} starts from what Setup {index} leaves.</p></Sec>;
  const stock = stockNow();
  const {kind, mode} = stockKind(stock, S.bodies);
  const rotation = setup.frame?.rotation;
  const rot = stockRotation(rotation);
  const locked = kind === 'body';
  const why = locked ? 'The stock comes from the file' : undefined;
  const kinds: [string, string, boolean?, string?][] = [['box', 'Box', locked, why], ['round', 'Round', locked, why]];
  if (locked) kinds.push(['body', 'From the file']);
  const drag = S.stockDrag?.box;
  const now = drag ? [0, 1, 2].map((i) => drag.max[i] - drag.min[i]) : setup.stockSize;
  const size = now && (rot || !rotation) ? kind === 'round' ? barSize(now, stock, rot) : now.map((v: number) => num(v, 1)).join(' × ') : '';
  const relative = mode === 'rel';
  const frame = rotation && !rot ? 'model axes' : null;
  let dimensions: ComponentChildren;
  let placement: ComponentChildren;
  if (kind === 'round') {
    const bar = barFields(setup, stock);
    const axis = setupAxisOf(stock.axis ?? 'z', rot);
    const place = orientPlacement(bar.place, bar.sign);
    const min = minimumExtra(bar.place, ...bar.reserves as [number, number]);
    const minContext = bar.reserves.some(mm => mm > 0)
      ? ' with the current placement, chuck grip and stick-out' : ' with the current placement';
    dimensions = <>
      {rotary.on && setup.chuck && <GripLocation chuck={setup.chuck} />}
      {!rotary.on && <Row label={frame ? 'Model axis' : 'Setup axis'}><Choices name="raxis" value={axis} label="Bar axis" items={AX.map((a) => [a.toLowerCase(), a])} /></Row>}
      {relative ? <>
        <Row label="Extra diameter"><Stepper label="Extra diameter" k="radial" value={2 * (stock.grow ?? 0)} min={0} /></Row>
        <Row label="Extra length"><Stepper label="Extra length" k="ends" value={bar.extra} min={min} minContext={minContext} /></Row>
      </> : <>
        <Row label="Diameter"><Stepper label="Diameter" k="diameter" value={stock.diameter ?? 0} step={1} min={0.0001} /></Row>
        <Row label="Length"><Stepper label="Length" k="length" value={bar.partSize + bar.extra} step={1} min={bar.partSize + min} minContext={minContext} /></Row>
      </>}
    </>;
    placement = <Placement axis={axis.toUpperCase()} action="axialAnchor" keyName="axialPlace" place={place} />;
  } else if (!locked && modelBounds()) {
    const rows = boxRows(stock, modelBounds(), rot);
    dimensions = rows.map((row: any, i: number) => {
      const label = relative ? 'Total extra' : ['Width', 'Depth', 'Height'][i];
      return <Row key={i} label={<><Axis a={row.axis} />{label}</>}>
        <Stepper label={`${row.axis} ${label.toLowerCase()}`} k={`${relative ? 'extra' : 'size'}.${i}`} value={row.value}
          min={minimumExtra(row.place) + (relative ? 0 : row.partSize)} />
      </Row>;
    });
    placement = rows.map((row: any, i: number) => <Placement key={i} axis={row.axis} action={`anchor.${i}`} keyName={`place.${i}`} place={row.place} />);
  }
  return <>
    <Sec label="Stock" aside={size && <span class={cx('jp-now num', drag && 'live')}>{size} mm</span>}>
      <Choices full name="skind" value={kind} label="Stock shape" items={kinds} />
    </Sec>
    {locked ? <Sec>
      <div class="kv"><span>Stock</span><b>{bodyName(S.bodies.selection.stock)}</b></div>
      <div class="acts"><button type="button" class="btn small" onClick={act('unbody', 'stock')}>Stop using the body</button></div>
    </Sec> : <>
      <Sec label={frame ? 'Size in model axes' : 'Size'}>
        <Choices full name="smode" value={mode} label="Stock size" items={[['rel', 'Relative to the model'], ['fixed', 'Absolute']]} />
        {dimensions}
      </Sec>
      <Sec label={frame ? 'Model placement in model axes' : 'Model placement'}>
        <div class="jp-rel">
          <span /><span class="label">Alignment</span><span class="label">Offset</span>
          {placement}
        </div>
      </Sec>
    </>}
  </>;
}

// ---------- setup: workholding ----------

function GripLocation({chuck}: {chuck: any}) {
  return <Row label="Grip on">
    <Choices full name="gripOn" label="Grip on" value={chuck.gripOn ?? 'extraStock'} items={[
      ['extraStock', 'Extra stock', false, 'Reserve grip and stick-out beyond the model.'],
      ['existingBar', 'Existing bar', false, 'Hold the end of the blank at its current size. The grip stays protected.'],
    ]} />
  </Row>;
}

// A turning setup's chuck, and the tailstock when there is one.
function Chuck({chuck}: {chuck: any}) {
  const tail = Boolean(chuck?.tailstock);
  const round = stockKind(stockNow(), S.bodies).kind === 'round';
  const sleeve = chuck?.sleeve;
  const row = (label: string, key: string) => <Row key={key} label={label}>
    <Stepper label={label} k={`chuck.${key}`} value={chuck?.[key] ?? 0} step={key === 'grip' || key === 'stickOut' ? 1 : 5} min={0} />
  </Row>;
  return <>
    <Sec label="Holding">
      <Choices full name="hold" value={tail ? 'tail' : 'chuck'} label="Held by" items={[['tail', 'Chuck + tailstock'], ['chuck', 'Chuck only']]} />
    </Sec>
    <Sec label="Chuck">
      {row('Diameter', 'diameter')}{row('Length', 'length')}
      {round && <GripLocation chuck={chuck} />}
      {row('Grip', 'grip')}
      {round && chuck.gripOn !== 'existingBar' && row('Stick-out', 'stickOut')}
    </Sec>
    {tail && <Sec label="Tailstock">
      {round && <Choices full name="endSupport" label="End support" value={sleeve ? 'sleeve' : 'centre'} items={[
        ['centre', 'Live centre', false, 'Support the centre of the end face.'],
        ['sleeve', 'OD sleeve', false, 'Support the outside of the bar over a length measured from the far end.'],
      ]} />}
      {sleeve ? <>
        <Row label="Sleeve OD"><Stepper label="Sleeve OD" k="sleeve.diameter" value={sleeve.diameter} step={5} min={0.0001} /></Row>
        <Row label="Sleeve grip"><Stepper label="Sleeve grip" k="sleeve.grip" value={sleeve.grip} step={1} min={0.0001} /></Row>
      </> : row('Diameter', 'tailstockDiameter')}
      {row('Length', 'tailstockLength')}
    </Sec>}
  </>;
}

const parts = (item: any) => ({x:item.center?.[0], y:item.center?.[1], w:item.size?.[0], d:item.size?.[1], z0:item.zMin, z1:item.zMax});
const PARTS: [string, string][] = [['x', 'Centre X'], ['y', 'Centre Y'], ['w', 'Width X'], ['d', 'Depth Y'], ['z0', 'Z from'], ['z1', 'Z to']];

// Things a setup's toolpaths keep clear of, in its work coordinates: the
// workholding's own blocks (listed, fixed) and the operator's (editable).
function Items({setup, editable}: {setup: any, editable: boolean}) {
  version.value;
  const mine = (S.items ?? S.job?.fixtures?.items ?? []).filter((item: any) => forSetup(item, setup.id));
  const ids = new Set(mine.map((item: any) => item.id));
  const auto = (setup.fixtures?.items ?? []).filter((item: any) => !ids.has(item.id));
  const detached = new Map<string, string>((S.job?.readiness?.notes ?? [])
    .filter((note: any) => note.diagnostic?.findingEvidence?.code === 'plan.detached_keep_out' && note.target?.setup === setup.id)
    .map((note: any) => [note.target.fixture, String(note.text)] as const));
  const change = (c: any) => changeItems(setup, c);
  return <div class="jp-items">
    {mine.length > 0 && <p class="note jp-small">{setup.wcs ?? 'Work'} work coordinates</p>}
    {mine.length > 0 && setup.workholding?.value === 'none' && <p class="note jp-small">These blocks remain protected even with no workholding selected.</p>}
    {auto.map((item: any) => <div class="jp-item fixed" key={item.id}>
      <b>{item.name ?? 'Workholding'}</b>
      <span class="num faint">{num(item.size?.[0] ?? 0, 1)} × {num(item.size?.[1] ?? 0, 1)} mm</span>
    </div>)}
    {mine.map((item: any) => {
      const p: any = parts(inWork(item, setup));
      const seat = fixtureSeat(item);
      const fixed = seat === 'stockBottom' ? 'z1' : seat === 'stockTop' ? 'z0' : null;
      const inputs = configFields(PARTS.map(([part, label]) => ({
        id:'keep-out-' + item.id + '-' + part, label, value:p[part], required:editable && part !== fixed,
      })));
      return <div class="jp-item" key={item.id}>
        <div class="jp-itemhead">
          <Input value={item.name ?? ''} aria-label="Name" disabled={!editable} onCommit={(value) => change({id:item.id, part:'name', value})} />
          {editable && <IconButton icon="trash" small label={`Remove ${item.name ?? 'this block'}`} onClick={() => change({op:'remove', id:item.id})} />}
        </div>
        {item.name && item.name !== item.id && <span class="note jp-small">Fixture ID {item.id}</span>}
        {editable && <div class="jp-place"><span class="jp-lab">Place</span>
          <div class="seg full" role="group" aria-label={`Place ${item.name}`}>
            {PLACES.map(([at, short, label]: string[]) => <button type="button" key={at} title={label} onClick={() => change({op:'place', id:item.id, at})}>{short}</button>)}
          </div>
        </div>}
        <div class="jp-grid3">{PARTS.map(([k, label]) => {
          const field = inputs.get('keep-out-' + item.id + '-' + k)!;
          return <label key={k} class="jp-cell" data-missing={field.missing || undefined}>
            <span>{label}<Required field={field} /></span>
            <NumberBox id={field.id} required={field.required} value={p[k] == null ? '' : num(p[k], 3)} unit="mm" disabled={!editable || k === fixed} label={`${item.name} ${label}`}
              onCommit={(value) => { if (value !== (p[k] == null ? '' : num(p[k], 3))) change({id:item.id, part:k, value}); }} />
          </label>;
        })}</div>
        {seat === 'stockBottom' && <label class="jp-cell"><span>Gap below stock</span>
          <NumberBox value={num(item.stockBottomGap ?? 0, 3)} unit="mm" disabled={!editable} label={`${item.name} Gap below stock`}
            onCommit={(value) => { if (value !== num(item.stockBottomGap ?? 0, 3)) change({id:item.id, part:'stockBottomGap', value}); }} />
        </label>}
        {fixed && <p class="note jp-small">{fixed === 'z1'
          ? 'Z to follows the stock bottom minus the gap to the hard fixture. Spacers and clamps are separate fixtures. Backing is not simulated.'
          : 'Z from follows the stock top. Use a keep-out block for independent Z limits.'}</p>}
        {detached.has(item.id) && <p class="note warn jp-small">{detached.get(item.id)}</p>}
        {!item.setup && <p class="note jp-small">Applies to every setup.</p>}
      </div>;
    })}
    {!auto.length && !mine.length && <p class="note faint">Nothing besides the part and the workholding.</p>}
    {editable && <div class="jp-presets">{PRESETS.map(([preset, label]: string[]) =>
      <button type="button" class="btn small" key={preset} onClick={() => change({op:'add', preset})}><Icon name="plus" />{sentence(label.replace(/^Add (an? )?/, ''))}</button>)}</div>}
  </div>;
}

// The workholding's fields as the setup route's fixture step routes them:
// each to the entity that owns it, typed values shown until planned. The
// workholding type is drawn as buttons above, so it is left out here.
function HoldFields({setup}: {setup: any}) {
  version.value;
  const entry = S.doc?.setups.find((s: any) => s.id === setup.id);
  if (!entry) return null;
  const sections = [S.doc.stock, entry.fixture, entry.entity].map((entity: any) => ({
    entity,
    fields:S.manifest!.entity(entity.type).fields.filter((f: any) => f.step === 'fixture' && (!f.needs || get(entity.record, f.needs) != null)),
  })).filter((s) => s.fields.length);
  return <>{sections.map(({entity, fields}) => {
    // A workholding type picked but not yet planned already decides which
    // of its fields show.
    const record = entity.type === 'fixture' ? {...entity.record, workholding:setup.workholding} : entity.record;
    const values: Record<string, any> = {};
    const keyed = fields.map((f: any) => ({...f, key:`${entity.id}|${f.key}`, base:f.key}));
    for (const f of keyed) {
      const state = stateOf(get(record, f.read));
      const source = f.source ? get(record, f.source) : state.source;
      values[f.key] = {...state, source:source === 'auto' ? 'calc' : source};
      const typed = S.typed.get(f.key);
      if (typed) values[f.key] = {...values[f.key], value:typed.value, source:'override', ...(typed.invalid ? {valid:false, message:typed.invalid, suggested:typed.suggested} : {})};
    }
    const shown = keyed.filter((f: any) => f.write?.path !== 'fixture' && (f.editable || values[f.key].value != null || widgetOf(f)));
    // Visibility rules name sibling fields by their own keys.
    const context = Object.fromEntries(keyed.map((f: any) => [f.base, values[f.key].value]));
    const ctx = {scope:entity.id, manifest:S.manifest, setupScoped:entity.type !== 'stock', context,
      widgets:{items:(_f: any, _state: any, {editable}: {editable: boolean}) => <Items setup={setup} editable={editable} />},
      onEdit:(field: any, value: any, reset?: boolean) => edit({type:entity.type, entity}, field, value, reset)};
    // Grouped fields (the things to keep clear of) get a section of their own.
    const groups = new Map<string, any[]>();
    for (const f of shown) {
      const g = f.group ?? '';
      if (!groups.has(g)) groups.set(g, []);
      groups.get(g)!.push(f);
    }
    // A group of one wide field (the items list) says its name once, in the head.
    return [...groups].map(([g, list]) => <Sec key={`${entity.id}${g}`} label={g || 'Settings'} class={cx(g && list.length === 1 && 'jp-solo')}>
      <Fields fields={list} values={values} ctx={ctx} />
    </Sec>);
  })}</>;
}

function HoldTab({setup, rotary}: {setup: any, rotary: any}) {
  version.value;
  if (rotary.on) return setup.chuck ? <Chuck chuck={setup.chuck} /> : <Sec label="Holding">
    <button type="button" class="btn small" onClick={act('hold', 'chuck')}>Mount chuck</button>
  </Sec>;
  const body = S.bodies?.selection?.fixture;
  if (body != null) {
    return <Sec label="Workholding">
      <div class="kv"><span>Held by</span><b>{bodyName(body)}</b></div>
      <div class="acts"><button type="button" class="btn small" onClick={act('unbody', 'fixture')}>Stop using the body</button></div>
    </Sec>;
  }
  // What holds the part, as buttons: the choices the manifest offers.
  const kinds = fixtureKindField()?.choices ?? [];
  return <>
    {kinds.length > 0 && <Sec label="Held by">
      <Choices full name="hkind" value={setup.workholding?.value ?? setup.fixture} label="Workholding" items={kinds.map((c: any) => [c.value, c.label])} />
    </Sec>}
    <HoldFields setup={setup} />
  </>;
}

// ---------- setup ----------

const TABS: [string, string][] = [['wcs', 'WCS'], ['stock', 'Stock'], ['hold', 'Workholding']];

function SetupPanel() {
  version.value;
  const record = setupOf();
  if (!record) return null;
  const setup = setupNow(record)!;
  const index = S.job!.setups.indexOf(record);
  const tab = S.panel?.tab ?? 'wcs';
  const rotary = rotaryOf(record);
  return <>
    <Head title={`Setup ${index + 1}`} sub={rotary.on ? `${setup.wcs ?? 'G54'} · A axis` : setup.wcs ?? 'G54'} />
    <div class="tabs" role="tablist">
      {TABS.map(([id, label]) => <button type="button" role="tab" key={id} aria-selected={id === tab} onClick={act('tab', id)}>{label}</button>)}
    </div>
    <div class="pbody jp-setup" key={tab}>
      {tab === 'stock' ? <StockTab setup={setup} index={index} rotary={rotary} />
        : tab === 'hold' ? <HoldTab setup={setup} rotary={rotary} />
          : <WcsTab setup={setup} rotary={rotary} />}
    </div>
    <div class="jp-foot">
      <button type="button" class="btn quiet danger" onClick={act('delete')}><Icon name="trash" />Delete setup</button>
      <button type="button" class="btn primary" onClick={act('done')}>Done</button>
    </div>
  </>;
}

// The whole right pane for the open job panel, or nothing.
export function JobPanel() {
  version.value;
  const kind = S.panel?.kind;
  if (!kind || !S.job) return null;
  if (kind === 'machine') return <MachinePanel />;
  if (kind === 'material') return <MaterialPanel />;
  if (kind === 'model') return <ModelPanel />;
  if (kind === 'bodies') return <BodiesPanel />;
  return <SetupPanel />;
}
