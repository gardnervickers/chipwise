# The app holds a stock view, not the dexel type (#144)

9 December 2026. Design for issue #144, which is slice S6 of the embeddable
API plan (`docs/research/2026-12-08-embeddable-cam-api.md`). Sections 4.2
and 4.3 include that thread's answers of the same day. Code references
are against main `e144c5b8`. Section 8 lists what is not verified.

Planners already ask a `StockView`, and an outside model already plans
through the gate. The app does not: the code that keeps a job's stock,
caches it and hands it out names `DexelStock` and calls methods only that
type has. A host cannot supply another model, and a plan cannot hand its
stock out as the interface.

## 1. What exists today

`DexelStock` is named in five production files outside `chipwise-stockview`.

| Where | What it holds or takes |
| --- | --- |
| `chipwise-cam/src/engine/stock.rs` | `StockSnapshot`: the blank's snapshot, the committed snapshot, a clearance view. Builds the model (`discretize`). |
| `chipwise-cam/src/engine/operation_cache.rs` | The commit cache charges each snapshot's memory. |
| `chipwise-cam/src/lib.rs` | `SetupProgram::incoming_stock: BTreeMap<String, DexelStock>`, `SetupProgram::entry_stock`, `Planned::committed_stock()`. |
| `chipwise-cam/src/chain.rs` | `machine_scene(.., entry: Option<&DexelStock>)`; replay of linked boundaries takes `&BTreeMap<String, DexelStock>`. |
| `chipwise-cam/src/workholding.rs` | `carried_center(setup, &DexelStock)`. |
| `chipwise-gate/src/lib.rs` | `prepare_planning_stock` returns a `DexelStock`. |

The methods they call that are not on `StockView`, by what they are for
(production call sites outside `chipwise-stockview`):

