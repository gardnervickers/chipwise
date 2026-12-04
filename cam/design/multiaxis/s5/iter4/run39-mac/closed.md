# S5 run 39 · Bite certification and tracker interface

The residue diagnosis is a measurement of the frozen `d77638bb` behavior. The continuous certificate and standalone interface are evaluated separately. `S5_BITES` and `S5_LINK_CHOICE` retain their default-off behavior. All machining checks use generated files and headless replay.

## Mold baseline residue and first blockers

| First observed planner blocker | Off reachable mm² | On reachable mm² | Off kernel already cleared mm² | On kernel already cleared mm² |
| --- | --- | --- | --- | --- |
| Access | 507.445 | 461.804 | 202.280 | 156.445 |
| Other(ContourLoadLimit) | 189.097 | 186.381 | 164.259 | 161.543 |
| Other(UnobservedCandidate) | 41.115 | 40.069 | 34.937 | 34.014 |
| Climb | 15.346 | 15.416 | 8.974 | 9.044 |
| Other(ContourDomainOrWallLimit) | 14.300 | 12.129 | 8.859 | 6.996 |
| Other(NoRemovingStep) | 5.476 | 6.311 | 5.476 | 6.073 |
| Other(ContourCurvatureOrCrossing) | 3.366 | 3.560 | 1.925 | 2.118 |
| NoLegalStart | 3.217 | 3.217 | 3.217 | 3.217 |
| Other(ContourOrRasterResolution) | 0.896 | 0.896 | 0.870 | 0.870 |
| StrokeUnderMinimum | 0.053 | 0.053 | 0.053 | 0.053 |
| Total | 780.311 | 729.835 | 430.849 | 380.373 |

Both builds start from `d77638bb`. Off uses the default planner. On enables `S5_BITES=1` and `S5_LINK_CHOICE=1`. Each build contributes all reachable R/64 cells on levels where its own residue exceeds the frozen kernel. The two right columns retain only cells where the kernel removes the stock. Reverse differences are included in the net gap below. The cell areas in each column partition the measured masks. Mixed components retain their cause split in the ledgers.

Scratch traces keep the first rejected candidate whose actual chord or proposed body covers a final cell. For cells with no such match, the selected Poisson bank retirement, tested arrival station, or planner raster explicitly contributes its footprint. A candidate footprint supports a first encountered refusal, without proving a different continuation cannot cut there. Unobserved cells have no matching direct or bank evidence. Traces for discarded planning invocations are excluded. A selected scout is distinguished from discarded bite trials, whose masks are shown separately. No nearest-gap assignment was used.

| Level | Kernel mm² | Off mm² | On mm² | Off net vs kernel mm² | On net vs kernel mm² | Off components | On components |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 | 10.195 | 10.195 | 10.195 | 157 | 157 |
| 1 | 0.000 | 9.088 | 9.088 | 9.088 | 9.088 | 105 | 105 |
| 2 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | — | — |
| 3 | 47.294 | 100.037 | 97.954 | 52.743 | 50.660 | 7 | 7 |
| 4 | 0.000 | 66.823 | 66.823 | 66.823 | 66.823 | 1 | 1 |
| 5 | 0.000 | 13.482 | 13.482 | 13.482 | 13.482 | 11 | 11 |
| 6 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | — | — |
| 7 | 0.000 | 12.639 | 12.639 | 12.639 | 12.639 | 41 | 41 |
| 8 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | — | — |
| 9 | 0.009 | 0.000 | 0.000 | -0.009 | -0.009 | — | — |
| 10 | 0.009 | 2.707 | 2.707 | 2.698 | 2.698 | 78 | 78 |
| 11 | 170.886 | 344.962 | 309.568 | 174.076 | 138.683 | 82 | 93 |
| 12 | 122.625 | 209.153 | 196.154 | 86.528 | 73.529 | 12 | 11 |
| 13 | 5.335 | 7.436 | 7.436 | 2.101 | 2.101 | 2 | 2 |
| 14 | 3.322 | 3.788 | 3.788 | 0.466 | 0.466 | 53 | 53 |
| 15 | 0.791 | 0.791 | 0.791 | 0.000 | 0.000 | — | — |
| 16 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | — | — |
| 17 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 | — | — |
| Whole schedule | 350.271 | 781.102 | 730.626 | 430.831 | 380.355 | 549 | 559 |

The additional bite-stage observations below use the first recorded refusal within each live target mask. They can overlap the ordinary blocker attribution and include archived scout or discarded trial outcomes with their phase recorded.

| Bite-stage blocker | On reachable overlap mm² | On kernel-cleared overlap mm² |
| --- | --- | --- |
| bite leftover without a certified removing stroke | 608.643 | 290.136 |
| bite target without bordering commit | 53.859 | 26.420 |
| bite patch below the R²/4 area floor | 1.125 | 0.949 |

flag-off emitted zero bite strokes. Posted non-cutting time was 254.243 s and the pinned camcheck exited 0. The trace log and uninstrumented artifact agree byte for byte on after-path, tag, arrival, and gap payloads on all 18 levels. Every reproduced signed raster on the behind-kernel levels reconciles with the frozen sweep and the command plan.

flag-on emitted L11: 9, L12: 3, L3: 1 bite strokes. Posted non-cutting time was 216.872 s and the pinned camcheck exited 0. The trace log and uninstrumented artifact agree byte for byte on after-path, tag, arrival, and gap payloads on all 18 levels. Every reproduced signed raster on the behind-kernel levels reconciles with the frozen sweep and the command plan.

The largest net gap is on L11. The figure uses the same XY bounds and the same residue scale in all panels.

| Build | Largest component reachable mm² | Kernel removed within component mm² | Centroid XY mm | Dominant blocker |
| --- | --- | --- | --- | --- |
| flag-off | 283.676 | 140.423 | 50.820, 40.885 | Access |
| flag-on | 247.421 | 104.168 | 50.825, 39.319 | Access |

[Mold component map](mold-residue-components.png) · [Off component and first-event ledger](/private/tmp/s5-run39/measurement/flag-off/measure/components.csv) · [On component and first-event ledger](/private/tmp/s5-run39/measurement/flag-on/measure/components.csv)

## Continuous cut certificate

The R/64 grid remains a search prefilter and a steering score. The solver proves complete strokes that pass the shape and minimum-length checks and could beat the best proved draft. It tries other drafts if the proof refuses. Every emitted bite chord and every replanned cut at that floor after a bite must pass `continuous_cut::Stock::certify_chord`. The proof runs in world section coordinates against the incoming stock/removable/protected rings minus exact chronological line capsules. It adds only the portion of each committed cut or entry that reaches the section floor. The scheduled swept-column checks for access and physical stock remain in force. Prior levels feed that scheduled stock and the current incoming section. On a descending schedule, earlier sweeps that end above the new floor cannot remove stock on that plane.

The certificate encloses occupancy over both angle and travel. It uses the same two forward probe radii as the planar gauge, R and R − R/64. A band is proved cleared by a prior capsule or by incoming geometry membership. It bounds curved arcs with their endpoints and sagitta, subdivides uncertain angle bands and travel intervals, and counts all unresolved angular width as possible stock. Climb requires zero proved-possible stock in the forward left quadrant. The cap is the ordinary 1.10× aim, or 1.25× aim on an already recorded allowance stretch. The proof uses that ceiling over the full chord without a grid near-limit band. Each chord has a 250,000-test proof budget and a minimum travel interval of R/16,384. An unresolved proof refuses the chord. This can reject a chord that an exact union arrangement might certify.

The ordinary trial gate checks stock as it stands at that commit. The candidate schedule is also replayed before acceptance from the first bite onward, covering ordinary paths that are emitted by alternate wall and recovery paths. Such a failure retains the original scout path. Both checks use actual committed motion and its order. Continuous geometry supplies the angular proof. The sampled committed-stock check remains a separate scheduled-stock check.

### p mirror witness

| Frozen measurement at the witness | Peak |
| --- | ---: |
| Intrinsic planner raster | 49.500000° |
| Independent world raster | 50.408203° |
| Independent continuous capsule union | 50.653309° |
| Normal limit | 50.130295599° |
| New continuous enclosure at the witness, tested against the normal limit | 50.141602–50.668945° |
| New enclosure with the endpoint control set to 50.65° | 50.651093–50.655212° |

For this R = 6 mm witness, the grid pitch is 0.093750 mm, its half-diagonal is 0.066291 mm and the phase difference is 0.037500 mm. All nine sampled stations agree once only the raster phase is changed. The independent continuous result is invariant under the frame change. A distance-to-cell-centre bound alone cannot safely bound total angular occupancy for arbitrary disconnected stock, so the replacement certifies continuous stock for every bite chord and for later cuts in the modified floor schedule.

The isolated endpoint proves a load above the normal cap. On the original whole chord, the conservative proof gives `Unresolved` before the peak and also refuses it. Fixed-path replay of the archived opt-in path certifies all 68 bite chords (22.686451 mm). Among the ordinary chords after that bite, 1,187 chords (141.701488 mm) certify and 35 (24.327662 mm) fail closed as unresolved, including the witness. The first unresolved ordinary chord is 16552 (one-based) at (−48.6596, 2.7505555553) mm.

An independent continuous event sweep of those 35 refusals found four successive ordinary chords above the normal cap (17936–17939, 1.048447 mm combined). Their peaks are 50.653309°, 52.310456°, 54.578415° and 57.001034°. None had a recorded finishing allowance, and the last also exceeds the 56.966245° finishing cap. The other 31 chords have no counted overload in the endpoint and midpoint sweep, so their unresolved results can be conservative. [Continuous witness evidence](/private/tmp/s5-run39/soundness/event-oracle.tsv)

The continuous-only build kept the 68-chord bite and replanned the ordinary suffix. That opt-in path has 16,709 points against 17,963 at `d77638bb` with bites. The disabled path has the same 17,672 points and identical vertices as `d77638bb`. The raw independent replay found zero wrong-direction length in all cases and above-normal unrecorded length of 0.083833475 mm on the old opt-in path and 0 on the new one. It confirms the archived witness is gone.

The continuous-only opt-in path leaves 410.748 mm² in the standalone reachable-residue replay against 347.722 mm² on the archived opt-in path and 348.170 mm² with the flag off. The certified bite itself removes 5.194 mm². The difference is in the replanned ordinary suffix, including a 13.948 mm² gap with an unresolved proof. The remainder includes contour/heading budget stops.

The final posting-proof build returns to the 17,672-point disabled path on the same focused input. It emits no bite, leaves 348.170 mm², and the raw independent wrong-direction and over-normal lengths are both exactly zero. The posted coupon harness also has no p mirror bite. The 68 original bite chords normalize to 14 post-visible chords. The first 13 certify. The last is a 14.812500 mm chord and its proof fails closed 1.406250 mm into the chord. That is band 15 of 158, where the 250,000-test allowance runs out. A scratch replay with a five-million-test cap certifies the same merged chord at 45.000000° using 4,879,547 tests. The shipped proof bound stays at 250,000. The four true overloads remain in the old ordinary suffix, separate from this loss. [Normalized p mirror proof](/private/tmp/s5-run39/soundness/p-mirror-normalized-proof.log)

