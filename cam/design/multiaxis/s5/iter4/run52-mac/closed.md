# S5 run 52 — Bracket adapter

The live spike replay covers all seven Bracket levels and passes pinned production camcheck. The native adapter emits 110 ordered `Pass::Poses` blocks. The production app chain stops at the first within-level transfer because the linker is still checking the incoming analytic blank after accepting the first block. A scratch test seeded rolling dexel stock and used the existing local-stock check. It cleared that landing and reached a second blocker when the linker checked an explicit fed link in the third block. The native chain has no complete toolpath or NC to gate yet.

## Aim and frozen comparison

The adapter passes the resolved Bracket setting directly as the aim, **45.572996°**. The ordinary ceiling is **50.130296°**. The existing finishing rule allows **56.966245°** only on recorded stretches that account for less than 1% of cut length. Run 51 had divided the resolved angle by 1.25, producing a **36.458397°** aim. Run 50's wiring note now describes the same convention in the operation settings, adapter boundary and posted checks.

The raw live inputs match the frozen section boundary, removable polygons, legal centre domain, protected shadow, wall offset, approach stock, edge records, top and floor, radius, stepover and aim on all seven levels. The cut and entry feeds are 4,999.995 and 714.142 mm/min, respectively. The frame is one part translation of (−62, −42, 26) mm. For Bracket the live incoming enclosure and the frozen blank are both a solid box in chart coordinates, from (0, 0, −27) to (124, 84, 0) mm.

| Level | Chart floor, mm | Frozen-input spike cut chords | Live spike cut chords | Shared directed chords | Share of frozen / live |
|---|---:|---:|---:|---:|---:|
| L0 | −4.2 | 9,504 | 9,338 | 939 | 9.88% / 10.06% |
| L1 | −8.4 | 9,859 | 8,702 | 920 | 9.33% / 10.57% |
| L2 | −10.8 | 4,617 | 9,557 | 333 | 7.21% / 3.48% |
| L3 | −12.6 | 2,776 | 2,681 | 674 | 24.28% / 25.14% |
| L4 | −16.8 | 2,869 | 2,869 | 863 | 30.08% / 30.08% |
| L5 | −17.8 | 2,933 | 3,074 | 704 | 24.00% / 22.90% |
| L6 | −19.8 | 1,358 | 1,357 | 752 | 55.38% / 55.42% |

The comparator uses exact chart endpoints and move kind in a directed multiset, so it ignores ordering while retaining multiplicity. It compares the two spike outputs. The frozen-input run supplies the kernel's `before_path`, including an L0 material-entry chord and the start-pose information. The live run supplies geometry and stock and has no `before_path`. The first raw inputs already differ at L0, and the resulting swept stock feeds each subsequent level. L2 and L5 also admit exterior removable stock after a live access proof. The native preset only proposes floor-fed and routed alternatives, while the frozen link-choice comparator also considers lifts. Matching static geometry and aim therefore establishes only part of input identity. The full-input control, the default CLI on the same frozen Bracket inputs, remained byte-identical on all seven level artifacts after stripping elapsed-time fields, with and without the native feature compiled.

[Input and output comparison](/private/tmp/s5-run52/diff.json) · [Default CLI hashes](/private/tmp/s5-run52/default-feature-parity.json)

## Blocker A — native lifts

The native preset offers direct fed-air and routed stay-down. In the spike replay, a certified lift can still establish a removable-motion boundary and serve as an audit witness. In the native mapping its withdrawal, elevated leg and noncutting descent become a pass break. The receiving block keeps its original floor poses, actual cutting entries and floor links. The native linker plans the transfer, including the re-entry. Native initial entry and six inter-level connections are separate from the within-level lifts below.

| Level | In-level lifts handed off | Accepted | Refused | Unreached | Chain result |
|---|---:|---:|---:|---:|---|
| L0 | 26 | 0 | 1 | 25 | `NoAdmissibleEntry` at the first transfer, to pass 1 |
| L1 | 27 | 0 | 0 | 27 | Stopped on L0 |
| L2 | 26 | 0 | 0 | 26 | Stopped on L0 |
| L3 | 8 | 0 | 0 | 8 | Stopped on L0 |
| L4 | 9 | 0 | 0 | 9 | Stopped on L0 |
| L5 | 7 | 0 | 0 | 7 | Stopped on L0 |
| L6 | 0 | 0 | 0 | 0 | No within-level lift |
| **Total** | **103** | **0** | **1** | **102** | Initial approach to pass 0 succeeded |