| Purpose | Methods | Callers |
| --- | --- | --- |
| A. Build a model for a blank | `new`, `from_analytic`, `fitted_spacing`, `settings`, `spacing` | `engine/stock.rs` (`discretize`, `coarse`), the gate |
| B. Identity for caches | `material_fingerprint`, `cutting_fingerprint` | `engine/stock.rs` (`material_key`, `finishing_key`) |
| C. Memory accounting | `estimated_bytes`, `visit_replay_allocations` | `engine/operation_cache.rs` |
| D. Evolving and sharing snapshots | `commit_with_contacts`, `fresh_query_view`, `with_clearance_cache_from` | `engine/stock.rs` |
| E. Measuring the stock for a setup | `material_extents`, `material_extents_in`, `center_of_volume` | `engine/stock.rs` (#119, #179), `workholding.rs` |
| F. The blank it came from | `blank` | `chain.rs`, `engine.rs` |

Everything else the app asks of a snapshot (`distance_source`,
`sampling_error`, `occupied`, sections) is already `StockView`.

## 2. Semantics

A **job stock** is the sequence of immutable snapshots a plan produces: the
blank, then one snapshot after each committed toolpath, in program order.
The app does four things with it that planners do not:

1. chooses the model and builds the first snapshot from the blank;
2. keys caches on a snapshot's content, and bounds the memory they hold;
3. measures a snapshot to set up the next setup (extents, centre);
4. hands snapshots to others: the next operation's planner, the linked
   boundary replay, the machine-body check, and a host.

**Failure model.** Building can fail (the blank does not fit the model);
committing can fail or report contacts. Both exist today and do not change.
A model that cannot answer a question in group B, C or E says so, and the
app loses the feature that depended on it, not correctness (section 3).

**Concurrency.** Snapshots are immutable and shared by `Arc`. One plan runs
on one thread over the job stock; caches are shared between plans and keyed
by content. Nothing here changes that.

## 3. Requirements by class

### Correctness

- **C1. Results unchanged for the built-in model.** Plans and cache
  behaviour with `DexelStock` are the same before and after. (As built, the
  keys themselves change once, when the builder's identity joins them in
  piece 4: a persisted path cache starts cold one time.)
- **C2. A cache key identifies content.** Two snapshots with the same
  fingerprint answer every planner question the same. A model that cannot
  promise that must not return a fingerprint, and then its plans are not
  cached.
- **C2b. A cache key never crosses models.** A key made with one model's
  snapshot must not be answered from a cache filled by another model.
- **C3. Setup measurements enclose what they claim.** The extents a model
  reports are within its sampling error of its own material, as #119
  requires of the built-in model.

### Availability

- **A1. A model that offers less still plans.** Without a fingerprint:
  an operation that read cut stock is planned again each time. (As built,
  an operation that read the blank, and the commits, are still reused:
  their keys are the builder's identity, the blank and the toolpaths, not a
  fingerprint.) Without shared-allocation accounting: charged its whole
  size per snapshot. Without extents: later setups are held on the blank
  (the `blank` source of #119). None of these stops a plan.

### Operational

- **O1. No cost for the built-in model.** The dexel snapshot keeps its
  fingerprints, shared-allocation accounting and clearance cache carry-over
  exactly as now.
- **O2. Small pieces**, each leaving the tree working.

### Safeguards against misuse

- **S1.** The app cannot name `DexelStock` outside the one place that
  builds the default model. The crate layering check can enforce this once
  the last use is gone (a deny-list of the type name in `chipwise-cam`).
- **S2.** The conformance suite gains the job-stock questions, so an
  outside model is checked on them before the app relies on it.

## 4. Proposal

Two additions to `chipwise-stockview`, and one seam in the app.

### 4.1 `StockSnapshot`: what the app asks of a snapshot

(First drafted as `JobStock`. Renamed because the app's own evolving state
is `engine::stock::JobStock`, and one snapshot of it is what this trait
describes.)

```rust
/// A stock snapshot as the application keeps it: everything a planner asks
/// (StockView), and what a job needs to cache, measure and evolve it.
pub trait StockSnapshot: StockView {
    /// Identity of the material, for cache keys. Two snapshots with equal
    /// fingerprints answer every planner question the same. None: this
    /// snapshot is never reused from a cache.
    fn material_fingerprint(&self) -> Option<[u8; 32]> { None }
    /// Identity of the cutting history behind the material, for finishing
    /// checks that read it.
    fn cutting_fingerprint(&self) -> Option<[u8; 32]> { None }

    /// Heap memory this snapshot owns alone, and the allocations it shares
    /// with others, visited by address so each is charged once.
    fn memory(&self, shared: &mut dyn FnMut(usize, usize) -> bool) -> usize;

    /// A box around the material; inside `clip` when given. None when the
    /// model cannot measure it.
    fn extents(&self, clip: Option<Aabb3>) -> Option<Aabb3> { None }
    fn center_of_volume(&self) -> Option<Point3> { None }

    /// Commit a toolpath, returning the successor and every contact between
    /// the stock and a part of the tool that may not cut.
    fn commit_with_contacts(&self, path: &Toolpath, tools: &ToolTable,
        options: CommitOptions) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)>;

    /// The same material with fresh query caches, or with the caches of a
    /// predecessor where they still apply. Accelerators: the default is self.
    fn fresh_view(self: Arc<Self>) -> Arc<dyn StockSnapshot>;
    fn with_caches_from(self: Arc<Self>, _previous: &dyn StockSnapshot)
        -> Arc<dyn StockSnapshot>;
}
```

Classification of the six groups of section 1:

| Group | Goes to | Why |
| --- | --- | --- |
| A. Build | the seam of 4.2, not the trait | Building is not a question about a snapshot. |
| B. Identity | `StockSnapshot`, optional | Any cache needs it; a model may not have it (C2, A1). |
| C. Memory | `StockSnapshot`, required | Any bounded cache needs a number. A model with no sharing returns its size and visits nothing. |
| D. Evolve and share | `commit_with_contacts` required; the two cache forms are accelerators with defaults | Contacts are how the app refuses a toolpath. Cache carry-over is the dexel model's optimisation. |
| E. Measure | `StockSnapshot`, optional | #119 and #179 need it; a model may not have it (A1). |
| F. Blank | stays with whoever built the model | The app already knows the blank it asked for. |

`DexelStock` implements `StockSnapshot` with what it has today. `AnalyticStock`
implements it trivially: it measures itself, shares nothing, promises no
fingerprint and refuses a commit, as it already does through `StockModel`.

### 4.2 `StockBuilder`: where the model is chosen

```rust
/// Builds the first snapshot of a job from its blank.
pub trait StockBuilder: Send + Sync {
    fn build(&self, blank: StockBlank, tolerance: f64)
        -> Result<Built, String>;
}

pub struct Built {
    pub stock: Arc<dyn StockSnapshot>,
    /// Reported when the model settled on a resolution coarser than the
    /// tolerance asked for: the `stock.coarse_resolution` finding of #131.
    pub coarse: Option<chipwise_finding::Finding>,
}
```

The default builder is today's `discretize`: the dexel model at the fitted
pitch, refused past twice the requested pitch. It is the only place in
`chipwise-cam` that names `DexelStock`. A host supplies another through the
document API: `EngineOptions` gains `stock: Option<Arc<dyn StockBuilder>>`,
and `None` is the dexel builder.

Two things the builder owes the app, agreed with the embeddable API thread:

- **Determinism.** The same blank and tolerance give the same first
  snapshot. Plans are cached on it.
- **Identity.** The planner's caches outlive a document, so a key made
  under one builder must never match under another. `StockBuilder` has an
  `identity() -> [u8; 32]` that the app folds into its cache scope. This is
  a correctness requirement (C2 across models), and it does not rely on two
  models' fingerprints never colliding.

A build error is a string at first, as today's size refusal is. It can
become a finding with a stable code later without changing the seam.

### 4.3 What the app holds and hands out

- `engine::stock::JobStock`, the app's evolving state, holds
  `Arc<dyn StockSnapshot>` where it holds `DexelStock`.
- `SetupProgram::incoming_stock`, `SetupProgram::entry_stock` and
  `Planned::committed_stock()` hold `Arc<dyn StockSnapshot>`. Their readers (the
  linked-boundary replay, `machine_scene`, the server) use only `StockView`
  methods already, except the replay transfer below.
- A host gets `Arc<dyn StockView>`: the embeddable API's
  `plan.stock_before(op)` and `plan.stock_after(setup)` upcast these
  handles (`Arc<dyn StockSnapshot>` coerces to `Arc<dyn StockView>`). What a host
  needs of the wider trait, such as a setup's stock extents, the API offers
  as typed accessors on the plan, not by exposing `StockSnapshot`.

### 4.4 Not in this piece: carrying stock into the replay

The posted-program replay can start from a planning snapshot
(`DexelStock::simulation_transfer`, a borrow of the kernel's swept stock).
That is a dexel-to-dexel hand-over and is M1's remount work (#124). This
design leaves it reachable by downcast from `dyn StockSnapshot` (an `as_any`
accessor) and does not put it on the interface. An outside model's stock is
replayed from the blank, as the gate's outside-model test does today.

## 5. Alternatives considered

- **Put the app's questions on `StockView`.** One trait instead of two. It
  would push cache identity and memory accounting onto every decorator and
  every planner-facing mock, and #142 has just taken nine methods off that
  trait. The app's questions are a different client's. Rejected.
- **Put them on `StockModel`** (what an implementer writes) and keep the
  app generic over `M: StockModel`. No trait objects, but `Planner`,
  `Planned`, the caches and the server would all gain a type parameter, and
  a host could not choose a model at run time. Rejected.
- **Keep `DexelStock` in the app and convert at the API boundary.** The
  embeddable API could wrap what the app returns as `Arc<dyn StockView>`
  today, with no change inside. It gives hosts stock handles (half of S6)
  and no way to supply a model. It is the first piece of section 6, not an
  alternative to the rest.
- **Require fingerprints and extents of every model.** Simpler app code,
  and no degraded modes to test. It raises the bar for an outside model
  from five methods to about ten for features it may not want. The
  optional forms cost one `Option` each. Not proposed; this is a judgment.

## 6. Order of work

| Piece | Touches | Check |
| --- | --- | --- |
| 1. Hand out views: `incoming_stock`, `entry_stock`, `committed_stock()` as `Arc<dyn StockView>` | `chipwise-cam/src/lib.rs`, `chain.rs`, their readers in `chipwise` and the server | compiles; linked-boundary and machine-scene tests |
| 2. `StockSnapshot` trait in `chipwise-stockview`, implemented by `DexelStock` and `AnalyticStock`; conformance checks for it | `chipwise-stockview` only | conformance suite |
| 3. The app's job stock and commit cache hold `Arc<dyn StockSnapshot>` | `engine/stock.rs`, `engine/operation_cache.rs`, `workholding.rs` | stock, cache and workholding tests; cache key equality before and after |
| 4. `StockBuilder`, default builder, the option to supply one | `engine/stock.rs`, `Planner`, the gate | a plan through the app with the out-of-tree voxel model |
| 5. Deny `DexelStock` in `chipwise-cam` outside the default builder | `scripts/` | preflight |

Piece 1 is what the embeddable API thread is waiting on for stock handles.
Piece 4 is what lets a host supply a model.

## 7. Who is affected

- **The embeddable API thread** (#125): pieces 1 and 4 are its S6. The
  names `stock_before`, `stock_after` and `EngineOptions::stock_model` are
  that thread's; this design supplies what they return and accept.
- **The stock-judged links thread and the adaptive owner**: `chain.rs`
  replays linked boundaries from `incoming_stock`. Piece 1 changes the map's
  value type there, nothing else.
- **M1** (#124): the replay transfer stays as it is (4.4).
- **The setup thread** (#186, #45): `entry_stock` changes type in piece 1.

## 8. As built

Pieces 1 to 4 are in. What differs from the proposal above:

- The trait is `StockSnapshot`, not `JobStock` (4.1).
- `StockBuilder::identity` is folded into two keys, because the planner
  has two caches that outlive a job: the operation cache's scope, and the
  job stock's blank key, which every commit key is chained from.
- `Planner::with_stock_builder` is the app's option. The document API's
  `EngineOptions::stock` passes it through.
- `Lowered::contacts` places a model's collisions on the toolpath's own
  items, so an outside model writes `commit_with_contacts` in three lines
  after `lowered`.
- The outside-model test is `chipwise-cam/tests/outside_stock.rs`: facing
  and an outside profile planned on the voxel stock of
  `chipwise-gate-extension`'s tests. That crate ranks below the app, so the
  test includes the model's source file. The voxel model implements the
  four required methods only: no fingerprint, no extents.
- The gate keeps building its own `DexelStock` for its cases, and takes an
  outside model through `GateRun::verify_with_stock` as before. It does not
  use the builder.
- S2 is `conformance::check_snapshot`. The built-in model, the exact blank
  and the voxel model pass it; two faults given to the voxel model (a
  commit that hides its contacts, one fingerprint for all material) are
  each reported.
- A plan can keep the stock each operation was planned on:
  `Planner::set_stock_record` fills `SetupProgram::stock_before`, with the
  blank for operations before the first cut. It is off by default because
  each snapshot then lives as long as the plan, outside the cache budget.
  It is a separate map from `incoming_stock`, which lowering reads. Asking
  for it changes no toolpath, report or cache hit: the blank built only
  for a record is kept apart from the one the plan reports on.

## 9. Not verified

- That every reader of `incoming_stock`, `entry_stock` and
  `committed_stock()` uses only `StockView` methods. Read for `chain.rs`
  (`distance_source`, `sampling_error`) and `chipwise/src/replay.rs`; the
  server's readers are not all read.
- That cache keys can be compared before and after piece 3 in a test. The
  keys are digests of the fingerprints; the intent is a test that plans a
  coupon twice and sees full reuse, as today.
- The memory accounting form. `visit_replay_allocations` walks shared ray
  pages; whether one callback signature serves an outside model as well is
  a guess until piece 2.
- The cost of `Arc<dyn StockSnapshot>` in `fresh_view` and `with_caches_from`
  (`self: Arc<Self>` receivers and object safety). To be settled when the
  trait is written; the alternative is `&self` methods returning a new
  `Arc`.
- Whether the gate's `prepare_planning_stock` should use the builder of
  4.2 or keep building a `DexelStock` for its own cases.
