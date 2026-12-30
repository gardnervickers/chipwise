import { useEffect, useId, useState } from 'preact/hooks';
import { scopeOf } from '../../contracts/construct.js';
import { opAction } from '../app/edits.ts';
import { editorGeometry, geometryListHover } from '../app/geometry.ts';
import { cancelAxialPointPick, edgeLines, pickName, setTargets, showPicks, startAxialPointPick, targetsOf, untarget } from '../app/picking.ts';
import { S, version } from '../app/state.ts';
import { axialCapabilities, axialFacePick, axialFeatureRows, axialLevels, axialPoint, axialQueryMode, axialRimPick, axialSettings, diameterRange, withAxialSettings,
  type AxialMode, type AxialOrder, type AxialPoint, type AxialReference, type AxialSettings, type AxialSite } from '../lib/axialSelection.ts';
import { num, plural } from '../lib/format.ts';
import { readText } from '../lib/values.ts';
import type { GeometrySpec } from '../lib/geometryFlow.ts';
import { faceKey, type Chain, type FaceId } from '../lib/geometryEdit.ts';
import { configFields, Required, useConfig } from './Config.tsx';
import { geometryId } from './operationConfig.ts';
import { Check, IconButton, NumberBox, Select } from './kit.tsx';

interface Range {min: number; max: number}

function DiameterRange({range, disabled, onApply, onCancel}: {range?: Range; disabled?: boolean; onApply: (value: Range) => void; onCancel?: () => void}) {
  const label = useId();
  const [values, setValues] = useState([String(range?.min ?? ''), String(range?.max ?? '')]);
  const [error, setError] = useState(false);
  const inputs = configFields(['Minimum', 'Maximum'].map((name, i) => ({
    id:label + '-' + i, label:name + ' diameter (mm)', required:!disabled, value:values[i],
  })));
  return <form class="pick" onSubmit={(event) => {
    event.preventDefault();
    const next = diameterRange(values[0], values[1]);
    setError(!next);
    if (next && !disabled) onApply(next);
  }}>
    {[...inputs.values()].map((field, i) => <div key={field.id} class="fld" data-missing={field.missing || undefined}>
      <label for={field.id}>{field.label}<Required field={field} /></label>
      <input class="input num" id={field.id} required={field.required} name={i ? 'maximum' : 'minimum'}
        inputMode="decimal" value={values[i]} disabled={disabled} onInput={e => {
          const next = values.slice();
          next[i] = e.currentTarget.value;
          setValues(next);
          setError(false);
        }} aria-invalid={error || undefined} aria-describedby={error ? label + '-error' : undefined} />
    </div>)}
    {error && <p id={`${label}-error`} class="warn" role="alert">Enter a nonnegative minimum and a positive maximum at least as large.</p>}
    <div class="acts"><button type="submit" class="btn small" disabled={disabled}>Apply diameter range</button>
      {onCancel && <button type="button" class="btn small quiet" onClick={onCancel}>Cancel</button>}</div>
  </form>;
}

interface Row {id: string; label: string; detail: string; faces?: FaceId[]; edges?: string[]}
interface SeedRow extends Row {entry: ['features' | 'faces' | 'edges', string] | ['chains' | 'face_references' | 'edge_references', number]}

function AxialRows({op, rows, label, ordered, disabled, onRemove, removeLabel = 'Remove', onEdit}: {
  op: any; rows: Row[]; label: string; ordered?: boolean; disabled?: boolean;
  onRemove?: (id: string) => void; removeLabel?: string; onEdit?: (id: string) => void;
}) {
  const List = ordered ? 'ol' : 'ul';
  return <List class="geo-items" aria-label={label}>
    {rows.map((row, index) => {
      const show = row.edges?.length ? () => showPicks([], edgeLines({edges:row.edges}))
        : row.faces?.length ? () => geometryListHover(op, {faces:row.faces}) : undefined;
      const hide = () => geometryListHover(op, null);
      const name = ordered ? `${index + 1}. ${row.label}` : row.label;
      const text = `${name} ${row.detail}`;
      const body = <><span class="main">{name}</span>{row.detail && <span class="detail">{row.detail}</span>}</>;
      return <li class="geo-item faces" key={row.id} onPointerEnter={show} onPointerLeave={hide}>
        <span class="sw" aria-hidden="true" />
        {show || onEdit ? <button type="button" class="what" aria-label={onEdit ? `Edit ${text}` : text} disabled={onEdit && disabled}
          onClick={onEdit ? () => onEdit(row.id) : show} onFocus={show} onBlur={hide}>{body}</button> : <span class="what axial-readout">{body}</span>}
        {onRemove && <span class="tools"><IconButton icon="close" label={`${removeLabel} ${text}`} small disabled={disabled}
          onClick={() => { hide(); onRemove(row.id); }} /></span>}
      </li>;
    })}
  </List>;
}

