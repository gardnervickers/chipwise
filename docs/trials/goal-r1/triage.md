# Persona round goal-r1 triage

Server: main `bf28e017` on 127.0.0.1:8794. Seed 20261201. Four fresh Codex personas (medium effort), run concurrently at 08:42 EST on 1 December 2026; all finished within about 15 minutes.

## Score

- G-code out: 4 of 4. Every persona posted and downloaded LinuxCNC programs, setup sheets and saved jobs.
- Would run as-is: 0 of 4. All four held the programs for rework.
- Challenge honoured: 0 fully, 3 partially (manifold, mold, challenge part), 1 not met (bracket Ra finish).
- Checker: MANUAL on all four. Each challenge needs a human judgement, and no FAIL checks were found. Native simulation was stock-only (no aligned part), so it shows 0 collisions but cannot measure gouge or leftover.
- Events: 9 operation refusals, 18 stuck-pending episodes (15 s client threshold), 3 API 422s (rejected geometry selections), 0 seek timeouts.
- Struggles: 8 BLOCKER, 13 major, 7 minor in total. Most BLOCKERs are the persona refusing release, not dead ends in the UI.

Verdict against the goal ("a fresh machinist finishes a real job and meets a random shop challenge with only minor struggles"): **not met**. The pipeline produces safe-looking, postable code for all four parts, but finishing coverage and several shop-facing defaults fall short.

## Real bugs (fix packages)

| # | Bug | Trials | Evidence | Acceptance condition |
|---|---|---|---|---|
| B1 | Import looks frozen. Every import stage stays at 0% while the first plan runs (22–113 s per job with four jobs planning at once). The viewport stays blank, and posting and saving are unavailable. Three personas retried or reloaded. | bracket, mold, manifold | `events`: revision-1 plans of 112.6 s, 58 s and 22 s; 18 `stuck_pending`; `mold-rosa/screens/02-import-stalled.png`, `bracket-marcus/screens/09-open-step-retry-stalled.png` | The model and setup show as soon as STEP analysis finishes. Progress advances per operation while planning. A cold default-job plan on one job stays under its budget. |
| B2 | The Delrin material preset selects M7 air blast, which the LinuxCNC dialect cannot post. Verification passes, then the post fails with "The dialect does not declare this coolant output". | manifold, mold | `mold-rosa/screens/10-air-post-failure.png`, `manifold-leila/screens/08-post-coolant-block.png` | Material presets only choose coolant the selected post declares, or fall back with a visible note. Verification catches unpostable coolant before the post step. |
| B3 | The setup sheet's hole bottom disagrees with the program. It reports a positive Z bottom (+17.0 and +13.0) while the G83 drills to Z−30.70 and Z−14. | bracket, challenge | `bracket-marcus/bracket-setup1.ngc` L87764–87766 vs. the sheet; `challenge-jen/...-setup1.ngc` L26870 | The sheet's per-op bottom Z equals the posted minimum Z in the same work frame. A test compares the two for the hole ops. |
| B4 | Through-drill breakthrough is not checked against workholding. On the bracket, the G83 reaches Z−30.70, 3.7 mm below the 27 mm blank in a vise on parallels. | bracket | L87764, L87766 | Breakthrough below the stock bottom is checked against the fixture and parallels, or refused with the location. The setup sheet states the required clearance. |
| B5 | Bottom-setup roughing on the manifold after the flip fails with "No load-bounded roughing pass reaches material at level −10.8 mm", and also with 1.8 mm stepdown and 12% engagement. Selecting the 50 × 30 pocket or its floor (face-51) is rejected as "no reachable geometry". | manifold | `manifold-leila/screens/21-*.png`, `22-*.png`, `23-*.png`; two POST /ops 422s | The default manifold bottom setup can enable adaptive roughing of the bottom pocket. Selecting the recognised pocket or floor is accepted. |
| B6 | Facing links return diagonally at the nominal raw-stock top (Z0) between strokes, with no clearance over high spots. | challenge (likely all facing) | `challenge-jen/...-setup1.ngc` L20–24 | Facing returns run at least the configured clearance above the incoming stock top, or are retracted. A test covers it. |
| B7 | The workbench offers operations that have no strategy. Enabling "Finish flat faces" (Parallel/One-way) or the top Ra finish yields "No strategy", and the wall finish at Z−16 does the same. The UI shows the controls and only refuses after a replan. | bracket, manifold, challenge | `bracket-marcus/screens/13-readiness-findings.png`, `challenge-jen/screens/07-finish-no-strategy.png`, `manifold-leila/screens/12-*.png` | Ops without a registered strategy are hidden or visibly marked unavailable before they are enabled. The flat-finish strategy itself is E1. |
| B8 | Manual facing on a recognised top face is rejected as unreachable (POST /ops 422), and generated Face stock depth is locked at 1.0 mm. Users cannot leave a 0.2 mm top skin. | bracket | `bracket-marcus/screens/14-facing-workaround-rejected.png` | A facing op can target the recognised top face, and its depth and allowance can be edited. |
| B9 | The challenge part's preplanned Ø5 hole is refused with `entry_blocked` at X85 Y18 Z−12. | challenge | `challenge-jen/screens/11-hole-refusal.png`; `op_refused` Pattern/entry_blocked | The hole plans after the roughing that clears its entry, or the default job orders it after that roughing. Needs a repro on seed 20261201's part. |
| B10 | Delrin defaults: the plastics preference generates two outside-finish levels where the challenge expects one full-depth pass, and the outside-profile finish data warns of rubbing (0.033 mm vs. 0.053 mm minimum chip). Both personas had to override. | manifold, mold | `manifold-leila/log.md` 08:51, `mold-rosa/log.md` 08:54 | The Delrin preset yields one full-depth finish pass with zero spring passes. Its finish feed and speed clear the minimum chip thickness without a warning. |
| B11 | The setup sheet says "READY TO RUN" when coverage is incomplete (missing finish, unprofiled band, no second setup). All four personas called the label misleading. | all | setup sheets | The label reflects coverage and readiness findings, not just post readback. |
| B12 | Minor: explicit flood and wall-allowance edits were lost on reimport. | bracket | `bracket-marcus/log.md` | Edits survive reimport of the same STEP, or the UI warns first. |

## Expected gaps (not bugs at this milestone)

- **E1. Flat or planar finishing strategy** (Ra finish, parallel one-way top finish). Not implemented yet, so B7 is the UI side of it. This was the bracket and challenge-part challenge, so it is the single biggest reason those challenges were unmet.
- **E2. No automatic second setup or flip to finish the lower band and bottom.** Bracket, mold and the challenge part are single-setup with the vise-limited profile. Personas wanted a planned flip. The manifold has two setups but fails at B5.
- **E3. Wall finishing for pockets and riser steps** (the Z−16 wall finish has no strategy). Coverage notes flag pockets, riser and step levels.
- **E4. Rubbing and dwell, chip evacuation, and the G61 exact-path mode on segmented adaptive.** These are machine-proof items. G61 versus G64 P is worth a post option later.
- **E5. The scorer's simulation was stock-only.** Aligned part meshes per setup would give gouge and leftover numbers. This is harness work.
- Harness: Node was not on the persona PATH (minor in all four). Add Node to the persona environment next round.

## Suggested order

B1 (import and first-plan latency plus progress), B2, B3 and B6 (small, shop-critical), B5 and B9 (planning defects), B7 and B8 with E1 (finishing), then B10 and B11. Rerun the same seed with fresh personas once B1–B3 and B5–B8 land.
