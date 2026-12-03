# S5 run 27 — Closed regions

## Merge resolution

The merge has parents `6434af43` and `399cb11e`. The index had no unmerged paths. The production sources, posts, acceptance inputs, run 15d models, and build manifests matched `4605c8c2` for both parents and the merge. The cached production executable matched SHA-256 `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. Both parent spike executables were rebuilt from archived sources. Every executable was evaluated against the same frozen inputs, with climb only and one replay thread.

| Conflict hunk | Resolution |
| --- | --- |
| `arrival.rs` 1, wall entry | Retain the Mac empty-chain guard, locating the start at the first emitted lead point when present. Preserve the box's existing non-retry route to the posted pass check. |
| `arrival.rs` 2, replay state | Use the box's optional physical stock and posted-section clones. Isolated sections provide only the independent in-plane travel raster. Keep the Mac comparison against the planner's local floor plane. |
| `arrival.rs` 3, wall air spans | Replay the lead and the actual emitted air spans in order. A nominally clear chord that still emits as cutting must pass the load check. |
| `closed_entry.rs`, thin floor guard | Keep the Mac geometric trigger on a verified enclosed entry rail or orbit with less than one stepover of room. Use the physical-schedule predicate for isolated arrival checks because the box always installs a section travel replay, including on coupons. |
| `mod.rs`, scheduled wall wrapper | Retain the box's minimum contiguous wall body and scheduled-recovery marker. The existing recoverer certificate owns the accepted split. Keep the no-retry fast path and recompute remaining stock if the scheduler substitutes a candidate. Keep terminal wall-travel trimming and the Mac exterior-rim status. |
| `wedge.rs` 1, exterior rim | Try the Mac whole wall first. Retain the box's certified continuation of compatible inset pieces. An extension that would introduce an internal lift is refused. Commit the run without forcing a separate retract after each piece. |
| `wedge.rs` 2, rim candidate ranking | Compare exact wall recovery with short inset candidates, using live removal and prior cutting chords. Reuse a candidate's emitted-history certificate when it has one. Only a complete inset can be extended on the same offset. |

Release build succeeded. Focused tests passed with 36 planner and 25 evaluator tests, plus one existing ignored test in each group.

## d/f/r coupon gates

| Coupon | mac | box | merged |
| --- | --- | --- | --- |
| d-off-centre-rectangle | 8/8 | 8/8 | 8/8 |
| f-two-bosses | 8/8 | 8/8 | 8/8 |
| r-boss-wall-corner | 8/8 | 6/8 | 8/8 |


## Whole-schedule gates

| Sample | Run | Residue W/K mm² | Posted contact mm / wrong mm / rapid / entry / omitted cut / omitted entry | Planar links / protected / centre | Crossings | Tiny | Non-cutting W/K s | Posted exit |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | mac | 26.314 / 46.195 | 0.000/0.000/0/0/0/0 | 2/0/0 | 111 | 178 | 105.453 / 622.617 | 0 |
| bracket | box | 26.314 / 46.195 | 0.000/0.000/0/0/0/0 | 0/0/0 | 38 | 108 | 136.669 / 622.617 | 0 |
| bracket | merged | 26.314 / 46.195 | 0.000/0.000/0/0/0/0 | 0/0/0 | 38 | 108 | 136.669 / 622.617 | 0 |
| mold | mac | 819.492 / 350.271 | 0.000/0.000/0/0/0/0 | 11/0/0 | 9145 | 430 | 281.425 / 542.651 | 0 |
| mold | box | 812.874 / 350.271 | 0.000/0.000/0/0/0/0 | 0/0/0 | 12250 | 418 | 277.576 / 542.651 | 0 |
| mold | merged | 802.116 / 350.271 | 0.000/0.000/0/0/0/0 | 0/0/0 | 12250 | 434 | 284.315 / 542.651 | 0 |
| manifold | mac | 1142.886 / 954.448 | 0.000/0.000/0/0/0/0 | 0/0/0 | 94 | 1494 | 907.853 / 844.841 | 101 |
| manifold | box | 1156.614 / 954.448 | 0.000/0.000/0/0/0/0 | 0/0/0 | 58 | 1383 | 829.471 / 844.841 | 0 |
| manifold | merged | 1131.407 / 954.448 | 0.000/0.000/0/0/0/0 | 0/0/0 | 58 | 1448 | 866.501 / 844.841 | 101 |

### Bracket by level

| Level | Kernel residue mm² | Residue Mac / box / merge mm² | Planar contacts Mac / box / merge |
| --- | ---: | ---: | ---: |
| L0 | 17.262 | 8.771 / 8.771 / 8.771 | 0 / 0 / 0 |
| L1 | 14.959 | 8.771 / 8.771 / 8.771 | 1 / 0 / 0 |
| L2 | 13.975 | 8.771 / 8.771 / 8.771 | 1 / 0 / 0 |
| L3 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L4 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L5 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L6 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |

### Mold by level

| Level | Kernel residue mm² | Residue Mac / box / merge mm² | Planar contacts Mac / box / merge |
| --- | ---: | ---: | ---: |
| L0 | 0.000 | 10.978 / 10.195 / 10.195 | 0 / 0 / 0 |
| L1 | 0.000 | 9.193 / 9.088 / 9.088 | 0 / 0 / 0 |
| L2 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L3 | 47.294 | 105.214 / 124.717 / 119.338 | 0 / 0 / 0 |
| L4 | 0.000 | 67.157 / 68.827 / 67.157 | 0 / 0 / 0 |
| L5 | 0.000 | 13.482 / 15.776 / 13.482 | 0 / 0 / 0 |
| L6 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L7 | 0.000 | 12.639 / 12.639 / 12.639 | 0 / 0 / 0 |
| L8 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L9 | 0.009 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L10 | 0.009 | 2.707 / 2.707 / 2.707 | 0 / 0 / 0 |
| L11 | 170.886 | 379.723 / 346.447 / 346.447 | 0 / 0 / 0 |
| L12 | 122.625 | 206.385 / 209.048 / 209.048 | 11 / 0 / 0 |
| L13 | 5.335 | 7.436 / 8.851 / 7.436 | 0 / 0 / 0 |
| L14 | 3.322 | 3.788 / 3.788 / 3.788 | 0 / 0 / 0 |
| L15 | 0.791 | 0.791 / 0.791 / 0.791 | 0 / 0 / 0 |
| L16 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |
| L17 | 0.000 | 0.000 / 0.000 / 0.000 | 0 / 0 / 0 |

### Manifold by level

| Level | Kernel residue mm² | Residue Mac / box / merge mm² | Planar contacts Mac / box / merge |
| --- | ---: | ---: | ---: |
| L0 | 40.289 | 54.387 / 67.887 / 64.187 | 0 / 0 / 0 |
| L1 | 2.549 | 0.000 / 0.202 / 0.202 | 0 / 0 / 0 |
| L2 | 184.535 | 238.447 / 257.678 / 257.229 | 0 / 0 / 0 |
| L3 | 190.696 | 255.401 / 235.230 / 223.787 | 0 / 0 / 0 |
| L4 | 22.931 | 26.517 / 27.079 / 26.517 | 0 / 0 / 0 |
| L5 | 154.793 | 193.377 / 184.096 / 183.480 | 0 / 0 / 0 |
| L6 | 188.288 | 189.844 / 198.132 / 189.844 | 0 / 0 / 0 |
| L7 | 170.367 | 184.737 / 186.135 / 185.985 | 0 / 0 / 0 |
| L8 | 0.000 | 0.044 / 0.044 / 0.044 | 0 / 0 / 0 |
| L9 | 0.000 | 0.044 / 0.044 / 0.044 | 0 / 0 / 0 |
| L10 | 0.000 | 0.044 / 0.044 / 0.044 | 0 / 0 / 0 |
| L11 | 0.000 | 0.044 / 0.044 / 0.044 | 0 / 0 / 0 |

### Gate changes and attribution

- d, f and r retained the Mac paths and passed every variant. The box's r wall-minus and dump exceed kernel residue by 0.932 and 12.577 mm² respectively. The retained pocket finish revisits the wall after a successful corner peel, restoring both r gates.
- Bracket's seven after-path arrays match the box. The stricter run 19g section travel check eliminates the two Mac planar witnesses, with zero new overlap or illegal centre chords. Bracket still has 38 same-family crossings and 108 tiny moves, inherited from the box, down from 111 and 178 on the Mac parent. Non-cutting grows by 31.216 s versus Mac and remains 485.948 s below the kernel.
- Mold improves whole-schedule residue against both parents. Against Mac, residue rises on L3 and L12 by 14.124 and 2.663 mm². L3 emits cleared approach chords as links, then reaches a different wall/offset sequence with two wall passes instead of three. L12 follows the regenerated box schedule with different axial clearance, wall passes and stock history. The original L12 planar witnesses are gone. The crossing count rises by 3,105 versus Mac, mostly L0 and L1 offset rings. The inherited 19g reset of tried scalar levels on each visit permits additional rings on a changing stock bank. A scratch build restoring the Mac retry history reproduces the Mac L0 and L1 after-path bytes and crossing counts (1,896 and 6,697). The merged counts are 2,796 and 9,027. Tiny moves rise by 16 versus the box, concentrated on the reintroduced thin-floor runs and changed L3 path.
- Manifold improves aggregate residue against both parents. Relative to Mac, L0 and L1 dispatch the selectively recovered wall before the next interior front. Their residue rises by 9.800 and 0.202 mm². L2 and L7 change the emitted wall or approach sequence and finish fewer corner peels, increasing residue by 18.782 and 1.248 mm². L3 and L5 recover 31.614 and 9.897 mm² more than Mac. The L3 retained pocket finisher commits 75 corner-peel passes against 44 in the box, with 14.668 s more posted non-cutting on that level. The merge is 37.030 s slower overall than the box in non-cutting time, including 12.513 s on L6 and 0.770 s at the grouped rim. The six production zero gates and all independent planar checks stay zero. The overall posted test exits 101 at the held non-cutting comparison only.

## Diagnosis

### Climb orientation and mirrored starts

On a single open front with reflected incoming stock, if the base travels from A to B, the mirror travels from reflected B to reflected A. Both reflection and endpoint reversal change the sign of the stock-side cross product, preserving climb. A whole outward coil cannot be mirrored this way because reversing the full traversal also makes it wind inward. The mirrored entry must grow its own outward coil from a mirrored seam, so even correctly directed paths can have different swept histories at the next front.

e's base and mirror first coils start at (21.200, 23.000) and (−21.200, 23.000) mm, with their first moves toward Y 23.1475 and 22.8525 mm respectively. The radii first land at 1.453655 and 1.459940 mm. The merged e mirror first rejects a main pocket advance at chart (21.872528, −11.399977), component visit 15, with no certified approach from cleared stock. Its nearby run 26 terminal witness is 87.847 mm² at (−46.172, 37.828), where the directed wedge run has no clear station before its last loaded chord. The base first rejection on that side occurs at visit 20 at the normal ceiling. o's mirror had a correctly mirrored entry direction. Its two large run 26 gaps measured 81.791 and 72.615 mm², both from the 50.130° normal engagement ceiling. Both mirrored paths scored zero wrong-direction cutting.

`closed::prepare_spans` takes every stride-th station starting from the directed start. Climb reverses the station order under reflection, and a non-aligned stride then samples different physical stations. `wedge::certify_run` searches the existing directed run before its last loaded chord. The variable-level rule removes these start searches on the new arcs by construction when its two d=0 endpoints certify. It replaces the whole-arc load failure with local shrink and retry. Whole-path symmetry beyond that depends on the two emitted histories. Legacy corner visitation still follows the directed wall order and spends from a shared budget. If those finishers survive, their ordering is a separate issue downstream of the earlier e mirror stop.

### Wall perturbations

Both fixtures start at R + 0.4 µm. The two changed offsets are R + 1.0 µm and R − 1.0 µm, shifts of +0.6 and −1.4 µm from base. Both are within the fallback wall band of 1.465 µm for R = 6 mm. The wall certificate applies the band to supplied wall chords identified by `tolerance::on_wall_chord`. `closed::interior_legal` requires full protection clearance on interior front chords. The coil solves against the exact centre boundary. The exact centre boundary can still shift candidate geometry and raster stations.

| Fixture | First amplified difference | Effect |
| --- | --- | --- |
| e wall-plus | Near the grazing boss, re-offsetting widens the projected neck from 0.171 to 0.310 mm, changes each loop from 322 to 319 vertices and shifts the Poisson lattice centre by 10.112 µm. At path index 1844 an alternate approach shifts its start by 0.593 mm, the approach changes from 13 to 7 lead chords, and the one-way pass shortens. | The ideal reach changes by 0.105 mm² and residue at the first branch by 0.079 mm². Run 26 finishes at 133.146 mm² versus 93.568 on base. The two main wall-plus patches, 70.189 and 46.688 mm², stopped at the normal ceiling and the smaller shoulder reached the component iteration limit. |
| o wall-minus | The base endpoint at (48.477450, 31.063164) projects 0.001400 mm onto the shifted wall at (48.476232, 31.062474). Clearance changes from 6.000400 to 5.999000 mm. That clears the wall-band floor of 5.998535 mm but fails the exact mixed/interior chord guard. The emitted prefix retracts one chord early, about 0.720 mm. The projected endpoint demonstrates why the old interior guard can cause that early stop. | Only 0.264 mm² more residue exists at the first branch. Run 25 and run 26 wall-minus both start the changed terminal finish at 239.651 mm². Their finishers remove 68.599 and 45.510 mm² respectively, explaining the entire 171.053 → 194.142 mm² regression. The 6.768 mm² corner reaches the wall finishing budget. |

Variable advance removes whole-arc refusal from these locally overloaded or wall-limited stations by shortening the affected chords and retaining the rest of the run. Tessellation changes, entry-seed variation and raster ties can still change the pass sequence. A blanket relaxation of the protected-stock clearance for a mixed chord would remove the guard that distinguishes it from a certified wall chord. No scalar retry was added.

### Mold L12 independent versus posted

The eleven independent hits are on three old stay-down groups, chords 15322–15327, 15929–15932 and 18884 in the run 26 follow-up path. Ten follow earlier cut centrelines, and the final 3.222 mm bridge has a committed swept-strip proof. The first witness runs from (50.651467, 68.141623) to (50.151246, 67.626258) mm. All eleven clear when the independently replayed capsule radius is exactly 6 mm. The extra 0.05 mm in `eval/verify.rs` accounts for every difference. The production replay posts all three groups, charges 0.776 s of fed motion and finds zero contacts with the actual cutter radius and chronological 3D stock. The posted replay is authoritative.

Correcting this discrepancy requires a travel certificate even with variable-level arcs. Run 19g's emitted-history section travel check applies the conservative capsule when proposing fed links, in addition to the committed stock check. The merged run produces zero L12 planar hits and its L12 path is byte-identical to the box path. The old eleven witness chords are absent from the regenerated path. The evaluator retains its independent margin.

### Manifold wall-recovery attribution

Travel belongs to the trailing wall-offset approach and recovery. Lifts are ascents from the floor before or within those passes. The fed duration includes commanded-fed lift motion, and the stay-down fed column counts distinct on-floor routes. This scope excludes terminal withdrawal after the last wall pass.

| Run | Whole non-cutting (s) | Wall passes L8–L11 | Lifts | Stay-down fed links | Fed (s) | Rapid (s) | Rim non-cutting (s) | Share |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mac `6434af43` | 907.853 | 58 | 58 | 0 | 43.465 | 15.490 | 58.955 | 6.49% |
| Box `399cb11e` | 829.471 | 16 | 12 | 4 | 6.547 | 12.553 | 19.100 | 2.30% |
| Merge | 866.501 | 16 | 16 | 0 | 7.082 | 12.789 | 19.871 | 2.29% |

The merge commits four whole-wall approaches on each rim level, with no short-piece commits. L8–L11 take 4.782, 4.928, 5.154 and 5.007 s respectively. The four additional lifts compared with the box come before the first whole wall on each level. The retained Mac exterior-rim guard requires an inflated physical capsule and replaces the box's zero-margin fed fallback with an axial lift. The L10 example crosses from (105.602252, −3.907123) to (105.000156, −4.335781) mm. Each rim level leaves 0.044 mm² in all three runs. Non-cutting remains held, and the merge is 21.660 s above the 844.841 s kernel reference.

### Manifold L3 kernel reach

On the planner raster, the target patch shrinks from 107.561 mm² at (42.453, 22.672) to 75.709 mm² at (41.047, 22.391) after the merge. The matching independent component shrinks from 106.374 to 74.865 mm² and remains separate. Every cell of the main surviving component belongs to the original patch. Chronological replay of the frozen kernel sweeps exactly reproduces the kernel residue intersection on both masks. Engagement percentiles are weighted by cutting distance at stations that remove a patch cell.

| Patch mask | Kernel removal (mm²) | Kernel remainder (mm²) | Contributing passes | Engagement p50 / p95 / max |
| --- | ---: | ---: | ---: | --- |
| Original Mac | 21.630 | 84.744 | 47 | 26.0° / 45.5° / 49.0° |
| After merge | 2.936 | 71.930 | 7 | 31.5° / 46.0° / 49.0° |

The frozen kernel demonstrates partial reach in the target patch. Variable-level clearing and finisher removal remain pending the box function.

### Diagnostic coupon gates

The operating limits are the corresponding production kernel residue masks. Both mirrored coupons passed independent direction, protected stock and travel checks. The e and o residue gates remain 6/8 and 5/8 respectively.

### e-one-boss

| Twin | mac | box | merged |
| --- | --- | --- | --- |
| base | 93.568 / 116.587 | 99.193 / 116.587 | 93.568 / 116.587 |
| rotate | 93.568 / 124.708 | 99.193 / 124.708 | 93.568 / 124.708 |
| shift | 93.568 / 94.808 | 99.193 / 94.808 (residue) | 93.568 / 94.808 |
| mirror | 139.210 / 117.255 (residue) | 139.210 / 117.255 (residue) | 139.210 / 117.255 (residue) |
| double | 374.273 / 491.168 | 396.773 / 491.168 | 374.273 / 491.168 |
| wall-plus | 133.146 / 104.880 (residue) | 133.146 / 104.880 (residue) | 133.146 / 104.880 (residue) |
| wall-minus | 159.073 / 775.969 | 159.073 / 775.969 | 159.073 / 775.969 |
| dump | 138.278 / 845.991 | 138.278 / 845.991 | 138.278 / 845.991 |

### o-boss-bridge

| Twin | mac | box | merged |
| --- | --- | --- | --- |
| base | 154.644 / 170.631 | 154.644 / 170.631 | 154.644 / 170.631 |
| rotate | 154.644 / 180.633 | 154.644 / 180.633 | 154.644 / 180.633 |
| shift | 154.644 / 178.506 | 154.644 / 178.506 | 154.644 / 178.506 |
| mirror | 156.489 / 144.483 (residue) | 164.874 / 144.483 (residue) | 156.489 / 144.483 (residue) |
| double | 618.574 / 697.148 | 618.574 / 697.148 | 618.574 / 697.148 |
| wall-plus | 161.306 / 180.633 | 161.306 / 180.633 | 161.306 / 180.633 |
| wall-minus | 194.142 / 170.692 (residue) | 194.142 / 170.692 (residue) | 194.142 / 170.692 (residue) |
| dump | 153.378 / 149.695 (residue) | 162.211 / 149.695 (residue) | 153.378 / 149.695 (residue) |

## Closed-region call sites

The first replacement site is `closed::next`. Its current three scalar isovalues are chosen before contour extraction and clipping. It should receive the active cleared boundary, apply the per-station advance and certify the resulting local chords. The live-stock certificate can still distinguish a clamped wall chord from an interior chord, and the scheduled replay should still validate the emitted path. The closed-region entry search can supply the initial bank where a region has no connected cleared arrival.

| File | Current geometry and decision path |
| --- | --- |
| `closed.rs` | `next` tries normalized isovalues 0.45, 0.25 and 0.10, clips them, filters contours outside the active component, tries complete laps and ranks survivors by residue. `prepare` rejects full laps on protection, prior-ring crossings, or insufficient removal, and falls back to resampled prefixes. `prepare_spans` chooses stride-sampled starts, builds swept approaches and certifies the prefix until the first crossing or blocked chord. It rejects candidates without a usable body or budget, tests the scheduled arrival and selects either a completed stroke or the strongest surviving prefix. `depart` chooses a certified roll-out or a lift. `finish_walls` hands exterior rims to the wedge module or repeats the closed-pocket correction while corners reveal new wall work. `finish_pocket_walls` chooses loaded wall strips, normal or finishing allowance, a small inward inset for straight strips, and complete terminal wedge retries. |
| `closed_corner.rs` | `finish_corner` admits pinches and thin banks, samples wall setbacks and goal fractions, tests full arcs or tapered approaches under the normal or finishing cap and ranks by live removal. `rounded` chooses trim length, rejects missing tangents, clips at a prior chord and may extend the certified arc along its wall face. `terminal_front` searches inset/tangent runs and then cusp banks or shaving runs, ranks survivors, checks the independent or posted replay, and emits a gap if the residue outlasts its budget. |
| `closed_entry.rs` | `Search::activate` accepts existing floor access, a fully certified fed route, or a translated source helix. `Search::recover` retries a relocated helix after an inaccessible component stalls. `recover_thin_floor` chooses tangent shifts and taper, while `recover_floor_coil` chooses a fractional advance into its available radial room. `rank_thin_floor` refuses uncleared disconnected arrivals, empty or blocked prefixes, crossings, no forward residue change and failed replay before ranking survivors. |
| `wedge.rs` | `finish_exterior_rim` tries the whole wall, then short pieces. `rim_span` ranks exact and inset candidates with live removal and prior crossings. `join_rim_span` refuses an extension that changes the certified prefix, lifts, crosses earlier cuts or removes too little. `recover_wall` tries the exact split before the allowed inset search, preferring continuation from the incoming end. `scheduled_wall` tests the selected whole run, falling back to certified pieces at the blocking station. `inset_runs`, `cross_fronts`, `bank_fronts` and `shaving_runs` are geometric fallback advances. `certify_run` searches a swept start, optionally tries leads and returns a certified prefix or an allowance gap. `certify_chain` checks approach, lead engagement, total finishing budget and scheduled stock. |
| `arrival.rs` | `check` refuses a whole scheduled candidate on axial arrival, climb or load. `check_wall` uses emitted history, the actual join and air intervals, and chronological stock sweeps, and rejects the run on unproven arrival, transfer or load. `planar_load` refuses unscheduled terminal recovery on non-climb, finishing load or budget. This module handles replay and arrival certification. |

The counters below are observations only. A pair of checked and accepted counters includes the attempts that produce prefixes or accepted proposals later displaced by a better candidate. Committed counters track emitted recovery. Scoped counts include all sections in the production schedule. Each coupon column sums the eight distinct run16 invocations, base and the seven variants in `COUPON_TWINS`. There is one input and path per invocation.

Mold invoked the planner 22 times for 18 emitted sections, Manifold 14 times for 12, and Bracket 9 times for 7. Counts include discarded schedule retry attempts.

| Decision recorded | Source | d | e | o | r | f | Manifold | Mold |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `arrival.posted_pass` | [arrival.rs:231](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L231) | 0 | 0 | 0 | 0 | 0 | 20937 | 1176 |
| `arrival.posted_pass_no_arrival` | [arrival.rs:246](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L246) | 0 | 0 | 0 | 0 | 0 | 7595 | 670 |
| `arrival.posted_pass_load_refused` | [arrival.rs:265](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L265) | 0 | 0 | 0 | 0 | 0 | 350 | 9 |
| `arrival.posted_pass_accepted` | [arrival.rs:272](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L272) | 0 | 0 | 0 | 0 | 0 | 12992 | 497 |
| `arrival.wall_run` | [arrival.rs:296](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L296) | 0 | 0 | 0 | 0 | 0 | 2489 | 375 |
| `arrival.wall_run_no_arrival` | [arrival.rs:322](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L322) | 0 | 0 | 0 | 0 | 0 | 1846 | 329 |
| `arrival.wall_run_no_transfer` | [arrival.rs:341](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L341) | 0 | 0 | 0 | 0 | 0 | 3 | 37 |
| `arrival.wall_run_load_refused` | [arrival.rs:358](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L358) | 0 | 0 | 0 | 0 | 0 | 2 | 0 |
| `arrival.wall_run_accepted` | [arrival.rs:374](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L374) | 0 | 0 | 0 | 0 | 0 | 638 | 9 |
| `arrival.planar_pass` | [arrival.rs:402](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L402) | 152 | 789 | 1033 | 544 | 320 | 0 | 0 |
| `arrival.planar_pass_accepted` | [arrival.rs:440](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L440) | 152 | 776 | 1004 | 541 | 320 | 0 | 0 |
| `closed.next` | [closed.rs:83](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L83) | 558 | 1633 | 1501 | 556 | 900 | 1543 | 1032 |
| `closed.owned` | [closed.rs:87](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L87) | 558 | 1633 | 1501 | 556 | 900 | 1391 | 23 |
| `closed.level_45` | [closed.rs:93](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L93) | 558 | 1633 | 1501 | 556 | 900 | 1391 | 23 |
| `closed.level_25` | [closed.rs:94](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L94) | 272 | 1496 | 1501 | 556 | 661 | 1318 | 22 |
| `closed.level_10` | [closed.rs:95](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L95) | 156 | 1255 | 642 | 296 | 445 | 546 | 19 |
| `closed.contour` | [closed.rs:128](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L128) | 980 | 4817 | 3617 | 1235 | 1799 | 3188 | 25 |
| `closed.contour_accepted` | [closed.rs:139](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L139) | 542 | 1673 | 1460 | 499 | 834 | 1328 | 13 |
| `closed.advance_selected` | [closed.rs:149](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L149) | 513 | 1515 | 1420 | 477 | 786 | 1306 | 13 |
| `closed.lap` | [closed.rs:196](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L196) | 0 | 6 | 0 | 0 | 0 | 3 | 10 |
| `closed.lap_accepted` | [closed.rs:207](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L207) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `closed.resample_refused` | [closed.rs:218](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L218) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `closed.spans` | [closed.rs:270](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L270) | 1448 | 5974 | 4442 | 1847 | 4091 | 4555 | 66 |
| `closed.span_approach` | [closed.rs:301](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L301) | 14297 | 26016 | 34657 | 11843 | 22765 | 39562 | 1212 |
| `closed.span_clipped_at_crossing` | [closed.rs:312](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L312) | 0 | 314 | 90 | 168 | 5 | 124 | 0 |
| `closed.departure_lift` | [closed.rs:339](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L339) | 221 | 821 | 256 | 462 | 1172 | 657 | 219 |
| `closed.span_accepted` | [closed.rs:356](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L356) | 3653 | 7991 | 8733 | 3328 | 5813 | 7454 | 369 |
| `closed.span_full_selection` | [closed.rs:358](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L358) | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| `closed.span_ranked_selection` | [closed.rs:367](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L367) | 570 | 1727 | 1492 | 529 | 918 | 1364 | 18 |
| `closed.span_certificate` | [closed.rs:384](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L384) | 26594 | 122213 | 145529 | 73171 | 85201 | 117161 | 1432 |
| `closed.span_clipped_at_wall` | [closed.rs:394](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L394) | 2026 | 5373 | 4619 | 1495 | 2387 | 2870 | 150 |
| `closed.span_certificate_accepted` | [closed.rs:404](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L404) | 17813 | 52978 | 55528 | 23982 | 29116 | 55840 | 1335 |
| `closed.departure` | [closed.rs:423](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L423) | 1418 | 1714 | 917 | 457 | 1489 | 1278 | 363 |
| `closed.departure_accepted` | [closed.rs:434](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L434) | 380 | 446 | 156 | 112 | 514 | 426 | 232 |
| `closed.pocket_wall_finish` | [closed.rs:507](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L507) | 8 | 8 | 8 | 8 | 8 | 9 | 4 |
| `closed.pocket_wall_round` | [closed.rs:514](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L514) | 16 | 14 | 10 | 20 | 28 | 25 | 4 |
| `closed.wall_strip` | [closed.rs:590](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L590) | 214 | 522 | 387 | 291 | 1100 | 659 | 23 |
| `closed.wall_strip_allowance` | [closed.rs:593](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L593) | 207 | 499 | 369 | 277 | 1069 | 636 | 18 |
| `closed.wall_strip_inset` | [closed.rs:600](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L600) | 28 | 79 | 36 | 28 | 74 | 36 | 0 |
| `closed.wall_strip_inset_allowance` | [closed.rs:602](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L602) | 19 | 57 | 33 | 16 | 49 | 36 | 0 |
| `closed.wall_strip_committed` | [closed.rs:634](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L634) | 29 | 54 | 32 | 30 | 84 | 36 | 5 |
| `closed.wall_wedge` | [closed.rs:657](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L657) | 64 | 96 | 80 | 80 | 280 | 220 | 20 |
| `closed.wall_wedge_allowance` | [closed.rs:660](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L660) | 7 | 7 | 7 | 4 | 21 | 63 | 20 |
| `closed.wall_wedge_committed` | [closed.rs:678](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L678) | 15 | 38 | 30 | 20 | 66 | 39 | 0 |
| `corner.candidate` | [closed_corner.rs:47](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L47) | 64 | 96 | 80 | 80 | 280 | 220 | 20 |
| `corner.round` | [closed_corner.rs:62](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L62) | 216 | 600 | 766 | 448 | 600 | 490 | 6 |
| `corner.rounded_setback` | [closed_corner.rs:69](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L69) | 477 | 1622 | 1928 | 1193 | 1467 | 1092 | 18 |
| `corner.goal` | [closed_corner.rs:83](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L83) | 2592 | 7200 | 9192 | 5376 | 7200 | 5880 | 72 |
| `corner.goal_approach` | [closed_corner.rs:105](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L105) | 4208 | 11008 | 20073 | 11251 | 15627 | 20643 | 0 |
| `corner.goal_allowance` | [closed_corner.rs:110](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L110) | 3970 | 3586 | 6240 | 3952 | 14980 | 11076 | 0 |
| `corner.goal_ranked` | [closed_corner.rs:126](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L126) | 4 | 3 | 15 | 5 | 35 | 11 | 0 |
| `corner.selected_refused_by_replay` | [closed_corner.rs:149](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L149) | 0 | 12 | 21 | 1 | 0 | 12 | 0 |
| `corner.terminal_committed` | [closed_corner.rs:161](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L161) | 14 | 383 | 491 | 244 | 44 | 125 | 0 |
| `corner.peel_committed` | [closed_corner.rs:163](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L163) | 138 | 159 | 215 | 124 | 276 | 182 | 0 |
| `corner.iteration_gap` | [closed_corner.rs:179](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L179) | 0 | 36 | 20 | 0 | 0 | 0 | 0 |
| `corner.approach_gap` | [closed_corner.rs:181](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L181) | 64 | 58 | 60 | 80 | 280 | 183 | 6 |
| `corner.terminal` | [closed_corner.rs:202](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L202) | 78 | 440 | 551 | 324 | 324 | 296 | 6 |
| `corner.terminal_inset` | [closed_corner.rs:205](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L205) | 312 | 1760 | 2204 | 1296 | 1296 | 1184 | 24 |
| `corner.cusp_bank` | [closed_corner.rs:219](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L219) | 0 | 390 | 517 | 251 | 0 | 205 | 0 |
| `corner.terminal_allowance` | [closed_corner.rs:265](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L265) | 522 | 146721 | 194279 | 96011 | 6569 | 78935 | 0 |
| `corner.terminal_normal` | [closed_corner.rs:267](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L267) | 522 | 146721 | 194279 | 96011 | 6569 | 78935 | 0 |
| `corner.terminal_ranked` | [closed_corner.rs:284](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L284) | 14 | 1030 | 1149 | 378 | 45 | 287 | 0 |
| `corner.shaving` | [closed_corner.rs:292](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L292) | 0 | 5840 | 9760 | 6800 | 0 | 7840 | 0 |
| `corner.shaving_ranked` | [closed_corner.rs:305](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L305) | 0 | 234 | 298 | 173 | 0 | 32 | 0 |
| `corner.terminal_allowance_gap` | [closed_corner.rs:314](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L314) | 64 | 37 | 36 | 59 | 173 | 130 | 0 |
| `corner.rounded_trim` | [closed_corner.rs:348](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L348) | 2484 | 31382 | 40002 | 22417 | 21358 | 17546 | 108 |
| `corner.rounded_allowance` | [closed_corner.rs:398](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L398) | 1772 | 1727 | 1211 | 2076 | 15073 | 2146 | 0 |
| `corner.rounded_normal` | [closed_corner.rs:400](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L400) | 1826 | 25064 | 29137 | 14671 | 15204 | 16011 | 0 |
| `corner.rounded_extended` | [closed_corner.rs:437](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L437) | 138 | 135 | 141 | 72 | 157 | 166 | 0 |
| `corner.rounded_accepted` | [closed_corner.rs:443](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L443) | 0 | 23 | 59 | 47 | 88 | 23 | 0 |
| `entry.activate` | [closed_entry.rs:34](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L34) | 559 | 1657 | 1501 | 556 | 900 | 1554 | 1051 |
| `entry.floor_access` | [closed_entry.rs:72](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L72) | 0 | 8 | 16 | 0 | 16 | 21 | 9 |
| `entry.no_region_access` | [closed_entry.rs:89](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L89) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `entry.relocation_retry` | [closed_entry.rs:120](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L120) | 0 | 23 | 0 | 0 | 0 | 0 | 0 |
| `entry.relocation_accepted` | [closed_entry.rs:122](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L122) | 0 | 8 | 0 | 0 | 0 | 0 | 0 |
| `entry.thin_floor` | [closed_entry.rs:135](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L135) | 8 | 8 | 8 | 8 | 8 | 14 | 21 |
| `entry.thin_floor_bank` | [closed_entry.rs:159](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L159) | 0 | 0 | 0 | 0 | 0 | 9 | 12 |
| `entry.tangent_advance` | [closed_entry.rs:186](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L186) | 0 | 0 | 0 | 0 | 0 | 1610 | 3720 |
| `entry.tangent_committed` | [closed_entry.rs:203](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L203) | 0 | 0 | 0 | 0 | 0 | 7 | 23 |
| `entry.coil_advance` | [closed_entry.rs:246](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L246) | 0 | 0 | 0 | 0 | 0 | 0 | 8 |
| `entry.coil_committed` | [closed_entry.rs:266](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L266) | 0 | 0 | 0 | 0 | 0 | 0 | 2 |
| `entry.thin_floor_trial` | [closed_entry.rs:280](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L280) | 0 | 0 | 0 | 0 | 0 | 1610 | 3728 |
| `entry.thin_floor_ranked` | [closed_entry.rs:322](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L322) | 0 | 0 | 0 | 0 | 0 | 20 | 91 |
| `entry.fed_access` | [closed_entry.rs:343](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L343) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `entry.helix_trial` | [closed_entry.rs:393](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L393) | 0 | 16 | 0 | 0 | 0 | 0 | 0 |
| `entry.helix_accepted` | [closed_entry.rs:423](../../../../../spikes/s5-front/src/plan/wavefront/closed_entry.rs#L423) | 0 | 16 | 0 | 0 | 0 | 0 | 0 |
| `wedge.rim` | [wedge.rs:18](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L18) | 0 | 0 | 0 | 0 | 0 | 4 | 6 |
| `wedge.rim_eligible` | [wedge.rs:32](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L32) | 0 | 0 | 0 | 0 | 0 | 4 | 1 |
| `wedge.rim_whole` | [wedge.rs:37](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L37) | 0 | 0 | 0 | 0 | 0 | 16 | 4 |
| `wedge.rim_whole_committed` | [wedge.rs:39](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L39) | 0 | 0 | 0 | 0 | 0 | 16 | 4 |
| `wedge.rim_piece` | [wedge.rs:47](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L47) | 0 | 0 | 0 | 0 | 0 | 112 | 30 |
| `wedge.rim_piece_committed` | [wedge.rs:74](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L74) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `wedge.rim_join` | [wedge.rs:104](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L104) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `wedge.rim_join_accepted` | [wedge.rs:131](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L131) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `wedge.rim_exact` | [wedge.rs:162](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L162) | 0 | 0 | 0 | 0 | 0 | 16 | 4 |
| `wedge.rim_exact_ranked` | [wedge.rs:169](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L169) | 0 | 0 | 0 | 0 | 0 | 16 | 4 |
| `wedge.rim_inset_ranked` | [wedge.rs:194](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L194) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `wedge.split_recovery` | [wedge.rs:209](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L209) | 605 | 3732 | 3038 | 586 | 1780 | 4298 | 771 |
| `wedge.split_exact_accepted` | [wedge.rs:212](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L212) | 34 | 48 | 82 | 22 | 77 | 88 | 10 |
| `wedge.split_inset` | [wedge.rs:244](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L244) | 0 | 0 | 0 | 0 | 0 | 48 | 6 |
| `wedge.split_inset_accepted` | [wedge.rs:289](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L289) | 0 | 0 | 0 | 0 | 0 | 5 | 0 |
| `wedge.split_allowance_gap` | [wedge.rs:301](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L301) | 0 | 0 | 0 | 0 | 0 | 2 | 0 |
| `wedge.scheduled_wall` | [wedge.rs:318](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L318) | 0 | 0 | 0 | 0 | 0 | 18 | 150 |
| `wedge.scheduled_wall_already_certified` | [wedge.rs:320](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L320) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `wedge.scheduled_wall_check` | [wedge.rs:324](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L324) | 0 | 0 | 0 | 0 | 0 | 18 | 150 |
| `wedge.scheduled_wall_accepted` | [wedge.rs:327](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L327) | 0 | 0 | 0 | 0 | 0 | 1 | 2 |
| `wedge.scheduled_piece` | [wedge.rs:348](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L348) | 0 | 0 | 0 | 0 | 0 | 17 | 148 |
| `wedge.scheduled_piece_exact` | [wedge.rs:356](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L356) | 0 | 0 | 0 | 0 | 0 | 1 | 1 |
| `wedge.scheduled_piece_inset` | [wedge.rs:367](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L367) | 0 | 0 | 0 | 0 | 0 | 15 | 6 |
| `wedge.inset_offset` | [wedge.rs:514](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L514) | 0 | 0 | 0 | 0 | 0 | 40 | 5 |
| `wedge.run_allowance` | [wedge.rs:547](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L547) | 529 | 146728 | 194286 | 96015 | 6590 | 79062 | 33 |
| `wedge.run_normal` | [wedge.rs:549](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L549) | 586 | 152657 | 204119 | 102891 | 6849 | 86995 | 20 |
| `wedge.run_no_swept_start` | [wedge.rs:576](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L576) | 296 | 222506 | 282863 | 133328 | 3058 | 115856 | 46 |
| `wedge.run_lead` | [wedge.rs:591](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L591) | 0 | 0 | 0 | 0 | 0 | 795 | 213 |
| `wedge.run_accepted` | [wedge.rs:610](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L610) | 220 | 15137 | 10288 | 5758 | 637 | 3118 | 6 |
| `wedge.chain` | [wedge.rs:694](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L694) | 383 | 54677 | 54070 | 29306 | 1395 | 27558 | 220 |
| `wedge.chain_budget_retry` | [wedge.rs:729](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L729) | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `wedge.chain_accepted` | [wedge.rs:744](../../../../../spikes/s5-front/src/plan/wavefront/wedge.rs#L744) | 220 | 15137 | 10288 | 5758 | 637 | 3126 | 6 |

Replay counts from the logs are d 8, e 8, o 8, r 8, f 8, manifold 14, mold 22, bracket 9.

**Motion verification.** All 152 coupon paths and all seven Bracket levels match with the inventory enabled. The comparison uses the exact serialized after-path and tag arrays. Manifold also matches across all 12 levels and Mold across all 18. The instrumented worktree release build passed 36 focused planner and 25 evaluator tests, with the same two existing ignored tests.

## Source and replay receipts

The four conflict files were resolved in the index and the owner concluded the merge as `97de0bf2`. The remaining changes in that commit are inherited run 19g files. Run 27's opt-in instrumentation adds `inventory.rs`, with hooks in `arrival.rs`, `chart.rs`, `closed.rs`, `closed_corner.rs`, `closed_entry.rs`, `mod.rs` and `wedge.rs`. The orientation note is `cam/spikes/s5-front/orientation.md`.

`S5_FRONT_INVENTORY=1` prints counts to stderr, one row per planner invocation. Restoring the old scalar retry history for an attribution replay was done in scratch only. Production crates and the independent replay's acceptance margin required no edits. The added-source grep for fixture literals `114`, `84`, `104`, `74`, `8.4`, and `16.8` returned zero matches. The companion scan found zero numeric depth or level gates and zero fixed XY pairs. The new logger prints the level label so retries can be identified and grouped.

Raw outputs, test logs, exact array hashes and disposable drivers are under [run 27 scratch](/private/tmp/s5-run27). The parent executables are `mac` and `box`, the merged gate executable is `merged`, and the counted replay executable is `counter`.

## Arrival refusals

| Whole schedule and check | (i) Fed contact | (ii) Axial mismatch | (iii) Blocked endpoint | (iv) Axial proof limit | (v) Other | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Manifold wall starts | 0 | 71 | 0 | 1,775 | 0 | 1,846 |
| Manifold posted passes | 0 | 159 | 103 | 7,333 | 0 | 7,595 |
| Manifold internal wall transfers | 0 | 0 | 0 | 3 | 0 | 3 |
| Mold wall starts | 0 | 242 | 0 | 87 | 0 | 329 |
| Mold posted passes | 0 | 3 | 162 | 505 | 0 | 670 |
| Mold internal wall transfers | 0 | 0 | 0 | 37 | 0 | 37 |
| **Total** | **0** | **475** | **265** | **9,740** | **0** | **10,480** |

| Confirmed fed contact histogram | Manifold wall / posted | Mold wall / posted | Engagement and penetration measurements |
| --- | ---: | ---: | --- |
| Within one R/64 raster cell or the wall band | 0 / 0 | 0 / 0 | — |
| Below 5° | 0 / 0 | 0 / 0 | — |
| 5° through aim | 0 / 0 | 0 / 0 | — |
| Above aim through normal ceiling | 0 / 0 | 0 / 0 | — |
| Above the normal ceiling | 0 / 0 | 0 / 0 | — |

Fed contacts are also zero in the separate internal-transfer rows. Conservative forward probes read 2.5° on each of Manifold’s three fed transfers. Mold’s 37 fed transfers read 1.0° once, 7.0° 31 times and 8.5° five times. On the same proposed chords, the sampled nominal sweep found zero axial intrusion and zero radial penetration. The chronological inflated travel test refused the chords and the axial fallbacks exhausted their proof work budget. These are possible narrow-clearance cases whose samples provide no positive stock-contact witness.

| Confirmed chronological Z deficit | Manifold wall starts | Manifold posted | Mold wall starts | Mold posted |
| --- | ---: | ---: | ---: | ---: |
| (ii) Section clear at true radius, min / p50 / p95 / max (mm) | 1.800 / 4.200 / 4.200 / 4.200 | 1.600 / 2.600 / 6.800 / 16.800 | 3.400 / 3.400 / 11.800 / 11.800 | 4.200 / 8.400 / 8.400 / 8.400 |
| (iii) Section and chronological endpoint blocked, min / p50 / p95 / max (mm) | — | 4.200 / 4.200 / 8.400 / 15.800 | — | 0.150 / 4.200 / 8.400 / 12.600 |

| Axial proof limit, with no positive nominal witness in the sampled disc | Manifold wall starts | Manifold posted | Manifold internal transfers | Mold wall starts | Mold posted | Mold internal transfers |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 12,000 sweep checks exhausted | 1,759 | 6,849 | 3 | 75 | 381 | 37 |
| Subdivision depth reached 12 | 16 | 484 | 0 | 12 | 124 | 0 |

### Refusals and final residue

| Whole schedule and check | Refused trials with surviving removal | Unique final residue overlapped, mm² | Unique overlap cleared by kernel, mm² |
| --- | ---: | ---: | ---: |
| Manifold wall starts | 1,409 | 22.948 | 13.553 |
| Manifold posted passes | 3,786 | 67.412 | 54.466 |
| Manifold internal wall transfers | 0 | 0.000 | 0.000 |
| **Manifold union** | **5,195** | **68.265** | **55.318** |
| Mold wall starts | 83 | 0.396 | 0.396 |
| Mold posted passes | 292 | 14.827 | 13.087 |
| Mold internal wall transfers | 0 | 0.000 | 0.000 |
| **Mold union** | **375** | **15.223** | **13.482** |

Each refused trial was compared with the stock immediately before it. A hit requires an independent final R/64 residue cell centre to be occupied before the trial and cleared by its locally simulated material after the trial. The union counts each final cell once across overlapping trial footprints and retries. These areas describe geometric opportunity. A replacement still needs a reachable, legal approach and a chronological certificate.

### Decision and evidence

The axial proof reaches its work or subdivision limit in **9,740 of 10,480 refusals (92.94%)**. The posted-pass gate checks axial access before the scheduler can consider a stay-down connection. A trial cutting lead belongs to the candidate body. The join determines how the tool gets to that lead. Every traced posted refusal happened at this earlier axial predicate. The 265 blocked-disc witnesses also preclude a fully cleared route into that particular endpoint. The stock router does not run in these guards, so its own search budget and candidate count account for zero recorded events.

A true-radius planar disc cleared while the nominal chronological stock remained above the floor in 475 cases. Mold wall starts are the exception by count, with 242 axial mismatches among 329 refusals. Those candidates overlap **0.396 mm²** of final residue. The Manifold axial-mismatch candidates overlap **0 mm²**. The proposed fed-cut rule and entry relocation lack support as the dominant correction, so this continuation stops at arrival classification under the specified branch. Fixed isovalues, the whole-lap attempt and the per-visit retry reset stay in the verified build.

The scratch tracing build starts from `2654977b`. It records each guard outcome and reconciles all 10,480 events with the inventory, including retries. Landing depth is the maximum sampled nominal Z deficit. At the proof witness, disc centre and interior radial probes, reconstruct swept Z intervals from all indexed chronological sweeps at nominal cutter radius and join those intervals from blank top downward. This separates positive depth witnesses from inflated raster bounds. Finite samples can miss a narrow contact, and reaching a proof limit does not establish legal arrival. Manifold and Mold match all 30 serialized paths and motion tags from the baseline. Production gates retain the previous authoritative receipts for those same paths.

The scratch instrumentation and per-event data are in [arrival analysis](/private/tmp/s5-run27/arrival-analysis). [Full histograms](/private/tmp/s5-run27/arrival-analysis/summary-final.md) · [Kernel-cleared opportunity overlap](/private/tmp/s5-run27/arrival-analysis/opportunity-diff-final.txt)

## Differential residue

| Planner reason group | Manifold kernel-cleared area (mm²) | Mold kernel-cleared area (mm²) |
| --- | --- | --- |
| Cleared approach | 0.000 | 255.551 |
| Engagement limits | 202.421 | 48.103 |
| Climb or side engagement | 49.570 | 31.298 |
| Wall clearance or minimum removal | 0.000 | 56.188 |
| No legal contour | 3.296 | 34.796 |
| never attempted (no recorded local stop) | 7.110 | 23.361 |
| Planning raster resolution | 0.053 | 2.241 |
| Scheduled arrival | 0.026 | 0.325 |

Cause totals partition the kernel-cleared cells by the wavefront planner’s recorded stop. The planner records a nearby relevant refusal for each connected planning residue patch. This supports geographic attribution. A chronological refusal tag in the CSV instead measures overlap with an earlier rejected trial’s predicted removal, which can overlap other tags. “Never attempted” means there was no matched local stop in the planner receipt.

| Schedule | Kernel cleared (mm²) | Kernel-cleared patches | Wavefront cleared (mm²) | Wavefront-cleared patches | Net gap (mm²) |
| --- | --- | --- | --- | --- | --- |
| Manifold | 262.477 | 259 | 85.518 | 209 | 176.959 |
| Mold | 451.863 | 577 | 0.018 | 2 | 451.846 |

The comparison uses the production whole-schedule receipts from the current motion build, which match the inventoried merge. Components use four-connected R/64 cell faces. A scratch replay exposed planner gap footprints in the original chart without changing any path. Each selected invocation is matched to its published gap sequence. Both frozen kernel and wavefront sweeps were replayed chronologically over the signed-difference cells, reproducing the before/after masks exactly. Engagement uses length-weighted stations that first remove at least one patch cell. A blank percentile means there was no scored contributing cut.

| Patch | Level | Area (mm²) | Centroid (mm) | Dominant recorded stop | Kernel passes | Kernel p50 / p95 / max |
| --- | --- | --- | --- | --- | --- | --- |
| [Manifold 1](diff/manifold-1.png) | 2 | 26.183 | (46.574, 23.036) | engagement above normal ceiling | 43 | 26.5° / 44.5° / 49.5° |
| [Manifold 2](diff/manifold-2.png) | 2 | 21.533 | (45.603, 50.909) | engagement at allowance | 47 | 28.0° / 46.5° / 50.0° |
| [Mold 1](diff/mold-1.png) | 11 | 83.259 | (51.044, 32.563) | front has no certified approach from cleared stock | 90 | 29.0° / 45.5° / 50.0° |
| [Mold 2](diff/mold-2.png) | 4 | 67.157 | (82.135, 52.464) | closed front has no certified full lap with cleared leads | 15 | 27.0° / 42.0° / 47.5° |

The patch ledgers include both signs, split stop areas and arrival overlap for every connected component. [Manifold patch ledger](diff/manifold-patches.csv) · [Mold patch ledger](diff/mold-patches.csv)

## Arrival rules

**B first, then B + A.** The comparison starts at `2654977b`. Before the axial predicate, the planner tries the current floor pose, a certified existing route, a direct route and the existing stock router. A route must pass centre-domain and protected-stock geometry, chronological inflated clearance, and independent section clearance. A successful route is carried to emission. With no certified stay-down route, the actual destination or explicit lift landing must pass axial clearance. A failed route is replaced by an axial join only after that join certifies.

**Axial geometry.** For the fixed-axis cylindrical cutter in the posted model, each indexed sweep is clipped to the tip interval that covers the full requested Z slab. The projected sweep is a capsule. Intersections and extrema of capsule and target boundaries partition the clipped disk into strips with a fixed order of boundary crossings. The interval union on one interior slice of each strip certifies its full area. Closed capsules include the strip boundaries. The same argument works across stacked constant-Z sweeps by splitting at the events where their flute intervals start or end. Native ramps carry the existing uncertainty on both axes, using inner sweeps for positive proof and outer sweeps for a blockage witness.

The method has no axial subdivision or work budget. A clipped disk hole in an outer slice proves blockage. The implementation reports an unproved result when moving-Z overlap or native uncertainty defeats both bounds. This distinction matters for general partially overlapping angled sweeps. A successful stay-down connection still requires the inflated travel certificate. A failed inflated wall-transfer test can fall through to the exact axial test for its destination. The scheduler separately validates any actual fed move.

### Whole schedules

Lifts count independent replay lift groups between cuts. Posted retract groups count consecutive posted moves explicitly classified as retracts, a narrower measure. Recorded plan and link times respectively sum per-level planner wall time and link certificate wall time. Process time also includes preparation, discarded attempts and I/O. These runs used independent concurrent processes with one Rayon thread per process, so elapsed comparisons are approximate.

| Sample | Build | Non-cutting s | Kernel non-cutting s | Lifts | Posted retract groups | Recorded plan s | Recorded link s | Plan process s | Reachable residue mm² | Path levels identical vs before | Camcheck exit |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | before | 136.669 | 622.617 | 133 | 43 | 35.952 | 3.037 | — | 26.314 | 7/7 | 0 |
| bracket | b | 136.021 | 622.617 | 133 | 43 | 14.860 | 1.239 | 16.799 | 26.314 | 4/7 | 0 |
| bracket | ba-cached | 141.264 | 622.617 | 129 | 25 | 35.710 | 12.135 | 51.312 | 26.314 | 0/7 | 0 |
| mold | before | 284.315 | 542.651 | 404 | 71 | 137.300 | 17.302 | — | 802.116 | 18/18 | 0 |
| mold | b | 284.315 | 542.651 | 404 | 71 | 45.366 | 6.147 | 72.369 | 802.116 | 18/18 | 0 |
| mold | ba-cached | 260.159 | 542.651 | 368 | 58 | 45.348 | 3.792 | 71.388 | 781.102 | 7/18 | 0 |
| manifold | before | 866.501 | 844.841 | 1446 | 37 | 354.295 | 3.918 | — | 1131.407 | 12/12 | 101 |
| manifold | b | 866.352 | 844.841 | 1446 | 37 | 131.869 | 1.325 | 166.318 | 1131.407 | 10/12 | 101 |
| manifold | ba-cached | 986.873 | 844.841 | 1709 | 36 | 202.838 | 2.010 | 271.268 | 1031.616 | 0/12 | 101 |

Posted checks list engaged link mm, nonclimb mm, rapid collisions, entry violations, omitted cut chords, and omitted entry chords. Independent checks list uncleared link chords, nonclimb mm, protected chords, and illegal centres.

| Sample | Build | Posted zero checks | Independent zero checks |
| --- | --- | --- | --- |
| bracket | before | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| bracket | b | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| bracket | ba-cached | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| mold | before | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| mold | b | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| mold | ba-cached | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| manifold | before | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| manifold | b | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |
| manifold | ba-cached | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0 / 0.000 / 0 / 0 |

| Sample | Build | Posted pass refusals | Wall-start refusals | Wall-transfer refusals | Existing route certified | New direct route | New lattice route | Route budget |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| bracket | before | 351 | 14 | 0 | 0 | 0 | 0 | 0 |
| bracket | b | 351 | 14 | 0 | 0 | 0 | 0 | 0 |
| bracket | ba-cached | 15 | 12 | 0 | 0 | 0 | 0 | 0 |
| mold | before | 670 | 329 | 37 | 0 | 0 | 0 | 0 |
| mold | b | 670 | 329 | 37 | 0 | 0 | 0 | 0 |
| mold | ba-cached | 223 | 251 | 71 | 0 | 0 | 15 | 0 |
| manifold | before | 7595 | 1846 | 3 | 0 | 0 | 0 | 0 |
| manifold | b | 7592 | 1846 | 3 | 0 | 3 | 0 | 0 |
| manifold | ba-cached | 290 | 90 | 2 | 0 | 1 | 0 | 0 |

#### Bracket residue by level

| Level | Kernel mm² | before | b | ba-cached |
| --- | --- | --- | --- | --- |
| 0 | 17.262 | 8.771 | 8.771 | 8.771 |
| 1 | 14.959 | 8.771 | 8.771 | 8.771 |
| 2 | 13.975 | 8.771 | 8.771 | 8.771 |
| 3 | 0.000 | 0.000 | 0.000 | 0.000 |
| 4 | 0.000 | 0.000 | 0.000 | 0.000 |
| 5 | 0.000 | 0.000 | 0.000 | 0.000 |
| 6 | 0.000 | 0.000 | 0.000 | 0.000 |

#### Mold residue by level

| Level | Kernel mm² | before | b | ba-cached |
| --- | --- | --- | --- | --- |
| 0 | 0.000 | 10.195 | 10.195 | 10.195 |
| 1 | 0.000 | 9.088 | 9.088 | 9.088 |
| 2 | 0.000 | 0.000 | 0.000 | 0.000 |
| 3 | 47.294 | 119.338 | 119.338 | 100.037 |
| 4 | 0.000 | 67.157 | 67.157 | 66.823 |
| 5 | 0.000 | 13.482 | 13.482 | 13.482 |
| 6 | 0.000 | 0.000 | 0.000 | 0.000 |
| 7 | 0.000 | 12.639 | 12.639 | 12.639 |
| 8 | 0.000 | 0.000 | 0.000 | 0.000 |
| 9 | 0.009 | 0.000 | 0.000 | 0.000 |
| 10 | 0.009 | 2.707 | 2.707 | 2.707 |
| 11 | 170.886 | 346.447 | 346.447 | 344.962 |
| 12 | 122.625 | 209.048 | 209.048 | 209.153 |
| 13 | 5.335 | 7.436 | 7.436 | 7.436 |
| 14 | 3.322 | 3.788 | 3.788 | 3.788 |
| 15 | 0.791 | 0.791 | 0.791 | 0.791 |
| 16 | 0.000 | 0.000 | 0.000 | 0.000 |
| 17 | 0.000 | 0.000 | 0.000 | 0.000 |

#### Manifold residue by level

| Level | Kernel mm² | before | b | ba-cached |
| --- | --- | --- | --- | --- |
| 0 | 40.289 | 64.187 | 64.187 | 47.039 |
| 1 | 2.549 | 0.202 | 0.202 | 0.000 |
| 2 | 184.535 | 257.229 | 257.229 | 224.578 |
| 3 | 190.696 | 223.787 | 223.787 | 231.750 |
| 4 | 22.931 | 26.517 | 26.517 | 26.367 |
| 5 | 154.793 | 183.480 | 183.480 | 169.541 |
| 6 | 188.288 | 189.844 | 189.844 | 168.390 |
| 7 | 170.367 | 185.985 | 185.985 | 163.775 |
| 8 | 0.000 | 0.044 | 0.044 | 0.044 |
| 9 | 0.000 | 0.044 | 0.044 | 0.044 |
| 10 | 0.000 | 0.044 | 0.044 | 0.044 |
| 11 | 0.000 | 0.044 | 0.044 | 0.044 |

### Refusal classes

#### Bracket

| Build | Scope | Fed contact | Axial mismatch | Blocked endpoint | Proof limit | Other | Total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| before | posted_pass | 0 | 27 | 0 | 324 | 0 | 351 |
| before | wall_run | 0 | 9 | 0 | 4 | 1 | 14 |
| before | wall_transfer | 0 | 0 | 0 | 0 | 0 | 0 |
| b | posted_pass | 0 | 27 | 0 | 324 | 0 | 351 |
| b | wall_run | 0 | 9 | 0 | 4 | 1 | 14 |
| b | wall_transfer | 0 | 0 | 0 | 0 | 0 | 0 |
| ba-cached | posted_pass | 0 | 15 | 0 | 0 | 0 | 15 |
| ba-cached | wall_run | 0 | 12 | 0 | 0 | 0 | 12 |
| ba-cached | wall_transfer | 0 | 0 | 0 | 0 | 0 | 0 |

#### Mold

| Build | Scope | Fed contact | Axial mismatch | Blocked endpoint | Proof limit | Other | Total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| before | posted_pass | 0 | 3 | 162 | 505 | 0 | 670 |
| before | wall_run | 0 | 242 | 0 | 87 | 0 | 329 |
| before | wall_transfer | 0 | 0 | 0 | 37 | 0 | 37 |
| b | posted_pass | 0 | 3 | 162 | 505 | 0 | 670 |
| b | wall_run | 0 | 242 | 0 | 87 | 0 | 329 |
| b | wall_transfer | 0 | 0 | 0 | 37 | 0 | 37 |
| ba-cached | posted_pass | 0 | 13 | 210 | 0 | 0 | 223 |
| ba-cached | wall_run | 0 | 251 | 0 | 0 | 0 | 251 |
| ba-cached | wall_transfer | 0 | 0 | 71 | 0 | 0 | 71 |

#### Manifold

| Build | Scope | Fed contact | Axial mismatch | Blocked endpoint | Proof limit | Other | Total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| before | posted_pass | 0 | 159 | 103 | 7333 | 0 | 7595 |
| before | wall_run | 0 | 71 | 0 | 1775 | 0 | 1846 |
| before | wall_transfer | 0 | 0 | 0 | 3 | 0 | 3 |
| b | posted_pass | 0 | 156 | 103 | 7333 | 0 | 7592 |
| b | wall_run | 0 | 71 | 0 | 1775 | 0 | 1846 |
| b | wall_transfer | 0 | 0 | 0 | 3 | 0 | 3 |
| ba-cached | posted_pass | 0 | 153 | 137 | 0 | 0 | 290 |
| ba-cached | wall_run | 0 | 90 | 0 | 0 | 0 | 90 |
| ba-cached | wall_transfer | 0 | 0 | 2 | 0 | 0 | 2 |

### Coupon matrix

Entries give reachable residue in mm², recorded plan time in seconds, and nonzero independent checks. The 72 coupon cases sum to 7,521 lift groups and 2,117.112 s of estimated fed and rapid non-cutting on each build. Each variant’s lift and non-cutting values are identical across the three builds. The coupon replays have no production timing or chronological arrival trace. [Per-variant benchmark CSV](/private/tmp/s5-run27/arrival-rules/tables/coupon-results.csv)

#### d-off-centre-rectangle

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 1.230 / 3.168 / zero | 1.230 / 3.641 / zero | 1.230 / 2.022 / zero |
| rotate | 1.230 / 2.932 / zero | 1.230 / 3.583 / zero | 1.230 / 2.020 / zero |
| shift | 1.230 / 2.858 / zero | 1.230 / 3.583 / zero | 1.230 / 2.022 / zero |
| mirror | 1.230 / 2.922 / zero | 1.230 / 3.669 / zero | 1.230 / 2.074 / zero |
| double | 4.922 / 2.786 / zero | 4.922 / 3.582 / zero | 4.922 / 2.025 / zero |
| wall-plus | 1.266 / 2.834 / zero | 1.266 / 3.633 / zero | 1.266 / 2.038 / zero |
| wall-minus | 1.863 / 3.648 / zero | 1.863 / 4.564 / zero | 1.863 / 2.634 / zero |
| dump | 1.556 / 2.787 / zero | 1.556 / 3.343 / zero | 1.556 / 1.974 / zero |

#### e-one-boss

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 93.568 / 72.010 / zero | 93.568 / 54.725 / zero | 93.568 / 32.143 / zero |
| rotate | 93.568 / 90.043 / zero | 93.568 / 54.676 / zero | 93.568 / 32.179 / zero |
| shift | 93.568 / 116.613 / zero | 93.568 / 54.844 / zero | 93.568 / 32.170 / zero |
| mirror | 139.210 / 152.228 / zero | 139.210 / 85.628 / zero | 139.210 / 55.107 / zero |
| double | 374.273 / 55.509 / zero | 374.273 / 55.353 / zero | 374.273 / 32.279 / zero |
| wall-plus | 133.146 / 113.305 / zero | 133.146 / 83.752 / zero | 133.146 / 54.999 / zero |
| wall-minus | 159.073 / 14.312 / zero | 159.073 / 13.885 / zero | 159.073 / 10.261 / zero |
| dump | 138.278 / 10.695 / zero | 138.278 / 11.559 / zero | 138.278 / 8.282 / zero |

#### o-boss-bridge

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 154.644 / 61.082 / zero | 154.644 / 56.075 / zero | 154.644 / 46.964 / zero |
| rotate | 154.644 / 52.165 / zero | 154.644 / 54.411 / zero | 154.644 / 47.045 / zero |
| shift | 154.644 / 45.099 / zero | 154.644 / 53.332 / zero | 154.644 / 47.353 / zero |
| mirror | 156.489 / 122.426 / zero | 156.489 / 54.443 / zero | 156.489 / 49.642 / zero |
| double | 618.574 / 103.583 / zero | 618.574 / 49.448 / zero | 618.574 / 50.409 / zero |
| wall-plus | 161.306 / 105.171 / zero | 161.306 / 50.228 / zero | 161.306 / 51.582 / zero |
| wall-minus | 194.142 / 112.107 / zero | 194.142 / 90.539 / zero | 194.142 / 58.909 / zero |
| dump | 153.378 / 96.465 / zero | 153.378 / 77.873 / zero | 153.378 / 50.350 / zero |

#### r-boss-wall-corner

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 53.991 / 19.867 / zero | 53.991 / 18.440 / zero | 53.991 / 21.177 / zero |
| rotate | 53.991 / 26.402 / zero | 53.991 / 18.444 / zero | 53.991 / 20.172 / zero |
| shift | 53.991 / 30.149 / zero | 53.991 / 18.961 / zero | 53.991 / 19.765 / zero |
| mirror | 57.621 / 10.065 / zero | 57.621 / 6.806 / zero | 57.621 / 6.828 / zero |
| double | 215.965 / 29.099 / zero | 215.965 / 42.978 / zero | 215.965 / 21.348 / zero |
| wall-plus | 47.065 / 87.795 / zero | 47.065 / 77.019 / zero | 47.065 / 42.447 / zero |
| wall-minus | 48.059 / 61.264 / zero | 48.059 / 63.865 / zero | 48.059 / 28.446 / zero |
| dump | 48.709 / 88.209 / zero | 48.709 / 76.214 / zero | 48.709 / 42.312 / zero |

#### f-two-bosses

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 25.866 / 10.039 / zero | 25.866 / 19.326 / zero | 25.866 / 8.336 / zero |
| rotate | 25.866 / 8.456 / zero | 25.866 / 12.104 / zero | 25.866 / 8.347 / zero |
| shift | 25.866 / 8.262 / zero | 25.866 / 9.522 / zero | 25.866 / 8.348 / zero |
| mirror | 27.396 / 8.230 / zero | 27.396 / 9.207 / zero | 27.396 / 8.465 / zero |
| double | 103.465 / 7.776 / zero | 103.465 / 8.469 / zero | 103.465 / 8.324 / zero |
| wall-plus | 26.596 / 8.231 / zero | 26.596 / 8.280 / zero | 26.596 / 8.912 / zero |
| wall-minus | 33.170 / 9.046 / zero | 33.170 / 8.619 / zero | 33.170 / 9.385 / zero |
| dump | 29.461 / 7.336 / zero | 29.461 / 7.016 / zero | 29.461 / 7.657 / zero |

#### k-one-pass-skin

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 0.000 / 0.037 / zero | 0.000 / 0.027 / zero | 0.000 / 0.030 / zero |
| rotate | 0.000 / 0.036 / zero | 0.000 / 0.028 / zero | 0.000 / 0.030 / zero |
| shift | 0.000 / 0.043 / zero | 0.000 / 0.027 / zero | 0.000 / 0.029 / zero |
| mirror | 0.000 / 0.049 / zero | 0.000 / 0.028 / zero | 0.000 / 0.030 / zero |
| double | 0.000 / 0.037 / zero | 0.000 / 0.028 / zero | 0.000 / 0.029 / zero |
| wall-plus | 0.000 / 0.044 / zero | 0.000 / 0.033 / zero | 0.000 / 0.036 / zero |
| wall-minus | 0.000 / 0.500 / zero | 0.000 / 0.272 / zero | 0.000 / 0.293 / zero |
| dump | 0.000 / 0.047 / zero | 0.000 / 0.035 / zero | 0.000 / 0.037 / zero |

#### l-asymmetric-skin

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 0.000 / 0.820 / over_normal_unrecorded_mm=0.234297 | 0.000 / 0.403 / over_normal_unrecorded_mm=0.234297 | 0.000 / 0.439 / over_normal_unrecorded_mm=0.234297 |
| rotate | 0.000 / 0.845 / over_normal_unrecorded_mm=0.234297 | 0.000 / 0.403 / over_normal_unrecorded_mm=0.234297 | 0.000 / 0.437 / over_normal_unrecorded_mm=0.234297 |
| shift | 0.000 / 0.822 / over_normal_unrecorded_mm=0.234297 | 0.000 / 0.404 / over_normal_unrecorded_mm=0.234297 | 0.000 / 0.434 / over_normal_unrecorded_mm=0.234297 |
| mirror | 0.000 / 0.883 / over_normal_unrecorded_mm=0.419603 | 0.000 / 0.393 / over_normal_unrecorded_mm=0.419603 | 0.000 / 0.428 / over_normal_unrecorded_mm=0.419603 |
| double | 0.000 / 0.852 / over_normal_unrecorded_mm=0.468594 | 0.000 / 0.403 / over_normal_unrecorded_mm=0.468594 | 0.000 / 0.458 / over_normal_unrecorded_mm=0.468594 |
| wall-plus | 0.000 / 0.852 / over_normal_unrecorded_mm=0.234306 | 0.000 / 0.389 / over_normal_unrecorded_mm=0.234306 | 0.000 / 0.445 / over_normal_unrecorded_mm=0.234306 |
| wall-minus | 0.000 / 0.781 / over_normal_unrecorded_mm=0.321596 | 0.000 / 0.373 / over_normal_unrecorded_mm=0.321596 | 0.000 / 0.420 / over_normal_unrecorded_mm=0.321596 |
| dump | 0.000 / 0.762 / over_normal_unrecorded_mm=0.0848756 | 0.000 / 0.359 / over_normal_unrecorded_mm=0.0848756 | 0.000 / 0.404 / over_normal_unrecorded_mm=0.0848756 |

#### q-exterior-thin-skin

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 0.000 / 0.034 / zero | 0.000 / 0.018 / zero | 0.000 / 0.020 / zero |
| rotate | 0.000 / 0.027 / zero | 0.000 / 0.017 / zero | 0.000 / 0.020 / zero |
| shift | 0.000 / 0.026 / zero | 0.000 / 0.017 / zero | 0.000 / 0.019 / zero |
| mirror | 0.000 / 0.025 / zero | 0.000 / 0.017 / zero | 0.000 / 0.019 / zero |
| double | 0.000 / 0.031 / zero | 0.000 / 0.017 / zero | 0.000 / 0.020 / zero |
| wall-plus | 0.000 / 0.025 / zero | 0.000 / 0.017 / zero | 0.000 / 0.020 / zero |
| wall-minus | 0.000 / 0.026 / zero | 0.000 / 0.017 / zero | 0.000 / 0.020 / zero |
| dump | 0.000 / 0.023 / zero | 0.000 / 0.015 / zero | 0.000 / 0.017 / zero |

#### s-thin-floor-pocket

| Variant | before | b | ba-cached |
| --- | --- | --- | --- |
| base | 4.280 / 0.015 / zero | 4.280 / 0.009 / zero | 4.280 / 0.010 / zero |
| rotate | 4.280 / 0.025 / zero | 4.280 / 0.009 / zero | 4.280 / 0.011 / zero |
| shift | 4.280 / 0.015 / zero | 4.280 / 0.009 / zero | 4.280 / 0.010 / zero |
| mirror | 4.280 / 0.015 / zero | 4.280 / 0.009 / zero | 4.280 / 0.010 / zero |
| double | 17.121 / 0.018 / zero | 17.121 / 0.009 / zero | 17.121 / 0.010 / zero |
| wall-plus | 4.289 / 0.012 / zero | 4.289 / 0.009 / zero | 4.289 / 0.011 / zero |
| wall-minus | 4.623 / 0.015 / zero | 4.623 / 0.009 / zero | 4.623 / 0.010 / zero |
| dump | 4.280 / 0.020 / zero | 4.280 / 0.011 / zero | 4.280 / 0.012 / zero |

| Build | Cases | Exact paths and tags vs before | Zero-gate cases | Changed gate vectors vs before |
| --- | --- | --- | --- | --- |
| before | 72 | 72 | 64 | 0 |
| b | 72 | 72 | 64 | 0 |
| ba-cached | 72 | 72 | 64 | 0 |

### Gate and timing interpretation

The optimized B + A candidate uses clipped-perimeter coverage and revalidates a small covering subset across neighboring arrangement slices. An immutable-prefix approach check reuses the axial cache before copying trial stock for tentative cuts. The first exact benchmark was stopped after 403 seconds while Bracket remained in first-level link certification. The clipped-perimeter variant finished Mold and Manifold. The final cached variant reproduced every exported path, gap and motion array on those 30 levels and completed Bracket, too. The 51.312 s complete Bracket planning process includes 35.710 s recorded in the planner and 12.135 s in link certification.

All three final production receipts meet the six zero gates for engaged fed motion, wrong-direction cutting, rapid collisions, entry violations and both kinds of omissions. Manifold camcheck exits 101 solely on the held time limit. The archived `2654977b` baseline is 866.501 s. The 907.853 s figure belongs to the earlier Mac parent. Timing rows distinguish planner wall time, link certification wall time and total process time. They come from single-threaded processes on a shared machine, with different concurrent workloads between receipts.

The matched trace reproduced all 37 levels of each candidate. Axial proof-limit refusals were 10,068 → 10,068 → 0 across the three samples. All 954 final refusals had an exact blockage witness. Fed-contact refusals stayed at zero. [Matched refusal ledger](/private/tmp/s5-run27/arrival-rules/trace-arrival-rules-final.md)

- Rule B certified three direct connections on Manifold and suppressed three axial mismatches. Lift count and residue match the baseline. Its Manifold non-cutting change was −0.149 s. Bracket’s change was −0.648 s and Mold’s rounded time is unchanged.
- On Manifold, B + A admits many candidates that previously exhausted the axial proof. The planner accepted 19,494 posted pass candidates against 12,992 on B. The emitted path gained 261 passes and 263 independent lift groups, with 99.791 mm² less residue. Corner-peel pass tags rose from 248 to 496 and their fed-link cost rose 103.944 s. The largest non-cutting increases are on L2, L5, L6 and L7. The whole schedule adds 120.371 s over the baseline, leaving it 142.032 s above the kernel.
- Mold loses 120 emitted passes and 36 independent lift groups, with 21.015 mm² less residue. Its posted non-cutting improves by 24.156 s, mostly on L11 and L12. Bracket’s residue holds at 26.314 mm². It has four fewer independent lift groups and 4.595 s more posted non-cutting than baseline.
- All 72 isolated coupon variants match the baseline serialized paths, annotations and verification vectors on both builds. The eight `l-asymmetric-skin` coupons already record nonzero unrecorded over-normal lengths. The strict all-coupon zero condition is still outstanding, so `arrival-rules.DONE` is absent.

The differential residue map puts the largest remaining coverage work in load-limited Manifold patches and missing cleared approaches in Mold. Orientation changes are deferred under the requested stop condition.

The held Manifold exterior rim remains at 16 wall passes and 16 floor ascents. It adds no short-span lifts. Its non-cutting is 19.871 → 19.871 → 19.860 s, so the increase is elsewhere in the schedule.

The exact fallback ran on the 37 old Mold transfer refusals. Their geometric chord keys recur among 71 exact blocked arrivals in the changed schedule. The matched traces still see zero sampled nominal intrusion along the fed segment. The exact axial witness is at stock 8.4 mm above the floor on the L11 case and 3.4 mm on the L12 cases. The exact fallback diagnoses the vertical destination volume, which is a separate condition from a clear in-plane motion.

The release build and 73 focused tests passed, with two existing ignored tests. The production sources and frozen replay inputs match the prior cached camcheck provenance. The added Rust scan returned zero fixture literal or literal level/depth comparison hits. The broad coordinate-pattern scan found 19 normalized disk witnesses and synthetic geometry test entries. No fixture identifiers or fixture coordinates drive planner decisions.

### Mold wall-start class (ii) provenance

The 242 witnesses are all in the baseline L11 and L12 wall-start checks. `SectionTravelStock::new` builds its initial mask from the current dump’s removable region intersected with section stock, with protected cells subtracted. `Replay::sync` stamps the emitted current-level entry and cut motions into that mask. It receives a separate chronological 3D stock clone from the preceding schedule. The stock-plane predicate considers an excluded cell clear from initialization.

| Level | Wall refusals | Floor Z | Nominal stock Z | Z deficit (mm) | Origin of the section-clear state at the maximum-Z witness |
| --- | ---: | ---: | ---: | ---: | --- |
| L11 | 83 | −8.4 | 0.0 | 8.4 | Protected exclusion. The 3D sweep history retained blank-top stock. |
| L12 | 124 | −11.8 | −8.4 | 3.4 | Outside the L12 removable region. Seven events also have a protected witness at the same Z. The controlling 3D sweeps were on L11. |
| L12 | 35 | −11.8 | 0.0 | 11.8 | Protected exclusion. The 3D sweep history retained blank-top stock. |

All 242 landing discs had other occupied removable cells in the initial mask and became section-clear during current-level replay. The culprit cells themselves were all excluded in the initial mask, so no current-level sweep marked them clear. On L12, all 124 cases at Z −8.4 match L11 emitted sweep geometry. For example, L11 chord 12819 at −8.4 establishes the stock surface at (19.611, 27.247) mm. This point lies outside the L12 removable mask, in the L12 landing disc centred at (17.351, 21.790) mm. The section therefore reports that disc clear after its included cells are swept, while the chronological model retains 3.4 mm of stock over the L12 floor at the witness.

At the blank-top examples, every maximum-Z witness was sampled 0.000006 mm inside the nominal cutter radius, so their Z deficits describe stock height at a tangency-scale radial probe. On the L11-floor group, the observed radial inset reaches 0.093750 mm. The baseline footprint overlap for all class (ii) wall refusals is 0.396 mm², and the planner rule remains as specified. The scratch provenance trace matches all 18 baseline Mold after-path, annotation, incoming, and gap arrays byte for byte. [Sweep and mask provenance](/private/tmp/s5-run27/arrival-analysis/provenance-geometry-summary.log) · [Path check](/private/tmp/s5-run27/arrival-analysis/provenance-path-check.log)
