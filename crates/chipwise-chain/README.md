# Chipwise chain

The standard plan, link, lower and post chain. The app plans through it, and
`chipwise-gate` runs the same chain before its replay checks. Supply the resolved inputs in
the part frame and use the same machine, setup and tolerance throughout.

- `draft_and_link(&OpInput, PlanInput) -> Result<Draft, Failure>` builds
  the planning environment and clearance scene from the part and fixture
  meshes, then runs the standard planner and linker. Provide the tool
  assembly, the incoming `&dyn StockView`, and `LinkOptions`. The chain
  shares the snapshot directly with `PlanEnv`, `PatternCtx`, and
  `StandardLinker`. A caller can plan from an `AnalyticStock` blank or pass
  the `DexelStock` committed by an earlier operation. The draft holds the
  editable canonical path, without a startup, and the scene used for
  linking. The chain uses `MachineAdmissible` for projection and supplies
  fixed part-frame fixtures. Camcore reserves `PlanEnv::pose_obstacles` for
  moving bodies.
- `Draft::finish(Option<OperationStart>) -> Result<Planned, Failure>` inserts
  the startup once through `finalize_operation` and checks the path under the
  limits it was planned to. `plan_and_link(&OpInput, PlanInput,
  Option<OperationStart>)` does both for a host whose startup is already
  known; `None` posts none. A `Planned` is read only, and its path is a
  `ValidatedToolpath` that keeps its limits. The app finishes its drafts on
  publish, once their spindle and coolant are resolved.
- `lower_and_post(LowerInput, PostInput) -> Result<(LowerOutput, PostOutput), Failure>`
  accepts one or more paths in job order. Supply the shared scene and
  stock snapshot used for linking, the assembly for each canonical tool ID,
  and optional axis lever overrides in millimetres. The default lever is the
  assembly reach. Put the mount, measured work offset, gauge lengths and any
  known starting joints in `Setup`. Supply a TCP dialect ID, per-tool T and
  H assignments, the controller work offset selection, and header comments.
  The results include the ordered `Lowered`, the checked `tcp::Posted` with
  `.text`, and canonical, lowered and posted arc counts. Use `lower` and
  `post` separately to retain the lowered evidence when posting fails.
  On a machine with one rotary and no TCP, `post` runs the chosen
  controller's pivot post in place of its TCP post.

`Failure::stage` identifies where the chain stopped. `chipwise_gate::decode_posted`
independently decodes a posted program for replay. Lowering carries joint
and spindle state through the entire path list. The public kinematics
clearance hook is job-wide, so the chain uses `lowering_clearance` for every
used assembly and requires generated repositions to clear all of them. A
tight move may fail clearance for a tool other than the active one. Exact
per-operation clearance would need upstream support for selecting the assembly,
scene and stock snapshot at each operation boundary.
