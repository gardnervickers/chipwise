import { useId, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { S } from '../app/state.ts';
import { cancelSurfaceAssignment, clearGeometryGroup, editGeometryGroup, geometryEditor, geometryGroups, geometryListHover, geometrySaving, moveSurfaceAssignment, saveSurfaceAssignment, selectedGeometryGroup, selectGeometryGroup, startSurfaceAssignment, surfaceAssignmentDraft } from '../app/geometry.ts';
import { ADDITIONAL_AXIAL_STOCK, groupKey, groupValue, pendingGroupLabels, type GeometryGroup, type GroupLabel, type GroupOverride } from '../lib/geometryGroups.ts';
import { faceKey } from '../lib/geometryEdit.ts';
import { num, plural } from '../lib/format.ts';
import { readText } from '../lib/values.ts';
import { Icon, IconButton, NumberBox, cx } from './kit.tsx';
import { pickBox } from '../app/picking.ts';

const fieldLabel = (key: string, field?: any) =>
  key === ADDITIONAL_AXIAL_STOCK ? 'Additional axial stock' : field?.label ?? key;

function location(group: GroupLabel, centers: Map<string, number[]>) {
  const faces = group.selector.faces.map(faceKey);
  const points = faces.map((face) => centers.get(face)).filter((point) => point != null);
  const coordinates = points.length === faces.length
    ? ['X', 'Y'].map((axis, i) => `${axis} ${num(points.reduce((sum, pt) => sum + pt[i], 0) / points.length, 1)}`).join(' · ')
    : '';
  return coordinates || plural(faces.length, 'face');
}

export function GroupAllowances({op}: {op: any}) {
  const job = S.job!;
  const groups: (GroupLabel | GeometryGroup)[] = job.planning ? pendingGroupLabels(S.geoGroupPending, job, op.id) : geometryGroups(op);
  const saved: GroupOverride[] = op.groupOverrides ?? [];
  const known = new Set(groups.map((group) => groupKey(group.selector)));
  const stale = job.planning ? [] : saved.filter((entry) => !known.has(groupKey(entry.selector)));
  const label = useId();
  const selected = selectedGeometryGroup(op);
  const fields = S.manifest!.fields(op.kind);
  const assignment = surfaceAssignmentDraft(op);
  const machineGroups = groups.some((group) => 'editableKeys' in group && group.editableKeys.includes(ADDITIONAL_AXIAL_STOCK));
  if (!groups.length && !saved.length) return null;
  const features: any[] = S.features.get(S.doc.opSetup.get(op.id)) ?? [];
  const centers = new Map<string, number[]>();
  for (const f of features) {
    const point = f.centroid ?? f.planePoint;
    if (point && f.faces?.length === 1 && f.id === f.faces[0]) centers.set(faceKey(f.id), point);
  }
  const disabled = Boolean(job.planning || S.edits.size || S.preview?.applying || geometryEditor(op).draft || geometrySaving(op) || pickBox(op) || S.live || S.orientPick || S.valuePick);
  const duplicate = assignment && saved.some((entry) => entry !== assignment.entry &&
    groupKey(entry.selector) === groupKey({faces:assignment.faces}));
  return <section class="sec" aria-labelledby={label}>
    <div class="allowance-section-head">
      <span class="label" id={label}>Surface Manager</span>
      {job.planning && <span class="allowance-status" role="status">Planning</span>}
      {machineGroups && !assignment && <button type="button" class="btn quiet small" disabled={disabled}
        onClick={() => startSurfaceAssignment(op)}>Add Machine group</button>}
    </div>
    {assignment && <div class="allowance-section-head">
      <span role="status">{duplicate ? 'These faces already form a group' : plural(assignment.faces.length, 'face') + ' selected'}</span>
      <button type="button" class="btn quiet small" onClick={cancelSurfaceAssignment}>Cancel</button>
      <button type="button" class="btn small" disabled={disabled || !assignment.faces.length || !!duplicate}
        onClick={() => saveSurfaceAssignment(op, job)}>Save faces</button>
    </div>}
    <ul class="geo-items">
      {[...groups].sort((a, b) =>
        ('editableKeys' in a ? a.order ?? -1 : -1) - ('editableKeys' in b ? b.order ?? -1 : -1)).map((group) => {
        const key = groupKey(group.selector);
        return <GroupRow key={key} group={group} op={op} fields={fields} location={location(group, centers)}
          saved={saved.find((entry) => groupKey(entry.selector) === key)}
          disabled={disabled || !!assignment} selected={selected === key} />;
      })}
      {stale.map((entry, i) => <li key={`${groupKey(entry.selector)}:${i}`} class="feature-allowance">
        <div class="allowance-head">
          <span>Surface selection unavailable</span>
          <span class="allowance-detail">Faces {entry.selector.faces.join(', ')}</span>
          <IconButton class="allowance-clear" icon="close" label="Remove surface assignment" small disabled={disabled || !!assignment}
            onClick={() => clearGeometryGroup(op, entry, job)} />
        </div>
        {Object.entries(entry.params).map(([key, value]) => {
          const name = fieldLabel(key, fields.find((field: any) => field.key === key));
          const clear = `Clear ${name.toLowerCase()} override`;
          return <div key={key} class="allowance-field">
            <span>{name}</span>
            <span>{num(value, 3)} mm</span>
            <IconButton icon="close" label={clear} small disabled={disabled || !!assignment}
              onClick={() => editGeometryGroup(op, entry.selector, key, null, clear, job)} />
          </div>;
        })}
        {machineGroups && <div class="allowance-field">
          <button type="button" class="btn quiet small" disabled={disabled || !!assignment} onClick={() => startSurfaceAssignment(op, entry)}>Edit faces</button>
        </div>}
      </li>)}
    </ul>
  </section>;
}

function GroupRow({group, op, fields, location, disabled, selected, saved}: {group: GroupLabel | GeometryGroup, op: any, fields: any[], location: string, disabled: boolean, selected: boolean, saved?: GroupOverride}) {
  const row = useRef<HTMLLIElement>(null);
  const fieldset = useId();
  const settings = 'editableKeys' in group ? group : null;
  const show = settings ? () => geometryListHover(op, {faces:group.selector.faces}) : undefined;
  const hide = () => geometryListHover(op, null);
  const overrides = Object.keys(settings?.overrides ?? {});
  const keys = [...new Set([...settings?.editableKeys ?? [], ...overrides])];
  const machine = settings?.editableKeys.includes(ADDITIONAL_AXIAL_STOCK);
  const status = overrides.length ? machine ? 'Machine' : 'Override' : 'Inherited';
  const value = !selected && settings ? groupValue(settings, machine ? ADDITIONAL_AXIAL_STOCK : keys[0]) : undefined;
  const summary = Number.isFinite(value) ? `${num(value!, 3)} mm · ${status}` : status;
  useLayoutEffect(() => {
    if (selected) row.current?.scrollIntoView({block:'nearest'});
  }, [selected]);
  return <li ref={row} class={cx('feature-allowance', selected && 'selected')} onPointerEnter={show} onPointerLeave={hide}>
    <button type="button" class="allowance-head" aria-expanded={selected && Boolean(settings)} aria-controls={fieldset} disabled={!settings}
      onClick={() => selectGeometryGroup(op, selected ? null : group.selector)} onFocus={show} onBlur={hide}>
      <span>{group.label}</span>
      <span class="allowance-detail">{location}</span>
      {settings && <span class="allowance-status">{summary}</span>}
      <Icon name={selected ? 'down' : 'chev'} />
    </button>
    <div id={fieldset} hidden={!selected}>
      {selected && settings && keys.map((key) => <AllowanceField key={`${S.jobId}:${S.job?.rev}:${key}`} group={settings} op={op} fieldKey={key}
        field={fields.find((field) => field.key === key)} disabled={disabled} />)}
      {selected && settings && settings.shadowedFaces > 0 &&
        <div class="allowance-field">{plural(settings.shadowedFaces, 'face')} assigned by a later row</div>}
      {selected && machine && saved && <div class="allowance-field">
        <button type="button" class="btn quiet small" disabled={disabled} onClick={() => startSurfaceAssignment(op, saved)}>Edit faces</button>
        <button type="button" class="btn quiet small" disabled={disabled} onClick={() => clearGeometryGroup(op, saved, S.job!)}>Remove</button>
      </div>}
      {selected && machine && saved && op.groupOverrides.length > 1 && <div class="allowance-field">
        <button type="button" class="btn quiet small" disabled={disabled || settings?.order === 0}
          onClick={() => moveSurfaceAssignment(op, saved, -1, S.job!)}>Move earlier</button>
        <button type="button" class="btn quiet small" disabled={disabled || settings?.order === op.groupOverrides.length - 1}
          onClick={() => moveSurfaceAssignment(op, saved, 1, S.job!)}>Move later</button>
      </div>}
    </div>
  </li>;
}

function AllowanceField({group, op, fieldKey, field, disabled}: {group: GeometryGroup, op: any, fieldKey: string, field?: any, disabled: boolean}) {
  const id = useId(), job = S.job!;
  const [invalid, setInvalid] = useState(false);
  const pinned = Object.hasOwn(group.overrides, fieldKey);
  const axial = fieldKey === ADDITIONAL_AXIAL_STOCK;
  const value = axial ? group.overrides[fieldKey] ?? 0 : groupValue(group, fieldKey);
  const editable = group.editableKeys.includes(fieldKey) && Number.isFinite(value);
  const label = group.labels?.[fieldKey] ?? fieldLabel(fieldKey, field);
  const unit = field?.unit ?? 'mm';
  const clear = axial ? 'Clear additional axial stock' : `Use toolpath value for ${label.toLowerCase()}`;
  const min = axial ? -group.inherited[fieldKey] : 0;
  const edit = (next: number | null, action: string) => {
    setInvalid(false);
    editGeometryGroup(op, group.selector, fieldKey, next, action, job);
  };
  return <div class="allowance-field">
    <label for={id}>{label}</label>
    <NumberBox id={id} unit={unit} value={Number.isFinite(value) ? String(value) : ''} disabled={disabled || !editable}
      invalid={invalid} describedBy={invalid ? `${id}-error` : undefined} onCommit={(text) => {
        const next = readText({type:'number'}, text);
        if (next?.source === 'calc') {
          if (pinned) edit(null, clear);
        } else if (Number.isFinite(next) && next >= min) {
          if (next !== value) edit(next, `Edit ${label.toLowerCase()}`);
        } else {
          setInvalid(true);
        }
      }} />
    {pinned
      ? <button type="button" class="btn quiet small" title={clear} aria-label={clear} disabled={disabled}
        onPointerDown={(e) => e.preventDefault()} onClick={() => edit(null, clear)}>Inherit</button>
      : !axial && <button type="button" class="btn quiet small" title={`Override ${label.toLowerCase()}`} aria-label={`Override ${label.toLowerCase()}`} disabled={disabled || !editable}
        onClick={() => edit(value, `Override ${label.toLowerCase()}`)}>Override</button>}
    {axial && <span class="allowance-total">Total axial stock {num(groupValue(group, fieldKey), 3)} {unit}</span>}
    {invalid && <span class="allowance-error" id={`${id}-error`} role="alert">
      {axial ? 'Enter an adjustment that keeps total axial stock nonnegative.' : 'Enter zero or a positive number.'}
    </span>}
  </div>;
}
