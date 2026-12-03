# Run 34c — link timing and axial breakpoint estimate

On Manifold, the 34b flag-on schedule spends 779.746 s in minimum lifts and 230.517 s on exact retraces. The production kernel spends 223.501 s and 198.276 s respectively. Relative to `23eabf96`, 34b adds 172.976 s of exact retrace and 63.036 s of minimum-lift time, partly offset by other links. The actual non-cutting increase is 224.584 s.

At the common 0.75 mm breakpoint, 413.384 s of 34b Manifold's current vertical feed and 112.553 s of the kernel's would fall in proposed rapid portions. These are gross old feed seconds. With the pinned block timing, applying every split would **add 80.313 s and 22.465 s**, respectively. Selecting only locally time-positive splits before any further geometry rejection yields 1.592 s and 0.181 s. This does not reproduce the survey's 100–300 s cycle-time estimate.

## Inputs and timing attribution

The three spike inputs are the whole-schedule frozen paths archived for `e0541658`, `23eabf96` default, and `1c1ae02e` with `S5_BITES=1` (34b). The kernel is the frozen production baseline. A scratch copy of the pinned 4605c8c2 camcheck added a write-only decoded-motion trace. It reused the original release libraries. All 11 checked receipt fields match the archive for each of the nine replays, including cycle splits, entries, link times, stock checks, omissions and inter-level accounting. The three regenerated kernel traces per sample have identical hashes. Trace rows and validation receipts are in `/private/tmp/s5-run34c/timed`.

The timing report consolidates stock-replay subdivisions into decoded NC blocks. It counts a contiguous same-height straight fed connector as direct, and a multi-segment or rapid same-height connector as a stay-down route. A fed link qualifies as an exact retrace when its decoded segments are covered by earlier cut edges at the same Z within 0.00025 mm, accounting for NC rounding. Consecutive exact and other stretches of a mixed route count separately. A minimum lift is a remaining height-changing connector below the exported full-clearance plane. Full retract covers the full-clearance plane and the kernel's separately emitted outward Retract shelf. This scope-based full/minimum split is geometric because the kernel receipt does not retain the internal link-enum label. Inter-level motion is the exported stitch or the kernel destination level's prefix before the first cut or entry. The totals reconcile to the pinned posted feed-link, rapid and entry seconds.

The shared [report script](../report.py) reads a `link-manifest.json` in the report input directory or a manifest provided through `--link-manifest`. Each sample/build entry gives the frozen path directory, the camcheck receipt, a timed trace, and whether the path is the kernel. [link_report.py](../link_report.py) also exposes the per-level totals as JSON.

## Non-cutting time by link kind

Each cell shows event count / total seconds, then pure axial NC blocks as fed Z count / seconds and rapid Z count / seconds. Total seconds includes fed entry where present. A fed axial withdrawal tagged Lead is already charged as cutting in camcheck and appears separately below. Ramp and helix feed have lateral motion and are included in the entry total. Subtype rows count continuous stretches of that subtype within an entry.

### Bracket

| Kind | e0541658 | 23eabf96 | 34b-on | kernel |
| --- | ---: | ---: | ---: | ---: |
| Direct fed link | 2 / 0.15 · 0 / 0.00 · 0 / 0.00 | 1 / 0.02 · 0 / 0.00 · 0 / 0.00 | 1 / 0.02 · 0 / 0.00 · 0 / 0.00 | 316 / 17.48 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 4 / 3.00 · 0 / 0.00 · 0 / 0.00 | 11 / 8.08 · 0 / 0.00 · 0 / 0.00 | 11 / 8.08 · 0 / 0.00 · 0 / 0.00 | 825 / 109.30 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 1 / 0.03 · 0 / 0.00 · 0 / 0.00 | 37 / 2.86 · 0 / 0.00 · 0 / 0.00 | 1805 / 164.25 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 130 / 131.35 · 262 / 37.69 · 58 / 10.37 | 124 / 124.94 · 250 / 35.66 · 52 / 8.97 | 118 / 122.11 · 242 / 34.18 · 52 / 8.97 | 424 / 321.75 · 848 / 178.87 · 0 / 0.00 |
| Full retract | 2 / 0.61 · 0 / 0.00 · 2 / 0.58 | 2 / 0.61 · 0 / 0.00 · 2 / 0.58 | 2 / 0.61 · 0 / 0.00 · 2 / 0.58 | 1 / 0.20 · 1 / 0.20 · 0 / 0.00 |
| Entry descent | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 1 / 1.21 · 1 / 1.21 · 0 / 0.00 |
| Inter-level transfer | 6 / 6.15 · 6 / 0.94 · 6 / 0.93 | 6 / 6.15 · 6 / 0.94 · 6 / 0.93 | 6 / 6.16 · 6 / 0.94 · 6 / 0.93 | 6 / 9.64 · 0 / 0.00 · 6 / 1.42 |
| Entry descent (helix) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (ramp) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 1 / 1.21 · 1 / 1.21 · 0 / 0.00 |
| Posted non-cutting s | 141.264 | 139.840 | 139.844 | 622.617 |
| Posted entry feed s | 0.000 | 0.000 | 0.000 | 1.213 |
| Axial Lead blocks charged as cutting, count / s | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 7 / 1.66 |

