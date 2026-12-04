# Run 60 — Bracket adaptive timing and feed

Detached Chipwise `93e888d3`, NixOS, release build with `prepared-native`, Cargo jobs 8, Rayon default, and `CHIPWISE_CAM_TIMINGS=1`. Both API tests passed. The table uses revision 2 of each test, with only top roughing enabled on the whole blank. Both revisions used `em12`, 4.2 mm stepdown, 1.800 mm stepover, and the same resolved cut and entry feeds. Each test used a fresh scratch workspace to capture its canonical path in the checked plan cache. The supplied patch provided diagnostics only.

## Planning and stock replay

**Experimental took 32.481 s to plan versus 1.099 s for default Adaptive (29.5×).** Polygon-flow planning took 17.833 s (55% of experimental op plan), and the prepared audit took 11.804 s (36%). Levels 0–2 accounted for 86% of polygon-flow planning time. The other substantial costs were scheduling (1.903 s) and per-level certification (0.884 s).

| Bracket top roughing, seconds | Experimental | Default Adaptive |
| --- | ---: | ---: |
| Isolated API revision 2, op plan | 32.481177 | 1.099195 |
| Isolated API revision 2, engine stock commit | Deferred | Deferred |
| Isolated API revision 2, verification stock replay | 0.195743 | 0.207698 |
| Supplemental run with a downstream spot operation, op plan | 25.311779 | 0.846445 |
| Supplemental run with a downstream spot operation, engine stock commit | 0.129977 | 0.187384 |

The API preview defers the engine stock commit because the isolated roughing path is the last operation. The supplemental local `chipwise-cam plan` runs enabled the same downstream spot operation for both strategies, which made the engine commit roughing stock before planning the spot. The complete canonical roughing paths matched their isolated API captures for both strategies. The prepared audit is part of experimental op plan and checks each leg against the scene and evolving stock. The engine stock commit separately sweeps the full roughing path for its successor. Verification has its own stock replay timer.

Other CAM tests were active on the host during the API runs. The supplemental pair saw less contention and reproduced the roughly 30× plan-time difference. These are instrumented wall times from one Bracket case per condition. Stockview timing emits per-leg logs during the prepared audit, so the 11.804 s includes that logging overhead.

### Experimental per-level timing

All values are seconds. Level setup includes allocation of the initial cleared-column stock at level 0. The totals use the precision printed by the probe. A displayed zero means the probe rounded the phase to `0.0 ms`.

| Level | Level setup | Plan | Bridge | Certify | Append | Total |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 0.0003 | 6.8498 | 0.0000 | 0.1832 | 0.0001 | 7.0334 |
| 1 | 0.0001 | 4.2371 | 0.0000 | 0.2330 | 0.0001 | 4.4703 |
| 2 | 0.0001 | 4.2507 | 0.0000 | 0.2592 | 0.0001 | 4.5101 |
| 3 | 0.0001 | 0.7579 | 0.0000 | 0.0605 | 0.0000 | 0.8185 |
| 4 | 0.0001 | 0.7538 | 0.0000 | 0.0607 | 0.0000 | 0.8146 |
| 5 | 0.0001 | 0.6685 | 0.0000 | 0.0576 | 0.0000 | 0.7262 |
| 6 | 0.0001 | 0.3147 | 0.0000 | 0.0296 | 0.0000 | 0.3444 |
| **Total** | **0.0009** | **17.8325** | **0.0000** | **0.8838** | **0.0003** | **18.7175** |

| Experimental prepared pipeline | Seconds |
| --- | ---: |
| Schedule | 1.9028 |
| Stock model | 0.0000 |
| Per-level subtotal | 18.7175 |
| **Generate, including the three rows above** | **20.6209** |
| Assemble | 0.0011 |
| Validate, including feed histogram and audit setup | 0.0033 |
| Prepared audit, 13,298 legs | 11.8035 |

| Prepared pipeline phase | Seconds |
| --- | ---: |
| Schedule, inside generate | 1.9028 |
| Stock model, inside generate | 0.0000 |
| Generate, including all per-level phases and terminal retract | 20.6209 |
| Assemble | 0.0011 |
| Validate, including histogram construction and logging | 0.0033 |
| Prepared audit, 13,298 legs | 11.8035 |
| **Generate + assemble + validate + audit** | **32.4288** |

The prepared audit checks the legs against the scene and assembly and updates an evolving dexel stock snapshot during the walk. The 13,298 stockview sweep timers inside the audit sum to 7.937 s (67% of audit wall time). The separate engine stock commit bulk-replays the entire canonical operation once a later operation needs its stock. Enabling `top-spot-f0fad318c0566cea` after roughing in the supplemental release CLI run triggered that commit. Both supplemental roughing `Toolpath` objects matched their isolated API counterparts exactly. The comparable bulk commits both took under 0.2 s. The default planner exposes its own `PlanTimings` in the raw log, including 0.668 s for pattern, 0.297 s for clearance, and 0.121 s for linking in the isolated run.

