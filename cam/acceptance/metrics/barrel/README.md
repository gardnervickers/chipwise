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

| Profile | Cutter | Passes | Stepover (mm) | Cutting length (mm) | Finish (s) | Peak cusp (mm) | Coverage | Gouge (mm) | Collisions |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `xyzac-table-table` | Ball4 | 53 | 1.297115 | 3323.430 | 1458.386 | 0.222497 | 100% | 0 | 0 |
| `xyzac-table-table` | Barrel | 45 | 1.519318 | 3297.631 | 1766.757 | 0.133029 | 100% | 0 | 0 |
| `xyzbc-head-table` | Ball4 | 53 | 1.297115 | 3323.430 | 1458.386 | 0.222497 | 100% | 0 | 0 |
| `xyzbc-head-table` | Barrel | 45 | 1.519318 | 3297.631 | 1766.510 | 0.133029 | 100% | 0 | 0 |

The barrel's spanwise stepover is 1.17× the Ball4 stepover. The achievable
finish takes about 21% longer on either profile. The barrel planner used
25,965 cutting samples and 0.186 s of elapsed setup and planning in the
recorded run. Timing is advisory unless the plan budget is enabled.

```sh
CHIPWISE_ENFORCE_PLAN_BUDGET=1 nix develop ~/src/github.com/gardnervickers/chipwise -c \
  cargo test --locked --profile ci -p chipwise-camcheck --lib \
  blade_barrel_posted_comparison -- --ignored --nocapture
```
