# S5 run 20b · Shared planner time

Release baseline `63d65101` on `claude/s5-mac-perf`. The two changes are in the
spike’s shared material raster and link certificate. The executable default
omits the front flag. The other mode uses `--fronts wavefront`. The three
samples use the frozen Oracle dumps and the checked-in run 15d
`after-camcheck.json` posted models. The isolated Bracket L4 profile uses its
copied dump and the same Bracket model with no preceding levels.

## Wavefront profile

Apple `sample` could see the processes but lacked permission to inspect
them. `xcrun` could not find `xctrace`. Temporary timers in an archived
source copy measured the shared calls. One run counted every call. A second
run sampled the high-rate timers at 1 in 64 or 1 in 16 calls and scaled
their durations by the sampling interval. The wavefront source remained
read-only. The runs and raw logs are in
`/private/tmp/chipwise-run20b-perf/profile`.

The baseline after JSON reports `engagement_replay` of 197, 1,637, 385,
and 346 ms for b base, b dump, n base, and isolated Bracket L4 respectively.
That span includes the angular measurement, stock stamps, and rollback.
`checks` reports 18, 380, 105, and 77 ms. The existing `tracing` and
`field_solve` fields are zero in these wavefront runs. The Poisson solve
already has its own timer in `wavefront.solve_ms`. The table gives sampled
wall milliseconds from the separate instrumented run. Trace includes
marching squares, resampling and the observed clip legality checks.
Route geometry includes the shared domain and protected-stock checks
during approach and departure search. The sampled estimates include timer
overhead and small overlaps with link routing. Contour clipping and route
construction also do work outside the sampled calls.

| Wavefront input | Wall | Engagement | Chord certificate excluding sweeps and capsule | Stamp and replay | Capsule queries | Route geometry | Poisson solve | Trace and resample | Link routing and posted certification |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| b-convex-band | 649.7 | 142.3 | 14.1 | 88.5 | 193.8 | 152.5 | 0.9 | 1.9 | 0.0 |
| b-dump | 3,769.4 | 1,200.5 | 206.0 | 679.1 | 863.0 | 673.8 | 1.0 | 3.3 | 0.1 |
| n-short-side-band | 4,547.9 | 286.5 | 51.5 | 180.4 | 2,126.0 | 1,818.3 | 0.8 | 4.5 | 3.6 |
| bracket-l4 | 3,752.6 | 236.4 | 14.7 | 188.8 | 1,860.3 | 1,471.3 | 0.9 | 2.9 | 44.7 |

| Wavefront input | Marches | Candidate trials | Chord checks | Angular samples | Tangent or curved departure chord tests | Point clearance tests during departure |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| b-convex-band | 30 | 276 | 15,863 | 78,296 | 374,675 | 374,475 |
| b-dump | 156 | 9,093 | 378,986 | 597,963 | 1,095,654 | 1,086,727 |
| n-short-side-band | 50 | 1,569 | 67,747 | 140,030 | 4,397,461 | 4,396,206 |
| bracket-l4 | 47 | 1,137 | 54,396 | 131,100 | 4,244,899 | 4,243,296 |

| Bracket level | Poisson solves | Candidate trials | Chord checks | Angular samples | Departure endpoint checks approx. |
| --- | ---: | ---: | ---: | ---: | ---: |
| L0 | 48 | 4,884 | 151,614 | 386,244 | 5,574,336 |
| L1 | 44 | 3,578 | 134,337 | 445,361 | 5,880,832 |
| L2 | 19 | 1,251 | 41,719 | 82,563 | 4,509,632 |
| L3 | 18 | 992 | 50,212 | 115,458 | 4,126,912 |
| L4 | 16 | 1,137 | 54,396 | 131,100 | 4,223,808 |
| L5 | 18 | 1,497 | 62,417 | 158,499 | 5,997,952 |
| L6 | 23 | 3,150 | 89,172 | 173,598 | 1,339,456 |

The slow b case repeats on the dump-construction twin. The b base sits
under the one-second budget at this revision. For n and Bracket L4, the
tangent and curved departure search consumes substantially more than
engagement measurement.

## Shared changes and equivalence

1. **Raster capsule scan.** Scan the centre row first, then the remaining
   rows. Within each row, a swept AABB masks the stock words. Empty masks
   bypass exact span and recent-disc tests. The slab bounds enclose the old
   row span because each horizontal chord interpolation uses a parameter
   in `[0, 1]` and each cap extent is bounded by the square root of the
   rounded squared radius. Both sides use the same addition to the segment
   origin and the same inclusive cell conversion. Any row with candidate
   cells takes the previous exact span and recent-stamp test. The predicate
   asks whether any stock cell survives, so row reordering preserves the
   boolean. The vertical-normal calculation is needed only by the original
   non-horizontal branch. This change also preserves the previous
   horizontal and stationary spans.
