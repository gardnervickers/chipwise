# Mold and rounded-draft acceptance for Adaptive traversal

## Controls

The NixOS Ryzen 9 5950X runs use the shared build lane, the optimized
`quick` profile and two Rayon workers. One top setup has suggestions off,
no workholding, one EM6 Adaptive operation and box stock grown 2 mm per
XY side and 1 mm per Z side. The whole-part mold job has no selected
limits. The explicit maximum stepdown is 6 mm. The calculated case
resolves to 10.5 mm stepdown and a different feed recipe. Each traversal
is compared only within its own case. The separate rounded-rectangle
loft has four straight wall segments, four rounded corners and uniform
normal draft. Its floor is at Z5 and it uses the same calculated
stepdown and stepover as the calculated mold. The generator defines the geometry.
[Coupon generator](drafted_coupons.py)

The mold STEP SHA-256 is
`55aab00396bdb3ae5b85a54895688425cc493879638a29affc00f8324535b96c`.
The archived rounded STEP SHA-256 is
`f54488d6be413ab4ff66f364e8310ec90bc58ac251c8dc92ba7756bbf36872b9`.
Generated STEP metadata can vary across exports. Use one generated file
for all matched arms.

| Canonical control | Stepdown × stepover, mm | Plan, s | Decoded, s | Controller model, s | Released lines | Crop excess, mm³ | Max crop excess, mm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mold, explicit | 6 × 0.3571 | 94.561 | 5470.511 | 3989.109 | 104,057 | 592.459 | 0.930 |
| Mold, calculated | 10.5 × 0.4763 | 74.415 | 4198.882 | 3067.959 | 79,877 | 589.059 | 0.863 |
| Rounded draft, calculated | 10.5 × 0.4763 | 40.796 | 3790.143 | 2354.002 | 77,062 | 396.668 | 0.711 |

The explicit control is the frozen `378d55736` run. That revision
and `aee85eaea` have identical executable source. The only diff
under the Rust source paths is an edited comment in `native/prepared.rs`.
Both trial modes fell back on both proposed slabs and released the
canonical program. The three archived crop CSVs have the same SHA-256
`94458833240cf1d54ef5f82c29acc96ef756ca41bbeff81f6f41ec37e7dda27b`.
The calculated and rounded controls ran on `aee85eaea`. All controls
had complete replay, zero omissions, no holds and no sampled collisions
or gouges. Wall times are single shared-host observations. The controller
model reports unchecked corner blending for these jobs.
[Frozen traversal acceptance](traversal-acceptance.md)

## Reproduction

Copy [the driver](roughing_depth_order.rs) into `crates/chipwise/tests/`
in a disposable checkout. Generate the coupon once with
`python drafted_coupons.py "$coupon_dir"` in an OpenCASCADE Python
environment. Use `CW_ROUGHING_CASES=mold-em6-sd6`, `mold-em6` or
`rounded-draft`. For each, vary only `CW_ROUGHING_TRAVERSAL` among
`levelFirst`, `depthFirst` and `compare`. Clear
`CW_ROUGHING_DEPTH_FIRST`, `CW_ROUGHING_PLAN_ONLY` and
`CW_ROUGHING_MOLD_RIM` for whole-job runs.

```sh
RAYON_NUM_THREADS=2 \
CHIPWISE_CAM_TIMINGS=1 \
CW_ROUGHING_COUPONS="$coupon_dir" \
CW_ROUGHING_CASES=mold-em6-sd6 \
CW_ROUGHING_TRAVERSAL=depthFirst \
CW_ROUGHING_VOXELS_DIR="$arm_dir" \
CW_ROUGHING_GLOBAL_VOXELS_DIR="$arm_dir" \
CW_ROUGHING_ENGAGEMENT_MM=2 \
../bin/chipwise-build cargo test --profile quick -p chipwise \
    --test roughing_depth_order -- --ignored --nocapture
```

Use 1 mm longitudinal spacing for rounded-draft engagement sampling.
Relative stock checks register replay voxel centres in part coordinates
and report new material in the crop and the whole setup separately. Use
the three grid pitches in the `AUDIT` record with
[the stock comparison](traversal_stock_delta.py). Unchanged output is
checked with released text, live ray intervals, job settings and gaps.
When it changes, compare global removal, local depth bands, recorded
arrival decisions and localized excess. The driver also records the
first decoded move of each cutting semantic that starts inside the crop.
Crop entry timestamps alone do not certify a link. The engagement sample
reports unresolved time and resolved contact separately. In the frozen
explicit mold's crop, 2286.3 of 2362.2 sampled cut seconds were
unresolved, limiting any inference from its resolved peaks.