I ran the requested API tests sequentially with `CARGO_BUILD_JOBS=8`, `-j 8`, default Rayon threads, `CHIPWISE_CAM_TIMINGS=1`, and a 1,200 s test timeout. Both passed. Other CAM jobs were active on the host during the primary runs. These are single wall-clock measurements under concurrent host load. The supplemental pair reproduced an approximately 30× op-plan gap with more CPU headroom. Timing mode emitted 53,192 stock-replay log lines inside the experimental audit, so the audit measurement includes logging overhead.

## Canonical feeds

Every experimental `Cut` move uses **F 4999.995203 mm/min**. That value also covers 162 ordinary `Link` moves and 35 `Retract` moves. The **F 714.141562 mm/min** entry feed covers exactly 24 `Link` moves, all vertical descents through clearance with zero XY displacement. The adapter assigns those legs plunge speed with travel intent, and canonical assembly labels them `Link`. This Bracket path has zero cutting `Plunge`, `Ramp`, or `Lead` moves. Default Adaptive uses the same two programmed feeds with its one low-feed move classified as a `Plunge`. Rapids in both paths have no programmed F.

Lengths are 3D tool-tip distances. Feed values are displayed to six decimal places. The exact values are in the TSVs and the experimental probe log.

| Strategy | Move kind | F (mm/min) | Moves | Length (mm) |
| --- | --- | ---: | ---: | ---: |
| Experimental | Cut | 4999.995203 | 12,903 | 13,905.8 |
| Experimental | Link | 4999.995203 | 162 | 679.9 |
| Experimental | Link | 714.141562 | 24 | 73.8 |
| Experimental | Retract | 4999.995203 | 35 | 373.6 |
| Experimental | Rapid | — | 174 | 9,447.8 |
| **Experimental total** | | | **13,298** | **24,480.9** |
| Default Adaptive | Cut | 4999.995203 | 13,530 | 13,253.7 |
| Default Adaptive | Lead | 4999.995203 | 7 | 90.4 |
| Default Adaptive | Link | 4999.995203 | 6,740 | 19,372.0 |
| Default Adaptive | Plunge | 714.141562 | 1 | 14.3 |
| Default Adaptive | Retract | 4999.995203 | 7 | 16.1 |
| Default Adaptive | Rapid | — | 373 | 18,140.8 |
| **Default total** | | | **20,658** | **50,887.3** |

| Strategy | F (mm/min) | Moves across kinds | Length (mm) |
| --- | ---: | ---: | ---: |
| Experimental | 4999.995203 | 13,100 | 14,959.3 |
| Experimental | 714.141562 | 24 | 73.8 |
| Default Adaptive | 4999.995203 | 20,284 | 32,732.2 |
| Default Adaptive | 714.141562 | 1 | 14.3 |

[Experimental canonical XY plot](experimental-canonical.png). The dots show moves with no XY displacement.

## Diagnostic LinuxCNC post

The direct post with the normal roughing settings refused a lateral rapid below the work-coordinate clearance floor of Z10 mm. The readback checker reported missing clearance certification at lowered item 280, canonical span 279, NC line 298. The scratch post for the feed plot used the same captured motion and machine through canonical-verification lowering, omitted the post-specific roughing rapid-clearance floor, and selected exact path control. The emitted NC stayed in `/tmp/s5-run60/` as a plotting input.

| Posted motion | F (mm/min) | Moves | Length (mm) |
| --- | ---: | ---: | ---: |
| G1 | 4999.995203 | 13,100 | 14,959.3 |
| G1 | 714.141562 | 24 | 73.8 |
| G0 | — | 175 | 9,457.8 |

Independent LinuxCNC interpretation matched all three bins from the plot parser. The 24 slower G1 moves remained vertical descents, and no additional F values appeared. The known work-coordinate motion includes an extra 9.95 mm initial axial rapid before the canonical path. [Diagnostic posted XY plot](experimental-posted.png)

## Evidence

- [Release build](release-build.log), [experimental API test](experimental.log), [default API test](default.log), [extracted S5 and CAM timing lines](probe-lines.log)
- [Experimental supplemental commit](experimental-commit.log), [default supplemental commit](default-commit.log)
- [Experimental canonical feed TSV](experimental-feed.tsv), [default canonical feed TSV](default-feed.tsv), [diagnostic posted feed TSV](experimental-posted-feed.tsv)
- [Normal direct post refusal](post-strict.log), [diagnostic post test](post-test.log)
