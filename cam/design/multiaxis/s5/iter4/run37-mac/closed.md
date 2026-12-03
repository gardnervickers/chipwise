# Run 37 — default posting, bite chronology and bridge certificates

Baseline is `3f7ad7ed`. The default gate uses the existing stock-aware coupon scheduler, pinned LinuxCNC post and decoded NC check. The Run 36 receipts match the input source chords to their final emitted destination. All existing coupon misses originate in the spike’s motion scheduler. The decoder retained all cuts that reached it.

## Default-path omission causes before a fix

| Coupon twin | Omitted cuts | Stage | Recorded refusal | First source chord and XYZ endpoints (mm) |
| --- | ---: | --- | --- | --- |
| e dump | 14 | Motion scheduling | Arrival at the scheduled source station refused | 5957 (32.454727, 16.728398, -4.200000) → (32.328223, 16.898730, -4.200000) |
| e mirror | 709 | Motion scheduling | Arrival at the scheduled source station refused | 4504 (-54.337377, 30.675809, -4.200000) → (-54.202113, 30.749239, -4.200000) |
| e mirror | 1 | Motion scheduling | Section and scheduled-stock cut recheck both refused | 6092 (-53.029142, 28.727167, -4.200000) → (-52.909560, 28.996940, -4.200000) |
| e wall-minus | 624 | Motion scheduling | Arrival at the scheduled source station refused | 4180 (54.680696, 17.430387, -4.200000) → (54.534788, 17.397646, -4.200000) |
| e wall-minus | 3 | Motion scheduling | Section and scheduled-stock cut recheck both refused | 4523 (52.829791, 18.379444, -4.200000) → (52.739553, 18.021045, -4.200000) |
| e wall-plus | 266 | Motion scheduling | Arrival at the scheduled source station refused | 4605 (54.326002, 17.326597, -4.200000) → (54.190299, 17.253227, -4.200000) |
| e wall-plus | 1 | Motion scheduling | Section and scheduled-stock cut recheck both refused | 5994 (53.029450, 19.272047, -4.200000) → (52.909861, 19.002258, -4.200000) |
| o dump | 6 | Motion scheduling | Arrival at the scheduled source station refused | 5149 (50.325645, 24.619453, -4.200000) → (50.332617, 24.422227, -4.200000) |
| o wall-minus | 194 | Motion scheduling | Arrival at the scheduled source station refused | 5008 (21.672853, 23.443553, -4.200000) → (21.662793, 23.853337, -4.200000) |
| r wall-minus | 39 | Motion scheduling | Arrival at the scheduled source station refused | 1984 (21.672853, 31.105553, -4.200000) → (21.662793, 31.515337, -4.200000) |
| t rotate | 4,960 | Motion scheduling | Arrival at the scheduled source station refused | 2 (-13.738069, 8.234329, -4.200000) → (-13.752510, 8.275058, -4.200000) |
| u rotate | 9,529 | Motion scheduling | Arrival at the scheduled source station refused | 2 (-3.156840, -5.381902, -4.200000) → (-3.556450, -4.754251, -4.200000) |

### First blocked motion and cascade

| Twin | Earliest blocked source span | Physical reason |
| --- | --- | --- |
| e mirror | Entry coil links 4491–4503 | Section clearance and nominal section travel pass. Chronological inflated travel, retrace, swept strip and axial arrival fail. The first link sees 16° of left-side stock and the last sees 44.5°. |
| e wall-plus | Entry coil links 4592–4604 | Same mechanism. The first and last sampled links see 14.5° and 44.5° on the left. |
| e wall-minus | Entry coil links 4174–4179 | Same mechanism. Scheduled stock measures 65° left at the first link and 51° at the last. The section cut probe reports 0° on both. |
| e dump | Wall links 5953–5956 and 5970–5972 | The section clears the links. The wall contact fails strict protected-stock travel geometry, and chronological stock refuses inflated travel and axial access. Real sampled right-side engagement is 2–5°. |
| o dump | Air groups ending at 5148 and 5194 | Planned wall geometry is centre-legal. The air destinations penetrate strict protected-stock clearance by 0.234 and 0.039 µm. All 91 and 80 distinct proposed fed recovery starts fail the geometry test. |
| o wall-minus | Wall link ending at 5007 | 153 omitted wall chords have wall-contact geometry. A later 41 omitted chords are legal interior cuts whose arrival fails after the wall history changes. At interior chord 6174 the 91 distinct recovery leads refused 25 geometry, 10 axial, 25 direction and 31 load. Six transient body rejections recovered. |
| r wall-minus | Wall link ending at 1983 | Start and target are centre-legal and penetrate strict protected-stock clearance by about 1 µm. All 68 distinct first recovery leads fail geometry. |
| t rotate | Descent 1, first cut 2 | The true stock clearance is 6.016 mm from the cutter centre. The synthetic AABB places the entire R6 disc inside stock, so motion scheduling refuses the floor arrival. |
| u rotate | Descent 1, first cut 2 | The true clearance is 6.239 mm. The synthetic AABB overlaps the disc by 0.618 mm, a 2.209 mm² cap. |

