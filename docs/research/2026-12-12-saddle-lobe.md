# Indexed and continuous lobe roughing and finishing against strict and exploratory screens

On the eccentric lobe coupon, no program met the saddle studies' strict screen of zero sampled penetration: every one penetrated the design by 1.8 µm or more, all on finishing moves. On an exploratory ±10 µm screen, chosen after those measurements, a continuous rotary rough and finish passed in 596 s of decoded program time, and four user-chosen indexes (A0, A90, A180, A270) passed only at the tightest cusp request, in 4,235 s. The 7.1-fold difference holds only on that exploratory screen; at the strict screen neither approach qualifies (they penetrated 4.62 µm and 2.47 µm), so there is no comparison at equal strict criterion. Three indexes (A0, A120, A240) were held by the post. The 6 mm ball and the default mesh met neither screen. A swept-cutter reference now lives in camcheck, and a gate slice roughs the gate lobe and ring-finishes it against a closed-form crest.

This note completes the indexed-lobe and gate parts of [#378](https://github.com/gardnervickers/chipwise/issues/378). The planner and simulator limits it found are listed separately in [finishing solver limits](2026-12-12-finishing-solver-limits.md).

## Reproduction

Run inside the project Nix shell on Linux from the repository root. The measurements used engine base `598b69dc` with these changes, on the shared NixOS build host under other load.

```sh
export RAYON_NUM_THREADS=2
cargo build --locked --profile quick -p chipwise --example saddle
python3 crates/chipwise/examples/saddle/lobe.py > lobe.jsonl
```

[lobe.py](../../crates/chipwise/examples/saddle/lobe.py) runs eight fresh processes, one per case, and prints one summary line per rung to stderr. Each JSON line holds the arguments, the exit status, peak Linux RSS in KiB and the measurement. A single case is `python3 crates/chipwise/examples/saddle/lobe.py --angles 0,90,180,270 --mesh 0.002`.

## Protocol

**Part, stock and setup.** [rot-eccentric.step](../../cam/fixtures/coupons/rot-eccentric.step): a 12 mm collar for 0 ≤ x ≤ 3, then a lobe of radius 3.8 mm about the line y = 0, z = 2 to x = 15 (`make_coupons.py`). Round aluminium bar 12.4 mm across along X, 0.5 mm longer at each end. One setup with its origin on the rotary axis at the collar face, no workholding. The client selects the lobe's STEP face by matching the analytic cylinder; the measurement never reads the face.

**Jobs.** Built through the downstream `chipwise` API with no kernel changes.

- *Indexed*: one `roughing` operation per angle with a 4 mm flat (`em4`) and no face target, then one `scallop_finish` per angle on the lobe face. The angles are given on the command line and used as given. Each index finishes slopes up to half the wider gap to its neighbouring indexes plus 5°, so four indexes finish 0–50° and three finish 0–65°.
- *Continuous*: `rotary_rough` with `em4` and a full-turn `rotary_finish`, both on the lobe face.

Both finishes take the same request, `max_cusp_height_mm`, and the same fixed feeds per cutter as the saddle studies (3 mm ball 235 mm/min, 6 mm ball 590 mm/min, 4000 rpm). Roughing keeps its catalog feeds.

**Ladder.** Each process asks for 10, 5 and 2.5 µm cusps in turn and stops at the first program that meets the exploratory screen (`STOP` in `lobe.rs`, recorded as `ladder_stop`). The reported runs used this rule. Since no rung met the strict screen, stopping on it would run every rung. The first plan is cold; the later ones are edits that change only the finishing request, so roughing can be reused.

**Reference.** Every decoded cutting move of every tool is sampled at the replay spacing (0.05 mm, 0.5 µm chord) and swept as a solid: a ball between consecutive centres plus its shank, a flat end mill at each sample. Along the ray from the lobe axis at each station, the finished surface is the first point any cutter occupied, or the bar if none did. The signed error is that distance minus 3.8 mm. Stations cover 6 ≤ x ≤ 15 and the full turn at 0.05 mm, on two grids offset by 0.5 and 0.25 cell. The band starts 3 mm from the collar so a 6 mm ball's corner residue stays outside it. It is 214.9 mm².

**Screens.** Both require every operation planned and, on both grids, excess at most 10 µm and no area more than 50 µm above the design.

- *Strict* (the pass): no sampled penetration, as in the saddle studies (`direction::meets_target`). This was the criterion set before the lobe runs.
- *Exploratory* (secondary): penetration up to 10 µm. It was chosen after the first runs showed every lobe program penetrating, and is reported beside the strict result, not in place of it.

Uncovered area counts stations no finishing move reached.

**Positive controls.** `lobe::tests::a_narrow_defect_is_located_on_both_phases_and_an_exact_finish_passes` passes an exact ring finish with 2.5 µm cusps on the strict screen and fails a 0.1 mm probe 60 µm deep at its location on both grids, attributed to its source line and role. `lobe::tests::the_strict_screen_refuses_any_penetration_and_the_exploratory_screen_over_10_um` separates the screens on two boundaries: a finish sunk 5 µm and 15 µm into the whole band (read against the closed-form ball rise between rings), which fails strict and passes, then fails, exploratory; and a 1 mm probe 5 µm into one spot of an exact finish, which fails only strict, at the probe on both grids. `envelope::tests::the_tree_matches_a_brute_force_scan` checks the swept-solid intervals against their definitions and the tree against a scan of 400 random solids along 2,000 rays.

## Results

Baseline: continuous, `pm728vt`, 3 mm ball, 2 µm mesh limit (920 triangles), default 0.1 mm job tolerance. Each other row changes one thing. Errors are the worse of the two grids at the rung shown: the first rung meeting the exploratory screen, or the last rung tried. No rung of any case met the strict screen; each penetrated.

| Case | Rung µm | Strict | Exploratory | High µm | Penetration µm | Over 50 µm mm² | Uncovered mm² | Rough s | Finish s | Between s | Total s |
|---|---:|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Baseline | 5 | Fail | Pass | 4.89 | 4.62 | 0 | 0 | 159.3 | 334.7 | 102.3 | 596.3 |
| A0, A90, A180, A270 | 2.5 | Fail | Pass | 4.03 | 2.47 | 0 | 0 | 133.5 | 4,098.0 | 3.8 | 4,235.4 |
| A0, A120, A240 | all | Held | Held | — | — | — | — | — | — | — | — |
| 6 mm ball | 2.5 | Fail | Fail | 26.33 | 4.55 | 0 | 3.69 | 159.3 | 80.4 | 58.3 | 298.0 |
| `xyza-table` | 5 | Fail | Pass | 4.89 | 4.62 | 0 | 0 | 66.0 | 1,405.8 | 183.8 | 1,655.6 |
| Default mesh (316 triangles) | 2.5 | Fail | Fail | 1.27 | 12.07 | 0 | 0 | 159.3 | 453.0 | 140.3 | 752.6 |
| Job tolerance 0.01 mm | 10 | Fail | Pass | 9.95 | 1.82 | 0 | 0 | 160.3 | 243.5 | 74.3 | 478.1 |
| Replay spacing 0.1 mm | 10 | Fail | Pass | 9.84 | 4.58 | 0 | 0 | 159.3 | 242.1 | 74.3 | 475.7 |

Times are the decoded motion clock of the posted program. "Between" is motion with no operation, such as tool changes and retracts. A jerk-limited estimate was available only on `xyza-table`: 451.7 s, of which rough 49.6 s and finish 402.2 s. On the same part-frame path its decoded clock was 4.2 times the `pm728vt` decoded clock; that difference was not traced.

The baseline's 10 µm rung missed the exploratory screen's excess limit by 0.14 µm (10.14 µm at x 14.76, θ 14.5°). Sampled at 0.1 mm instead of 0.05 mm, the same program read 9.84 µm and passed it, so the replay spacing decides results within a few tenths of a micrometre of the limit.

### Cost, continuity and latency

| Case | Cold plan ms | Edit plan ms | Cutting runs (rough, finish) | Peak RSS KiB |
|---|---:|---:|---|---:|
| Baseline | 2,491 | 1,777 | 1, 1 | 557,432 |
| A0, A90, A180, A270 | 3,173 | 2,558; 5,186 | 67, 137 | 703,524 |
| A0, A120, A240 | 4,336 | 3,334; 6,177 | — | 543,976 |
| 6 mm ball | 1,337 | 1,276; 1,508 | 1, 1 | 509,216 |
| `xyza-table` | 2,675 | 2,206 | 1, 1 | 556,792 |
| Default mesh | 1,765 | 1,227; 1,696 | 1, 1 | 803,452 |
| Job tolerance 0.01 mm | 146,710 | — | 1, 1 | 6,465,452 |

On the exploratory screen only, the continuous program is one rough run and one finish run, and the four indexes need 204 runs and 7.1 times the time: each index's scallop finish is short rows over a 100° band, and only the 2.5 µm request kept every band within 10 µm. At the strict screen there is no ratio, since neither qualifies (penetration 4.62 µm continuous, 2.47 µm indexed). Tightening the job tolerance tenfold let the continuous finish pass the exploratory screen at the loosest request in 478 s, still penetrating 1.82 µm, but cold planning took 59 times as long and peak memory grew elevenfold. The same tolerance on the four-index job took 253 s to plan cold and met neither screen (excess 21.7 to 30.7 µm, penetration 12.1 to 17.9 µm on the default mesh).

## Where errors first appear

The sampled extremes name the swept body that set them.

- **Penetration** came from finishing moves in every case: continuous rotary finish lines spread along the band, and scallop rows at the indexes. It tracks the mesh and the tolerance: 12.07 µm on the default 22.6 µm-deflection mesh, 4.62 µm on the 2 µm mesh, 1.82 µm with the 2 µm mesh and a 0.01 mm job tolerance. On the four-index 5 µm rung, the deepest point (11.38 µm) was at x 14.98, θ 90°: the A0 finish at the lobe's free end.
- **Excess** on the four-index job sat where the slope bands meet. At the 10 µm request the high point (52.2 µm, 0.0025 mm² over 50 µm) was at x 14.43, θ 321°, from the A90 finish; at 5 µm it was 14.6 µm at x 8.93, θ 89°, a crest in the A0 band, three times the request.
- **Uncovered** area appeared only with the 6 mm ball: 3.69 mm² near x 6.0, θ 173–184°, where the rough's 26.3 µm was the last cut. The rotary finish band stopped short of the measured start there.

Here θ is measured about the lobe axis from +Y toward +Z.

## Gate and camcheck integration

`chipwise_camcheck::envelope` is the swept-cutter reference: ball and flat bodies, a tree of them in motion order, and a sweep of a replayed case's posted moves. The lobe client uses it on decoded `chipwise` motion. It is independent of the dexel grid, so it decides micrometre criteria that the stock gates, whose limits grow with twice the replay pitch, cannot.

The gate slice `lobe_finish::rough_then_ring_finish_leaves_the_analytic_crest` roughs the gate lobe (radius 9 mm, 2 mm off the A axis) with the existing rotary rough and passes it as `Slice::preparation`. It then ring-finishes with a 4 mm ball on `xyza-table` through planning, linking, lowering, `iso-tcp` posting, independent decoding and replay. Two camcheck expectations measure the posted finish with the envelope: the crest midway between rings must equal the flat-surface cusp `r − √(r² − p²/4)`, and the penetration over the band must be zero, both within the 1.2 µm mesh chord plus the Contact share of the 20 µm case tolerance. Pitches of 0.4 and 0.8 mm give closed-form crests of 10.0 and 40.4 µm. On the 0.8 mm finish, a control expectation that holds the crest to the 0.4 mm answer must be the only failing gate, located on the lobe midway between two rings.

The slice has not yet run green. At 5 µm and then 10 µm case tolerance, configuration refused the planning stock after the rough (a 340 × 3677 × 3677 grid, then over the 2,000,000-ray budget at 14.1 µm pitch). At 20 µm the 26 mm bar needs about 1,000,000 rays. The next run reached configuration and refused the rough: it had been planned at the default 50 µm case tolerance, so its tip chord error reached 13.1 µm, while the finish commits preparation under its own 20 µm budget, whose Contact share is 6 µm. Preparation is a stock input to the finish, so it must be planned at the accuracy of the case that commits it. The rough is now planned at the finish's 20 µm. The crest controls, production limits and ray budget are unchanged. This fix has not yet been run.

The saddle probe's seven camcheck gates remain as before. The lobe client reports six gates per screen and rung (penetration, high and area over 50 µm, on each grid) with located witnesses.

## Limitations

- Both screens are benchmark screens on sampled stations and decoded chords. They do not establish physical tolerance or machining acceptance.
- A flat end mill is swept at its samples only, which can miss up to spacing² / (8 radius), 0.16 µm here, beside its path. Holders are not swept; verification checks their clearance.
- The exploratory screen was chosen after measuring, and the ladder stopped on it, so later rungs were not run where it passed. Only the four-index and failing cases reached the last rung, and each still penetrated; whether tighter requests meet the strict screen on the other cases is untested.
- Roughing feeds came from the catalog and differ between strategies by design. Finishing feeds were fixed per cutter.
- Single runs on a shared, loaded host. Timings and RSS vary with load; cold planning of the 0.01 mm tolerance cases was the slowest by far on every run.
- Indexed cases were not repeated on `xyza-table` or with the 6 mm ball.
- The held three-index program was not located beyond the post's finding text.
- The saddle follow-ups (the linked ramp dip and its cause) are in the [solver limits](2026-12-12-finishing-solver-limits.md#1-entry-ramps-may-dip-below-the-finished-pass-by-the-contact-share-of-the-job-tolerance).