const pointFields = ['X', 'Y', 'Start Z', 'Tip bottom Z'];
const position = (coords: number[]) => coords.map((value, i) => `${'XYZ'[i]} ${num(value, 2)}`).join(' · ');

function PointEditor({op, point, disabled, onSave, onCancel}: {op: any; point?: AxialPoint; disabled: boolean; onSave: (p: AxialPoint) => void; onCancel: () => void}) {
  version.value;
  const label = useId();
  const [error, setError] = useState(false);
  const [values, setValues] = useState(() => point ? [...point.position, point.bottomZ].map(String) : ['', '', '', '']);
  const fields = configFields(pointFields.map((name, i) => ({
    id:label + '-' + i, label:name + ' (mm)', required:!disabled, value:values[i],
  })));
  useEffect(() => () => cancelAxialPointPick(op.id, false), [op.id]);
  const activePick = S.valuePick?.op === op.id && S.valuePick.pick === 'axialPoint' ? S.valuePick.target : null;
  const pick = (target: 'start' | 'bottom') => {
    if (activePick === target) { cancelAxialPointPick(op.id); return; }
    startAxialPointPick(op, target, (p) => {
      setValues(previous => target === 'start' ? [...p.map(String), previous[3]] : [...previous.slice(0, 3), String(p[2])]);
      setError(false);
    });
  };
  return <form class="pick" aria-label="Hole point in operation coordinates" onSubmit={(event) => {
    event.preventDefault();
    if (disabled) return;
    const id = point?.id ?? Array.from(crypto.getRandomValues(new Uint32Array(4)), (n) => n.toString(16).padStart(8, '0')).join('');
    const next = axialPoint(id, values);
    setError(!next);
    if (next) { cancelAxialPointPick(op.id, false); onSave(next); }
  }}>
    <div class="acts">
      <button type="button" class="btn small" disabled={disabled} aria-pressed={activePick === 'start'} onClick={() => pick('start')}>Pick start point</button>
      <button type="button" class="btn small" disabled={disabled} aria-pressed={activePick === 'bottom'} onClick={() => pick('bottom')}>Pick tip bottom</button>
    </div>
    {[...fields.values()].map((field, i) => <div class="fld" key={field.id} data-missing={field.missing || undefined}>
      <label for={field.id}>{field.label}<Required field={field} /></label>
      <div class="box"><input class="input num" id={field.id} name={pointFields[i]} inputMode="decimal" required={field.required} value={values[i]}
        onInput={e => {
          const next = values.slice();
          next[i] = e.currentTarget.value;
          setValues(next);
          setError(false);
        }} disabled={disabled} aria-invalid={error || undefined} aria-describedby={error ? label + '-error' : undefined} /></div>
    </div>)}
    {error && <p id={`${label}-error`} class="warn" role="alert">Enter all four values with Tip bottom Z below Start Z.</p>}
    <div class="acts"><button type="submit" class="btn small" disabled={disabled}>{point ? 'Save point' : 'Add point'}</button>
      <button type="button" class="btn small quiet" onClick={onCancel}>Cancel</button></div>
  </form>;
}

const ORDERS: {value: AxialOrder; label: string}[] = [
  {value:'selection', label:'Selection order'}, {value:'shortestDistance', label:'Shortest distance'},
  {value:'insideOut', label:'Inside out'}, {value:'x', label:'X direction'}, {value:'y', label:'Y direction'},
];
const REFERENCES: {value: AxialReference; label: string}[] = [
  {value:'segment', label:'Selected segment'}, {value:'hole', label:'Whole hole'},
];
const MODES = [
  {value:'faces', label:'Hole Faces'}, {value:'points', label:'Hole Points'}, {value:'diameterRange', label:'Diameter Range'},
] as const;

