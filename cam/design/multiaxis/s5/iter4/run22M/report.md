# S5 run 22M

Merged the posting repair as `99c4bea1`, with parents `b0808b82` and `b8c10447`. The conflict resolution retains the tracker’s certified wall bridges, family selection and stepper. It applies the incoming posting checks and feeds any opt-in inline departures back into the live field. The stepper starts from the same state in the bite scout and recovery run. An explicit travel-band setting takes precedence for the exterior transfer check. The combined tracker, inline and bite flags completed a planning smoke test on the straight-band base coupon.

## Default production replay

All 37 levels cleared the six zero checks for engaged links, wrong direction, rapid collisions, entry violations, omitted cuts and omitted entries. The source-to-NC audit accounted for **147,876/147,876** nondegenerate planned cuts, including 756 verified removal-free fed replays. The remaining 147,120 retained their cutting intent. The largest decoded endpoint error was 0.000070514 mm. The NixOS source count was 4,131 lower than the claimed Mac count of 152,007. [Merged per-level receipts](default-levels.csv)

| Sample | Source chords verified / planned | Certified fed replays | Camcheck exit | Exact-stop non-cutting s, b0808b82 → merge | Reachable residue mm², b0808b82 → merge |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 34,274 / 34,274 | 400 | 0 | 139.840 → 142.310 (+2.470) | 26.314 → 26.314 |
| Manifold | 40,213 / 40,213 | 0 | 101 | 888.501 → 889.246 (+0.745) | 1,033.189 → 1,038.691 (+5.502) |
| Mold | 73,389 / 73,389 | 356 | 0 | 253.379 → 252.390 (−0.989) | 782.323 → 782.323 |

Manifold’s only camcheck assertion was the existing comparison with the kernel’s 844.841 s non-cutting time. The local repair added 0.745 s and 5.502 mm² on Manifold, compared with the claimed Mac changes of +4.1 s and +1.15 mm². The local residue increase came from L6 (+3.322 mm²) and L7 (+2.180 mm²). The baseline predates the exact source map. Its decoded replay accounted for all exported cuts with zero scheduler omissions. [Baseline sample receipts](baseline/samples.csv) · [Baseline per-level receipts](baseline/levels.csv)

The default run16 matrix reproduced **62/64** strict passes. The two failures were t rotate and u rotate, with 4,899 and 8,946 omitted cuts respectively. Both first rejects were `no_certified_arrival`. Their cutter centres cleared the rotated stock polygons by 6.016 and 6.239 mm respectively, while the 6 mm radius cutter intersected the axis-aligned synthetic blank on descent. [Default coupon results](default-coupons.csv)

## Tracker Auto

Auto used `S5_LEVEL_TRACK=1` and `S5_LEVEL_FAMILY=auto`. Bracket passed the full L0–L6 production camcheck. Coverage, residue, slivers and wall excess matched 22L6 on each level. L6 kept 100% reachable coverage and its cleanup count dropped from 13 to 0. Overall exact-stop cutting fell from 327.04 s to 319.26 s and non-cutting from 192.50 s to 175.98 s. L0–L2 each added 0.13–0.30 s of non-cutting. L6 saved 17.14 s.

Mold L11 kept 90.372% reachable coverage, 460.055 mm² residue and 59 slivers. It posted all 8,319 source cuts with all six zero checks clear. Exact-stop cutting moved from 325.61 s to 326.07 s and non-cutting from 205.16 s to 205.14 s. The whole-prefix camcheck exited 101 with the same missing floor and tail assertions as 22L6. Its L11 receipt and the Bracket receipt accounted for every source cut, including the 197 certified removal-free fed chords on Bracket. In paired planning runs with four Rayon threads and minima of three, Bracket L6 fell from 1.85 s to 0.33 s and Mold L11 rose from 16.93 s to 23.18 s. [Tracker sample receipt](tracker-samples.csv) · [22L6 reference](../run22L6/production-matrix.csv)

The tracker coupon gate now applies the strict posting audit to Auto alongside the existing family comparison. It checks source endpoints, planner omissions and decoded NC endpoints, and verifies each certified removal-free fed replay. A variant with zero cuts or a failure before NC decoding fails the strict gate.

| Tracker fixture set | Strict passes | Planned no cuts | Native lowering refused a short travel line | Exact sources mapped in scheduling |
| --- | ---: | ---: | ---: | ---: |
| 22L6 archive, a–u × eight variants | 131/168 | 31 | 6 | 196,548/196,548 |
| Exact run16 fixtures × eight variants | 50/64 | 9 | 5 | 122,926/122,926 |

Both tracker matrices reported zero omitted cut or entry chords. The 131 passing archive cases verified all 163,024 source chords through decoding, including 1,650 certified fed replays. The 50 passing run16 cases verified 90,564 source chords, including 1,075 certified fed replays. The run16 failures were zero planned cuts on all eight t variants and u rotate, and short-line lowering refusals on p base, double and wall-plus, and u base and wall-minus. The archive added a short-line refusal on c wall-minus and zero-cut g, m and s variants. The two runs matched on every reported field of the 64 common cases. Both strict tracker commands exited 1. [Per-variant tracker results](tracker-posted-coupons.csv)

## Reproduction

The release build and focused Rust tests ran in the project Nix shell with eight build jobs and eight Rust test threads. The planner filter passed 44 tests and the evaluator filter passed 28, with one existing ignore in each. The full suite was skipped as requested. The cached Nix production camcheck executable matched the worktree's Cargo release test executable. The precise fed-alias projection used the production decoder and verified that its receipt matched the uninstrumented production replay before checking the source links.

Run sample planning with `s5 plan target/s5/<sample> <out> --fronts wavefront`, the sample's `posted-model.json` in `S5_POST_MODEL` and `S5_TRACE_CUT_COVERAGE=1`. Run the release `chipwise_cam` test executable with `s5_after_camcheck --ignored --nocapture`, `S5_SAMPLE`, `S5_AFTER_DIR` and `S5_AFTER_CAMCHECK`. Replay with `s5 compare` and `S5_SLIVER_GATES=1`. For tracker Mold, plan L0–L11, add empty tail paths for the production fixture and compare L11 against that receipt.

The two reusable coupon commands accept the same native poster. For NixOS, the builder's `--local-build` option uses the Cargo dependency metadata for the selected production test executable.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c env \
  CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
  python3 cam/spikes/s5-front/tests/post_coverage/build_coupon_post.py --local-build \
  target/release/deps/chipwise_cam-00808fe9f119f2fc /tmp/s5-coupon-post

nix develop ~/src/github.com/gardnervickers/chipwise -c python3 \
  cam/spikes/s5-front/run16.py posted-coupon-twins \
  --bin cam/spikes/s5-front/target/release/s5 --coupon-poster /tmp/s5-coupon-post \
  --coupon-dir /tmp/s5-run20w/final-inputs --out /tmp/s5-default-coupons

nix develop ~/src/github.com/gardnervickers/chipwise -c python3 \
  cam/design/multiaxis/s5/iter4/run22L6/compare_families.py --suite posted-coupons \
  --binary cam/spikes/s5-front/target/release/s5 --coupon-poster /tmp/s5-coupon-post \
  --coupon-archive /tmp/s5-run20w --scratch /tmp/s5-tracker-coupons \
  --output /tmp/s5-tracker-receipts --jobs 2
```