### Mold

| Kind | e0541658 | 23eabf96 | 34b-on | kernel |
| --- | ---: | ---: | ---: | ---: |
| Direct fed link | 7 / 0.45 · 0 / 0.00 · 0 / 0.00 | 7 / 0.45 · 0 / 0.00 · 0 / 0.00 | 5 / 0.35 · 0 / 0.00 · 0 / 0.00 | 721 / 65.07 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 9 / 1.99 · 0 / 0.00 · 0 / 0.00 | 55 / 17.73 · 0 / 0.00 · 0 / 0.00 | 62 / 18.16 · 0 / 0.00 · 0 / 0.00 | 751 / 89.12 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 13 / 0.56 · 0 / 0.00 · 0 / 0.00 | 537 / 66.40 · 0 / 0.00 · 0 / 0.00 | 1655 / 130.58 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 384 / 249.57 · 749 / 98.90 · 116 / 16.00 | 339 / 228.35 · 659 / 88.78 · 108 / 14.94 | 338 / 236.99 · 657 / 86.17 · 109 / 15.09 | 371 / 245.77 · 742 / 132.68 · 0 / 0.00 |
| Full retract | 2 / 0.67 · 1 / 0.01 · 2 / 0.51 | 2 / 0.67 · 1 / 0.01 · 2 / 0.51 | 2 / 0.67 · 1 / 0.01 · 2 / 0.51 | 6 / 2.39 · 6 / 0.58 · 0 / 0.00 |
| Entry descent | 16 / 84.78 · 0 / 0.00 · 0 / 0.00 | 16 / 84.78 · 0 / 0.00 · 0 / 0.00 | 16 / 84.78 · 0 / 0.00 · 0 / 0.00 | 16 / 255.41 · 1 / 0.83 · 5 / 0.32 |
| Inter-level transfer | 16 / 7.48 · 16 / 2.69 · 11 / 1.12 | 16 / 7.48 · 16 / 2.69 · 11 / 1.12 | 16 / 7.48 · 16 / 2.69 · 11 / 1.12 | 16 / 9.41 · 10 / 0.75 · 16 / 1.77 |
| Entry descent (helix) | 11 / 15.54 · 0 / 0.00 · 0 / 0.00 | 11 / 15.54 · 0 / 0.00 · 0 / 0.00 | 11 / 15.54 · 0 / 0.00 · 0 / 0.00 | 11 / 132.22 · 0 / 0.00 · 2 / 0.13 |
| Entry descent (ramp) | 26 / 69.24 · 0 / 0.00 · 0 / 0.00 | 26 / 69.24 · 0 / 0.00 · 0 / 0.00 | 26 / 69.24 · 0 / 0.00 · 0 / 0.00 | 16 / 122.36 · 0 / 0.00 · 3 / 0.19 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 1 / 0.83 · 1 / 0.83 · 0 / 0.00 |
| Posted non-cutting s | 260.159 | 255.232 | 330.051 | 542.651 |
| Posted entry feed s | 84.782 | 84.782 | 84.782 | 255.089 |
| Axial Lead blocks charged as cutting, count / s | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 22 / 3.79 |

### Manifold

