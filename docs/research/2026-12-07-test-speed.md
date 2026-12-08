# Chipwise test speed: where the time goes and how to get it to minutes

Informs [#140](https://github.com/gardnervickers/chipwise/issues/140) (tests on small coupons, whole suite under 5 minutes), [#9](https://github.com/gardnervickers/chipwise/issues/9) and [#76](https://github.com/gardnervickers/chipwise/issues/76). Gardner chose the coupon route the same day; the rules are in AGENTS.md under Tests.

2026-12-07. Measured on the NixOS box (5950X, 32 threads, shared, load 35 to 110 all day) against main
25b19597 through 7d5468c7. Every number says how it was obtained: **measured** (I ran it or read it from
a lane log), **derived** (arithmetic on measured numbers) or **guess**.

## Third addendum, same night: two full checks after the conversions

Corrected. The first version of this section said the CAM acceptance fast tier had slowed to 317 s
and now set the suite's time. That was my own setup: in run 1 I exported `RAYON_NUM_THREADS=2` for
the whole of `check.sh`, which throttled the acceptance run to 2 threads. The gate never does that.
Run alone at each product landing of the evening, the slowest acceptance case
(`coupon/turbine-blade/ball4`) took 31 to 57 s, 31 s on main 841851ab. `scripts/check.py` now gives
the acceptance step a thread count of its own, so a caller's setting cannot do this again.

Two full `scripts/check.sh` runs through the shared build tree (measured; one run each; 16 test
slots with 2 planner threads; test binaries built beforehand, so no compile time is counted). The
full gate had been on hold since 18:24, so these are the first since.

| | Run 1, 22:15 | Run 2, 23:12 | Lane's gate at 12:20 |
|---|---|---|---|
| Main | 841851ab | ac83ccec | 25b19597 |
| Box load (32 threads) | 15 to 25 | 33 at the start, 55 to 62 at the end | not recorded |
| check.sh wall clock | 318 s, invalid: set by the throttled acceptance lane | 447 s | 254 s |
| Rust tests | 250 s | 443 s | 252 s |
| Rust tests, summed per-test time | 3,180 s over 2,053 tests | 6,466 s over 2,054 tests | |
| Python tests | 145 s | 314 s | 174 s |
| CAM acceptance fast tier | 317 s (throttled to 2 threads) | 141 s | 99 s |
| Slow tier, outside the suite | 45 tests | 45 tests | 92 tests |

What they show:

- There is no valid whole-suite time under the cap yet, and none over it that can be trusted.
  The same tests took twice as long in run 2 as in run 1 because the box was twice as busy.
  If run 1's acceptance lane had taken the 141 s it took in run 2, its wall time would have
  been the Rust lane's 250 s (derived, not measured). A quiet-host run is still owed.
- The Rust lane sets the suite's time. At a load of 15 to 25 it takes the same 250 s as at midday,
  with 47 fewer tests on the slow list.
- Main is red on the full check, in both runs. The CAM acceptance diff fails on one exact
  metric: `coupon/helical-groove/ball4`, mutation `reverse-radial-tool-axis`, collisions 966
  before and 965 now. Running that case at each landing since the last full gate (494fb2c8)
  puts the change in a781a412, the one-validator landing; its owner is checking it.
- In run 1, 142 gate tests were over the 5 s budget and held 2,680 s of the 3,180 s: 83 over
  10 s (2,287 s), 22 over 30 s (1,175 s) and 5 over 60 s. chipwise-cam-server has 78 of the 142
  (1,685 s) and chipwise-cam 36 (561 s). In run 2 the same suite showed 214 over 5 s and 29
  over 60 s, which is the load again. The list in
  [2026-12-07-gate-tests-over-budget.tsv](2026-12-07-gate-tests-over-budget.tsv) is run 3's.
- Neither timed check in `scripts/suite_rules.py` can be switched on yet. Both are written not
  to fail above a load of 32, which is what run 2 was.

Run 3, 01:28 EST on 2026-12-08, main bb56bfe8, box load 28 at the start and 42 at the end, the
acceptance lane unthrottled (measured; one run): wall clock 254 s, Rust tests 252 s (2,071
tests, 3,700 s of test time), Python tests 181 s, CAM acceptance 116 s with no failing change.
That is under the cap, at the load the gate host usually has. It is not a verdict, because the
run was red: seven Rust tests and one Python test failed, all from changes that landed on
targeted tests while the full gate was on hold. 167 gate tests were over 5 s (3,192 s), 88 over
10 s, 31 over 30 s and 11 over 60 s; the table beside this note now holds this run's list. A
wait of 95 minutes for a load under 10 never found one (lowest 15.9, median 29), so a quiet-box
run does not exist.

Not measured: preflight and the plan budgets (`scripts/timing.sh`), which the lane runs around
`check.sh`; the slow tier; a quiet box.

## Second addendum, same evening: the same jobs on a quieter box

The first coupon measurement below was taken at a box load of 70 to 104 on 32 threads, and it
overstated every time. In the evening the load fell to 12 to 19 and I ran the default job on each
coupon and each sample again through the server (measured; one run each, 2 planner threads, one job
at a time, ci build, branch claude/project-thread-lil5ld at f4089aae). "Before" is the number this
note gave earlier in the day; for the samples it is the sum of the three columns under "Inside one
slow test".

| Part | Plan and verify, quieter box | Before |
|---|---|---|
| 25.4 mm cube fixture | 1.2 s | 4.4 s |
| 40 x 30 x 10 plate with one drilled hole | 1.0 s | 2.8 s (load about 330) |
| 36 x 26 plate with a step and rounded corners | 1.7 s | 8.5 s |
| 40 x 30 x 30 block | 1.7 s | 8.4 s |
| 40 x 30 plate with a closed pocket | 2.3 s | 8.0 s |
| two-sided plate, a pocket on each side | 7.0 s | 22.4 s |
| plate with four holes | 10.7 s | 45.2 s |
| 30 mm block with a 3 mm spherical cap | 46.9 s | 166.3 s |
| bracket sample | 34.7 s | 74 s (4 planner threads) |
| manifold sample | 97.3 s | 245 s (4 planner threads) |
| mold sample | 248.0 s | 376 s (4 planner threads) |

Posting the planned job took 0.00 to 0.42 s in every case.

What this corrects in the first addendum and in the short answer:

- A server test that plans a simple coupon once takes one to two and a half seconds on a box that
  is not overloaded. "Even the cube costs about 4 s" was the load, not the cube. The two server
  tests written for #140 since then run in 0.8 s (cube) and 1.5 s (drilled plate, which plans three
  times) at this load; the cube test took 6.7 to 9.8 s when it was written.