The optional `CW_ROUGHING_MOLD_RIM=1` builds a different single-operation
job using the eight-edge upper-rim chain from
[the mixed-feature test](mixed_features.rs). It starts from untouched
stock and restricts centres through ordinary tool-inside containment.
Use it to isolate traversal diagnostics. Keep its stock and timing
results outside the whole-part comparison. At the exact base, the 6 mm
DepthFirst rim job planned in 66.137 s and released 3954.981 decoded
seconds with complete replay. It reproduced the slab 41 unresolved
targets at chart Z−12.514 and Z−11.943. Slab 18 also fell back but did
not reproduce the whole-job uncertified arrival. The scoped job removed
4733.344 mm³ versus 58,750.986 mm³ in the whole-part control.

Raw logs and registered crop CSVs are in
`/tmp/cw-mold604-bench` and `/tmp/cw-traversal-metrics/frozen` on the
NixOS benchmark host.

## First-open regression check

The [first-open driver](roughing_first_open.rs) uses the identical STEP
and a fresh planner per run. Compare the last pre-taper revision
`9da9ea59d` against `aee85eaea`. The authored case has one whole-part
Adaptive operation, explicitly chooses the bundled 6 mm flat EM6 and
leaves traversal and other recipe fields at their defaults. Its calculated
maximum stepdown is 10.5 mm. The suggested case uses
`with_suggested_setups` on `Job::default()` and
`plan_preview_with_registry` with the same registry as the STEP
workbench. It measures the untouched suggested setup and tools. Compare
each workload across revisions independently.

| Cold workload | Pair order | STEP before change, s | STEP after change, s | Plan before change, s | Plan after change, s |
| --- | --- | ---: | ---: | ---: | ---: |
| Whole-part EM6 | Before, after | 2.028 | 2.081 | 65.926 | 69.821 |
| Whole-part EM6 | After, before | 2.035 | 2.070 | 66.534 | 66.862 |
| Suggested setup | Before, after | 2.031 | 2.075 | 39.154 | 39.692 |
| Suggested setup | After, before | 2.042 | 2.033 | 37.938 | 38.862 |

The whole-part EM6 planning differences were +3.895 s and +0.328 s.
Mean planning time was 66.230 s before and 68.341 s after. This shared-host
sample did not reproduce a large traversal-related increase in cold
planning. It resolves neither the size nor the source of a small change.
Suggested previews differed by +0.538 s and +0.924 s (mean 38.546 s
before, 39.277 s after). Suggestion generation took 0.346–0.349 s and all
four previews produced identical serialized toolpaths (SHA-256
`0b0f8e156e58a8f4db7c0953fd719773edf1d8be76ba5cd47c983b0237dd2afd`). Both versions applied EM12 for
`Rough stock` (5.167 and 5.307 s), then EM6 for two scoped rest operations
(4.393 and 4.551 s, 3.019 and 3.202 s). Those timings follow other operations
in the setup, with their reduced incoming stock.

Use the same driver at both revisions. Copy it into
`crates/chipwise/tests/` and use the NixOS build wrapper. Set
`RAYON_NUM_THREADS=2`. Run the two tests separately, with revision order
before, after, after, before. Leave `CHIPWISE_CAM_TIMINGS` and
`CW_FIRST_OPEN_VERIFY` unset for the wall-time series.

```sh
../bin/chipwise-build cargo test --profile quick -p chipwise     --test roughing_first_open authored_mold_em6 -- --exact --nocapture
../bin/chipwise-build cargo test --profile quick -p chipwise     --test roughing_first_open suggested_mold -- --exact --nocapture
```

For a separate diagnostic run enable `CHIPWISE_CAM_TIMINGS=1` and
`CW_FIRST_OPEN_VERIFY=1` on the authored case. The latter measures
verification and post after planning. The clean series excludes those
stages, diagnostic logging, queueing, building, and UI publication.
The driver reports STEP analysis separately. Raw first-open logs are
under `/tmp/cw-mold604-regress` on NixOS.

