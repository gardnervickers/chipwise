# Working on Chipwise

Build a CAM kernel that a machinist can direct and another application can embed. Start with the [kernel map](docs/kernel.md#where-a-decision-belongs) when a change crosses layers. Read the relevant contract and its callers. Old studies describe what happened on a particular build. They do not set product policy.

## Work one problem to a conclusion

1. Name the operator's goal, what must stay true and what result would make you stop. Save the failing job or make a small example with an independently known answer. Check the actual build, tool, stock, setup, selection, settings and operation order.
2. Find the first point where the request and the result diverge. Follow the pick through resolved intent, generated cuts, links, posted motion and stock only as far as needed. Check what the UI actually saved. State the underlying rule before changing code.
3. Fix the layer that owns the rule. If each new example needs another exception, reconsider the representation and replace it. No fixture branches, tuned special cases, hidden strategy substitutions or compatibility layers for abandoned designs. Remove controls that cannot do what they say.
4. Prove the failure first, then the fix, then a materially different case that could disprove it. Rotate the setup, change the cutter, interrupt a wall, reorder cuts or cross a threshold. Include a case that must still refuse. Compare warm edits, undo and retry with independent fresh plans when reuse is involved.
5. Report the result, strongest evidence, regression or remaining uncertainty, and where to inspect it. Distinguish planning, simulated stock, decoded program and actual machining. A green check or attractive rendering cannot prove coverage.

## Spend effort where it changes a decision

- Use GPT-6.3 Astra for interface design. For shared kernel interfaces, run a [blind caller review](docs/kernel.md#blind-caller-review). Give the designer two different uses and keep one or two more private until the contract is frozen.
- For a surprising path, first try a sensible recipe in the editor. Check speed, feed, radial engagement and depth. Compare with the closest [Fusion capture](docs/research/roughing-breadth/README.md) at equal geometry, allowance, tooling and linking policy. Say what differs. Treat a missing comparison as unknown. Stop optimizing at practical parity unless a substantial improvement is credible. Correctness and ignored user choices take priority.
- Judge coverage, finish, engagement, continuity, entries, air travel and planning latency alongside cycle time. A slower smooth path can win. Give a promising advanced idea a bounded experiment with a control, a difficult held-out part and a reason to reject it.
- For UX, run a [blind trial](cam/acceptance/trials/README.md#exploratory-trials). Give the operator a part and shop goal. Let them explore, make mistakes and recover. Change one requirement after the first plausible result. Save the job and inspect the output independently. If the trial stops producing new evidence, change the experiment.
- Keep one owner for a decision. Delegate independent experiments end to end with an explicit boundary and stopping condition. Ask for the rule, layer, changed files, measured result, counterexample and residual risk. Review that evidence and challenge surprising claims. Skip routine traces. Keep long logs out of chat.
- Use [focused checks](docs/integration.md) during development. Run the full suite once on the integrated candidate. Compare a suspect failure with the same base. Test the real browser for interaction and rendering changes. Record skipped checks.

## Protect the work

Use `robo-git` for commits and network operations and `robo-gh` for GitHub. Stop for missing provisioning. Preserve unrelated changes, live worktrees, saved jobs, runtime settings and shared build caches. Use isolated trial workspaces. Stop only processes you can identify. External machine configuration, deployment and physical machine operation require separate authorization.
