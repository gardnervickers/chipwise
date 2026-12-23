# Working on Chipwise

Build a CAM kernel that a machinist can direct and another application can embed. Start with the [kernel map](docs/kernel.md#where-a-decision-belongs) when a change crosses layers. Read the relevant contract and its callers. Old studies describe what happened on a particular build. They do not set product policy.

## Use one coordinator

Use **one coordinating session** for active Chipwise work. A new round starts there. An assigned session owns its problem end to end and routes proposed splits back through the coordinator. Avoid nested teams and competing queues.

The **coordinator** owns priorities, architecture, shared contracts, capacity, integration and authorized GitHub actions. Check the [roadmap](https://github.com/gardnervickers/chipwise/issues/19), checkout and existing owners. Track decision and file ownership. Use the existing tracker for durable status. Look for common causes across failures.

Each **owner** reproduces, designs, implements, self-reviews, tests and cleans up. Escalate blockers and shared decisions early. Otherwise send one short handoff with the rule, layer, changed paths, measured result, independent challenge, residual risk and evidence location. Keep logs out of chat.

Coordinate from handoffs. Challenge a doubtful explanation with a new test. Inspect code only to settle a conflict, disputed result or blocker. Return follow-ups to the owner. Skip full agent traces, duplicate investigations and separate code reviewers.

## Dispatch by problem

Delegate each independent engineering problem to one owner in a fresh context. Specify the goal, baseline, evidence, invariants, allowed changes, acceptance test and stopping condition. Leave the algorithm open for design work.

| Work | Default owner |
| --- | --- |
| Bounded changes with a known contract, reproductions, tests, measurement and exploratory operator trials | GPT-6.2 Sol medium |
| Interface design, ambiguous failures crossing layers, new geometry or planning algorithms | GPT-6.3 Astra high |

- Use the smallest effective team, usually two or three owners, at most six active items. Run independent experiments in parallel. Serialize changes to shared contracts and scarce build resources.
- If a bounded fix exposes a design flaw, send Astra the first contradictory example. Return the settled implementation to its owner.
- Honor Gardner's model and budget choices. Report unavailable models before substituting. Check usage at dispatch and milestones, protect the requested reserve, and wait for handoffs between decisions. Stop experiments that no longer inform a decision.
- For a [shared interface](docs/kernel.md#blind-caller-review), give the designer two different uses. Reserve another privately. After the contract freezes, have an independent consumer try it through the documented API. Check uncertainty and refusal. Keep the regression.

## Run on NixOS

- Run routine builds, tests, type checks, benchmarks, browser trials and release checks on the [NixOS workstation](docs/integration.md#run-from-the-mac). From the Mac use `python3 scripts/workstation.py -- COMMAND ...`. The coordinator schedules the shared slot. If it is busy, queue the work. If it is unreachable, diagnose access and report the blocker. Never silently switch hosts.
- Keep the Mac for editing, coordination and viewing results. Build or test there only when the behavior requires macOS or Gardner requests it. Use one private temporary output directory, keep incremental compilation off, and remove the output after preserving any needed evidence. Avoid a separate Cargo cache per worktree.
- Verify the Git revision and complete source manifest on the test host. Include new inputs explicitly. Trial tests read `HEAD`, and source checks can pick up stray `._` files from Mac archives.
- [Clean up each run](docs/integration.md#workstation-cleanup). Bound temporary server lifetimes, preserve jobs and evidence, and release owned processes and scratch space at handoff. Identify any live review left for Gardner and how to stop it.

## Integrate once

- Owners run focused checks. Designate one owner to run the [integrated suite](docs/integration.md#integrated-evidence) once on the combined candidate. Record the exact tree, host, exceptions and results. Rerun when tested inputs change.

## Work one problem to a conclusion

1. Name the operator's goal, what must stay true and what result would make you stop. Save the failing job or make a small example with an independently known answer. Check the actual build, tool, stock, setup, selection, settings and operation order.
2. Find the first point where the request and the result diverge. Follow the pick through resolved intent, generated cuts, links, posted motion and stock only as far as needed. Check what the UI actually saved. State the underlying rule before changing code.
3. Fix the layer that owns the rule. If each new example needs another exception, reconsider the representation and replace it. No fixture branches, tuned special cases, hidden strategy substitutions or compatibility layers for abandoned designs. Remove controls that cannot do what they say.
4. Prove the failure first, then the fix, then a materially different case that could disprove it. Rotate the setup, change the cutter, interrupt a wall, reorder cuts or cross a threshold. Include a case that must still refuse. Compare warm edits, undo and retry with independent fresh plans when reuse is involved.
5. Report the result, strongest evidence, regression or remaining uncertainty, and where to inspect it. Distinguish planning, simulated stock, decoded program and actual machining. A green check or attractive rendering cannot prove coverage.

## Spend effort where it changes a decision

- For a surprising path, first try a sensible recipe in the editor. Check speed, feed, radial engagement and depth. Compare with the closest [Fusion capture](docs/research/roughing-breadth/README.md) at equal geometry, allowance, tooling and linking policy. Say what differs. Treat a missing comparison as unknown. Stop optimizing at practical parity unless a substantial improvement is credible. Correctness and ignored user choices take priority.
- Judge coverage, finish, engagement, continuity, entries, air travel and planning latency alongside cycle time. A slower smooth path can win. Give a promising advanced idea a bounded experiment with a control, a difficult held-out part and a reason to reject it.
- For UX, run a [blind trial](cam/acceptance/trials/README.md#exploratory-trials). Give the operator a part and shop goal. Let them explore, make mistakes and recover. Change one requirement after the first plausible result. Save the job and inspect the output independently. If the trial stops producing new evidence, change the experiment.
- Use [focused checks](docs/integration.md) during development. Compare a suspect failure with the same base. Test the real browser for interaction and rendering changes. Record skipped checks.

## Protect the work

Use `robo-git` for commits and network operations and `robo-gh` for GitHub. Stop for missing provisioning. Preserve unrelated changes, live worktrees, saved jobs, runtime settings and shared build caches. Use isolated trial workspaces. Stop only processes you can identify. External machine configuration, deployment and physical machine operation require separate authorization.
