# S6 experimental adaptive link fix

Branch `s6-slotfix` is based on `028e18b6` and ends at `7b8c422902a9f6bcee45d8ff9ed7e43358df5991`. Both commits applied with `robo-git am` in a detached scratch worktree at the base. The applied tree matched the branch tree. The original `s6-slot` branch still points to `3428a9d0`. [Patch](adaptive-flow-linkfix.patch)

- `91e56486` Summarize prepared stock audit timings by level
- `7b8c4229` Choose certified adaptive links at work clearance

## Link selection

The adapter prices the spike's certified stay-down routes, minimum lifts and full retracts using the programmed feed of each leg and exact-stop XYZ motion. In-blank fed stay-down travel is limited to four cutter diameters. Outside the blank, certified air travel can stay fed if it is faster. Lateral rapid candidates, including interlevel traverses, use the work clearance plane or higher. Bracket's setup clearance is Z10 mm. The planner leaves one 0.0001 mm output step for frame conversion and rounding.

The captured experimental path contains 13,282 moves across seven levels. All 12,903 cutting chords match Run 60 in order, endpoints, feed and pass tags. Among 198 same-depth transfers between passes, 135 were fully fed at depth, four used a lower lift and 59 rose to full clearance. Run 60 had 99 fully fed at depth and 44 that stayed down using at least one rapid. Some long traverses remain in the ordered passes and now run at the clearance plane when rapid wins the comparison. [Bracket XY plot by programmed feed, with dashed rapids](experimental-linkfix-canonical.png)

## Bracket motion

The three paths use the isolated top roughing operation, em12, 4.2 mm stepdown, 1.8 mm stepover and the same programmed cutting and entry feeds. The fresh default path matches Run 60's default capture. Lengths are 3D tool-tip distances. Time uses an exact stop at each canonical block with the bundled generic-mill XYZ limits of 300 mm/s and 1,000 mm/s² per axis. Non-cutting time sums fed links, fed retracts and rapids. The default's single cutting plunge is excluded.

| Canonical path | All rapids | Rapid length | Lateral rapids | Lateral rapid length | Below Z10 lateral rapids | Fed travel | Rapid time | Non-cutting |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Current default Adaptive | 373 | 18,140.8 mm | 367 | 18,048.6 mm | 367 | 547.010 s | 143.661 s | 690.671 s |
| Run 60 experimental | 174 | 9,447.8 mm | 116 | 8,886.0 mm | 116 | 31.010 s | 71.732 s | 102.741 s |
| Link fix experimental | 137 | 7,413.4 mm | 65 | 6,127.8 mm | 0 | 71.921 s | 58.312 s | 130.233 s |

The fix reduces rapid count by 21.3% and total rapid distance by 21.5% versus Run 60. Non-cutting time is 81.1% below current default and 26.8% above the Run 60 experimental path, which failed the clearance check. [Comparison data](/tmp/s6-linkfix/comparison.json)

## Checks

Commands ran on NixOS through `nix develop ~/src/github.com/gardnervickers/chipwise -c` with `nice -n 15`, `CARGO_BUILD_JOBS=8`, Cargo `-j 8`, `RUST_TEST_THREADS=8` and `CHIPWISE_CAM_TEST_WAIT_SECS=1200`.

| Check | Result |
| --- | --- |
| `python scripts/check_crate_layers.py` | PASS |
| `adaptive_experimental`, default build | PASS, one test in 48.38 s. The unavailable-planner state and HTTP 422 were visible. [Default API log](/tmp/s6-linkfix/checks/api-default.log) |
| `adaptive_experimental`, `prepared-native` | PASS, one test in 88.36 s. Bracket verification was available. The endpoint returned HTTP 422 under the preview policy. |
| Normal roughing settings, direct `linuxcnc-tcp` post | PASS, 13,283 decoded segments and 65 lateral work-coordinate rapids at Z10.0001 mm. Maximum tip error 0.00007071 mm. |
| Run 49 production `s5_after_camcheck` pin | PASS, one test in 42.94 s |
| Patch replay onto `028e18b6` | PASS, two commits and an identical Git tree |

The scratch post invoked production `LoweredSetup::build_for_post` and `chain::post` directly, bypassing only the application export gate. The normal roughing clearance checks and G64 path control ran. Two post warnings cover the controller-managed M6 route and the scope of absolute travel checks with gauge length and measured work offset. [Strict post log](/tmp/s6-linkfix/checks/strict-post.log) · [Readback results](/tmp/s6-linkfix/checks/strict-post-result.json) · [Scratch test](/tmp/s6-linkfix/checks/linkfix_strict_post.rs)

With `CHIPWISE_CAM_TIMINGS=1`, the prepared audit emitted 21 stockview summaries, one per level for each of lowering, profile preparation and sweep. Each phase counted all 13,282 legs across the seven levels. The sweep total includes slab compilation. The Run 60 audit emitted 53,192 per-leg timing lines. [Feature API and timing log](/tmp/s6-linkfix/checks/api-feature.log)

The pin used the production binary and SHA-256 in [slot-report.md](slot-report.md), with `S5_SAMPLE=bracket`, `S5_AFTER_DIR=/tmp/s6-linkfix/pin-input` and `S5_AFTER_CAMCHECK=/tmp/s6-linkfix/pin-result.json`. The converter carries the captured motion, including interlevel links, into the pin's receipt format. Its repost covered all 12,903 cut chords and 18 certified interlevel chords. Wrong-direction moves, engaged fed links, rapid stock collisions, entry violations and omitted chords were all zero. Under the pin’s feed and retract conventions, candidate non-cutting time was 126.268 s versus its kernel baseline of 622.367 s. [Pin converter](/tmp/s6-linkfix/app_to_pin.py) · [Pin log](/tmp/s6-linkfix/pin.log) · [Pin report](/tmp/s6-linkfix/pin-result.json)
