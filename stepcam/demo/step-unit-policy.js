/** Admission for native-normalized generic STEP geometry. This metadata records
 * the trusted host's pinned loader, not authentication of arbitrary injected JS.
 * Native code owns interpretation and scaling; this module never reads STEP text.
 */
class ComputeError extends Error { constructor(message,code) { super(message); this.code=code; } }

export const STEP_UNIT_POLICY = 'uniform-file-units-v1';
// An entry is added only after the exact produced pair passes native unit and
// face-contract qualification. Historical known-mm fixture pairs do not qualify.
export const SPECIFY_UNIT_NORMALIZATION_CONTRACTS = Object.freeze([Object.freeze({
  id: 'specify-uniform-file-units-v1-20261107',
  policy: STEP_UNIT_POLICY,
  wasmSha256: '30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8',
  bindingsSha256: '1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832',
})]);

const object = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const digest = (value) => typeof value === 'string' ? value.replace(/^sha256:/i, '').toLowerCase() : '';
const hash = (value) => /^[a-f0-9]{64}$/.test(digest(value));
const positive = (value) => Number.isFinite(value) && value > 0;
const contextId = (value) => Number.isSafeInteger(value) && value > 0;
const partId = (value) => (typeof value === 'string' && value.trim().length > 0)
  || (Number.isSafeInteger(value) && value >= 0);
function require(condition, message, code = 'STEP_UNITS_UNQUALIFIED') {
  if (!condition) throw new ComputeError(message, code);
}

export function qualifiedStepArtifact(identity) {
  if (!object(identity) || !hash(identity.wasmSha256) || !hash(identity.bindingsSha256)) return null;
  return SPECIFY_UNIT_NORMALIZATION_CONTRACTS.find((contract) =>
    digest(identity.wasmSha256) === contract.wasmSha256
      && digest(identity.bindingsSha256) === contract.bindingsSha256) ?? null;
}

/** Validate only the same-load report. Artifact qualification is an independent
 * property checked by requireStepImportAdmission below. Unknown reports refuse.
 */
export function requireStepUnitNormalization({ provenance, binding, sourceHash, selectedPart } = {}) {
  const report = provenance?.unit_normalization;
  require(object(report) && report.policy === STEP_UNIT_POLICY && report.status === 'resolved',
    'STEP extraction lacks a supported resolved native unit-normalization report');
  require(report.output_length_unit === 'mm' && positive(report.factor_to_mm)
    && report.plane_angle_unit === 'radian' && report.factor_to_radians === 1,
  'STEP extraction has unqualified length or plane-angle normalization');
  // Native v1 enforces one physical 3D global context and may also inspect
  // bounded unit-free parametric contexts. IDs here enumerate every inspection;
  // JS checks their report shape without reimplementing native graph semantics.
  require(report.scope === 'all-global-and-representation-contexts'
    && Array.isArray(report.context_ids) && report.context_ids.length > 0
    && report.context_ids.every(contextId) && new Set(report.context_ids).size === report.context_ids.length
    && contextId(report.global_context_id) && report.context_ids.includes(report.global_context_id),
  'STEP extraction has an unsupported native unit-context scope');
  require(object(binding) && hash(sourceHash) && hash(binding.source_sha256) && hash(report.source_sha256)
    && digest(report.source_sha256) === digest(sourceHash)
    && digest(report.source_sha256) === digest(binding.source_sha256)
    && partId(report.part) && partId(binding.part) && partId(selectedPart)
    && String(report.part) === String(selectedPart) && String(report.part) === String(binding.part),
  'Native unit-normalization report belongs to a different source or selected part', 'SOURCE_MISMATCH');
  return report;
}

/** detection.extractionIdentity comes from the trusted worker's build-pinned
 * loadSpecify wrapper. A caller's optional identity is an assertion only and can
 * never replace missing runtime identity or enroll an unknown artifact pair.
 */
export function requireStepImportAdmission({ detection, source, extractionIdentity = null } = {}) {
  const identity = detection?.extractionIdentity;
  const contract = qualifiedStepArtifact(identity);
  require(contract, 'The loaded Specify artifact pair is not qualified for generic STEP import', 'STEP_ARTIFACT_UNQUALIFIED');
  if (extractionIdentity != null) {
    require(object(extractionIdentity) && hash(extractionIdentity.wasmSha256) && hash(extractionIdentity.bindingsSha256)
      && digest(extractionIdentity.wasmSha256) === digest(identity.wasmSha256)
      && digest(extractionIdentity.bindingsSha256) === digest(identity.bindingsSha256),
    'Caller extraction identity differs from the pinned worker artifact', 'STEP_ARTIFACT_MISMATCH');
  }
  requireStepUnitNormalization({ provenance: detection.provenance, binding: detection.analysis?.binding,
    sourceHash: source?.contentHash, selectedPart: source?.selectedPart });
  return contract;
}
