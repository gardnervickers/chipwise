# Spike S5: front-following adaptive clearing on Bracket

Status: spike, branch `claude/project-thread-awezl5`. Nothing here is meant for main.

## Verdict

**The gate fails.** The front-following pattern removes the jerky
station-return behaviour. It keeps engagement near the aim with fewer lifts.
It leaves about 2.5 times more reachable residue and takes longer to plan
than today's kernel.

| Gate | Before → after | Result |
|---|---|---|
| In-cut reversals = 0 | 57 → 4 (2 each on levels 3 and 4, at the right-hand corner) | **fail** |
| Short passes at least halved | 2417 → 10; short-run time 76 s → 2 s | pass |
| Est. cycle time down ≥ 20 % | 828 s → 399 s (−52 %) | pass, but partly bought by leaving stock and cutting less air (see residue) |
| Residue no worse | reachable 46 → 114 mm²; total 1242 → 1402 mm² | **fail** |
| Engagement p95 within 5° of aim (45.6°) | 44.5 → 47.5° overall; worst level 49.5° (+3.9°); max 50.0° (< 1.10 × aim = 50.1°) | pass |
| Plan time no worse than today's kernel | kernel 3.8 s for the whole op (test profile, opt-level 2); spike 5.6 s summed over levels (release, single-threaded); levels 0–1 take about 2 s each | **fail** |

Station returns, measured as a planar fed link followed by a turn above 148°,
went from 794 (56.7 s) to 4 (1.3 s). Lifts went from 424 to 183.
Counter-flow stayed at 0 % in both. The 1.25 × finishing allowance went unused
(0 mm).

Reference bar from the brief: today on Bracket at b6336b00, short runs took
106 s, station returns 21 s, and there were about 300 retract groups. Another
open-source planner managed 10–36 reversals and 19–50 lifts. The spike's 4
reversals and 183 lifts are measured on 7 levels. Its lift count is higher
than that planner's.

## Images

The three mid-to-late levels where today's path has the most in-cut reversals
are 3, 4 and 6:

- `bracket-level-3-before-after.png`
- `bracket-level-4-before-after.png`
- `bracket-level-6-before-after.png`
- every level, single: `before/level-<n>.png` and `after/level-<n>.png`

What the "after" images show, plainly:

- Long one-way climb passes along the faces replace hundreds of short
  fragments and fed station returns.
- Some corner roll-in and roll-out arcs cross each other, mainly on levels 4 and 6
  at the corners. The two remaining reversals on levels 3 and 4 sit at the
  right-hand end.
- Levels 0 and 1 cut the top and bottom faces in repeated short segments
  (passes 48–52 and 57–61) with a lift between each. That is most of their
  50 lifts.
- Residue is left at the corners and along the walls, wherever no admissible
  continuation was found. The enclosed slots on levels 0 and 1 are uncut in
  both plans.

## Per-level metrics (before → after)

All numbers come from the standalone evaluator in `cam/spikes/s5-front`. It is
independent of both planners: R/64 raster, 0.5° forward-arc probes, and the
s2 motion model (3000 mm/min cut and link, 12000 rapid, 2000 mm/s²,
0.02 mm corner tolerance). The before path also has camcheck `CuttingQuality`
and `CycleSplit` in `before/before-camcheck.json`; that file has 0
wrong-direction moves and 194.7 mm of balanced engagement. Full per-level data
is in `metrics.json`.

| Level | Rev | Stn ret | Stn ret s | Short | Short-run s | Passes | p95 ° | max ° | <½ aim | Lifts | Reach. residue mm² | Total residue mm² | Cut mm | Link mm | Est. cycle s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 0 | 10 → 0 | 169 → 2 | 10.5 → 0.7 | 455 → 2 | 13.1 → 0.3 | 488 → 70 | 45.0 → 47.5 | 49.5 → 50.0 | 18% → 26% | 107 → 50 | 17.3 → 31.7 | 539.3 → 570.4 | 2649 → 2743 | 657 → 459 | 128.8 → 107.4 |
| 1 | 13 → 0 | 186 → 2 | 12.6 → 0.7 | 468 → 2 | 12.8 → 0.3 | 502 → 70 | 45.0 → 47.5 | 49.0 → 50.0 | 19% → 26% | 87 → 50 | 15.0 → 31.7 | 333.0 → 366.4 | 2663 → 2743 | 1065 → 459 | 146.6 → 101.8 |
| 2 | 6 → 0 | 57 → 0 | 5.9 → 0.0 | 322 → 1 | 15.0 → 0.1 | 361 → 32 | 44.0 → 47.5 | 49.0 → 50.0 | 54% → 17% | 62 → 28 | 14.0 → 30.2 | 326.1 → 343.0 | 2604 → 1188 | 1186 → 51 | 140.0 → 45.4 |
| 3 | 12 → 2 | 91 → 0 | 6.6 → 0.0 | 357 → 0 | 8.8 → 0.0 | 379 → 18 | 45.0 → 48.5 | 49.0 → 49.5 | 28% → 11% | 58 → 13 | 0.0 → 7.7 | 11.5 → 41.4 | 1449 → 1327 | 1355 → 16 | 116.6 → 39.3 |
| 4 | 8 → 2 | 101 → 0 | 9.1 → 0.0 | 397 → 0 | 10.8 → 0.0 | 422 → 18 | 44.5 → 48.5 | 49.0 → 49.5 | 30% → 11% | 56 → 13 | 0.0 → 7.7 | 10.9 → 41.4 | 1560 → 1327 | 1676 → 16 | 135.3 → 40.9 |
| 5 | 3 → 0 | 53 → 0 | 4.3 → 0.0 | 213 → 5 | 8.5 → 1.2 | 231 → 26 | 44.5 → 49.5 | 49.0 → 50.0 | 65% → 28% | 39 → 20 | 0.0 → 0.9 | 2.0 → 8.4 | 1404 → 594 | 1126 → 124 | 103.1 → 31.9 |
| 6 | 5 → 0 | 137 → 0 | 7.8 → 0.0 | 205 → 0 | 7.1 → 0.0 | 217 → 15 | 43.5 → 39.5 | 47.0 → 50.0 | 46% → 16% | 15 → 9 | 0.0 → 3.5 | 18.9 → 31.3 | 922 → 924 | 687 → 12 | 57.7 → 32.7 |