| Kind | e0541658 | 23eabf96 | 34b-on | kernel |
| --- | ---: | ---: | ---: | ---: |
| Direct fed link | 1 / 0.24 · 0 / 0.00 · 0 / 0.00 | 1 / 0.24 · 0 / 0.00 · 0 / 0.00 | 1 / 0.24 · 0 / 0.00 · 0 / 0.00 | 2241 / 220.98 · 0 / 0.00 · 0 / 0.00 |
| Stay-down route | 1 / 0.02 · 0 / 0.00 · 0 / 0.00 | 472 / 106.20 · 0 / 0.00 · 0 / 0.00 | 409 / 94.72 · 0 / 0.00 · 0 / 0.00 | 1288 / 184.72 · 0 / 0.00 · 0 / 0.00 |
| Exact retrace | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 354 / 57.54 · 0 / 0.00 · 0 / 0.00 | 2084 / 230.52 · 0 / 0.00 · 0 / 0.00 | 2868 / 198.28 · 0 / 0.00 · 0 / 0.00 |
| Minimum lift | 1717 / 976.00 · 3422 / 690.27 · 75 / 10.07 | 1246 / 716.71 · 2480 / 489.98 · 53 / 8.34 | 1281 / 779.75 · 2547 / 509.07 · 53 / 8.34 | 326 / 223.50 · 652 / 136.40 · 0 / 0.00 |
| Full retract | 3 / 1.24 · 1 / 0.01 · 3 / 1.05 | 3 / 1.24 · 1 / 0.01 · 3 / 1.05 | 3 / 1.24 · 1 / 0.01 · 3 / 1.05 | 15 / 6.82 · 15 / 1.25 · 0 / 0.00 |
| Entry descent | 16 / 143.50 · 0 / 0.00 · 1 / 0.07 | 16 / 143.50 · 0 / 0.00 · 1 / 0.07 | 16 / 135.13 · 0 / 0.00 · 0 / 0.00 | 17 / 418.29 · 1 / 1.21 · 14 / 0.89 |
| Inter-level transfer | 11 / 9.29 · 11 / 3.03 · 11 / 1.44 | 11 / 9.29 · 11 / 3.03 · 11 / 1.44 | 11 / 9.42 · 11 / 3.03 · 10 / 1.36 | 11 / 9.66 · 2 / 0.15 · 11 / 2.65 |
| Entry descent (helix) | 12 / 62.06 · 0 / 0.00 · 0 / 0.00 | 12 / 62.06 · 0 / 0.00 · 0 / 0.00 | 12 / 62.06 · 0 / 0.00 · 0 / 0.00 | 12 / 306.12 · 0 / 0.00 · 11 / 0.70 |
| Entry descent (ramp) | 28 / 81.44 · 0 / 0.00 · 1 / 0.07 | 28 / 81.44 · 0 / 0.00 · 1 / 0.07 | 28 / 73.06 · 0 / 0.00 · 0 / 0.00 | 16 / 110.96 · 0 / 0.00 · 3 / 0.19 |
| Entry descent (plunge) | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 0 / 0.00 · 0 / 0.00 · 0 / 0.00 | 1 / 1.21 · 1 / 1.21 · 0 / 0.00 |
| Posted non-cutting s | 986.873 | 891.302 | 1115.886 | 844.841 |
| Posted entry feed s | 143.426 | 143.426 | 135.125 | 417.401 |
| Axial Lead blocks charged as cutting, count / s | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 | 26 / 7.05 |

## Pinned linker

The 4605c8c2 build has `LinkOptions::allow_rapids_inside_stock_bound` and `Checks::rapid_axial_breakpoint`. The latter first checks an already certified fed move, then looks for an outward suffix clear of stock for the whole tool assembly. It treats an unresolved stock proof as blocked. It searches out then bisects to 0.05 mm, using the larger of the configured stock margin and the downstream motion allowance. The caller checks the fixed scene. Axial access can emit a rapid followed by a plunge. Withdrawal can emit a fed lead followed by a rapid. The generic entry search can also offer lower start heights for ramps and helices. The 0.05 mm search resolution is separate from the 0.75 mm clearance evaluated here. The existing option calls the splitter for shared axial access and withdrawals. Adaptive's in-piece vertical Link legs and its chip-clearance shortcut construct their motions directly. The wavefront evaluator likewise posts the exported moves directly. The estimate applies the same breakpoint geometry to all fed axial legs, including those separate sites.

Both adaptive callers, including the frozen kernel fixture, use `adaptive::link_options`. That function supplies its own fitted entries, sets `stock_margin = 0`, enables `rapid_air_links` and chip clearance, and inherits the default false value for axial rapids inside the stock bound. `air_rapid` still checks the bounds before certifying an entire approach. On long adaptive return transfers the kernel compares a retrace against a checked low transfer. The boundary-touching axial legs remain fed and only the proved lateral span runs rapid. A kernel `Retract` can be fed. On the reconstructed spike schedules the same semantic kind is commanded rapid. A vertical `Lead` is measured as cutting, and the posted non-cutting gate excludes ramp and plunge feed.