The separate instrumented whole-part EM6 pair gave these stage times.
Prepared audit is included in links and audit. The stage counters omit
some diagnostics and other outer planning work.

| Stage | Before change, s | After change, s |
| --- | ---: | ---: |
| Whole plan with instrumentation | 68.378 | 70.017 |
| Sections | 4.346 | 4.557 |
| Level preparation | 0.686 | 0.715 |
| Level pass planning | 26.976 | 27.079 |
| Links and audit | 26.325 | 27.449 |
| Prepared audit alone | 20.255 | 21.106 |
| Stock commit | 3.871 | 3.917 |
| Verification | 8.359 | 8.364 |
| Post evaluation | 0.050 | 0.050 |

Both audited 7,535 lowering, profile preparation and sweep calls each,
with identical counts at every recorded level. Both released the same
79,877 lines (SHA-256
`396626675ee1dc36a5be9c9c6a8f743d350ee01b0876aa95019f302052cbc899`),
4198.882 decoded seconds, with zero holds. Level pass planning and
links/audit account for 54.528 s of the 70.017 s instrumented after run.

### Earlier authored EM6

The Dec 11 revision `38dd2426c` took 2.058 s for STEP analysis and
29.139 s for cold planning on the same authored job. A separate
instrumented run took 30.922 s and verified the output. Both the old
and recent jobs used calculated 10.5 mm stepdown, 0.476253 mm stepover,
4999.954 mm/min feed and 21,067 RPM.

| Measure | Dec 11, `38dd2426c` | Before traversal, `9da9ea59d` |
| --- | ---: | ---: |
| Level pass planning, s | 13.175 | 26.976 |
| Links and audit, s | 11.468 | 26.325 |
| Prepared audit alone, s | 8.257 | 20.255 |
| Stock commit, s | 1.305 | 3.871 |
| Released lines | 21,489 | 79,877 |
| Decoded motion, s | 1382.896 | 4198.882 |
| Remaining stock, mm³ | 300,265.195 | 295,556.627 |
| Maximum excess, mm | 7.811 | 2.632 |

The earlier plan recorded a 433.366 mm² `NoCertifiedArrival` gap and
released the planned work with that material still present. The recent
level-first program removed 4708.568 mm³ more stock in the same blank.
The increase in elapsed time predates the traversal change and includes
substantially more machining work.

### Adjacent change that increased roughing coverage

