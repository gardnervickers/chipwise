# Run 33 · Continue from the cut border

## Phase 1 decision

The stay-down bite trial cleared **0%, 36.2% and 0%** of the three targets. Each needed at least 50%. The experiment stops after Phase 1. The planner source stays at `9375e501`.

| Patch | Kernel-cleared target mm² | Trial cleared mm² | Coverage | Bites | Bite length p50 / max mm | Exact bite retrace mm |
| --- | --- | --- | --- | --- | --- | --- |
| Manifold L2 bridge 1 | 14.001 | 0.000 | 0.0% | 0 | — | 0.000 |
| Manifold L2 bridge 2 | 11.206 | 4.052 | 36.2% | 23 | 1.500 / 3.750 | 40.500 |
| Mold L11 pinch | 83.259 | 0.000 | 0.0% | 0 | — | 0.000 |

### Fixed scoring masks and default paths

The trial uses Run 27 kernel-cleared footprints intersected with the live residue at the default wavefront floor. The original Manifold footprints were 26.183 and 21.533 mm². B+A cleared part of those footprints, leaving the requested 14.001 and 11.206 mm². The Mold pinch remained 83.259 mm². The intersections are identical in the Run 27 B+A, Run 31 and independent Run 31 residue receipts. The frozen kernel cleared every cell in each live intersection. All masks use the evaluator's world-aligned R/64 grid at 0.09375 mm pitch. [Mask inputs and reconstruction](/private/tmp/s5-run33/inputs)

| Patch | Run 27 footprint mm² | Live target cells | Target and kernel-cleared mm² | Kernel strokes clearing target | Kernel target-removing p50 / p95 / max |
| --- | ---: | ---: | ---: | ---: | ---: |
| Manifold L2 bridge 1 | 26.183 | 1,593 | 14.001 | 27 | 26.500° / 45.000° / 49.500° |
| Manifold L2 bridge 2 | 21.533 | 1,275 | 11.206 | 26 | 28.000° / 46.500° / 50.082° |
| Mold L11 pinch | 83.259 | 9,473 | 83.259 | 90 | 29.000° / 45.500° / 49.980° |

The kernel angles come from the frozen Run 28d evaluator's refined engagement trace on the kernel's own chronological stock. The percentiles are length-weighted over stations where the sweep first clears a live target cell. This retains the exact Run 27 footprint geometry and scores the same residue the trial can remove. The wider Run 27 footprints had 43 and 47 contributing kernel strokes on Manifold. [Trace and reference method](/private/tmp/s5-run28/diag28d/kernel)

I rebuilt the source at `9375e501` from a commit archive in scratch and planned the Manifold prefix through L2 and the Mold prefix through L11. Both used the archived production model, the wavefront solver, one thread, and an unset inline-departure flag. All 15 after-path arrays, pass/lead/link tags, finish records, path exceptions and incoming transfers matched both Run 31 archives exactly. This checks the chronological prefix stock used by the offline trial. [Default prefix hashes](/private/tmp/s5-run33/inputs/default/parity.json)

## Scratch bite replay

Each patch starts independently at its frozen level's last floor pose, before the terminal retract, after replaying the scheduled stock through that floor. Stations are the emitted cut-pass and wall-run vertices whose centres lie within one stepover of the initial target at cutter radius. They are visited in emitted pass order. If the bounded stay-down search cannot certify a route to the next station, the trial retains its current pose. The search rechecks old floor links, uses exact same-floor retraces, tests up to 96 nearby bridges and considers up to four inflated-clear anchors per side. The nominal retrace proof checks the same full-height committed sweep and independent section clearance.

From each reachable station the bite starts along its committed cut heading. It tests R/8 steps with an R/16 retry, sampling straight, half-turn and full-turn headings within a minimum R/2 turning radius. The chosen chord has measured load closest to the aim among the legal progressing offers at that step size. A chord has to clear centre and protected geometry, the committed crossing guard, the chronological section load certificate and the scheduled 3D load certificate. It must advance the target or make positive engagement while closing the distance to it. Both load checks must pass. The next step uses the stock stamped by the previous one. The bite stops when no offered chord passes.