The three failing e entry coils grow immediately after a translated helix. The section raster stamps the projected entry footprint. The chronological representation erodes non-rail native-ramp clearance by 0.0201 mm because those ramps can become native curves at posting. The translated ramps in these three paths have line geometry in the production post. A scratch counterfactual with line padding on constant-floor ramp edges removed all three cascades, but would also affect native source curves. The retained fix leaves the padding intact and rejects a coil while evaluating its declared air, before commit. The field can continue from the unchanged entry pose. The old later load failures followed missing predecessor sweeps and disappeared in this trial.

The t and u blanks each occupy 3,072 mm². Their 37° axis-aligned envelope covers 6,148 mm². `PostedModel` carries only world-coordinate min and max bounds. A post-only fixture frame can preserve the rotated raw plan and express exact rectangular stock for scheduling, but would need to round-trip the source path, metadata, stock frame and decoded receipt together. Rotating the fixture back before planning would substitute the base case for the rotate twin.

### Isolated posting repair and flag-off gate

The entry-coil check runs once before committing a coil with declared air. It replays preceding cut chords into temporary scheduled stock and requires a legal swept transfer or an axial arrival before another source cut is committed. The wall correction preserves the original geometry. It only converts a declared air chord on the wall body when strict travel geometry and axial access fail, the existing wall band certifies the chord, and both section and chronological stock certify it as ordinary cutting. No motion or post cutoff was relaxed. The seven corrected variants select and post complete new paths. Old omitted source chords are not carried into a new path unless that path certifies them.

The two-file planner repair is saved separately in `/private/tmp/s5-run37/posting/repair.patch`. The source touches are `arrival.rs` in `certify_wall_travel` and `check`, and one precommit call in the box-owned `entry_seed.rs::grow`. The new `run16.py posted-coupon-twins` entry point runs the fixed 64-case audit with bites disabled and propagates the decoded coverage exit code. The audit also requires a nonempty matched cut set. The historical planar runner remains available.

**55/64 → 62/64.** Every exported cut survived NC decoding. The two rotated wedge fixtures retain their known stock-model failures.

| Variant | Omitted cuts before → after | Exact sources matched / planned after | Exported cuts missing in NC |
| --- | ---: | ---: | ---: |
| e mirror | 710 → 0 | 4,202 / 4,202 | 0 |
| e wall-plus | 267 → 0 | 4,765 / 4,765 | 0 |
| e wall-minus | 627 → 0 | 3,853 / 3,853 | 0 |
| e dump | 14 → 0 | 4,629 / 4,629 | 0 |
| o wall-minus | 194 → 0 | 4,759 / 4,759 | 0 |
| o dump | 6 → 0 | 5,059 / 5,059 | 0 |
| t rotate | 4,960 → 4,960 | 0 / 4,960 | 0 |
| u rotate | 9,529 → 9,529 | 1 / 9,530 | 0 |
| r wall-minus | 39 → 0 | 1,951 / 1,951 | 0 |

The focused wavefront tests passed 4, with 1 existing ignore. In a targeted wall probe, the independent wrong-side length remained zero. The o dump residue rose 6.038 mm², and o wall-minus residue fell 5.572 mm². The separate planar observer counted additional margin-blocked links on those two cases. The exact NC omission gate uses the stock-aware posting result.

The pinned production camcheck reports all six zero gates on Bracket, Mold and Manifold with the flag off. Bracket and Mold exit 0. Manifold exits 101 on its existing non-cutting comparison at 895.415 s against 844.841 s for the kernel. Independent totals on all three samples equal the prior default totals.

## Bite chronology

Neither proposed stale-bite ordering case explains the Run 36 Manifold L2/L3 witnesses. Both floors have zero bite receipts. Every witnessed chord matches a raw planned cut at the emitted endpoints. Neither emitted floor added a recovery cut, omitted a source cut or inverted its source cut order. The only earlier bite is on L0 at Z −4.2 mm. It is 21.362 mm from the nearest witness probe centre and 4.2 or 8.4 mm above the affected floor. The independent per-level replay initializes the matching frozen floor section and never injects the L0 bite.