Moving proof from every viable nominal heading to qualifying stroke drafts reduces the p mirror bite receipt's planning from 5.287 s to 0.366 s in the focused comparison, with identical output geometry. The total includes the subsequent replan and continuous replay. The measurements below use the same frozen mirrored section and one planner thread. The builds were measured under concurrent gate load, so process CPU time is the steadier comparison.

| Focused p mirror build | CPU s | Elapsed s | Bite strokes | Unrecorded over-normal mm |
| --- | ---: | ---: | ---: | ---: |
| `d77638bb`, off | 6.31 | 6.33 | 0 | 0 |
| `d77638bb`, on, repeat during the final gate run | 19.01 | 19.74 | 1 | 0.083833475 |
| Run 39, proof on every candidate, on | 49.52 | 76.61 | 1 | 0 |
| Run 39, optimized, off | 9.44 | 16.52 | 0 | 0 |
| Run 39, continuous-only optimized, on | 24.82 | 35.24 | 1 | 0 |
| Run 39, final posting proof, on | 16.82 | 18.13 | 0 | 0 |

The continuous-only opt-in CPU cost while retaining the bite is +5.81 s (+30.6%) against the repeat of `d77638bb` opt-in, and 49.9% lower than the initial continuous implementation. These totals include replanning and replay. The final measure also reflects the rejected stroke and unchanged suffix. Across the four e variants available in both proof implementations, moving the proof reduced wall time from 253–367 s to 114–136 s and preserved all four motion payloads. [Focused timing and path evidence](/private/tmp/s5-run39/p-mirror-optimized/comparison.json)

## Tracker interface

```rust
pub(crate) fn plan_bites(
    stock: BiteStock<'_>,
    domain: &TravelDomain,
    component: LeftoverComponent<'_>,
    pose: BorderPose<'_>,
) -> Result<BitePlan, BiteGap>
```

The call lives in `cam/spikes/s5-front/src/plan/bite_api.rs`. It uses the same solver as the wavefront commit adapter and takes no `Planner`, wavefront state, field or bank. `BiteStock` borrows the level geometry and settings (`&Level`), all committed current-level motions through the boundary pose (`&[PathPoint]`), the chronological three-dimensional swept columns (`&ClearedColumns`), and neighbouring reachable live raster centres (`&[Point]`). `TravelDomain` is made from the matching center and protected rings. `LeftoverComponent` holds one component's cell centres and its pitch. `BorderPose` holds the standing point, heading, stock side, and optionally the exact committed suffix for retrace. An empty suffix limits station access to the standing pose and new bite branches. A supplied suffix is explored only along edges the shared rounded-stock proof can retain.

Coordinates are `Point = [f64; 2]` in the level's original XY chart, in millimetres. `PathPoint` also carries chart Z in millimetres and the actual move kind. Heading is a nonzero vector in that same frame; its scale is ignored. The right-stock orientation is the supported climb side. Component and live centres must use the same R/64 lattice. The component area floor is R²/4. A stroke must be at least R/2, have at least two chords, and remove R²/20. The solve steers to two thirds of the supplied cut aim. Normal and recorded limits follow the existing aim multipliers. The API's own search uses the normal limit and returns constrained remainder as a gap. A no-stroke result carries the dominant observed search refusal after the floor and budget checks. Its category describes the bounded search.

Each stroke returns its access vertices, certified cutting polyline, certified peak bound in degrees and removed area in mm². Execute the stroke, exactly reverse its own cut back to its first vertex, then consume the next stroke's access. `return_mm` brings the tool back to its incoming pose. Stamp moves against the caller's live stock in order before planning anything else. A typed `BiteGap` gives the reason, centroid and unresolved area. A successful plan can still return a typed remainder. The caller's input snapshot stays immutable and the result is valid for that snapshot.

Determinism uses geometric heading priors, fixed enumeration and ordering, no thread-dependent search, and an offer budget of `min(64 × component_cells, 65,536)` per call. Identical ordered inputs give identical output. The wavefront adapter retains its separate per-component distribution of up to 524,288 offers over bordering commits. The borrowed-edge strip proof uses its existing 96-subdivision and 1,800-sweep-check bounds. Numerical proof exhaustion is a refusal. The reported `Other` reason distinguishes unresolved continuous proof, shape and model failures from ordinary load or climb.

The tracker can leave `Level.before_path` empty. The level label is used only for optional diagnostic output. The tracker needs to supply or derive the following inputs before using this call:

| Input | Required representation |
| --- | --- |
| Current floor stock | Incoming outer and hole rings for stock, removable material and protected part, in exactly the same chart as the path. |
| Legal center and protected domain | Matching `TravelDomain` plus calibrated cutter radius and existing section geometry bounds. |
| Chronology | Ordered current-floor cut and entry motions through the pose, including their Z and type, and `ClearedColumns` with prior level sweeps, blank and flute model. A final-height map alone loses capsule and entry evidence. |
| Leftover shape | Connected live centres on the R/64 pitch and the neighbouring reachable live centres within the work envelope. Coarse or inactive tiles need refinement. |
| Commit pose and approach | Position at the current floor, tangent, right-stock climb convention and exact suffix if earlier border stations are to be tried. |
| Cutter and load policy | R and stepover in mm, aim in radians, normal and finishing multiplier conventions, and any already recorded finishing stretches in a subsequent path. |
| Consumer state | Apply the returned cut and route schedule before planning later motion, and post it using the caller's shared rounding model. |

### Focused tests

- Synthetic pinch: the standalone call returned two strokes of 17 and 19 chords and a typed budget remainder. The certified peak bounds were 49.21875° and 47.81250° against a 49.5° cap. Repeated output was identical, the input swept history was unchanged, and the left-stock control returned `Climb`.
- Frozen Mold L11: the standalone call consumed the original section dump and an actual committed border from the frozen default path. The extracted connected live window returned a typed `StrokeUnderMinimum` gap over 91.810547 mm². The synthetic test exercises successful execution output and this fixture exercises a real rejection through the same API.

The tests use `S5_BITE_DUMP` and `S5_BITE_AFTER` for the frozen fixture. No production section dumper changes are needed.

### Inherited e rotate prefix

The raw e rotate replay reports 0 / 0.089145 mm wrong-direction / unrecorded over-normal at `d77638bb` off, 0.143612 / 1.119058 mm at `d77638bb` with both flags on, and 0.046908 / 1.119058 mm on the new opt-in build. The above-normal totals in the two opt-in builds agree bit for bit. All 13 overload witnesses precede the first posted bite. Eleven also overload in the nominal continuous event replay (0.943068 mm of the raw witness weight), with a peak of 55.169943°. The other two account for 0.175990 mm of raster-only weight. The 13 maximizer traces are bit-identical to the earlier Run 36 opt-in schedule on the same chords. These ordinary cuts change before the first bite because `begin_bite_trial` switches the alternate to the intrinsic raster and enables different contour-air handling at its start. The new suffix certificate begins at the first committed bite. The sole wrong-direction witness after a bite has zero continuous left occupancy and 28.696898° on the right, against the raster's 0.5° on the left. [Fixed-path event comparison](/private/tmp/s5-run39/soundness/e-rotate/legacy-compare.csv)

The tracker interface operates on the caller's existing committed prefix. The legacy wavefront alternate still carries the earlier opt-in prefix issue.

### Posted retrace endpoints

The first full-schedule continuous build passed native cut coverage and failed the strict decoded bite-travel check. Mold had 11 removal witnesses over the 133 decoded bite-travel legs. Nine were on L3 and two on L12. The maximum live-stock bite depth was 0.000009152 mm, with about 0.00002358 mm² combined live fringe in the R/64 radial integration. All 11 planned links exactly reversed prior cuts within the same bite. The pinned reconstruction consolidated those collinear cut chords at 10⁻⁸ mm before the metric post rounded the resulting two endpoints. Each reverse fed link retained its own intermediate endpoint, rounded separately. Both the unrounded merged cut and the rounded unmerged cut clear all 11 points. The two different rounded physical paths explain every contact.

For example, Mold L3 posted chord 16139 / NC 13080 reversed original Cut 16130. The decoded program had merged Cuts 16130–16131 on NC 13072. Mold L12 chord 15860 / NC 40043 reversed Cut 15847 inside the decoded merge of 15846–15849 on NC 40031. [Exact witness coordinates and counterfactuals](/private/tmp/s5-run39/soundness/geometry/early-links-mold/bite-travel-merge-counterfactual.json)

The spike now coalesces the same collinear runs when it builds a complete bite stroke. It rebuilds the draft's stock, checks the actual compacted chords and certifies them continuously before accepting the stroke. Retrace and future chaining use that same vertex list. Strokes that collapse to a single chord fail the stroke minimum. Manifold had the same mechanism in both forms. Two L0 witnesses reverse the bite's own cut. Seven L7 witnesses reverse borrowed ordinary cuts before the first bite chord. At the largest witness, NC 35557 reverses nominal Cut 5064 inside the decoded merge of 5063–5065 on NC 35546. The live contact depth is 0.000024158 mm. [Manifold endpoint counterfactuals](/private/tmp/s5-run39/soundness/geometry/optimized-manifold/bite-travel-merge-counterfactual.json)

For borrowed ordinary cuts the search now admits edges only through the shared posted retained-cut proof or the posted swept-strip proof. It stops searching backward at the first unproved edge and can still start at the standing pose. A stationary start is rejected when it would share the preceding ordinary cut's collinear run across the bite seam. This protects the two rounded caps even when no Link command separates them.

The 10⁻⁸ mm constant mirrors the pinned reconstruction's collinearity test. The physical clearance allowance for the decoded geometry is the existing `POSTED_TOLERANCE_MM` of 0.0001 mm. A fed-travel stock hit still fails the strict gate.

### Coverage cost of the first continuous build

| Mold level | `d77638bb` off mm² | `d77638bb` both flags mm² | Pre-posting-repair both flags mm² | Final both flags mm² | Kernel mm² |
| --- | ---: | ---: | ---: | ---: | ---: |
| L3 | 100.037 | 97.954 | 97.928 | 97.928 | 47.294 |
| L4 | 66.823 | 66.823 | 66.823 | 66.823 | 0.000 |
| L11 | 344.962 | 309.568 | 564.144 | 344.962 | 170.886 |
| L12 | 209.153 | 196.154 | 376.022 | 373.641 | 122.625 |
| Whole | 781.102 | 730.626 | 1,165.043 | 943.479 | 350.271 |

The total opt-in residue increase is 434.417 mm². L11 gains 254.575 mm² of residue and L12 gains 179.868 mm². L3 clears an additional 0.026 mm². The earlier whole-path run emits nine strokes at L11 and three at L12. The new run emits two at each. The bigger change is later ordinary cutting: L11 planned source cut chords fall from 20,698 to 17,289, and L12 from 18,673 to 15,986. The committed schedules record unresolved continuous ordinary contour gaps (L11 tags 506.417 and 1.081 mm², L12 tag 275.159 mm²). Those are full gap areas attributed by the planner and include earlier residue. The differential areas above measure the actual increase. The continuously certified opt-in wrapper remains constrained by its whole-contour handling after a bite.

