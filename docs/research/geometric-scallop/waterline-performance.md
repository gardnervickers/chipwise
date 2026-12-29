# Fine-mesh Waterline planning

[#627](https://github.com/gardnervickers/chipwise/issues/627) follows the latency observation in [Geometric scallop qualification](README.md). The fine cap comparison uses the same spherical STEP, 3 µm source mesh limit, 5 µm crest request, zero stock to leave, 6 mm ball, feeds, stock, machine and checked post. The job uses 0.1 mm finish tolerance and a 0.25 mm stock grid. The target selects a 0.0025 mm operation-local planning tolerance. Each trial starts a new Engine in a fresh process. The NixOS workstation used an AMD Ryzen 9 5950X, the Cargo quick profile and two Rayon workers. The baseline revision is `151cc511da3d4348572f6428092810ad0892b31b` (tree `e1ac1c759bfa60418b458e2c592df513d228df1f`).

## Method

Time to preview starts at `Engine::plan` and ends at the first linked-path callback that carries a path. Plan completion includes building stock and assembling the returned plan. Verification starts with `Engine::verify` and includes lowering, decoding and stock replay. The separate post time covers `Engine::evaluate_post`. Modeled machining seconds estimate the NC cycle duration. Peak RSS is for the probe process tree, with compilation excluded. Total executable time also includes the independent oracle and artifact writes.

The independent oracle uses the decoded NC at three chord and sampling resolutions. Two area-grid phases measure core and edge form separately. The finest profiles report valid length, bracketed length, wide brackets and all other unbracketed length. The crest statistics cover the bracketed intervals. The toolpath survey has its own sample and omission counts. Check released NC, decoded motion, the effective import mesh, findings, post holds and replay stock summary before attributing a finish result to a faster plan. The finish measurements come from simulated tool motion and analytic CAD.

The controls are a fixed-level cap with the same fine import, the ordinary default-mesh cap with the same target, the Waterline bank and saddle, a 4° indexed bank using a head-head post, and a planar top face interrupted by a blind bore. Fixed spacing also removes the operation-local tolerance selected by target mode. That recipe comparison includes both changes. The indexed bank tests path geometry and decoding with a tilted axis on the same analytic surface.

## Baseline

The first pinned run took 0.143 s to import and 397.135 s to deliver a linked path. Planning returned after 398.705 s. The operation reported 92.848 s for pattern generation, 179.630 s for clearance, 3.314 s for selection and 119.077 s for linking. The stock commit after preview took 1.562 s. The source manifest for this probe was `68405c5448d3487a2fc65fb2f42afc848d929f3fc58309d48efe1a15e4f56c1c`.

Verification took 63.671 s and the export decision took 20 ms. The run peaked at 503,740 KiB RSS and took 470.730 s with the oracle and archive. The imported mesh contained 50,724 triangles. The job released one program with 21,156 decoded moves, 51 cut passes, 283.565 modeled seconds, zero reported replay collisions and zero replay findings.

The decoded crest was 2.06 µm p95 and 2.94 µm maximum at the finest resolution. The measured profiles bracketed 383.03 of 418.93 mm. The linked-path survey counted three unbracketed attempts and covered all cutting runs. Across the two area-grid phases, the minimum signed core form deviation was −2.53 µm and the maximum was +29.06 µm. The rim retained 25.57–25.64 mm² above 50 µm excess, with a sampled maximum of 141.04 µm. The cut counts and length, app survey, replay result and all three independent measurement records matched the [earlier fine-cap finish](README.md#revised-waterline-scheduler-and-readout).

## Matched controls

Arrows show baseline and frozen candidate measurements. The cap controls change the recipe to fixed 0.065 mm levels or use the default import mesh. The finer target cap is reported separately.

| Recipe | Preview (s) | Plan (s) | Verify (s) | Peak RSS (MiB) | Decoded crest max (µm) | Bracketed / valid profile (mm) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fine cap, fixed levels | 122.666 → 39.579 | 123.670 → 40.584 | 19.035 → 11.305 | 390 → 385 | 19.68 | 335.46 / 380.53 |
| Default-mesh target cap | 33.831 → 14.460 | 35.756 → 16.398 | 8.617 → 6.990 | 435 → 419 | 6.97 | 374.86 / 421.24 |
| Fine target bank | 1.158 → 1.017 | 2.244 → 2.109 | 0.467 → 0.470 | 226 → 229 | 2.44 | 119.12 / 123.55 |
| Fine target saddle | 18.965 → 6.916 | 21.841 → 9.802 | 2.396 → 1.694 | 375 → 375 | 4.64 | 135.43 / 172.85 |
| Fine target bank indexed at 4° | 1.717 → 1.152 | 2.906 → 2.341 | 0.424 → 0.404 | 223 → 224 | — | — |
| Fine target interrupted bore | 1.128 → 0.838 | 2.129 → 1.828 | 0.304 → 0.216 | 151 → 152 | 2.50 | 590.74 / 596.11 |

Each pair released one byte-identical program. The decoded moves, import mesh and all non-timing outcome fields also matched, including replay and all available independent finish and form measurements. Both cap controls exceeded 5 µm peak crest. The indexed oracle refused at the same line in both builds because it requires the entire tilted ball equator to clear the blank. The interrupted bore completed all three measurement resolutions and covered 1,109.12 mm² of core area in both grid phases.

## Diagnostic profile

A separate instrumented run on the baseline took 406.017 s to plan the fine target. Its timed work included 53.10 s in per-height slicing, 45.44 s in contact location, 180.07 s in clearance, 118.85 s in linking and 0.205 s in the crest survey. The fixed-level recipe with the same mesh took 124.505 s in the instrumented run. Its pipeline spent 22.71 s in the pattern, 22.77 s in clearance and 72.41 s linking. The fine target performed 740,069 sweep evaluations versus 99,716 for fixed levels. The coarse target took 37.259 s and performed 685,054 sweep evaluations. These timings were collected separately from the comparison runs.

A diagnostic fine-cap retry with the first optimization pilot measured 75 ms for the machine-lowering call and 41.622 s for the surrounding replay posting stage. Fixture and machine clearance took 4.047 s and stock replay took 2.284 s in overlapping tasks. Full verification took 45.727 s. The paired probe measures verification as one interval and times the checked export decision separately.

## Candidate

The candidate adds a distance bound to the BVH candidate search for supported ball tools. The rounded bounds enclose the nose or the swept tool profile. Short transverse contact casts can share an ordered candidate list between start and moving queries. Retained triangles still go through the existing contact solvers. Waterline's planar chart also polls the plan cancellation flag around fibre queries and during refinement.

In the diagnostic pilot, the number of fibre casts was 171,510 in both builds. Across those queries the count of gathered triangle candidates fell from 882.2 million to 66.8 million and narrow-phase triangle tests from 266.7 million to 35.0 million. Profiled fine-target slicing fell from 53.10 s to 6.65 s, directional contact from 45.44 s to 3.09 s, clearance from 180.07 s to 46.02 s, and linking from 118.85 s to 22.25 s.

## Paired cap results

The frozen candidate used verified source manifest `5857b33fdaf818a6f548bb3c071282fc52eb8cb818b5fb88efaf308fa8c10459`. Across both paired comparisons, the imported mesh, released program, decoded move records and all non-timing outcome fields matched exactly. Run order was A1, B1, B2, A2. The mean plan times were 398.63 s and 83.06 s, a 79% reduction. Mean time to the linked preview fell from 397.05 s to 81.48 s. The candidate used about 1 MiB more peak RSS. The NC digest was `c6efaee23af3e37590710147c614cac400d1019b4b318048297fb78d0ba433b9`.

| Run | Linked preview (s) | Plan (s) | Verify (s) | Export (ms) | Probe total (s) | Peak RSS (KiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A1 baseline | 397.135 | 398.705 | 63.671 | 20.2 | 470.730 | 503,740 |
| B1 frozen candidate | 81.521 | 83.102 | 42.808 | 20.0 | 134.273 | 505,216 |
| B2 frozen candidate | 81.440 | 83.020 | 42.682 | 19.8 | 134.039 | 504,328 |
| A2 baseline | 396.964 | 398.556 | 63.547 | 20.2 | 470.440 | 504,076 |

In B1, pattern, clearance and linking took 9.963, 44.479 and 21.456 s, respectively. The corresponding A1 times were 92.848, 179.630 and 119.077 s. The fine cap was repeated twice per build. Each other recipe was timed once per build on the same shared workstation.

## Cancellation

The frozen candidate returned a typed cancellation in 5.0 ms when stopped 220 ms after the operation-start callback during slicing. A stop at 16 s during clearance returned in 6.6 ms. Neither canceled request produced a linked preview. The baseline diagnostic stop at 500 ms returned after 2.874 s. A pilot at the same 500 ms stop returned after 13.2 ms. Retrying on that pilot produced the same linked-path digest as an independently planned run.

## Reproduce

Use the [workstation slot](../../integration.md#run-from-the-mac) from a private checkout. Copy the existing probe and apply the [observer patch](waterline-observers.patch). The patch adds request-local progress and preview callbacks, timers, and archives after the independent measurement. Both builds use the original machining recipe.

```sh
mkdir -p crates/chipwise/examples/geometric_scallop_probe
cp docs/research/geometric-scallop/probe.rs crates/chipwise/examples/geometric_scallop_probe.rs
cp docs/research/geometric-scallop/chord.rs crates/chipwise/examples/geometric_scallop_probe/chord.rs
patch -p1 < docs/research/geometric-scallop/waterline-observers.patch
python3 scripts/workstation.py --timeout 1450 \
  --add docs/research/geometric-scallop/waterline-run.py \
  --add crates/chipwise/examples/geometric_scallop_probe.rs \
  --add crates/chipwise/examples/geometric_scallop_probe/chord.rs \
  -- python docs/research/geometric-scallop/waterline-run.py \
  baseline-cap-a target waterline-cap 0.003 0
```

Run with a unique label. For the controls, use `manual waterline-cap 0.003 0`, `target waterline-cap default 0`, `target waterline-bank 0.003 0`, `target waterline-rotated-saddle 0.003 0.0149`, `target waterline-indexed 0.003 0`, and `target waterline-bore 0.003 0`. The runner writes under `~/.local/state/chipwise/waterline-627/<label>` on the workstation. Save the runner output and archive together for the verified source manifest and raw timings. The mesh override is applied explicitly at STEP import. The archived job describes the job passed to the engine, with the requested import limit in the invocation data and actual facets in `import-mesh.json`. Use [the comparison script](waterline-compare.py) on copied archives to inspect digests and compare outcomes. For the indexed replay comparison use `--allow-measurement-error` to retain the oracle’s refusal alongside the NC and decoded motion.
