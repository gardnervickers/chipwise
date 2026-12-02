# Persona round goal-r2 triage and comparison with goal-r1

Server: main `207d452a` on 127.0.0.1:8795. Seed 20261201, with the same four trials and the same generated challenge part as goal-r1. Budgets were 45 minutes or 60 tool rounds. Fresh Codex personas ran at medium effort on 1 December 2026, 16:35–17:06 EST. To respect the one-Codex-job rule, they ran **one at a time**. In r1 all four ran at once, so first-plan latency is not directly comparable. Node was on the persona PATH this time, fixing r1's harness gap.

## Score

- G-code out: 4 of 4. Bracket, manifold and the challenge part posted two setups (flip G54/G55). Mold posted one setup on a plate.
- Would run as-is: 0 of 4. Every setup sheet now says **POSTED – PART INCOMPLETE**, and every persona held the programs.
- Challenge honoured: 1 fully (challenge part, one-way X finish pattern), 2 partially (manifold, mold, both Delrin), 1 not met (bracket Ra finish).
- Checker: MANUAL on all four (each challenge needs judgement), with no FAILs.
- Simulation, scored with the true posted stock box: 0 collisions on every setup-1 program. The scorer's default nominal stock box is centred, while the posts use a front-left origin. That default reported false "rapid into stock" contacts. This is a harness bug (H1).
- Events: 23 operation refusals (r1: 9), 17 stuck-pending (r1: 18), 4 API errors (r1: 3), 0 seek timeouts. The slowest single plan was 42 s (r1: 113 s with four concurrent jobs).
- Struggles: 4 BLOCKER, 11 major, 3 minor (r1: 8, 13, 7). Each BLOCKER is now a persona withholding release for incomplete coverage, not a dead end in the UI.

Verdict against the goal: **not met yet, but much closer**. The structural gaps from r1 are gone: second setup and flip, flat finishing, honest readiness labels, hole correctness, and import that no longer looks frozen. What remains is mostly **stock left for finishing**: roughing leaves more than the finish ops accept, so they switch themselves off.

## Comparison with goal-r1

| r1 finding | r2 outcome |
|---|---|
| B1 import looks frozen (3 personas) | **Fixed.** No persona reported a frozen import. Runs were sequential, so confirm under load. |
| B2 Delrin preset picks M7 the post rejects | **Fixed** for automatic coolant. The post-capability blocker now names the cause at verify. **Residual:** the UI still *recommends* Air for Delrin. Two personas selected it and hit 5–14 blockers (N7). |
| B3 sheet hole Z vs G83 | **Fixed.** No discrepancies reported, and the bracket sheet lists the Ø9 breakthrough clearance (2.8 mm). |
| B4 drill breakthrough unchecked | **Fixed.** Default vise support follows the drills, and the sheet states the clearance. |
| B5 manifold bottom roughing fails | **Improved.** The bottom program generates. The top-side pockets now carry the coverage problem (N1). |
| B6 facing returns at raw-stock Z0 | **Fixed.** Returns run at Z7.1 (challenge part, lines 19–122). |
| B7 ops without strategy offered | **Fixed.** No "no strategy" refusals. |
| B8 top facing locked at 1 mm, no skin | **Partly.** Facing is editable, but it still cuts to final Z ahead of a dedicated finish (N3). |
| B9 challenge Ø5 entry_blocked | **Fixed.** The holes generate (Ø4.2 peck to Z−14). |
| B10 Delrin two finish levels, rubbing | **Fixed** for the profile: one full-depth pass with no spring. The rubbing note persists as a review item (E4). |
| B11 READY TO RUN despite gaps | **Fixed.** The label is now "POSTED – PART INCOMPLETE". Readiness still shows 0 blockers while finishes are switched off (N8). |
| B12 edits lost on reimport | Not exercised. Leila's saved-job reopen preserved her edits. |
| E1 flat finishing | **Landed.** The challenge pattern was met. The bracket Ra pass exists but cuts air (N3). Pattern fidelity issue in N6. |
| E2 automatic flip | **Landed.** Three of four jobs have two setups. The bracket flip was gated by locating-surface checks (N4). |
| E3 wall finishing | **Landed**, but those finishes switch off for excess incoming stock (N1). |

## Real bugs (new or residual)

