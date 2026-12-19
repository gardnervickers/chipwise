import { useId, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { S } from '../app/state.ts';
import { cancelSurfaceAssignment, clearGeometryGroup, editGeometryGroup, editorGeometry, geometryEditor, geometryListHover, geometrySaving, moveSurfaceAssignment, reuseSurfaceAssignmentFaces, saveSurfaceAssignment, selectedGeometryGroup, selectGeometryGroup, startSurfaceAssignment, surfaceAssignmentDraft, surfaceGroupActions, surfaceGroupFaces, surfaceGroupRole, surfaceGroupsWaiting, surfaceMembership } from '../app/geometry.ts';
import { ADDITIONAL_AXIAL_STOCK, ADDITIONAL_CLEARANCE, groupValue, hasDuplicateGroup, matchesGroupRow, surfaceAction, surfaceActions, surfaceKey, type GeometryGroup, type GroupOverride } from '../lib/geometryGroups.ts';
import { faceKey } from '../lib/geometryEdit.ts';
import { faceSources } from '../lib/reuseFaces.ts';
import { num, plural } from '../lib/format.ts';
import { readText } from '../lib/values.ts';
import { Icon, IconButton, NumberBox, cx } from './kit.tsx';
import { FieldHelp } from './fields/FieldHelp.tsx';
import { pickBox, selectionPoint } from '../app/picking.ts';

const fieldLabel = (key: string, field?: any) => ({
  [ADDITIONAL_AXIAL_STOCK]:'Additional axial stock', [ADDITIONAL_CLEARANCE]:'Additional clearance',
}[key] ?? field?.label ?? key);

function location(group: GeometryGroup, centers: Map<string, number[]>) {
  const faces = group.selector.faces.map(faceKey);
  const points = faces.map((face) => centers.get(face)).filter((point) => point != null);
  const coordinates = points.length > 0 && points.length === faces.length
    ? ['X', 'Y'].map((axis, i) => `${axis} ${num(points.reduce((sum, pt) => sum + pt[i], 0) / points.length, 1)}`).join(' · ')
    : '';
  return coordinates || plural(faces.length, 'face');
}

export function GroupAllowances({op}: {op: any}) {
  const job = S.job!;
  const waiting = surfaceGroupsWaiting(op);
  const shown = editorGeometry(op, waiting);
  const groups: GeometryGroup[] = shown.geometryGroups ?? [];
  const saved: GroupOverride[] = shown.groupOverrides ?? [];
  const label = useId();
  const reuseId = useId();
  const selected = selectedGeometryGroup(op);
  const fields = S.manifest!.fields(op.kind);
  const assignment = surfaceAssignmentDraft(op);
  const actions = surfaceGroupActions(op);
  const wallBands = surfaceGroupRole(op)?.membership === 'resolvedGroups';
  const canPick = surfaceGroupFaces(op).length > 0;
  const canAdd = actions.length > 0 && (!wallBands || canPick || groups.length > 0);
  if (!canAdd && !groups.length && !saved.length && !assignment) return null;
  const features: any[] = S.features.get(S.doc.opSetup.get(op.id)) ?? [];
  const centers = new Map<string, number[]>();
  for (const f of features) {
    const center = f.centroid ?? f.planePoint;
    const point = center && selectionPoint(shown, center);
    if (point && f.faces?.length === 1 && f.id === f.faces[0]) centers.set(faceKey(f.id), point);
  }
  const disabled = Boolean(waiting || S.edits.size || S.preview?.applying || geometryEditor(op).draft || geometrySaving(op) || pickBox(op) || S.live || S.orientPick || S.valuePick);
  const duplicate = assignment && hasDuplicateGroup(saved, {selector:{faces:assignment.faces}, role:assignment.role}, assignment.entry);
  const sources = assignment ? faceSources(job.setups, op.id).filter((source) => surfaceMembership(op, source.faces)) : [];
  const row = (group: GeometryGroup, entry?: GroupOverride) =>
    <GroupRow key={surfaceKey(group)} group={group} op={op} fields={fields} location={location(group, centers)}
      saved={entry} savedCount={saved.length} canEditFaces={actions.includes(surfaceAction(group))} canPick={canPick}
      disabled={disabled || !!assignment} selected={selected === surfaceKey(group)} />;
  const expanded = Boolean(saved.length || assignment || selected);
  return <section class="sec" aria-labelledby={label}>
    <details class="surface-assignments" open={expanded}>
      <summary id={label}>Surface Manager{saved.length > 0 && ` · ${saved.length} edited`}</summary>
      {job.planning && <span class="allowance-status" role="status">Planning</span>}
    {!assignment && canAdd && <div class="acts">
      {actions.map((role) => <button type="button" key={role} class="btn quiet small" disabled={disabled || !canPick}
        onClick={() => startSurfaceAssignment(op, role)}>Add {surfaceActions[role]} group</button>)}
    </div>}
    {assignment && <>
      <div class="allowance-section-head">
        <span role="status">{duplicate ? 'These faces already form a ' + surfaceActions[assignment.role] + ' group'
          : surfaceActions[assignment.role] + ' · ' + plural(assignment.faces.length, 'face') + ' selected'}</span>
        <button type="button" class="btn quiet small" disabled={Boolean(S.edits.size)} onClick={cancelSurfaceAssignment}>Cancel</button>
        <button type="button" class="btn small" disabled={disabled || !assignment.faces.length || !!duplicate}
          onClick={() => saveSurfaceAssignment(op, job)}>Save faces</button>
      </div>
      {sources.length > 0 && <div class="fld">
        <label for={reuseId}>Use faces from</label>
        <select id={reuseId} class="input" value="" disabled={disabled} onChange={(event) => {
          const source = sources[Number(event.currentTarget.value)];
          if (!event.currentTarget.value || !source) return;
          event.currentTarget.value = '';
          reuseSurfaceAssignmentFaces(op, source.faces);
        }}>
          <option value="">Choose face set</option>
          {sources.map((source, index) => <option key={index} value={index}>{source.label}</option>)}
        </select>
      </div>}
    </>}
    <ul class="geo-items">
      {[...groups.filter((group) => group.order == null).map((group) => row(group)), ...saved.map((entry, index) => {
        const resolved = groups.find((group) => matchesGroupRow(group, entry, index));
        if (resolved) return row(resolved, entry);
        const role = surfaceAction(entry);
        return <li key={`unavailable:${surfaceKey(entry)}:${index}`} class="feature-allowance">
        <div class="allowance-head">
          <span>{job.planning && !waiting ? `${surfaceActions[role]} surface assignment` : wallBands ? 'Inactive wall group' : `${surfaceActions[role]} surfaces unavailable`}</span>
          <span class="allowance-detail">Faces {entry.selector.faces.join(', ')}</span>
          <IconButton class="allowance-clear" icon="close" label="Remove surface assignment" small disabled={disabled || !!assignment}
            onClick={() => clearGeometryGroup(op, entry, job)} />
        </div>
        {wallBands && shown.enabled && !job.planning &&
          <div class="allowance-detail">These faces do not match a wall band in the current contour.</div>}
        {Object.entries(entry.params).map(([key, value]) => {
          const name = fieldLabel(key, fields.find((field: any) => field.key === key));
          const clear = `Clear ${name.toLowerCase()} override`;
          return <div key={key} class="allowance-field">
            <span>{name}</span>
            <span>{typeof value === 'boolean' ? value ? 'On' : 'Off' : `${num(value, 3)} mm`}</span>
            <IconButton icon="close" label={clear} small disabled={disabled || !!assignment}
              onClick={() => editGeometryGroup(op, entry, index, key, null, clear, job)} />
          </div>;
        })}
        {actions.includes(role) && (!wallBands || canPick) && <div class="allowance-field">
          <button type="button" class="btn quiet small" disabled={disabled || !!assignment || !canPick}
            onClick={() => startSurfaceAssignment(op, role, entry)}>Edit faces</button>
        </div>}
      </li>;
      })]}
    </ul>
    </details>
  </section>;
}

function GroupRow({group, op, fields, location, disabled, selected, saved, savedCount, canEditFaces, canPick}: {group: GeometryGroup, op: any, fields: any[], location: string, disabled: boolean, selected: boolean, saved?: GroupOverride, savedCount: number, canEditFaces: boolean, canPick: boolean}) {
  const row = useRef<HTMLLIElement>(null);
  const fieldset = useId();
  const show = disabled ? undefined : () => geometryListHover(op, {faces:group.selector.faces});
  const hide = () => geometryListHover(op, null);
  const overrides = Object.keys(group.overrides);
  const keys = [...new Set([...group.editableKeys, ...overrides])];
  const role = surfaceAction(group);
  const status = saved ? surfaceActions[role] : 'Inherited';
  const value = !selected ? groupValue(group, keys[0]) : undefined;
  const summary = Number.isFinite(value) ? `${num(value!, 3)} mm · ${status}` : status;
  useLayoutEffect(() => {
    if (selected) row.current?.scrollIntoView({block:'nearest'});
  }, [selected]);
  return <li ref={row} class={cx('feature-allowance', selected && 'selected')} onPointerEnter={show} onPointerLeave={hide}>
    <button type="button" class="allowance-head" aria-expanded={selected} aria-controls={fieldset}
      onClick={() => selectGeometryGroup(op, selected ? null : group)} onFocus={show} onBlur={hide}>
      <span>{group.label}</span>
      <span class="allowance-detail">{location}</span>
      <span class="allowance-status">{summary}</span>
      <Icon name={selected ? 'down' : 'chev'} />
    </button>
    <div id={fieldset} hidden={!selected}>
      {selected && keys.map((key) => {
        const field = fields.find((field) => field.key === key);
        const checkbox = field ? field.type === 'bool' : typeof (groupValue(group, key) ?? group.overrides[key]) === 'boolean';
        return checkbox
          ? <GroupCheckbox key={key} group={group} op={op} fieldKey={key} field={field} disabled={disabled} />
          : <AllowanceField key={key} group={group} op={op} fieldKey={key} field={field} disabled={disabled} />;
      })}
      {selected && group.shadowedFaces > 0 &&
        <div class="allowance-field">{plural(group.shadowedFaces, 'face')} assigned by a later row</div>}
      {selected && saved && <div class="allowance-field">
        {canEditFaces && <button type="button" class="btn quiet small" disabled={disabled || !canPick} onClick={() => startSurfaceAssignment(op, role, saved)}>Edit faces</button>}
        <button type="button" class="btn quiet small" disabled={disabled} onClick={() => clearGeometryGroup(op, saved, S.job!)}>Remove</button>
      </div>}
      {selected && saved && savedCount > 1 && <div class="allowance-field">
        <button type="button" class="btn quiet small" disabled={disabled || group.order === 0}
          onClick={() => moveSurfaceAssignment(op, saved, -1, S.job!)}>Move earlier</button>
        <button type="button" class="btn quiet small" disabled={disabled || group.order === savedCount - 1}
          onClick={() => moveSurfaceAssignment(op, saved, 1, S.job!)}>Move later</button>
      </div>}
    </div>
  </li>;
}

function GroupCheckbox({group, op, fieldKey, field, disabled}: {group: GeometryGroup, op: any, fieldKey: string, field?: any, disabled: boolean}) {
  const id = useId();
  const value = groupValue(group, fieldKey);
  const pinned = Object.hasOwn(group.overrides, fieldKey);
  const label = group.labels?.[fieldKey] ?? fieldLabel(fieldKey, field);
  const editable = group.editableKeys.includes(fieldKey) && typeof value === 'boolean';
  const inherit = `Use toolpath value for ${label.toLowerCase()}`;
  const override = `Override ${label.toLowerCase()}`;
  const edit = (next: boolean | null, action: string) =>
    editGeometryGroup(op, group, group.order, fieldKey, next, action, S.job!);
  return <div class="allowance-field allowance-check">
    {field?.help && <FieldHelp id={id + '-help'} help={field.help} />}
    <label class="check" for={id}>
      <input type="checkbox" id={id} checked={value === true} disabled={disabled || !editable}
        aria-describedby={field?.help ? id + '-help' : undefined}
        onChange={(event) => edit(event.currentTarget.checked, override)} />{label}
    </label>
    {pinned
      ? <button type="button" class="btn quiet small" title={inherit} aria-label={inherit} disabled={disabled}
        onClick={() => edit(null, inherit)}>Inherit</button>
      : typeof value === 'boolean' && <button type="button" class="btn quiet small" title={override} aria-label={override} disabled={disabled || !editable}
        onClick={() => edit(value, override)}>Override</button>}
  </div>;
}

function AllowanceField({group, op, fieldKey, field, disabled}: {group: GeometryGroup, op: any, fieldKey: string, field?: any, disabled: boolean}) {
  const id = useId(), job = S.job!;
  const [invalid, setInvalid] = useState(false);
  const pinned = Object.hasOwn(group.overrides, fieldKey);
  const axial = fieldKey === ADDITIONAL_AXIAL_STOCK;
  const clearance = fieldKey === ADDITIONAL_CLEARANCE;
  const additive = axial || clearance;
  const total = axial ? 'Total axial stock' : clearance ? 'Total clearance' : null;
  const value = additive ? group.overrides[fieldKey] ?? 0 : groupValue(group, fieldKey);
  const editable = group.editableKeys.includes(fieldKey) && typeof value === 'number' && Number.isFinite(value);
  const label = group.labels?.[fieldKey] ?? fieldLabel(fieldKey, field);
  const unit = field?.unit ?? 'mm';
  const clear = additive ? `Clear ${label.toLowerCase()}` : `Use toolpath value for ${label.toLowerCase()}`;
  const inherited = group.inherited[fieldKey];
  const min = additive && typeof inherited === 'number' ? -inherited : 0;
  const edit = (next: number | null, action: string) => {
    setInvalid(false);
    editGeometryGroup(op, group, group.order, fieldKey, next, action, job);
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
      : !additive && typeof value === 'number' && <button type="button" class="btn quiet small" title={`Override ${label.toLowerCase()}`} aria-label={`Override ${label.toLowerCase()}`} disabled={disabled || !editable}
        onClick={() => edit(value, `Override ${label.toLowerCase()}`)}>Override</button>}
    {total && <span class="allowance-total">{total} {num(groupValue(group, fieldKey), 3)} {unit}</span>}
    {invalid && <span class="allowance-error" id={`${id}-error`} role="alert">
      {total ? `Enter an adjustment that keeps ${total.toLowerCase()} nonnegative.` : 'Enter zero or a positive number.'}
    </span>}
  </div>;
}
