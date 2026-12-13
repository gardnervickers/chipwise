# Reusing a planned path's stock for its commit, December 12

For [#76](https://github.com/gardnervickers/chipwise/issues/76), [#255](https://github.com/gardnervickers/chipwise/issues/255) and [#251](https://github.com/gardnervickers/chipwise/issues/251). The starting point is `160d95ad1`, which includes the column bounds of `baa80ebb3`. Measurements use the shared NixOS slot, the Cargo `quick` profile and two Rayon workers. The host was not quiet: the one-minute load ran from 3.5 to 14 over the session and is given with each figure. Nothing from this study is in the build.

## Where the time goes

Two coupon tests in `chipwise-cam/tests/picked_roughing.rs` were timed whole, with `CHIPWISE_CAM_TIMINGS=1` for the stages.

| Test | Load | Wall, three runs (ms) | Roughing plan (ms) | Its stock commit (ms) | All timed sweeps (ms) |
| --- | ---: | --- | ---: | ---: | ---: |
| `deep_pocket_is_roughed_below_the_vise_jaws` | 6 | 3195, 3189, 3270 | 1704 | 449 | 1320 in 52 |
| `generated_floor_rest_is_roughed_inside_the_pocket` | 6 | 1151, 1156, 1160 | 612 | 118 | 328 in 22 |

Stock commits are 40% of the deep pocket's wall time and 28% of the floor rest's. On the deep pocket there are 122 sparse commits of 3260 sweeps in all:

* The prepared audit commits the path run by run on its own stocks: 1514 of its 1584 legs.
* The operation's commit then sweeps the whole path again into the job stock: 1560 sweeps, 48% of all sweeps. Its sweeps are the audit's 1494, in the same order and with the same bits, with 66 more between them: the travel legs the audit proved clear and did not commit. The first comes at sweep 94.
* The floor rest is the same: 832 sweeps in the commit, 818 from the audit, the first other one at sweep 621.

Two helical entries take about half of the audit's sweep time. Their 253 and 248 ramp moves each step down 0.023 mm and cut 5000 to 7000 rays again: 186 to 255 ms and 216 to 357 ms over three runs, and the commit sweeps them once more. Each step adds a run to every ray it cuts, which is the history growth #251 describes; the runs per ray were not counted here. Counted over the deep pocket test, the solver made 13.1 million direct ray solves, 21.3 million reads of cached rows and 9.3 million removals. 27% of the direct solves were on rays with no live stock inside their limits.

Leaf shares of one flat profile of the deep pocket test: the sweep loop 7.6%, the three-ray vote 5.0%, `column_height` 6.1%, the ray solver (`intersect_ray`, `DirectionTerms::at`, `Range::quadratic`, `on_ray`) 11%, `query_hull` 3.2%, `has_material` 2.9%, `RaySweep::remove` 2.5%, interval sorts 3.1%, archive hashing 1.8%, `RaySweep::from_ray` 1.3%.

The shaft rotary rough (`rotary_rough_speed`) makes no stock commit while planning and ran in 345 to 363 ms, so it has nothing of this kind to save. The bearing block's rotary finish was not measured: it needs the whole sample.

## What was tried

A commit that starts from the rays an earlier commit of the same sweeps left, inside `chipwise-dexel`, with no change to the audit, the pipeline or the linker.

**Rule.** A commit cuts each ray with its sweeps in order, and numbers each removal by the sweep's place in the stock's history. Take a stock cut from the commit's own predecessor by some of the commit's sweeps, in order. If every sweep the commit has between them removes nothing when its turn comes, that stock holds the commit's rays after the last of them, numbered by other places. The commit takes the rays, renumbers the removals and sweeps only what follows. Totals, contacts, history and fingerprints are still made from its own moves.

**What it needed to be exact.**

* The kept stock descends from the commit's predecessor: checked along the chain of motion blocks, so a stock cut from a sibling is refused.
* The sweeps match bit for bit in what the ray solver reads.
* One commit solves each sweep as the shorter commits did: it stays within the budgets of cached rows and of references that `sweep_tiles` spends over a whole commit.
* Each sweep in between is proved to remove nothing at its time. The kept rays name the sweep that removed each run, so they tell what a ray held at any earlier time. The proof reads the rays the solver reads (centres inside the sweep's box) and compares what the sweep can reach on each with what the ray held then. It is limited to cylinders and spheres that translate, where a narrower envelope gives a narrower removal.
* Kept stocks are bounded by number (8) and by the bytes of their rays (256 MiB by the stock's own estimate), are compared outside the lock, and are dropped once taken.

Eight unit tests of the prototype compared every ray, total, contact and fingerprint with a commit on a stock nothing else was cut from: random cuts on a plate and a round bar in random batches (18 histories, with turns and collisions), a pass repeated in a later batch, a rapid through a slot cleared before it, the same rapid through stock, a sibling branch, six threads at once, recorded cut tiles, and the bounds. On both coupons the taken rays were compared with a fresh sweep in the same run and were equal on all three axes.

## Result

| Step | Deep pocket commit | Floor rest commit |
| --- | --- | --- |
| Kept sweeps must be the commit's first | 0 of 1560 taken | 0 of 832 taken |
| Sweeps in between allowed when their box is empty | 0 of 1560: a travel's box holds stock its cylinder misses | 0 of 832 |
| What the sweep reaches on each ray | 0 of 1560: a ray whose centre lies just outside the box was read | 832 of 832 |
| Only the rays the solver reads | 1560 of 1560, in 572 ms: the proof alone takes 476 ms | 832 of 832, in 51 ms: the proof takes 32 ms |

Swept, the deep pocket commit took 449, 508, 533, 637 and 812 ms over five runs at loads between 4 and 12. Taken, it took 575 and 699 ms at loads of 4 to 7: no gain. The proof reads every ray in the box of each of the 66 travel moves, and the rays under a helix have long histories to look through. The floor rest commit took 118, 140 and 179 ms swept and 49, 52 and 60 ms taken. At the same load that is 66 ms: 6% of the test's wall time and 9% of the rest operation's plan and commit.

**Parked.** The reported case does not improve and the other gains under 10%, for a new store in the stock kernel and a proof that leans on how the ray solver narrows.

## What would pay

* **Hand the audit's stock to the commit.** The duplicate sweep is half of all sweeps on both coupons, and the audit already knows which legs it left out and why. If it committed those legs too, its last stock would be the commit's stock up to the numbering of moves, and no proof would be needed. This belongs to the prepared audit and the pipeline, which this study was not to change. It is worth up to the whole stock commit of every audited operation: 449 of about 3200 ms here.
* **Helical entries.** About half of the audit's sweep time on the deep pocket is two entries that recut the same rays every 0.023 mm. This is the case where a ray's history is on the hot path (#251), and it is paid twice.
* **Skip rays with no live stock in their limits before solving.** At most the 27% of direct solves counted above, estimated at 3 to 5% of the test. Not built.