| Old Run 36 floor | First raw ordinary sequence split | Flag-on exact witnesses | First demonstrated stock difference |
| --- | --- | --- | --- |
| Manifold L2 | Cut ordinal 753. Off begins a bottom wall contour and on selects an interior cut. | 17 samples. 16 lie on geometries absent from the default emitted path. | On the shared off 4971 → on 5058 chord, the independent angle rises 48.5° → 51°. Continuous capsules confirm five extra live 0.5° probe bins. Default raw ordinary chord 5485, posted 4960, removed those cells earlier. |
| Manifold L3 | Cut ordinal 753, with the same wall-contour versus interior-cut split. | 23 samples. All lie on geometries absent from the default emitted path. | At a shared edge where the load drops instead, three earlier opt-in ordinary cuts remove 15 sampled bins. The continuous occupancy changes before the witness. |

The old flag switched the section and routing gauges before the scout, even when the alternate then emitted no bites and returned that scout unchanged. The repaired order starts with the ordinary scout and creates the intrinsic-chart trial only for a proposed bite schedule. A level without committed bites keeps the ordinary path and its posting certificate. When a bite is kept, its committed cuts are replayed into the section gauge and chronological columns before control returns to subsequent pass planning. The successful trial carries the same intrinsic configuration into motion. The next section starts from the previous section’s actually emitted stock. No direction, load, wall or travel threshold changed in this step.

The posting changes for this step are two call sites in `plan/motion.rs`. The frame is selected from committed bite receipts and passed into `PlanarTransfer::new`. The box-owned `wavefront/mod.rs` only drops the now-unused flag export. The transaction setup and commit ordering live in `arrival.rs` and `bites.rs`.

### p mirror witness

Default wall chord 17624 and opt-in chord 17936 have identical endpoints. Earlier ordinary OneWayOffset chords 16506–16507 and 16597–16599 in the default schedule remove every probe cell newly live in the opt-in witness. A chart-only scout without emitted bites keeps these offsets and measures zero over-normal length. The opt-in schedule changes the earlier pass geometry after a 22.686 mm bite. The replacement wall and two offset sequences leave a crescent that the later wall chord enters.

Omitting the bite stamps while holding the subsequent opt-in geometry fixed leaves the overload unchanged. Restamping all 146 aligned Cut→Link kind differences also leaves it unchanged. Restoring only default offset chords 16597–16599 into the fixed-history measurement brings all nine witness probe angles and continuous occupancy hashes back to the default. At the endpoint the independent gauge returns from 50.408° to 41°, below the 50.130° ceiling. The new ordering still reproduces 0.083833 mm on this *unposted* twin. Its sections were planned in chronological order, and the changed earlier geometry is the demonstrated cause.

`Planner::advance` measured 40.0° and 49.5° on the default and opt-in wall trial endpoints. Neither requested a finishing record there. The independent stock gauge measured 41.0° and 50.408°. With this coupon’s section-only input, the scheduled posting check is absent. The separate section evaluator also returned zero above-normal length, so its veto did not catch the witness. The inverse test suppresses nine overlapping default sweeps and reproduces the same endpoint and over-normal length, with seven of nine sample hashes matching exactly.

The repaired Manifold L2 and L3 match the flag-off serialized motion payloads byte for byte. The independent wrong-direction and over-normal pairs match exactly as binary floating-point values. L2 is 0 / 0.158492676 mm and L3 is 0 / 0.180836744 mm. The candidate retained one L0 bite and passed its independent replay at 0 / 0 mm.

| Manifold whole schedule | Wrong-direction mm | Above-normal unrecorded mm | Six production zero gates | Production exit |
| --- | ---: | ---: | --- | ---: |
| Run 37 flag-off | 0 | 0.339329420 | 0 / 0 / 0 / 0 / 0 / 0 | 101 |
| Run 37 flag-on | 0 | 0.339329420 | 0 / 0 / 0 / 0 / 0 / 0 | 101 |

The independent gate passes exactly on all 12 floors, with one accepted bite on L0 and one on L7. Camcheck exit 101 is the existing non-cutting gate. Flag-on uses 900.451 s against 844.841 s for the kernel. The flag remains opt-in.

## Manifold bridge strokes on B+A stock