2. **Stationary link endpoints.** For identical endpoint poses, run the
   exact capsule predicate before the legal-domain and protected-stock
   predicate. A blocked raster result short-circuits the conjunction.
   Both predicates read the same state, any successful endpoint still
   passes both, and nonstationary links keep their evaluation order.

The driver compared baseline to raster-only, raster-only to the combined
change, and baseline to the combined change. Each comparison passed on
144 coupon variants in each mode and 37 default plus 35 wavefront sample
levels. Every coupon completed the `run16.py coupon-twins` plan and tagged
replay, including the `double`, `wall-plus`, `wall-minus`, and `dump` variants.
Each comparison checked 288 coupon after-path files, 72 sample after-path
files, 294 independent metrics files, 288 coupon reach and audit receipts
each, six unmodified production receipts, and six posted exit statuses.
Existing gate misses reproduce byte for byte.
The 272 additional timed path artifacts per build also matched their
respective first runs after the same timing exclusions.

For the after-path and independent metrics JSON the comparator replaces
only the named `plan_wall_ms`, `stage_ms`, `solve_ms`, `preparation_ms`,
`discarded_plan_ms` and posted certification stopwatch values. It removes
the derived `plan time` legacy miss from the gate array. All remaining
serialized bytes are compared directly, including counters, witnesses,
gaps, floats, tags, and transfer metadata. The production receipts and
coupon reach receipts compare as entire files. Raw logs are
`proof-raster.log` and `proof-final.log` in the scratch directory.

The raster accounted for 1.025 s of the saving on n base and 0.999 s on
isolated Bracket L4. Stationary endpoint ordering saved another 0.357 s
and 0.478 s respectively. On b base the steps saved 44 ms and 36 ms.
On b dump the raster saved 174 ms and endpoint ordering was within 6 ms
of the raster-only measurement. The default Manifold and Mold samples
remain over budget. Their final minimums were 0.93 s and 0.71 s higher
than baseline. Their run-to-run ranges are larger than these differences.

## Plan time

The tables are seconds, using the minimum of three release runs with
`RAYON_NUM_THREADS=1` and `RUST_TEST_THREADS=1`. Whole-sample values are
the minimum of the three sums of per-level `plan_wall_ms`. A level row is
the minimum of that level’s three values. The totals include the recorded
schedule preparation, retries and posted certification. Process startup,
JSON I/O, independent compare, and production replay are outside the
recorded plan timer. Independent validation and the sibling job could
occupy other cores on this host.

| Sample | Budget | Default (baseline → raster → final) | Wavefront (baseline → raster → final) |
| --- | ---: | ---: | ---: |
| Bracket | 3 | 2.588 → 2.638 → 2.568 | 31.002 → 21.335 → 19.221 |
| Manifold | 3 | 20.474 → 19.408 → 21.407 | 16.049 → 13.523 → 12.466 |
| Mold | 5 | 12.928 → 11.809 → 13.641 | 52.789 → 38.685 → 32.529 |

Isolated Bracket L4 wavefront was **3.382 → 2.383 → 1.905 s** across baseline, raster-only, and final. The table below uses the full posted schedule.

| Bracket level | Default (before → after) | Wavefront (before → after) |
| --- | ---: | ---: |
| L0 | 0.245 → 0.235 | 6.033 → 4.117 |
| L1 | 0.241 → 0.232 | 5.877 → 3.742 |
| L2 | 0.148 → 0.140 | 3.266 → 1.813 |
| L3 | 0.122 → 0.113 | 3.718 → 2.048 |
| L4 | 0.118 → 0.114 | 3.657 → 2.080 |
| L5 | 1.587 → 1.601 | 6.145 → 3.943 |
| L6 | 0.127 → 0.126 | 2.039 → 1.447 |

| Base coupon | Default (before → after) | Wavefront (before → after) |
| --- | ---: | ---: |
| a-straight-band | 0.007 → 0.007 | 0.435 → 0.225 |
| b-convex-band | 0.104 → 0.100 | 0.567 → 0.487 |
| c-round-pocket | 0.145 → 0.148 | 0.269 → 0.218 |
| d-off-centre-rectangle | 0.768 → 0.762 | 0.033 → 0.032 |
| e-one-boss | 0.903 → 0.895 | 0.121 → 0.110 |
| f-two-bosses | 1.958 → 1.961 | 0.224 → 0.182 |
| g-narrow-channel | 0.020 → 0.022 | 0.003 → 0.004 |
| h-bottleneck | 0.824 → 0.833 | 0.059 → 0.062 |
| i-funnel | 0.712 → 0.740 | 0.039 → 0.039 |
| j-reserved-bore | 0.655 → 0.675 | 0.053 → 0.049 |
| k-one-pass-skin | 0.875 → 0.940 | 0.007 → 0.007 |
| l-asymmetric-skin | 0.052 → 0.054 | 1.059 → 0.768 |
| m-tool-diameter | 0.003 → 0.003 | 0.003 → 0.003 |
| n-short-side-band | 0.108 → 0.108 | 3.857 → 2.475 |
| o-boss-bridge | 1.368 → 1.319 | 0.094 → 0.092 |
| p-island-funnel | 0.480 → 0.466 | 6.163 → 4.684 |
| q-exterior-thin-skin | 0.008 → 0.009 | 0.640 → 0.426 |
| r-boss-wall-corner | 0.027 → 0.028 | 0.046 → 0.037 |