export function AxialGeometry({op, geometry, children}: {op: any, geometry: GeometrySpec | null, children?: import('preact').ComponentChildren}) {
  const capability = axialCapabilities(geometry);
  const scope = scopeOf(S.manifest, op.kind);
  const targets = targetsOf(op);
  const settings = axialSettings(targets, scope.filter);
  const mode = targets.filter && targets.filter !== scope.filter ? 'savedScope' : settings.mode === 'sameDiameter' ? 'faces' : settings.mode;
  const [choosing, choose] = useState<AxialMode | null>(null);
  const [pointEdit, editPoint] = useState<string | null>(null);
  const [toleranceError, setToleranceError] = useState(false);
  const ids = useId();
  const geometryInput = useConfig().get(geometryId(op));
  if (!capability) return <p class="warn" role="alert">Hole selection is unavailable for this toolpath.</p>;
  const shownMode = choosing ?? mode;
  const editableMode = shownMode !== 'savedScope' && capability.modes.includes(shownMode);
  const updating = Boolean(S.job?.planning || S.pending.has(op.id));
  const disabled = Boolean(S.preview?.applying);
  const shown = editorGeometry(op, updating);
  const picking = S.cutLive?.op === op.id;
  const pickingRims = picking && S.pickType?.op === op.id && S.pickType.value === axialRimPick;
  const stopPicking = () => { if (picking || S.chain?.op === op.id) opAction(op, 'live-field', {key:'', stop:true}); };
  const pickSeeds = (type: typeof axialFacePick | typeof axialRimPick) => {
    if (picking && pickingRims === (type === axialRimPick)) stopPicking();
    else opAction(op, 'pick-type', {value:type});
  };
  const save = (next: Partial<AxialSettings>) => {
    const current = targetsOf(op);
    setTargets(op, withAxialSettings(current, {...axialSettings(current, scope.filter), ...next}));
  };
  const selectMode = (value: AxialMode | 'savedScope') => {
    if (value === 'savedScope' || !capability.modes.includes(value)) return;
    stopPicking();
    choose(null);
    editPoint(null);
    if (value === 'all') save({mode:'all', exclude:[]});
    else if (value === 'faces') save({mode:'faces', exclude:[]});
    else if (value !== mode) choose(value);
  };
  const faceLabel = capability.bossFaces ? 'Hole or boss faces' : 'Hole Faces';
  const choices = [...MODES.map(item => item.value === 'faces' ? {...item, label:faceLabel} : item), {value:'all' as const, label:capability.scopeLabel ?? (scope.label || 'All holes')}]
    .filter(({value}) => value === shownMode || capability.modes.includes(value) && (value !== 'points' || !op.orientation));
  const features = S.features.get(S.doc.opSetup.get(op.id));
  const byId = new Map(features?.map((feature) => [feature.id, feature]));
  const seeds: SeedRow[] = axialFeatureRows(targets.features ?? [], features).map((row) => ({
    id:row.id, entry:['features', row.id], faces:row.faces, label:row.missing ? 'Missing hole' : row.diameter || 'Hole',
    detail:[row.location, row.depth].filter(Boolean).join(' · ') || row.id,
  }));
  for (const faceId of targets.faces ?? []) {
    const id = `face-${faceKey(faceId)}`;
    const face = byId.get(id);
    const label = face?.shape === 'cone' ? 'Chamfer face' : face && face.radius > 0 ? `Ø${num(2 * face.radius, 2)} mm face` : features && !face ? 'Missing face' : 'Hole face';
    seeds.push({id, entry:['faces', id], faces:face?.faces ?? [], label, detail:face?.centroid ? position(face.centroid) : id});
  }
  for (const id of targets.edges ?? []) {
    const edge = byId.get(id);
    seeds.push({id, entry:['edges', id], edges:[id], label:edge ? pickName(edge) : features ? 'Missing rim edge' : 'Rim edge', detail:id});
  }
  for (const [index, chain] of (targets.chains as Chain[] ?? []).entries()) {
    seeds.push({id:`rim-${index}`, entry:['chains', index], edges:chain.edges, label:'Hole rim', detail:plural(chain.edges.length, 'edge')});
  }
  for (const [key, label] of [['face_references', 'Hole face reference'], ['edge_references', 'Hole rim reference']] as const) {
    for (const [index, reference] of (targets[key] ?? []).entries()) {
      const step = reference.step ?? reference;
      const number = step.topology?.number;
      seeds.push({id:`${key}-${index}`, entry:[key, index], label, detail:reference.host ?? (number == null ? String(index + 1) : `STEP #${number}`)});
    }
  }
  const removeSeed = (id: string) => {
    const entry = seeds.find((seed) => seed.id === id)?.entry;
    if (!entry) return;
    const [key, value] = entry;
    if (typeof value === 'string') { untarget(op, [entry]); return; }
    const current = targetsOf(op);
    setTargets(op, {...current, [key]:current[key].filter((_: unknown, index: number) => index !== value)});
  };
  const same = settings.mode === 'sameDiameter';
  const range = settings.mode === 'diameterRange' ? settings.range : undefined;
  const query = axialQueryMode(settings.mode);
  const points = settings.mode === 'points' ? settings.points ?? [] : [];
  return <section class="sec">
    <div class="fld" data-missing={geometryInput?.missing || undefined}>
      <label for={geometryId(op)}>Selection Mode<Required field={geometryInput} /></label>
      <Select id={geometryId(op)} value={shownMode} choices={shownMode === 'savedScope' ? [...choices, {value:'savedScope', label:'Saved scope'}] : choices} onPick={selectMode} disabled={disabled} /></div>
    {(shownMode === 'all' || shownMode === 'savedScope') && shown.resolvedTargets?.scopeSummary && <p class="note">{shown.resolvedTargets.scopeSummary}</p>}
    {shownMode === 'faces' && <>
      {capability.bossFaces && !same && <p class="note">For an external thread, pick one complete cylindrical boss wall. Set the external root diameter and pitch in Passes. Leave clearance above the shoulder in Heights. Rim picks and hole matching apply to bores.</p>}
      <div class="geo-sel"><span class="label">{same ? 'Seed holes' : faceLabel}</span><div class="acts">
        <button type="button" class="btn small" disabled={disabled || !editableMode} aria-pressed={picking && !pickingRims} onClick={() => pickSeeds(axialFacePick)}>
          {picking && !pickingRims ? 'Done' : 'Pick faces'}</button>
        {capability.rimEdges && <button type="button" class="btn small" disabled={disabled || !editableMode} aria-pressed={pickingRims} onClick={() => pickSeeds(axialRimPick)}>
          {pickingRims ? 'Done picking rims' : 'Pick rims'}</button>}
      </div></div>
      {seeds.length > 0 && <AxialRows op={op} rows={seeds} label={same ? 'Seed holes' : capability.bossFaces ? faceLabel : 'Hole faces'} disabled={disabled}
        onRemove={removeSeed} />}
      {capability.modes.includes('sameDiameter') && <Check checked={same} disabled={disabled}
        onChange={(on) => save({mode:on ? 'sameDiameter' : 'faces'})}>Select Same Diameter</Check>}
      {same && <>
        <Check checked={Boolean(settings.sameDepth)} disabled={disabled} onChange={(sameDepth) => save({sameDepth})}>Only Same Hole Depth</Check>
        <Check checked={Boolean(settings.sameTop)} disabled={disabled} onChange={(sameTop) => save({sameTop})}>Only Same Z Top Height</Check>
        <div class="fld"><label for={`${ids}-tolerance`}>Match tolerance</label>
          <NumberBox id={`${ids}-tolerance`} unit="mm" value={String(settings.toleranceMm ?? 0.01)} disabled={disabled} invalid={toleranceError}
            describedBy={toleranceError ? `${ids}-tolerance-error` : undefined} onCommit={(text) => {
              const value = readText({type:'number'}, text);
              const valid = Number.isFinite(value) && value >= 0;
              setToleranceError(!valid);
              if (valid) save({toleranceMm:value});
            }} />
          {toleranceError && <p id={`${ids}-tolerance-error`} role="alert" class="warn">Enter a nonnegative tolerance.</p>}</div>
      </>}
    </>}
    {shownMode === 'diameterRange' && <DiameterRange key={`${range?.min}:${range?.max}`} range={range} disabled={disabled || !editableMode}
      onCancel={choosing ? () => choose(null) : undefined}
      onApply={(next) => { save({mode:'diameterRange', range:next, exclude:range ? settings.exclude : []}); choose(null); }} />}
    {shownMode === 'points' && <>
      {points.length > 0 && <AxialRows op={op} label="Hole points" disabled={disabled} rows={points.map((p) => ({
        id:p.id, label:'Hole point', detail:`${position(p.position)} · Tip bottom Z ${num(p.bottomZ, 2)}`,
      }))} onEdit={editPoint} onRemove={(id) => { editPoint(null); save({points:points.filter((p) => p.id !== id)}); }} />}
      {pointEdit != null || !points.length ? <PointEditor key={pointEdit ?? '+'} op={op} point={points.find((p) => p.id === pointEdit)} disabled={disabled || !editableMode || Boolean(op.orientation)}
        onSave={(point) => {
          save({mode:'points', points:pointEdit && pointEdit !== '+' ? points.map((p) => p.id === pointEdit ? point : p) : [...points, point]});
          choose(null); editPoint(null);
        }} onCancel={() => { choose(null); editPoint(null); }} /> : <div class="acts">
          <button type="button" class="btn small" disabled={disabled || !editableMode || Boolean(op.orientation)} onClick={() => editPoint('+')}>Add point</button></div>}
    </>}
    {!choosing && editableMode && (shownMode === 'all' || seeds.length > 0 || range || points.length > 0) && <>
      {shownMode !== 'points' && <>
        {children}
        {query && <Check checked={settings.checkOcclusions !== false} disabled={disabled}
          onChange={(checkOcclusions) => save({checkOcclusions})}>Check for Occlusions</Check>}
        {capability.heightReferences && <>
          <Check checked={Boolean(settings.autoMerge)} disabled={disabled} onChange={(autoMerge) => save({autoMerge})}>Auto-Merge Hole Segments</Check>
          <div class="fld"><label for={`${ids}-top`}>Top height reference</label>
            <Select id={`${ids}-top`} choices={REFERENCES} value={settings.topReference ?? (settings.autoMerge ? 'hole' : 'segment')}
              onPick={(topReference) => save({topReference})} disabled={disabled} /></div>
          <div class="fld"><label for={`${ids}-bottom`}>Bottom height reference</label>
            <Select id={`${ids}-bottom`} choices={REFERENCES} value={settings.bottomReference ?? 'segment'}
              onPick={(bottomReference) => save({bottomReference})} disabled={disabled} /></div>
        </>}
      </>}
      <div class="fld"><label for={`${ids}-order`}>Order</label>
        <Select id={`${ids}-order`} choices={ORDERS} value={settings.order ?? 'selection'}
          onPick={(order) => save({order})} disabled={disabled} /></div>
      <Check checked={Boolean(settings.reverse)} disabled={disabled} onChange={(reverse) => save({reverse})}>Reverse Order</Check>
    </>}
    {!choosing && <ResolvedSites op={op} shown={shown} query={query} disabled={disabled || updating} updating={updating}
      exclude={(id) => save({exclude:[...new Set([...(settings.exclude ?? []), id])]})}
      clear={query && settings.exclude?.length ? {count:settings.exclude.length, run:() => save({exclude:[]})} : undefined} />}
  </section>;
}