The final posting proof selects one stroke on L3, none on L11 and three on L12. L11 returns to the disabled planner’s coverage. The total remains 212.854 mm² above the frozen opt-in run, with 177.486 mm² of that at L12. L12 retains an unresolved ordinary contour gap tagged at 275.159 mm².

## Final gates and coverage

All 64 coupon variants ran in each mode before the schedules. Off compares directly with a frozen build of `d77638bb`. On enables both `S5_BITES` and `S5_LINK_CHOICE`. The six production columns, in order, are engaged links, wrong direction, rapid contacts, entry violations, omitted cuts and omitted entries. The independent column is wrong-direction and unrecorded-over-normal length measured by the world chronological replay.

| Sample | Flags | Six production zero gates | Camcheck exit | Non-cutting s / kernel | Lifts | Residue mm² / kernel | Independent wrong / over mm | Bite strokes |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | off | 0 / 0 / 0 / 0 / 0 / 0 | 0 | 142.310 / 622.617 | 129 | 26.314 / 46.195 | 0.000000000 / 0.072682342 | 0 |
| Bracket | on | 0 / 0 / 0 / 0 / 0 / 0 | 0 | 124.183 / 622.617 | 95 | 26.314 / 46.195 | 0.000000000 / 0.072682342 | 0 |
| Mold | off | 0 / 0 / 0 / 0 / 0 / 0 | 0 | 254.243 / 542.651 | 322 | 781.102 / 350.271 | 0.000000000 / 0.000000000 | 0 |
| Mold | on | 0 / 0 / 0 / 0 / 0 / 0 | 0 | 199.176 / 542.651 | 134 | 943.479 / 350.271 | 0.000000000 / 0.000000000 | 4 |
| Manifold | off | 0 / 0 / 0 / 0 / 0 / 0 | 101 | 895.415 / 844.841 | 1245 | 1032.768 / 954.448 | 0.000000000 / 0.339329408 | 0 |
| Manifold | on | 0 / 0 / 0 / 0 / 0 / 0 | 0 | 501.190 / 844.841 | 156 | 1030.904 / 954.448 | 0.000000000 / 0.339329408 | 1 |

| Coupon | Posted coverage off | Posted coverage on | Emitted bite strokes on |
| --- | ---: | ---: | ---: |
| e-one-boss | 8/8 | 8/8 | 11 |
| o-boss-bridge | 8/8 | 8/8 | 8 |
| t-wall-wedge-30 | 7/8 | 7/8 | 0 |
| u-wall-wedge-60 | 7/8 | 7/8 | 0 |
| p-island-funnel | 8/8 | 8/8 | 1 |
| r-boss-wall-corner | 8/8 | 8/8 | 0 |
| f-two-bosses | 8/8 | 8/8 | 0 |
| d-off-centre-rectangle | 8/8 | 8/8 | 0 |

All 37 per-level independent HEX pairs agree exactly with `d77638bb` disabled in both modes. The flags-off movement payload and source/post maps match on all 37 sample levels and 64 coupons. The disabled Manifold exit 101 is its existing non-cutting-time gate, with all six production motion values zero. Both coupon matrices have the inherited t and u rotate coverage failures. The final opt-in coupons emit 20 strokes across 10 coupons, with 10 chords in the shortest-by-chord-count stroke and zero single-chord strokes. Native decoding retained all 239 bite Cut chords and 467 bite Link chords in those coupons. The largest position error on those bite blocks is 0.000066860 mm.

Opt-in coupon reachable residue changes on ten variants against the raw default reference, with two improvements and eight increases. The largest increase is 254.962 mm² on p rotate. The independent coupon lengths differ in e rotate (the inherited prefix case above) and o rotate (above-normal length improves from 0.446917 to 0.309916 mm), with both measures unchanged on the other 62 variants.

The decoded-coverage audit passed on 37 of 37 levels with flags off and 37 of 37 with both flags on. The five opt-in sample strokes are Mold L3 ×1, Mold L12 ×3, and Manifold L0 ×1. The auditor independently matched all their source cuts and exact retraces. [Gate comparison and source parity](/private/tmp/s5-run39/final-proof-gate-comparison.json)

### Strict decoded geometry

The audit replays the decoded metric NC in order. It checks chosen floor-fed links and every bite Link against the chronological swept stock at true radius, with exact rational distance confirmation of any stock witness. Domain and protected-wall distances are measured on the NC decimals. Bite Cut rounding uses its compacted planned capsule and the same `POSTED_TOLERANCE_MM` as ordinary Cuts. A cut’s nominal-to-post change within that common envelope is measured separately. Older axial transitions are outside this floor-fed comparison, as in run 38c. With the flags off there are no chosen floor-fed legs or bite blocks.

| Sample | Motion type | Decoded blocks | Outside domain max mm | Inward of protected R max mm | Cut footprint change max mm | Travel stock hits |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | Ordinary cut | 16,778 | 0.000953711 | 0.000996860 | 0.000070435 | — |
| Bracket | Chosen floor feed | 79 | 0.000051389 | 0.000034497 | — | 0 |
| Bracket | Bite cut / travel | 0 / 0 | — | — | — | 0 |
| Mold | Ordinary cut | 42,045 | 0.000074385 | 0.000987285 | 0.000070551 | — |
| Mold | Chosen floor feed | 370 | 0.000026533 | 0.000019889 | — | 0 |
| Mold | Bite cut | 49 | 0 | 0 | 0.000061990 | — |
| Mold | Bite travel | 95 | 0 | 0 | — | 0 |
| Manifold | Ordinary cut | 31,080 | 0.000139845 | 0.000975979 | 0.000070458 | — |
| Manifold | Chosen floor feed | 1,435 | 0.000058252 | 0.000049213 | — | 0 |
| Manifold | Additional certified floor feed | 18 | 0 | 0 | — | 0 |
| Manifold | Bite cut | 9 | 0 | 0 | 0.000062415 | — |
| Manifold | Bite travel | 73 | 0 | 0 | — | 0 |

The strict audit covers 1,884 choice legs, 18 ordinary certified floor legs with changed geometry relative to the disabled plan, and 168 bite-travel legs. The 18 Manifold L0 legs precede its bite and match the pre-repair opt-in schedule byte for byte. Twelve are tagged as swept-strip, retrace or exterior-face transfers and six as committed-cutter-sweep transfers. They have their own decoded stock result in the table. All travel classes have zero stock contacts and pass the common tolerance. Their worst distances are below the contemporaneous ordinary cut controls. Ordinary cut geometry includes the frozen declared wall band. [Reconciled decoded travel gate](/private/tmp/s5-run39/soundness/geometry/final-proof-reconciled/summary.json)

The 58 physical bite cut commands are within the common posted certificate envelope and have zero protected live fringe. Mold's maximum per-command live rounding fringe is 0.000227850 mm² for a bite cut against 0.002449739 mm² for an ordinary cut. Manifold's entire live bite rounding fringe is 0.000250190 mm² across the nine commands, below the maximum ordinary command's 0.004092030 mm². These are changes within the intended cut envelope. The post retains every planned constituent in the five sample bite strokes, with zero single-chord strokes. [Decoded bite coverage](/private/tmp/s5-run39/final-proof-bite-coverage.json)

All 20 previous stock-contact Link commands are gone. At the original contact points the new Manifold schedules and Mold L3 leave the stock untouched. The two Mold L12 points are first swept by an intended Cut on NC 42941. [Original point replay](/private/tmp/s5-run39/soundness/geometry/final-proof-old-witness-fate.json)

## Non-cutting by link kind

The move columns show count / exact-stop seconds / blended seconds. Axial columns show fed Z seconds / rapid Z seconds. Entry descent is shown separately from the non-cutting total, which follows production camcheck. The decoded timing lift count uses link classifications.

### Bracket

| Link kind | Off moves | Off axial | On moves | On axial | Kernel moves | Kernel axial |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct fed link | 4 / 0.300 / 0.300 | 0.000 / 0.000 | 7 / 0.548 / 0.548 | 0.000 / 0.000 | 316 / 17.478 / 17.478 | 0.000 / 0.000 |
| Stay-down route | 9 / 5.249 / 4.185 | 0.000 / 0.000 | 40 / 16.924 / 15.021 | 0.000 / 0.000 | 825 / 109.299 / 95.160 | 0.000 / 0.000 |
| Exact retrace | 1 / 0.027 / 0.027 | 0.000 / 0.000 | 1 / 0.027 / 0.027 | 0.000 / 0.000 | 1805 / 164.249 / 90.647 | 0.000 / 0.000 |
| Minimum lift | 130 / 129.812 / 125.092 | 37.404 / 9.725 | 96 / 99.761 / 95.634 | 27.648 / 15.299 | 424 / 321.746 / 321.746 | 178.874 / 0.000 |
| Full retract | 2 / 0.615 / 0.615 | 0.000 / 0.585 | 2 / 0.615 / 0.615 | 0.000 / 0.585 | 1 / 0.205 / 0.205 | 0.205 / 0.000 |
| Entry descent | 0 / 0.000 / 0.000 | 0.000 / 0.000 | 0 / 0.000 / 0.000 | 0.000 / 0.000 | 1 / 1.213 / 1.213 | 1.213 / 0.000 |
| Inter-level transfer | 6 / 6.307 / 6.307 | 0.938 / 0.932 | 6 / 6.307 / 6.307 | 0.938 / 0.932 | 6 / 9.640 / 9.640 | 0.000 / 1.423 |
| Non-cutting total exact / blended | 142.310 / 136.527 | — | 124.183 / 118.153 | — | 622.617 / 534.876 | — |

### Mold

| Link kind | Off moves | Off axial | On moves | On axial | Kernel moves | Kernel axial |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct fed link | 7 / 0.452 / 0.384 | 0.000 / 0.000 | 43 / 4.393 / 3.780 | 0.000 / 0.000 | 721 / 65.070 / 65.070 | 0.000 / 0.000 |
| Stay-down route | 55 / 17.727 / 14.120 | 0.000 / 0.000 | 171 / 58.963 / 47.322 | 0.000 / 0.000 | 751 / 89.118 / 75.483 | 0.000 / 0.000 |
| Exact retrace | 13 / 0.561 / 0.561 | 0.000 / 0.000 | 18 / 3.411 / 0.870 | 0.000 / 0.000 | 1655 / 130.579 / 71.965 | 0.000 / 0.000 |
| Minimum lift | 338 / 227.357 / 224.953 | 88.470 / 14.937 | 150 / 124.256 / 123.690 | 37.527 / 16.545 | 371 / 245.772 / 245.772 | 132.682 / 0.000 |
| Full retract | 2 / 0.667 / 0.667 | 0.010 / 0.510 | 2 / 0.667 / 0.667 | 0.010 / 0.510 | 6 / 2.390 / 2.390 | 0.579 / 0.000 |
| Entry descent | 16 / 84.782 / 84.782 | 0.000 / 0.000 | 16 / 84.782 / 84.782 | 0.000 / 0.000 | 16 / 255.405 / 255.405 | 0.827 / 0.316 |
| Inter-level transfer | 16 / 7.479 / 7.479 | 2.688 / 1.123 | 16 / 7.485 / 7.485 | 2.688 / 1.123 | 16 / 9.406 / 9.406 | 0.748 / 1.775 |
| Non-cutting total exact / blended | 254.243 / 248.165 | — | 199.176 / 183.815 | — | 542.651 / 470.402 | — |

