# S5 run 18w wavefront proof

## Run 19b declared wall tolerance

The existing production schedules pass with identical motion. The first coupon stop is b dump with 1.437 mm of unrecorded over-normal engagement. [Run 19b report and evidence](run19b/report.md)

## Run 19w stop under the exact wall rule

The first failed gate is protected-stock geometry on **a-straight-band, −1 µm**. All eight variants clear the reachable band with three interior fronts and one exact wall run. The independent replay flags 44 protected-stock chords on the −1 µm twin. Its first witness is at (56.04348, 1.00100) mm. The protected edge is at Y 7 mm, so the cutter intrudes by 1.000002 µm, within the specified 1.2 µm dump band for R = 6 mm. The planner admits that chord under the dump band. The file limits preserve the independent replay, whose protected-stock threshold remains 1 µm. The pass histogram matches across the twins, normalized cut length differs by at most 0.25 mm and the paths match within 0.324 mm against the 1.5 mm field pitch. All eight have zero same-family crossings and zero unexcepted tiny moves.

![The −1 µm straight-band twin, with three interior fronts and the fourth pass on the dumped wall.](run19w-one-wall-a-wall-minus.png)

The candidate removes domain reconciliation, wall displacement and the wall-strip sampling guards. It clips field contours to a 1% stepover inset and checks separation from the wall after smoothing and blending. Wall geometry comes from the dump, with straight chords split where needed to clip or certify them. Chord replay sets how far the cutter may advance on the live strip. A wall prefix can enter along its own cleared approach, then roll off or retrace after the outgoing sweep certifies the return. The mode-specific hook in `plan/front.rs` and `plan/field.rs` uses the dump tolerance in the existing geometric chord check. The link and engagement checks, independent evaluator and posted replay are shared. The wall-only loop still requires at least four newly removed stock cells per pass.

### Eight-variant matrix

All 56 plans and tagged replays returned. The later rows diagnose the specified wall-rule matrix after the first failed gate. The absolute residue limit is the larger of 1 mm² or 0.5% of independently reachable stock. Doubled fixtures are normalized. The production-dump variants of l, n and q also change pass-family counts and exceed the 3% cut-length and 1 mm² residue twin limits.

| Coupon | Reachable residue, mm² | Same-family crossings | Independent gate failures | Plan s | Solves per plan / mean ms |
| --- | ---: | ---: | --- | ---: | ---: |
| a straight band | 0 in all eight | 0 | −1 µm protected stock, 44 chords | 0.45–0.58 | 3 / 0.038–0.059 |
| b convex band | 0 in all eight | 0 | −1 µm and dump protected stock, 642 and 372 chords. Dump has 1.437 mm above the normal ceiling without an allowance record | 1.46–2.01 | 10 / 0.132–0.180 |
| c round pocket | 0 in all eight | 0 | −1 µm and dump protected stock, 131 and 197 chords. All eight retain the continuous spiral and final wall lap | 0.29–0.32 | 5 / 0.194–0.255 |
| l asymmetric skin | 0, dump 20.707 vs 2.262 limit | 3, dump 59 | All seven other variants exceed engagement and crossing limits. −1 µm also fails protected-stock geometry. Dump has 26 unexcepted tiny moves | 1.60–2.28 | 10–77 / 0.004–0.028 |
| n short-side band | 0, dump 142.304 vs 7.643 limit | 3, dump 22 | All eight have crossings and tiny moves. Base, rotate, shift, mirror, double and −1 µm also fail protected-stock geometry | 4.90–6.56 | 8–34 / 0.043–0.234 |
| q exterior thin skin | 0, dump 38.259 vs 1.392 limit | 0, dump 64 | −1 µm has 281 protected-stock chords. Dump has 68 unexcepted tiny moves. Each other variant emits one wall run | 0.06–2.00 | 0–130 / 0.004 when solved |
| k one-pass skin | 0 in all eight | 0 | Mirror has three uncleared travel chords. −1 µm and dump have 654 and 355 protected-stock chords | 0.07–0.09 | 0 |

The production-dump coverage failures also occur with the planner's wider tolerance. The dumped chords have protected-stock shortfall witnesses of 1.243 µm on l, 1.322 µm on n and 1.298 µm on q. Those positions are outside 1.2 µm before smoothing or posting. Clipping at inadmissible chords fragments the wall. Traces show the resulting open runs often start in stock, with no swept-clear station on the surviving wall. The field continues and leaves the measured strips. Coupon k's dump stays within the band. The chart now supplies a geometric lattice axis when principal moments tie and there is no operation pose, so k finds and cuts one complete wall lap in each variant with zero Poisson solves.

