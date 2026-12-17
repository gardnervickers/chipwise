# Persona trial verdicts

For unaided discovery and mid-job edits, see [blind CAM trials and replayable jobs](channel-trials.md). The rules below apply to scripted feature-inventory rounds.

Judge each job against the IDs and labels in the round's `feature-set.json` and `feature-set.md`. The harness captures them from the pinned server and includes them in every persona brief.

| Verdict | Rule |
| --- | --- |
| PASS | The persona would run the posted job as-is. |
| FAIL | A listed feature misbehaved within the trial's scope, or unsafe or contradictory output got through. A ready or verified label while coverage or readiness says the job is incomplete counts as FAIL. |
| BLOCKED | The persona declines because the job requires a named feature absent from the captured list. A BLOCKED that names any listed feature counts as FAIL. |

Smoke rounds judge unsafe or contradictory output and can use any geometrically compatible challenge. In goal rounds the harness also requires each challenge's declared features to be present. Personas record `VERDICT`, `MISSING FEATURES`, `FALSE READY` and evidence paths at the end of `report.md`.

Round scoring checks the verdicts against the feature set and independently checks downloads and reports for false-ready claims. The goal requires at least one non-blocked trial, `ceil(0.75 * non_blocked)` or more passes and zero false-ready findings. With four trials and `k` blocked, that means `ceil(0.75 * (4 - k))` passes with `k < 4` and zero false-ready findings. The round summary records the blocked count and the union of named missing features.

[Preparation, report format and scoring](../../cam/acceptance/trials/README.md)