### Manifold

| Link kind | Off moves | Off axial | On moves | On axial | Kernel moves | Kernel axial |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct fed link | 1 / 0.243 / 0.243 | 0.000 / 0.000 | 875 / 118.292 / 116.755 | 0.000 / 0.000 | 2241 / 220.984 / 220.984 | 0.000 / 0.000 |
| Stay-down route | 473 / 106.509 / 77.699 | 0.000 / 0.000 | 672 / 187.586 / 146.317 | 0.000 / 0.000 | 1288 / 184.719 / 152.319 | 0.000 / 0.000 |
| Exact retrace | 354 / 57.474 / 10.914 | 0.000 / 0.000 | 369 / 59.507 / 11.504 | 0.000 / 0.000 | 2868 / 198.276 / 104.019 | 0.000 / 0.000 |
| Minimum lift | 1253 / 720.529 / 720.418 | 494.638 / 8.339 | 164 / 125.145 / 125.132 | 72.710 / 4.824 | 326 / 223.501 / 223.501 | 136.403 / 0.000 |
| Full retract | 3 / 1.236 / 1.236 | 0.008 / 1.045 | 3 / 1.236 / 1.236 | 0.008 / 1.045 | 15 / 6.818 / 6.818 | 1.252 / 0.000 |
| Entry descent | 16 / 143.501 / 143.501 | 0.000 / 0.075 | 16 / 143.501 / 143.501 | 0.000 / 0.075 | 17 / 418.286 / 418.286 | 1.213 / 0.885 |
| Inter-level transfer | 11 / 9.349 / 9.349 | 3.034 / 1.444 | 11 / 9.349 / 9.349 | 3.034 / 1.444 | 11 / 9.658 / 9.658 | 0.150 / 2.647 |
| Non-cutting total exact / blended | 895.415 / 819.934 | — | 501.190 / 410.368 | — | 844.841 / 718.183 | — |

[Full decoded link timing, including entry subtype and axial block counts](/private/tmp/s5-run39/final-proof-timing/link-clocks.md)

## Scope and hooks

| File | Change |
| --- | --- |
| `src/plan/bite_api.rs` | Tracker entry point, typed gap and motion receipts, and shared stroke search extracted from the wavefront adapter. |
| `src/plan/continuous_cut.rs` | Continuous chronological stock certificate for cut engagement. |
| `src/plan/bite/{mask,routes,shape,step}.rs` | Moved from `src/plan/wavefront/bite_*.rs`. `step.rs` validates eligible draft strokes with the new certificate. |
| `src/plan/bite/tests.rs` | Synthetic pinch and frozen-section tracker tests. |
| `src/plan/mod.rs` | Registers the shared certificate, API and solver modules. |
| `src/plan/wavefront/bites.rs` | Keeps wavefront target discovery and commits, calls the shared solver and validates the actual emitted cut suffix before accepting it. |
| `src/plan/wavefront/arrival.rs` | Builds and stamps continuous stock for the alternate trial, checks later ordinary/recovery cuts and performs compositional suffix replay. |
| `src/plan/wavefront/mod.rs` | Removes the old private module declarations and adds calls to the shared ordinary-trial check at open-front candidate acceptance (line 323) and projected-wall acceptance (line 681). Enclosed callers already use the arrival checks. |
| `src/eval/verify.rs` | Makes the supplied read-only `TravelDomain` snapshot clonable. |

All paths in the table are relative to `cam/spikes/s5-front/`. The full production-source diff against the cached camcheck pin `4605c8c2` is empty, including the production section dumper. No shared production or posting source was edited. The literal grep found zero fixture names, legacy fixture dimensions, level selectors or listed witness coordinates in the added Rust code, including untracked new modules. `git diff --check` passes.

## Mold residue attribution by level

All reachable components from each behind-kernel level are counted. Component count uses the class with the largest supported area in that component. Reachable area instead assigns each raster cell to its first observed candidate, which can split a component across classes. Kernel-cleared is the part of that attributed area absent from the kernel residue. An em dash summarizes an empty entry.

### Flags off

| Level | Blocker | Dominant components | Reachable mm² | Kernel-cleared overlap mm² |
| --- | --- | --- | --- | --- |
| 0 | Other(UnobservedCandidate) | 102 | 5.546 | 5.546 |
|  | Other(ContourLoadLimit) | 2 | 2.593 | 2.593 |
|  | NoLegalStart | 9 | 1.477 | 1.477 |
|  | Other(ContourOrRasterResolution) | 32 | 0.290 | 0.290 |
|  | Other(ContourDomainOrWallLimit) | 12 | 0.211 | 0.211 |
|  | Access | 0 | 0.053 | 0.053 |
|  | StrokeUnderMinimum | 0 | 0.026 | 0.026 |
|  | **Level total** | 157 | 10.195 | 10.195 |
| 1 | Other(UnobservedCandidate) | 64 | 6.170 | 6.170 |
|  | Other(ContourLoadLimit) | 1 | 1.828 | 1.828 |
|  | Other(ContourDomainOrWallLimit) | 17 | 0.650 | 0.650 |
|  | NoLegalStart | 12 | 0.308 | 0.308 |
|  | Other(ContourOrRasterResolution) | 11 | 0.097 | 0.097 |
|  | StrokeUnderMinimum | 0 | 0.026 | 0.026 |
|  | Access | 0 | 0.009 | 0.009 |
|  | **Level total** | 105 | 9.088 | 9.088 |
| 3 | Other(ContourLoadLimit) | 1 | 48.463 | 35.517 |
|  | Access | 0 | 33.855 | 4.992 |
|  | Climb | 0 | 10.063 | 6.003 |
|  | Other(UnobservedCandidate) | 4 | 4.386 | 4.386 |
|  | Other(ContourCurvatureOrCrossing) | 0 | 3.015 | 1.591 |
|  | Other(ContourOrRasterResolution) | 1 | 0.149 | 0.149 |
|  | Other(NoRemovingStep) | 1 | 0.097 | 0.097 |
|  | Other(ContourDomainOrWallLimit) | 0 | 0.009 | 0.009 |
|  | **Level total** | 7 | 100.037 | 52.743 |
| 4 | Other(ContourLoadLimit) | 1 | 53.473 | 53.473 |
|  | Other(UnobservedCandidate) | 0 | 10.978 | 10.978 |
|  | Access | 0 | 2.373 | 2.373 |
|  | **Level total** | 1 | 66.823 | 66.823 |
| 5 | Other(ContourLoadLimit) | 1 | 10.767 | 10.767 |
|  | Access | 0 | 1.248 | 1.248 |
|  | Other(UnobservedCandidate) | 0 | 0.914 | 0.914 |
|  | NoLegalStart | 0 | 0.343 | 0.343 |
|  | Other(ContourDomainOrWallLimit) | 9 | 0.176 | 0.176 |
|  | Climb | 1 | 0.035 | 0.035 |
|  | **Level total** | 11 | 13.482 | 13.482 |
| 7 | Other(ContourLoadLimit) | 1 | 7.260 | 7.260 |
|  | Access | 35 | 2.461 | 2.461 |
|  | Other(UnobservedCandidate) | 0 | 1.828 | 1.828 |
|  | NoLegalStart | 5 | 1.090 | 1.090 |
|  | **Level total** | 41 | 12.639 | 12.639 |
| 10 | Other(ContourLoadLimit) | 3 | 1.081 | 1.081 |
|  | Other(ContourDomainOrWallLimit) | 30 | 0.888 | 0.888 |
|  | Access | 45 | 0.738 | 0.738 |
|  | **Level total** | 78 | 2.707 | 2.707 |
| 11 | Access | 7 | 278.358 | 119.698 |
|  | Other(ContourLoadLimit) | 2 | 52.743 | 40.860 |
|  | Other(ContourDomainOrWallLimit) | 60 | 4.395 | 4.289 |
|  | Other(NoRemovingStep) | 3 | 4.017 | 4.017 |
|  | Other(UnobservedCandidate) | 0 | 2.848 | 2.716 |
|  | Climb | 10 | 2.250 | 2.162 |
|  | Other(ContourCurvatureOrCrossing) | 0 | 0.352 | 0.334 |
|  | **Level total** | 82 | 344.962 | 174.076 |
| 12 | Access | 3 | 185.687 | 69.328 |
|  | Other(ContourLoadLimit) | 7 | 10.881 | 10.881 |
|  | Other(UnobservedCandidate) | 0 | 8.358 | 2.399 |
|  | Other(ContourDomainOrWallLimit) | 0 | 2.505 | 2.197 |
|  | Other(NoRemovingStep) | 1 | 1.362 | 1.362 |
|  | Other(ContourOrRasterResolution) | 1 | 0.325 | 0.325 |
|  | Climb | 0 | 0.035 | 0.035 |
|  | **Level total** | 12 | 209.153 | 86.528 |
| 13 | Other(ContourDomainOrWallLimit) | 2 | 2.856 | 0.290 |
|  | Climb | 0 | 2.355 | 0.624 |
|  | Access | 0 | 2.215 | 1.187 |
|  | Other(ContourLoadLimit) | 0 | 0.009 | 0.000 |
|  | **Level total** | 2 | 7.436 | 2.101 |
| 14 | Other(ContourDomainOrWallLimit) | 43 | 2.610 | 0.149 |
|  | Climb | 4 | 0.606 | 0.114 |
|  | Access | 4 | 0.448 | 0.193 |
|  | Other(UnobservedCandidate) | 1 | 0.088 | 0.000 |
|  | Other(ContourOrRasterResolution) | 1 | 0.035 | 0.009 |
|  | **Level total** | 53 | 3.788 | 0.466 |

### Bites and link choice on

