// Shared test helpers. No DOM library: a minimal element stub stands in for the slot.
import { resolvedPlan } from '../../../../.cache/feature-corrections-context/project/index.js';
import { NATIVE_UNAVAILABLE, bindCorrections, createFixture } from '../fixture.js';
import { __testing } from '../../src/ui/feature-corrections.js';

/**
 * A real fixture plus a component whose apply() records every intent it forwards.
 * `fc` is the public component (show/mount/unmount/dispose) with test-only
 * views of its internals; `c` is its controller.
 */
export function harness(options = {}) {
  const fx = createFixture(options);
  const intents = []; const applied = []; const changes = [];
  const component = bindCorrections(fx, {
    apply: (intent) => { intents.push(structuredClone(intent)); return (options.apply ?? fx.editor.apply)(intent); },
    onApplied: (result, info) => applied.push({ result, info }),
    onChange: (kind) => changes.push(kind),
    ...(options.bind ?? {}),
  });
  const inner = __testing.internals(component);
  const fc = { ...component, html: inner.html, inspect: inner.inspect, controller: inner.controller };
  return { fx, fc, component, c: inner.controller, intents, applied, changes };
}

/** validateNative that waits until the test releases it, answering "unavailable". */
export function gate() {
  const pending = [];
  const fn = (request) => new Promise((resolve) => pending.push({
    request,
    release: () => resolve({ stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, unavailableReason: NATIVE_UNAVAILABLE }),
  }));
  return { fn, pending, releaseAll: () => pending.splice(0).forEach((item) => item.release()) };
}

/**
 * Protocol fixture modeled on the backend's own test: it exercises the
 * native_checked transaction gate only. It is not engine evidence.
 */
export function protocolEvidence(request) {
  const ops = request.project.operations.filter((op) => op.enabled);
  return { stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, result: {
    stamp: request.stamp, plan: resolvedPlan(request.project), status: 'complete', resultFingerprint: 'fixture-only-result',
    operationOutcomes: ops.map((op) => ({ id: op.id, status: 'generated', motionRange: { start: 0, end: 1 } })),
    programs: [{ setup: request.project.setups[0].id, stamp: request.stamp, nc: 'fixture-only-NC', motions: 1,
      operations: ops.map((op) => ({ id: op.id, start: 0, end: 1 })),
      checks: { motion_readback: 'passed', restricted_linuxcnc_modal_readback: 'passed', lines_checked: 1 },
      verification: { fixtureBodies: request.project.setups[0].fixtures.length, clearMotions: 1, uncertainMotions: 0 }, uncertainMaterialReports: 0 }],
  } };
}

/** Slot stand-in: records listeners and innerHTML writes. */
export function slot() {
  const listeners = {};
  return {
    writes: 0, html: '', isConnected: true,
    set innerHTML(value) { this.html = String(value); this.writes += 1; },
    get innerHTML() { return this.html; },
    addEventListener(type, fn) { (listeners[type] ??= []).push(fn); },
    removeEventListener(type, fn) { listeners[type] = (listeners[type] ?? []).filter((item) => item !== fn); },
    querySelector() { return null; },
    querySelectorAll() { return []; },
    listening: (type) => (listeners[type] ?? []).length,
    fire(type, init = {}) { for (const fn of [...(listeners[type] ?? [])]) fn({ type, preventDefault() { this.defaultPrevented = true; }, ...init }); },
  };
}
/** A delegated click on an element carrying data-fc-act. */
export const clickOn = (dataset) => ({ target: { closest: () => ({ dataset, disabled: false, getAttribute: () => null }) } });

export const text = (markup) => markup.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim();
export const flush = () => new Promise((resolve) => setImmediate(resolve));