![The q production dump. Wall fragments have no cleared approach and 50 short field passes leave 38.259 mm² reachable.](run19w-one-wall-q-dump.png)

### Bracket L0–L6

The production `s5_after_camcheck` test passed all seven levels. It reported zero wrong-direction moves, fed-link stock contacts, rapid-stock collisions and cut or entry omissions. L6 posted all 739 reconstructed cut moves. The independent planar checks still report protected-stock chords and uncleared travel. Posted cutting took 1,124.119 s, including 25.052 s of air cutting, against 663.094 s on the prior wavefront and 376.201 s on the patched planner. Total posted cycle was 1,239.950 s. Same-family crossings and tiny moves remain above zero on every level.

| Level | Kernel residue, mm² | Wavefront residue, mm² | Crossings | Tiny moves | Planar fed air | Plan s | Solves / mean ms | Planar protected / uncleared chords |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L0 | 17.262 | 91.195 | 49 | 42 | 3.7% | 36.22 | 73 / 0.208 | 0 / 0 |
| L1 | 14.959 | 87.478 | 29 | 44 | 3.9% | 32.09 | 61 / 0.279 | 0 / 1 |
| L2 | 13.975 | 22.729 | 18 | 13 | 5.4% | 3.40 | 21 / 0.146 | 40 / 0 |
| L3 | 0.000 | 115.796 | 15 | 29 | 7.8% | 4.70 | 36 / 0.059 | 0 / 3 |
| L4 | 0.000 | 0.000 | 2 | 4 | 1.5% | 5.61 | 8 / 0.153 | 327 / 0 |
| L5 | 0.000 | 0.000 | 10 | 8 | 92.8% | 11.74 | 14 / 0.102 | 320 / 0 |
| L6 | 0.000 | 147.120 | 52 | 52 | 24.9% | 3.77 | 51 / 0.009 | 0 / 3 |

The left fillet accounts for 24.548, 24.662 and 22.729 mm² on L0–L2. The right-end notch reopens on L0 and L1 at 10.459 mm² each. It remains clear on L2. In the isolated L2 trace the climb advance along the left wall stops at the finishing engagement ceiling. The run fails to find an allowable continuation and return that reaches the kernel's depth into the wedge. No wall dead-end retrace committed in the final Bracket schedule. The last L2 field trial at the surviving tip repeats on unchanged component membership and records a gap near (4.078, 41.766) mm. The loaded kernel centre reaches X −1.612 mm at 46.5°. The candidate reaches X −2.640 mm on the same fillet. The maximum component lineage used 23 visits on the full schedule. [Previous posted-motion and fillet checkpoint](#run-19w-stop-at-the-bracket-left-fillet)

![Bracket L2 kernel and candidate at the left fillet. Orange marks the reachable residue.](run19w-one-wall-bracket-left-fillet.png)

### Reproduction

Use the frozen dumps and the run 15d posted model inside the Nix development shell. The focused spike planner suite passed 35 tests with the existing frozen Bracket/Manifold combined test ignored. The full Bracket schedule was checked independently above.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  cargo build --release --offline -j 8 --manifest-path "$spike/Cargo.toml"
  cargo test --release --offline -j 8 --manifest-path "$spike/Cargo.toml" plan::
  s5="$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-one-wall.XXXXXX)
  unset S5_POST_MODEL
  for coupon in a-straight-band b-convex-band c-round-pocket l-asymmetric-skin \
                n-short-side-band q-exterior-thin-skin k-one-pass-skin; do
    source="$spike/coupons/run16/$coupon"
    "$s5" coupons twins "$source" "$out/$coupon/input"
    for variant in base rotate shift mirror double wall-plus wall-minus dump; do
      fixture="$source"
      if [[ "$variant" != base ]]; then fixture="$out/$coupon/input/$variant"; fi
      case_out="$out/$coupon/$variant"
      "$s5" plan "$fixture" "$case_out" --fronts wavefront
      "$s5" compare "$fixture" "$case_out" --levels 0 --residue-data
      "$s5" coupons reach "$fixture" "$case_out"
    done
  done
  model="$PWD/cam/design/multiaxis/s5/iter4/run15d/bracket/after-camcheck.json"
  S5_POST_MODEL="$model" "$s5" plan target/s5/bracket "$out/bracket" --fronts wavefront
  S5_POST_MODEL="$model" "$s5" compare target/s5/bracket "$out/bracket" \
    --levels 0,1,2,3,4,5,6 --residue-data
  S5_SAMPLE=bracket S5_AFTER_DIR="$out/bracket" cargo test --release --offline -j 8 \
    -p chipwise-cam --lib s5_after_camcheck -- --ignored --nocapture
  printf "%s\n" "$out"