| Level | Blocker | Dominant components | Reachable mm² | Kernel-cleared overlap mm² |
| --- | --- | --- | --- | --- |
| 0 | Other(UnobservedCandidate) | 102 | 5.546 | 5.546 |
|  | Other(ContourLoadLimit) | 2 | 2.593 | 2.593 |
|  | NoLegalStart | 9 | 1.477 | 1.477 |
|  | Other(ContourOrRasterResolution) | 32 | 0.290 | 0.290 |
|  | Other(ContourDomainOrWallLimit) | 12 | 0.211 | 0.211 |
|  | Access | 0 | 0.053 | 0.053 |
|  | StrokeUnderMinimum | 0 | 0.026 | 0.026 |
|  | **Level total** | 157 | 10.195 | 10.195 |
| 1 | Other(UnobservedCandidate) | 64 | 6.170 | 6.170 |
|  | Other(ContourLoadLimit) | 1 | 1.828 | 1.828 |
|  | Other(ContourDomainOrWallLimit) | 17 | 0.650 | 0.650 |
|  | NoLegalStart | 12 | 0.308 | 0.308 |
|  | Other(ContourOrRasterResolution) | 11 | 0.097 | 0.097 |
|  | StrokeUnderMinimum | 0 | 0.026 | 0.026 |
|  | Access | 0 | 0.009 | 0.009 |
|  | **Level total** | 105 | 9.088 | 9.088 |
| 3 | Other(ContourLoadLimit) | 1 | 46.310 | 33.363 |
|  | Access | 0 | 33.855 | 4.992 |
|  | Climb | 0 | 9.940 | 5.880 |
|  | Other(UnobservedCandidate) | 4 | 4.386 | 4.386 |
|  | Other(ContourCurvatureOrCrossing) | 0 | 3.208 | 1.784 |
|  | Other(ContourOrRasterResolution) | 1 | 0.149 | 0.149 |
|  | Other(NoRemovingStep) | 1 | 0.097 | 0.097 |
|  | Other(ContourDomainOrWallLimit) | 0 | 0.009 | 0.009 |
|  | **Level total** | 7 | 97.954 | 50.660 |
| 4 | Other(ContourLoadLimit) | 1 | 53.473 | 53.473 |
|  | Other(UnobservedCandidate) | 0 | 10.978 | 10.978 |
|  | Access | 0 | 2.373 | 2.373 |
|  | **Level total** | 1 | 66.823 | 66.823 |
| 5 | Other(ContourLoadLimit) | 1 | 10.767 | 10.767 |
|  | Access | 0 | 1.248 | 1.248 |
|  | Other(UnobservedCandidate) | 0 | 0.914 | 0.914 |
|  | NoLegalStart | 0 | 0.343 | 0.343 |
|  | Other(ContourDomainOrWallLimit) | 9 | 0.176 | 0.176 |
|  | Climb | 1 | 0.035 | 0.035 |
|  | **Level total** | 11 | 13.482 | 13.482 |
| 7 | Other(ContourLoadLimit) | 1 | 7.260 | 7.260 |
|  | Access | 35 | 2.461 | 2.461 |
|  | Other(UnobservedCandidate) | 0 | 1.828 | 1.828 |
|  | NoLegalStart | 5 | 1.090 | 1.090 |
|  | **Level total** | 41 | 12.639 | 12.639 |
| 10 | Other(ContourLoadLimit) | 3 | 1.081 | 1.081 |
|  | Other(ContourDomainOrWallLimit) | 30 | 0.888 | 0.888 |
|  | Access | 45 | 0.738 | 0.738 |
|  | **Level total** | 78 | 2.707 | 2.707 |
| 11 | Access | 7 | 240.363 | 81.703 |
|  | Other(ContourLoadLimit) | 8 | 53.297 | 41.414 |
|  | Other(NoRemovingStep) | 3 | 5.537 | 5.537 |
|  | Other(ContourDomainOrWallLimit) | 64 | 4.729 | 4.623 |
|  | Other(UnobservedCandidate) | 0 | 2.848 | 2.716 |
|  | Climb | 11 | 2.443 | 2.355 |
|  | Other(ContourCurvatureOrCrossing) | 0 | 0.352 | 0.334 |
|  | **Level total** | 93 | 309.568 | 138.683 |
| 12 | Access | 3 | 178.040 | 61.488 |
|  | Other(ContourLoadLimit) | 7 | 9.765 | 9.765 |
|  | Other(UnobservedCandidate) | 0 | 7.312 | 1.477 |
|  | Other(NoRemovingStep) | 0 | 0.677 | 0.439 |
|  | Other(ContourOrRasterResolution) | 1 | 0.325 | 0.325 |
|  | Climb | 0 | 0.035 | 0.035 |
|  | **Level total** | 11 | 196.154 | 73.529 |
| 13 | Other(ContourDomainOrWallLimit) | 2 | 2.856 | 0.290 |
|  | Climb | 0 | 2.355 | 0.624 |
|  | Access | 0 | 2.215 | 1.187 |
|  | Other(ContourLoadLimit) | 0 | 0.009 | 0.000 |
|  | **Level total** | 2 | 7.436 | 2.101 |
| 14 | Other(ContourDomainOrWallLimit) | 43 | 2.610 | 0.149 |
|  | Climb | 4 | 0.606 | 0.114 |
|  | Access | 4 | 0.448 | 0.193 |
|  | Other(UnobservedCandidate) | 1 | 0.088 | 0.000 |
|  | Other(ContourOrRasterResolution) | 1 | 0.035 | 0.009 |
|  | **Level total** | 53 | 3.788 | 0.466 |

### Bite-stage observations on kernel-behind levels

Each row measures the union of actual target-mask squares observed in that reason; the same cell may appear in multiple rows. Search-budget and first-step-aim entries in a failed visit count aggregate station refusals and do not order those refusals. These do not supersede the ordinary first planning blocker above.

| Level | Bite-stage evidence | Masked events | Reachable overlap mm² | Kernel-cleared overlap mm² |
| --- | --- | --- | --- | --- |
| 3 | bite leftover without a certified removing stroke | 1 | 92.865 | 45.571 |
| 3 | failed visit reports SearchBudget among alternatives | 1 | 92.865 | 45.571 |
| 4 | bite leftover without a certified removing stroke | 5 | 66.823 | 66.823 |
| 4 | failed visit reports SearchBudget among alternatives | 2 | 66.823 | 66.823 |
| 11 | bite leftover without a certified removing stroke | 34 | 245.839 | 102.586 |
| 11 | failed visit reports SearchBudget among alternatives | 24 | 245.839 | 102.586 |
| 11 | bite target without bordering commit | 1 | 53.859 | 26.420 |
| 11 | bite patch below the R²/4 area floor | 21 | 1.107 | 0.932 |
| 12 | bite leftover without a certified removing stroke | 31 | 195.680 | 73.055 |
| 12 | failed visit reports SearchBudget among alternatives | 21 | 195.680 | 73.055 |
| 12 | bite patch below the R²/4 area floor | 2 | 0.018 | 0.018 |
| 13 | bite leftover without a certified removing stroke | 3 | 7.436 | 2.101 |
| 13 | failed visit reports SearchBudget among alternatives | 1 | 7.436 | 2.101 |

Recorded station refusals from failed visits whose target masks intersect current reachable residue. These counts include multiple attempts on the same component.

| Station refusal label | Count |
| --- | --- |
| stroke leaves the nested family | 1351 |
| centre domain | 323 |
| stroke length below R/2 | 83 |
| no removal | 80 |
| bite heading search limit | 49 |
| load | 38 |
| direction | 28 |
| stroke removal below R²/20 | 15 |
| new thin reachable stock | 13 |
| protected | 2 |

### Final components below the configured scout area floor

These geometric counts use each final component’s measured area. A final component below R²/4 can be the remnant of a larger scout target. Only explicit `bite patch below the R²/4 area floor` reach over the traced scout mask establishes `UnderAreaFloor`. The small-component columns are descriptive and do not substitute for that evidence.

| Level | Off final components under floor | Off reachable mm² | Off kernel-cleared mm² | On final components under floor | On reachable mm² | On kernel-cleared mm² |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | 157 | 10.195 | 10.195 | 157 | 10.195 | 10.195 |
| 1 | 105 | 9.088 | 9.088 | 105 | 9.088 | 9.088 |
| 3 | 6 | 4.641 | 4.641 | 6 | 4.641 | 4.641 |
| 4 | 0 | 0.000 | 0.000 | 0 | 0.000 | 0.000 |
| 5 | 10 | 0.158 | 0.158 | 10 | 0.158 | 0.158 |
| 7 | 40 | 1.125 | 1.125 | 40 | 1.125 | 1.125 |
| 10 | 78 | 2.707 | 2.707 | 78 | 2.707 | 2.707 |
| 11 | 80 | 7.427 | 7.233 | 91 | 8.288 | 8.095 |
| 12 | 10 | 0.483 | 0.483 | 9 | 0.475 | 0.475 |
| 13 | 2 | 7.436 | 2.101 | 2 | 7.436 | 2.101 |
| 14 | 53 | 3.788 | 0.466 | 53 | 3.788 | 0.466 |

## Run 39b · Earlier swept starts

This section supersedes the Run 39 tracker signature above. The wavefront at-commit adapter retains its existing commit-time scheduling. The experiment invokes the new tracker call read-only against the frozen wavefront tapes, with `S5_BITES=1`.

```rust
pub(crate) fn plan_bites(
    stock: BiteStock<'_>,
    domain: &TravelDomain,
    component: LeftoverComponent<'_>,
    cursor: PathPoint,
    starts: &[SweptStart],
) -> Result<BitePlan, BiteGap>

pub(crate) fn bordering_swept_starts(
    level: &Level,
    component: LeftoverComponent<'_>,
    history: &[PathPoint],
) -> Vec<SweptStart>
```

A `SweptStart` is a world XY point in mm, a heading prior, and its vertex index in the chronological current-level history. Its address and floor sweep are verified. The history helper enumerates both endpoints of floor cuts and floor-reaching entry endpoints within one radius plus one stepover of the live component. Travel vertices alone do not fabricate a swept station. The supplied `TravelDomain` includes the legal centre and protected rings. The right-side climb and load checks are unchanged.

The planner checks up to 64 unique pose/heading pairs ordered by the exact-stop rapid lower bound and deterministic geometric ties. Within that set it checks direct and routed floor access with the Run 38c chooser. It orders certified floor reaches by exact-stop seconds, then considers the priced full-height re-entry alternatives. The full-height option uses the shared lift emitter, nominal axial access, the rounded axial cap at both ends, and inflated clearance for any low rapid. The posted checks use the existing 0.0001 mm `POSTED_TOLERANCE_MM`. The connector carries actual motion kinds and a pre-certified reverse. Every stroke uses the existing continuous cut and exact own-retrace proof. The heading search is bounded by the shared 65,536-offer ceiling. Failure with no witnessed border is `NoBorderingSweep`. An incomplete reach search is `SearchBudget`.

The tracker supplies the actual current pose and ordered, world-frame current-floor tape ending at that pose. It also supplies current and prior-level swept columns with the blank and flute model, the matching legal and protected domain, the R/64 component and neighbouring live cell centres, and the section settings. A tracker with a complete tape can derive the start set directly. A compact stock map alone omits the vertex provenance and the prior continuous capsules. The caller executes `approach`, the certified strokes and their exact reverses, the cleared path to the selected station, and `return_to_cursor`. It commits each new cut to stock before later planning. Components without a bordering sweep remain for a separate entry operation.

The synthetic pinch has only one supplied earlier start, across a completed lift. The API returned a certified lift and re-entry, two strokes clearing 0.436523 mm², and the exact return cursor. The synthetic component without a bordering sweep returned its full area as `NoBorderingSweep`. The frozen 91.810547 mm² Mold L11 focused window from Run 39 supplied 1,152 geometric candidates. The bounded call cleared 0 mm² and recorded `SearchBudget` for that window.

### Wavefront Mold diagnosis