The measurement uses the Run 33c fixed masks and exact frozen kernel stroke ranges. The masks match the live cells of the archived `09d1fdeb` B+A Manifold L2 path, with 1,593 and 1,275 R/64 cells. The replay seeds the chronological stock from emitted B+A L0–L2 sweeps and tests the two patches at the actual L2 floor end pose before retract. It checks geometry, ordinary load and climb against chronological columns and the section replay. Each body is scored even if access fails, stamping that body's prior chords in a disposable copy. No candidate passes stay-down access, so the shared B+A stock stays identical through the ordered replay.

| Bridge | Fixed area (mm²) | Strokes / chords | Body passes both certs | Chronological load / climb refusals | Section load / climb refusals | Centre / protected refusals | Stay-down passes | Axial possible | Body and lift both pass on frozen stock |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 14.001 | 27 / 99 | 7 | 20 / 4 | 19 / 4 | 0 / 0 | 0 | 6 | 2 |
| 2 | 11.206 | 26 / 94 | 8 | 18 / 1 | 18 / 2 | 0 / 0 | 0 | 8 | 3 |

Counts overlap. Both gauges apply the normal 50.130295599° ceiling. A body-plus-lift pass is an independent feasibility result on the frozen stock, with no composed lifted sequence. The actual B+A source pose is (50.538844, 48.834934) mm. It is centre-legal and clear at nominal section radius, but both inflated arrival gauges block the first stay-down leg. This also refuses the 0.175 mm route to the first bridge 2 start. The ordinary connector chooses a lift wherever exact axial descent passes. Example body refusals are bridge 1 chord 7251 at 51.0° chronological load and chord 7368 with 0.5° left-side load. In bridge 2 both gauges measure 51.5° at chord 5570 and the chronological gauge sees 2.0° left on chord 5688.

| Start geometry | Bridge 1 | Bridge 2 |
| --- | ---: | ---: |
| Centres more than one R/64 cell inside B+A cleared region | 27/27 | 26/26 |
| Nominal discs clear / within one cell / already engaged beyond one cell | 5 / 3 / 19 | 4 / 6 / 16 |
| Exact matches to committed bordering-pass vertices | 0 / 27 | 0 / 26 |
| Nearest bordering vertex p50 / p95 (mm) | 0.399 / 1.095 | 0.291 / 0.909 |
| Nearest point along the bordering B+A cut segments, p50 (mm) | 0.393 | 0.267 |
| First chord acute angle to nearby B+A tangent, p50 | 20.2° | 52.5° |
| First chord acute angle to legal boundary tangent, p50 | 30.1° | 45.3° |
| Residual to the closest sampled 5° heading, p50 | 1.07° | 0.81° |
| Kernel strokes shorter than the current R/2 minimum | 24/27 | 25/26 |

The kernel uses free off-path start centres in XY that B+A has cleared. Most start with the cutter already touching live stock. The corresponding first headings are usually oblique to the local pass or boundary. The angular grid covers those headings to within 2.5°. The missing combination is the heading at an off-path pose. The search starts at committed bordering vertices or vertices on its own accepted bites, and adding more vertices along the existing edges would still leave the measured lateral gaps. These are reconstructed eligible stations, while the work limit can stop the search before it probes all of them.

**Drop condition met.** Neither bridge has a frozen stroke that passes the full stay-down certificate on B+A stock. The 1 mm trial was skipped. This is a difference between the frozen kernel's own stock and the B+A stock at the tested start pose. No bridge planner code changed.

### Stroke-by-stroke bridge results

An unmarked body column passes that stock gauge. `Load` and `Climb` may both apply. Every row also fails the stay-down approach. The final column gives the independent alternative from an axial lift.

