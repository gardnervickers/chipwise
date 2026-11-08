import { ComputeError } from './protocol.js';
import { fieldOrigins, resolvedValues } from '../project/index.js';
import { storedZip } from './zip.js';

/** Return exact current LinuxCNC text; an edit/undo/reopen requires generation. */
export function getCurrentLinuxCNCPrograms(store) {
  const accepted = store.generated;
  const stamp = accepted?.stamp;
  if (!stamp || stamp.projectId !== store.document.id || stamp.projectRevision !== store.revision
      || stamp.projectFingerprint !== store.fingerprint || stamp.sourceHash !== store.document.source.contentHash) {
    throw new ComputeError('Generate the current project before exporting', 'EXPORT_STALE');
  }
  const result = accepted.outcome?.result;
  if (accepted.outcome?.status !== 'success' || !result
      || Object.keys(stamp).some((key) => result.stamp?.[key] !== stamp[key])) {
    throw new ComputeError('The current project has no accepted engine result', 'EXPORT_STALE');
  }
  if (result.status !== 'complete' || result.post_error != null || result.export?.eligible !== true
      || result.export.dialect !== 'linuxcnc' || result.export.units !== 'mm'
      || !Array.isArray(result.programs) || !result.programs.length) {
    throw new ComputeError('The current result is not eligible for LinuxCNC export', 'EXPORT_INELIGIBLE');
  }
  return Object.freeze(result.programs.map((program) => {
    if (typeof program.nc !== 'string' || !program.nc.length || typeof program.setup !== 'string'
        || program.uncertain !== 0 || program.uncertainMaterialReports !== 0
        || Object.keys(stamp).some((key) => program.stamp?.[key] !== stamp[key])) {
      throw new ComputeError('A program has incomplete checks or a foreign generation stamp', 'EXPORT_INELIGIBLE');
    }
    return Object.freeze({ setup: program.setup, nc: program.nc });
  }));
}

/** Companion evidence for the exact accepted NC, without viewer meshes. */
export async function getCurrentLinuxCNCExportReport(store) {
  const nc = getCurrentLinuxCNCPrograms(store);
  const accepted = store.generated;
  const document = store.document;
  const result = accepted.outcome.result;
  if (!globalThis.crypto?.subtle) throw new ComputeError('SHA-256 is unavailable for the export report', 'EXPORT_HASH_UNAVAILABLE');
  const programs = await Promise.all(nc.map(async ({ setup, nc: text }, index) => {
    const bytes = new TextEncoder().encode(text);
    const sha256 = [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))]
      .map((byte) => byte.toString(16).padStart(2, '0')).join('');
    const program = result.programs[index];
    return { setup, ncSha256: sha256, ncUtf8Bytes: bytes.length,
      stamp: program.stamp, taskFingerprint: program.taskFingerprint,
      motions: program.motions, operations: program.operations,
      checks: program.checks, verification: program.verification,
      uncertain: program.uncertain, uncertainMaterialReports: program.uncertainMaterialReports };
  }));
  // Hashing yields to the browser. An edit or a newer accepted result during
  // that interval must not produce an apparently current evidence download.
  getCurrentLinuxCNCPrograms(store);
  if (store.generated !== accepted || store.document !== document) {
    throw new ComputeError('The project changed while preparing its export report', 'EXPORT_STALE');
  }
  const recordedArtifact = accepted.outcome.artifactIdentity ?? result.artifactIdentity;
  const recordedHash = (name) => typeof recordedArtifact?.[name] === 'string' && /^[a-f0-9]{64}$/.test(recordedArtifact[name])
    ? recordedArtifact[name] : null;
  const wasmSha256 = recordedHash('wasmSha256');
  const bindingsSha256 = recordedHash('bindingsSha256');
  return structuredClone({ format: 'chipwise-linuxcnc-export-report', version: 1,
    project: { id: document.id, revision: store.revision, fingerprint: store.fingerprint,
      source: document.source, units: document.units, frame: document.frame },
    stamp: accepted.stamp,
    artifactProvenance: {
      status: wasmSha256 && bindingsSha256 ? 'recorded_in_accepted_result' : 'unavailable_in_accepted_result',
      engineBuildId: result.stamp?.engineBuildId ?? recordedArtifact?.buildId ?? null,
      engineVersion: result.stamp?.engineVersion ?? null,
      apiVersion: result.stamp?.apiVersion ?? recordedArtifact?.apiVersion ?? null,
      variant: recordedArtifact?.variant ?? null, wasmSha256, bindingsSha256,
    },
    inputs: {
      setups: document.setups.map((setup) => ({ id: setup.id, frame: setup.frame, fixtures: setup.fixtures,
        parameters: resolvedValues(setup), fieldOrigins: fieldOrigins(setup) })),
      operations: document.operations.map((operation) => ({ id: operation.id, setupId: operation.setupId,
        enabled: operation.enabled, featureIds: operation.featureIds, regionIds: operation.regionIds,
        parameters: resolvedValues(operation), fieldOrigins: fieldOrigins(operation) })),
      features: document.features, regions: document.regions, snapshots: document.snapshots,
    },
    result: { stamp: result.stamp, status: result.status, export: result.export, post_error: result.post_error,
      coverage: result.coverage, operationOutcomes: result.operationOutcomes, resultFingerprint: result.resultFingerprint },
    programs,
  });
}

/** Capture NC and its companion report atomically for one download action. */
export async function getCurrentLinuxCNCExportArtifacts(store) {
  const programs = getCurrentLinuxCNCPrograms(store);
  const accepted = store.generated;
  const report = await getCurrentLinuxCNCExportReport(store);
  getCurrentLinuxCNCPrograms(store);
  if (store.generated !== accepted) throw new ComputeError('The accepted generation changed before export', 'EXPORT_STALE');
  return { programs, report };
}

/** One browser download carrying exact NC and its immutable companion report. */
export async function getCurrentLinuxCNCExportBundle(store, { maxBytes = 32 * 1024 * 1024 } = {}) {
  const accepted = store.generated;
  const document = store.document;
  const { programs, report } = await getCurrentLinuxCNCExportArtifacts(store);
  const entries = programs.map((program, index) => ({ name: `setup-${index + 1}.ngc`, bytes: new TextEncoder().encode(program.nc) }));
  report.bundle = { format: 'zip-stored', programs: programs.map((program, index) => ({
    setup: program.setup, entry: entries[index].name, ncSha256: report.programs[index].ncSha256,
  })) };
  entries.push({ name: 'report.json', bytes: new TextEncoder().encode(JSON.stringify(report, null, 2) + '\n') });
  const bytes = storedZip(entries, { maxBytes });
  const sha256 = [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))]
    .map((byte) => byte.toString(16).padStart(2, '0')).join('');
  getCurrentLinuxCNCPrograms(store);
  if (store.generated !== accepted || store.document !== document) throw new ComputeError('The generation changed while packing its checked-run bundle', 'EXPORT_STALE');
  return { filename: 'chipwise-checked-run.zip', mimeType: 'application/zip', bytes, sha256,
    stamp: structuredClone(accepted.stamp), entries: entries.map((entry) => ({ name: entry.name, bytes: entry.bytes.length })) };
}
