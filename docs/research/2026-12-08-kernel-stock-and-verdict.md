# The kernel stock and the verdict on it (#143)

8 December 2026. Design for issue #143, the follow-up to the
`chipwise-dexel` split (#127). Code references are against main `0072e1ae`.
Section 8 lists what is and is not verified.

The kernel crate still holds two things in one struct: the swept stock, and
the judgement of that stock against a part. This note separates them.

## 1. What exists today

`chipwise_dexel::stock::Simulation` (`stock.rs:270`) has fifteen fields.
They fall into two groups, and `simulate_input` (`stock.rs:1166`) already
builds them in two phases.

| Group | Fields | Built by |
| --- | --- | --- |
| Swept stock | `grid`, `rays`, `sweeps`, `moves`, the remaining volume in `summary`, `collisions` | Compiling moves into sweeps and cutting the three ray grids. Needs no part. |
| Verdict | `part`, `finish_tolerance`, `removal`, `classes`, `part_columns`, `final_deviation`, `surface_gouges`, `regions`, the leftover and gouge maxima in `summary` | `classify` and `find_surface_gouges`, after the rays are final. Needs the part. |

Who holds a `Simulation`:

- The posted-program replay (`chipwise-sim` `joint.rs`, and the pose
  entry points `simulate_poses*`), which uses both groups.
- `PlanningStock` (`stock/planning.rs:538`), which wraps a `Simulation` with
  `Classes::Unclassified`, no part and no removal authorization. It reads
  `grid`, `rays`, `sweeps`, `moves`, the remaining volume, `contains`,
  `sampling_grid` and `ray_top`. The planning submodules (`boundary`,
  `sparse`, `engagement`, `cutter_contact`, `clearance`) read only `grid`,
  `rays`, `sweeps` and `moves`.
- `StockTransfer`, which carries final material to a new setup and reads
  `grid` and `rays`.

Who reads which methods from outside the crate (counted by call sites):

- Swept stock only: `contains`, `top_z`, `resolution_mm`, `sampling_grid`,
  `plane_section`, `cylinder_section`, `heightfield`, `ray_intervals`,
  `dexel_intervals`, `removed_volume_by_line`. Used by `chipwise-cam`,
  `chipwise-stockview`, `chipwise-camcore`, `chipwise-ops-prismatic`,
  `chipwise-camcheck`, `chipwise-cam-server`.
- Verdict: `regions`, the summary maxima, `deviation_metrics*`,
  `leftover_review_where`, `nearest_part_surface`, `volume*`,
  `mesh_bounded_until`. Used by `chipwise-verify`, `chipwise-cam-server`,
  `chipwise-cam`, `chipwise-camcheck`, `chipwise-gate`.

About seventy import sites in seven crates reach all of this through the
`chipwise_sim::{stock, part, sweep, tool}` re-exports.

## 2. Semantics

A **swept stock** is a blank and an ordered list of tool sweeps, held as
three Cartesian ray grids. Each surviving run on a ray is either uncut or
removed, and a removed run names the sweep that first removed it. A sweep
names its move, the tool component, and whether that component may cut. It
answers: is there material at this point at this time, and if not, which
move took it and when.

A **verdict** is a swept stock compared with a part: each cell is stock,
leftover, gouge or air; cells group into regions; distances to the part
give deviation metrics. It depends on a part mesh, a finish tolerance and,
optionally, the removal each operation is authorized to make.

A **contact** (`Collision` today) is a sweep by a component that may not
cut, or a rapid, that removed stock. It is a fact about the swept stock and
needs no part.

**Failure model.** Both phases are pure functions of their inputs and can be
cancelled. A cancelled or failed run returns an error and no partial value.

**Concurrency.** A swept stock is immutable after it is built and is shared
by reference or `Arc`. The verdict is computed once from it and is also
immutable. Nothing here adds shared mutable state.

## 3. Requirements by class

### Correctness

- **C1. No result changes.** Every number, region, mesh and volume the
  replay and the planning stock return is the same before and after, bit
  for bit. This is a change of structure only.
- **C2. The planning stock cannot read a verdict.** After the change it
  holds a type that has no part and no classes. Today the type allows it
  and only convention prevents it.

### Availability

None. No behaviour at run time changes.

### Operational

- **O1. No slower.** Classification visits every cell. Reading the swept
  stock through an interface must not add work per cell.
- **O2. Small pieces.** Other threads edit these files (M4 in the sweep and
  planning code). Each piece must land as a short move that is easy to
  rebase over.

### Safeguards against misuse

- **S1.** The split is enforced by privacy, then by the crate boundary, not
  by a comment.
- **S2.** The crate layering check (`crates/layers.toml`) already forbids
  the kernel from depending on the replay.

## 4. Proposal

Three stages. Each stands on its own and leaves the tree working.

### Stage 1. Two types inside `chipwise-dexel`

```rust
/// A blank and the sweeps that cut it: three ray grids with the move that
/// first removed each run.
pub struct SweptStock {
    grid: Grid,
    rays: [ReplayVec<Ray>; 3],
    sweeps: ReplayVec<RecordedSweep>,
    moves: ReplayVec<RecordedMove>,
    remaining_mm3: f64,
}

/// A swept stock judged against a part.
pub struct Simulation {
    pub summary: Summary,
    pub collisions: Vec<Collision>,
    pub regions: Vec<Region>,
    stock: SweptStock,
    // classes, part_columns, final_deviation, surface_gouges, part,
    // finish_tolerance, removal
}

impl Deref for Simulation { type Target = SweptStock; }
```

- The swept-stock methods of section 1 move to `impl SweptStock`.
  `Simulation` dereferences to it, so every caller of `sim.contains(..)`
  compiles unchanged. `StockTransfer::new` takes either type (`impl
  AsRef<SweptStock>`), because two callers let its parameter infer the
  type of a variable that holds a `Simulation`.
- `PlanningStock` holds a `SweptStock` (C2). `StockTransfer` borrows one.
- `simulate_input` becomes `sweep(..) -> (SweptStock, Vec<Collision>)`
  followed by `Simulation::judge(stock, collisions, part, settings,
  removal)`.
- The public fields `summary`, `collisions` and `regions` stay on
  `Simulation` with their JSON unchanged.

No file moves and no public name is removed in this stage. `SweptStock` is
the one new public name.

### Stage 2. The verdict reads the swept stock through one interface

The verdict code (`classes.rs`, `metrics.rs`, `surface_gouge.rs`, and the
`classify`, region, volume, mesh and leftover parts of `stock.rs`) moves to
a sibling module `verdict` in the same crate. `SweptStock`'s fields become
private to the `stock` module, and `verdict` reads them only through a
read-only interface, the "rays with removal provenance" of the issue:

- the grid: bounds, dimensions, pitch and index arithmetic;
- the material at a cell: air, stock, or removed with the removing sweep
  and a witness point on the ray that decided it;
- for a sweep: its move's operation, line and source, its component,
  whether it is a contact, and its first-contact time at a point;
- the runs on a ray with their removing sweeps, for the gouge search and
  the deviation metrics.

Module privacy enforces S1 while the code is still in one crate, where a
missed dependency is a compile error to fix rather than a public API to
design twice. The interface functions are `#[inline]` and return the
kernel's own small `Copy` values, so the classifier's inner loop is the
code it is today (O1).

**As built.** `crate::verdict` holds `Simulation`, its summary, regions,
volumes and removal authorization, the `simulate*` entry points, and the
classifier, metrics and ray-gouge files. `stock` re-exports the public
names, so no outside path changes. What the verdict imports from the
kernel is the whole interface:

| Kind | Items |
| --- | --- |
| The stock | `SweptStock` with `grid()`, `material(point, cell)`, `runs(axis, ray)`, `runs_above(axis, ray, low)`, `run_at(axis, ray, coordinate)`, `removal(source)`, `move_count()`, `move_op(index)`, `end_time()`, `remaining_mm3()` |
| Values | `Grid` (bounds, dimensions, pitch, index arithmetic), `Interval` (a run: range and source), `Material`, `Removal` (`is_contact`, `is_rotary`, `move_index`, `op`, `line`, `source`, `time_at(point)`) |
| Building one | `sweep_input` and `ReplayInput`, which return the swept stock and its contacts |
| Shared vocabulary | the class bytes of a stock mesh (`AIR`, `STOCK`, `LEFTOVER`, `GOUGE`, `COLLISION`, `COLLISION_GOUGE`, `THIN`), `UNCUT`, `DENSE_CLASS_LIMIT`, `mesh::contour_with`, `axes`, `ray_point`, cancellation and profiling helpers |

The rays, the interval archive, the recorded sweeps and the recorded moves
are no longer reachable from the verdict. `SweptStock`'s fields are private
to `stock`.

One test read ray internals to hash a replay's dexels; it now reads the
same runs through `runs`. `stock/mesh.rs` (marching tetrahedra over class
bytes) stays in the kernel because the planning stock's boundary mesh uses
it too.

### Stage 3. The verdict leaves the kernel crate

- The interface of stage 2 becomes `pub`.
- `verdict` moves to `chipwise-sim` as `chipwise_sim::verdict`, with
  `Simulation`, `Summary`, `Region`, `RemovalAuthorization`, the deviation
  metrics and the `simulate*` entry points.
- `chipwise-dexel` keeps `SweptStock`, the sweep entry point, `Collision`,
  `PlanningStock`, `StockTransfer`, `StockShape`, `StockSource`, `PartMesh`
  and the tools.
- The `chipwise_sim::{stock, part, sweep, tool}` re-exports are removed.
  Callers import the kernel from `chipwise_dexel` and the verdict from
  `chipwise_sim`.

`PartMesh` stays in the kernel. A blank can be a closed mesh
(`StockSource::Mesh`), so the kernel needs the type whether or not a
verdict exists.

**As built.** `chipwise_sim::verdict` holds everything `crate::verdict` held
in stage 2, and also exports the joint replay's entry points (`simulate`,
`simulate_from` and their variants). The interface of stage 2 is public in
`chipwise_dexel::stock`, together with `sweep::Range` and six part mesh
queries the verdict calls (`distance`, `distance_and_face`,
`beyond_tolerance`, `bounds`, `crossings_along`, `vertical_exposure`).