These are the eleven Run 39 diagnosis levels, now evaluated on the final posting-proof path with both flags on. The actual cursor is the last recorded pose, a terminal withdrawal on each level. To distinguish that move from the tracker’s interrupted cut history, the second census backs up just the final vertical withdrawal and asks which components have an earlier border but no border in the remaining continuous floor cut suffix.

| Level | Actual cursor components / mm² | Before final withdrawal components / mm² | New call area at actual cursor, mm² |
| --- | ---: | ---: | ---: |
| 0 | 157 / 10.195 | 0 / 0.000 | 0.000 |
| 1 | 105 / 9.088 | 0 / 0.000 | 0.000 |
| 3 | 7 / 97.928 | 6 / 4.641 | 3.867 |
| 4 | 1 / 66.823 | 0 / 0.000 | 0.000 |
| 5 | 11 / 13.482 | 7 / 0.088 | 0.000 |
| 7 | 41 / 12.639 | 0 / 0.000 | 0.000 |
| 10 | 78 / 2.707 | 0 / 0.000 | 0.000 |
| 11 | 82 / 344.962 | 74 / 60.864 | 0.000 |
| 12 | 9 / 373.641 | 8 / 373.632 | 0.000 |
| 13 | 2 / 7.436 | 1 / 0.026 | 0.000 |
| 14 | 53 / 3.788 | 35 / 2.101 | 0.000 |
| **Total** | **546 / 942.688** | **131 / 441.352** | **3.867** |

The kernel clears 593.227 mm² within the actual-cursor class and 289.081 mm² within the pre-withdrawal class. The independent component calls propose one 16-chord L3 stroke reached by lift, clearing a predicted 3.867188 mm² of its component. None of the 131 pre-withdrawal targets yields a stroke. In the actual-cursor census 538 return the area-floor gap, six return SearchBudget and one returns Access. At L11 the 283.676 mm² component has 2,142 swept vertices and exhausts the bounded search. The 53.859 mm² component has five candidates and returns Access. The two large L12 components also record SearchBudget. The reported areas are independent predictions from the frozen stock snapshot, with each component probed once. [Actual cursor receipts](/private/tmp/s5-run39/39b/mold-all-summary.txt) · [Pre-withdrawal receipts](/private/tmp/s5-run39/39b/mold-before-exit-summary.txt)

### Tracker Mold L11 handoff

The width-Auto tracker planner at `dc7c9a5` was rebuilt in scratch with the Box's `7cc1556` retirement trace patch. Its L0–L11 chronological replay captured visit 261 with 33 active sites and the principal 45,777-cell C15 patch (402.336914 mm² at R/64). The cursor was a Link 270 chords after the previous cut. The local capture has 25,487 path points and 21,358 captured chronological sweeps. The archived Box receipt has 25,489 and 21,338. Repeating with the Oracle export and with the older posted-stock model produced the same local capture SHA-256 `e727b593899f86c410c68204493aac97785fd7b53bfba773fd053a7b81b5ada2`. The geometry and retirement identity reproduce, and the exact archived tape is unavailable.

The 39b scratch test reconstructed chronological stock directly from the captured sweep pairs. The query returned 417 bordering swept candidate vertices, reached the chosen station via a certified 1.026 s stay-down route, and produced one 9.186486 mm stroke in 20 chords. It removed 931 target cells or 8.182617 mm² (2.03%) at a 47.8125° peak. SearchBudget left 394.154297 mm² after 8,848 heading probes. Independent target-cell capsule replay hits the same 931 cells at planned coordinates and at four-decimal output coordinates. The probe did not alter the supplied stock or append to the tracker schedule.

Evidence under `/private/tmp/s5-run39/39b/`: `box-trace/level-11-035-retirement.json`, `box-retirement-probe.json`, `box-api-probe-result.log`, and the archived `box-fixture/mold-l11.md`.

### 39b gates

The frozen 39b binary freshly replanned all 64 coupons and 37 sample levels in each mode. All 202 path and posting evidence payloads match final Run 39 byte for byte with equal deterministic fields. All 37 disabled levels and 64 disabled coupons match d77638bb. The comparison also checks the source fixtures and model hashes. Pinned production, independent replay and strict decoded receipts were reused on those identical complete inputs. [Schedule parity](/private/tmp/s5-run39/39b/sample-parity.json) · [Production gate receipts](/private/tmp/s5-run39/39b/sample-gate-results.json)

All six production motion gates remain zero with camcheck exits 0/0/101 off and 0/0/0 on. The disabled Manifold result retains its timing-only failure. Native posted coverage remains 37/37 levels per mode and 62/64 coupons per mode, with the two existing t/u rotate omissions. All five sample strokes and twenty coupon strokes contain multiple chords. The strict common-tolerance audit covers the same 2,070 decoded fed legs and found no stock contact.

## Run 39c · Length-proportional continuous proof work

The existing 250,000-test budget covered four R/64 travel bands in a nominal R/16 bite. The new budget gives longer continuous-proof chords 62,500 tests per travel band. The exact travel stations, chronological capsules, direction/load limits, complete-chord coverage and fail-closed result are unchanged. A short chord retains its original work allowance. This applies wherever continuous proof is already active, including the ordinary contour checks after a bite. Those calls require a bite receipt in the flag-on trial. The new budget does not activate continuous proof on default paths.

The ordinary checks matter to Mold. An isolated L12 replay seeded by the archived posted L0–L11 prefix reproduced all 16,291 release-path poses and the gap exactly with the fixed budget. The fixed proof exhausted its work on ordinary contour chords of 0.747062 and 1.496240 mm. The same length-scaled budget restricted to bite chords retained the large ordinary-contour gap. Extending the identical proof-work allowance to all active checks removed that stop. Independent wrong-direction and above-normal length were exactly zero in all three controls.

| Isolated L12 proof policy | Residue mm² | Process CPU s |
| --- | ---: | ---: |
| Fixed 250,000 | 373.640625 | 112.84 |
| Proportional for long bite chords | 373.913086 | 114.69 |
| Proportional for all active continuous checks | 190.766602 | 151.47 |

The paired process timings include identical prior-stock loading and the isolated planning/posting step. The selected policy recovered 183.146 mm² compared with the long-bite-only control at +36.78 process CPU s. This was why the run uses a single proportional allowance for active proof calls.

On the focused p mirror control, the 14.8125 mm coalesced bite chord now receives 9,875,000 tests for its 158 travel bands. The final whole-chord certificate passes, the 14-chord bite cuts 22.686451 mm, and every recorded independent wrong/over value is exactly zero. There are no finishing allowances. The fixed-budget control returned the 17,672-pose disabled path without a bite.

| Focused p mirror proof policy | Residue mm² | Process CPU s |
| --- | ---: | ---: |
| Fixed 250,000 | 348.169922 | 20.16 |
| Proportional for long bite chords | 410.748047 | 22.90 |
| Proportional for all active continuous checks | 353.786133 | 35.43 |

The selected policy spends +15.27 CPU s compared with the fixed p control. It leaves 56.962 mm² less than the long-bite-only arm. The peak on the original rejected ordinary chord remained 50.653309° continuously against 50.130296° allowed. The new p tape omits that witness. [Fixed/long-bite/all proof receipts](/private/tmp/s5-run39/39c-proof)

### Coupon results and focused tests

Every coupon was replanned and checked for decoded coverage before the sample plans started. All 64 disabled paths match d77638bb. Fifteen opt-in paths changed against 39b, with exactly unchanged independent wrong-direction and above-normal lengths. The opt-in changes were e dump, o base/rotate/shift/double/wall-plus/dump, and all eight p variants. Coverage remains 62/64 in each mode. The same t and u rotate source omissions account for both failures. The separate native bite check passed all 34 opt-in strokes across 17 coupon variants, up from 20 strokes across 10 variants in 39b. The changed p mirror has complete posted coverage.

The frozen 39c release reran the focused p mirror control in 31.704 process CPU s with 0 mm wrong-direction and 0 mm over-normal. The focused earlier-swept lift, no-border gap and frozen L11 API tests all passed on 39c. [Coupon coverage](/private/tmp/s5-run39/39c/coupon-posting-results.json) · [Focused p replay](/private/tmp/s5-run39/39c/focused-p-mirror.json) · [API tests](/private/tmp/s5-run39/39c/focused.log)

### Mold whole-schedule residue and planning time

All residues use the same reachable R/64 measure. The timing columns are the sum of measured per-level planner wall clocks. Host load and concurrent gate jobs differ between runs. The matched-prefix process CPU times above measure the added proof work.

| Level | 39-start mm² | 39-end mm² | 39c mm² | Kernel mm² | 39-start plan s | 39-end plan s | 39b plan s | 39c plan s |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 10.195 | 10.195 | 10.195 | 0.000 | 0.192 | 0.157 | 0.134 | 0.107 |
| 1 | 9.088 | 9.088 | 9.088 | 0.000 | 0.304 | 0.332 | 0.398 | 0.214 |
| 2 | 0.000 | 0.000 | 0.000 | 0.000 | 0.061 | 0.049 | 0.063 | 0.038 |
| 3 | 97.954 | 97.928 | 97.928 | 47.294 | 31.213 | 34.097 | 34.496 | 18.982 |
| 4 | 66.823 | 66.823 | 66.823 | 0.000 | 15.349 | 13.880 | 26.099 | 11.308 |
| 5 | 13.482 | 13.482 | 13.482 | 0.000 | 0.093 | 0.092 | 0.262 | 0.078 |
| 6 | 0.000 | 0.000 | 0.000 | 0.000 | 9.664 | 9.638 | 24.243 | 8.826 |
| 7 | 12.639 | 12.639 | 12.639 | 0.000 | 0.027 | 0.025 | 0.061 | 0.023 |
| 8 | 0.000 | 0.000 | 0.000 | 0.000 | 0.043 | 0.042 | 0.135 | 0.038 |
| 9 | 0.000 | 0.000 | 0.000 | 0.009 | 0.025 | 0.024 | 0.027 | 0.023 |
| 10 | 2.707 | 2.707 | 2.707 | 0.009 | 0.018 | 0.018 | 0.020 | 0.016 |
| 11 | 309.568 | 344.962 | 344.962 | 170.886 | 83.957 | 74.272 | 144.424 | 49.252 |
| 12 | 196.154 | 373.641 | 190.767 | 122.625 | 70.863 | 48.060 | 45.539 | 57.046 |
| 13 | 7.436 | 7.436 | 7.436 | 5.335 | 6.129 | 1.326 | 1.358 | 1.290 |
| 14 | 3.788 | 3.788 | 3.788 | 3.322 | 0.053 | 0.041 | 0.042 | 0.040 |
| 15 | 0.791 | 0.791 | 0.791 | 0.791 | 0.028 | 0.026 | 0.026 | 0.024 |
| 16 | 0.000 | 0.000 | 0.000 | 0.000 | 0.013 | 0.010 | 0.011 | 0.009 |
| 17 | 0.000 | 0.000 | 0.000 | 0.000 | 0.415 | 0.363 | 0.358 | 0.349 |
| **Total** | **730.626** | **943.479** | **760.605** | **350.271** | **218.447** | **182.453** | **277.695** | **147.664** |

