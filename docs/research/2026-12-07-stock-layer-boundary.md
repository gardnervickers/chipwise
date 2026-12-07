# Stock layer boundary (M2)

7 December 2026. Design proposal for milestone M2, issues #127 and #131.
Code references are against main `9a8f49dd`. Section 9 lists what I have not
verified.

The stock layer answers one question for every other layer: what material is
left at this step of the job. This note fixes what that layer must guarantee,
what a second implementation must supply, and the order in which the code
moves there without colliding with the one-stock-model work (#75, #135, #136,
#137), the validator work (M1) or the plan-time work (M4).

## 1. What exists today

| Piece | Where | Notes |
| --- | --- | --- |
| Dexel kernel: rays, archive, sweeps, tiles | `chipwise-sim/src/stock.rs` (3,358 lines) and `stock/*` | Shares one `Simulation` struct with the posted-program replay. The crate depends on `chipwise-gcode` and `chipwise-kinematics`. |
| Planning kernel | `chipwise-sim/src/stock/planning.rs` | `PlanningStock { stock: Simulation, .. }`. Uses kinematics only for `Point`, `Pose`, `Transform` and vector helpers. |
| Planner-facing trait | `chipwise-stockview/src/lib.rs:102` | `StockView`, 34 methods. |
| Implementor's trait | `chipwise-stockview/src/lib.rs:369` | `Model`, private, 24 methods. `StockView` is a blanket impl over it. |
| Models | `AnalyticStock`, `DexelStock` | Both in `chipwise-stockview`. |
| Read recorder | `chipwise-cam/src/engine/stock_reads.rs:192` | A `StockView` decorator that logs each question and answer (#74). It must forward all 34 methods. |
| App state | `chipwise-cam/src/lib.rs:150`, `:275` | `BTreeMap<String, DexelStock>`: the concrete type. |

Three facts shape the proposal.

1. **The small trait already exists, but it is private.** Every derived view
   (height field, sections, rest regions, engagement, distance source) is
   computed from a handful of `Model` primitives: `contains`, `height`,
   `bounds`, `pitch`, `exterior_radius`, `excludes_box`, `mesh`. A count of
   the calls in `views.rs`, `section.rs`, `rest.rs`, `engagement.rs` and
   `clearance*.rs` finds no others, apart from dexel and analytic special
   cases (`analytic()`, `dexel_blank()`, `native_dimensions()`,
   `PlanningStock` in `engagement.rs`).
2. **A second model cannot be written outside the crate.** `Model` is
   private and names two private types (`Cache`, `clearance::Occupied`).
   `StockDistance` has no public constructor. `audit_flat_cutter` defaults to
   `Unresolved`, and the prepared audit refuses on `Unresolved`
   (`chipwise-camcore/src/pipeline/prepared.rs:778`).
3. **"Is this region free of stock" is asked five different ways.**
   `excludes_box`, `excludes_clearance_box`, `excludes_axial_cylinder`,
   `cutting_history_covers_box` and `audit_flat_cutter` are one question over
   different region shapes, with the same three-valued answer in different
   encodings (`false` means unknown in four of them).

## 2. Semantics

A **snapshot** denotes a set of points `M` in the part frame, in millimetres:
the material the model says is left. `M` approximates the true remaining
material `S`. Each model states one number, its **resolution** `h`: a feature
of `S` thinner than `h` may be missing from `M` or present in it.

Queries fall into three classes, and each class has its own error contract.

- **Certificate.** `probe(region, tolerance)` returns `Clear`,
  `Material { witness, depth }` or `Unknown`. `Clear` means no point of the
  region, shrunk inward by `tolerance`, is in `M`. `Material` carries a point
  of `M` inside the region and a lower bound on how deep. `Unknown` promises
  nothing.
- **Measurement.** Point membership, first material along a ray, and
  everything derived from them (height fields, sections, rest regions,
  engagement). Accurate to `h` and to the tolerance the caller passes. Errors
  may fall either way.
- **Evolution.** `commit(toolpath, tools, options)` returns a successor
  snapshot and a record. The successor's material is the predecessor's minus
  the swept cutting volume.

**Failure model.** A query returns an answer, `Unknown`, or a typed error. It
does not panic and it does not guess. A size or budget limit is a typed error
that says what would fit. A commit in which a non-cutting part of the tool
meets `M` reports a collision in its record and removes nothing for that
contact.

**Concurrency.** A snapshot is immutable and `Send + Sync`. Any number of
threads may read one. Two commits from the same snapshot, on any threads,
give two independent successors; neither affects the other or the
predecessor. Caches inside a snapshot must not change any answer.

**Determinism.** The same question to the same snapshot returns the same
bits, whatever the thread count and whatever was asked before. Identity
across CPU architectures is #120 and is not claimed here.

## 3. Requirements by class

### Correctness

- **C1. Sound certificates.** `probe(R, t) = Clear` implies no point
  deeper inside `R` than `t` plus the model's sampling error satisfies
  `contains`. `Unknown` is never treated as `Clear` by a consumer. This is
  today's rule ("could not prove clear is not clear"), stated against the
  model's own membership test so it can be checked on any model.

  The sampling error is part of the statement because the dexel cutter audit
  decides on ray centre lines, and material can sit between them. The
  conformance suite found the limiting case: a cutter thinner than the
  sampling error can be proved clear inside solid stock, because no centre
  line crosses it (#141).
- **C2. Conservative commit.** The successor never contains a point the
  predecessor did not (cutting never adds material). The successor still
  contains every point of the predecessor farther than `h` plus the commit
  tolerance from the swept cutting volume (cutting never removes material the
  cutter did not reach). The second half is the safety direction: removing
  too much would make later certificates wrong.
- **C3. Immutable snapshots.** No commit changes the answers of an existing
  snapshot.
- **C4. Determinism**, as in section 2. The read log (#74) and reproducible
  NC both rest on it.
- **C5. One source.** A planning decision at step `k` reads the snapshot of
  step `k` through this interface, and nothing else that records removed
  material. This is the one-stock-model rule.

C1 to C4 are properties of a model and are checked by a conformance suite
(section 5). C5 is a property of the callers.

Not required for correctness: that `M` equals `S`. No sampled model has that.
What a model owes is an honest `h`. The independent check that the posted
program is safe against the real geometry is the posted-program replay (M1),
not the planning stock.

### Availability

- **A1. Resolving power.** A model that answers `Unknown` to everything meets
  C1 to C5 and plans nothing. For plans to come out, `probe` must resolve
  boxes and straight flat-cutter sweeps over material the same snapshot
  chain has cut. The conformance suite reports the resolve rate; the gate
  needs it high enough to link the sample jobs.
- **A2. Size.** A blank that does not fit at the requested resolution gets a
  coarser one that fits, reported, instead of a refusal (#131, section 7).

### Operational

- **O1.** Structural sharing between snapshots (memory and commit cost).
- **O2.** Native accelerators: sparse commit of a prepared move, native
  sections and engagement, cutting-history certificates.
- **O3.** The crate split, so the kernel builds without G-code or
  kinematics and the stock layer can be embedded.
- **O4.** A smaller planner-facing trait, so the read recorder and any
  wrapper forward fewer methods.

### Safeguards against misuse

- **S1.** A guard test that fails when a strategy or adapter crate defines a
  type that stores stock or cleared material (#136, with the adaptive owner).
  It enforces C5; it is not what makes C5 true.
- **S2.** The conformance suite, run on every model in the tree and on the
  out-of-tree model in `chipwise-gate-extension`.
- **S3.** The posted-program replay stays independent of the planning
  snapshot. It will share the dexel kernel crate with the planning stock.
  That is a common-mode risk I accept as a design choice: a kernel bug would
  affect both. Keeping the two replays in separate snapshots with separate
  inputs is what the validator's independence means today, and that does not
  change.

## 4. The interface

Two traits, with one job each.

### `StockModel`: what an implementation supplies

```rust
/// Part frame, millimetres. See the crate docs for C1 to C4.
pub trait StockModel: Send + Sync {
    /// A box enclosing all material, or None when empty.
    fn bounds(&self) -> Option<Aabb3>;
    /// Features thinner than this may be missed.
    fn resolution(&self) -> f64;

    // Measurement
    fn contains(&self, points: &[Point3], inside: &mut [bool]);
    /// Distance along the ray to the first material, if any.
    fn first_material(&self, origin: Point3, direction: Unit3) -> Result<Option<f64>>;
    /// A certified lower bound on distance to material; 0 means unknown.
    fn clearance_lower_bound(&self, point: Point3, limit: f64) -> f64 { 0.0 }
    /// The boundary surface used for nearest-point queries.
    fn boundary(&self) -> Result<Option<Arc<TriMesh>>>;

    // Certificate
    fn probe(&self, region: &Region, tolerance: f64) -> Presence { Presence::Unknown }

    // Evolution
    fn commit(&self, path: &Toolpath, tools: &ToolTable, options: CommitOptions)
        -> Result<Committed>;

    /// Optional native accelerators. Each must return what the generic path
    /// returns, within the stated tolerance.
    fn native(&self) -> Native<'_> { Native::none() }
}
```

Eight required or defaulted primitives plus one accessor. `Region` is a
closed enum: `Box`, `Cylinder { start, end, radius }` and
`FlatCutterSweep { from, to, axis, radius, flute }`. `Presence` is the
three-valued answer of section 2. `Committed` carries the successor and the
`CommitRecord`, which replaces `last_commit()` on the snapshot.

`Native` groups the optional capabilities: prepared (sparse) commit, native
sections, native engagement, and a cutting-history certificate. A model that
offers none still works; it is only slower.

This is today's private `Model` with the private types removed, the five
region tests merged into `probe`, and the dexel and analytic special cases
moved behind `Native`.

### `StockView`: what planners call

`StockView` stays the trait a planner holds (`PatternCtx::stock`,
`PreparedJudge::stock()`), and stays blanket-implemented for every
`StockModel`, so the read recorder keeps working as a decorator at the level
of whole questions. It shrinks to the questions that have a production
caller:

| Group | Methods kept | Merged or removed |
| --- | --- | --- |
| Membership | `occupied_batch` | `occupied` becomes a helper on `dyn StockView` |
| Fields | `heightfield`, `section`, `section_above`, `section_on`, `material_intervals_on` | `drop_field`, `section_raster`, `cylinder_section`, `cylinder_section_raster`: no production caller found; delete, or move to free functions if a test needs them |
| Rest | `rest_regions_in` | `rest_regions` (full-part form) folds into it |
| Engagement | `engagement_batch`, `engaged_flanks_above` | `engagement`, `engagement_summary_batch` |
| Bounds | `bounds`, `entry_support_height` | `conservative_bounds`, `clearance_bounds`, `local_clearance_bounds`, `entry_probe_bounds` are four names for one or two answers |
| Clearance | `distance_source`, `clearance_scenes` (each takes an optional log) | `logged_distance_source`, `logged_clearance_scenes` |
| Certificate | `probe` | `excludes_box`, `excludes_clearance_box`, `excludes_axial_cylinder`, `cutting_history_covers_box`, `audit_flat_cutter` |
| Evolution | `commit`, `commit_prepared` | `last_commit` (the record comes back with the successor) |

That is 34 methods to about 15. The exact list is settled per method when
each piece lands, from the callers at that commit; the caller counts I took
are in section 9.

`section_on` and `material_intervals_on` take a `ChartGeometry`. They are the
axis-general forms and the ones the out-of-tree cone chart uses. The plane
forms stay because every prismatic strategy calls them; whether they become
thin wrappers over the chart forms is a later choice and does not affect the
boundary.

### Alternatives considered

- **One trait of about ten methods that includes sections and height
  fields** (the shape sketched in #127). An outside model would then have to
  implement sections itself or call helper functions from each method. The
  two-trait form gives the same planner surface and makes the helpers the
  default. I see no advantage in the single trait.
- **Record at the primitive level and drop the planner trait.** The read
  recorder would log `contains` and `first_material` calls. A height field
  is millions of them. Recording whole questions keeps the log small, so the
  planner trait stays.
- **Free functions instead of `StockView`.** Works for callers, but a
  decorator can no longer intercept a question. Rejected for the same
  reason.
- **A separate backend-free interface crate** (`chipwise-stock`) with
  `DexelStock` moved into the kernel crate. Purer, but the kernel crate would
  then depend on the planner interface, and the validator would inherit that
  dependency. Keeping the dexel adapter beside the interface in
  `chipwise-stockview` costs one dependency (interface crate on kernel
  crate) and avoids about thirty import changes. I recommend keeping it
  there.

## 5. Conformance and the out-of-tree model

`chipwise_stockview::conformance` (behind a `conformance` feature) takes a
model factory and checks, with seeded random regions, points and short
toolpaths:

1. C1: every `Clear` region contains no sampled point with `contains`.
2. C1: every `Material` witness is in the region and satisfies `contains`.
3. C2: after a commit, no sampled point entered the material, and points
   outside the swept volume by more than `h` plus tolerance did not leave.
4. C3: the predecessor answers a fixed question list identically before and
   after the commit.
5. C4: a question list asked twice, and from several threads, gives equal
   bits.
6. A1: the resolve rate of `probe` on regions cut by the test's own
   commits, reported as a number.
7. Agreement with a box blank's closed form to within `h`.

`AnalyticStock` and `DexelStock` run it in `chipwise-stockview`. A third
model lives in `chipwise-gate-extension`, written only against public API: a
box blank minus a list of swept flat cutters, evaluated in closed form. It
runs the suite and then carries one authored job through the gate. That is
M2's exit test. `scripts/check_gate_extension.py` already forbids a commit
that changes both the extension and `chipwise-stockview`, so the API opens in
one commit and the model arrives in the next.

## 6. Crates

```
chipwise-geom   (holds the plain Point / Pose / Transform helpers that were in kinematics)
   └ chipwise-cutter
        └ chipwise-dexel      rays, archive, sweeps, planning kernel, part mesh,
        │                     cell classification against the part
        ├ chipwise-sim        decode, joint-space motion, joint replay, playback
        └ chipwise-stockview  StockModel, StockView, derived views, AnalyticStock,
                              DexelStock, conformance
             └ chipwise-camcore …
```

`chipwise-dexel` has no G-code or kinematics dependency. `chipwise-sim` keeps
everything that knows a controller or a machine, and re-exports the kernel's
`stock`, `part`, `sweep` and `tool` modules so no caller's imports change.
`chipwise-stockview` no longer depends on `chipwise-sim` or
`chipwise-kinematics`.

**Where the line falls.** The cut follows the dependency line. The only
kernel code that needed a machine was the conversion of timed joint moves to
sweeps and the time law of a joint move. Those stay in `chipwise-sim` behind
a small kernel trait (`stock::MachineMoves`: the caller supplies each move's
record, its straight spans and a clock). Everything else moves as whole
files.

#127 said classification stays with the simulator. It cannot in this step.
`PlanningStock` wraps the same `Simulation` struct as the replay and uses its
cell-class lattice for `material()` and `mesh()`, so the class mechanics
(`classes.rs`, `metrics.rs`, `Simulation::classify`, `RemovalAuthorization`)
move with the kernel. Lifting them back out means splitting `Simulation`
into a kernel stock and a verdict layer. That is a refactor of the validator
and belongs with M1's verify work, on top of a read-only "rays with removal
provenance" API. It is filed as a follow-up, not done here.

The split changes no result. One size changes: a recorded joint move now
holds a shared clock and an index in place of a copy of the whole joint
move, so the replay's memory per move drops.

## 7. Size limit (#131)

The planning pitch the tolerance asks for is
`min(tolerance * sqrt 2, longest / 128)`. The kernel has two hard caps:
2,048 cells per axis and 2,000,000 rays. At the default 0.1 mm tolerance a
blank longer than about 290 mm did not fit and was refused.

What is built:

1. **Fit, and say so.** `planning::fitted_spacing` returns the finest pitch,
   no finer than asked, that fits both caps. The job stock uses it when it is
   at most twice the pitch asked for, and the plan carries a warning finding
   (`stock.coarse_resolution`, class inconclusive) with the pitch used, the
   pitch asked for and what stock checks resolve. The model's
   `sampling_error()` returns the real value, so a consumer that sizes a
   margin from it stays correct.
2. **Past twice, refuse with the number.** The refusal names the tolerance at
   which the stock would fit ("It fits at a tolerance of 0.18 mm or
   coarser").

At 0.1 mm this moves the length limit from about 290 mm to about 580 mm.

**Why a factor of two.** C1 to C4 hold at any pitch; what changes is the
sampling error. No planner reads the pitch today: they sample sections at a
pitch taken from the tolerance and rely on the stock being at least that
fine. Twice the pitch keeps the sampling error at 0.2 mm for the default
tolerance, the size of the default floor and wall allowances, so a skin left
for finishing is still on the edge of what the stock can see. Beyond that,
decisions made from thin stock would be made blind. The factor is a design
choice, not a correctness bound; the warning is what makes it honest.

**Lifting the cap** by storing rays in tiles, so the limit is on occupied
material, is a kernel change with plan-time consequences. The M4 thread owns
it.

## 8. Order of work

Each piece is one or two small commits through the integration lane. The
crate split goes first because the M1 and M4 threads are holding their edits
to the kernel files until it lands.

| Piece | What | Files | Collides with |
| --- | --- | --- | --- |
| P1 | `chipwise-dexel` split; plain math types to `chipwise-geom`, re-exported from kinematics; `chipwise-stockview` drops the simulator and kinematics dependencies | `chipwise-dexel` (new), `chipwise-sim`, `chipwise-geom`, `chipwise-kinematics`, `chipwise-stockview` imports, `layers.toml` | M1 and M4, who are holding; the gouge fix lands first and this rebases over it |
| P2 | Publish `StockModel` (today's `Model` without private types), a public way to build `StockDistance`, `probe` with the old methods kept as wrappers, the conformance suite | `chipwise-stockview` | nobody |
| P3 | Out-of-tree model and gate run | `chipwise-gate-extension` | nobody |
| P4 | #131 step 1 | `chipwise-cam/src/engine/stock.rs`, kernel grid caps, consumers found | M4 (planning stock); agreed |
| P5 | Callers move to `probe` and the merged bounds; old methods deleted; recorder shrinks | `chipwise-camcore` pipeline and `link/*`, ops crates, `stock_reads.rs` | adaptive owner (`link/*`, adapter); after #136, or as a patch they apply |
| P6 | App holds `Arc<dyn StockView>` instead of `DexelStock` | `chipwise-cam` | M3 (#125); filed as its own issue |
| Later | Split `Simulation` into kernel stock and verdict layer; retarget `chipwise_sim::stock` imports to `chipwise_dexel` | kernel and simulator | M1 |

P2 keeps every existing method, so nothing the adaptive work calls changes
under it.

**What the adaptive work can rely on.** `section`, `section_above`,
`heightfield`, `occupied_batch`, `rest_regions_in`, `commit_prepared` and
the record it returns keep their meaning. `audit_flat_cutter` keeps working
until P5 and then becomes `probe(Region::FlatCutterSweep)`, with the same
verdicts. If a level needs a question the interface lacks (for example "what
is uncut inside this polygon at this depth"), it is added to `StockView`, not
built beside it.

## 9. Not verified

- The caller counts behind the table in section 4 come from a text search
  for `.name(` outside `chipwise-stockview`, tests and benches. They are a
  starting point. Each deletion is checked at its own commit.
- That `DexelStock` meets the second half of C2 at every pitch. The kernel
  comments say cells are tested over their full transverse width; I have
  read `excludes_box` and `excludes_axial_cylinder` and not the sweep code.
  The conformance suite is how this gets checked.
- The list of consumers that compare stock against a tolerance (#131).
- Whether `first_material` should be required. A default by stepping
  `contains` at `h` is possible but slow.
- How vendors implement their stock internally. Section 10 separates what
  their documents state from what I infer.

## 10. Other CAM systems and research

What the sources say, and what it means for this design.

| System or paper | What it states | Bearing on Chipwise |
| --- | --- | --- |
| [ModuleWorks utilities](https://moduleworks.com/software-components/utilities) | "The Stock Manager tracks and stores the current status of the rest material. It enables users to obtain the rest material stock for consecutive toolpath calculations or an intermediate stock model for the simulation." | The stock is a component of its own, read by both toolpath calculation and simulation. Same split as `chipwise-dexel` under planner and validator. |
| [MachineWorks 8.3, 2021](https://www.digitalengineering247.com/article/machineworks-8.3-release-debuts/cam) | "A new API to allow direct export of points on the Visicut dexel grid has been added to support enhanced query of the in-process stock specifically for use in rest-machining algorithms." It keeps a polygonal B-rep model and sampled models side by side. | A vendor found that rest machining needs a query API on the stock, not only a mesh export. Supports a query trait over mesh hand-off. |
| [PowerMill stock management](https://help.autodesk.com/cloudhelp/2022/ENU/PWRM-ReferenceHelp/files/GUID-498A6501-5E19-4346-BE42-C47BC46149AD.htm) | "Use the Stock management page to use a stock model and specify material thickness options. This limits the toolpath to the stock model." | The stock model is an object a toolpath names as an input. Chipwise makes that implicit (each operation's incoming snapshot); the dependency is the same. |
| [Fusion, continue rest machining](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-CONTINUE-REST-MACHINING.htm) | Stock passes to the next setup through a "From Preceding Setup" stock mode with a "Continue Rest Machining" option, with prerequisites on the first setup. | Carrying stock across setups is a stock-definition feature (layer 1 reading layer 2). It is #119 and #124, outside M2, and the snapshot interface must not prevent it. |
| [Sullivan, Erdim, Perry, Frisken 2012](https://merl.com/publications/TR2012-025), Computer-Aided Design 44(6) | The workpiece is "the Boolean difference between distance fields representing the original workpiece volume and distance fields representing the volumes of the milling tool swept along the prescribed milling path", with "accuracy better than 1 micron, and low memory requirements". | A distance-field model is a credible second backend: `clearance_lower_bound` and `probe` are native to it. It is the reason those two are in the core trait and not dexel-specific. Related patents exist; not a legal view. |
| [Bank and Bugdayci 2026, FusionCut](https://arxiv.org/abs/2603.03504) | Engagement from a B-rep kernel. Exact modelling "has been hampered by reliance on proprietary, inaccessible software"; discrete modelling "sacrifices geometric fidelity for algorithmic generality". | When Chipwise is embedded in a CAD package, the host's B-rep kernel could answer the same questions exactly. That is the second out-of-tree model worth keeping possible. |
| [Chakal et al. 2026](https://arxiv.org/abs/2608.29955) | A machining digital twin with "a voxel-based workpiece representation" and a reported mean depth error of 0.16 mm. | Voxels remain in use where speed matters more than accuracy. Nothing in the interface assumes rays. |

Two points come from memory and from search summaries, not from a page I
opened today, so treat them as unconfirmed. Siemens NX offers a level-based
and a 3D in-process workpiece for cavity milling: the first is a set of 2D
regions per cut level and the second a faceted body. Mastercam has an
explicit stock model operation that later toolpaths name as their rest
material source. Both match the pattern above: one stock, read through a
small set of questions, with a cheaper per-level view for planar roughing.
The per-level view is what `section` and `section_above` are here.

On representation: I found no neutral comparison of tri-dexel, voxel and
distance-field models. Each paper measures its own. The practical reading is
that dexel rays are a sound default at this part size, and that the
interface should let a distance-field or B-rep model be tried without
touching a planner. That is what M2 delivers.
