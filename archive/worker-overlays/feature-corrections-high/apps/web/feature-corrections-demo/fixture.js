// A real authoring fixture for the corrections demo and tests. Everything here
// goes through the frozen backend snapshot: ProjectStore, createFeatureCatalog
// and createFeatureEdits. No native engine artifact is loaded, so by default
// validateNative answers with an explicit, source-bound unavailable reason.
import {
  ProjectStore, createFeature, createGeometryReference, createOperation, createProject,
  createRegion, createSetup, identityFrame, setOverride,
} from '../../../.cache/feature-corrections-context/project/index.js';
import { createFeatureCatalog } from '../../../.cache/feature-corrections-context/features/index.js';
import { createFeatureEdits } from '../../../.cache/feature-corrections-context/project/feature-edits.js';
import { contextKeyFor, createFeatureCorrections } from '../src/ui/feature-corrections.js';

export const NATIVE_UNAVAILABLE = 'No native engine artifact is loaded in this demo, so nothing was generated or checked.';

const SHA = 'c'.repeat(64);
const auto = (values) => Object.fromEntries(Object.entries(values).map(([key, value]) => [key, { auto: value }]));

export const analysis = {
  schema: 1,
  binding: { source_sha256: SHA, part: 0 },
  faces: [],
  features: [
    { id: 'holes:31', family: 'hole', record: { diameter: 4.2, depth: 10, location: [20, 20, -1], axis: [0, 0, -1], bottom: 'through', cbore: null, confidence: 0.82 } },
    { id: 'holes:32', family: 'hole', record: { diameter: 6.6, depth: 10, location: [70, 20, -1], axis: [0, 0, -1], bottom: 'through' } },
    { id: 'holes:33', family: 'hole', record: { diameter: 6.6, depth: 10, location: [70, 44, -1], axis: [0, 0, -1], bottom: 'through' } },
  ],
};

export function buildDocument() {
  const source = { filename: 'bracket-plate.step', contentHash: `sha256:${SHA}`, selectedPart: '0' };
  const document = createProject({ id: 'corrections-demo', source, snapshots: {
    tools: [
      { id: 'drill4.2', name: 'Drill ⌀ 4.2', type: 'drill', diameter: 4.2 },
      { id: 'drill6.6', name: 'Drill ⌀ 6.6', type: 'drill', diameter: 6.6 },
      { id: 'em6', name: 'End mill ⌀ 6', type: 'end_mill', diameter: 6 },
      { id: 'em12', name: 'End mill ⌀ 12', type: 'end_mill', diameter: 12 },
    ],
    profiles: [], material: { name: '6061 fixture' },
  } });
  document.setups.push(createSetup({ id: 'top', values: { name: { auto: 'Top' }, stock: { auto: { min: [0, 0, -11], max: [104, 64, 0] } } }, frame: identityFrame() }));
  const detected = (id, key, diameter) => createFeature({ id, origin: 'detected', sourceKey: `source-${id}`,
    geometry: createGeometryReference(source, { entityKeys: [key] }), values: auto({ kind: 'hole', diameter }) });
  document.features.push(detected('hole-A', 'holes:31', 4.2), detected('hole-B', 'holes:32', 6.6), detected('hole-C', 'holes:33', 6.6),
    // Refers to a recognized feature that the current recognition doesn't contain.
    detected('hole-lost', 'holes:99', 5));
  document.regions.push(createRegion({ id: 'pocket-1', geometry: createGeometryReference(source, { selection: 'manual',
    definition: { kind: 'polygon', units: 'mm', space: 'setup', setupId: 'top', outer: [[40, 24], [60, 24], [60, 40], [40, 40]], holes: [] } }) }));
  document.operations.push(
    createOperation({ id: 'face-1', setupId: 'top', values: auto({ kind: 'facing', toolId: 'em12', floor_z: -0.5 }) }),
    createOperation({ id: 'drill-A', setupId: 'top', featureIds: ['hole-A'],
      values: auto({ kind: 'holes', centers: [[20, 20]], diameter: 4.2, top_z: -1, bottom_z: -11, bottom: 'through', exit_clear_mm: 9, toolId: 'drill4.2' }) }),
    createOperation({ id: 'drill-BC', setupId: 'top', featureIds: ['hole-B', 'hole-C'],
      values: auto({ kind: 'holes', centers: [[70, 20], [70, 44]], diameter: 6.6, top_z: -1, bottom_z: -11, bottom: 'through', toolId: 'drill6.6' }) }),
    createOperation({ id: 'pocket-op', setupId: 'top', regionIds: ['pocket-1'], values: { kind: { user: 'pocket' }, top_z: { user: 0 }, floor_z: { user: -3 }, toolId: { user: 'em6' } } }),
  );
  return document;
}

const NAMES = {
  'hole-A': 'Hole ⌀ 4.2 at X20 Y20', 'hole-B': 'Hole ⌀ 6.6 at X70 Y20', 'hole-C': 'Hole ⌀ 6.6 at X70 Y44', 'hole-lost': 'Hole ⌀ 5 (lost)',
  'pocket-1': 'Manual pocket', 'face-1': '1 · Facing', 'drill-A': '2 · Drill ⌀ 4.2', 'drill-BC': '3 · Drill 2 × ⌀ 6.6', 'pocket-op': '4 · Pocket',
};

/**
 * validateNative:
 *  'unavailable' (default) answers with a stamped unavailableReason;
 *  'missing' passes no validateNative at all;
 *  a function is used as is (tests only).
 */
export function createFixture({ validateNative = 'unavailable', delayMs = 0 } = {}) {
  const store = new ProjectStore(buildDocument());
  let catalog = createFeatureCatalog({ analysis });
  let setupId = 'top'; let delay = delayMs;
  const wait = () => (delay > 0 ? new Promise((resolve) => setTimeout(resolve, delay)) : null);
  const unavailable = async (request) => {
    await wait();
    return { stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, unavailableReason: NATIVE_UNAVAILABLE };
  };
  const native = validateNative === 'unavailable' ? unavailable : validateNative === 'missing' ? undefined : validateNative;
  const editor = createFeatureEdits({ store, getCatalog: () => catalog, getSetupId: () => setupId, validateNative: native });
  const names = new Map(Object.entries(NAMES));
  return {
    store, editor,
    getCatalog: () => catalog, getSetupId: () => setupId,
    /** A fresh recognition run: same records by default, always a new catalog identity. */
    redetect(next = analysis) { catalog = createFeatureCatalog({ analysis: next }); },
    setSetup(id) { setupId = id; },
    /** How long the unavailable native answer takes, to make the busy state visible. */
    setDelay(ms) { delay = ms; },
    context: () => contextKeyFor({ document: store.document, catalog, setupId }),
    label: (kind, id) => names.get(id) ?? null,
    name(id, text) { names.set(id, text); },
  };
}

/** The minimal host binding, exactly as a real inspector would wire it. */
export function bindCorrections(fixture, extra = {}) {
  return createFeatureCorrections({
    describe: (target) => fixture.editor.describe(target),
    apply: (intent) => fixture.editor.apply(intent),
    context: fixture.context,
    label: fixture.label,
    ...extra,
  });
}

export { setOverride };
