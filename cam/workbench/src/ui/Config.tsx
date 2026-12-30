import '../styles/config.css';
import { createContext } from 'preact';
import { useContext } from 'preact/hooks';
import type { ConfigField } from '../lib/configFields.ts';
export { configField, configFields, type ConfigField, type ConfigInput } from '../lib/configFields.ts';

// Compound controls can live several components below their tab's schema.
const context = createContext<ReadonlyMap<string, ConfigField>>(new Map());
export const Config = context.Provider;
export const useConfig = () => useContext(context);

// Keep native control names stable. Inputs expose "required" themselves,
// and missing picks are named in the keyboard-accessible list below.
export function Required({field}: {field?: ConfigField}) {
  if (!field?.required) return null;
  return <span class="config-required" aria-hidden="true" title="Required" data-missing={field.missing || undefined} />;
}

function visit(field: ConfigField) {
  const locate = () => {
    const control = document.getElementById(field.id);
    if (!control) return;
    // A controlled picker can be folded inside an otherwise visible tab.
    // Expand it through its own control so its open state stays in sync.
    const toggle = control.closest<HTMLElement>('[hidden][data-config-toggle]')?.dataset.configToggle;
    if (toggle) document.getElementById(toggle)?.click();
    const focus = () => {
      if (!control.isConnected) return;
      // Native disclosures keep their children mounted while collapsed.
      for (let parent = control.parentElement; parent; parent = parent.parentElement) {
        if (parent instanceof HTMLDetailsElement) parent.open = true;
      }
      control.focus({preventScroll:true});
      control.scrollIntoView({block:'nearest', inline:'nearest'});
    };
    if (toggle) requestAnimationFrame(focus);
    else focus();
  };
  if (!field.reveal) return locate();
  field.reveal();
  requestAnimationFrame(locate);
}

export function ConfigNeeds({fields}: {fields: ReadonlyMap<string, ConfigField>}) {
  const missing = [...fields.values()].filter(field => field.missing);
  if (!missing.length) return null;
  return <div class="config-needs" role="group" aria-label="Required inputs" aria-live="polite">
    <span>Still needed</span>
    {missing.map(field => <button type="button" key={field.id} onClick={() => visit(field)}
      aria-label={`Go to required input, ${field.label}`}>{field.label}</button>)}
  </div>;
}
