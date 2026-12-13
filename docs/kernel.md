# Chipwise kernel map

A host should be able to change how a surface is swept without taking responsibility for machine motion, stock history or permission to post. The [indexed slicer client](../crates/chipwise/examples/slicer_client.rs) exercises that boundary. It changes facing direction and rotary index separately, then compares edited and fresh plans on two machines.

## Where a decision belongs

| Question | Source | Contract |
| --- | --- | --- |
| What did the user ask to machine? | [Library](../crates/chipwise/src/lib.rs) and [job](../crates/chipwise/src/job.rs) | A document holds authored intent. Each engine has its own configuration and providers. A host can plan, verify and post in process. |
| Where should the cutter go? | [Strategy registry](../crates/chipwise/src/strategy.rs) | A planner can replace a pattern or frame for an existing operation kind. Keep the selection, define the chart and desired axes, and declare supported combinations. New operation schemas still need host support. |
| Is that path feasible here? | [Planning pipeline](../crates/chipwise-camcore/src/pipeline) and [shared chain](../crates/chipwise-chain/src/lib.rs) | Resolve passes and links against the scene. Check capability, reach and clearance. Unsupported combinations need an explicit refusal. |
| What material exists at this instant? | [Stock interface](../crates/chipwise-stockview) | Read the incoming snapshot and apply removal in motion order. A rejected candidate leaves its predecessor usable. |
| How will this machine express motion? | [Kinematics](../crates/chipwise-kinematics) and [posts](../crates/chipwise-post) | Select actual joint solutions and preserve winding, events and source intervals through coordinate conversion and output rounding. The controller owns real-time interpolation. |
| What can the host release? | [Verification](../crates/chipwise/src/verify.rs) and [release](../crates/chipwise/src/release.rs) | Bind evidence to the current inputs and posted motion. Preserve the affected operation, contact and location through replay. Presentation supplies wording. |

## Three useful ways to challenge a change

- **Replace one stage.** [Strategy substitution](../crates/chipwise/tests/strategies.rs) changes traversal. [A cone chart](../crates/chipwise/tests/strategy_frame.rs) changes the surface and axis policy. Both use the ordinary release path. The [finishing experiments](../crates/chipwise/examples/saddle/README.md) compare candidates under a common quality target.
- **Change coordinates.** Rotate the part, stock and fixtures together and compensate the setup. Compare physical results where the machine can realize both poses. An unreachable pose should produce a specific refusal. A locked rotary joint can still change posted coordinates.
- **Edit one input.** [The slicer tests](../crates/chipwise/tests/slicer_client.rs) compare warm and fresh plans and reject stale results. Identical outputs alone cannot justify skipping work. A provider with incomplete dependency information recomputes.

[Layer declarations](../crates/layers.toml) describe crate dependencies. [Planning conventions](../cam/design/multiaxis/conventions.md) cover frames and units. [Research notes](research/README.md) record experiments at particular revisions.
