// This envelope versions the browser boundary separately from engine/project schemas.
export const PROTOCOL_VERSION = 1;
export const IDENTITY_FIELDS = [
  'requestId', 'projectRevision', 'projectFingerprint',
  'projectId', 'sourceHash', 'generationId',
];

export class ComputeError extends Error {
  constructor(message, code = 'COMPUTE_FAILED', details) {
    super(message);
    this.name = 'ComputeError';
    this.code = code;
    if (details !== undefined) this.details = details;
  }
}

export function abortError(message = 'Computation cancelled') {
  const error = new Error(message);
  error.name = 'AbortError';
  error.code = 'ABORTED';
  return error;
}

export function makeIdentity(input, requestId) {
  const supplied = input.stamp ?? {};
  const identity = {
    protocolVersion: PROTOCOL_VERSION,
    requestId,
    projectRevision: input.projectRevision ?? supplied.projectRevision,
    projectFingerprint: input.projectFingerprint ?? supplied.projectFingerprint,
  };
  if (!Number.isSafeInteger(identity.projectRevision) || identity.projectRevision < 0) {
    throw new ComputeError('A nonnegative projectRevision is required', 'INVALID_REQUEST');
  }
  if (typeof identity.projectFingerprint !== 'string' || !identity.projectFingerprint) {
    throw new ComputeError('A projectFingerprint is required', 'INVALID_REQUEST');
  }
  for (const field of ['projectId', 'sourceHash', 'generationId']) {
    const value = input[field] ?? supplied[field];
    if (value !== undefined) identity[field] = value;
  }
  return Object.freeze(identity);
}

// Compare the received envelope itself, including optional document-open identities.
export function matchesIdentity(received, expected) {
  return received?.protocolVersion === PROTOCOL_VERSION
    && IDENTITY_FIELDS.every((key) => received[key] === expected[key]);
}

export function errorRecord(error) {
  return {
    name: String(error?.name ?? 'Error'),
    message: String(error?.message ?? error),
    code: String(error?.code ?? 'COMPUTE_FAILED'),
  };
}

export function errorFromRecord(record) {
  return new ComputeError(record?.message ?? 'Worker failed', record?.code ?? 'COMPUTE_FAILED');
}

export function cloneInput(value) {
  // Captures authoring inputs before the first await; transferring a caller's STEP
  // buffer would otherwise corrupt Save/Reopen and the next generation.
  return structuredClone(value);
}

function floatBuffer(value, label, optional = false) {
  if (value == null && optional) return new Float32Array();
  if ((!Array.isArray(value) && !ArrayBuffer.isView(value)) || !Number.isSafeInteger(value.length)) {
    throw new ComputeError(`${label} must be an array`, 'INVALID_GEOMETRY');
  }
  if (value.length % 3 || !everyValue(value, Number.isFinite)) {
    throw new ComputeError(`${label} must contain finite xyz triples`, 'INVALID_GEOMETRY');
  }
  const converted = new Float32Array(value);
  if (!converted.every(Number.isFinite)) {
    throw new ComputeError(`${label} exceeds the viewer's Float32 range`, 'INVALID_GEOMETRY');
  }
  return converted;
}

function everyValue(values, predicate) {
  for (const value of values) if (!predicate(value)) return false;
  return true;
}

export function typedMesh(mesh) {
  if (!mesh) throw new ComputeError('Detection returned no mesh', 'INVALID_GEOMETRY');
  const positions = floatBuffer(mesh.positions, 'positions');
  const normals = floatBuffer(mesh.normals, 'normals', true);
  const source = mesh.indices;
  if ((!Array.isArray(source) && !ArrayBuffer.isView(source)) || !Number.isSafeInteger(source.length) || source.length % 3
      || !everyValue(source, (v) => Number.isInteger(v) && v >= 0 && v < positions.length / 3)) {
    throw new ComputeError('indices must contain valid triangle vertex indices', 'INVALID_GEOMETRY');
  }
  if (normals.length && normals.length !== positions.length) {
    throw new ComputeError('normals must match positions', 'INVALID_GEOMETRY');
  }
  return { ...mesh, positions, normals, indices: new Uint32Array(source) };
}

export function geometryOf(mesh) {
  return { positions: mesh.positions, normals: mesh.normals, indices: mesh.indices };
}

export function transferables(value, seen = new Set(), result = new Set()) {
  if (value == null || typeof value !== 'object' || seen.has(value)) return [...result];
  seen.add(value);
  if (value instanceof ArrayBuffer) result.add(value);
  else if (ArrayBuffer.isView(value) && value.buffer instanceof ArrayBuffer) result.add(value.buffer);
  else for (const child of Object.values(value)) transferables(child, seen, result);
  return [...result];
}

export function engineJSON(value) {
  return JSON.stringify(value, (_key, v) => ArrayBuffer.isView(v) ? Array.from(v) : v);
}
