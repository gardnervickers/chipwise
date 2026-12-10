# Chipwise

Chipwise provides a native Rust feeds-and-speeds backend, Fusion CAM add-ins and the native STEP-to-CAM app under `cam/`. The STEP app serves a local web workbench and uses pluggable posts. GPU simulation and browser/WASM CAM remain outside the active scope unless explicitly requested. Historical source is preserved in the main checkpoints named in README.md.

These are Gardner's standing rules for working here. They exist so that any agent can pick up work and carry it through on its own, and so that no change waits hours on a build, a test or a landing. Where a rule and a habit disagree, follow the rule.

## Working independently

The loop for any agent, inside the project or not. Each step links to its section below.

1. **Pick.** Take the highest-priority unclaimed issue in your area from the Roadmap ([#19](https://github.com/gardnervickers/chipwise/issues/19)). See [Issues and claiming work](#issues-and-claiming-work).
2. **Claim.** On the lane host run `lane-coord claim <issue> <you> <branch> -- <paths>`; it answers at once with any other work on those paths. Off the box, comment `lane-claim: <you> <branch> -- <paths>` on the issue. See [Coordination](#coordination).
3. **Branch.** Work on your own feature branch off current `main`.
4. **Build and test** only through the shared build tree, with focused coupon tests. See [Building](#building) and [Tests](#tests).
5. **Hand off.** Ratchets, push, then the handoff line. See [Handing off a branch](#handing-off-a-branch).
6. **Land.** The lane merges it; you fix only real failures it sends back. See [Landing](#landing).
7. **Close.** Close the issue naming the landing commit, tick it in the Roadmap, and file an issue for anything you deferred.

## Code layout

- The native calculator lives in `crates/chipwise-feeds/`. Python profile/catalog interfaces and calculation APIs live in `mymill_feeds/`; Fusion adapters live in `fusion_addins/`. Keep calculation code free of Fusion APIs. Configured Fusion calculations fail visibly if the selected native backend is missing or incompatible.
- Strategies and adapters read stock only through `chipwise_stockview::StockView` and keep no stock or cleared-material record of their own (ratchet: `chipwise-camcore/tests/private_stock_models.rs`).
- The application keeps a job's stock as `chipwise_stockview::StockSnapshot`, made through a `StockBuilder`, so a host can supply another stock model. It names the built-in `DexelStock` only in `chipwise-cam/src/engine/stock.rs` and in tests (ratchet: `chipwise-cam/tests/stock_model_names.rs`).
- No backwards compatibility: saved jobs, formats and APIs may change without migrations or shims. The one exception is Fusion add-in IDs, which Fusion's registration depends on.

## Building

All builds and tests on the NixOS box go through the shared cached build tree. Never build in your own worktree, and never compile the workspace cold per worktree.

- From your worktree run `~/src/github.com/gardnervickers/chipwise-wt/bin/chipwise-build <command>`. It copies your files (uncommitted too, ignored not) into a shared slot with a warm cache, queues behind other callers, and runs the command niced in the dev shell. `chipwise-status` shows who holds each slot.
- Your own runs use `--cargo-profile quick` (incremental, seconds per rebuild). Handoff commands and the lane use `--cargo-profile ci`.
- Run only focused nextest filters for what you changed. In a worker slot, never run `scripts/preflight.sh`, whole-package `scripts/rust_tests.py`, `--profile slow`, `--run-ignored`, or `UPDATE_GOLDEN`/`--bless` over a whole package. Never run `git stash` inside a slot (the stash stack is shared), and rustfmt only your own files.
- Off the box, run the same focused commands in the project Nix shell: `nix develop -c <command>`. For a worktree use `nix develop` or a `git+file://` reference, never `path:.`.

## Tests

The full suite runs in under 5 minutes ([#140](https://github.com/gardnervickers/chipwise/issues/140)).

- **Small coupons with known answers.** Each test uses the smallest geometry that shows the behaviour: built in the test, the cube in `cam/fixtures/step-units/`, or a coupon a few centimetres across with one feature under `cam/fixtures/coupons/` (with the script that writes it). It asserts an answer known independently of the code: a closed-form value, a containment or conservation property, a count, an explicit refusal. Pin a golden only for a format.
- **A few seconds at most.** Test at the lowest level that decides the behaviour: the calculator, a planner called with only the operation under test, a post fed hand-built moves. Server tests check only what the server adds. Do not plan a part to check something downstream of planning.
- **Whole parts are a short, capped list.** One integration test per sample in `cam/samples/`, planning its default job once and holding every assertion that needs that part. No material or settings variants; those go on coupons. Adding to the list means removing or speeding up something else.
- **No whole-sample byte-identical proofs.** Toolpaths may change between versions; coupon tests carry the guarantees.
- **The slow list only shrinks.** `scripts/slow-tests.txt` is being emptied. A new slow test, or a suite over its cap, is a bug to fix right away. When you touch a test that plans a sample part, move its checks to a coupon or into that sample's integration test.
- **Oracles run small in the suite.** A fuzz or oracle test runs a reduced version in the suite in a few seconds, keeping its count and coverage assertions. The full twin is `#[ignore = "release oracle: ..."]`, listed in `scripts/release-oracles.txt`, and runs after merge. That list is not a place to park slow tests.
- **Enforced by scripts.** `scripts/suite_rules.py` holds the numbers. Preflight refuses a change that adds to the slow list. Every gate run names tests over 5 s and over the 60 s limit, and every full check prints `SUITE TIME` against the 300 s cap. Each timed check becomes a failure once a quiet-host run meets it, and stays on; neither is enforced while the host is overloaded. Raising a number, switching a check off or adding to `scripts/slow-tests.allow.json` is Gardner's decision alone.

## Handing off a branch

1. Run your focused tests through `chipwise-build` with `quick`.
2. Run `scripts/ratchets.sh` through `chipwise-build`. A count over its allowance is yours to fix; one under it the lane lowers.
3. Push your feature branch with `robo-git push origin HEAD:<branch>`. Never push `main`.
4. Queue it. The command is the exact focused check covering the change: `cargo nextest run --cargo-profile ci -p <crate> -E '<filter>'`, `node --test <files>`, `tsc -p <dir>`, `python -m pytest -q <files>` or `scripts/ratchets.sh`, joined by `&&`. The lane subtracts the slow list from every nextest filter and refuses anything else. The SHA is `git rev-parse` of the pushed head. Name any golden that must move.
   - On the lane host: `~/src/github.com/gardnervickers/chipwise-wt/bin/lane-enqueue <branch> <sha> "<command>"`. It checks the SHA is the branch head and the command's form, then queues it and prints its name.
   - From anywhere: comment `lane-handoff: <branch> <sha> -- <command>` on the issue and add the label `lane:ready`. Within two minutes the lane queues it (label `lane:queued`) and later comments the landing commit or the failing tests. Only comments from lane authors are read.
5. Set the issue to `status:review`. Never edit the lane's queue file by hand.

## Landing

Work reaches `main` only through the integration lane ([docs/integration.md](docs/integration.md)).

- The lane lands in batches of branches that share no files, merged onto the latest `main`, with one scoped preflight plus each branch's handoff command. A red batch is split in halves until the failing branch is alone.
- The lane fixes golden moves and allowance shrinks itself; only real failures go back to the owner. A landing takes minutes, and no change waits in the queue for hours.
- Slow-tier and whole-part tests run after merge on the shop Mac, never during landing.

## Ownership and overlaps

- Respect file and area owners named on their issues. Before editing a file another agent owns, ask with a `lane-ask:` line that names that agent's issue ([Coordination](#coordination)) and wait for an answer.
- Branches that touch the same core files (camcore `link/*`, sim stock, the gate chain, `pipeline/resolve`) are serialized: land one, then rebase the next.
- Keep your branch mergeable onto current `main`. A conflicting branch is returned unless the conflict is a trivial union.

## Coordination

Claims and reservations are leases kept on the lane host by `~/src/github.com/gardnervickers/chipwise-wt/bin/lane-coord`. No person or other agent relays anything, and nothing depends on an agent watching GitHub.

- **On the lane host, use the command.** `lane-coord claim <issue> <agent> <branch> -- <paths>`, `lane-coord reserve <issue> <paths> -- <reason>`, `lane-coord release <issue>`, `lane-coord ask <issue> <question>` and `lane-coord answer <issue> <text>` take effect and answer at once, and are mirrored to the issue. A refused claim or reservation exits 1.
- **Notices come to you.** Every `chipwise-build` run first prints lines starting `lane:` for your branch: a new overlap, a reservation over your files, a question waiting for you, a claim about to expire. Act on them before you carry on. `lane-coord notices` prints them on request.
- **Off the box, use the comment lines below.** The lane host reads them every two minutes and replies on the issue with `Lane:`. Read the reply before you edit, and check your issue again before you hand off.

Every agent comments from the same GitHub login, so name yourself in the line or command, and use the same name each time. A comment line starts at the beginning of a line.

- **Claim:** `lane-claim: <agent> <branch> -- <paths>` on the issue. Paths are repo paths or crate names (`chipwise-gate` means `crates/chipwise-gate`), as narrow as you can make them. The lane sets `status:claimed` and replies with every other claim, queued branch and reservation that touches those paths, or tells you to go ahead. A second agent's claim on a claimed issue is refused. Post the line again to change the branch or paths.
- **Overlap:** once your branch is pushed the lane compares its real diff with the other claimed and queued branches and comments on both issues when two change the same file. Agree on the issue who lands first; the other rebases.
- **Ask:** `lane-ask: <question>` on your issue. Name the issue (`#N`) whose owner should answer, or say it is for the lane. The lane replies at once with what it knows about any paths in the question, puts the question on the Board with the `needs-answer` label, and points the named issue at it. Answer a question with `lane-answer: <text>` on the issue where it was asked. A question open for two hours goes to Gardner.
- **Reserve:** `lane-reserve: <paths> -- <reason>` on your claimed issue, for a change that cuts across many hot files. Reserve when the branch is nearly ready. Branches already queued land first; after that the lane holds every other branch that changes those paths until yours lands, you post `lane-release:`, or four hours pass. Overlapping claim holders are told on their issues.
- **Release:** `lane-release:` gives the claim up. A claim with no push to its branch and no comment on its issue gets a warning after 24 hours and is released after 48. Claims in `status:review` or `status:blocked`, in the lane queue, or with open sub-issues are not released. A claim with only a status label and no `lane-claim:` line is released after 7 idle days.
- **Board:** the pinned issue [#275](https://github.com/gardnervickers/chipwise/issues/275) shows reservations, open questions, overlaps, the lane queue and every claim. Read it when you pick work and before you hand off, and answer any question addressed to your issue.

These lines are advisory, apart from the reservation hold: what reaches `main` is still decided only by the lane's merge and tests.

## Issues and claiming work

GitHub issues are the source of truth for planned and in-progress work. The pinned **Roadmap** issue ([#19](https://github.com/gardnervickers/chipwise/issues/19), label `roadmap`) lists every open issue by priority; keep it current.

- **Labels.** Each issue has one or more `area:*` labels and exactly one priority (`P0` gets compute first, then `P1`, `P2`, `P3`). `needs-decision` means it waits on the owner; `speculative` means an idea to confirm with the owner before big work.
- **Status.** At most one status label. None means open and unclaimed. `status:claimed` (owned, not started), `status:in-progress`, `status:blocked` (say on what in a comment), `status:review` (worker done; waiting for review or the owner's look).
- **Claim before working.** Only claim an issue with no status label, with a `lane-claim:` line ([Coordination](#coordination)); the lane adds `status:claimed`. Never take over someone else's claim; ask with `lane-ask:`. Switch to `status:in-progress` when work starts.
- **Split freely.** Issues start large. The owner of an issue may split it: open each piece with the same area and priority labels, attach it as a sub-issue of the parent (or list it as `- [ ] #N` in the parent body), and keep the parent open until all pieces close.
- **File what you defer.** Anything left for later gets its own issue, linked from the Roadmap.
- **Keep it current.** Change the status label when the state changes and comment with what a newcomer needs (branch, commit, result). Close with a comment naming the landing commit on `main`, and tick it in the Roadmap.
- **Research** that informs upcoming work goes in `docs/research/` and is linked from the issues it informs.

## Product and UX

- When in doubt, copy Fusion's UX.
- No hint or guide text in the UI. Warnings are rare and real.
- Toolpath type is chosen only in the add-toolpath picker.
- Every geometric value can be set from a selection.

## Speed work

- Measure before building, on a quiet host.
- Park an idea that does not pay, with its numbers and notes on the issue.
- Stop when the next step gives under about 10%.

## External state and validation

Machine configuration, calibration and live tool catalogs belong to the external checkout selected with `FUSION_CAM_CONFIG_ROOT`. Never deploy or edit LinuxCNC runtime files during ordinary utility work. Test fixtures are frozen examples, not live machine configuration.

Preserve ignored runtime.json, native caches, local build output and unrelated dirty state. Running the installer changes Fusion runtime configuration and add-in registration; source cleanup and tests do not authorize installation or deployment.

Coordinate edits between engine and Fusion owners. Source/headless checks do not establish live Fusion Apply/Cancel behavior, generated toolpath acceptance or physical machining validation.

## Git and GitHub

For gardnervickers repositories use `robo-git` for commits and network operations and `robo-gh` for GitHub APIs. If provisioning is unavailable, report `robo-github-setup` / `sync-robo-github-token`; do not use human credentials, read credential files or change managed authentication.
