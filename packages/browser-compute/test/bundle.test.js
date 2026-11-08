import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { createProject, ProjectStore } from '../../project/index.js';
import { getCurrentLinuxCNCExportBundle } from '../export.js';
import { storedZip } from '../zip.js';

function accepted() {
  const store = new ProjectStore(createProject({ source: { filename: 'part.step', contentHash: 'sha256:source', selectedPart: '0' } }));
  const stamp = store.beginGeneration();
  const nc = 'G21\nG90\nG0 X0 Y0 Z10\nM2\n';
  const result = { stamp, status: 'complete', export: { eligible: true, dialect: 'linuxcnc', units: 'mm' },
    programs: [{ setup: 'top', stamp, nc, uncertain: 0, uncertainMaterialReports: 0, motions: 1 }] };
  store.acceptGeneration(stamp, { status: 'success', result });
  return { store, nc };
}

test('independent Python ZIP decoder verifies CRC, exact NC and same-stamp companion report', async () => {
  const { store, nc } = accepted();
  const bundle = await getCurrentLinuxCNCExportBundle(store);
  const work = await mkdtemp(join(tmpdir(), 'chipwise-zip-test-'));
  try {
    const path = join(work, 'checked-run.zip');
    await writeFile(path, bundle.bytes);
    const inspected = spawnSync('python3', ['-c',
      'import hashlib,json,sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; r=json.loads(z.read("report.json")); nc=z.read("setup-1.ngc"); assert hashlib.sha256(nc).hexdigest()==r["programs"][0]["ncSha256"]; assert len(nc)==r["programs"][0]["ncUtf8Bytes"]; print(json.dumps({"names":z.namelist(),"nc":nc.decode(),"revision":r["project"]["revision"],"generationId":r["stamp"]["generationId"]}))', path], { encoding: 'utf8' });
    assert.equal(inspected.status, 0, inspected.stderr);
    const proof = JSON.parse(inspected.stdout);
    assert.deepEqual(proof.names, ['setup-1.ngc', 'report.json']);
    assert.equal(proof.nc, nc);
    assert.equal(proof.generationId, store.generated.stamp.generationId);
    assert.equal(proof.revision, store.revision);
    assert.deepEqual(new Uint8Array(await readFile(path)), bundle.bytes);
  } finally { await rm(work, { recursive: true, force: true }); }
});

test('archive limits and path names fail closed; edits while bundling reject export', async () => {
  assert.throws(() => storedZip([{ name: '../escape', bytes: new Uint8Array() }]), { code: 'INVALID_EXPORT_BUNDLE' });
  const { store } = accepted();
  await assert.rejects(getCurrentLinuxCNCExportBundle(store, { maxBytes: 1 }), { code: 'EXPORT_BUNDLE_TOO_LARGE' });
  const pending = getCurrentLinuxCNCExportBundle(store);
  store.transact('edit during bundle', (draft) => { draft.source.filename = 'changed.step'; });
  await assert.rejects(pending, { code: 'EXPORT_STALE' });
});