| Coupon | Variant | Default (before → after) | Wavefront (baseline → raster → final) |
| --- | --- | ---: | ---: |
| b-convex-band | base | 0.104 → 0.100 | 0.567 → 0.523 → 0.487 |
| b-convex-band | rotate | 0.081 → 0.082 | 0.567 → 0.542 → 0.501 |
| b-convex-band | shift | 0.104 → 0.101 | 0.569 → 0.540 → 0.500 |
| b-convex-band | mirror | 0.102 → 0.102 | 0.616 → 0.567 → 0.516 |
| b-convex-band | double | 0.099 → 0.100 | 0.567 → 0.536 → 0.494 |
| b-convex-band | wall-plus | 0.104 → 0.105 | 0.565 → 0.532 → 0.490 |
| b-convex-band | wall-minus | 0.102 → 0.105 | 1.072 → 1.037 → 0.973 |
| b-convex-band | dump | 0.097 → 0.093 | 3.276 → 3.102 → 3.108 |
| n-short-side-band | base | 0.108 → 0.108 | 3.857 → 2.832 → 2.475 |
| n-short-side-band | rotate | 1.063 → 1.085 | 3.860 → 2.792 → 2.508 |
| n-short-side-band | shift | 0.109 → 0.109 | 3.878 → 2.850 → 2.584 |
| n-short-side-band | mirror | 0.110 → 0.112 | 3.863 → 2.802 → 2.512 |
| n-short-side-band | double | 0.107 → 0.107 | 3.873 → 2.804 → 2.579 |
| n-short-side-band | wall-plus | 0.108 → 0.108 | 2.716 → 1.934 → 1.667 |
| n-short-side-band | wall-minus | 0.108 → 0.106 | 3.327 → 2.224 → 1.928 |
| n-short-side-band | dump | 0.106 → 0.104 | 3.470 → 2.318 → 2.024 |

## Posted replay and reachable residue

Production `s5_after_camcheck` supplies `CycleSplit` and
`CuttingQuality`. The independent section replay supplies reachable
residue. Omissions count cut chords, entry chords and reconstructed cut
chords without posted motion. The Manifold wavefront row covers ten levels.
The two skipped levels have empty placeholders solely in the separate
posted replay input directory. Its reachable reference is the
corresponding ten-level kernel subtotal. Its production baseline still
covers the entire sample. Missing levels in that replay are expected.

| Planner and sample | Posted cycle s | Engaged cut time s | Reachable mm² before → after | Fed-link moves | Wrong-dir moves | Rapid collisions | Omitted cut / entry / post | Replay exit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| default bracket | 472.06 | 376.20 | 46.20 → 33.42 | 0 | 0 | 0 | 0 / 0 / 0 | 0 |
| default manifold | 1843.61 | 1383.10 | 954.45 → 1492.22 | 0 | 0 | 0 | 27 / 0 / 0 | 101 |
| default mold | 2591.02 | 2160.26 | 350.27 → 762.08 | 0 | 0 | 0 | 0 / 0 / 0 | 0 |
| wavefront bracket | 1175.80 | 1089.14 | 46.20 → 901.49 | 0 | 0 | 0 | 0 / 0 / 0 | 0 |
| wavefront manifold | 924.04 | 649.85 | 611.37 → 5863.35 | 0 | 0 | 0 | 0 / 0 / 0 | 101 |
| wavefront mold | 1851.28 | 1607.29 | 350.27 → 2534.76 | 0 | 0 | 0 | 0 / 0 / 0 | 101 |

The 27 default Manifold omissions were all on L5. The Manifold wavefront
replay also reports missing horizontal cutting on L4. The Mold wavefront
replay reports seven missing floors. These production assertions already
fail at the baseline and still write the receipts. Across the scoped
sample runs, posted fed-link contact distance and wrong-direction distance
are also zero.

## Wavefront follow-up

