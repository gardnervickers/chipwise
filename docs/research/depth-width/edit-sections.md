# Replanning from a rectangular blank

The native stock view answers three questions when a toolpath asks about
a level. What does the plane intersect? What stands above it? What lies
close enough to the plane that cutting history matters? For an uncut
rectangular blank, the first edit and later changes repeatedly sampled
the same full or empty interiors. The shared view can answer these queries
in time proportional to the perimeter on supported charts.

## Proof and limits

The initial box has one live interval across every ray. Its columns are
identical, and no cut has cleared a floor or volume. With a signed XY
translation, every interior lattice centre has the same axial coordinate.
The extrema of the actual rounded centre positions must lie inside the
half-open transverse grid and within the clip. Padded samples must be
strictly outside the chart domain. When this holds, one call to the
original predicate determines every interior sign, including on the
bottom and top planes. In the full case the original tracer would find a
single loop surrounding the interior. Visit its edges in that order and
apply the original 18-step edge refinement. Keep the original lattice
validation, tolerances, vertex cleanup and region construction.

The proof belongs to a native seed's private cache. Fresh query views
carry it for the same immutable material. A cut creating a successor
starts a new cache without the proof. A committed view can have no
history attached, so an absent history cannot establish that it is a
blank. Mesh seeds, cylinders, tilted planes and uncertain coordinates
use the ordinary sampler. No planner, provider contract, strategy or
policy changed. A first cut now has fewer precomputed plane tiles to
inherit. The prior-facing case checks that cost.

## Measurement

On 0daba34c2, the first diagnostic mold plan built 51 sections in
4.14 s of 51.49 s spent planning the operation. An initial version
skipping interior cells inside the general tracer reduced that stage to
1.39 s. End-to-end time on the shared machine was noisy, with one
stepover replan slower. The initial implementation also regressed two
cases in six pairs on the pocket with prior facing. The final version
walks the blank perimeter separately and leaves the general cell scan
unchanged.

The final measurements use the [edit driver](roughing_edit_sections.rs)
against the original checkout, on the same NixOS Ryzen 5950X with two
Rayon workers, nice 10, CPU affinity 11 and 12. Four alternating AB/BA
pairs per job. The shared host ran other builds. Each CSV times one
engine per process over the edit sequence. First preview waits for the
first linked roughing path even if an earlier facing path has already
appeared. Full planning includes retaining incoming and final stock.
Verification and post evaluation follow, outside the planning timer.

Median paired changes, candidate minus baseline, in milliseconds.
Negative values are faster. The two numbers are **first preview / full
plan**. The default 5% comparison band used a 5 ms floor.

| Job | Initial | Stepover | Stepdown | Traversal | Undo |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tall block | −119 / −117 | −50 / −45 | −39 / −40 | −170 / −170 | −1 / −1 |
| Pocket | −2 / +1 | −74 / −75 | −25 / −24 | +15 / +14 | +1 / +1 |
| Pocket after facing | −33 / −34 | −39 / −38 | −43 / −43 | −40 / −40 | 0 / 0 |

Tall-block traversal improved in all four pairs. Its median preview
went from 1,135 to 991 ms and full planning from 1,137 to 993 ms. The
pocket stepover improved in only two pairs. CPU contention moved the
median of each arm independently. For instance, its median full plan
went from 848 to 882 ms even with a favorable median paired difference.
After facing the roughing input cannot use the proof. Treat that control
as evidence about the cost of fallback. These trials do not establish a
consistent improvement there.

In one independent diagnostic run (`CHIPWISE_CAM_TIMINGS=1`, CPUs 4
and 5), the adaptive sections stage on the block took 285 → 17 ms
for stepover, 258 → 16 ms for stepdown and 215 → 29 ms for traversal.
For the pocket it took 60 → 7, 70 → 7 and 60 → 7 ms. The other
planning stages can dominate overall time.

After the builds finished, two more AB/BA pairs on CPUs 4 and 5
showed the same direction on tall-block traversal (−237 / −237 ms),
stepdown (−372 / −372 ms) and stepover (−326 / −328 ms). Pocket
stepover regressed by 66 / 64 ms and stepdown by 94 / 94 ms. The
second regression split one win each. Additional work on the same
cores may contribute, but the measurements do not identify the cause.

To check sensitivity to placement, I widened CPU affinity to 8–15 and
kept two Rayon workers. These CPUs showed more idle time before testing.
Below are the medians in milliseconds, original → candidate. Both plans
from a blank improved in every initial, stepover, stepdown and traversal
pair. Neither undo nor the prior-facing control changed beyond the
comparison band. This is still one host with concurrent work.