function ResolvedSites({op, shown, query, disabled, updating, exclude, clear}: {
  op: any; shown: any; query: boolean; disabled: boolean; updating: boolean;
  exclude: (id: string) => void; clear?: {count: number, run: () => void};
}) {
  const sites: AxialSite[] | undefined = shown.resolvedTargets?.axialSites;
  const omitted: {id: string; reason: string}[] = shown.resolvedTargets?.axialOmissions ?? [];
  const visible = Boolean(sites || clear);
  const rows = (sites ?? []).map((site) => {
    return {id:site.id, faces:site.faces, label:site.diameter == null ? 'Hole point' : `Ø${num(site.diameter, 2)} mm`,
      detail:[position(site.center), ...axialLevels(site)].join(' · ')};
  });
  const reasons: Record<string, string> = {missingSeed:'Missing seed', ambiguousSeed:'Ambiguous seed', missingExclusion:'Missing exclusion',
    unrecognizedCounterboreWall:'No counterbore stage on this wall', unsuitableCounterboreFace:'Pick a counterbore wall',
    inaccessible:'Inaccessible from this setup', occluded:'Occluded', outsideContainment:'Outside containment boundary', excluded:'Excluded'};
  return <div class="axial-sites" hidden={!visible}>
    <details>
      <summary>{rows.length ? plural(rows.length, 'resolved site') : query && !omitted.length && !shown.refusal ? 'No matching holes' : 'No resolved sites'}
        {updating && <span class="allowance-status"> · Updating</span>}</summary>
      {rows.length > 0 && <AxialRows op={op} rows={rows} label="Resolved sites in visit order" ordered disabled={disabled}
        onRemove={query ? exclude : undefined} removeLabel="Exclude" />}
      {omitted.length > 0 && <ul>{omitted.map((site) => <li key={`${site.id}:${site.reason}`}>{reasons[site.reason] ?? site.reason} · {site.id}</li>)}</ul>}
    </details>
    {clear && <button type="button" class="btn small quiet" disabled={disabled} onClick={clear.run}>
      Clear {plural(clear.count, 'exclusion')}</button>}
  </div>;
}
