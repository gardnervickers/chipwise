# S6 day 2 · Mold and Manifold

The Mold plot shows the boss/block funnel and the separate bay. The Manifold plots show the lobes around the island, with the racetrack entry visible on L2. Yellow denotes remaining section stock and purple marks the helical orbits. The scale shows lateral engagement relative to the 45.6° aim. [Mold L11](mold-l11.svg) · [Manifold L2](manifold-l2.svg) · [Manifold L5](manifold-l5.svg)

## Geometry and entry

For fixed-axis flat cutters, the planner classifies connected centre-domain components by whether the cutter can arrive from planar air. In an enclosed component it searches for the maximum distance to the legal centre-domain boundary, including holes. Each search cell is bounded by its centre distance plus its half diagonal. The search stops within the 0.008 mm polygon tolerance. The counterclockwise tool-centre orbit is limited to half the cutter radius, with room for polygon approximation, and uses the production 3° ramp angle. The bridge chooses the entry start height from incoming chronological stock and stamps an explicit floor lap before linking lateral passes.

Outward offsets start at the swept footprint of the floor lap. A band is split into climb stretches at overloaded turns and approached tangentially from the cleared side. The planner tries a smaller advance when a band pinches. When the ordinary wall rail still exceeds the engagement cap, the same sweep-based offsets advance from the cleared shoulders. Cutter feed stays constant on lateral cuts. Each pass retains sample coordinates, contact angle and radial depth. Gap records identify stock outside cutter reach, centre domains where no legal helix fits, and reachable pocket stock left when the bounded front stalls. The S5 motion-time chooser selects links for the lateral passes.

The section model is planar and the engagement measurements are angular samples. The posted verifier checks decoded axial motion, contact direction and swept stock. The existing S5 pin also requires each kernel ramp endpoint to recur within 0.001 mm in X, Y and Z, and each level to stay within the kernel entry count and time. Mold L11 illustrates the conflict with new entry geometry. The largest legal bay circle is centred at roughly (87.000, 20.000) mm with a 0.725 mm orbit. The recorded kernel ramp lands at (79.939, 19.939) mm, over 7 mm from the centre. A phase change of the new circle cannot place the end there.