### Exact refusal and stock views

`links.rs::State::connect` tries the short native connection, then tests `entry.rs::air` before building an axial approach. The historical lift spans 138.345 mm laterally, beyond the native 2 mm direct-link and 15 mm stay-down defaults. It has zero configured stock margin. `check.rs::station_air` fails the enclosing-bound shortcut and then the stationary full-assembly stock sweep. Descent is therefore never attempted. Independently sweeping the candidate descent against that same blank also fails at its endpoint.

The roughing spec uses `Chain::Custom(plan_roughing)` with the default `seeds_rolling_stock = false`. In `crates/chipwise-cam/src/engine.rs::OperationChain::with_input` this passes `env.stock` (analytic) for the first roughing operation despite the adapter requesting rolling linking. In `crates/chipwise-camcore/src/link/mod.rs::StandardLinker::link_once`, the accepted prefix cannot commit into that stock. Its `StockError::AnalyticCommit` branch disables simulation with no successor snapshot, so the landing checks reuse the blank. No material is removed from the native stock view by the accepted prefix.

| L0 pass-1 probe | Historical Run 51 | Run 52 live |
|---|---:|---:|
| Chart landing XYZ, mm | (−2.501452, 88.504453, −4.2) | (2.266747, 89.939697, −4.2) |
| Source pose index / first block chords | 2,942 / 2,938 | 1,774 / 1,769 |
| Actual native assembly-to-blank minimum margin | −0.847588 mm | −0.060303 mm |
| Native blank occupied samples in disc, at floor and at each of 6 heights above | 17 / 3,209 | 1 / 3,209 |
| Native sampled area per slice, pitch R/32 | 0.597656 mm² | 0.035156 mm² |
| Spike column samples occupied 0.001 mm above floor | 0 / 3,209 | 0 / 3,209 |
| Spike continuous axial / posted axial | Clear / clear | Clear / clear |
| Scratch committed dexel occupancy at all 7 slices | 0 / 3,209 | 0 / 3,209 |
| Scratch dexel distance-scene margin after first block | −0.541318 mm | −0.060303 mm |
| Scratch dexel local assembly station / descent | Clear / clear | Clear / clear |

The six above-floor offsets were 0.001, 0.01, 0.05, 0.25, 1 and 4.1 mm. The spike's padded point query reports 17 historical and one live floor-plane points occupied at exactly Z = −4.2. Its continuous interval and posted axial predicates both certify arrival after the accepted prefix. The floor-plane raster result is why this diagnosis uses the continuous certificate and the chronological comparison in addition to disc samples. The native distance-scene stock model has a separate disagreement after dexel replay. Committing the prefix at the production 0.141421 mm pitch clears every sampled point and passes the native mesh-free assembly certificate, but its reconstructed distance surface still fails the stationary and descent sweeps at both probes. In the historical probe the reconstructed hit has part Z = 22.361328 mm, visibly above the tool floor at part Z = 21.8 mm. Merely seeding the dexel stock and keeping the boundary-distance check still refuses the first within-level transfer.

### Production change spec