- Small parts are still not enough for hole patterns (10.7 s, one hole operation dominates, #147),
  for two-sided parts (7.0 s) and above all for surface finishing (46.9 s for a 3 mm cap). Those
  checks belong below the server or wait on the planner (#76).
- The samples: one default plan of each, run side by side, is 248 s of wall time for the mold at 2
  planner threads. The 5 minute cap can hold that only if the three sample tests start first and
  everything else finishes alongside them. It leaves no room for a second plan of the mold.
- The lesson for every number in this note: single timings on this box were off by 1.5 to 5 times
  with load, and coupons were inflated more than samples. Ratios between runs taken at different
  loads, including the "4 to 40 times" and "2.2 times" in the first addendum, are not reliable.

Not measured: the whole suite. The full gate has been on hold since the evening, so there is no
gate time yet for the state of main after the first conversions.

## Addendum, same day: the first coupon measurement

Written after the note below was delivered. It corrects the estimate for item 1 in "What to adopt".

I generated five coupons with pythonocc and ran the default job on each through the server (one run,
2 planner threads, box load 70 to 84, measured). The coupons and the script that writes them are in
`cam/fixtures/coupons/`.

| Coupon | Plan and verify | Planning | Largest operation |
|---|---|---|---|
| the existing 25.4 mm cube fixture (separate run, same settings) | 4.4 s | 2.9 s | 4 operations |
| 40 x 30 plate with a closed pocket | 8.0 s | 5.6 s | rest roughing 3.6 s |
| 36 x 26 plate with a step and rounded corners | 8.5 s | 4.8 s | roughing 2.6 s |
| two-sided plate, a pocket on each side | 22.4 s | 15.7 s | 15 operations, none over 3.6 s |
| plate with four holes | 45.2 s | 39.3 s | one hole operation 31.5 s |
| 30 mm block with a 3 mm spherical cap | 166.3 s | 133.5 s | parallel finish 58.1 s, waterline 46.1 s |
| 40 x 30 x 30 block (separate run, box load about 104) | 8.4 s | not split | 4 operations |

What the default job did on each coupon, beyond the time (one run each; filed as issues for their
owners, none investigated):

- Pocket plate, and the top pocket of the two-sided plate: the pocket wall finish is proposed and then
  switched off, "No admissible entry, lead-in or link reaches this piece" (#148).
- Stepped profile plate: a floor rest roughing operation is proposed for stock regions as small as
  0.03 mm², generates no pass and is switched off (#149).
- Plate with four holes: verification blocks the job with three "Cutter contacts stock during a
  rapid" findings on two hole operations (#146), and a third hole operation takes 31.5 s to plan
  (#147).
- 30 mm block: the outside profile stops at Z-25 with one setup and no flip, so the bottom band of the
  wall is left with no note saying so (#150). With acetal the profile finishes in one springless pass
  at that full 25 mm.
- Readiness is "incomplete" on every coupon and on the cube.

The tests that already use the 25.4 mm cube say the same: of 61 in the gate, 5 run in under 3 s, 33 in
3 to 10 s, 16 in 10 to 30 s and 7 in over 30 s. The three that add a parallel finish to the cube take
24 to 49 s.

What this changes:

- Even the cube costs about 4 s through the server for one plan and one verification, so a server
  test that plans once sits at the edge of "a few seconds" on this box.
- A small part cuts a prismatic plan by roughly 4 to 40 times against a sample part (5 to 16 s here,
  61 s for the bracket and 232 s for the manifold in the earlier run; the two runs differ in load and
  thread count, so the ratio is rough). It does not bring a server-level test to a few seconds.
- For 3D surface finishing a small part gives little: 2.2 times for the whole job (166 s against 371 s
  for the mold), and 1.2 to 2.8 times per operation. The parallel finish on the 30 mm cap took 58 s
  against 165 s and 67 s for the two on the mold, and the waterline 46 s against 65 s. Planning cost
  there does not scale down with part size. The cause is not investigated.
- The "4 to 12 times" guess for item 1 assumed a converted test would cost what a cube test costs.
  For surface-finishing tests that was too high.
- Reaching a few seconds per test also needs tests below the server (a planner on a coupon with only
  the operation under test; a post fed hand-built moves) and a planner that is faster on small inputs
  (#76). Whether the whole suite then fits in 5 minutes is not known.

## Short answer

1. The time is toolpath planning of the three sample parts, repeated in at least 68 tests (50 in the
   slow tier and 18 in the gate by a scan of the server test sources; helpers hide more). It is not
   compile time, test harness overhead or scheduling. One slow test run alone spent 93% of its 696 s
   inside the planner (measured).
2. The slow tier costs about 30,000 CPU-seconds, a little over 8 core-hours (measured for 81 of its 93
   tests). No scheduling of that much work fits in a few minutes on one or two machines.
3. Scheduling and hardware get the slow tier from about 115 minutes to somewhere between 30 and 45
   (the shop Mac figure is the lane's measurement; the rest is derived). Reaching a few minutes needs
   roughly nine times less work. Two things can supply that, and they multiply: the planner gets
   faster, or the tests stop planning whole sample parts dozens of times.
4. Every CAM library I read that has a fast suite takes the second route: behaviour is tested on coupons a
   few centimetres across with a known answer, and whole parts are not planned per commit. In our
   own gate, a server test on a cube takes 7 s (median) and one on a sample part takes 83 s (measured).
5. The planner route is already your goal in #76 (bracket 5 s, mold and manifold 20 s). I measured
   61, 232 and 355 s, so the targets are 12 to 18 times faster. Meeting them would cut the slow tier
   about 4 to 7 times with no test changed, and the first milestone (every sample under 60 s) about
   3 times (derived).
6. The test route: move behaviour assertions to coupons, keep one acceptance test per sample that
   plans it once, and share that plan. Estimated 4 to 12 times less slow-tier work (guess; the table
   under "What to adopt" says what it rests on). It does not wait on the planner work.
7. Recommendation: do the changes that alter no assertion now, convert the expensive tests whose
   check plainly does not depend on the part, and measure again after the under-60 s milestone
   before converting the rest.

## Where the time goes

### Gate (blocks every landing), about 7 minutes on NixOS

| Step | Time | Source |
|---|---|---|
| Preflight (build check, 43 contract tests, Node tests) | about 2 min, 20 to 40 s when nothing rebuilt | lane logs |
| check.sh wall clock | 254 s | lane log 20261207-122001 |
| of which Rust tests (1,907 tests, 16 slots) | 244 and 330 s | two green lane runs |
| of which Python tests (runs alongside) | 174 s | same log |
| of which CAM acceptance fast tier (alongside) | 99 s | same log |
| Gate plan budgets | 93 s | same log |

The Rust step is already well packed: 4,880 s of test time ran in 330 s, 14.8 of 16 slots busy on
average (measured from one run's report). It is concentrated: 1,603 tests under 1 s are 2% of the
time, and 47 tests of 30 s or more are 60%. Those 47 plan whole jobs, mostly through the server.

### Slow tier (after merge), 115 minutes per cycle on NixOS

Lane's run on b5e0c037, both halves back to back (measured, from its logs):

| Part | Time |
|---|---|
| Half 1: build in its own target directory | 233 s |
| Half 1: 53 tests | 2,617 s |
| Half 1: plan budgets, with one retry | 740 s |
| Half 2: 40 tests | 3,055 s |
| Half 2: plan budgets again | 311 s |
| Total | 6,959 s (116 min) |

I sampled CPU for every slow-tier test process during that run (5 s polling of /proc, read-only):

- About 30,000 CPU-seconds for 81 of the 93 tests. The 12 I missed finished in the first six minutes
  of half 1, before the sampler started.
- With 4 slots of 4 planner threads each reserved (16 threads), 4.8 cores were busy on average.
  A test with 4 planner threads uses about 1.6 cores.
- The top 5 tests are 26% of the CPU, the top 20 are 63%, the top 40 are 84%.
- Three server test binaries hold 82% of it: api 16,700 CPU-s, the server's own unit tests 4,800,
  proof_consistency 3,000.
- The longest single test took 28 minutes of wall clock (2,425 CPU-s, 8.1 GB). Nothing can finish the
  tier faster than its longest test.
- Tests with "mold" in the name are a third of the CPU.

The ranked per-test list is in [2026-12-07-slow-tier-cpu-by-test.tsv](2026-12-07-slow-tier-cpu-by-test.tsv).

### Inside one slow test

`default_sample_jobs_generate_every_enabled_operation`, alone, 4 planner threads (measured, one run):

| Sample | STEP and outline | Planning | Verification |
|---|---|---|---|
| bracket | 1.9 s | 61 s | 10.7 s |
| manifold | 3.3 s | 232 s | 9.3 s |
| mold | 5.2 s | 355 s | 15.7 s |

In the mold plan, two parallel-finish operations (165 s and 67 s) and one waterline finish (65 s) are
84% of the planning. In the manifold plan it is roughing (55 s) and three rest-roughing operations
(43, 31, 13 s).

A second test that edits a bracket job twice: the first, unedited plan is 44 to 49% of its planning
time and the two replans are the rest (measured, four runs).

### Compile

A cold build of all 193 test binaries took 10 min 10 s at 8 jobs (measured). Warm, the gate's build
step is under a second. Compile is not where the time is, except that the slow tier built a second
copy in its own directory (233 s above).

## What I checked and ruled out

- **More planner threads per test.** Going from 1 to 4 threads cut one bracket test's wall time by
  somewhere between 1.2 and 2.2 times and did not change its CPU within noise (measured, two runs
  each). The planner is partly serial.
- **Bad packing in the gate.** It is at 14.8 of 16 slots.
- **Red batches.** At midday 4 of the last 40 batches had gone red and only one needed repeat runs
  (measured from the lane's queue log). Not a large cost.
- **Trusting single timings.** The same test on the same code varied 1.5 times in wall time and 25%
  in CPU with box load. Every comparison below is paired and repeated, or stated as CPU.

## How other CAM libraries test

Sources read directly (the vendored camlib, and fresh clones of the others). Counts are measured from
the source trees. I ran only camlib's suite; the others' run times are not measured.

| Library | Tests | What the input is | What is asserted | Whole parts per commit |
|---|---|---|---|---|
| camlib (our vendored engine, Rust) | 546 Rust tests, 448 Python tests | Geometry written in the test: a two-triangle slope, rectangles, a frustum, a hemisphere. 33 fixture files, 1.9 MB in total, most 2 to 30 KB | An independent closed-form answer sampled on a grid; "every stock cell and whole column preserved"; rotate the job and the cuts must be the same set; bad input must fail by name | None. No ignored tests either |
| FreeCAD CAM | 2,274 test methods in 140 files | 11 small documents, 17 to 267 KB. The adaptive kernel tests draw a 50 mm rectangle in code | Cleared area against a formula with a derived tolerance; path properties; posts get hand-built moves and are compared with short expected strings | None found |
| PrusaSlicer (slicer, the largest comparable suite) | 415 cases | A 20 mm cube and similar small meshes | Counts, order and direction of generated loops | Mostly not. A few real meshes, the largest 2.5 MB |
| Fabex (Blender CAM) | 10 cases | Scenes up to 84 MB | Whole-file G-code comparison against 51 reference files up to 5 MB | Yes, and that is the whole suite |
| PyCAM | 25 test functions | Geometry utilities and importers | Unit checks | Nothing at toolpath level |
| OpenCAMLib | No suite | Example scripts run once in CI as a smoke test | Nothing | No |
| libactp, Kiri:Moto | No automated tests found | | | |

camlib's whole Rust suite, built from our vendored copy, ran in 96 s and 214 s of wall time (measured,
two runs, one test binary at a time, box load 46 to 68) and about 160 CPU-seconds. 542 of its 546
tests passed against our patched copy; I did not look into the 4 that failed. No test took a minute
and the slowest test file took 27 s. That is about 0.3 CPU-seconds per test, against more than 300
for a Chipwise slow-tier test.

What the three with real suites have in common:

- **Coupons with a known answer.** The part is small enough that the right result can be computed
  independently, so the test proves correctness instead of pinning yesterday's output.
- **One fixture, many tests.** FreeCAD opens one 21 KB document once per test class and 26 adaptive
  tests share the job.
- **Posts tested apart from planning.** camlib decodes the emitted NC with an independent interpreter
  per controller; FreeCAD feeds posts hand-built moves. Neither plans a whole part to test a post.
- **Invariants over goldens for geometry.** Golden files are small (camlib's NC goldens are 160 to
  281 bytes) and reserved for formats.
- **What they leave out.** None of them runs a real part through plan, simulate and post on every
  commit.

Chipwise by the same lens: at least 50 slow-tier tests and 18 gate tests plan a sample part to check
one behaviour. Examples from the top of the CPU list:

- `mold_default_job_posts_planned_cross_finish_spindle_speed` plans the whole mold (about 6 minutes
  of planning in my run) to compare one operation's posted spindle speed with its planned value. 496 CPU-s.
- `manifold_and_mold_suggested_targets_are_accepted_back` runs two samples in one test function.
  2,425 CPU-s and the 28 minute floor.
- `lab_export_is_deterministic_and_keeps_canonical_sources` runs the whole fast acceptance export
  twice, which the gate has already run once. 1,474 CPU-s.

## What to adopt, with estimated savings

"Fidelity" says what changes about what is asserted.

| # | Change | Borrowed from | Saving | Basis | Fidelity |
|---|---|---|---|---|---|
| 1 | Coupon-first: move each behaviour check from a sample part to a coupon built for it; keep one acceptance test per sample that plans it once and holds every sample-specific assertion | camlib, FreeCAD, PrusaSlicer | Slow tier from about 30,000 to roughly 2,500 to 8,000 CPU-s (guess). Gate Rust step about a quarter shorter (derived) | Cube server tests are 7 s median against 83 s for sample tests in the gate, and the 18 sample tests are 28% of the gate's Rust test time (measured) | Assertions move to smaller geometry. A regression that only the real part shows is caught only if the acceptance test asserts it. Needs each test's owner to agree |
| 2 | Share one default plan per sample among the tests that start from it (run each sample's tests in one process; inside it they take turns on the planner) | FreeCAD's class fixture; our server already reuses an identical import inside one process | About 7,700 CPU-s, a quarter of the slow tier | derived: 28 bracket, 10 mold, 5 manifold starts counted from source, times the cost of each plan. Measured for one pair: 26 and 31% less CPU, both tests passed | Same assertions. The second test sees operations marked as reused, as it did before the move to one process per test |
| 3 | Run the slow tier on the shop Mac | | 115 min to about 45 min | lane's measurement of half 2 (22 min against 56) | None |
| 4 | Pack by measured cost: more slots with smaller pools, heavy tests reserve more | nextest `threads-required` | About a third of tier wall time on a machine with free cores | derived from 4.8 of 16 reserved threads busy. Not measured | None |
| 5 | Split test functions that loop over two or three samples into one test per sample | | No CPU. Longest test from 28 min to about 15, which is the floor for items 3 and 4 | derived | None, same assertions |
| 6 | Make the determinism test compare the gate's acceptance run with one more run, not two fresh ones | | About 700 CPU-s | derived, half of 1,474 | None |
| 7 | Faster planning, the M4 work under #76 (bracket 5 s, mold and manifold 20 s; first every sample under 60 s) | | About 4 to 7 times less slow-tier work at the targets, about 3 times at the 60 s milestone | derived: plans measured at 61, 232 and 355 s; planning is 93% of a first-plan test and 79 to 87% of an edit test; assumes replans speed up like first plans and verification does not change | None. Owned by the planning thread, not test work |
| 8 | Run slow plan budgets once per cycle, not once per half | | 5 to 12 min per cycle | measured: 311 s and 740 s | None. The lane is already doing this |

On the Mac at today's settings both halves take about 45 minutes, so a few minutes means roughly
nine times less work, or six with better packing (derived). Item 1 or item 7 can each supply most of
that, and they multiply. Items 2 to 6 together are worth perhaps 2 to 3 times. The table is ordered
by what the test work alone can do; item 7 is as large as item 1 but is not test work.

What item 1 looks like in practice, test by test:

- A check that does not depend on the part (for example: edits replan only what reads them, refusals
  name setup coordinates, a post uses each operation's own speed) moves to a plate, pocket, boss or
  hole pattern a few centimetres across. Where a closed-form answer exists, assert
  that instead of a recorded number.
- A check that is about the part (the mold's top land is not cross-finished, the manifold's deep
  pocket evacuates chips) joins that sample's acceptance test, which plans once.
- Chipwise already tests this way in places (the coupon tests in chipwise-gate and camcheck); this
  extends the pattern to the server tests.

What the first two items assume:

- Item 2 assumes a plan is a function of the part, the job input and the build, so two tests that
  import the same sample can read one plan. The server already relies on this for its own import and
  disk plan caches. What is lost is incidental: a planning bug that shows only sometimes gets one
  try per run where it now gets dozens. The determinism tests are what should guard that.
- Item 1 assumes the behaviour under test does not depend on the part's geometry. That is a judgment
  per test and belongs to each test's owner. Where it does depend on the part, the check stays on
  the part.

## Done today

- **Flaky native backend test fixed and landed** (main 7d5468c7). One 0.2 s deadline covered starting
  a fake server and its answer; it failed twice in the gate today in two different tests. Same 18
  tests before and after.
- **Preflight now runs the tests that list the toolpath kinds** (branch claude/project-thread-lil5ld,
  commit 73d83196, handed over to land). 43 to 67 tests, no measurable added time over three paired
  runs. Six of the seven tests that turned one branch red today are now caught before the gate.
- **Found that half of the slow tier had not run after merges since about 12-04.** The lane fixed it
  the same hour.
- **Found that slow plan budgets ran twice per cycle.**

## Not measured

- The 12 slow-tier tests that finished before the sampler started, and anything on the Mac.
- Packing (item 4) and a mold thread-scaling point.
- camlib's Python suite, the 4 camlib Rust tests that fail on our patched copy, and every other
  library's run time.
- The coupon estimate. It needs someone to go through the top 20 tests (63% of the CPU) with their
  owners and say which checks are about the part.