Callers changed only in their `use` lines and paths: 83 Rust files in
twelve crates, rewritten by a script that sorts each imported name into
kernel or verdict. Nine crates gain a `chipwise-dexel` dependency in the
section where they already had `chipwise-sim`; `chipwise-stockview` gains
`chipwise-sim` as a test dependency, for the one test that compares a
planning commit with a replay.

The small accessors are `#[inline]`, because test builds (`profile.ci`)
have no link-time optimization and would otherwise call across the crate
boundary for each cell. Release builds use thin LTO.

## 5. Alternatives considered

- **Do stage 3 directly.** One step instead of three. The interface would
  be designed and made public at the same time as about 2,500 lines move
  and seventy imports change, in files another thread is editing. A wrong
  cut would be found late. Rejected for O2.
- **A trait instead of a concrete type** (`trait Provenance`), so another
  stock model could be judged. The exit test of M2 showed an outside model
  can plan; nothing asks for an outside model to be replayed and judged.
  A trait can be put over the same interface later without moving code
  again. Not proposed.
- **Put the verdict in `chipwise-verify`.** That crate turns replay results
  into findings and depends on `chipwise-sim`. The verdict is the replay's
  result, not a finding, and `chipwise-sim`'s stated purpose is "part-frame
  stock verification". Putting it in `chipwise-verify` would make every
  user of regions or deviation metrics depend on the findings crate.
  Rejected; this is a judgment about where a reader would look.
