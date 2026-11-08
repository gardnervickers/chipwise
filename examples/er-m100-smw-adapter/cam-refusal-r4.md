# Known ER-M100 CAM refusal on frozen R4

`target.step` passes native geometry readback and qualified Specify import as
part 0 with 54 faces. A separate isolated CAM generation attempt on the retained
R4 artifact returned `status="refused"`, **zero programs**, and ineligible export.
The first failure was:

```text
setup top: constructed region failed topology validation: component 0, boundary 1: ring 0 needs at least three points
```

The complete diagnostic, including the boundary-prefix coordinates, is preserved
in [cam-refusal-r4.json](cam-refusal-r4.json). The receipt also retains the
effective illustrative library snapshot and exact planning options:

```json
{"bottom_stock":7,"second_side":true,"margin":3,"top_stock":2,"rough_from":"top"}
```

This was target-only CAM with equivalent box-stock offsets. Neither `stock.step`
nor `fixtures.step` was adopted as an imported stock/fixture scene. No fixture
checks or Fusion comparison were established.

| Evidence identity | SHA-256 |
| --- | --- |
| Target STEP | `7a6df96fa393a16a3290d602af257c8f3cc66daf098196b4dc91a1893c1336ce` |
| Frozen R4 source cohort | `60bc49e6ae5eecb4e4d368982cf5636da70fc134cf75e3db6753bbaaee5286b0` |
| R4 CAM WASM | `561830b718b8e0492d8de03b75fcc5770e00be5145d812ecb7b5e77b61fbabd3` |
| Specify WASM | `30968f0100adb9ea97043a0d9fd29e48bc2d15666c0abe3980c903e6334a3eb8` |
| Specify JS | `1864bc4ae0fc7a95d48c17953e25877a851e9256dd07f1d28911e1e240319832` |
| Original generation-result JSON | `e899d6c82517db642296dc49c6329f15fdab8a0694fddb75d9eb24d9bdcef408` |

The retained source was
`/private/tmp/chipwise-tool-machine-candidate-20261107-r4/source/stepcam`, with
base commit `8b517f052b5b1188afd4f25f822bb5493ed3486c` plus reviewed overlays.
The actual R4 JavaScript/WASM files were loaded into an isolated Node process;
the user's browser, live Fusion and machine state were not changed.

This is a fixed regression reference for a future backend investigation. It
establishes one exact refused generation case and the separation between target
import and completed CAM. It does not identify the root cause, prescribe a fix,
or establish a result for any later R5/Offset candidate. All four STEP files and
their geometry hashes remain unchanged.
