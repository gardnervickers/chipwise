# Published backend gate

This bounded bridge preserves the published page's one-shot interface. It does not integrate the accepted durable-project runtime, automatic Chipwise cutting data, fixture verification, an independent finished-target report, or the GPU stock prototype.

## Worker interface

Open: `{id,name,bytes,overrides,plan}`. Replan: `{id,source:{sha256,part},overrides,plan}`. `sha256` is the lowercase 64-digit hash of the original STEP bytes; `part` is the native selected part number. Replans without the matching token refuse before CAM. A new load revokes the previous extraction immediately; a failed load leaves no part to replan. Older queued loads cannot restore a superseded source.

Successful extraction/planning returns `{id,data:{name,notice,source,analysis,mesh,tools,machine,toolLibrary,ms,plan,programs,log,post_error,status,operationOutcomes,operationSettings,export}}`. Fatal extraction/options errors return `{id,error:string}`. An extraction may remain qualified after a planning error; the caller must continue to block exports until a fresh current result succeeds.

`operationOutcomes` contains every requested plan operation, under the original `setup-N-kind` identity, with `{id,setup,kind,status,reason}`. Statuses are `generated`, `uncertain`, `refused`, or `blocked`. Recognized features intentionally absent from the chosen plan remain `plan.skipped`; they are not required operations. Preparation omissions, unsupported/invalid explicit overrides, source mismatches and posting refusals do not authorize automatic fallback or removal/retry. Any requested refusal returns `programs:[]`, `status:"refused"`, non-null `post_error`, and `export.eligible:false`.

`operationSettings` is an editor-facing request projection, under the same operation IDs. It includes effective built defaults when preparation succeeds and overlays exact authored values, including rejected ones. After early preparation refusal, only identity/kind and authored values may be available. It is not evidence of emitted cutting data. Successful `programs[].settings` records the actual posted settings. The UI must retain requested values and permit correction/reset; it must not delete them because a refused result has no program.

`export` is `{eligible,blockedReasons,limitations}`. Eligibility means complete current requested generation under the qualified source and existing required native motion/stock checks. Actual unresolved native stock-contact checks block; omitted optional fixture/material/controller checks are truthful limitations. It is not a physical-safety certificate. The UI also owns pending/error/source-currentness gating and must never export an older displayed model during or after a failed request.

## Native units and dependency pins

Build packaging requires the exact independently qualified Specify pair: WASM `30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8`, JS `1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832`. The same-load native `uniform-file-units-v1` report must resolve mm/radians and match source hash, selected part and analysis/mesh bindings before CAM. There is no JS STEP parsing or rescaling. Missing, derived and competing/mixed physical units refuse natively. The preserved native builder and patches live under `scripts/` and `patches/`; its Rust 1.91.1/toolchain checks remain unchanged. Source/toolchain pins do not claim independently reproduced bytes.

Camlib remains `d05c0df8d74d6b766e1460da4c70010005e676f8`, archive SHA `56888877d54f1b1f687770e173808715d3a05f4299c7f6a52052efa983633922`. `upstream-sources.json` pins the wasm32 patch and accepted stock-domain correction. The verifier preserves and refuses unexpected vendor trees; `CHIPWISE_CAMLIB_ARCHIVE` may supply an existing checksum-verified archive, otherwise Robo-Gardner fetches it. No Git credentials enter model context.

## Build and focused checks

Use a Nix shell providing Rust 1.91.1, the wasm32 target, wasm-pack and Python/Node. The existing reference checkout's shell was used for these focused checks; this bridge does not change the published repository's flake.

```
SPECIFY_ARTIFACT=/absolute/qualified/artifact nix develop /absolute/build-shell -c sh stepcam/demo/build.sh
SPECIFY_ARTIFACT=/absolute/qualified/artifact nix develop /absolute/build-shell -c node --test stepcam/tests/worker-runtime.test.mjs
nix develop /absolute/build-shell -c cargo test --manifest-path stepcam/rust/Cargo.toml --locked --test published_gate --test overrides
nix develop /absolute/build-shell -c node stepcam/scripts/check-published-backend.mjs /absolute/site /absolute/receipt.json
```

`CHIPWISE_SITE_DIR` selects a fresh output directory; existing outputs are never overwritten. Packaging verifies the qualified pair and produces an output hash manifest. The focused actual-WASM proof checks baseline completeness and exact posted operation identities, rejected excessive feed, invalid tool, negative feed, missing required tools, and discarding a successful first setup when a later setup refuses. The worker probes use actual qualified native extraction for mm/cm equivalence, missing/derived/mixed refusals, failed-load revocation, hash/part mismatches, inconsistent bindings, unqualified artifacts and superseded asynchronous loads. Frozen input fixtures remain examples, not live machine configuration.

## Browser tool and machine profiles

The additive profile boundary is specified in [PROFILE_CONTRACT.md](PROFILE_CONTRACT.md). An explicit versioned profile snapshot replaces ambient example tools for that request and is echoed by identity. Per-setup native libraries/machines, actual feed/RPM/capability limits, T/H mapping and the optional conservative nominal tool-tip span constraint are supported; missing references remain unresolved. Existing native unit/source admission and complete requested-operation accounting remain required. Profile controls do not establish measured tool-table values, absolute machine reach or physical machining acceptance.
