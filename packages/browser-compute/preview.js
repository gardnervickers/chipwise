import { ComputeError } from './protocol.js';

export const MAX_RUN_PREVIEW_BYTES = 4 * 1024 * 1024;
export const MAX_TASK_PREVIEW_BYTES = 1024 * 1024;
export const MAX_PREVIEW_CHUNK_BYTES = 64 * 1024;

export function allocatePreviewBudgets(count, requested = MAX_RUN_PREVIEW_BYTES) {
  if (!Number.isSafeInteger(count) || count < 0 || !Number.isSafeInteger(requested) || requested < 0) {
    throw new ComputeError('Preview budget must be a bounded nonnegative integer', 'INVALID_PREVIEW_OPTIONS');
  }
  const total = Math.min(requested, MAX_RUN_PREVIEW_BYTES);
  if (!count) return [];
  const each = Math.min(MAX_TASK_PREVIEW_BYTES, Math.floor(total / count));
  let remainder = Math.min(total - each * count, count);
  return Array.from({ length: count }, () => each < MAX_TASK_PREVIEW_BYTES && remainder-- > 0 ? each + 1 : each);
}

function sameRecord(a, b) {
  return a && b && Object.keys(a).length === Object.keys(b).length
    && Object.keys(a).every((key) => a[key] === b[key]);
}

/** Validate received provisional data without giving it export authority. */
export function createPreviewGate({ jobFingerprint, task, maxBytes, onChunk }) {
  let attempt;
  let sequence = 0;
  let emittedBytes = 0;
  let lastSpan = null;
  return {
    get emittedBytes() { return emittedBytes; },
    get chunks() { return sequence; },
    accept(payload, transportTaskId) {
      const { metadataJSON, positions, flags } = payload ?? {};
      if (typeof metadataJSON !== 'string' || metadataJSON.length > MAX_PREVIEW_CHUNK_BYTES
          || !(positions instanceof Float32Array) || !(positions.buffer instanceof ArrayBuffer)
          || !(flags instanceof Uint8Array) || !(flags.buffer instanceof ArrayBuffer)) {
        throw new ComputeError('Invalid typed provisional path chunk', 'INVALID_PREVIEW_DATA');
      }
      const bytes = new TextEncoder().encode(metadataJSON).length + positions.byteLength + flags.byteLength;
      if (bytes > MAX_PREVIEW_CHUNK_BYTES || emittedBytes + bytes > maxBytes || sequence >= 128) {
        throw new ComputeError('Provisional paths exceeded their reserved budget', 'PREVIEW_BUDGET_EXCEEDED');
      }
      const metadata = JSON.parse(metadataJSON);
      attempt ??= transportTaskId;
      if (metadata.streamVersion !== 1 || metadata.type !== 'provisional-toolpath' || metadata.provisional !== true
          || metadata.basis !== 'nominal-motion-after-post-readback' || metadata.encoding !== 'segment-pairs-f32-mm-v1'
          || metadata.attemptId !== transportTaskId || attempt !== transportTaskId
          || metadata.jobFingerprint !== jobFingerprint || metadata.taskId !== task.id
          || metadata.taskFingerprint !== task.taskFingerprint || metadata.setupId !== task.setup
          || !sameRecord(metadata.stamp, task.stamp) || metadata.sequence !== sequence) {
        throw new ComputeError('Provisional path identity or sequence mismatch', 'PREVIEW_RESULT_MISMATCH');
      }
      if (!Number.isSafeInteger(metadata.segmentCount) || metadata.segmentCount < 1 || metadata.segmentCount > 1024
          || flags.length !== metadata.segmentCount || positions.length !== metadata.segmentCount * 6
          || !positions.every(Number.isFinite) || !flags.every((value) => (value & 15) <= 8 && [0, 16, 32].includes(value & 240))
          || typeof metadata.operationId !== 'string' || typeof metadata.toolId !== 'string'
          || !task.requestedOperations?.some((operation) => operation.id === metadata.operationId)
          || !Number.isFinite(metadata.maxChordErrorMm) || metadata.maxChordErrorMm < 0
          || !Number.isFinite(metadata.maxEndpointRoundingMm) || metadata.maxEndpointRoundingMm < 0
          || !Array.isArray(metadata.motionSpans) || metadata.motionSpans.length > 64) {
        throw new ComputeError('Invalid bounded provisional geometry or attribution', 'INVALID_PREVIEW_DATA');
      }
      let covered = 0;
      let nextSpan = lastSpan;
      for (const span of metadata.motionSpans) {
        if (typeof span.motionId !== 'string' || !/^(0|[1-9][0-9]{0,19})$/.test(span.motionId)
            || span.segmentOffset !== covered || !Number.isSafeInteger(span.count) || span.count < 1
            || !Number.isSafeInteger(span.subdivisionStart) || span.subdivisionStart < 0
            || !Number.isSafeInteger(span.total) || span.total < 1
            || span.subdivisionStart + span.count > span.total) {
          throw new ComputeError('Invalid provisional motion span', 'INVALID_PREVIEW_DATA');
        }
        const id = BigInt(span.motionId);
        if (id > 0xffffffffffffffffn || (nextSpan && (id < nextSpan.id
            || (id === nextSpan.id && (span.subdivisionStart !== nextSpan.end || span.total !== nextSpan.total))
            || (id > nextSpan.id && (nextSpan.end !== nextSpan.total || span.subdivisionStart !== 0))))
            || (!nextSpan && span.subdivisionStart !== 0)) {
          throw new ComputeError('Provisional motion order or subdivision continuity mismatch', 'PREVIEW_RESULT_MISMATCH');
        }
        nextSpan = { id, end: span.subdivisionStart + span.count, total: span.total };
        covered += span.count;
      }
      const operation = task.manifest?.operations?.find((value) => value.id === metadata.operationId);
      if (operation?.tool != null && operation.tool !== metadata.toolId) {
        throw new ComputeError('Provisional path uses a different tool assembly', 'PREVIEW_RESULT_MISMATCH');
      }
      lastSpan = nextSpan;
      if (covered !== flags.length || metadata.firstMotionId !== metadata.motionSpans[0]?.motionId
          || metadata.lastMotionId !== metadata.motionSpans.at(-1)?.motionId) {
        throw new ComputeError('Provisional motion spans do not cover the chunk', 'INVALID_PREVIEW_DATA');
      }
      emittedBytes += bytes;
      sequence++;
      const chunk = { metadata, positions, flags, bytes };
      onChunk?.(chunk);
      return chunk;
    },
  };
}
