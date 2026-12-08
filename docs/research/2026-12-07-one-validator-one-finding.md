# One validator, one finding (M1)

Design note for milestone M1. Issues: #126, #116, #133, #124, #134, #138,
the rest of #66, and the hosts' side of #77, #16 and #10.

## What is being claimed

The release claim is: **a program Chipwise releases does not gouge the part,
collide, or leave the machine's travel, to the stated tolerance, in the
environment the job declares.**

One function supports that claim, the replay of the posted program:

    V(program text, controller state, environment, tolerance) -> findings

Posting is allowed exactly when V was run on the bytes being released, in the
current environment, and no finding blocks. Everything else in this note is
either needed for that sentence to be true, or is something else.

Model and assumptions behind every statement below:

- **Controller semantics** are the decoder in `chipwise-gcode` and
  `chipwise-sim::motion`. The claim is about the motion that decoder derives.
  It is as good as the decoder's agreement with the real control, which
  software cannot establish (#17, #80).
- **Environment** is what the job declares: blank or inherited stock, the
  part, fixtures, machine bodies, tools and holders. Nothing undeclared is
  checked.
- **Sampling.** The stock sweep is a dexel grid. A statement about absence
  (no gouge, no contact) holds only down to the grid's resolution.
- **Concurrency.** Plans and replays run in the background while the job is
  edited. A finding set belongs to one (program, environment) pair.
- **No physical claim.** Deflection, chatter, workholding slip and thermal
  effects are outside V.

## Requirements for correctness

These are needed for the release claim. A gap in any of them is a way to
release a program the claim does not cover.

| # | Requirement | State on main | Issue |
| --- | --- | --- | --- |
| C1 | **Identity.** Release only the bytes that were replayed, in the environment they were replayed in. | Program identity is compared at export. The evidence key is computed but not compared; revision and plan identity stand in for it, which is sound while one process owns the job. | #66 |
| C2 | **Honest absence.** "Clean" may only be reported where the sampling could have seen a violation of the tolerance. Otherwise the verdict is inconclusive, and inconclusive does not release. | Depth along a ray is exact after the #66 gouge fix. Lateral resolution is the ray spacing, about 1.2 mm on a 300 mm part, and nothing reports a gouge narrower than that as unresolved. | #138 |
| C3 | **Complete environment.** Every declared body the motion could touch is in the replay. | At the audit the product replay checked stock and part only; fixtures and machine bodies were checked by the planner and by lowering, which are the pipeline under test. Closed by step 3 below. | #116 |
| C4 | **True incoming stock.** A setup is replayed against the stock that actually arrives. | Stock is carried only across axis-permutation remounts. Otherwise the setup is replayed from the full blank and a note is listed. | #124 |
| C5 | **Independence.** Apart from the program text, V's inputs do not come from the pipeline being validated. | Work offsets, the tool table and tool-change positions come from the post. Planner-supplied removal volumes suppress gouges silently. Move meaning is read from NC comments. | #124 |
| C6 | **Typed decision.** The release decision is a function of typed fields of the findings. | The server classifies by `kind` strings and, for planner and lowering errors, by matching English sentences. Two different "may be accepted" predicates exist. | #126, #134 |

C6 is a correctness requirement only in a weak sense: sentence matching is
correct today and breaks silently when a message is reworded. It is listed
here because the failure it prevents is a wrong release decision.

Whether an operator may override a blocking finding (#134) is a **policy**,
not a requirement. The requirement is only that there is one policy, applied
by one function, on both hosts.

## Requirements for availability

These do not affect what may be released. They affect whether the user can
see and work with a job that has problems.

- A1. One failing operation does not take away the setup's simulation. A
  lowering or post failure marks that operation and the rest still plots and
  simulates (#133). The planner keeps a path that has errors (#77).
- A2. Verification never blocks editing: background, cancellable, no modals
  (#10).
- A3. Replay of unchanged setups is reused (#129, M4).

## Presentation rules (Gardner's, not derived)

- One plain line per finding plus click-to-locate. No raw engine text.
- The simulation marks dangerous findings only: collisions and gouges.
- Errors sit on the toolpath; only posting is blocked.
- No UI guides.

## Safeguards against misuse

- A finding's identity does not include its wording, its program line or its
  time, so an operator's acceptance survives a reworded message and an edit
  to an earlier operation, and does not transfer to a finding somewhere else.
- A code is never reused for a different condition.

## Design choices

Nothing in this section is forced by the requirements. Each is one valid way
to meet them; the alternative considered is named.

### The finding record: `chipwise-finding`

One `Finding` type in a foundation crate with no Chipwise dependencies, so
the planner, the replay, the post, the report and every host can share it.

- `code`: a stable dotted name, `replay.gouge`, `controller.joint_limit`.
  The first segment is the reporting layer. *Alternative:* a closed enum. An
  open string was chosen because the controller decoder already names dozens
  of conditions and strategies outside the core will add their own.
- `class` and `severity`: what decisions key on. Classes: collision, gouge,
  excess, skipped, unreachable, unsupported, inconclusive, stale.
- Location: setup, operation, a point with its frame, optional bounds,
  program line, canonical span, time.
- Measurement: observed value, the limit it was judged against, and the
  resolution it was measured at. `resolution` is what lets C2 be stated on
  the record instead of in prose.
- What touched what: tool part (cutter, shank, holder) and body (stock,
  part, a named fixture, a named machine body).
- `Finding::id()` hashes code, setup, operation and place (a region's
  fingerprint, else the point to a micrometre).
- `Finding::text()` is the default plain line, kept beside the codes so all
  hosts say the same thing. A host may render its own from the fields.
  *Alternative:* text only in hosts; rejected because the server and the
  CLI had already drifted into different wordings.

### The validator API: `chipwise-verify`

A library crate above `chipwise-sim` that owns "replay results as findings"
and, as #116 lands, the fixture and machine-body sweeps that today live in
the test harness (`chipwise-camcheck`). The server, the CLI and the gate
call it. `chipwise-sim` stays the kernel: decode, motion, stock sweep.

*Alternative:* a module inside `chipwise-sim`. A crate was chosen so the
validator has a boundary of its own (layer 5 of the layered-CAM direction)
and so the sim kernel can be split by M2 without moving the validator.

### Order of work

Each step lands on its own.

1. **Typed replay findings** (done first). `chipwise-finding`,
   `chipwise-verify`, and the server and CLI both building their problem
   lists from the same findings. Removes the duplicated mapping; the two
   hosts now agree on code, class, severity and wording.
2. **Inconclusive verdict** (#138, C2), on top of the reworked gouge fix.
3. **Fixtures and machine bodies in the product replay** (#116, C3). Done
   after step 4: `chipwise_verify::clearance` sweeps every tool assembly
   along the decoded program against the setup's fixtures and checks the
   machine's bodies against the part, the fixtures and the original blank.
   The server runs it on every posted setup, and the gate's harness
   (`chipwise-camcheck`) now calls the same functions for its fixture sweep
   and machine trace. Choices made here, none forced: fixtures are checked
   at zero required clearance plus the controller's blend bound, because
   the claim is "does not collide", not "keeps the planner's margin"; the
   blank stands in for in-process stock as a machine obstacle, which is
   conservative for a box and slightly inside a round bar's facets; one
   machine finding is reported per operation. An uncertified sweep is an
   inconclusive error, so it blocks posting (C2). The check is skipped for a
   setup that could not be posted, since its nominal motion is not what
   would run.
4. **Typed lowering and post failures, per operation** (#133, A1). Done
   after step 1: `LoweringError` and the post's `Error` convert to findings
   in their own crates, `chipwise_cam::chain` returns a typed `ChainError`,
   and the server lowers a refused setup for viewing: a machine-body
   collision keeps its nominal motion, and a toolpath that cannot be lowered
   at all is left out so the rest still simulates. Known limit: toolpaths
   after a left-out one are replayed against stock it would have removed, so
   they can show contact that the complete program would not have. Those
   rows are true of the motion shown and sit beside the error that explains
   them; posting is blocked either way.
5. **One release policy function** (#134, C6), once the policy is chosen.
6. **Independent controller state; stock through any remount** (#124, C4,
   C5). The remount part waits for M2's kernel split.
7. **Findings end to end** (#126): the verification report and the issues
   list carry `Finding`s, acceptance is keyed by `Finding::id()`, planner
   errors arrive typed, and the sentence matching in
   `workbench/issues/present.rs` is deleted. The planner's messages come
   from `chipwise-camcore/src/link/check.rs`, which the adaptive thread
   owns, so that part is coordinated with it.

## Open questions

- **Override policy (#134).** Gardner's call. Recommended: no override for
  collision, gouge or rapid into stock on either host; stock left stays
  acceptable with a recorded acceptance.
- **Decoder warnings in the workbench.** The CLI lists them, the server
  drops them. Kept as is in step 1; listing them is a product choice about
  noise, not a correctness matter, since warnings never block.
- **Inconclusive at coarse resolution.** Whether to refine the grid locally
  near cut surfaces (cost: replay time) or to report unresolved and let the
  user choose a finer check. Uncertain until measured on the three sample
  parts.