| Bridge | Frozen source chords | Length (mm) | Chronological body | Section body | Axial lift |
| --- | --- | ---: | --- | --- | --- |
| 1 | 7245–7247 | 0.777 | — | — | yes |
| 1 | 7249–7251 | 0.777 | Load | — | no |
| 1 | 7253–7255 | 0.755 | — | — | yes |
| 1 | 7257–7260 | 1.060 | — | — | no |
| 1 | 7262 | 0.436 | — | — | no |
| 1 | 7287–7295 | 5.282 | Load | Load | yes |
| 1 | 7297–7298 | 0.524 | — | — | no |
| 1 | 7300–7305 | 1.933 | Load | Load | no |
| 1 | 7307–7309 | 0.807 | — | — | no |
| 1 | 7311–7312 | 0.524 | Load | Load | no |
| 1 | 7314–7316 | 0.777 | Load | Load | no |
| 1 | 7318–7320 | 0.624 | — | — | no |
| 1 | 7322–7323 | 0.720 | Load | Load | no |
| 1 | 7325–7333 | 3.286 | Load | Load | yes |
| 1 | 7335–7337 | 1.004 | Load | Load | no |
| 1 | 7339–7341 | 0.624 | Load | Load | no |
| 1 | 7343–7345 | 0.929 | Load | Load | no |
| 1 | 7347–7350 | 1.396 | Load | Load | no |
| 1 | 7353–7354 | 0.493 | Load | Load | no |
| 1 | 7356–7361 | 2.116 | Load | Load | yes |
| 1 | 7364–7365 | 0.567 | Load | Load | no |
| 1 | 7367–7370 | 1.213 | Load / Climb | Load / Climb | no |
| 1 | 7373–7374 | 0.493 | Load | Load | no |
| 1 | 7379–7387 | 3.687 | Load / Climb | Load / Climb | yes |
| 1 | 7389–7391 | 0.689 | Load | Load | no |
| 1 | 7526–7527 | 0.185 | Load / Climb | Load / Climb | no |
| 1 | 7529–7531 | 0.286 | Load / Climb | Load / Climb | no |
| 2 | 5544–5545 | 0.633 | — | — | yes |
| 2 | 5551–5554 | 0.842 | — | — | yes |
| 2 | 5556–5557 | 0.284 | — | — | no |
| 2 | 5568–5570 | 0.960 | Load | Load | yes |
| 2 | 5572–5573 | 0.567 | — | — | no |
| 2 | 5575–5578 | 0.842 | — | — | yes |
| 2 | 5580–5583 | 0.886 | Load | Load | no |
| 2 | 5585–5586 | 0.567 | — | — | no |
| 2 | 5604–5613 | 5.959 | Load | Load | yes |
| 2 | 5616–5619 | 0.842 | Load | Load | no |
| 2 | 5622–5623 | 0.524 | — | — | no |
| 2 | 5625–5628 | 0.886 | Load | Load | yes |
| 2 | 5631–5633 | 0.777 | Load | Load | no |
| 2 | 5635–5637 | 0.689 | — | — | no |
| 2 | 5639–5644 | 1.868 | Load | Load | yes |
| 2 | 5647–5649 | 0.764 | Load | Load | no |
| 2 | 5651–5653 | 0.668 | Load | Load | no |
| 2 | 5655–5658 | 0.908 | Load | Load | no |
| 2 | 5661–5663 | 0.689 | Load | Load | no |
| 2 | 5665–5667 | 0.807 | Load | Load | no |
| 2 | 5669–5675 | 2.806 | Load | Load / Climb | yes |
| 2 | 5678–5681 | 0.842 | Load | Load | no |
| 2 | 5684–5685 | 0.633 | Load | Load | no |
| 2 | 5687–5689 | 0.929 | Load / Climb | Load / Climb | no |
| 2 | 5691–5694 | 0.908 | Load | Load | no |
| 2 | 5696–5698 | 0.602 | Load | Load | no |

The raw stroke certificate is in `/private/tmp/s5-run37/bridges-cert/exact-strokes.json`. The two archived inputs were matched by source range rather than by a nearby cut or a newly seeded kernel pass.

On the frozen kernel’s own stock, strokes below the current 3 mm minimum first remove 9.633 mm² in bridge 1 and 10.178 mm² in bridge 2. These areas describe the frozen kernel passes and their observed long-stroke coverage.

## Changes and validation

- Posting repair only. `plan/wavefront/arrival.rs` at lines 355–433 verifies wall-air reclassification and at lines 581–608 checks declared entry-coil air against chronological stock. `plan/wavefront/entry_seed.rs` at lines 130–135 adds the single precommit call. The isolated patch is `/private/tmp/s5-run37/posting/repair.patch`.
- Bite transaction. `arrival.rs` at line 147 starts the intrinsic trial. `bites.rs` at lines 118–125 selects it only after ordinary scouting and at lines 926–929 stamps the kept bite paths into the replay. `plan/motion.rs` has two changes at lines 1818 and 1845. `wavefront/mod.rs` drops one unused export.
- Coupon runner. `run16.py` at line 315 invokes the strict default 64-case posting matrix. `tests/post_coverage/audit.py` checks for a nonempty exact match and its README records the command.
- The workspace release build and focused wavefront checks passed. The pinned production camcheck SHA-256 is `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`. Production sources, inputs and post files match `4605c8c2`.
- No fixture name, dimension, coordinate or numeric level/depth selector entered added planner or evaluator source lines. The diff whitespace check passed. `S5_BITES` remains opt-in and the splitter stays disabled.
