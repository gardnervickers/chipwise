# S6 day 1 · Bracket

The Bracket candidate at `770b5bda` passes the pinned production camcheck on all seven levels. It posts 12,908 of 12,908 exported cut chords. Wrong-direction cutting, engaged fed links, rapid stock collisions, entry violations, linker-omitted cuts and linker-omitted entries are all zero. [Production pin from run 49](../../s5/iter4/run49-verify/report.md)

[Bracket L0](bracket-l0-final.svg) and [Bracket L3](bracket-l3-final.svg) show engagement relative to the 45.6° aim. Yellow shows all remaining section stock, including the recesses too narrow for the cutter. There are 51 passes on L0 and 14 on L3.

## Bracket comparison

The exact-stop clock comes from decoded production motion. Non-cutting sums fed links and rapids. Entry is counted separately and was zero here. The S5 evaluator supplies blended time, reachable residue, slivers, cleanup, short removing passes, lifts and the length-weighted engagement distribution over positive-contact samples. A short removing pass has positive raster removal and is shorter than three diameters. Baseline plan times are archived minima. Flow geometry time is the sum of the seven calls from this candidate. [22L10 whole-operation report](../../s5/iter4/run22L10/report.md)

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 718.956 | 307.420 | 592.362 |
| Exact-stop non-cutting, s | 622.367 | 135.125 | 98.793 |
| Blended cutting, s | 301.879 | 219.735 | 283.259 |
| Blended non-cutting, s | 526.470 | 112.019 | 79.217 |
| Reachable residue, mm² | 46.195 | 38.153 | 15.557 |
| Slivers | 0 | 7 | 15 |
| Cleanup passes | 150 | 4 | 54 |
| Removing passes under 3 diameters | 1,463 | 49 | 104 |
| Lifts | 424 | 84 | 55 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 49.5 | 43.5 / 47.5 / 56.0 | 42.0 / 47.0 / 56.5 |
| Plan wall time, s | 1.818 | 137.899 | 21.811 |

The previous session's rejected candidate traversed 18.63 m of air in 2,094.78 s of cutting-feed time. Flow now posts 1.142 m of air in 107.91 s. The motion-time linker took 1.315 s. Feed is constant throughout cut passes. Cut time is below the kernel in exact-stop and blended replay and above the tracker. The separate dense flow dump measures a peak of 57.5° with 0.402 mm sampled above the nominal cap. The independent S5 evaluator finds zero distance above the cap and a 56.5° peak. The flow dump reports angles in 2.5° bins.

## Geometry

The spike uses `clipper2-rust = 1.2.0`, the same pure-Rust library pinned by S5. It built offline under Nix. The port uses the Boost Software License 1.0. Integer booleans work on a 0.00001 mm grid and preserve oriented outer and hole rings. Swept discs, round joins and circular leads are polygonal with a nominal 0.008 mm arc sag.

Each level starts from frozen chart sections. The stock model is planar and uses the circular footprint of a flat cutter. An open target that intersects an exterior blank component starts from that physical stock boundary. This lets a supplemental floor start in air even when its removable target is inset from the blank. At each emitted pass the planner subtracts the swept disc from the live polygon. Chronological axial stock, rapid contacts and decoded climb direction are checked on the linked, posted motion. The geometry planner emits plain cut points. The existing S5 chooser decides transfers by motion time and its own stock checks.

Leading-half contact with a small hysteresis band determines which offset stretches remove stock. The planner selects each stretch's direction from its stock side and places tangent leads toward cleared material. For an overloaded rough join it retreats the centre line with a tapered local step reduction and revisits the remaining material from the next swept-stock offset. For tight wall turns, short circular peels with tangent approaches advance from air before the final wall sweep. The final wall sweep can round the tip of a tight turn to control engagement. The last-band look-ahead takes a band of up to 1.25 stepovers whole and splits a wider terminal width evenly when each resulting band is at least R/4. Roughing reserves R/4 along the wall. The look-ahead estimates width across the front, while overloaded turns are prepared locally against the swept stock. The local corner peels overlap sweeps in the recess.

Remaining raster slivers are concentrated at the narrow mouth on L0–L2. The four deeper levels have no evaluator reachable residue or slivers. The evaluator counts five each on L0, L1 and L2. The load-limited rounding leaves a crescent at the recess entrance. The first candidate also left single-cell specks along repeated wall rails. Those disappeared from L3–L6 after reducing the normal rail margin from 0.064 mm to 0.040 mm and moving the wall into the final sweep.

The planner removes near-duplicate chords with a 0.020 mm floor and coalesces almost-collinear samples with a 0.001 mm tolerance before export. The shortest planned cut chord measured 0.0461 mm against the 0.0001 mm post increment. The raw dump retains a separate dense sample trace with leading-arc angle and radial-depth estimates associated with the incoming sample interval. The plotting and engagement data have no effect on feed.