- `passes.rs:273–292, 333–369, 424–454` builds both departure lists
  eagerly. At each tangent or curved sample, line 437 certifies the short
  chord and line 440 checks the stationary endpoint. Make each rank’s
  departures lazy, memoize the generated end candidates per contour, and
  preserve start/end traversal and trim order within each rank. Stop
  generating candidates on the first certified pair. This can skip
  unvisited station suffixes as well as roll-offs after a tangent pair
  succeeds. Retain the checks on every generated candidate and preserve
  tangent clearance breakpoints.
- `mod.rs:226, 275` runs up to three isovalues plus a finishing attempt.
  `passes.rs:279–303, 98–114` checks each candidate route pair and exits at
  its first blocked chord. On b dump, multiple end trims can share the
  same start and long body prefix. Reuse the transactional prefix state
  only for identical directed coordinates, stock revision, finishing mode
  and join. Include previous heading, self-crossing bounds, engagement
  totals, finishing stretches and material history. Extend from the first
  differing chord and run the original eligibility and ranking checks.
  Retain the selected trial’s existing material snapshot and the separate
  inflated travel check at `passes.rs:117–152`.
- `poisson.rs:215–255` already restricts updates by distance to accepted
  sweeps. The measured solve and marching times make solver changes a low
  priority for these cases.

With both changes in place, the sampled time at the two departure
checks totaled about 2.15 s for n and 1.75 s for isolated Bracket L4.
Skipping half of those calls would recover roughly 1.08 s and 0.87 s
at the measured unit cost. That is a scenario estimate. How much can
be skipped depends on where the first admissible pair occurs in the
original rank order.

The b dump run spent about 2.30 s in shared chain certification in the
instrumented baseline. Its uninstrumented `checks + engagement_replay`
was 2.02 s. Reusing a quarter of that work would save about 0.5 s before
cache overhead. Measure prefix reuse before adding state. Replay stamps
for the final travel check at `passes.rs:148` took about 16–19 ms on the
four measured inputs in the baseline profile, so optimizing that replay
alone has much less headroom.

## Reproduction and audit

Use [the comparison driver](../../../../../spikes/s5-front/run20b.py) from the
repository root. The receipts and frozen binaries for this run are in
`/private/tmp/chipwise-run20b-perf`. The two candidate binaries are
`candidate/s5` (raster) and `stock-first/s5` (both changes).
`baseline/s5` was built before edits. The release production test was
built from archived `63d65101` source with the pinned vendor source
copied from the existing temporary mirror, because this worktree lacks
`cam/vendor`.

Prepare `inputs/{bracket,manifold,mold}` by copying each level dump and
`summary.json`. Copy Manifold into `inputs/manifold-wavefront` and remove
its two nonterminating level inputs from the scratch copy. Copy Bracket
L4 and its summary into `inputs/bracket-l4` to reproduce the isolated
profile. Build releases with `nix develop --offline -c cargo build
--release --offline -j 6 --manifest-path cam/spikes/s5-front/Cargo.toml`
and place each version’s binary under the matching scratch build
directory. Build the production harness with `cargo test --release
--offline -j 6 -p chipwise-cam --lib s5_after_camcheck --no-run` in
the same Nix environment.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
trial=/private/tmp/chipwise-run20b-perf
driver=cam/spikes/s5-front/run20b.py
replay="$trial/cam-target/release/deps/chipwise_cam-fb661380b5ec815f"
for build in baseline candidate stock-first; do
  nix develop --offline -c python "$driver" "$trial" "$build" coupons
  for repeat in 1 2 3; do
    nix develop --offline -c python "$driver" "$trial" "$build" samples --repeat "$repeat"
  done
  nix develop --offline -c python "$driver" "$trial" "$build" replay --replay "$replay"
  for repeat in 2 3; do
    nix develop --offline -c python "$driver" "$trial" "$build" timing --repeat "$repeat"
    nix develop --offline -c python "$driver" "$trial" "$build" timing --repeat "$repeat" \
      --twins-of b-convex-band --twins-of n-short-side-band
  done
done
nix develop --offline -c python "$driver" "$trial" candidate compare
nix develop --offline -c python "$driver" "$trial" stock-first compare --against candidate
nix develop --offline -c python "$driver" "$trial" stock-first compare
```

Focused release tests on the final code passed 32 planner tests and 24
evaluator tests. One existing evaluator fixture test was ignored.
`rustfmt --check` and `git diff --check` passed. The added Rust lines
contain zero matches for `114`, `84`, `104`, `74`, `8.4`, `16.8`,
sample names, and fixed level, depth or stock-dimension tests. The
coordinate-pattern scan found one textual pair, the unit interval
`[0, 1]` in the swept-span proof comment. The validation driver and
this report name the samples and the skipped levels as test data.
No fixture coordinates were added to planner code.