Levels 3 and 4 give identical "after" paths because their sections match.
The kernel's paths for them differ. On levels 2 and 5, about half of the
"before" cutting was in air (47 % and 54 %), which explains most of their
drop in cut length.

Spike plan time per level, in ms: 2035, 1854, 306, 391, 394, 238, 379. The
kernel reports one time for the whole op, 3793 ms. Section preparation alone,
where recorded, takes 23–195 ms per level.

Definitions:
- In-cut reversal: a heading change over 148° within two tool radii of cutting
  path, including across a link shorter than two radii.
- Station return: a fed planar link followed by a turn over 148° into the next
  cut. Its time covers the link plus the first 2R of cut.
- Short run: a Cut run shorter than D that removes less than 0.12 R³.
- Tight turn: a three-point radius below R with at least 8° of heading change.
- Lift: a Retract/Rapid group. The evaluator counts these per level, including
  moves between levels, so its numbers are not directly comparable with the
  project's retract-group count.

## Method as built

1. **Dump** (`crates/chipwise-cam/src/engine/roughing/tests/section_dump.rs`,
   `#[ignore]`). A test-only copy of `roughing::Planner` wraps the level
   family in a recorder, which captures each `section()` and floor section.
   The test asserts that the copy's toolpath equals the stock planner's. It
   then writes `target/s5/bracket/level-<n>.json` with the section regions,
   flattened at 0.01 mm, and today's path in chart coordinates. Bracket's
   default roughing op has 7 levels, 2 of them supplemental floors. Tool
   R = 6 mm, stepover 1.8 mm, aim 45.6°.
2. **Planner** (`cam/spikes/s5-front/src/plan`, deterministic,
   single-threaded, one parameter set for every level):
   - Fields: an exact separable distance transform of remaining material and
     signed centre-domain clearance, at a pitch of min(R/16, stepover/3).
     After each pass the field is updated only in a band around the sweep.
   - Passes trace the (R − a) contour with marching squares, oriented so
     material is on the right (climb).
   - Engagement control: a(s) is seeded from front curvature, then given 3
     feedback steps against a forward-arc gauge, then smoothed. Strip widths
     are evened out along the field gradient.
   - Every chord is checked before it is committed: legal centre, at most
     1.10 × aim, material on the right. A failed chord falls back to a smaller
     stepover, then an open-edge rail, then a wall pass. If all of those fail,
     the planner records a gap with its location and reason.
   - Links stay down only through a disc cleared with 0.05 mm margin;
     otherwise the tool lifts.
   - Recorded enclosed entries are replayed with their original motion kinds.

Work budgets are counted in iterations and candidates, never in wall clock.
Two runs gave identical paths, gaps and metrics. I re-checked levels 0, 3
and 6 independently.

## What failed or was faked

- Bracket never used several parts of the brief: spirals (0 revolutions),
  reused enclosed entries, trochoids and progressive corner arcs. Spiral
  blending and entry reuse are covered only by synthetic unit tests. Bracket's
  roughing levels are all open rings around a rectangular part, so the closed
  and enclosed cases went untested.
- Gaps recorded per level: 81, 67, 16, 67, 67, 14, 64. Most are tagged "stock
  remained below the planning raster resolution or outside the admissible
  domain". The next largest group is "no admissible continuation at the
  minimum stepover", 8–16 per level. The corner and wall residue comes from
  that second group.
- The "facing fronts give the strip to one front" rule is approximated by
  candidate ordering. It has no explicit strip ownership.
- The 1.25 × finishing allowance was never needed. The fallbacks left stock
  instead, which is the main reason residue got worse.
- The plan-time comparison has an apples-to-oranges element. The kernel
  figure covers the whole operation in the test profile. The spike runs in
  release, single-threaded, with no reuse between levels.

## Reproduce

