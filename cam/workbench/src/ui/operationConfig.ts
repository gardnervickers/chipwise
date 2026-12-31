// Build the editor index from the visible route, including folded steps.
// Compound drafts stay local until read() accepts them. Use those same
// parts here instead of a previous planned value.
import { compound, compoundParts, requiredParts } from '../../contracts/compound.js';
import { draftNeeds } from '../../contracts/construct.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { draftNeedsOf } from '../app/construct.ts';
import { geometryWorkflow } from '../app/geometry.ts';
import { isTool, openTab, targetSpec } from '../app/inspect.ts';
import { S } from '../app/state.ts';
import { configFields, settingInput, type ConfigInput } from '../lib/configFields.ts';

export const geometryId = (op: any) => `f-${op.id}-geometry-pick`;

export function boundaryWidget(field: any) {
  const control = compound[widgetOf(field)];
  return control === compound.boundary || control === compound.containment;
}

// The picker and its index must agree about which of the two alternative
// boundaries is visible, even if both retain unsaved edits.
export function limitSelection(op: any, fields: any[]) {
  const active = (field: any) => stateOf(op.params?.[field.key]).value != null;
  const live = (field: any) => S.live?.op === op.id && S.live.key === field.key && !S.live.slot;
  const authored = fields.filter(active);
  const selected = fields.find(live) ?? authored[0] ?? fields.find(f => compound[widgetOf(f)] === compound.boundary) ?? fields[0];
  return {active, live, authored, selected};
}

export function operationConfig(op: any, groups: any[], values: Record<string, any>) {
  const inputs: ConfigInput[] = [];
  const needs = draftNeedsOf(op);
  const workflow = geometryWorkflow(op);
  const picked = workflow.axial ?? workflow.primary;
  for (const {step, core, more} of groups) {
    const route = {step:step.id, reveal:() => openTab(step.id)};
    if (step.targets && picked) {
      // A saved operation may legitimately use an automatic scope. Only
      // drafts require the explicit choice between a scope and a pick.
      const mandatory = workflow.spec?.absence === 'required';
      const missing = needs.geometry || mandatory && draftNeeds(S.manifest, op).geometry;
      inputs.push({...route, id:geometryId(op), label:picked.label || step.label,
        required:mandatory || needs.geometry, present:!missing});
    }
    const list = [...core, ...more];
    if (step.targets) {
      const {lists} = targetSpec(op);
      const {selected, live} = limitSelection(op, lists.filter(boundaryWidget));
      for (const field of lists) {
        if (!boundaryWidget(field) || field === selected && !(live(field) && S.live?.parallel)) list.push(field);
      }
    }
    for (const field of list) {
      const state = stateOf(values[field.key]);
      if (field.editable === false || state.awaitingInitialValue) continue;
      const id = `f-${op.id}-${field.key}`;
      const widget = widgetOf(field);
      if (isTool(field)) {
        inputs.push({...route, id, label:field.label, required:true, present:!needs.tool && !!op.toolId});
        continue;
      }
      const control = compound[widget];
      if (!control) {
        inputs.push({...route, ...settingInput(id, field, state)});
        continue;
      }
      const ctx = {kind:S.manifest!.kind(op.kind), readouts:op.readouts};
      const draft = S.drafts.get(`${op.id}:${field.key}`);
      const parts = compoundParts(control, state, ctx, draft);
      if (!parts) continue;
      for (const {part, label, value} of requiredParts(control, parts, state, ctx)) {
        inputs.push({...route, id:id + '-' + part, label, value, required:true});
      }
    }
  }
  return configFields(inputs);
}
