# S5 run 19e · wall contour cleanup and split laps

The wavefront planner collapses consecutive sub-band vertices on the dumped wall before it builds the chord index, clips the wall or chooses climb direction. It keeps original vertices and bounds each replacement chord by the same declared band, including the vertices already removed along that chord. Independent verification recognizes the cleaned wall edges and applies the existing centre-domain and protected-stock checks to the original section.

When a whole wall lap fails, the finishing search opens it at the refused chord and tries the loaded stretches with separate live-stock certificates. An approach starts in cleared stock and must meet the normal engagement ceiling. The wall body must remove stock. A tangent run-out has priority over a roll-off into cleared stock, followed by a recorded lift. Split runs wait until the ordinary front search is exhausted. Each commit updates live stock before another stretch is tried. The existing minimum removal and iteration limits still bound the search.

## Bracket L0–L6

| Level | Kernel total | Run 19b total | Run 19e total | Pending wedge | Non-wedge kernel / 19e | Same-family crossings | Unexcepted tiny moves |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L0 | 17.262 | 91.195 | 18.879 | 18.879 | 0.000 / 0.000 | 49 → 49 | 42 → 44 |
| L1 | 14.959 | 87.478 | 18.879 | 18.879 | 0.000 / 0.000 | 29 → 29 | 44 → 46 |
| L2 | 13.975 | 22.729 | 20.628 | 20.628 | 0.000 / 0.000 | 18 → 18 | 13 → 15 |
| L3 | 0.000 | 115.796 | 0.000 | 0.000 | 0.000 / 0.000 | 15 → 3 | 29 → 8 |
| L4 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 / 0.000 | 2 → 2 | 4 → 4 |
| L5 | 0.000 | 0.000 | 0.000 | 0.000 | 0.000 / 0.000 | 10 → 10 | 8 → 8 |
| L6 | 0.000 | 147.120 | 0.000 | 0.000 | 0.000 / 0.000 | 52 → 0 | 52 → 0 |

Residue areas are in mm². The L0 east, south and north strips from the diagnosis cleared, removing all 64.318 mm² in B0.1, B0.3 and B0.4. The only remaining patches are inside the L0–L2 pending-wedge footprints. L3–L6 have zero residue. The crossing and tiny-move columns compare run 19b with run 19e. [Per-level measurements](bracket.csv) · [Run 19d diagnosis](../run19d/diagnosis.md)

Production camcheck passed all seven levels with zero wrong-direction length, fed-link stock contact, entry violations, rapid collisions, omitted entries and omitted cuts. Independent replay found zero illegal-centre and protected-overlap chords and one uncleared travel chord on each of L0, L1 and L2. Posted cutting time was 1,137.470 s versus 1,124.119 s in run 19b. The posted cycle was 1,230.858 s versus 1,239.950 s.

## Wavefront coupons

| Coupon | Run 19b passing | Run 19e passing | Run 19e residue range (mm²) | Regressions |
| --- | ---: | ---: | ---: | --- |
| a-straight-band | 8/8 | 8/8 | 0.000–0.000 | None |
| b-convex-band | 7/8 | 7/8 | 0.000–0.000 | None |
| c-round-pocket | 8/8 | 8/8 | 0.000–0.000 | None |
| k-one-pass-skin | 5/8 | 6/8 | 0.000–0.000 | None |
| l-asymmetric-skin | 0/8 | 0/8 | 0.000–0.000 | None |
| n-short-side-band | 0/8 | 0/8 | 0.000–0.000 | None |
| q-exterior-thin-skin | 7/8 | 7/8 | 0.000–0.000 | None |

All 56 variants planned and replayed with zero reachable residue and zero illegal-centre or protected-overlap chords. The k mirror now passes. Existing gate failures remain on b dump, k wall-minus and dump, all variants of l and n, and q mirror. [Per-variant measurements](coupons.csv) · [Run 19b baseline](../run18w/run19b/report.md)

The focused planner suite passed 36 checks and the evaluator suite passed 25. Each suite had one existing ignored case. The frozen release candidate is `a3341f72`. Raw receipts are under `/tmp/s5-run19e/final` on the NixOS host.

## Reproduction

Use the frozen section dumps under `target/s5/bracket` and the run 15d Bracket posted model. The Bracket table uses the same R/64 residue grid as run 19b. The pending-wedge footprint is the archived patched eight-connected component with the greatest kernel overlap on each of L0–L2. Both schedules are compared outside that frozen footprint. Coupons use the same absolute and twin checks as run 19b. The comparison includes per-variant legality, travel, engagement, same-family crossings, reversals, unexcepted tiny moves and reachable residue.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  out=$(mktemp -d /tmp/s5-run19e-replay.XXXXXX)
  cargo build --release --offline -j 8 --manifest-path "$spike/Cargo.toml"
  cargo test --release --offline -j 8 --manifest-path "$spike/Cargo.toml" plan::
  cargo test --release --offline -j 8 --manifest-path "$spike/Cargo.toml" eval::
  s5="$PWD/$spike/target/release/s5"
  S5_POST_MODEL="$PWD/cam/design/multiaxis/s5/iter4/run15d/bracket/after-camcheck.json" \
    timeout 240 "$s5" plan target/s5/bracket "$out/bracket" --fronts wavefront
  S5_SAMPLE=bracket S5_AFTER_DIR="$out/bracket" timeout 360 cargo test --release \
    --offline -j 8 -p chipwise-cam --lib s5_after_camcheck -- --ignored --nocapture
  timeout 180 "$s5" compare target/s5/bracket "$out/bracket" --levels 0,1,2,3,4,5,6 --residue-data
  timeout 700 python3 "$spike/run16.py" coupon-twins --fronts wavefront --bin "$s5" --out "$out/coupons" \
    --coupon a-straight-band --coupon b-convex-band --coupon c-round-pocket \
    --coupon k-one-pass-skin --coupon l-asymmetric-skin \
    --coupon n-short-side-band --coupon q-exterior-thin-skin
'
```
