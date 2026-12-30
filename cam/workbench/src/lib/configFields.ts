// Resolve active controls, including non-text inputs such as a picked face.
// Validation stays with the editor: an out-of-range number isn't missing.
export interface ConfigInput {
  id: string;
  label: string;
  value?: unknown;
  required?: boolean;
  step?: string;
  active?: boolean;
  // Use the editor's completion predicate for compound selections.
  present?: boolean;
  // A tab or disclosure may have to open before focusing the control.
  reveal?: () => void;
}

export interface ConfigField extends ConfigInput {
  missing: boolean;
}

export function configField(input: Omit<ConfigInput, 'active'>): ConfigField {
  const {value} = input;
  const present = input.present ?? (value != null &&
    (typeof value !== 'string' || value.trim() !== '') &&
    (!Array.isArray(value) || value.length > 0));
  return {...input, missing:!!input.required && !present};
}

// A blank override can still have a calculated value or a default.
export function settingInput(id: string, field: {label: string; required?: boolean; default?: unknown},
  state: {value?: unknown; calc?: unknown}): ConfigInput {
  return {id, label:field.label, required:field.required === true, value:state.value ?? state.calc ?? field.default};
}

export function configFields(inputs: readonly ConfigInput[]): Map<string, ConfigField> {
  const fields = new Map<string, ConfigField>();
  for (const input of inputs) {
    if (input.active === false) continue;
    fields.set(input.id, configField(input));
  }
  return fields;
}
