# Cutting the pocket core before refining the walls

Experiments on 231fcdde7 using posted replay on NixOS. The files beside this note are research inputs. The production strategy has not changed.

## Mold with a 6 mm flat mill

A calculated 10.5 mm maximum stepdown and an explicit 6 mm maximum both generated 44 cutting heights. The taper check divided the affected intervals into slices no larger than one tenth of the cutter radius, giving 0.300 and 0.286 mm steps. The diagnostic patch reverses the order of the base and regular refinements within selected slabs. Terminal trials retain the original order.

| Posted replay | Original | Core first |
|---|---:|---:|
| First horizontal pocket cut below stock top, mm | 1.2 | 4.8 |
| Cutting heights across the job | 44 | 22 |
| Program lines | 79,877 | 27,210 |
| Modeled seconds | 4198.882 | 1658.948 |
| Excess in pocket box, mm³ | 589.059 | 636.919 |
| Maximum excess in pocket box, mm | 0.8627 | 0.9578 |
| New gaps without a certified arrival | 0 | 20 |

The corrected part-frame crop covered X 12–48, Y −32 to −12 and Z 23–36 mm. Its increase of 47.860 mm³ nearly accounts for the job-wide 46.610 mm³ increase. All 20 gaps were in this pocket. The largest had area 9.365 mm². Both runs had zero simulated gouges and collisions. Corner blending remained unchecked. The 12 mm tool and manifold controls were unchanged. These times describe unequal results. No cutting-load equivalence or physical validation was established.

Test a deep accessible core with separately validated entries into the stock left along tapered walls. Compare every attempt against the same incoming stock. Require coverage and engagement across all transitions before comparing times. Preserve the original order as a fallback on inaccessible or disappearing pockets.

## Reproduction on a disposable research checkout

Use the project development shell. The patch includes the diagnostic switch for both arms. Leave PROBE_DEEP_FIRST unset for baseline.

```sh
d=docs/research/depth-width
git apply "$d/deep-first.patch"
cp "$d/molddoc_part_frame.rs" crates/chipwise/tests/
cp "$d/paired.rs" crates/chipwise/examples/doc_vs_woc.rs
export RAYON_NUM_THREADS=2
unset PROBE_DEEP_FIRST
cargo test --profile quick -p chipwise --test molddoc_part_frame -- --nocapture
PROBE_DEEP_FIRST=1 cargo test --profile quick -p chipwise --test molddoc_part_frame -- --nocapture
cargo build --profile quick -p chipwise --example doc_vs_woc
bin=target/quick/examples/doc_vs_woc
c=cam/fixtures/coupons
"$bin" "$c/deep-pocket.step" pockets:7.9.11.13
"$bin" "$c/deep-boss-pocket.step" - fixed
"$bin" "$c/deep-pocket.step" pockets:7.9.11.13 controlled 2670
"$bin" "$c/pocket.step" pockets:7.9.11.13 controlled 2670
```

See [paired depth and width results](findings.md) for the separate straight-wall study and its cutting-limit warnings.
