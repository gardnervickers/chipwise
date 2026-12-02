import { contour } from './contour.js';
import { facing } from './facing.js';
import { finish3d, rest } from './finish3d.js';
import { flatFinish } from './flatFinish.js';
import { nativeReadouts } from './nativeReadouts.js';
import { roughing } from './roughing.js';
import { tap, threadMill } from './tap.js';
import { wallFinish } from './wallFinish.js';

const hooks = new Map(Object.entries({
  contour, facing, flatFinish, tap, threadMill, wallFinish,
  adaptive:roughing, pocket:roughing, rough3d:roughing, slot:roughing,
  parallel:finish3d, waterline:finish3d, scallop:finish3d,
  rest, restRough:finish3d, pencil:finish3d,
  drilling:nativeReadouts, reaming:nativeReadouts, swarf:nativeReadouts,
}));

// Saved jobs may contain another strategy's controls. Only their owning
// inspector can interpret them, so never expose them as generic scalar extras.
const dedicated = new Set([...hooks.values()].flatMap((hook) => hook.reservedExtras ?? []));
export const isDedicatedExtra = (key) => dedicated.has(key);

export function operationKind(s, kind) {
  return s.operationKinds?.find(({id}) => id === kind) ??
    s.operationKinds?.find(({nativeKind}) => nativeKind === kind);
}

export function kindHooks(kind) {
  return hooks.get(kind) ?? {};
}

export function strategyHooks(entry) {
  return hooks.get(entry?.id) ?? {};
}

export function matchesVisibility(predicate, valueFor) {
  if (!predicate) return true;
  if (predicate.all) return predicate.all.every((term) => matchesVisibility(term, valueFor));
  const value = valueFor(predicate.key);
  if ('equals' in predicate) return value === predicate.equals;
  if ('in' in predicate) return predicate.in.includes(value);
  return predicate.truthy === true && Boolean(value);
}