The retained construction uses fixed-radius polygon rounding and clearance-side circular peels selected against the live stock. The ellipse experiment is retained only as pictures at `14035081`. Elliptical trochoidal moves are described in the Profit Milling patent. The current bends come from the cutter radius, and the spike has no pre-machined transition lanes or grouped-offset backfill. [High performance milling](https://patents.google.com/patent/US8295972B2/en), [Profit milling](https://patents.google.com/patent/US9778649B2/en), [Delcam cutting paths](https://patents.google.com/patent/US9489339B2/en)

## Checkpoints

| Commit | Bracket result |
|---|---|
| `fc5418e7` | First offsets and first L0 and L3 pictures |
| `816ccab0` | Repeated walls, 4.409 mm of wrong-direction motion and 871 missing posted cut chords |
| `166710ea` | Contact stretches removed most air and exposed the supplemental floor approach problem |
| `c94c8fcd` | First passing pin. The final recess still overloaded |
| `7f973d1f` | Compacted export cut chords. The pin passed again |
| `802b6167` | Recess slices improved geometric load but their arrivals failed the pin |
| `3c3d0979` | Circular peels and a rounded wall passed the pin and lowered the load peak |
| `770b5bda` | Endpoint-aware load probes and the final resequenced wall pass |

## Prepared-native audit

The Run 58 sparse exact dexel audit, using the prepared-connector chain from runs 57 and 58, exited 0 at one Rayon thread. All **13,311** supplied moves cleared and decoded. It recorded zero contacts, unresolved verdicts, omitted cuts, omitted entries, validation errors, gouge, collisions and rapids through stock. Audit wall time was 20.505 s. [Run 57 audit](../../s5/iter4/run57-verify/report.md), [Run 58 audit](https://github.com/gardnervickers/chipwise/blob/133e3e14/cam/design/multiaxis/s5/iter4/run58-verify/report.md)

| Level | Audited and clear | Columns tested |
|---|---:|---:|
| L0 | 3,118 | 388,354 |
| L1 | 3,094 | 572,627 |
| L2 | 3,124 | 664,690 |
| L3 | 1,054 | 262,248 |
| L4 | 1,096 | 352,740 |
| L5 | 1,090 | 369,851 |
| L6 | 735 | 12,219 |
| **Total** | **13,311** | **2,622,729** |

Native cutting took 592.362 s. Native non-cutting took 103.296 s, including 31.090 s in fed links and 72.206 s in rapids. The prepared chain uses its own clearance transfers. Maximum decoded tip deviation was 0.000070711 mm with zero axis deviation. The native NC SHA-256 is `5fa24e776ae4bf979821b438c7daba8712836396f121e9fc4b3c33a6f39ca368`.

## Reproduction and adapter handoff

The accepted scratch receipts are under `/tmp/s6-flow-d1i2k`. The linked directory contains `after-camcheck.json`, `metrics.json`, the pin log and the decoded path. The prepared-native directory contains its stream, audit, coverage, replay and posted program.

Build the standalone CLI in the project Nix shell with `cargo build --release --offline --locked --manifest-path cam/spikes/s6-flow/Cargo.toml`. Run it with `RAW DUMPS/level-0.json ... DUMPS/level-6.json`. Render L0 and L3 with `cam/spikes/s6-flow/render_engagement.py`. Use the scratch bridge from `cam/spikes/s6-flow/posting/build.py`. The staged build uses S5 adapter `3c1a318a` and the Run 58 patched app at `3433b29e`.

- Link with `S5_LINK_CHOICE=1 s5 link-flow DUMPS RAW AFTER`.
- Evaluate with `S5_SLIVER_GATES=1 /tmp/s5-run22L10/s5-final compare DUMPS AFTER --levels 0,3`.
- Pin Bracket with `S5_SAMPLE=bracket S5_AFTER_DIR=AFTER S5_AFTER_CAMCHECK=AFTER/after-camcheck.json` and run `s5_after_camcheck --ignored --nocapture --test-threads=1` using `/tmp/s5-run49v/receipts/production/release/deps/chipwise_cam`.
- Copy the seven linked receipts into a fresh native output directory and run `s5 post-flow STEP NATIVE` using the Bracket STEP from the scratch app. Replay uses `RAYON_NUM_THREADS=1`.

For the Run 59 slot, add `cam/spikes/s5-front/src/plan/flow.rs` in the headless adapter and export its `PolygonFlow` implementation of `LevelPlanner`. Map the adapter level section to the spike input and seed the motion-time linker from the adapter’s incoming `ClearedColumns`. Return `Planned::from_path(points, pass_tags, lead_tags)` and let the native adapter own the prepared sources and inter-level transfers. The spike already exports the ordered cut geometry and tags through the S5 receipt bridge. The slot to register is `application_registry` in `crates/chipwise-cam-server/src/sessions.rs`. This run exercised Bracket through the scratch bridge. [Run 59 flow planner handoff](https://github.com/gardnervickers/chipwise/blob/9cb546d6/cam/design/multiaxis/s5/run59-mac/slot.md#flow-planner-handoff)