The historical probe was repeated at `76e1b28fe` and its immediate
successor `a9f3173df`. The first produced the same normalized toolpath
digest, released text, recipe, gaps and stock summary as Dec 11. In the
second, [#531](https://github.com/gardnervickers/chipwise/issues/531)
changed prepared travel checks and taught Adaptive to retry the helix
from above the blank after an arrival to the lower start failed. The
same molded pocket acquired cutting passes at levels 18 onward.
For example, at chart Z−5.086 the diagnostic recorded 0 guided core
passes before and 71 after.

| Instrumented measure | Before `76e1b28fe` | After `a9f3173df` |
| --- | ---: | ---: |
| Preview, s | 32.314 | 87.125 |
| Sections, s | 4.526 | 4.599 |
| Level pass planning, s | 13.163 | 28.326 |
| Links and audit, s | 10.516 | 41.346 |
| Prepared audit alone, s | 7.332 | 24.447 |
| Horizontal cut heights | 8 | 44 |
| Planned fixed-axis moves | 21,471 | 80,718 |
| Released lines | 21,489 | 80,736 |
| Decoded motion, s | 1382.896 | 4227.218 |
| Controller model, s | 875.996 | 3090.324 |
| Remaining stock, mm³ | 300,265.195 | 295,556.671 |
| Maximum excess, mm | 7.811 | 2.632 |
| `NoCertifiedArrival` total area, mm² | 433.366 | 0 |

The adjacent results used identical effective feed, spindle, depth and
engagement settings. Both posted with complete replay, no holds, zero
sampled gouges and zero collisions. The post-#531 run removed 4708.524 mm³
more material. The later pre-traversal revision `9da9ea59d` planned in
68.378 s with instrumentation and left 295,556.627 mm³, within
0.044 mm³ of the #531 result. Its program differs by 859 lines and 28.336
decoded seconds. The recorded increase came with an entry that let the
planner clear additional levels. The adjacent snapshots establish the
change in work and the dominant added stages for this input.

Reproduce these rows with the same first-open driver and
`CHIPWISE_CAM_TIMINGS=1 CW_FIRST_OPEN_VERIFY=1`. The extra coverage
and path diagnostics execute after the timed plan call. The old and
pre-#531 normalized path SHA-256 is
`0a5432c5a54542d20e42b6b4213e1f15349829e4c2f9f9eecd2beb657a2e74ed`.
The released text SHA-256 directly after #531 is
`b4531cfbb2033a9f7b4e5da87b2d04310b6361148b2984c716b0275839c38953`.
Raw logs in the first-open result directory are
`detail-older-history.log`, `detail-mid-history.log` and
`detail-531-history.log`.

## Frozen tangent-entry qualification

The candidate is `5ba1acc2b1323bfc168eb1d4a147d2fb7be715e9`.
Both NixOS build slots matched the candidate bytes for
`cam/spikes/s5-front/src/native.rs`, `native/drive.rs`,
`native/drive/lead.rs`, `polygon_flow/guided.rs`, and `section.rs`.
The copied research driver had SHA-256
`e8d86475d08741739c7bb7e947e37f0658e8e8ee572b6f29b909178d6156550d`.
Each case used the same STEP, blank, cutting recipe, tool, work frame,
tolerance and replay pitch as its LevelFirst control. The candidate used
DepthFirst. The wide and explicit mold controls came from the frozen
`378d55736` run. Rounded and calculated mold controls were measured on
`aee85eaea`. Each run used two Rayon workers.

| Case | LevelFirst lines / decoded s / controller s | Candidate lines / decoded s / controller s | LevelFirst → candidate crop excess, mm³ |
| --- | ---: | ---: | ---: |
| Mold, 6 mm maximum stepdown | 104,057 / 5470.511 / 3989.109 | 104,057 / 5470.511 / 3989.109 | 592.459 → 592.459 |
| Mold, calculated 10.5 mm maximum stepdown | 79,877 / 4198.882 / 3067.959 | 79,877 / 4198.882 / 3067.959 | 589.059 → 589.059 |
| Rounded draft | 77,062 / 3790.143 / 2354.002 | 77,062 / 3790.143 / 2354.002 | 396.668 → 396.668 |
| Wide draft | 38,191 / 1739.975 / 772.581 | 25,788 / 1167.048 / 528.570 | 261.312 → 257.968 |

The explicit mold reached the coverage check on slab 18, where the
archived DepthFirst run encountered an uncertified arrival. Both mold recipes
refused coverage at chart Z−10.514 and Z−7.943 in slab 18, and at
Z−12.514 and Z−11.943 in slab 41. The rounded draft refused both slab
27 targets at Z−13.513 and Z−10.350. These three cases reproduced their
LevelFirst released text, live ray intervals, crop CSVs and typed gaps.
All four cases released with complete stock chains and zero holds,
gouges, collisions or omissions. Sampled engagement matched LevelFirst
exactly on both molds and the rounded draft. Of the mold crop samples,
2286.284 of 2362.159 cut seconds (explicit) and 1821.683 of 1878.741
(calculated) were unresolved. Those samples provide limited evidence
about the engagement peaks.

The wide draft still accepted slab 22. Its release, live ray intervals,
crop and global voxel CSVs, typed gaps and engagement samples are
identical to archived DepthFirst. Against LevelFirst, 31 excess voxels
were added (0.248 mm³) and 449 removed (3.592 mm³). Every added centre
was within 0.1 mm of the baseline voxel envelopes, and the analytic
cone and floor check found no unsupported new excess beyond leave and
tolerance. Whole-setup excess changed from 5340.976 to 5337.632 mm³.
The controller model estimates motion under its configured model.
[Wide draft comparisons](traversal-acceptance.md)

Logs and registered CSVs are under `/tmp/cw-mold604-tangent-qual` on
NixOS. Recorded plan wall times were 144.846 s for the explicit mold,
104.484 s for calculated mold, 60.837 s for rounded draft and 14.823 s
for wide draft. These single-run measurements include planning
diagnostics and build-slot contention. The LevelFirst controls use
different traversal work and were run earlier on the shared host.