```sh
XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache RUST_TEST_THREADS=6 \
  nix develop -c cargo test -j 6 -p chipwise-cam --lib s5_bracket_section_dump -- --ignored
cd cam/spikes/s5-front
nix develop -c cargo build --release --offline --locked -j 6
target/release/s5 plan ../../../target/s5/bracket out/run2
target/release/s5 compare ../../../target/s5/bracket out/run2
```

---

# Iteration 2 (continuous rings, residue, leads, fair timing, Manifold and Mold)

Results and images: `s5/iter2/<sample>/` (paired before/after PNGs and `metrics.json`; for
Bracket also every after level), plus Codex's full run report with gap coordinates in
`s5/iter2/report.md`. Plan times are now fair: the kernel and the spike are both timed per
level in release on one thread. The kernel figure is a separate production-chain run per
level and excludes inter-level transitions.

## Changes
- Rings: the iteration-1 split came from the nominal 1.8 mm cut overshooting the wall offset
  on faces with about 1.66 mm of stock. Centre-domain clipping then rejected 117 of 589 chords
  on Bracket level 0, and the minimum-radius guard broke the remaining pieces at the corners.
  Faces now advance independently and outside corners are rounded.
- Spiral laps are used only while ≥ 50 % of aim holds over ≥ 90 % of a revolution. After
  that, the remaining strip is cleared with evenly spaced one-way climb passes and down-links
  through cleared stock. A first attempt that kept full laps tripled cut length: median
  engagement 6°, see checkpoint commit 2818cca8.
- A continuous final wall contour, a `crossing_leads` metric, and field updates limited to
  the sweep band. The spike plan time on Bracket levels 0–1 fell from about 2.0 s to about
  0.35 s.

## Gate per sample (before = today's kernel)

| Gate | Bracket | Manifold | Mold |
|---|---|---|---|
| In-cut reversals = 0 | 57 → 0 ✓ | 627 → 0 ✓ | 298 → 0 ✓ |
| Short passes at least halved | 2417 → 0 ✓ | 5659 → 7 ✓ | 2648 → 12 ✓ |
| Est. cycle down ≥ 20 % | 828 → 411 s (−50 %) ✓ | 1288 → 255 s (−80 %), only because pockets are not cut | 878 → 1301 s (+48 %) ✗ |
| Residue no worse | reachable 46.2 → 40.2 mm², no level worse ✓ | 954 → 12,597 mm² ✗ | worse on base levels 3, 11, 12, 13 ✗ (see note) |
| p95 within 5° of 45.6° aim | 46° ✓ | 43° ✓ | 46.5° ✓ |
| Plan time no worse | 3.28 → 1.28 s ✓ | 4.37 → 1.57 s (meaningless, little is cut) | 6.58 → 10.36 s ✗ |
| Lifts | 424 → 13 | 340 → 42 | 375 → 892 ✗ |
| Crossing leads | 1025 → 0 | 4337 → 0 | 1449 → 0 |
| Finishing allowance (1.25×) used | 0 % | 0 % | 0 % |

**Bracket passes the whole gate.** It still has 6 station returns in the left notch, and
13.4 mm² is left there on each of levels 0–2. Level 6 runs light (p50 20.5°).
**Manifold and Mold fail.**

## What breaks (Manifold, Mold)
- **Enclosed pockets are not cleared.** The Manifold pockets around the island on levels
  0–7 stay uncut: about 1,684 mm² per level near (33.8, 38.5). The 12 reused helix entries
  leave only their footprints, 16 floor-entry sequences exceed the engagement ceiling, all
  16 trochoid proposals fail (ridge geometry, entry clearance or right-side engagement), and
  no spiral revolution is completed from an entry. This is the case the user's complaint is
  about: today's path has 96–123 reversals per pocket level. The spike does not solve it yet.
- **Mold.** Open regions clear with clean parallel climb passes (level 11 left side), but:
  - a wedge between the centre island and the right region stays uncut: 1,201 mm² near
    (47.4, 40.1) on level 11, plus 228 mm² around the oblong slot;
  - level 12 leaves 400 and 427 mm² on the island flanks;
  - every one-way pass returns with a lift instead of a down-link, giving 892 lifts;
  - all 38 trochoid and 56 corner-arc proposals were rejected.
- **Mold comparison is partly not like-for-like.** Its "additional" levels (0–2, 4, 5,
  7–10) are the kernel's sloping-pocket refinement steps. They clear only locally, so the
  dumped section's removable region overstates what the kernel means to cut there: before
  ≈ 5,400 mm² of "residue" each. The spike clears much more on those levels, which explains
  most of Mold's +48 % cycle time. Only base and floor levels 3, 6, 11–13, 15 and 16
  compare fairly; on those the spike leaves more residue on 3, 11, 12 and 13.
- **Today's 180° maximum** on Manifold and Mold comes from the kernel's ramp and helix
  entries, which the evaluator scores as cutting.

## Approximated
- Kernel per-level time comes from separate production-chain runs per level. Work shared
  between levels and the moves between levels are excluded.
- "Give a strip to one front" still comes from candidate ordering.
- Return lanes are the shortest verified among a finite set of tested lanes.