1. In `crates/chipwise-cam/src/engine.rs::OperationChain::with_input` and the strategy wiring in `engine/spec.rs`, request the existing `initial_query_view` for the experimental roughing strategy when it requests `StockLinking::Rolling`, including when it runs first in a job. Keep the accepted incoming `StockView` for later operations. Never proceed with an analytic-only view where an explicitly prepared transfer relies on committed stock. Make the analytic-commit failure visible for that mode in `camcore/src/link/mod.rs::StandardLinker::link_once`.
2. Use the existing local-stock assembly test for the ordered rolling strategy. In `camcore/src/link/check.rs`, this exercises `station_air` and `approach_stock_clear` against the committed prefix with the same zero stock margin. The pre-existing fixed-scene, assembly, avoidance and rapid checks still apply. Scratch ran all native Bracket blocks with seeded rolling local stock. It admitted the L0 pass-1 landing and reached pass 2, then failed `check.rs::explicit_links_clear` in that block.
3. Extend the endpoint proof in `camcore/src/link/cleared_plane.rs::ClearedPlane::contains`. Keep the exact cached cut-station case. Also allow an off-stock endpoint when its full cut disc is certified exterior to the incoming stock, allowing exact tangency, then keep proving the intervening strip with earlier same-plane cuts or empty space. Keep the independent assembly, fixture, protected and posted checks. The first failing link is L0 source chord **1954**, pass 2 sample 89, chart **(7.710898, −4.157637) → (6, −6)** at Z −4.2. The start is an earlier cut station of that block. The end is outside the blank with a tangent disc and is absent from the cut-station set. The current `contains` rejects it before looking at the strip. The incoming dexel snapshot alone also fails. A continuous whole-blank replay bounds the link's remaining area at **8.586–8.641 mm²** using only the earlier blocks, and **0 mm²** using only the current block's 88 earlier cuts and the blank exterior. The decoded spike chord at NC line 1961 also passes the strict stock check. If another chord needs the union of previous blocks' stock and current-block cuts, carry a versioned chronological overlay in `check.rs::explicit_links_clear`. No subsequent or trimmed-away cut can contribute to clearance.
4. Regress the historical L0 target and the prepared L0 prefix. Start with an untouched blank and require rejection, then commit the first block and require a removal-free local re-entry. For the embedded link test a tangent exterior endpoint and prove the whole strip. Move the endpoint inside live stock or delete an enabling cut and require refusal. Include holder, fixture and rapid negatives. Require native source-to-path coverage, and preserve decoded endpoint and cut order.

The scratch seeded-rolling prefix directly linked the first two native blocks. The adapter now recognizes exact monotone collinear consolidation by the native canonicalizer, so all **1,857** source chords in that prefix are covered. The original exact one-to-one matcher reported 61 false omissions starting at pass 1 chord 28, where the canonicalizer combined a long straight segment. The new matcher also rejects a jog and checks kind, feed and axis. This is canonical prefix evidence only.

[Actual native outcome](/private/tmp/s5-run52/live/outcome.json) · [Historical stock witness](/private/tmp/s5-run52/witness-v2-51/stock-witness.json) · [Live stock witness](/private/tmp/s5-run52/witness-v2-52/stock-witness.json) · [Seeded rolling local-stock refusal](/private/tmp/s5-run52/witness-v3-rolling-local/rolling-error.json) · [First explicit chord](/private/tmp/s5-run52/witness-v5-coverage/explicit-link-prefixes.json) · [Chord stock replay](/private/tmp/s5-run52/link-1954.log) · [Native prefix coverage](/private/tmp/s5-run52/witness-v5-coverage/accepted-two-blocks-coverage.json)

## Blocker B — supplemental floor access

The old stations were rechecked against the new incoming chronological stock before planning each floor. Both still fail access at the new floor. Instead, the adapter probes outward from live open edges, roughly one cutter-radius station pitch and at a stand-off of R + R/120. A station must be in the legal centre domain and pass `ClearedColumns::clear_arrival` to the floor. This qualifies the exterior removable mask for planning. It supplies no stock removal credit. The actual cut path selects another certified exterior station on each level and only then starts cutting the shelf.

| Level | Historical station XY | Before new level | Geometry-derived open witness | First actual floor start XY | Old station after cuts | Cut / omitted cut / omitted entry |
|---|---|---|---|---|---|---:|
| L2, −10.8 | (96.815728, 88.035329) | Blocked; column clear only to −8.4 | (2.952372, −6.050000), clear | (130.243156, 46.332762), clear at posted radius | Clear to −10.8 | 9,557 / 0 / 0 |
| L5, −17.8 | (122.493019, 85.153540) | Blocked; column clear only to −16.8 | (2.952372, −6.050000), clear | (130.327364, 47.675570), clear at posted radius | Clear to −17.8 | 3,074 / 0 / 0 |