| # | Bug | Trials | Evidence (under `~/chipwise-trials/rounds/goal-r2/`) | Acceptance condition |
|---|---|---|---|---|
| N1 | Roughing leaves more stock than the floor and wall finishes accept, so the planner switches the finishes off. Manifold has 10 finishes off: the Z−16 wall carries ≥3.00 mm against a 0.40 mm radial limit, and the floor 2.42 mm against 0.30 mm. The challenge part's pockets keep 3.38, 3.88 and 0.73 mm. Bracket floor and shoulder finishes are off. This is the main blocker. | manifold, challenge, bracket, mold | `manifold-leila/screens/08-verification-findings.png`, `challenge-jen/screens/13-final-verification.png`, `bracket-marcus/screens/07-readiness-blocked.png` | On the default sample jobs and the seeded part, roughing (or an automatic rest-roughing step) leaves every finish within its limit, and all suggested finishes generate. |
| N2 | Adaptive and pocket geometry robustness. "Stock is too large at this tolerance" (challenge Z−5 pocket, both Adaptive and Pocket). "invalid planar topology: removing a short edge would collapse a generated boundary" (manifold grouped floors at Z−7, Z−16 and Z−23). "quantization collapsed an input boundary" (mold T34 roughing). | challenge, manifold, mold | `challenge-jen/screens/04-adaptive-refused.png`, `manifold-leila/screens/11-pocket-target-result.png`, `mold-rosa/screens/05-small-tool-rough-refused.png` | Each repro plans. A regression test covers each one. |
| N3 | Facing cuts to final Z with zero allowance even when a separate flat or Ra finish follows, so the finish cuts air. The 0.2 mm finish-skin requirement can't be met by default. | bracket, manifold, challenge | `bracket-marcus/bracket-setup1.ngc` L26 vs L61–75; `manifold-leila/report.md` | When a finish op targets the same face, the facing leaves the finish allowance (default 0.2 mm, editable) and the finish removes it. |
| N4 | The bracket flip is gated: "Top locating surfaces were not accepted" or a generic locating-surfaces message with two Facing ops. Pre-skim fields accept values that verification later rejects (stepdown 0.9 against a 0.7 limit, engagement 10.5 against 5.1). | bracket | `bracket-marcus/screens/06-bottom-setup.png`, `15-two-facing-flip-blocked.png`, `16-pre-skim-verification.png`, `18-final-verification.png` | The default bracket flip generates. The locating-surface message names the face and the missing condition. Field validation matches the verify limits. |
| N5 | Enabling holding tabs on the outside profile (defaults: 4 tabs, 3 × 1 mm) turns a generated profile into "No toolpath generated". | mold | `mold-rosa/screens/04-profile-tabs-refused.png` | Default tabs on the mold profile generate. |
| N6 | The flat finish with Parallel/One-way posts curved cleanup moves at the final plane (challenge part, lines 2914–2950 of the first post). | challenge | `challenge-jen/challenge-16653068502039449290-setup1.ngc` L2914–2950 | A Parallel/One-way flat finish emits only straight one-way strokes plus retracted links, or clearly separates an optional cleanup pass. |
| N7 | The Delrin material still recommends Air (M7) in the UI when the selected post can't emit it. Explicit Air then blocks every op. | manifold, mold | `manifold-leila/screens/05-air-blast-blocks-linuxcnc.png`, `mold-rosa/screens/03-air-post-blockers.png` | The recommendation and choices only offer coolant the post declares, or mark Air "not supported by this post". |
| N8 | Readiness shows 0 blockers and "No verification problems" while ten suggested finishes are switched off for residual stock. The switched-off count also differs between readiness and the setup sheet. | manifold, mold | `manifold-leila/log.md` 16:47, `mold-rosa/report.md` | Readiness lists switched-off coverage as a top-level finding with the residual amount, and the count matches the sheet. |
| N9 | Re-enabling "Finish open pocket floor" after an added adaptive pocket gives a stock-link blocker at X28 Y42 Z−11: "incoming stock could not be verified within 0.30 mm". | bracket | `bracket-marcus/screens/14-verification-link-blocker.png` | The finish plans after the added pocket. A regression test uses that sequence. |
| N10 | Minor. The setup-sheet retract (20.5 mm) differs from the program's first approach at Z10 (manifold bottom, line 16). | manifold | `manifold-leila/report.md` | The sheet and program agree on clearance and retract heights. |

## Expected gaps and harness items

- **E4 (unchanged).** Rubbing, chip evacuation and G61 exact-path on segmented adaptive are machine-proof items. A G64 P option in the post is still worth adding.
- **E6.** Plate workholding has no clamp or retention model, and the automatic flip only supports the default vise (mold).
- **E7.** The bracket's 6 mm slot has no Slot strategy. Pocket with a 4 mm tool was the workaround.
- **H1 (harness).** `score_trial.py` should take the stock box from the posted program header (`Stock = L x W x H`, front-left/top origin) when `--stock` is omitted. The centred nominal default caused false collisions.
- **H2 (harness).** Playwright ESM `import()` ignores `NODE_PATH` (two personas fell back to `require`). The brief's snippet should use `createRequire`, or the harness should set up an import map.

## Suggested order

N1 first (rest roughing or finish-allowance handoff; it gates the most coverage), then N3 and N2. N4, N7 and N8 are small and user-facing. Rerun the same seed when N1–N4 land, with all four personas run concurrently once to confirm B1 under load.