The offsets use the day 1 pure-Rust Clipper backend and circular leads. The new work uses a circular helical descent and swept-area offsets, with circular lead geometry from the legal centre region. See the patent references and dependency notes in the [day 1 report](../day1/report.md#geometry).

## Whole-sample measurements

Exact-stop values are from decoded production motion. Non-cutting is fed links plus rapids, with axial entry shown separately. Blended time, reachable residue, slivers, cleanup, short passes, lifts and positive-contact engagement are from the S5 evaluator. A short removing pass removes raster stock and is shorter than three cutter diameters. Kernel planning time comes from the archived one-thread section dump, tracker planning time is the archived minimum, and flow planning time is the sum of per-level geometry calls. [22L10 measurements](../../s5/iter4/run22L10/whole.md)

## Mold

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 920.406 | 1,045.402 | 1,167.596 |
| Exact-stop non-cutting, s | 537.110 | 237.201 | 256.616 |
| Blended cutting, s | 380.092 | 388.425 | 414.645 |
| Blended non-cutting, s | 492.492 | 221.346 | 244.753 |
| Reachable residue, mm² | 350.271 | 904.342 | 680.273 |
| Slivers | 199 | 336 | 142 |
| Cleanup passes | 225 | 21 | 95 |
| Removing passes under 3 diameters | 1,737 | 194 | 710 |
| Lifts | 377 | 126 | 202 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 50.0 | 31.5 / 46.0 / 54.5 | 39.5 / 48.0 / 61.0 |
| Plan wall time, s | 21.684 | 187.678 | 55.960 |
| Exact-stop axial entry, s | 255.089 | 82.145 | 142.075 |

The bridge posted 29,950 of 29,950 exported cut chords. Wrong-direction cutting, engaged fed links, rapid stock contacts, entry violations, omitted cuts and omitted entries were zero. The chooser accepted 648 fed stay-down connections. Linking took 13.471 s. The run records 15 helices, 45 out-of-reach polygons, nine pocket-front residues and one centre domain without a legal helix.

At L11 the evaluator drops reachable residue from the kernel's 170.886 mm² to 25.313 mm². The conservative direction check leaves stock at the closest boss/block join. The dense section dump measures 1.885 mm above the nominal 1.25× cap on L11, with a 57.5° peak. The independent replay measures 59.5° at L11 and 61.0° across Mold. Fine-scale leftovers include the narrow L13 and L14 bays. L14 has a 0.050 mm entry orbit and its lateral front stalls. The margin consumes L15's centre domain, which is recorded as a no-helix gap. The original L16 scope has an empty centre domain.

## Manifold

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 1,339.354 | 1,330.964 | 1,248.081 |
| Exact-stop non-cutting, s | 844.841 | 415.429 | 721.147 |
| Blended cutting, s | 522.421 | 501.797 | 433.729 |
| Blended non-cutting, s | 765.271 | 405.314 | 703.851 |
| Reachable residue, mm² | 954.448 | 1,042.453 | 154.477 |
| Slivers | 125 | 528 | 704 |
| Cleanup passes | 461 | 46 | 276 |
| Removing passes under 3 diameters | 4,251 | 462 | 3,235 |
| Lifts | 340 | 143 | 96 |
| Engagement p50 / p95 / max, degrees | 28.5 / 43.5 / 51.0 | 26.5 / 43.5 / 56.5 | 37.0 / 50.0 / 58.5 |
| Plan wall time, s | 14.011 | 1,231.010 | 117.790 |
| Exact-stop axial entry, s | 417.401 | 143.426 | 227.524 |

The bridge posted 38,803 of 38,803 exported cut chords. Wrong-direction cutting, engaged fed links, rapid stock contacts, entry violations, omitted cuts and omitted entries were zero. The chooser accepted 3,283 fed stay-down connections. Linking took 79.562 s. The run records 16 helices, 68 out-of-reach polygons and 15 pocket-front residues. The dense section dump samples no lateral motion above 1.25× the aim. The independent replay measures a 58.5° peak and 2.515 mm above the limit across the operation.

The splitting clears most of the reachable stock near the lobes and island. The resulting short passes and fed transitions raise non-cutting time by 305.718 s relative to the tracker. Lower cutting time and residue come with more slivers and short removing passes.

## Posted acceptance

The frozen camcheck passes on Bracket. Bracket L0 and L3 were rerendered after the shared changes. Its production receipt covers all seven levels and posts 12,908 of 12,908 exported cut chords.

The Mold and Manifold camchecks exit 101 at candidate `5e12676a`. They reject the moved ramp endpoints on both samples. Mold also exceeds the L14 entry budget, and the freeze expects horizontal floor cutting at L14 and a posted scope at L15. Manifold exceeds the L4 entry budget. The motion and coverage counts above are from the same frozen checks.

## Narrow-bay trial

A scratch continuation from the helix used translated circular peels where the centre domain is long and too narrow for a tangent approach to a wider offset. It joined those peels into two continuous passes per bay. At Mold L13 and L14, evaluated reachable residue fell from 173.531 and 171.589 mm² to 2.681 and 2.136 mm². The independent engagement peaks were 53.5° and 44.5°. The whole-sample evaluator measured 339.970 mm² reachable residue and 472.674 s blended cutting. The continuation emitted approximately 62,000 additional cut chords across the two levels. The pinned trial ran for over ten minutes before it was stopped. The trial figures are evaluator results for the linked path.

The trial's translated circles resemble the circular trochoidal motion discussed in the Profit Milling disclosure. Claim applicability remains unresolved. The committed planner reports reachable stock where the bounded front stalls. [US 9,778,649 B2](https://patents.google.com/patent/US9778649B2/en#claims)

## Reproduction and slot handoff

The candidate planner is under `cam/spikes/s6-flow`. Build it in the project shell with `CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 cargo build --release --offline --locked -j 4 --manifest-path cam/spikes/s6-flow/Cargo.toml`. Run it against each sample's frozen section dumps to generate `level-N-passes.json`. Use [the scratch bridge](../../../../spikes/s6-flow/posting/build.py) to build the S5 adapter and link with `S5_LINK_CHOICE=1 s5 link-flow DUMPS RAW AFTER`. Evaluate with `S5_SLIVER_GATES=1 /tmp/s5-run22L10/s5-final compare DUMPS AFTER --levels 11` for Mold or `--levels 2,5` for Manifold.

Run `s5_after_camcheck --ignored --nocapture --test-threads=4` with `S5_SAMPLE`, `S5_AFTER_DIR` and `S5_AFTER_CAMCHECK` set using the [run 49 production pin](../../s5/iter4/run49-verify/report.md). The executable is `/tmp/s5-run49v/receipts/production/release/deps/chipwise_cam`. Day 2 receipts are under `/tmp/s6-flow-day2/v10`, including Bracket L0/L3 rerenders, raw flow, linked paths, pin verdicts and evaluator JSON. The production pin uses one Rayon thread.

The slot copy can retain `LevelPlanner::plan(&Level, &ClearedColumns) -> Result<Planned, String>` and `Planned::from_path(points, pass_tags, lead_tags)`. Copy the revised polygon module and `pocket.rs`. Its `Plan` includes ordered `entries` keyed by `before_pass`. The slot assembly needs to interleave those orbits with planar passes and expand each orbit using its incoming chronological stock, the resolved level depth and the existing entry feed. The explicit floor lap contributes its linear footprint before lateral linking. The slot can carry `gaps` into diagnostics. [Scratch linker implementation](../../../../spikes/s6-flow/posting/s5_link.rs)