'
```

## Run 19w stop at the Bracket left fillet

The posted-motion gate passed. The next gate stopped at the left fillet on Bracket L0–L2. The comparison below uses the full frozen Bracket schedule and the independent replay. L2 isolates the fillet with 23.994 mm² reachable near (3.984, 42.047). The right-end notch stays clear on all three levels.

| Level | Kernel reachable residue, mm² | Wavefront reachable residue, mm² | Wavefront plan, s |
| --- | ---: | ---: | ---: |
| L0 | 17.262 | 24.662 | 13.25 |
| L1 | 14.959 | 24.653 | 13.93 |
| L2 | 13.975 | 23.994 | 3.62 |

![Bracket L2 zoom at the left fillet. The kernel's loaded centre path reaches farther into the same legal wedge and leaves a thinner strip of reachable stock.](run19w-bracket-l2-left-fillet-stop.png)

At L2 one of the lowest refused front endpoints lies on the dumped legal boundary and sits about 0.905 µm inside the exact protected-stock radius. That shortfall is within the specified dump tolerance. The two supplied chords near the tip also fall inside the tolerance. Global padded clipping supplies legal geometry but the tight wedge amplifies the normal wall correction. It reopens the right notch and still leaves approximately 22.2 mm² at the left. A full finishing wall lap exceeds the engagement ceiling on the lower shoulder after clipping.

Trying short locally thin spans and retrying supported spans after full-lap engagement failure brought the right end back to zero in the scratch L2 run. The left retained 22.737 mm². The upper flank had no swept-clear approach. The central span intercepted material on the left at (−2.217, 41.483), with the reported centre about 0.577 mm clear of both geometric limits. The lower flank exceeded the normal engagement ceiling. Allowing otherwise certified wall spans to end with a lift produced the same motion. A finer-field retry confined to failed live tips added a 1.294 mm shoulder move and left the measured left residue unchanged.

The kernel reaches X −1.612 mm near Y 42.218 mm at 46.5° measured engagement. That centre is about 0.476 mm inside the dumped legal domain. The retained wavefront reaches X −2.713 mm during loaded cutting in the fillet. The difference shows that legal room remains for a path that approaches and advances the local stock bank. The tested wall and field candidates did not produce that path within the existing climb, clearance and engagement checks.

The scratch local wall repairs also exposed a separate coverage issue on coupon n. Guarding only neighborhoods with boundary disagreement still changed the earlier Bracket cuts enough to reopen the right notch. Trying corrected walls after a failed field component preserved the notch but missed n's strip because it fell between live field samples. An additional wall-local stock probe nearly cleared n's dump while adding 159.9 mm of cutting and increasing same-family crossings from 10 to 19. These trials were discarded. The retained source has the posted-motion fix, and the proof stops before re-gating n or the later coupons.

For an isolated reproduction, put the frozen Bracket `level-2.json` and `summary.json` in an input directory, use the Bracket posted model below and set `S5_TRACE_SOLVED_FIELD=1` during planning. Then run `s5 compare <input> <output> --levels 2 --residue-data`. The picture plots the independent R/64 remainder and loaded cut chords from that receipt.

## Run 19w Bracket posted-motion checkpoint

The full seven-level Bracket schedule passes the unchanged production `s5_after_camcheck` test. L6 now posts all 975 reconstructed cut moves. The previous receipt had two additional reconstructed moves of 0.000003962 and 0.000011501 mm near (−4.088, 76.634). Their endpoints fell in the same 0.0001 mm posted coordinate cells. All seven levels have zero cut and entry omissions. The production replay also reports zero fed-link stock contact, wrong-direction cutting and rapid-stock collisions.

The wavefront coalesces near-coincident vertices inside its selected wall run. The replacement chord must pass the existing legal and protected-stock checks. The planner recertifies the complete run with its original engagement ceiling and requires identical live stock on the planning raster and the existing finishing allowance. Coalescing before choosing wall runs passed camcheck but reopened the Bracket right-end notch and was discarded.

On the frozen Bracket schedule the independent replay measures 24.662, 24.653 and 23.994 mm² of reachable residue on L0–L2, matching the pre-change schedule. The right end remains clear on all three. Levels L3–L5 have zero reachable residue and L6 has 0.062 mm². The independent planar check still counts one uncleared link on L1 and one on L6. L6 also retains a 0.234 mm unrecorded over-ceiling stretch. The full posted cycle is 810.405 s, including 663.094 s of cutting. L6 plans in 4.11 s with two field solves averaging 0.010 ms.

The focused repeated-level test passed. All eight variants of a, b and c passed tagged replay and match their previously gated paths and annotations. [Coupon measurements](coupons.md#run-19w-recheck-after-termination-and-wall-trimming)

To reproduce, build the release spike in the project Nix shell and plan the full `target/s5/bracket` schedule with `--fronts wavefront`. Set `S5_POST_MODEL` to `cam/design/multiaxis/s5/iter4/run15d/bracket/after-camcheck.json`. Replay the result with the release `s5_after_camcheck` test, `S5_SAMPLE=bracket` and `S5_AFTER_DIR` set to the absolute output directory. Run `s5 compare target/s5/bracket "$S5_AFTER_DIR" --levels 0,1,2,3,4,5,6` for the independent section results.

## Run 19w stop at n-short-side-band

Coupons a, b and c passed all eight variants. The focused repeated-level, frozen-section termination and shared exact-fit tests passed. The coupon proof stopped on n. [Eight-variant measurements](coupons.md#run-19w-recheck-after-termination-and-wall-trimming)

Coupon n's production dump leaves 23.599 mm² reachable, down from 140.528 mm² on the guarded baseline. The largest planner gap is a 22.034 mm² strip near (53.8, 82.4). The base and its six other variants leave zero reachable residue. The dump exceeds both the absolute 7.643 mm² limit and the 1 mm² twin allowance.

![Coupon n on the production dump. Field passes revisit the left corners and a wall strip remains along the top face.](n-short-side-band-run19w-stop-dump.png)

Each of the seven variants other than the dump has two proper same-family crossings and six unexcepted tiny moves. The crossings lie where adjacent loaded one-way approaches meet the thick-side front near (121.6, 87.5) and (123.1, 85.6) in the base section. The dump has ten same-family crossings and eight tiny moves. Its field cuts intersect around the opposite shoulder near (−2.9, 84.4) and carry farther along the wall. The base has six one-way offsets and seven wall passes. The dump has sixteen one-way offsets and three wall passes. The dump's 1488.097 mm of cut is 44.5% longer than the base's 1029.469 mm. [Base view](n-short-side-band-run19w-stop-base.png)

The all-or-nothing proximity check in wall reconciliation can discard safe corrections on a long face along with an unrelated boundary mismatch. Removing that check reduced dump residue to 1.169 mm², with nine same-family crossings and three extra wall passes relative to the base. The same change increased reachable residue to 73.46 mm² on Bracket L0 and 71.60 mm² on L2, reopening the right-end gap. A smaller padding correction bounded by the original proximity check did not produce a usable n dump within its driver budget. Widening the wall-turn search left the intersecting approaches. Splitting closed wall motion at long cleared spans and reducing in-plane clearance padding produced 35 uncleared travel chords on n's dump and five on the convex-band dump. The stop candidate discards these trials.

To reproduce n inside the project Nix shell, build the release spike with `cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml` and run `python cam/spikes/s5-front/run16.py coupon-twins --fronts wavefront --coupon n-short-side-band --out target/run19w/coupon-n`. The status is based on the independent geometry and residue metrics. The runner's per-variant messages report whether planning and tagged replay completed.

## Run 19w Bracket stock trimming

The wavefront now tests locally thin strips on the exact wall while thicker adjoining regions still have field work. The test samples one stepover into the legal centre domain. The strip must still admit a certified climb cut with cleared ends. A failed full wall lap can leave other wall stretches legal, so the planner certifies the locally loaded spans individually. Straight tangent searches bound the legal prefix of the ray before sampling for a cleared end. Each committed chord still passes the existing certificate.

The independent replay no longer finds the right-end residue component near (92.7, 41.8) on L0–L2. The remaining 24–25 mm² per level is primarily the opposite notch near (3.8, 41.8), where the chord guard refuses the tool-centre or protected-stock limit. The previous column is the Nix release with the iteration and stock-removal bounds and without the local wall fallback.

| Isolated level | Cut length before → after, mm | Same-family crossings before → after | Tiny moves before → after | Reachable residue before → after, mm² | Plan s after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 6271.15 → 3389.74 | 55 → 24 | 35 → 33 | 90.483 → 24.662 | 13.43 |
| Bracket L1 | 6738.97 → 3446.96 | 38 → 32 | 50 → 43 | 87.855 → 24.662 | 13.97 |
| Bracket L2 | 1417.62 → 1384.75 | 20 → 20 | 13 → 13 | 73.705 → 23.994 | 3.51 |

![Bracket L0, kernel and wavefront replay after local wall trimming.](run19w-bracket-l0-wall-trim.png)

The unchanged posted replay emitted all seven levels and measured 663.088 s of cutting, including 18.300 s classified as air cutting by the production evaluator. The Mac's reference had 1087.729 s of cutting on the L0–L5 prefix and 376.201 s for the full patched planner. On matching levels, posted cutting was 193.116 s on L0 and 196.618 s on L1, down from 335.15 s and 364.90 s in the Mac wavefront prefix. The posted test found two omitted exported cut chords on L6 and failed that assertion. It measured zero fed-link stock contact and zero wrong-direction cutting. The isolated L6 compare still found one uncleared link and a 0.234 mm unrecorded over-ceiling stretch. The exact wall trim reduces repeated cutting and leaves a measured air-cutting remainder.

## Run 19w termination checkpoint

The release planner emitted each formerly hanging frozen section within the 65-second driver limit. The driver ran with one Rayon worker and used the corresponding run 15d posted model for each isolated plan. Residue comes from independent section replay. These are termination results.

| Section | Plan s | Reachable residue mm² | Component iterations | Most iterations on one lineage | Repeated levels refused | Field solves / mean ms | View |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Bracket L6 | 9.970 | 104.546 | 14 | 3 | 0 | 5 / 0.057 | [Machinist view](run19w-termination-bracket-l6.png) |
| Manifold L5 | 5.789 | 1511.947 | 19 | 5 | 3 | 19 / 0.026 | [Machinist view](run19w-termination-manifold-l5.png) |
| Manifold L6 | 6.357 | 1511.930 | 19 | 5 | 3 | 19 / 0.027 | [Machinist view](run19w-termination-manifold-l6.png) |

Every committed wavefront or analytic coil removes at least four live R/64 stock cells, an area of `R²/1024`. Accepted sweeps only clear raster positions, and the live field cells only leave the active set. A fixed 96-iteration cap follows the surviving cells through component splits. A component that exhausts its budget retires with a recorded gap. The isovalue search rejects trials repeated within `1e-8` of the dimensionless field value on unchanged component membership and steps down. Normal and finishing certificates have separate trial histories because the recorded finishing ceiling is distinct. Deferred tips may still be tried when the short-pass phase begins.

Bracket L6 also spent most of the driver allowance testing long wall paths for isolated tips. Its dumped exact offset contains straight chords as long as 104 mm. The wavefront subdivides the straight chords on the same geometric offset and limits wall preparation to spans adjacent to the selected live component. Chords that clear the inflated travel capsule are emitted as travel. A short-front substitution requires the proposed wall sweep to cover the tip on the live raster. The exact chord and link certificates still decide which motion can be committed.

The regression tests reproduce the three frozen sections directly and check repeated-level refusal separately. Run them inside the project shell with `cargo test --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml plan::wavefront::tests -- --include-ignored`.

## Closed laps through the round pocket

The straight band, convex band and round pocket pass in base, rotate and mirror with the run 18 evaluator. The round pocket now has zero reachable residue against the 4.537 mm² gate, zero same-family crossings and zero reversals. It cuts continuously from the verified helix into 11 analytic coils, five Poisson laps and one exact wall lap. Peak measured engagement is 49.0°. The base took 0.549 s, including six solves averaging 0.267 ms each. [Coupon gates and pictures](coupons.md#verified-through-the-round-pocket)

![Round pocket with the verified entry on the left and continuous nested wavefront laps through the exact wall contour on the right.](c-round-pocket-wall-laps-base.png)

The merged evaluator reports zero reversals on the saved earlier path too. Its three same-family crossings are between a spiral join and the previous lap, between the full contours of two successive laps near their ends, and between tangent routes on two open fragments. The run 18 evaluator moves its stock lattice with the section. This addresses the axis-dependent crossing-load assignment in the earlier convex-band diagnosis. Its loaded and cross-family counts remain diagnostic. [Evaluator audit](../run17-mac/run18.md)

The old step predictor used the smallest slope along any single cleared stencil arm. An arm nearly tangent to the live clearance boundary can have a small directional derivative even when the normal gradient is much steeper. The first post-entry lap peaked at 25.0°. At 1.5 mm pitch, a closing annulus also loses legal samples between the cleared bank and the wall. Some exterior samples inherited zero simply because they shared no stencil arm with the current active cells. That outside zero could open what should be a closed level set.

In a domain disconnected from exterior centres, the solver now samples the stepover at three cells, bounded below by four stock-raster cells and by the existing grid work cap. The round-pocket pitch is 0.600 mm. The open-edge bands still use R/4. The enclosed trace keeps the illegal side of the wall on the high side of the isovalue. Its gradient estimate takes the magnitude of both interpolated derivatives, and the lap smooths cyclically so the seam receives the same stencil as other stations. The retained field laps peak at 45.0°, 44.5°, 45.5°, 45.0° and 45.0° on the planning certificate. The direction, blend and wall lap all pass the shared chord certificate. The wall uses the recorded finishing allowance only if the normal ceiling requires it. All three round-pocket variants use zero allowance.

Finer pitch alone cleared the pocket but left four same-family intersections. Substituting own-face crossing positions into that trace increased crossings because the adjusted points still followed the topology of the original ghost interpolation. The retained cyclic reconstruction and gradient predictor produce nested laps without consulting prior crossings. A prospective pass that removes zero live raster cells records a gap rather than repeating an unchanged solve. The entry-only wrapper and shared evaluator, chord certificate, links and ordering code are unchanged in this continuation. [Orientation audit](orientation.md#closed-lap-recheck)

Use the reproduction below with the current branch and run `compare` after each `plan`. The wavefront entry checks can also be replayed with `cargo test -j 8 --offline --release --manifest-path cam/spikes/s5-front/Cargo.toml plan::tests` inside the project shell. All five focused tests passed.

## Round-pocket stop after the analytic spiral

The straight and convex bands passed again in base, rotate and mirror. The proof stopped at **c-round-pocket**. The certified spiral resolved the entry footprint and handed off to the coarse field. The base's reachable residue fell from 744.539 to 144.070 mm² against a 4.537 mm² gate. All three variants had 20 in-cut reversal events and three same-family crossings. [Coupon measurements](coupons.md)

![Round Pocket before and after. Green and blue lines show the entry spiral and subsequent field cuts. Red circles mark the evaluator's heading-change events. Orange shows the remaining annulus in the compare raster.](c-round-pocket-entry-spiral-base.png)

I chose the analytic startup because the verified path supplies a measurable circular orbit and a tangent departure pose. It retains the R/4 Poisson lattice and avoids both the quadratic cell-count increase of a finer uniform grid and the mesh or reconstruction work of local refinement and sub-cell tracing. The wavefront fits the verified entry geometry and predicts radial advance by intersecting the cutter with the circular edge of the previous sweep. It takes at most two corrections after the prediction, using the unchanged live-stock chord certificate. Climb puts stock to the right of the outward spiral. [Startup code](../../../../../spikes/s5-front/src/plan/wavefront/entry_seed.rs)

The first coil advances from radius 1.200 to 1.488 mm in 8.447 mm of cut at 44.5° peak engagement. Seven coils resolved a 6 mm diameter footprint, but the first candidate from the coarse grid was still too short to continue or finish under the tip rule. The retained handoff requires a cleared disk with radius at least two field pitches and circumference at least three tool diameters, or ends expansion within a stepover of the domain boundary. That makes the required feature about 7.64 field pitches across on this coupon. Eleven coils reach an endpoint radius of 6.723 mm. The first field lap then enters separately. Four of the later closed laps join continuously to their predecessors. The field leaves a scalloped strip near the wall after open-front trials fail the engagement, approach or short-tip checks. No exact wall lap certifies.

The unchanged reversal evaluator compares the current cutting heading with cutting headings up to one tool diameter of travel behind it. On a circular arc, a 148° heading change takes less than the 12 mm window at radii below 4.65 mm. Replaying only the verified helix and first certified coil produces two reversal events, with a largest adjacent chord turn of 7.12°. The near-circular continuous startup therefore fails V before any field or wall transition. Finer global or local sampling would preserve the small radius that triggers this check. The later residue and same-family crossing failures are separate from V. [Reversal evaluator](../../../../../spikes/s5-front/src/eval.rs)

The rotate twin matches every emitted pose within 1.5 × 10⁻¹⁴ mm after undoing the fixture rotation. The mirror matches within 2.5 × 10⁻⁷ mm after undoing the reflection and applying the coupon's own horizontal centreline symmetry. Both twins have identical motion kinds and pass-family counts. The rotate twin's independent reach area differs by 0.026 mm². Their relative geometry passes the twin tolerance while their absolute X, V, R and visual gates fail. [Rotate](c-round-pocket-entry-spiral-rotate.png) · [Mirror](c-round-pocket-entry-spiral-mirror.png)

Five focused planner tests passed. Each of the nine wavefront cases repeated with byte-identical serialized paths and annotations under the run 16 determinism check. The six band paths also match the preceding candidate byte for byte. The entry-only wrapper in Mac-owned `plan/entry.rs` remains at its prior revision. The next coupon and real sample levels have no results in this continuation. [Orientation audit](orientation.md)

## Previous round-pocket stop after entry replay

The proof stopped at **c-round-pocket**. The wavefront replays the verified source helix and seeds the field, then records a gap because none of the three trial levels yields a certified lateral pass. The base leaves 744.539 of 907.453 mm² of reachable stock. The rotate and mirror twins stop at the same gate. The next coupon and the sample levels remain untested. [Coupon measurements](coupons.md)

![Round pocket before and after wavefront planning. The source helix sweeps the centre on both sides of the picture. The orange annulus is the remaining reachable stock.](c-round-pocket-entry-replay.png)

## Round-pocket diagnosis

The only Mac-owned source edit in this continuation is `Planner::replay_entry_only` in `plan/entry.rs`. The wrapper calls the existing verified replay-and-stamp path in its entry-floor mode. The wavefront groups the source descent chords and uses the existing region order. All 432 source helix chords replay in each orientation. [Entry wrapper](../../../../../spikes/s5-front/src/plan/entry.rs)

The helix clears a tool-centre footprint of about 1.2 mm radius. At the required 1.5 mm field pitch, that footprint has one cleared lattice sample. The solver converges and traces closed contours, but interpolating near that lone sample gives a four-sided innermost contour. Its diagonal spans run through the swept footprint.

| Trial level | Observed result in base, rotate and mirror |
| --- | --- |
| 0.81370748 | No certified full lap with cleared leads |
| 0.40685374 | A continuous transition from the helix exceeds the 50.13° normal ceiling |
| 0.10171344 | No sustained climb cutting at the minimum level |

I also tested a curvature-based level prediction, bracketing between the over-limit and unloaded contours, periodic smoothing at the closed seam, and a tangential blend guided by the incoming turn. Together they produced a continuous 7.25 mm lap in all three orientations. The base removed about 0.185 mm² beyond the entry sweep, then the second solve failed to yield another certified lap. This trial still had two replay reversals and one unexcepted tiny fed run. The retained candidate contains the verified entry handoff and reports the rejected continuous transition in the trace. [Wavefront transition code](../../../../../spikes/s5-front/src/plan/wavefront/passes.rs)

## Verified band gates

The straight and convex bands pass in base, rotate and mirror under the updated gate. Gate X uses the run 17 same-family crossing count, which is zero in all six replays. The run 16 loaded-crossing count remains a diagnostic. The independent replay counts one loaded crossing on the convex-band rotation and two on the reflection, against zero on the base. [Coupon measurements](coupons.md) · [Orientation audit](orientation.md)

![Mirrored convex band with six nested laps, two crescent cuts and the exact wall lap. Loaded crossings occur around the crescent and wall transitions.](b-convex-band-twin-gate-mirror.png)

## Convex-band diagnosis

The rotated path has the same 2,781 poses and motion kinds as the base. Applying the coupon’s 37° rotation to the base puts every pose within 1.9 × 10⁻¹⁴ mm of its rotated counterpart. Both have four geometric crossing pairs. The native evaluator samples stock on the input axes and assigns load to one of those pairs only in the rotated chart. This evaluator issue remains visible in the diagnostic count.

The reflected section also changes the second and later solves. At the first common level, the outer paths have the same shape with a transverse difference of about 0.022 mm at the starting side. The stock rasters are aligned to the same geometric axes but their boundary sample phases differ under the reflection. The subsequent mirrored crescent entrances and departures cross the last closed lap in a different place. The reflected convex band has five geometric crossing pairs.

After undoing the fixture reflection and applying the convex band’s own centreline symmetry, the maximum bidirectional nearest-segment distances by fed pass family are 0.185 mm for the offset rings, 0.323 mm for the one-way offsets and 0.599 mm for the wall offset. Sampling every 0.025 mm bounds the continuous distance by 0.612 mm, within the 1.5 mm field pitch. The reflected cut is 0.289% shorter, and all three variants leave zero reachable residue. The straight-band cuts match to rounding after undoing the fixture transforms and taking the mirror modulo the band’s own symmetry.

On the base, reflecting the two crescent paths about the blank centreline gives 0.30 mm median, 0.85 mm P95 and 1.40 mm maximum distance from a fed endpoint to the opposite polyline, over both directions. On the mirror it gives 0.27, 0.85 and 1.41 mm. These errors are within the 1.5 mm coarse field pitch. The exact wall is one fed lap in all three variants. Each variant has two tangent starts and two tangent ends, with no roll-offs or wall lifts.

The wavefront attaches the planner’s rasters to the geometry, samples tangent routes at half the stock pitch, and checks stay-down routes with an additional cell-diagonal clearance margin. The finishing lap retains its continuous exact wall contour. Balancing the stock raster padding made the straight-band clearance check fail and left loaded crossings on the convex-band base. Approaching the finishing lap from a separate cleared-space lead reduced the rotation's loaded count and introduced a loaded crossing on the base.

## Reproduce the coupon gates

Run these commands on the current branch to reproduce the entry-spiral candidate. To isolate gate V, retain the verified entry and the first tagged spiral through its `last_chord` in a scratch copy of the Round Pocket plan JSON, keep that tag alone, clear the lead and link tags, then repeat `s5 compare` on the copy.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
unset S5_POST_MODEL
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"
  s5="$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-run18w.XXXXXX)
  for coupon in a-straight-band b-convex-band c-round-pocket; do
    input="$spike/coupons/run16/$coupon"
    "$s5" coupons twins "$input" "$out/$coupon/twins"
    for variant in base rotate mirror; do
      fixture="$input"
      if [[ "$variant" != base ]]; then fixture="$out/$coupon/twins/$variant"; fi
      dir="$out/$coupon/$variant"
      S5_TRACE_SOLVED_FIELD=1 "$s5" plan "$fixture" "$dir" --fronts wavefront
      "$s5" compare "$fixture" "$dir" --levels 0
      "$s5" coupons reach "$fixture" "$dir"
    done
  done
  fixture="$spike/coupons/run16/c-round-pocket"
  "$s5" plan "$fixture" "$out/c-round-pocket/harmonic" --fronts harmonic-trial
  "$s5" compare "$fixture" "$out/c-round-pocket/harmonic" --levels 0
  "$s5" coupons reach "$fixture" "$out/c-round-pocket/harmonic"
  cargo test -j 8 --offline --release --manifest-path "$spike/Cargo.toml" plan::tests
  printf "%s\n" "$out"
'
```

## Earlier round-pocket checkpoint

The fixed-wall wavefront mode passes the straight and convex bands. The convex band has two open crescent cuts, zero loaded crossings and zero reachable residue. The reflected crescent centrelines differ by at most 1.40 mm on the 1.5 mm field. Each cut starts and ends with a certified tangent continuation. [Coupon measurements and pictures](coupons.md)

![Round pocket with the source helix and its swept area on the left, and the full uncut pocket after the wavefront stop on the right.](c-round-pocket-fixed-wall.png)

### Round-pocket stop

The circular centre domain has equal principal moments. The wavefront lattice now uses the actual operation start pose to orient the grid in that case. The lattice resolves the pocket and reports `active component has no cleared centre at its boundary`. The planner emits zero entry chords and takes zero Poisson solves. The independent reach raster measures 907.453 mm² of reachable residue. This is the full reachable area.

The input contains a 432-chord source helix. The harmonic comparison replays all 432 chords with the existing entry checks and begins lateral clearing from the swept floor footprint. This earlier checkpoint predated authorization to expose the entry-only call. [Entry wrapper and verifier](../../../../../spikes/s5-front/src/plan/entry.rs) · [Harmonic replay](c-round-pocket-harmonic.png)