The false default comes from `99e0473b`. Adaptive adopted it through `792732b0`. The later breakpoint commit `a347cab2` changed the existing opt-in. `89d64954` shortened adaptive links, kept the stock-bound policy, and explicitly described feeding the vertical legs through previously cut columns. `6da60229` extended the motion margin to air links and retained feed when the proof was unresolved. The history shows an inherited clearance policy. It contains no adaptive-specific opt-out commit or adaptive breakpoint regression. The generic tests `axial_access_rapids_only_over_the_certified_air_segment` and `inclined_entry_tries_local_stock_clearance_before_global_support` cover the shared feature. The first requires rapid, plunge, cut, fed lead, rapid. The second demonstrates a shorter locally cleared ramp with the option on.

Source locations at the pin:

| Code | Location |
| --- | --- |
| Adaptive options and shared fixture use | `crates/chipwise-ops-prismatic/src/adaptive.rs:58–67`, `crates/chipwise-cam/src/engine/roughing/tests/section_dump.rs:547–604` |
| Option and default | `crates/chipwise-camcore/src/link/options.rs:295–305,351–354` |
| Air policy and breakpoint | `crates/chipwise-camcore/src/link/check.rs:497–521,1230–1424`, `crates/chipwise-camcore/src/link/entry.rs:284–353` |
| Adaptive in-piece transfers and feed | `crates/chipwise-camcore/src/link/in_piece.rs:150–206,315–350`, `crates/chipwise-cam/src/engine/roughing.rs:250–258` |
| Shared tests | `crates/chipwise-camcore/tests/link_entries.rs:271–343` |
| Posted rapid contacts | `crates/chipwise-cam/src/engine/roughing/tests/section_dump/audit.rs:100–120`, `crates/chipwise-camcheck/src/sweep.rs:251–261,336–344` |

## Axial breakpoint estimate

The stock estimate replays each frozen schedule chronologically. It starts with the recorded blank and subtracts Z intervals swept by the true-radius cutter with the recorded flute length. Cutting moves stamp the stock. Link or rapid motion supplies no removal. The primary XY ray spacing is 0.25 mm. The sensitivity replay uses 0.125 mm. For both planners and both directions the split is 0.75 mm above the highest live stock under the nominal cutter column. The higher end of the original axial move is the candidate rapid portion. Existing rapid motion is excluded. The comparison leaves native lateral ramps, helices, link routes and scheduling intact.

Old feed seconds in the proposed rapid portion are a gross measure. The net estimate compares a remaining fed block plus a rapid block against the original fed block, using the pinned XYZ velocity and acceleration limits of 300 mm/s and 1,000 mm/s². It restarts the profile at the breakpoint and retains neighbouring blocks as emitted. A short stock-clear segment often reached neither feed nor rapid speed on the original profile. An extra stop can therefore increase time even where the entire proposed rapid suffix is in air. The estimate does not replace the shared linker's swept scene or assembly proof. For example, a 4.25 mm short feed block takes 0.130 s. Splitting it into 3.50 mm rapid and 0.75 mm feed takes about 0.173 s with the same limits. All 13,707 source vertical fed blocks matched decoded chart positions within 0.00025 mm, with no inferred departure from their source feed rate.

The production rapid-collision gate is a nominal-geometry stock sweep on a 0.25 mm tri-directional dexel simulation. It has no separate numeric proximity margin. The estimate reports hits against nominal stock in the ray replay and separately tests expansion by one production replay cell. The 0.05 mm radial column is the spike's separate S5 planar margin projected onto these vertical candidates. The 0.4 mm column is a sensitivity check using the generic linker's default padding. Adaptive itself overrides that padding to zero and still owes the motion allowance. The 0.03 mm adaptive-envelope column uses the Orientation and Post shares of the sample's 0.1 mm finishing tolerance and the unit reach scale. The ray model samples only the fixed-axis cutter columns, so the counts are screening measurements and do not stand in for rerunning the posted rapid gate or checking the shank, holder, fixtures and part with the altered path.

### Fed axial links and retracts

Positive-only seconds sum moves that save time before any margin rejection. Every other timing column applies the split to all eligible blocks. A negative net saving adds time.

