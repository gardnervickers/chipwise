# Experimental GPU tri-dexel prototype

This standalone Cargo workspace runs the same WGSL interval-subtraction kernel
through native `wgpu`/Metal and browser `wgpu`/WebGPU. It does not replace
Chipwise's production CAM stock, toolpath generation or verification.

Material is sampled by three orthogonal ray families in a fixed material frame.
Each ray retains up to 16 occupied intervals. Ordered batches subtract full
sphere sweeps along straight segments (capsules); these are not generic ball-end
mills, holders or five-axis assemblies. Capacity or declared numerical refusal
keeps the preceding committed batch. The browser wrapper separately gates
publication by current request/epoch and retires cancelled workers.

See [the oracle contract](oracle/README.md) for endpoint/interior conventions,
rotated-setup fixtures, transaction rules and precision limits. Sampled rays do
not establish finite-cell occupancy bounds, CAD target agreement, clamping
stability or manufacturing accuracy.

## Run native GPU computation

Use the repository's default Nix shell (Rust 1.91.1). Extract one frozen request:

```sh
nix develop -c python - <<'PY'
import json
from pathlib import Path
fixtures = json.loads(Path('prototype/gpu-dexel/oracle/fixtures.json').read_text())
case = next(case for case in fixtures['cases'] if case['id'] == 'sphere-splits-material')
Path('/private/tmp/gpu-dexel-request.json').write_text(json.dumps(case['input']))
PY

nix develop -c cargo run --locked \
  --manifest-path prototype/gpu-dexel/Cargo.toml \
  -p chipwise-gpu-dexel --bin gpu-dexel-probe -- \
  /private/tmp/gpu-dexel-request.json /private/tmp/gpu-dexel-result.json
```

The result records the actual adapter, submitted shader identity, GPU execution
and sampled intervals. There is no CPU removal fallback. The native 14-case
runner and every request/result are retained with the accepted proof below.

## Run the browser proof

The accepted neutral harness is available at
[localhost:8812/web/index.html](http://127.0.0.1:8812/web/index.html), separate
from the product preview at port 8806. Its immutable artifact is:

```text
.cache/prototype-builds/gpu-dexel-final-r2-20261107/site
```

To serve that existing artifact after its owner has stopped the prior server:

```sh
nix develop -c python scripts/serve-gpu-dexel.py \
  --directory .cache/prototype-builds/gpu-dexel-final-r2-20261107/site \
  --port 8812
```

To compile a new isolated artifact, choose a new output path:

```sh
nix develop -c python prototype/gpu-dexel/build_web.py \
  --output .cache/prototype-builds/gpu-dexel-local/site
```

The builder snapshots source and locked dependencies before compilation and
never replaces an existing artifact. A build alone does not establish GPU
execution; run the browser proof and retain its actual adapter/readback report.

Focused pure checks are:

```sh
nix develop -c node --test \
  prototype/gpu-dexel/oracle/oracle.test.mjs \
  prototype/gpu-dexel/web/client.test.mjs
```

## Accepted evidence

- Shared WGSL: `05749397d4c4b18e939a981adcdb8ad22faf318d34fad0be74b91ac152af99a8`.
- [Native Metal proof/source/binary freeze](/private/tmp/chipwise-gpu-dexel-native-20261107/frozen/manifest.json): 14 expected outcomes, 88,747 independent sampled occupancy checks and actual device-destruction refusal.
- [Browser WebGPU proof](/private/tmp/chipwise-gpu-dexel-final-r2-20261107/browser-proof.json) and [HTTP/source/artifact seal](/private/tmp/chipwise-gpu-dexel-final-r2-20261107/browser-proof-seal.json): 14 expected outcomes, non-fallback Metal adapter, actual dispatch/readback, device loss, cancellation and currentness gates.
- [Frozen compatibility cohort](/private/tmp/chipwise-gpu-prototype-review-20261107-r1/cohort-manifest.json) and [independent acceptance](/private/tmp/chipwise-gpu-prototype-review-20261107-r1/independent-review.json): 121 Rust, 290 browser, ten cross-language cases and 30 prototype checks; zero failures/skips.

The observed maximum endpoint difference, about 0.00004671 mm, is a fixture
comparison result. It is not a machining accuracy guarantee or a general error
bound. No performance speedup was measured. CubeCL is evaluated separately in
[its own workspace](../cubecl-eval/EVALUATION.md), with its own toolchain,
generated shaders and receipts.