- **Leave it.** The cost is that the kernel crate carries part
  classification, and `PlanningStock` carries nine fields it never uses.
  No defect follows from it today. The issue is P3 for that reason.

## 6. Order of work

| Piece | Touches | Size | Check |
| --- | --- | --- | --- |
| 1a. `SweptStock` and `Simulation { stock, .. }`, methods moved, `Deref` | `chipwise-dexel/src/stock.rs`, `stock/*.rs` | field and `impl` moves within the crate | kernel, replay and stockview tests; preflight captures |
| 1b. `PlanningStock` and `StockTransfer` on `SweptStock` | `stock/planning.rs`, `planning/*.rs` | type changes | planning and conformance tests |
| 2. `verdict` module and the read-only interface | new `chipwise-dexel/src/verdict/`, moved files | file moves plus the interface | same, plus a replay timing comparison |
| 3a. Verdict to `chipwise-sim` | `chipwise-sim`, `chipwise-dexel` | file moves | same |
| 3b. Imports in seven crates, re-exports removed | `use` lines in `chipwise`, `chipwise-cam`, `chipwise-camcheck`, `chipwise-cam-server`, `chipwise-gate`, `chipwise-gate-extension`, `chipwise-ops-prismatic` | about seventy lines | compiles; no test changes |

Pieces 1a and 1b touch only the kernel crate. Piece 3b touches many crates
lightly and conflicts with anything that edits the same `use` lines, so it
goes last and in one quiet window.

## 7. Who is affected

- **M4** edits sweep and planning code in `stock.rs` and `stock/planning*`.
  Pieces 1a, 1b and 2 move code those edits sit next to. They need a window
  agreed through the coordinator, as the crate split did.
- **M1** owns `chipwise-verify`. It reads `Simulation`, `Region`,
  `RegionKind` and `Collision`; only its import paths change, in 3b.
- **The adaptive owner** and the strategy crates use swept-stock queries
  through `chipwise-stockview`, which is untouched until 3b.

## 8. Verified and not verified

Verified: before stage 1, `Simulation` was constructed in two places, both
in the kernel. No other crate builds one by its fields. After stage 2 the
verdict compiles against the interface in section 4 alone; the run-length
classifier needed nothing beyond `material` and `removal`.

Not verified:

- That classification through the interface costs nothing on a real job.
  Measured on a 200 x 134 x 134 grid against a part with an internal
  cavity (`classification_timing`, an ignored test; best of five on one
  thread, two runs each, `profile.ci`): a replay with dense classes took
  0.200 s and 0.199 s at stage 2 and 0.198 s and 0.195 s at stage 3; the
  run-length classifier took 0.184 s and 0.183 s, then 0.181 s and
  0.178 s. No slower across the crate boundary. The sample jobs have not
  been timed; the lane's logs do not record replay time per sample.
- Sizes in section 6 are estimates from line counts, not from a trial.
