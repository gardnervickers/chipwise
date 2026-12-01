# Circle-segment finishing evidence

The turbine-blade comparison uses the same 0.20 mm cusp target, the same
780 mm/min programmed finish feed, and the same Ball4 preparation to a
0.24 mm allowance. The finish pitch is capped by the blade coupon's existing
pass-gap and coverage limits. The 0.18 mm dexel replay measures peak cusp and
minimum coverage over the pressure and suction face sets. Cutting length is
measured along the tool tip during cutting passes. The achievable finishing
time is the decoded motion window of `blade-finish`, including its leads and
transfers. The program time also includes preparation and tool changes.

The first barrel trial started from the original rectangular blank. The AC
profile with ISO TCP measured 29,315 collision findings and up to 11.374 mm
of excess on the pressure face. The thin flank could finish the airfoil
locally while leaving the deep shoulders that the long-flute Ball4 removes.
Both comparison programs use the same prepared starting surface for the
finish and retain the original blade geometry gates.

All eight replays passed. ISO TCP and LinuxCNC TCP produced the same metrics
for each profile and cutter. The per-dialect rows and full program times are
in the [posted baseline](blade.posted.fast.baseline.json).

| Profile | Cutter | Passes | Stepover (mm) | Cutting length (mm) | Points | Finish (s) | Peak cusp (mm) | Coverage | Gouge (mm) | Collisions |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `xyzac-table-table` | Ball4 | 53 | 1.297115 | 3323.430 | 12,773 | 1458.386 | 0.222497 | 100% | 0 | 0 |
| `xyzac-table-table` | Barrel | 45 | 1.519318 | 3297.588 | 10,845 | 1181.295 | 0.133029 | 100% | 0 | 0 |
| `xyzbc-head-table` | Ball4 | 53 | 1.297115 | 3323.430 | 12,773 | 1458.386 | 0.222497 | 100% | 0 | 0 |
| `xyzbc-head-table` | Barrel | 45 | 1.519318 | 3297.588 | 10,845 | 1181.027 | 0.133029 | 100% | 0 | 0 |

The barrel's spanwise stepover is 1.17× the Ball4 stepover. Its original
equal-azimuth sampling crowded points around the rounded edges and left
long chords across the faces where the barrel axis changes pitch. Sampling
uniformly in the mean of section angle and normal azimuth reduces the path
from 576 to 240 cutting chords per ring. Quarter-chord probes measured at
most 0.004202 mm of tip error and 0.003488 mm of axis error at assembly reach.

With exact-stop timing, the barrel finish on the AC profile dropped from
1766.757 s to 1181.295 s. The BC profile dropped from 1766.510 s to
1181.027 s. The barrel now finishes about 19% faster than Ball4 on both
profiles. Barrel setup and planning took 0.061 s in the recorded run.
The wall-clock planning budget is enforced in opt-in runs.

```sh
CHIPWISE_ENFORCE_PLAN_BUDGET=1 nix develop ~/src/github.com/gardnervickers/chipwise -c \
  cargo test --locked --profile ci -p chipwise-camcheck --lib \
  blade_barrel_posted_comparison -- --ignored --nocapture
```
