# S5 run 17a — closed-pocket start

Both pockets now leave less than 0.5% reachable stock in the base and all four transforms. All ten planar replays pass engagement, climb direction, at-depth contact, loaded-crossing, reach and protected-geometry checks. The run remains incomplete under the run 16 gates. The reversal counter flags the entry coils, the rectangle still produces short runs, and its rotated twin leaves refused sections of the exact wall. The 2× round twin has one extra wall tag. The rectangle twins also differ in pass families or lateral length.

## Why the old start stopped

I instrumented clean merged HEAD `9fd5ea3c` before changing the planner. In the round base, the source centre orbit was **1.200 mm** and its last chord pointed **5°** outside the ideal climb tangent. The first fitted loop was **1.341 mm** in radius. Its cut continued from the helix, even though none of its sampled stations passed the **6.050 mm** arrival-disc check. The next potential trimmed **3.75 mm** from the lap, leaving zero arrival candidates on the surviving interval. Increasing the potential restored the full loop and failed the normal engagement ceiling. Reducing it lost **4.21 mm** to trimming and still had no start. The eventual witness at **(36.5384, 13.0404) mm** was on the exact wall, **10.973 mm** from the entry centre and about **9.63 mm** beyond the first lap. The full wall interval had zero candidates. The failure was a combination of trimming, excess engagement on the wider retry, and absence of a certified arrival. Both source and requested climb winding were counterclockwise.

On the rectangle base, merged HEAD also completed the 1.341 mm fitted first loop and advanced a second span with **3.18 mm** trimmed. At the next potential, the requested full loop ranged from **1.508 to 1.827 mm** from the seed, compared with **1.495 mm** at the current station. Its interval had zero arrival candidates. The 16 report used the earlier control where the rectangle stopped after the first short lap.

## Construction

The launch uses the actual floor exit and orbit. A counterclockwise exit starts at the climb tangent. A clockwise exit rolls inward through a tangent semicircle to a smaller orbit. The outward blend then reaches the first climb front with the target tangent. The blend, turn and subsequent path use the existing live-stock chord certificate. A full harmonic lap can also try the entry construction after the ordinary splice fails.

The convex-band recovery runs when the ordinary path leaves at least one cutter-disc area of reachable stock in a convex pocket without holes. It restarts from the saved entry pose and stock. The planner grows the circular front by a curvature-aware radial width while room remains. It then interpolates between the entry disc and the inset polygon with rounded corners. Each accepted band uses the same climb direction, legal-centre and engagement checks. A lap earns the spiral tag when the existing half-aim load measure covers at least 90% of its length, with the initial launch tagged as part of the spiral. The final bands progressively bring the corner radius down and try the exact vector wall at the terminal planning inset of 0.27 fine-raster cells. Refused spans go through the existing checked wall attempts and residue reporting. No planar case used a finishing stretch above 110% of aim.

## Coupon and twin results

Remainder and lateral cut use nominal-scale units. The 2× areas are divided by four and lengths by two. Posted omissions are unavailable for planar coupons. The twin comparison uses run 16's identical emitted-family histogram, ±3% lateral cut length and ±3% residue with a 1 mm² floor.

