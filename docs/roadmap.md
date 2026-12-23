# Chipwise architecture roadmap

[Roadmap #19](https://github.com/gardnervickers/chipwise/issues/19) owns priorities and current status. This is the engineering plan behind it. The [kernel map](kernel.md#where-a-decision-belongs) describes what exists. The changes below are proposals, grounded in the December 22, 2026 [baseline](https://github.com/gardnervickers/chipwise/commit/46b5c39f7601609fac473c1681ea412e02377a3d).

**Make it possible to follow one machining request from the operator's pick to the material the posted cutter actually reached.** A machinist should be able to tell what limited a cut, change one thing and see the consequence quickly. A second application should get the same answer without borrowing policy from the workbench.

The first demonstration is small. Ask Adaptive to rough an exterior to Z−6 mm with 0.25 mm bottom stock. A modeled vise limits the accessible floor to Z−2.855. The program reaches Z−2.605. Show all three heights and the reason, point to the affected region, change only the modeled obstruction and recover Z−5.750. Undo restores the explanation and the original program. Repeat with a different constraint on a different operation. A successful export alone answers none of the operator's depth questions.

## What should stay stable

- The workbench, [batch client](../crates/chipwise/examples/coupon.rs) and [indexed client](../crates/chipwise/examples/slicer_client.rs) use the same native kernel. A UI can change how it asks the question. A new strategy can change how it proposes cuts. Both keep the same verification and export path.
- Start with a blank job, explicit geometry and a named tool recipe. Run the [cutting calculator](../cam/API.md#tool-recipes) on request. Keep recognition local to facts an operation needs, such as the axis of a selected bore. Suggestions and autonomous job authoring can remain separate clients.
- Treat [axes as constraints](kernel.md#axes-are-constraints). Preserve the process goal, physical units, authored choices and known curves as far as the machine and post allow. Keep controller trajectory execution, physical calibration and workholding validation outside the planning library.

## What the last round changed

We can now distinguish a guiding surface from a physical permission to cut. Strategies declare permitted order, direction and starts. A route checks entries, cuts, connections, withdrawal and feasible joint choices against the stock it actually encounters. Preserve these distinctions. The next work connects the results and reduces the cost of obtaining them.

| Observation | Consequence for the design |
| --- | --- |
| Of 25 unfamiliar primary parts, 18 could be scored in the same frame across three builds. The same 17 met the sampled roughing goal on each build. On the latest build 18 of 25 met it, one missed, five failed import and one posted result could not be scored. | A selective top-side trial cannot estimate general success. Count import, authoring, execution and measurement failures separately. Challenge the test itself with a known failure. |
| The vise example and a related part missed their requested floors. The gap list described only levels that made it into the schedule. | Capture restrictions where the effective objective is computed. A later residual-stock warning cannot reconstruct excluded work. |
| The Ø6 island job took 9.39 and 9.47 seconds on `a7d29fc80`, then 33.93 and 34.04 seconds on `46b5c39f7` in opposite-order pairs. All four programs matched byte for byte. | Measure the cost of alternatives, including abandoned attempts. Faster planning must preserve the ability to recover a legal route. |
| The reserved 47 requests produced the same results before and after correcting 17 failures found by the integrated suite. In one case reordering dependent rings raised sampled engagement to 135°. Restoring precedence brought it to 87.5°. | A holdout can miss a whole category. Vary stock history, permissions and machine constraints as well as geometry. Keep both kinds of tests. |

The external comparison used `c87d7ff0a`, `a7d29fc80` and `46b5c39f7`. Each primary job had one top-side Ø4 Adaptive operation with a declared depth 2–8 mm below stock top. Related variants and transformed copies were separate controls. These are software observations. None measures physical finish, safe grip, actual controller motion or comparative performance against a commercial CAM suite.

## How to divide the work

| Session | Starts with | Owns | Hands off |
| --- | --- | --- | --- |
| [A · Independent checks](#a-independent-checks) | Two analytic parts and a known broken build | Reusable jobs, measurement and scoring outside the planner | Frozen inputs, expected decisions and a command that fails for the right reason |
| [B · Explain the cut](#b-explain-the-cut) | A restricted floor and a missing interval | Intent, retained results and presentation in all clients | One stable way to inspect restrictions, omissions and their source |
| [C · Finishing cost](#c-finishing-cost) | Ø6 island with identical output | Route search and stock checks during linking | A qualified speed change or a measured reason to reject the proposed shortcut |
| [D · STEP intake](#d-step-intake) | A valid shape that fails after re-export | Pinned geometry dependencies, source binding and reimport | A reduced reproducer, a capability boundary and a verified dependency change if feasible |

**With one session**, save the smallest A reproductions, do B, then C and D. **With two**, pair A with B, then C with D. **With three**, start B, C and D together after freezing the examples below. **With four**, A can independently build and challenge the checks while the other three reproduce on their own branches. A owns the shared fixtures. Give C the island input hash as soon as it exists. Keep the remaining challenges private until candidate behavior is fixed.

The owners can work concurrently on the baseline. Use one quiet host at a time for timing comparisons. Keep D's dependency pin fixed for the other comparisons. Land the measurement controls first, integrate B and C separately, then take D and replay the combined jobs. This order isolates changes in face identity, tessellation and timing. A dependency fix can ship independently if it preserves the existing reader contract.

**Where to stop and coordinate.** B consumes existing delivery records. C owns their production during route search. If a missing distinction requires changing those records, freeze the smallest producer and consumer example together before either owner changes the type. D supplies source identity and geometry availability. B carries them through results without rematching faces. A reads public outputs. It must be possible to run the checks against the old binary. Keep changes to shared types, fixture registries and dependency pins with one writer each.

For a fresh session, give the owner the demonstration, one lettered section and the specific decision to make. Ask for the first divergence, a general rule, the result on a different input, a case that must still refuse, the changed paths and a reproduction command. Keep the logs with the run. Bring the lead a design question only when the answer changes another owner's contract.

## A. Independent checks

**Goal.** A fresh checkout can answer whether an unfamiliar job improved and identify the first point at which it changed. Start in [CAM acceptance](../cam/acceptance/README.md), [metrics](../cam/acceptance/metrics/README.md) and the [paired measurement tools](benchmarks.md). Keep the scorer independent of production path construction. Use generated or redistributable inputs. Reproduce the physical question even when an original STEP file is private.

1. Save the input solid or generator, units, physical datum, exact stock and workholding, selected geometry, operation order, cutter and copied recipe. Record the **read-back** setup, overrides, import settings, build, worker counts and emitted file identity. Verify the coordinate transform with asymmetric landmarks before scoring.
2. Declare reachable targets, protected regions, expected refusals and sampling uncertainty before planning. Decode the emitted motion. Compare cutter sweeps to independently constructed sections or analytic surfaces. A missing file, unsupported decoder command, unknown frame and intended refusal need distinct outcomes. Use the native machine replay for rotary motion beyond the [three-axis reader's scope](../cam/acceptance/check_ngc.py) and cross-check physical landmarks independently.
3. Demonstrate sensitivity. Replay a known bad order from `19154930d` against `46b5c39f7`, or deliberately remove a required finishing interval in an isolated test input. The measurement must locate the defect. Changing an irrelevant identifier should leave the answer unchanged. If both appear successful, repair the measurement before interpreting a pass.

### Reproducible starting cases

Use a 72 × 56 × 12 mm block with its top at Z0. Coordinates below are millimetres from the minimum X and Y corner. Start with a generic three-axis LinuxCNC job, envelope stock and no modeled fixture for these software comparisons.

| Case | Physical request | Check |
| --- | --- | --- |
| Island | 36 × 28 pocket, R5 corners, centre (29, 29), floor −4. Preserve an R3.25 island at (34, 25). Select the floor for Adaptive with wall 0.20 and bottom 0.15, then Flat Finish with zero stock. Use Ø4 and Ø6 flat tools in separate jobs. | Cover the reachable floor at depth, preserve the island and walls. Time the Ø6 case separately. |
| Oblique slot | 32 × 11 capsule at (29, 29), rotated 25°, floor −5. Pick the floor for Slot, zero stock. | Check both ends and the floor. A 3.2-wide version with Ø4 must specifically refuse and emit no cutting moves. |
| Changed surroundings | Translate the solid and setup together, rotate by 90°, or add a remote Ø5 through bore at (62, 11). Change one variable per run. | Compare in physical coordinates. Verify that import normalization actually exercised the intended transform. |

For comparison with the December coupons, sample spindle-on feed sweeps at ≤0.10 mm spacing. Check a 0.70 mm floor grid inset 0.50 mm from all boundaries, including the island. Require all sampled floor points within 0.045 mm of depth with 0.08 mm radial slack. Flag wall penetration over 0.12 mm or over-depth over 0.045 mm. These are the experiment's detection limits. They confer no production tolerance or continuous clearance guarantee.

**Done when** another session can reproduce a positive, a specific refusal and a detected defect, then identify the first differing operation or program interval from a short report. Keep the slow rotating set outside the fast gate. Add a fast regression for each demonstrated class of failure.

## B. Explain the cut

**Goal.** Let the operator answer “Why did it stop there?” without comparing the model, a warning string and a line of G-code by eye. Start with [resolved intent](machining-intent.md#who-decides-what), [roughing limits](../crates/chipwise-cam/src/operation_targets/roughing_limit.rs), [omissions](../crates/chipwise-cam/src/omissions.rs), [delivery](../crates/chipwise-camcore/src/link/delivery.rs) and the [release decision](../crates/chipwise/src/release/decision.rs).

| Question | Authoritative observation | What it cannot establish |
| --- | --- | --- |
| What did I ask for? | The operation, selected group, source references, frame, overrides and requested limits | Access to that geometry |
| What constrained it? | The resolver's effective domain, allowance and the constraint that changed it | Whether a pass ran |
| Which passes arrived? | The retained attempt's directed visits, omitted source intervals and reasons | Removal everywhere between passes |
| What did the tool reach? | Decoded motion and local material observations at an identified revision, location and resolution | Physical dimensional acceptance |
| May this program be exported? | The shared decision for the current program and its verification inputs | Completion of every machining objective |

### First implementation

1. Trace the vise case through existing values first. The local CLI warning experiment preserved seven programs byte for byte. Check whether that change has landed before starting. Use it as a presentation control. Avoid inferring scope from a stock-warning threshold or the lowest Z anywhere in a setup.
2. Preserve each binding restriction with the affected objective. Keep the original and effective limit, the relevant frame, the source of the restriction and any independent allowance. Apply the allowance once. Distinguish an explicit leave from a workholding restriction, a region already clear, a requested path dropped during linking and a question the provider could not answer.
3. Join those facts to the **retained** operation using existing identities. A single status for a whole operation loses the difference between two selected floors. Inspect a changed or empty group and a retained sibling independently. Keep the cause typed until rendering. If the existing values suffice, the change belongs entirely in the consumers.
4. Start with the Rust client and CLI. Show the same facts in [Machining target](../crates/chipwise-cam-server/src/presentation/machining_target.rs), the workbench and setup report. A draft may explain the proposed limit before a toolpath exists. Label it provisional. Discard superseded observations, including a rejected route's gaps. Preserve existing release policy and the prior program's identity.

### How far to generalize

Start with one read-only view over the existing target, omissions and result. Join by operation and objective within the retained plan. Include the directed source interval only when one exists. Keep different kinds of observation distinct. A single “percent complete” would be misleading for each of these callers.

| Caller | Preserve | Independent challenge |
| --- | --- | --- |
| Adaptive and rest roughing | Accessible domain before scheduling and residual material inside it | Same total residual volume, different reachable depths |
| Drilling and boring | Each mouth, modeled exit, stock exit and commanded tip depth | Same diameter at different elevations with one interrupted exit |
| 2D Contour and Flat Finish | Directed source spans, local allowance, tabs and gaps | Full depth on one wall and a missing section of another |
| Surface and wrapped finishing | Contact patch, seam, orientation and unsupported portions | Equivalent physical faces split or parameterized differently |

Add each consumer only after a failing example shows what is missing. An absent built-in objective from a custom strategy stays unavailable. If a shared contract must change, use two real consumers, freeze the interface and hold back an additional caller. Remove any client calculation superseded by the shared result once the same answer is demonstrated in both hosts.

**Challenge it.** Use two floors at −8 and −3 with a modeled exterior limit at −4. Only the deeper objective should be restricted. Compare with an intentional allowance yielding the same deepest tip. Then try an interrupted wall where one required interval is missing despite reaching full depth elsewhere. Change the fixture, undo and reopen. A cancelled draft cannot replace a retained result. A deliberately blocked setup must still produce no file.

**Done when** the machinist can identify the limiting input and the exact affected work in both hosts, including a partial result, without changing any formerly qualified motion. Check [native intent previews](../crates/chipwise/tests/plan_preview/intent.rs), [CLI post](../crates/chipwise-cam-server/tests/api/post.rs) and [real browser readout](../cam/workbench/tests/browser/machining-target.browser.mjs). For [#109](https://github.com/gardnervickers/chipwise/issues/109), verify [the existing preview](../cam/workbench/tests/browser/boundary.browser.mjs) against the applied boundary before adding any selection logic.

## C. Finishing cost

**Goal.** Recover the Ø6 island regression while keeping the ability to revise an early choice when a later arrival or exit fails. Start in [route search](../crates/chipwise-camcore/src/link/routes/search.rs), [finish-stock checks](../crates/chipwise-camcore/src/link/finish_stock.rs), [motion trials](../crates/chipwise-camcore/src/motion.rs) and [stock queries](../crates/chipwise-stockview/README.md#choosing-a-stock-query).

**Why here.** A separate instrumented run measured Flat Finish planning at 8.18 versus 32.15 seconds. Adaptive stayed near two seconds. The profile concentrated in `CuttingReplay::query_hull` and `Sweep::covers_point`. A local experiment reusing successful checks of identical directed passes cut roughly 34 seconds to 30. Most of the cost survived. Treat that experiment as a control.

1. Count candidates considered, rejected and completed. Attribute time and stock reads to arrivals, material checks, connectors and withdrawal, including failed branches. Split work shared by every candidate from work that depends on a particular accepted prefix. Record peak retained bytes and cancellation wait.
2. Choose **one** optimization based on that split. For repeated prefixes, share immutable checkpoints only where the exact checked motion, starting scene, stock history and policy agree. For distinct queries over long histories, try a conservative spatial rejection before exact intersection. If an alternative cannot beat the incumbent, demonstrate a bound that accounts for coverage, precedence, remaining connections, withdrawal and tie-breaking. An unknown bound keeps the candidate.
3. Keep an exhaustive small-case comparison using the original candidate set. Preserve order obligations, seam and direction permissions, exact machine pins, fallback causes and read recording. An air move can change the next approach even when it leaves stock untouched. A refused or cancelled attempt publishes no successor. Test a real reuse hit and the same endpoint reached after a changed predecessor.
4. Alternate baseline and candidate order on the same idle host, same build profile and worker counts. Measure first draft, first linked path, total planning, verification and through-post latency separately. Report all pairs and neutral or losing controls. Do a feed edit, undo and cancelled retry against independent fresh plans. Compare the selected solution, findings, stock and program bytes for any claimed transparent optimization.

**Decision.** Aim to recover at least half of the *measured regression on the same host*. Use the older build as a timing reference, the current build as the behavioral reference. Challenge with Ø4, the oblique slot, an obstructed exit that forces a different first choice, a changed stock prefix and a tilted setup. If the gain only comes from dropping legal alternatives or missing a recorded dependency, reject it. A smaller improvement needs a measured benefit on a second workload and its memory cost stated.

Keep [cold planning #76](https://github.com/gardnervickers/chipwise/issues/76) separate. Profile the saved Mold and indexed bearing-block jobs after this comparison. A larger cutter changed coverage on Mold. A warm feed edit exercised different work. Neither can be a cold control. A new stock-provider method is justified only if two callers need the same physical answer and an independent caller can use it without depending on the native grid.

## D. STEP intake

**Goal.** Find the smallest set of geometry facts required for a particular decision. A missing measurement should block every decision that depends on it. Unrelated work should remain available only when its geometry, identity and protection are independently established.

The five external import refusals came from one family. Specify requested face areas and centroids before planning. The pinned Haecceity reader could not resolve several trimmed freeform integrals. Two inputs also contained unresolved degenerate toroidal surfaces. A separate part integrated 177 of 177 faces originally and 175 after a zero-translation re-export. Translation was unnecessary to trigger the failure. Doubling the integration depth cap failed to resolve the first problem within the trial.

1. Reduce a valid failing trim to a redistributable solid. Compare the original, identity re-export, translation and a differently split edge. Verify units, solid validity, orientation, bounds and trim loops independently. Run the [pinned reader](../cam/scripts/fetch_camlib.py) through `haecceity::step::read_step` and `Part::face_moments` per face. Record failure stage and numerical uncertainty. Keep an invalid surface and malformed file as controls.
2. Trace the consumers of each measurement through [STEP source](../crates/chipwise-cam/src/step_source.rs), [placement](../crates/chipwise-cam/src/step_placement.rs) and [reimport](../crates/chipwise-cam/src/reimport.rs). Check especially whether identity, datum choice, tessellation or protection of an unselected face needs it. An incomplete solid can affect a cutter anywhere on the part.
3. If moments are essential, fix the bounded integration in the geometry dependency and pin a reproducible revision. If only descriptive, make their absence explicit and defer that request. If they participate in matching, demonstrate unambiguous rebinding without them or require repair. Never synthesize a centroid, drop an unresolved face or relax a global tolerance to make a case pass.
4. Qualify the torus subset separately. A successful integral cannot establish the missing parameter domain or connectivity. Retain an explicit refusal until an independent section and the trimmed surface agree.

**Done when** a reduced failing solid and a materially different supported trim survive import, placement, selection, reimport and the same physical cut. Challenge with ambiguous repeated faces, a unit change and a broken trim. If upstream work is required, hand off the smallest reproducer, pin, exact missing fact and blocked consumers. Count a clearer refusal separately from newly supported input.

## What these changes enable

### Inspect what was delivered

Once A can detect a missed interval and B can identify the affected objective, connect it to [local stock inspection](kernel.md#local-stock-inspection). Start with a small section at the first missed depth or along the omitted wall. Show the selected target, relevant stock before and after, and the corresponding interval of posted motion where one exists. A restriction applied before scheduling may have no program line. Explain that explicitly.

Reuse the plan's existing provenance and replay. Refine only the requested neighbourhood when a sample straddles tolerance. Expose the inspected extent, resolution and inconclusive results. A sampled witness can establish a local discrepancy. Clearing every tested point still leaves unsampled regions unknown. Keep inspection on demand and outside the export decision. Check a thin wall remnant, an actual air cut, a deliberately retained tab and a camera change at a fixed replay time.

### Extend contact geometry before adding another rotary planner

Use [the cross-hole saddle #220](https://github.com/gardnervickers/chipwise/issues/220) and [the two flute cases #396](https://github.com/gardnervickers/chipwise/issues/396) as different demands on the same boundary. Independent sessions can build the geometric oracles in parallel. Give one designer the shared contract only after the experiments establish where existing [contact](../crates/chipwise-contact/README.md), [wrapped motion](../crates/chipwise-ops-rotary/README.md) and [kinematics](../crates/chipwise-kinematics/README.md) lose information.

- **Saddle.** Map a directed source edge and adjacent surfaces to the requested chamfer width. Check cutter contact at both extrema and between them. Compare planar, tilted and several bar radii. Preserve unreachable spans. Measure the width on the part independently from tip depth.
- **Flute.** Separate a short terminal row on a cylindrical floor from a valley with varying radius across patches. Preserve winding, side and trim connectivity. Check both flanks and run-out in sections across a seam. Challenge with a closed wavy groove and an oversized cutter.

Describe contact in physical distance with uncertainty and a set of permitted tool poses wherever the geometry supports it. Try the same objective at a locked orientation, across authorized indexes and with moving axes where allowed. The strategy owns contact and process limits. The machine solver owns reachable, continuous joints. The post preserves an exact curve when representable and charges approximation to its error budget otherwise. Verify the selected winding, protected material and delivered contact after decoding. Keep explicit pins binding.

Only generalize a chart or sampling interface if these callers actually share the missing operation. A generic raster over a nonuniform chart needs local bounds relating parameter increments to physical distance. Without such bounds it must report its limitation. Prove the contract with a [blind caller](kernel.md#blind-caller-review) before widening it. A successful indexed solution is a valid endpoint.

### Reopen strategy research only with a discriminating test

For [Adaptive crossings #606](https://github.com/gardnervickers/chipwise/issues/606), the [previous experiment](research/crossings/posted.md) reduced Bracket crossings from 216 to 80 but increased fed travel. It lost time on Manifold and at Bracket's higher rapid rate. Compare continuations of whole cutting runs on connected shoulders with disconnected pockets as a control. Charge entry, finishing work transferred downstream, feed travel, retracts and planning. Check engagement, local stock and smoothness. Stop at practical parity with a [matched reference](research/roughing-breadth/README.md).

[Rotary Rough #494](https://github.com/gardnervickers/chipwise/issues/494) records a failure of a withdrawn strategy. Before considering a replacement, compare the same volume against indexed work including bore cleanup. Require a second geometry, a different incoming stock state and an obstructed control. Distinguish steep travel through air from a steep engaged cut.

## How to decide whether to continue

Use a fresh operator trial on an unfamiliar three-axis part and an indexed fourth-axis part. Start from blank jobs, allow sensible manual changes to the named tool recipe and introduce a late change to a selection, fixture or orientation. Ask the operator to predict what will be left before opening the replay. Record the first wrong prediction, whether they can find and change the limiting input, time to first useful feedback, and the final saved job. Use the [trial protocol](../cam/acceptance/trials/README.md#exploratory-trials). Compare matched settings and decoded results. Never score a shorter job that omitted work as an efficiency win.

| Decision | Evidence |
| --- | --- |
| Correctness | A supported request respects protected material, authored constraints, precedence and the selected machine solution. Unknown safety evidence cannot become clearance. A failed branch cannot advance another branch's stock. |
| Availability | A formerly refused supported example now delivers the objective, or a legitimate refusal is distinguished from search exhaustion. Report these outcomes separately. |
| Performance | A paired comparison shows lower cost for equivalent work and accounts for cold start, edit, cancellation, memory and any regressions. |
| Safeguards | An operator can distinguish configured leave, missing coverage, an advisory, a release hold and a stale preview. Residual stock alone adds no new posting gate. |

For each change, state the rule, owning layer, smallest failure, independent challenge, evidence and remaining uncertainty. Use [focused checks](integration.md) and designate one owner to run the combined suite on the exact final tree. Keep browser and physical evidence separate. If a new part exposes the same failure, revisit the representation at the first divergence. If there is no measurable distinction, preserve the simpler implementation and stop that experiment.
