# An embeddable, layered CAM library API (M3, #125)

Status: plan, 8 December 2026. Evidence is against main `936bb29b`.

## Goal

A CAD host links one Rust library and drives Chipwise in process: it defines
the job and stock, reads the in-process stock, generates toolpaths, runs the
simulator, reads findings and posts. The workbench server becomes one client
of that library. A second, deliberately different client keeps the API
generic.

Not goals now: API versioning (none until the first official release), a C
ABI, backwards compatibility for saved jobs or old APIs.

## Where the cut is today

`chipwise-cam` already holds the typed authored job (`Job`, `Setup`, `Stock`,
`Fixtures`, `Operation`), the planner (`Planner`), the chain (`chain::lower`,
`chain::post`) and the job reader. What only `chipwise-cam-server` can do:

| Capability | Server file | Tangled with |
| --- | --- | --- |
| Full registry with the adaptive rougher | `sessions.rs` `application_registry` | feature `prepared-native` |
| Tool numbers, length registers, mounting, lowering | `program.rs` `LoweredSetup` | `geometry::display_setup` |
| Posting a setup, program numbers, file names | `output.rs` `post_setup*`, `lookup` | little |
| Posted-program replay, findings | `simulation.rs` `SetupSimulation::build` | view frames, playback manifest |
| Release decision | `release.rs`, `output.rs` `post`, `output/verification.rs` | the UI snapshot JSON and `Draft` |
| Edits, effective values | `draft.rs`, `presentation.rs` | client JSON keys |

The key observation: `Draft` is not the document. `Draft::prepare(part)`
produces a `chipwise_cam::Job`, and everything downstream reads that `Job`.
So the library's document is the typed `Job`; `Draft` is the workbench's own
configuration layer on top and stays in the server.

## Shape