Mold recovers 182.874 mm² from 39b, all on L12. L12 ends 5.388 mm² below the 39-start result. The whole schedule is still 29.979 mm² above 39-start and 410.335 mm² above the kernel. L11 accounts for +35.394 mm² versus 39-start, with its existing posting-proof path unchanged by 39c. The matched L12 replay costs +38.63 process CPU s against the fixed budget.

### Decoded Mold L12 rounding fringe

L12 NC line 45220 is part of the reopened wall slide. The rounded centreline differs from the certified line by 0.000051548 mm. Its raw protected and domain deficit is 0.000033427 mm. Of its 0.000161912 mm² live rounding fringe, 0.000037605 mm² lies on the protected side of the nominal boundary. Both integration resolutions found the same protected area. The largest protected fringe on one ordinary Mold cut is 0.000505653 mm². The bite stays within the shared 0.0001 mm certificate envelope. The stricter diagnostic that counts any protected live rounding fringe has one witness. The exact reversed return has zero stock contact. [Mold bite rounding audit](/private/tmp/s5-run39/39c/strict/mold/bite-cuts/summary.json)

### Sample gates

| Sample | Mode | Camcheck exit | Production zeros | Posted coverage | Raw wrong/over unchanged levels | Whole planner elapsed s, 39b → 39c |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | flag-off | 0 | 0.0 / 0.0 / 0 / 0 / 0 / 0 | 7/7 | 7/7 | 119.322 → 52.777 |
| Mold | flag-off | 0 | 0.0 / 0.0 / 0 / 0 / 0 / 0 | 18/18 | 18/18 | 169.278 → 77.604 |
| Manifold | flag-off | 101 | 0.0 / 0.0 / 0 / 0 / 0 / 0 | 12/12 | 12/12 | 407.609 → 202.178 |
| Bracket | flag-on | 0 | 0.0 / 0.0 / 0 / 0 / 0 / 0 | 7/7 | 7/7 | 146.901 → 68.065 |
| Mold | flag-on | 0 | 0.0 / 0.0 / 0 / 0 / 0 / 0 | 18/18 | 18/18 | 467.800 → 262.683 |
| Manifold | flag-on | 0 | 0.0 / 0.0 / 0 / 0 / 0 / 0 | 12/12 | 12/12 | 811.000 → 614.345 |

### Strict decoded geometry

| Sample | Fed-air chords | Bite travel chords | Bite cut lines | Max domain excursion, cut / air / bite travel / bite cut (mm) | Max protection deficit, cut / air / bite travel / bite cut (mm) | Stock contacts on travel | Outside shared envelope | Bite protected live fringe (mm²) | Link/bite no worse |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 79 | 0 | 0 | 0.00095371 / 0.00005139 / 0.00000000 / 0.00000000 | 0.00099686 / 0.00003450 / 0.00000000 / 0.00000000 | 0 | 0 | 0.00000000 | True |
| Mold | 434 | 180 | 102 | 0.00007439 / 0.00003343 / 0.00003343 / 0.00003343 | 0.00098728 / 0.00003343 / 0.00003343 / 0.00003343 | 0 | 0 | 0.00003761 | True |
| Manifold | 1455 | 57 | 13 | 0.00013985 / 0.00005825 / 0.00000000 / 0.00000000 | 0.00097598 / 0.00004921 / 0.00000000 / 0.00000000 | 0 | 0 | 0.00000000 | True |

### Coupons

| Mode | Posted coverage | Coverage failures | Paths exactly match 39b | Paths exactly match d77638bb | Single-chord bites |
| --- | --- | --- | --- | --- | --- |
| flag-off | 62/64 | t-wall-wedge-30 rotate, u-wall-wedge-60 rotate | 64 | 64 | 0 |
| flag-on | 62/64 | t-wall-wedge-30 rotate, u-wall-wedge-60 rotate | 49 | — | 0 |

The six production columns are link violations, wrong direction, rapid collisions, entry violations, omitted cuts and omitted entries. The disabled Manifold exit 101 is its inherited timing gate. All 37 flags-off level payloads and all 64 flags-off coupon payloads match d77638bb. Independent sample lengths are bit-exact to the disabled baseline on all 37 levels in each mode, including the inherited 0.412012 mm above normal on Manifold. All seven opt-in sample strokes have multiple chords. The live transport audit covers 2,205 decoded legs with zero stock contacts. All 115 physical bite cut commands stayed within the shared certificate envelope. The only raw protected live rounding fringe is the Mold L12 witness described above.

Manifold opt-in residue falls from 1,030.904 to 1,023.627 mm², versus 954.448 mm² for the kernel. The change is on L0 (45.176 → 37.898 mm²). Disabled residue stays 1,032.768 mm². Bracket’s enabled path is identical.

[Sample and coupon gate receipts](/private/tmp/s5-run39/39c/summary.json) · [Per-level independent lengths](/private/tmp/s5-run39/39c/raw-gate-comparison.json) · [Strict decoded geometry receipts](/private/tmp/s5-run39/39c/strict-summary.json)

### Non-cutting time by link kind

The pinned non-cutting total is fed links plus rapids. Fed entry descent is listed separately and excluded from that total. Entry subtypes are a breakdown of the entry row. Z columns count pure axial NC blocks.

| Sample | Schedule | Exact non-cutting s | Estimated blended non-cutting s | Exact rapid s | Rapid vs kernel | Minimum lifts | Fed floor mm |
|---|---|---:|---:|---:|---|---:|---:|
| Bracket | kernel | 622.617 | 534.876 | 144.295 | reference | 424 | 7104.121 |
| Bracket | Off | 142.310 | 136.527 | 55.681 | pass | 130 | 89.715 |
| Bracket | 39b | 124.183 | 118.153 | 78.386 | pass | 96 | 324.987 |
| Bracket | 39c | 124.183 | 118.153 | 78.386 | pass | 96 | 324.987 |
| Mold | kernel | 542.651 | 470.402 | 118.614 | reference | 371 | 6951.672 |
| Mold | Off | 254.243 | 248.165 | 100.466 | pass | 338 | 372.629 |
| Mold | 39b | 199.176 | 183.815 | 103.005 | pass | 150 | 1923.750 |
| Mold | 39c | 212.486 | 191.491 | 103.532 | pass | 153 | 2291.317 |
| Manifold | kernel | 844.841 | 718.183 | 96.754 | reference | 326 | 15821.640 |
| Manifold | Off | 895.415 | 819.934 | 176.546 | fail | 1253 | 2576.342 |
| Manifold | 39b | 501.190 | 410.368 | 86.531 | pass | 164 | 10787.393 |
| Manifold | 39c | 501.563 | 411.004 | 86.615 | pass | 165 | 10798.883 |

### Bracket

| Build | Link kind | Count | Pinned exact-stop s | Estimated blended s | Fed Z count / s | Rapid Z count / s | Fed floor mm |
|---|---|---:|---:|---:|---:|---:|---:|
| kernel | Direct fed link | 316 | 17.478 | 17.478 | 0 / 0.000 | 0 / 0.000 | 460.987 |
| kernel | Stay-down route | 825 | 109.299 | 95.160 | 0 / 0.000 | 0 / 0.000 | 3595.959 |
| kernel | Exact retrace | 1805 | 164.249 | 90.647 | 0 / 0.000 | 0 / 0.000 | 3047.176 |
| kernel | Minimum lift | 424 | 321.746 | 321.746 | 848 / 178.874 | 0 / 0.000 | 0.000 |
| kernel | Full retract | 1 | 0.205 | 0.205 | 1 / 0.205 | 0 / 0.000 | 0.000 |
| kernel | Entry descent | 1 | 1.213 | 1.213 | 1 / 1.213 | 0 / 0.000 | 0.000 |
| kernel | Inter-level transfer | 6 | 9.640 | 9.640 | 0 / 0.000 | 6 / 1.423 | 0.000 |
| kernel | Entry descent (helix) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| kernel | Entry descent (ramp) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| kernel | Entry descent (plunge) | 1 | 1.213 | 1.213 | 1 / 1.213 | 0 / 0.000 | 0.000 |
| kernel | Non-cutting total |  | 622.617 | 534.876 |  |  |  |
| Off | Direct fed link | 4 | 0.300 | 0.300 | 0 / 0.000 | 0 / 0.000 | 8.620 |
| Off | Stay-down route | 9 | 5.249 | 4.185 | 0 / 0.000 | 0 / 0.000 | 58.433 |
| Off | Exact retrace | 1 | 0.027 | 0.027 | 0 / 0.000 | 0 / 0.000 | 0.218 |
| Off | Minimum lift | 130 | 129.812 | 125.092 | 262 / 37.404 | 55 / 9.725 | 22.444 |
| Off | Full retract | 2 | 0.615 | 0.615 | 0 / 0.000 | 2 / 0.585 | 0.000 |
| Off | Entry descent | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Inter-level transfer | 6 | 6.307 | 6.307 | 6 / 0.938 | 6 / 0.932 | 0.000 |
| Off | Entry descent (helix) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Entry descent (ramp) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Non-cutting total |  | 142.310 | 136.527 |  |  |  |
| 39b | Direct fed link | 7 | 0.548 | 0.548 | 0 / 0.000 | 0 / 0.000 | 16.331 |
| 39b | Stay-down route | 40 | 16.924 | 15.021 | 0 / 0.000 | 0 / 0.000 | 249.932 |
| 39b | Exact retrace | 1 | 0.027 | 0.027 | 0 / 0.000 | 0 / 0.000 | 0.218 |
| 39b | Minimum lift | 96 | 99.761 | 95.634 | 190 / 27.648 | 89 / 15.299 | 58.506 |
| 39b | Full retract | 2 | 0.615 | 0.615 | 0 / 0.000 | 2 / 0.585 | 0.000 |
| 39b | Entry descent | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Inter-level transfer | 6 | 6.307 | 6.307 | 6 / 0.938 | 6 / 0.932 | 0.000 |
| 39b | Entry descent (helix) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Entry descent (ramp) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Non-cutting total |  | 124.183 | 118.153 |  |  |  |
| 39c | Direct fed link | 7 | 0.548 | 0.548 | 0 / 0.000 | 0 / 0.000 | 16.331 |
| 39c | Stay-down route | 40 | 16.924 | 15.021 | 0 / 0.000 | 0 / 0.000 | 249.932 |
| 39c | Exact retrace | 1 | 0.027 | 0.027 | 0 / 0.000 | 0 / 0.000 | 0.218 |
| 39c | Minimum lift | 96 | 99.761 | 95.634 | 190 / 27.648 | 89 / 15.299 | 58.506 |
| 39c | Full retract | 2 | 0.615 | 0.615 | 0 / 0.000 | 2 / 0.585 | 0.000 |
| 39c | Entry descent | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Inter-level transfer | 6 | 6.307 | 6.307 | 6 / 0.938 | 6 / 0.932 | 0.000 |
| 39c | Entry descent (helix) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Entry descent (ramp) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Non-cutting total |  | 124.183 | 118.153 |  |  |  |

### Mold

