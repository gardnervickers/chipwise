# S5 run 19g

**STOP.** Bracket production camcheck and all 151 independent travel replays passed. The final acceptance gate still fails on Bracket crossings and tiny moves, n tiny moves and dump engagement, and p reachable residue.

## Bracket gate

Production camcheck passed on the final candidate. The independent replay found zero uncleared travel, protected overlap or illegal centre chords on all seven levels. The L0–L2 residual masks lie inside the frozen fillet footprint and are smaller than the corresponding kernel masks of 17.262, 14.959 and 13.975 mm².

Each cell reads run 19e → run 19f selective candidate → run 19g. The independent travel gate also found three uncleared chords in run 19e and six in the run 19f Bracket candidate, even though both passed production camcheck.

| Level | Reachable residue (mm²) | Outside fillet (mm²) | Uncleared travel | Same-family crossings | Unexcepted tiny moves | Posted cutting (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| L0 | 18.879 → 20.654 → 8.771 | 0 → 0.009 → 0 | 1 → 1 → 0 | 49 → 15 → 9 | 44 → 10 → 30 | 350.525 → 205.127 → 224.951 |
| L1 | 18.879 → 20.654 → 8.771 | 0 → 0.009 → 0 | 1 → 1 → 0 | 29 → 13 → 8 | 46 → 12 → 33 | 377.842 → 213.384 → 245.935 |
| L2 | 20.628 → 20.628 → 8.771 | 0 → 0 → 0 | 1 → 1 → 0 | 18 → 18 → 18 | 15 → 15 → 33 | 84.387 → 84.387 → 88.525 |
| L3 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 3 → 1 → 1 | 8 → 6 → 4 | 92.143 → 78.016 → 78.524 |
| L4 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 3 → 0 | 2 → 1 → 1 | 4 → 16 → 5 | 86.577 → 77.590 → 85.186 |
| L5 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 10 → 1 → 1 | 8 → 12 → 3 | 109.479 → 78.117 → 79.818 |
| L6 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 36.518 → 36.518 → 36.518 |
| Total | 58.386 → 61.936 → 26.313 | 0 → 0.018 → 0 | 3 → 6 → 0 | 111 → 49 → 38 | 125 → 71 → 108 | 1,137.470 → 773.139 → 839.457 |

The L2 crossing replay found eight distinct later lead chords across nine pairs that meet the independent section's clearance margin. The posted trim also requires a physical-stock clearance certificate. Those pairs remain in the posted candidate. [Bracket gate receipts](bracket.csv)

## Coupon gates

The strict run 19e coupon gate includes absolute motion limits, family crossings, unexcepted tiny moves, residue and twin comparisons. The d closure check also uses the run 25 criteria and the historical run 19d residue masks. It passed 8/8, and every historical patch has a largest connected remnant of 0.018 mm² or less against the 1 mm² criterion. The strict shape gate still reports tiny moves on d. Coupons d, e, f, o and r are included in the matrix as observations. [d patch audit](d-patches.csv)

Coupon b returned to 7/8 and has zero unexcepted tiny moves. Coupons l and n have zero reachable residue and zero same-family crossings on all variants. Coupon n still has 17 unexcepted tiny moves against 9 in run 19e. Its dump cuts 0.152149 mm over the unrecorded normal limit. The other seven n variants have zero unrecorded over-normal distance. The dump's remaining defects are visible in the [machinist view](n-dump.png).

All 144 final variants planned and replayed. Both independent travel checks were zero on all 144. The historical 19f matrix includes the original seven coupons and supplemental d/e captures. A dash indicates a missing historical receipt. The dagger marks Mac-owned coupons. Each cell reads 19e → 19f candidate → 19g. [Per-variant gates](coupons.csv) · [Coupon aggregates](coupon-comparison.csv)

| Coupon | Passing variants | Uncleared travel | Same-family crossings | Unexcepted tiny moves | Max residue (mm²) |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band | 8/8 → 8/8 → 8/8 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 0.0 → 0.0 → 0.0 |
| b-convex-band | 7/8 → 5/8 → 7/8 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 1 → 0 | 0.0 → 0.0 → 0.0 |
| c-round-pocket | 8/8 → 8/8 → 8/8 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 0.0 → 0.0 → 0.0 |
| d-off-centre-rectangle † | 0/8 → 0/8 → 0/8 | 0 → 0 → 0 | 0 → 0 → 0 | 625 → 625 → 667 | 35.367 → 35.367 → 1.863 |
| e-one-boss † | 0/8 → 0/6 → 0/8 | 0 → 0 → 0 | 0 → 0 → 0 | 622 → 464 → 2064 | 822.516 → 794.109 → 159.521 |
| f-two-bosses † | 0/8 → — → 0/8 | 0 → — → 0 | 11 → — → 0 | 1123 → — → 1217 | 83.689 → — → 34.014 |
| g-narrow-channel | 0/8 → — → 0/8 | 0 → — → 0 | 0 → — → 0 | 24 → — → 24 | 56.531 → — → 56.531 |
| h-bottleneck | 0/8 → — → 0/8 | 0 → — → 0 | 0 → — → 0 | 1077 → — → 1182 | 878.335 → — → 852.021 |
| i-funnel | 0/8 → — → 0/8 | 0 → — → 0 | 0 → — → 0 | 609 → — → 677 | 184.86 → — → 173.61 |
| j-reserved-bore | 0/8 → — → 0/8 | 0 → — → 0 | 0 → — → 0 | 774 → — → 1001 | 195.17 → — → 165.542 |
| k-one-pass-skin | 6/8 → 6/8 → 6/8 | 0 → 0 → 0 | 0 → 0 → 0 | 1 → 0 → 0 | 0.0 → 0.0 → 0.0 |
| l-asymmetric-skin | 0/8 → 0/8 → 0/8 | 3 → 11 → 0 | 24 → 0 → 0 | 0 → 0 → 0 | 0.0 → 0.07 → 0.0 |
| m-tool-diameter | 8/8 → — → 8/8 | 0 → — → 0 | 0 → — → 0 | 0 → — → 0 | 641.25 → — → 641.25 |
| n-short-side-band | 0/8 → 0/8 → 0/8 | 0 → 0 → 0 | 25 → 8 → 0 | 9 → 17 → 17 | 0.0 → 0.0 → 0.0 |
| o-boss-bridge † | 0/8 → — → 0/8 | 0 → — → 0 | 0 → — → 0 | 1666 → — → 2056 | 223.031 → — → 170.692 |
| p-island-funnel | 0/8 → — → 0/8 | 0 → — → 0 | 1062 → — → 514 | 467 → — → 401 | 372.524 → — → 377.517 |
| q-exterior-thin-skin | 7/8 → 7/8 → 7/8 | 0 → 0 → 0 | 0 → 0 → 0 | 0 → 0 → 0 | 0.0 → 0.0 → 0.0 |
| r-boss-wall-corner † | 0/8 → — → 0/8 | 0 → — → 0 | 0 → — → 0 | 568 → — → 689 | 86.344 → — → 70.233 |

On p, same-family crossings fell from 1,062 to 514 and unexcepted tiny moves from 467 to 401. Reachable residue rose on six variants, including base 342.914 → 373.518 mm². The maximum normalized reachable residue rose from 372.524 to 377.517 mm².

All eight j variants returned. Planning took 95.7–280.1 s in the parallel run, compared with 4.6–6.2 s in the 19e replay. Each final j receipt has zero Poisson solves. These wall times describe the replay environment and include contention with other variants.

## Wall recovery and chronological stock

The merge `8ea3d99d` combined selective early wall recovery with the closed-region changes and the shared wedge hook. The first merged Bracket replay had zero uncleared travel but the posted schedule omitted 60 L1 cut chords, all at the left fillet. The first rejected chord measured 57.0° against a 56.966° finishing ceiling in both the scheduled stock and section checks. Later failures followed because the earlier cuts had not cleared their planned stock.

`3abb5f4d` checks each split-wall approach against the emitted cut history before accepting it. A refused arrival returns to the approach search. The replay stamps earlier cuts and entry motions and leaves the stock untouched by travel. In posted planning it checks access against the incoming stock carried from prior levels and checks climb and engagement in the posted section chart. The production linker independently certifies the assembled path. Bracket L0–L2 use the same wedge recovery.

The early split body must contain at least three tool diameters of contiguous removal at the normal limit. The cutter capsule one stepover from the wall must be clear along the eligible stretch. Finishing uses the existing allowance. Field-level trials and wall legality use the pre-existing level selection and declared tolerance band.

The merged coupon replay exposed four uncleared links on p wall-plus. In the intermediate wall-travel test, the independent gate cleared all four and coverage held at 348.012 mm² on the section replay. The full candidate's exact reach result is in the coupon table. On l dump, the final total residue mask matches 19e cell for cell and the four cells that remain are outside the reachable-residue gate.

Open-front trimming needs clearance from both the stock that governs the path and the independent section raster. For posted motion the linker checks the chronological physical stock at the chord. For isolated sections the planned cutter capsule must also clear the live planning raster. Where a loaded approach crosses an earlier front, another certified approach may replace it only if the entire original front's raster coverage is preserved. This removed n's loaded crossings. The remaining n wall-plus crossing was on a 0.01465 mm zero-removal approach chord and cleared as a link.

## Experiments left out

- Deferring short direct wall runs everywhere restored neither n's tiny-move count nor Bracket's shape. It raised n to 80 tiny moves and 43 crossings across the eight variants.
- Extending an early wall run on the exact same contour after stamping its prefix did not improve n under the one-stepover and normal-limit rules. An exact same-wall handoff saved one dump tiny move while raising unrecorded over-normal distance to 0.228 mm.
- Deferring an early run when it would leave a short contiguous wall remnant reduced n dump from three tiny moves to one and cleared its over-normal distance. It introduced two same-family crossings. Both later chords removed zero cells but failed the inflated travel clearance check.
- Applying a physical-stock engagement replay to every candidate wall chord reached the 380-second Bracket planning budget. The bounded candidate uses the shared scheduled-section check during the approach search and the final production gate on the resulting motion.

## Cutting distance below half aim

Each pass-type column is a share of the level's total lateral cutting distance. The five columns sum to the final column up to rounding. Lead takes precedence in the traced approach and exit geometry and in the emitted lead tags. The denominator counts lateral cut passes. Instrumented section replays used the same engagement samples and matched final path geometry and annotations.

The receipt includes Bracket L0–L6 and all eight variants of all 18 coupons. It gives both the below-half share within each pass type and the pass type's contribution to the case's total cutting distance below half aim. [Below-half-aim receipt](below-half-aim.csv)

| Level | Spiral continuation | Interior ring | Open front | Wall run | Lead | All cutting |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| L0 | 16.71% | 8.80% | 3.20% | 3.92% | 5.77% | 38.40% |
| L1 | 15.60% | 8.27% | 8.81% | 2.21% | 5.43% | 40.32% |
| L2 | 0.00% | 0.00% | 3.54% | 2.87% | 14.57% | 20.98% |
| L3 | 0.00% | 21.31% | 16.22% | 2.34% | 1.99% | 41.86% |
| L4 | 0.00% | 20.81% | 15.98% | 4.09% | 1.59% | 42.47% |
| L5 | 0.00% | 27.11% | 21.09% | 20.10% | 4.62% | 72.92% |
| L6 | 0.00% | 2.59% | 0.00% | 0.92% | 0.53% | 4.04% |

## Reproduction

The frozen Bracket inputs are `target/s5/bracket`. Coupon variants use `cam/spikes/s5-front/run16.py coupon-twins --fronts wavefront` and the 18 fixtures under `cam/spikes/s5-front/coupons/run16/`. Bracket replay uses the run 15d posted model and the run 19e frozen wedge footprint. The focused wavefront suite passed two tests. The pre-existing test that also requires Manifold remains ignored.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo build \
  --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml

nix develop ~/src/github.com/gardnervickers/chipwise -c bash -c '
  set -euo pipefail
  spike=cam/spikes/s5-front
  s5="$PWD/$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-run19g-replay.XXXXXX)
  S5_POST_MODEL="$PWD/cam/design/multiaxis/s5/iter4/run15d/bracket/after-camcheck.json" \
    timeout 380 "$s5" plan target/s5/bracket "$out/bracket" --fronts wavefront
  S5_SAMPLE=bracket S5_AFTER_DIR="$out/bracket" timeout 420 cargo test \
    --release --offline -j 8 -p chipwise-cam --lib s5_after_camcheck -- --ignored --nocapture
  timeout 240 "$s5" compare target/s5/bracket "$out/bracket" \
    --levels 0,1,2,3,4,5,6 --residue-data
  python3 "$spike/run16.py" coupon-twins --fronts wavefront --bin "$s5" --out "$out/coupons"
'
```