| Coupon | View | Reachable stock left, 16 → 17a (mm²) | Cut (mm) | P95/max (°) | Reversals | Tiny runs | Wall | Twin comparison | Plan (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | ---: |
| c | [base](c-round-pocket/base.png) | 740.092 → 2.531 | 705.3 | 43.0/49.0 | 2 → 17 | 1 → 0 | Full | — | 68.6 |
| c | [rotate](c-round-pocket/rotate.png) | 740.145 → 2.742 | 705.3 | 43.0/49.0 | 2 → 17 | 1 → 0 | Full | Match | 53.0 |
| c | [shift](c-round-pocket/shift.png) | 740.092 → 2.531 | 705.3 | 43.0/49.0 | 2 → 17 | 1 → 0 | Full | Match | 50.6 |
| c | [mirror](c-round-pocket/mirror.png) | 739.960 → 2.531 | 705.3 | 43.0/49.0 | 2 → 17 | 1 → 0 | Full | Match | 51.5 |
| c | [double](c-round-pocket/double.png) | 740.092 → 2.531 | 704.0 | 43.0/49.0 | 2 → 17 | 1 → 0 | Full | families | 68.9 |
| d | [base](d-off-centre-rectangle/base.png) | 1143.272 → 0.984 | 5342.8 | 36.0/49.0 | 2 → 87 | 1 → 56 | Full | — | 262.8 |
| d | [rotate](d-off-centre-rectangle/rotate.png) | 717.188 → 5.142 | 7051.1 | 34.0/49.5 | 31 → 76 | 0 → 2 | Partial | families, cut +32.0%, residue +4.16 | 486.6 |
| d | [shift](d-off-centre-rectangle/shift.png) | 1143.272 → 0.984 | 5347.9 | 36.0/49.0 | 2 → 87 | 1 → 61 | Full | families | 265.5 |
| d | [mirror](d-off-centre-rectangle/mirror.png) | 1139.309 → 0.984 | 5343.0 | 36.0/49.0 | 4 → 82 | 1 → 60 | Full | families | 259.2 |
| d | [double](d-off-centre-rectangle/double.png) | 1143.272 → 0.984 | 4472.4 | 37.0/49.0 | 2 → 101 | 1 → 69 | Full | families, cut -16.3% | 261.9 |

The visual review passes c. Its first lap opens directly into nested wraps and the terminal pass follows the wall. For d, the picture shows progression to all sides, with many shallow bands and short corner movements. The rotated d case records a left-engagement refusal on the exact wall even after the independent wall attempts. The reachable remainder is below the **6.565 mm²** allowance for that twin.

The fixed reversal evaluator compares tangents over two cutter radii. At the nominal radius that window is **12 mm**. A smooth circular cut below **4.646 mm** radius can accumulate **148°** of turning inside that window. The 1.2 mm source orbit requires the launch to turn within that range. I left the evaluator and its thresholds in place.

## Independently reversed helices

The normal mirror fixture restores entry winding. For this check I reflected only the helix coordinates across a line through its centre, preserving the surrounding pocket and the ramp depths. Both replays ended with a full vector-wall pass and no wrong-direction travel, fed-link contact or loaded crossings.

| Coupon | View | Reachable stock left (mm²) | Cut (mm) | Non-climb mm / contact chords / loaded crossings | Wall |
| --- | --- | ---: | ---: | --- | --- |
| c | [clockwise](c-round-pocket/clockwise.png) | 2.531 | 735.6 | 0.000 / 0 / 0 | Full |
| d | [clockwise](d-off-centre-rectangle/clockwise.png) | 0.984 | 5354.3 | 0.000 / 0 / 0 | Full |

[Machine-readable coupon measurements](measurements.json)

## Posted real-sample replay

The recovery dispatch preserves the serialized path, pass and link tags, inter-level transfers and gaps on all 37 levels of the clean merged HEAD schedules. The focused STEP-to-post replay was rebuilt offline from the pinned sources. The timing columns are single-threaded sums of level plan times. The non-cutting comparison uses the posted harness's fed-link plus rapid time.

| Sample | Fed-link contacts | Wrong direction | Rapid collisions | Omitted cut / entry chords | Non-cutting / kernel (s) | HEAD → 17a plan / budget (s) | Replay |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Bracket | 0 | 0 | 0 | 0 / 0 | 95.788 / 622.617 | 2.404 → 2.408 / 3 | [Pass](bracket-posted-replay.json) |
| Manifold | 0 | 0 | 0 | 3 / 0 | 608.936 / 844.841 | 5.770 → 5.807 / 3 | [Fail](manifold-posted-replay.json) |
| Mold | 0 | 0 | 0 | 0 / 0 | 95.940 / 542.651 | 2.736 → 2.838 / 5 | [Fail](mold-posted-replay.json) |

Manifold retains the three L2 omissions from merged HEAD (0.718 mm total) and remains over the 3 s limit. Mold still lacks posted cuts and entries at L6 and L12. Its four requested count gates are zero.

## Focused checks and source audit

The focused spike suite reported **51 passed, 1 ignored**. The new test covers complete CW and CCW floor orbits plus inconsistent winding rejection. The run 16 harness generated and replayed both bases and all eight twins serially. All 12 cases, including the two independent CW checks, matched their repeated serialized paths and tags.

The grep included added lines from tracked files and both new modules. The fixture-dimension pattern `114|84|104|74|8.4|16.8` produced zero exact numeric matches. The level and sample-identity patterns had zero matches. The numeric-pair review found the synthetic test centre `[3.0, -2.0]`, the winding cases `[1.0, -1.0]`, and the zero vector initializer `[0.0; 2]`. The planner has no fixture coordinates or level cases. `git diff --check` passed.

The new modules are `plan/harmonic_front/pocket_start.rs` and `plan/harmonic_front/simple_pocket.rs`. Hook edits are in `plan/entry.rs`, `plan/harmonic_front.rs` and `plan/harmonic_front/pocket.rs`.

## Reproduction

From the worktree root, build the spike in the project shell and run the focused run 16 driver against these two fixtures.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
spike=cam/spikes/s5-front
nix develop --offline -c cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"
nix develop --offline -c cargo test -j 8 --offline --release --manifest-path "$spike/Cargo.toml" -- --test-threads=1
PYTHONPATH="$spike" python3 - <<'PY2'
from pathlib import Path
from tempfile import mkdtemp
import run16

run16.OUT = Path(mkdtemp(prefix="s5-run17a-"))
run16.REPORT = run16.OUT / "pictures"
for name in ("c-round-pocket", "d-off-centre-rectangle"):
    source = run16.COUPONS / name
    twins = run16.OUT / "inputs" / name
    run16.spike(["coupons", "twins", source, twins])
    run16.audit((name, 0, "base", source))
    for transform in run16.TWINS:
        run16.audit((name, 0, transform, twins / transform))
print(run16.OUT)
PY2
```