| Build | Link kind | Count | Pinned exact-stop s | Estimated blended s | Fed Z count / s | Rapid Z count / s | Fed floor mm |
|---|---|---:|---:|---:|---:|---:|---:|
| kernel | Direct fed link | 721 | 65.070 | 65.070 | 0 / 0.000 | 0 / 0.000 | 2309.012 |
| kernel | Stay-down route | 751 | 89.118 | 75.483 | 0 / 0.000 | 0 / 0.000 | 2437.447 |
| kernel | Exact retrace | 1655 | 130.579 | 71.965 | 0 / 0.000 | 0 / 0.000 | 2205.213 |
| kernel | Minimum lift | 371 | 245.772 | 245.772 | 742 / 132.682 | 0 / 0.000 | 0.000 |
| kernel | Full retract | 6 | 2.390 | 2.390 | 6 / 0.579 | 0 / 0.000 | 0.000 |
| kernel | Entry descent | 16 | 255.405 | 255.405 | 1 / 0.827 | 5 / 0.316 | 0.000 |
| kernel | Inter-level transfer | 16 | 9.406 | 9.406 | 10 / 0.748 | 16 / 1.775 | 0.000 |
| kernel | Entry descent (helix) | 11 | 132.222 | 132.222 | 0 / 0.000 | 2 / 0.126 | 0.000 |
| kernel | Entry descent (ramp) | 16 | 122.356 | 122.356 | 0 / 0.000 | 3 / 0.190 | 0.000 |
| kernel | Entry descent (plunge) | 1 | 0.827 | 0.827 | 1 / 0.827 | 0 / 0.000 | 0.000 |
| kernel | Non-cutting total |  | 542.651 | 470.402 |  |  |  |
| Off | Direct fed link | 7 | 0.452 | 0.384 | 0 / 0.000 | 0 / 0.000 | 7.448 |
| Off | Stay-down route | 55 | 17.727 | 14.120 | 0 / 0.000 | 0 / 0.000 | 344.385 |
| Off | Exact retrace | 13 | 0.561 | 0.561 | 0 / 0.000 | 0 / 0.000 | 7.869 |
| Off | Minimum lift | 338 | 227.357 | 224.953 | 657 / 88.470 | 108 / 14.937 | 12.927 |
| Off | Full retract | 2 | 0.667 | 0.667 | 1 / 0.010 | 2 / 0.510 | 0.000 |
| Off | Entry descent | 16 | 84.782 | 84.782 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Inter-level transfer | 16 | 7.479 | 7.479 | 16 / 2.688 | 11 / 1.123 | 0.000 |
| Off | Entry descent (helix) | 11 | 15.541 | 15.541 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Entry descent (ramp) | 26 | 69.240 | 69.240 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Non-cutting total |  | 254.243 | 248.165 |  |  |  |
| 39b | Direct fed link | 43 | 4.393 | 3.780 | 0 / 0.000 | 0 / 0.000 | 179.576 |
| 39b | Stay-down route | 171 | 58.963 | 47.322 | 0 / 0.000 | 0 / 0.000 | 1706.995 |
| 39b | Exact retrace | 18 | 3.411 | 0.870 | 0 / 0.000 | 0 / 0.000 | 34.884 |
| 39b | Minimum lift | 150 | 124.256 | 123.690 | 281 / 37.527 | 117 / 16.545 | 2.294 |
| 39b | Full retract | 2 | 0.667 | 0.667 | 1 / 0.010 | 2 / 0.510 | 0.000 |
| 39b | Entry descent | 16 | 84.782 | 84.782 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Inter-level transfer | 16 | 7.485 | 7.485 | 16 / 2.688 | 11 / 1.123 | 0.000 |
| 39b | Entry descent (helix) | 11 | 15.541 | 15.541 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Entry descent (ramp) | 26 | 69.240 | 69.240 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Non-cutting total |  | 199.176 | 183.815 |  |  |  |
| 39c | Direct fed link | 45 | 4.493 | 3.880 | 0 / 0.000 | 0 / 0.000 | 180.936 |
| 39c | Stay-down route | 198 | 67.088 | 52.604 | 0 / 0.000 | 0 / 0.000 | 2036.157 |
| 39c | Exact retrace | 22 | 6.699 | 1.368 | 0 / 0.000 | 0 / 0.000 | 71.930 |
| 39c | Minimum lift | 153 | 126.056 | 125.490 | 287 / 38.664 | 117 / 16.545 | 2.294 |
| 39c | Full retract | 2 | 0.667 | 0.667 | 1 / 0.010 | 2 / 0.510 | 0.000 |
| 39c | Entry descent | 16 | 84.782 | 84.782 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Inter-level transfer | 16 | 7.482 | 7.482 | 16 / 2.688 | 11 / 1.123 | 0.000 |
| 39c | Entry descent (helix) | 11 | 15.541 | 15.541 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Entry descent (ramp) | 26 | 69.240 | 69.240 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Non-cutting total |  | 212.486 | 191.491 |  |  |  |

### Manifold

| Build | Link kind | Count | Pinned exact-stop s | Estimated blended s | Fed Z count / s | Rapid Z count / s | Fed floor mm |
|---|---|---:|---:|---:|---:|---:|---:|
| kernel | Direct fed link | 2241 | 220.984 | 220.984 | 0 / 0.000 | 0 / 0.000 | 7226.899 |
| kernel | Stay-down route | 1288 | 184.719 | 152.319 | 0 / 0.000 | 0 / 0.000 | 5360.038 |
| kernel | Exact retrace | 2868 | 198.276 | 104.019 | 0 / 0.000 | 0 / 0.000 | 3234.703 |
| kernel | Minimum lift | 326 | 223.501 | 223.501 | 652 / 136.403 | 0 / 0.000 | 0.000 |
| kernel | Full retract | 15 | 6.818 | 6.818 | 15 / 1.252 | 0 / 0.000 | 0.000 |
| kernel | Entry descent | 17 | 418.286 | 418.286 | 1 / 1.213 | 14 / 0.885 | 0.000 |
| kernel | Inter-level transfer | 11 | 9.658 | 9.658 | 2 / 0.150 | 11 / 2.647 | 0.000 |
| kernel | Entry descent (helix) | 12 | 306.118 | 306.118 | 0 / 0.000 | 11 / 0.696 | 0.000 |
| kernel | Entry descent (ramp) | 16 | 110.955 | 110.955 | 0 / 0.000 | 3 / 0.190 | 0.000 |
| kernel | Entry descent (plunge) | 1 | 1.213 | 1.213 | 1 / 1.213 | 0 / 0.000 | 0.000 |
| kernel | Non-cutting total |  | 844.841 | 718.183 |  |  |  |
| Off | Direct fed link | 1 | 0.243 | 0.243 | 0 / 0.000 | 0 / 0.000 | 13.299 |
| Off | Stay-down route | 473 | 106.509 | 77.699 | 0 / 0.000 | 0 / 0.000 | 1951.561 |
| Off | Exact retrace | 354 | 57.474 | 10.914 | 0 / 0.000 | 0 / 0.000 | 610.743 |
| Off | Minimum lift | 1253 | 720.529 | 720.418 | 2494 / 494.638 | 53 / 8.339 | 0.739 |
| Off | Full retract | 3 | 1.236 | 1.236 | 1 / 0.008 | 3 / 1.045 | 0.000 |
| Off | Entry descent | 16 | 143.501 | 143.501 | 0 / 0.000 | 1 / 0.075 | 0.000 |
| Off | Inter-level transfer | 11 | 9.349 | 9.349 | 11 / 3.034 | 11 / 1.444 | 0.000 |
| Off | Entry descent (helix) | 12 | 62.063 | 62.063 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Entry descent (ramp) | 28 | 81.438 | 81.438 | 0 / 0.000 | 1 / 0.075 | 0.000 |
| Off | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| Off | Non-cutting total |  | 895.415 | 819.934 |  |  |  |
| 39b | Direct fed link | 875 | 118.292 | 116.755 | 0 / 0.000 | 0 / 0.000 | 4715.984 |
| 39b | Stay-down route | 672 | 187.586 | 146.317 | 0 / 0.000 | 0 / 0.000 | 5439.803 |
| 39b | Exact retrace | 369 | 59.507 | 11.504 | 0 / 0.000 | 0 / 0.000 | 625.677 |
| 39b | Minimum lift | 164 | 125.145 | 125.132 | 314 / 72.710 | 38 / 4.824 | 5.929 |
| 39b | Full retract | 3 | 1.236 | 1.236 | 1 / 0.008 | 3 / 1.045 | 0.000 |
| 39b | Entry descent | 16 | 143.501 | 143.501 | 0 / 0.000 | 1 / 0.075 | 0.000 |
| 39b | Inter-level transfer | 11 | 9.349 | 9.349 | 11 / 3.034 | 11 / 1.444 | 0.000 |
| 39b | Entry descent (helix) | 12 | 62.063 | 62.063 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Entry descent (ramp) | 28 | 81.438 | 81.438 | 0 / 0.000 | 1 / 0.075 | 0.000 |
| 39b | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39b | Non-cutting total |  | 501.190 | 410.368 |  |  |  |
| 39c | Direct fed link | 876 | 118.369 | 116.832 | 0 / 0.000 | 0 / 0.000 | 4717.484 |
| 39c | Stay-down route | 672 | 187.586 | 146.317 | 0 / 0.000 | 0 / 0.000 | 5439.803 |
| 39c | Exact retrace | 369 | 58.453 | 11.492 | 0 / 0.000 | 0 / 0.000 | 619.723 |
| 39c | Minimum lift | 165 | 126.494 | 125.702 | 316 / 72.971 | 38 / 4.824 | 21.874 |
| 39c | Full retract | 3 | 1.236 | 1.236 | 1 / 0.008 | 3 / 1.045 | 0.000 |
| 39c | Entry descent | 16 | 143.501 | 143.501 | 0 / 0.000 | 1 / 0.075 | 0.000 |
| 39c | Inter-level transfer | 11 | 9.350 | 9.350 | 11 / 3.034 | 11 / 1.444 | 0.000 |
| 39c | Entry descent (helix) | 12 | 62.063 | 62.063 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Entry descent (ramp) | 28 | 81.438 | 81.438 | 0 / 0.000 | 1 / 0.075 | 0.000 |
| 39c | Entry descent (plunge) | 0 | 0.000 | 0.000 | 0 / 0.000 | 0 / 0.000 | 0.000 |
| 39c | Non-cutting total |  | 501.563 | 411.004 |  |  |  |

### Scope

39b changes the tracker interface in `plan/bite_api.rs`, reach selection in `plan/bite/reach.rs`, and focused tests in `plan/bite/tests.rs`. The three minimal shared spike hooks are the module declaration in `plan/mod.rs`, `choose_stay_down` in `plan/link/choice.rs`, and `clear_posted_axial` in `plan/entry/clearance.rs`.

39c changes only the work-grant calculation in `plan/continuous_cut.rs`. Whole-chord posting coalescence still requires proof of the emitted chord. Production sources and the production camcheck remained pinned. The added Rust lines and new Rust files have zero matches for the fixture literal, sample name, level and patch coordinate checks. `git diff --check` passed.