One facade crate, `chipwise-doc` (the roadmap's working name), with one
module per layer. Each layer's types are usable without the layers above it.

| Layer | Module | Host calls | Backed by |
| --- | --- | --- | --- |
| 1 Job, stock and setup definition | `doc::job` | `Part::from_step(bytes)`, `Document::new(part, job)`, `doc.edit(\|job\| ..) -> Rev`, `doc.save()`, `Document::load(part, bytes)` | `chipwise_cam::{Part, Job, authoring}` |
| 4 Configuration | `doc::config` | `manifest()` (commands, methods, options with units and ranges), `doc.check() -> Vec<Finding>` (invalid options, unresolved picks) | `chipwise_cam::spec`, `authoring::validate_options` |
| 3 Toolpath generation | `doc::plan` | `engine.plan(&doc, &PlanControl) -> Plan`; `plan.setups()`, `plan.toolpaths(setup)`, `plan.outcome(op)` | `Planner::plan_with_stock_checks`, full registry |
| 2 In-process stock | `doc::stock` | `plan.stock_before(op)`, `plan.stock_after(setup)` as `Arc<dyn StockView>`; `EngineOptions::stock_model(..)` to supply one | `chipwise-stockview` (M2's API, unchanged) |
| 5 Simulation and findings | `doc::verify` | `engine.simulate(&doc, &plan, setup, &SimControl) -> Simulation`; `sim.findings()`, `sim.motion()`, `sim.stock()`; `engine.verify(&doc, &plan) -> Verification` | `chipwise-sim`, `chipwise-verify`, `chipwise-finding` |
| Output | `doc::post` | `engine.post(&doc, &plan, &verification, &PostRequest) -> Vec<ProgramFile>` | `chain::post`, `chipwise-post` |

`Engine` owns what is shared between calls: the registry, catalogs, caches and
their memory budget. `Document` is plain data with a revision number.
`Plan`, `Simulation` and `Verification` are immutable results that record the
document revision they were made from, so a stale result is detectable.

```rust
let engine = Engine::new(EngineOptions::default());      // full registry
let part = Part::from_step(&bytes)?;
let mut doc = Document::new(part, job);                   // job: typed, host-built
let plan = engine.plan(&doc, &PlanControl::default())?;   // cancel + progress inside
let verification = engine.verify(&doc, &plan)?;           // replay of the posted program
for finding in verification.findings() { /* typed, located */ }
let files = engine.post(&doc, &plan, &verification, &PostRequest::default())?;
```

## Requirements, by class

**Correctness.**
- C1 Same result as the server. For the same `Part` and `Job` the facade and
  the server give the same toolpaths, findings and posted bytes. Mechanism
  chosen: the server calls the facade (one code path), plus one parity coupon
  test. An alternative, two paths kept equal by tests, is rejected as weaker.
- C2 No stale output. `post` refuses a `Verification` whose document revision
  or plan identity differs from the ones passed in. Assumes one writer per
  `Document` (it is `&mut` to edit); `Engine` is `Sync` and results are
  immutable, so concurrent readers are safe by construction.
- C3 The replay is the one validator. `post` takes a `Verification`; there is
  no path to NC text that skips the replay. Blocking is `Finding::blocks_post`
  minus findings the host passes as accepted, limited to the reviewable
  kinds. The override policy itself is #134 (Gardner's decision) and is not
  settled here; until then the facade applies the server's present rule.
- C4 No process-wide state decides output. Catalogs and cache budgets are
  `EngineOptions` fields. (Today: the machine catalog `OnceLock`, and a cache
  sized from free memory.)

**Embeddability (availability of the API to a host, not correctness).**
- E1 No HTTP, async runtime, filesystem or environment access in the facade's
  dependency tree. Checked by a guard test over `cargo tree`.
- E2 Typed errors at the boundary: `doc::Error` with a stable `code()`, the
  `Finding` when there is one, and cancellation as a variant, not the string
  `PLAN_CANCELED`. Inside, `Result<_, String>` is converted at the boundary
  first and typed inward over time.
- E3 Cancellation and progress on every long call (`PlanControl`,
  `SimControl`).
- E4 No web JSON shapes in new public signatures. Where the core still hands
  back `serde_json::Value` (the plan record, part analysis), the facade wraps
  it in an opaque type with typed accessors, so #128 can replace the inside.

**Room for versioning later (design choice, costs nothing now).**
- One public crate is the whole supported surface; everything beneath it is
  internal and free to move.
- Public structs and enums are `#[non_exhaustive]`, built through
  constructors or `Default`, so fields and variants can be added.
- Options travel in option structs (`EngineOptions`, `PlanControl`,
  `PostRequest`), not positional arguments.
- Error and finding codes are strings with a stable meaning.
- The saved document keeps its `schema_version`.
At the first release this needs only a semver number and a public-API
snapshot check; nothing in the shape has to change.

**Safeguard against misuse.** Results carry their revision (C2). The guard
test (E1) and the second app stop the facade from growing server-shaped
calls.

## The second app: `chipwise-coupon`

Purpose: keep the API honest by being unlike the workbench. The workbench is
interactive, session-based, JSON-keyed, proposal-driven. The second app is a
batch host that behaves like a CAD plug-in would:

- It builds the `Job` in code with typed calls: explicit stock, one setup,
  one facing operation and one pocket operation with explicit picks and a
  named tool. No proposals, no `Draft`, no JSON, no HTTP.
- It plans, reads the in-process stock after the first operation, runs the
  simulator on the posted program, prints the typed findings and writes the
  NC file.
- It is one file, about 150 lines, an example target of `chipwise-doc`
  (`examples/coupon.rs`), so it adds no crate. One coupon test runs it on
  `cam/fixtures/coupons/` in a few seconds and checks a known answer: stock
  volume removed, zero blocking findings, a stable program hash. That test is
  also the M3 exit test ("no HTTP dependency, STEP to verified NC").

It uses two toolpaths, the stock layer and the simulator, and it touches each
layer through the public surface only. If the workbench needs a call the
coupon app could not sensibly make, that call belongs in the server, not the
facade.

## Order of work

Each slice lands alone, with coupon tests, and moves code rather than
rewriting it.

| # | Slice | Touches | Owner to agree |
| --- | --- | --- | --- |
| S1 | Crate `chipwise-doc`: `Engine`, `Document`, `Part`, `Error`, `plan`, full registry; coupon app plans | new crate; `layers.toml` | none (depends on `chipwise-s5-adapter` as the server does) |
| S2 | Program assembly and posting move from the server (`program.rs`, the pure half of `output.rs`); server calls the facade | server, facade | none |
| S3 | Replay moves: `SetupSimulation::build` split into the replay (facade) and the playback manifest (server); `Engine::simulate`, `verify` | `simulation.rs` | M1 thread |
| S4 | Typed release rule in the facade; server's JSON decision reads it | `release.rs`, `output/verification.rs` | M1 thread; #134 |
| S5 | Coupon app end to end, exit test, no-HTTP guard, parity test | facade | none |
| S6 | Stock handles: plan hands out `Arc<dyn StockView>`; host-supplied stock model | `chipwise-cam` | M2 thread (#144) |
| S7 | Catalogs and cache budget through `EngineOptions` | `catalogs.rs`, `operation_cache` | M4 thread for the cache |
| S8 | Typed edits and effective values (`resolve`) out of `Draft` | `draft.rs`, `presentation.rs` | workbench threads |

S1, S2 and S5-without-replay are free of other owners and start now. S3 and
S4 need M1's agreement; S6 needs M2's. S8 is the largest and waits until the
others show the shape is right. Moving the adaptive adapter out of
`cam/spikes` (slice 1 of #125) is the adaptive thread's; the facade only
depends on it.

## Open questions

- Crate name: `chipwise-doc` is the roadmap's working name. Since the crate is
  the whole library surface, plain `chipwise` may read better at release.
- #134 decides what `post` may accept past.