| Sample | Path | Eligible of fed axial blocks | Up / down | Existing feed converted, s | New rapid, s | Net saving, s | Positive-only saving, s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | e0541658 | 263 of 268 | 137 / 126 | 28.506 | 34.752 | -10.384 | 0.000 |
| Bracket | 23eabf96 | 253 of 256 | 131 / 122 | 26.900 | 33.000 | -10.079 | 0.000 |
| Bracket | 34b-on | 245 of 248 | 127 / 118 | 25.725 | 31.608 | -9.734 | 0.000 |
| Bracket | kernel | 849 of 849 | 425 / 424 | 146.236 | 163.618 | -30.986 | 0.004 |
| Mold | e0541658 | 745 of 766 | 374 / 371 | 72.955 | 90.504 | -29.258 | 0.007 |
| Mold | 23eabf96 | 661 of 676 | 329 / 332 | 66.179 | 81.842 | -26.028 | 0.007 |
| Mold | 34b-on | 659 of 674 | 328 / 331 | 63.649 | 79.333 | -26.018 | 0.007 |
| Mold | kernel | 758 of 758 | 387 / 371 | 105.219 | 124.306 | -30.938 | 0.004 |
| Manifold | e0541658 | 3426 of 3434 | 1721 / 1705 | 560.701 | 613.855 | -107.974 | 2.034 |
| Manifold | 23eabf96 | 2486 of 2492 | 1250 / 1236 | 396.885 | 435.856 | -78.755 | 1.560 |
| Manifold | 34b-on | 2553 of 2559 | 1283 / 1270 | 413.384 | 452.841 | -80.313 | 1.592 |
| Manifold | kernel | 669 of 669 | 343 / 326 | 112.553 | 124.559 | -22.465 | 0.181 |

### Stock proximity on the proposed rapid portions

| Sample | Path | Nominal intersection | Adaptive 0.03 mm envelope | Separate S5 R/120 radial screen | 0.25 mm neighbourhood | Generic 0.4 mm padding |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | e0541658 | 0 | 47 | 65 | 217 | 261 |
| Bracket | 23eabf96 | 0 | 46 | 59 | 209 | 251 |
| Bracket | 34b-on | 0 | 40 | 52 | 201 | 243 |
| Bracket | kernel | 0 | 239 | 290 | 817 | 846 |
| Mold | e0541658 | 0 | 116 | 138 | 613 | 710 |
| Mold | 23eabf96 | 0 | 105 | 124 | 551 | 635 |
| Mold | 34b-on | 0 | 95 | 110 | 538 | 623 |
| Mold | kernel | 0 | 260 | 313 | 720 | 738 |
| Manifold | e0541658 | 0 | 1402 | 1511 | 2575 | 3345 |
| Manifold | 23eabf96 | 0 | 1055 | 1138 | 1910 | 2437 |
| Manifold | 34b-on | 0 | 989 | 1088 | 1931 | 2470 |
| Manifold | kernel | 0 | 216 | 262 | 642 | 667 |

### Fine-grid recheck of the same rapid portions

These counts lock the 0.25 mm proposals, including their original split heights, and query the independent 0.0625 mm rays. They do not choose a new breakpoint at the finer pitch.

| Sample | Path | Nominal contacts | Adaptive 0.03 mm envelope | Separate S5 R/120 radial screen | 0.25 mm neighbourhood |
| --- | --- | ---: | ---: | ---: | ---: |
| Bracket | e0541658 | 2 | 111 | 136 | 255 |
| Bracket | 23eabf96 | 2 | 105 | 130 | 247 |
| Bracket | 34b-on | 2 | 95 | 122 | 239 |
| Bracket | kernel | 0 | 770 | 804 | 845 |
| Mold | e0541658 | 4 | 160 | 270 | 680 |
| Mold | 23eabf96 | 4 | 142 | 242 | 614 |
| Mold | 34b-on | 4 | 127 | 225 | 601 |
| Mold | kernel | 0 | 612 | 658 | 741 |
| Manifold | e0541658 | 0 | 1593 | 1628 | 2911 |
| Manifold | 23eabf96 | 0 | 1216 | 1239 | 2129 |
| Manifold | 34b-on | 0 | 1191 | 1226 | 2151 |
| Manifold | kernel | 0 | 575 | 585 | 664 |

The nominal contacts on Bracket and Mold lie at the original floor endpoints. On those movements a coarse column had no occupied ray inside the cutter radius and offered the complete chord. The finer check finds stock touching the floor. The gross and net Manifold timing estimates are stable to 0.001 s across the three pitches when each pitch selects its own breakpoint.

### Feed charged outside posted non-cutting

| Kernel sample | Semantic kind | Eligible blocks | Existing feed converted, s | Net saving, s | S5 radial screen |
| --- | --- | ---: | ---: | ---: | ---: |
| Bracket | Lead | 7 | 1.393 | -0.221 | 0 |
| Bracket | Plunge | 1 | 1.213 | +0.974 | 0 |
| Manifold | Lead | 26 | 6.040 | -0.446 | 14 |
| Manifold | Plunge | 1 | 1.213 | +0.974 | 0 |
| Mold | Lead | 22 | 2.937 | -0.923 | 5 |
| Mold | Plunge | 1 | 0.792 | +0.592 | 0 |
