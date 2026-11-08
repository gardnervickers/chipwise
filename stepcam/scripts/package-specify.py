#!/usr/bin/env python3
"""Package only the independently qualified native unit-normalizing pair."""
import hashlib,json,shutil,sys
from pathlib import Path
EXPECTED={'specify_core_wasm.js':'1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832','specify_core_wasm_bg.wasm':'30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8'}
source,destination=map(lambda s:Path(s).resolve(),sys.argv[1:])
manifest=json.loads((source/'artifact-manifest.json').read_text())
if manifest.get('policy')!='uniform-file-units-v1':raise SystemExit('Unqualified native STEP policy')
if any(manifest.get('files',{}).get(name)!=digest for name,digest in EXPECTED.items()):raise SystemExit('Unqualified native STEP artifact identity')
for name,digest in EXPECTED.items():
    if hashlib.sha256((source/name).read_bytes()).hexdigest()!=digest:raise SystemExit(f'Native STEP artifact changed: {name}')
destination.mkdir(parents=True,exist_ok=False)
for name in EXPECTED:shutil.copyfile(source/name,destination/name)
shutil.copyfile(source/'artifact-manifest.json',destination/'native-artifact-manifest.json')
identity={'wasmSha256':EXPECTED['specify_core_wasm_bg.wasm'],'bindingsSha256':EXPECTED['specify_core_wasm.js']}
(destination/'artifact-identity.js').write_text('export const SPECIFY_ARTIFACT_IDENTITY = Object.freeze('+json.dumps(identity,sort_keys=True)+');\n')