| Job | Pairs | Edit | Preview | Full plan |
| --- | ---: | --- | ---: | ---: |
| Tall block | 2 | Initial | 970 → 796 | 986 → 811 |
| | | Stepover | 1,184 → 1,011 | 1,203 → 1,029 |
| | | Stepdown | 1,051 → 884 | 1,071 → 903 |
| | | Traversal | 1,053 → 883 | 1,056 → 885 |
| | | Undo | 7.1 → 7.3 | 7.6 → 7.8 |
| Pocket | 4 | Initial | 494 → 454 | 510 → 469 |
| | | Stepover | 589 → 550 | 606 → 567 |
| | | Stepdown | 566 → 521 | 584 → 539 |
| | | Traversal | 562 → 512 | 565 → 515 |
| | | Undo | 6.3 → 6.3 | 6.8 → 6.8 |
| Pocket after facing | 2 | Initial | 500 → 503 | 513 → 516 |
| | | Stepover | 494 → 489 | 509 → 503 |
| | | Stepdown | 337 → 339 | 339 → 341 |
| | | Traversal | 338 → 341 | 341 → 344 |
| | | Undo | 6.2 → 6.0 | 6.7 → 6.5 |

As a held-out check, an earlier prototype that used the same proof
but still called the general tracer matched the baseline on bracket
across five revisions through post. This used 1.5 mm for the second
stepover, with unchanged motion on that edit. Its undo took about
60 ms to the first preview and 7 s to return the plan. That distinction
matters when the planner has to commit stock again. The held-out run
provides no speed estimate for the final implementation.

Each job used a top setup with no workholding, 2 mm XY and 1 mm Z
margins on both sides, and EM6 roughing. The facing control added EM8
before roughing. Initial stepover and stepdown were 1.2 and 6 mm.
Change stepover to 0.65, then stepdown to 4, then traversal from level
first to depth first. Undo restores both numbers and level first.
Both single-operation jobs changed their result digest on the first
two edits.
The facing control changed on stepover. The traversal input changed
without changing the result on these examples.

The saved comparison requires the same SHA-256 digest of incoming and
final native material, cutting history and last commits, paths, decoded
move endpoints, operation and source, time bits, replay summary, finding
identities, release decisions and program contents. Each revision emitted
one file. Each changed revision refused stale planning and release
evidence. An independent candidate run also requested Compare before
undo, then checked all 18 results against new engines with independent STEP
imports and compared the complete posted objects. All 240 timed records
across the three affinity settings agreed with those reference digests.
No physical validation.

## Independent checks with the shoulder changes

With the [open shoulder changes](open-shoulders.md) in both builds,
two alternating pairs on the open-steps coupon reduced median full
planning from 1,899 to 1,806 ms after a stepover edit and from 1,302
to 1,177 ms after a stepdown edit. All six revisions including Compare
matched independent fresh runs. This measures section queries from a
blank, independent of the number of shoulder strokes. The boss-wall
pocket after facing stayed within the comparison band in one pair.
A separate whole-stock bracket control after facing reached the 120 s
time limit before completing the sequence. It gives no paired result.

## Reproduction

Copy the driver to `crates/chipwise/examples/width_scan.rs` in each
checkout. Build with `cargo build --profile ci --locked -p chipwise --example width_scan`
and copy the executables outside the source tree. From the repository root
run the following, substituting the executable paths and using a new output
directory per job. Replace pocket by tall-block for the outside wall.
Set `FACE=1` for the prior-facing pocket. Use available CPU numbers
on other hosts.

```sh
export RAYON_NUM_THREADS=2
nice -n 10 taskset -c 11,12 python3 scripts/bench_run.py \
  --base-cmd '["../width_control","fixtures/coupons/pocket","initial,step,depth,traverse,undo","saved"]' \
  --cand-cmd '["../width_final","fixtures/coupons/pocket","initial,step,depth,traverse,undo","saved"]' \
  --rounds 4 --expected-rows 5 --key name,edit --metric plan --same digest --floor 5 --out ../paired
python3 scripts/bench_compare.py ../paired/base.csv ../paired/cand.csv \
  --key name,edit --metric preview --same digest --round round --repeats 4 --floor 5
nice -n 10 ../width_final fixtures/coupons/pocket initial,step,depth,traverse,compare,undo fresh
```