The termination minimum is four target cells. A normal bite below that minimum is replayed from its original stock under the 1.25× allowance. A bite is committed only after its full exact reverse also passes. This produces 60 reversed chords on Manifold bridge 2. Seven of its 23 bites use the allowance, recording 3.375 mm. Combined with the level's existing allowance, the finished stretches account for 0.516% of lateral cut length. [Scratch harness and receipts](/private/tmp/s5-run33/results)

### Engagement

Values are length-weighted p50 / p95 / max from the independent evaluator. Full rows include all cut stations of the contributing strokes. Target-removing columns include the stations whose sampled disc first clears target cells. The accepted bite trace matches all 461 removed cells under the independent sampled-disc replay.

| Patch | Bite full stroke | Kernel full stroke | Bite target-removing | Kernel target-removing |
| --- | --- | --- | --- | --- |
| Manifold L2 bridge 1 | — | 23.500° / 43.000° / 49.500° | — | 26.500° / 45.000° / 49.500° |
| Manifold L2 bridge 2 | 0.000° / 26.000° / 54.000° | 22.000° / 45.000° / 50.082° | 33.000° / 53.000° / 54.000° | 28.000° / 46.500° / 50.082° |
| Mold L11 pinch | — | 27.500° / 45.500° / 49.980° | — | 29.000° / 45.500° / 49.980° |

The accepted bites add zero independent wrong-side length and zero above-normal unrecorded length. The raw planar inflated-link counter increases from 81 to 113 on Manifold L2 bridge 2's scratch path. An independent true-radius raster replay finds zero occupied cells along its 60 bite retraces and 328 between-station chords. [True-radius replay](/private/tmp/s5-run33/views/manifold-2.load.tsv)

## Refusals

Each refused station is listed once with its final check. The other terminal conditions are a chord with no progress toward the patch, and a valid prefix that stops below the termination minimum.

| Patch | Stations | Load | Direction | Centre domain | Protected | Crossing | Route | No patch advance | Below minimum |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Manifold L2 bridge 1 | 351 | 0 | 0 | 62 | 0 | 75 | 145 | 69 | 0 |
| Manifold L2 bridge 2 | 503 | 1 | 11 | 194 | 0 | 170 | 15 | 83 | 6 |
| Mold L11 pinch | 1169 | 0 | 0 | 0 | 0 | 0 | 1169 | 0 | 0 |

At committed Manifold bridge 2 stations, 14 bites end at the centre-domain guard, five at the climb guard and four at the engagement ceiling. No station is rejected by the budget or reverse-certificate check.

### All chord offer refusals

These counts include rejected headings and shorter-step retries at stations reached by a certified route. The unscored local probes at unreachable stations are excluded.

| Patch | Load | Direction | Centre domain | Protected | Crossing | No patch advance |
| --- | --- | --- | --- | --- | --- | --- |
| Manifold L2 bridge 1 | 0 | 0 | 542 | 0 | 1040 | 2578 |
| Manifold L2 bridge 2 | 980 | 393 | 2979 | 0 | 3136 | 4184 |
| Mold L11 pinch | 0 | 0 | 0 | 0 | 0 | 0 |

### Route refusals

A local first-chord probe from each unreachable station separates lack of access from immediate cut failure. It has no effect on the scored stock. The access result refers to the finite tested route graph and frozen end pose.

| Patch | Endpoint centre / protected | No certified route | Router budget | Local first chord passes without route |
| --- | --- | --- | --- | --- |
| Manifold L2 bridge 1 | 30 | 115 | 0 | 30 |
| Manifold L2 bridge 2 | 13 | 2 | 0 | 0 |
| Mold L11 pinch | 17 | 1152 | 0 | 99 |

## Machinist views

- [Manifold L2 bridge 1](manifold-l2-bridge-1.png)
- [Manifold L2 bridge 2](manifold-l2-bridge-2.png)
- [Mold L11 pinch](mold-l11-pinch.png)

The scratch probe uses a single cutter-relative parameter set. Sample and floor identifiers occur in the input manifests. Planner and production files have an empty source diff.