The supplemental floors removed 3,184.6875 and 1,548.1250 mm² respectively in the pinned posted replay at its 0.25 mm audit pitch. Both emitted descents pass the posted stock check. The scratch chronological probe used the actual preceding cut and entry chords. It did not stamp clearance moves.

[Supplemental access probe](/private/tmp/s5-run52/witness-v2-52/floor-witnesses.json) · [Live schedule](/private/tmp/s5-run52/live/schedule.json)

## Gates and timing

| Bracket check | Live spike replay | Actual native app chain |
|---|---|---|
| Engaged fed links | 0 moves / 0 mm | No posted path |
| Wrong-direction cutting | 0 mm | No posted path |
| Rapid stock collisions | 0 | No posted path |
| Entry violations | 0 | No posted path |
| Omitted planned cuts | 0 on all 7 levels, 37,578 decoded | No posted path |
| Omitted planned entries | 0 on all 7 levels | No posted path |
| Pinned production camcheck | **Exit 0**, SHA-256 `c99bad6e…6acc3` | Blocked at native L0 pass 1 |
| Strict posted floor-fed geometry | 80/80 selected chooser legs mapped, zero stock witnesses, zero beyond the shared 0.0001 mm centre/protected tolerance | No posted path |
| Focused native mapping and coverage tests | 2 passed | Cover floor-fed endpoint/feed retention, one pass break, geometric coalescence and an omitted jog |
| Default CLI parity | 7/7 timed-field-stripped Bracket outputs identical in both feature builds | Existing CLI untouched |

The exact-decimal audit mapped the 80 selected floor-fed legs through the timed trace. Its 12 contract fields matched the pinned receipt. There were 25 raw centre excursions and one raw protected-radius excursion. The maxima were 0.000045244 and 0.000021607 mm respectively, both below the common tolerance. Peak planned-to-decoded endpoint shift for the selected links was 0.000068234 mm. As in Run 51, the first absolute NC block has no known preceding pose and contributed zero swept-stock credit in the strict audit. Pinned non-cutting time on the spike replay was 145.191 s versus the kernel's 622.617 s. Native transfer timing remains unmeasured.

Run 51 profile: **194.839 of 223.112 s (87.3%)** was spent in `recover_open_lead` on L2 and L5 with blocked approaches (166.382 and 28.457 s). The typed link chooser recorded no choices on those failed floors. Restoring live floor access removed those recovery calls from the timed run. With the same conservative full blank seed, all-level link certification fell to **16.287 s**, with **10.946 s** of planner time and **28.199 s** in the still-refusing native operation. The live approach geometry drove the old cost.

[Pinned camcheck receipt](/private/tmp/s5-run52/live/after-camcheck.json) · [Strict selected legs](/private/tmp/s5-run52/strict/summary.json) · [Focused tests](/private/tmp/s5-run52/focused-coverage.log)

## Files and handoff

- `native/inputs.rs` takes the resolved engagement as aim. `native/floor.rs` and `native.rs` witness and admit live exterior floor stock and record the approach.
- `native/poses.rs` preserves cutting and floor-fed poses and gives lifts to native as block boundaries, with focused regression tests. Its native coverage check also recognizes proven monotone collinear consolidation.
- `plan/link/choice.rs` exposes the existing policy within `plan`. `plan/link/choice_commit.rs` disables lift alternatives for the typed native preset. The default environment-controlled chooser is unchanged. **No edits to `plan/motion.rs`.**
- `run50-mac/wiring.md` updates the resolved engagement terminology, finishing allowance and posted acceptance criteria.
- Production sources were read-only. Scratch probes used public production interfaces against the current Bracket fixture. The spike diff has no fixture literals or level/coordinate selectors. `git diff --check` passes.

Box handoff: make the rolling-stock and embedded fed-link chronology changes above, then run the complete native Bracket job through lowering, posting, pinned camcheck, strict decoded geometry and full source-to-NC provenance. Publish the native lift outcomes per level. Once Bracket passes, test Mold, Manifold and the 64 coupon variants across the experimental and default paths, including chronology after any native trim or resolver change. Compare default bytes, the six zero gates and residue. Run the integration and plan-time matrix on the box.
