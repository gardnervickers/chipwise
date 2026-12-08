# A setup's entry stock (#119)

8 December 2026, revised the same day. Design for issue #119. Code
references are against `claude/project-thread-nvm4up` at `fee83890` (the #45
slices that remove the automatic flip and give each setup its own vise),
because that branch rewrites the files this touches and lands first.

**What the revision changes.** The first version proposed one box per setup,
written to `setup["stock"]` at the setup boundary, and said the blank was
always a safe value for it. Checking the readers showed two things that
break that proposal (section 2). The box has two kinds of reader that need
opposite things from it, and most readers resolve before any stock is cut.
The proposal in section 5 is the result of going back to the semantics
rather than patching the first one.

## 1. What exists today

| Piece | Where | Notes |
| --- | --- | --- |
| The box | `setup["stock"]`, written by `plan::Frame::new` in the geometry stage | Before any toolpath is planned. After #45 slice 1 it is the blank for every setup. Before, a later authored setup had the part's bounding box. |
| The work origin | `plan::Frame::new`, from the blank or the part | Never from the setup's box. Changing the box does not move the origin. |
| The real stock | `engine::stock::JobStock`: one part-frame dexel state for the job, advanced in setup order and then operation order | Settled lazily, when an operation is about to plan. |
| What is recorded | `setup["incoming_stock"]`: the carried extents, captured at the first operation that plans in a later setup (`lib.rs`, `capture_entry_stock`) | Written after that setup's operations are planned. Only the workholding force assessment reads it. |

## 2. Who reads the box, and what each needs

Every reader takes `setup["stock"]`. They fall into two classes.

**Clearance readers** ask "where could material be?" They need a box that
*contains* the material. Too large costs air moves. Too small is unsafe.

- Heights: `HeightFrame::from_setup`, `spec/heights.rs`, `job.rs` (stock top
  and bottom for retract, clearance, top and full depth).
- Operation targets, resolved in the geometry stage and stored in each
  target: `operation_targets/roughing.rs` (`top_z`, the roughing boundary),
  `roughing/bores.rs`, `area_chains.rs`, `guide_chains/slot.rs`,
  `engine/indexed.rs` (`top_z`, `full_depth_z`), `plan.rs`.
- Planners that read the top or bottom directly: `facing.rs`, `holes.rs`,
  `trace.rs`, `next_wall.rs`, `next_slot.rs`.
- The table fit: `environment::work_envelope`, `machine_fit_blocker`.
- Indexed operations: `index_frame_templates` turns the box into the index
  frame, in the geometry stage.

**Contact readers** ask "where are the faces the workholding touches?" They
need the faces themselves. An error in either direction is wrong, and the
unsafe direction is the opposite one: a box that is too *large* puts the
modelled jaws lower and further out than the real ones.

- The vise jaws: `fixtures::resolve` puts each jaw against the box's side
  faces, with its top at the box bottom plus the grip depth, and derives
  `vise_lowest_side_z` from that.
- The vise base: `environment::vise_support`, at the box bottom less the
  gap.
- Parallels: `fixtures::seat_automatic_vise`, from the box bottom.

Two findings follow.

**F1. The blank is not safe for contact readers.** After a first side faces
the stock, the second side rests on the faced surface. With the blank as the
box, the modelled jaws, base and side limit sit lower than the real ones by
the facing allowance, and wider by whatever the first side cut from the
gripped faces. The linker and the side limit then allow cuts where the real
jaws are. Before #45 the automatic flip avoided this by seating the part on
part faces (`plan/flip_holding.rs`, removed by #45). With every setup an
ordinary setup, nothing does. This is read from the code at `fee83890`, and
the #45 thread confirmed it (section 8).

**F2. Most clearance readers resolve before any stock is cut.** The geometry
stage resolves every setup's targets from the box and stores heights in
them (`top_z`, `full_depth_z`, boundaries). A box written at the setup
boundary would reach the heights resolved in the loop and miss the targets
resolved earlier. Two values for one quantity inside one setup breaks the
order requirement the first version stated.

## 3. Semantics

The **entry stock** of setup `k` is the job stock after every toolpath of
setups before `k` that planned and committed, in program order. Disabled,
unavailable and refused toolpaths leave it untouched, as they leave the job
stock untouched today.

From it come two boxes in the setup's frame:

- The **entry faces**: the extents of the entry stock, as the stock model
  measures them.
- The **entry enclosure**: a box that contains the entry stock.

**Failure model.** The entry stock can be unknown: nothing has been planned
yet (an outline plan), the stock was refused for size, or an earlier
toolpath's stock commit failed. The job stock then holds the last good
state, which has had less removed than the truth, or nothing at all.

**Accuracy.** The built-in stock's extents are exact along a ray for a flat
face square to an axis, which is what a vise grips and seats on. For any
other shape they are within the stock's sampling error of the true extent.

**Concurrency.** One plan runs setups in order on one thread. Nothing here
is shared between plans except through the commit cache, which is keyed by
content.

## 4. Requirements by class

### Correctness

- **C1. Enclosure, for clearance readers.** The box they read contains
  every point of material present when the setup starts.
- **C2. Contact, for contact readers.** The faces they read are the entry
  stock's faces to within the stock's sampling error, and the workholding
  clearances in force are at least that error. Where the faces are not
  known, the fixture model must not be used to permit a cut (section 5,
  "When the entry stock is unknown").
- **C3. One source.** Both boxes come from the job stock, the state the
  linker and the stock commits use. Neither is a second estimate.
- **C4. Order.** Each reader of a setup sees one value for the whole plan
  of that setup. A value is fixed before the first reader that uses it.

C1 is met by the blank and by the entry enclosure. C2 is met only by the
entry faces. The first version treated C1 as the only correctness
requirement; F1 is why C2 is added.

### Availability

- **A1. Always a clearance box.** The blank is always available, so
  clearance readers never wait on the stock.
- **A2. A plan without paths still shows a setup.** An outline plan settles
  no stock. Its later setups show workholding against the blank and say
  that it is not yet placed from the carried stock.

### Operational

- **O1. Tight heights.** Default tops and retracts of a later setup start
  at the carried material instead of the blank. Planners already read the
  real stock and skip levels with nothing to cut, so what this saves is
  retract height and readable defaults, not cutting time.
- **O2. No extra sweeps.** The job stock is already settled before the
  first operation of a later setup plans. Reading the extents at the setup
  boundary moves that settle earlier in the same iteration.

### Safeguards against misuse

- **S1.** One typed value, `EntryStock`, with the two boxes under separate
  names, so a clearance reader cannot take the faces and a contact reader
  cannot take the enclosure by accident.
- **S2.** Tests on a two-setup block: the enclosure contains the committed
  stock; after a first-side facing the second setup's jaw top is the faced
  surface plus the grip depth.

## 5. Proposal

**Clearance readers keep the blank.** `setup["stock"]` stays what the
geometry stage wrote, for every setup: C1 and C4 hold with no change, and
F2 does not arise. O1 is deferred to #175 (section 7).

**Contact readers move to the entry faces**, fixed at the setup boundary.

```rust
/// What a setup starts from, in its own frame.
pub(crate) struct EntryStock {
    /// The faces workholding touches: the stock's measured extents.
    pub(crate) faces: Bounds,
    /// A box that contains the stock, for clearance.
    pub(crate) enclosure: Bounds,
    pub(crate) source: EntrySource,
}

pub(crate) enum EntrySource {
    /// Nothing cut yet, or the carried stock is not known.
    Blank,
    /// The job stock after the setups before this one.
    Carried,
}
```

`JobStock::entry(setup)` produces it. With no committed stock both boxes are
the blank. Otherwise the faces are the committed stock's material extents
clipped to the blank, and the enclosure is the same grown by the sampling
error and clipped to the blank.

Contact readers take the box from one place, `fixtures::held_stock(setup)`,
which reads `setup["incoming_stock"]`. Two writers set that key:

- The geometry stage writes the blank, with source `blank`, before it
  resolves fixtures. An outline plan shows this.
- The planning loop, at the top of the iteration of each setup that has an
  enabled operation, settles the job stock, calls `entry`, and writes the
  faces with their source. This is
  before the table fit, the stickout pass, the vise seating and the
  operations. When the source is `carried` it resolves the setup's fixtures
  again, so the jaws, grip, `vise_lowest_side_z`, base and parallels follow
  the faces. The lazy capture at the first operation is gone.

`fixtures::resolve` stays a function of the setup document and the fixture
configuration. It places authored clamps and keep-outs from `setup["stock"]`
as before, and the vise from `held_stock`. Whether authored items should
follow the carried faces is #176, the fixture owner's call.

The server's setup snapshot carries the source as `stockSource` beside
`stockBounds`.

### The jaws meet the stock inside their grip (#179)

The overall extents give the jaws' height: they stand on the surface the
part rests on. They do not give the jaws' faces. Where a first side cut the
outside narrower over the height the jaws grip, the stock overhangs the
jaws, and jaws placed at the overall width would sit outside the real ones.

So the loop also records `setup["gripped_stock"]`: the entry faces with the
width and length of the stock that stands within the grip depth of the
seat. `JobStock::gripped(setup, faces, depth)` reads it from the job stock
with an extents query clipped to that band (`material_extents_in`, in the
kernel and on `DexelStock`). The depth is the one `fixtures::resolve` will
use, from the same `effective_grip`. The jaws and the parallels read
`fixtures::gripped_stock`. The vise base under the stock and the stock
height keep the overall extents.

The band's extents are read along rays, so a wall left by passes that stop
in a row shows its cusps: the jaws are placed at the proudest point, which
is where a real jaw would touch.

### When the entry stock is unknown

- **Outline plan.** Nothing is cut against the fixture model, so the blank
  is shown and marked as such (A2).
- **A setup with no enabled operation.** The same: nothing is planned
  against its fixtures, so it stays on the blank and marked as such. Fixing
  its entry stock would commit a sweep that nothing else needs (O2). The
  operation cache test for a two-setup preview whose second side cuts
  nothing holds this.
- **A stock commit that fails** (the stock refused for size, an invalid
  sweep). The toolpath that failed is refused and taken out of the program
  (`lib.rs`, the `failed_sweeps` pass), so the job stock without its cut is
  the stock the program leaves.
- **A stock commit that reports contacts.** The toolpath stays, with
  collision errors that block the plan. Later setups are then placed from a
  stock that has had less removed than the program would remove, in a plan
  that cannot be posted.

### What changes for the operator

On a two-sided job the second side's vise is drawn and checked where the
part actually sits after the first side, and the jaw opening shown is the
width that is there. Default heights of the second side are unchanged: they
clear the blank.

## 6. Order of work and the split with #45

The #45 thread owns which setups exist, their frames and origins, fixtures
and their panel. This work owns the stock a setup starts from.

1. Done: `EntryStock` with faces and enclosure, and `JobStock::entry`.
2. Done, on top of #45 slices 1 and 2: the call at the setup boundary,
   `setup["incoming_stock"]` and its source written from it, the lazy
   capture removed, the vise resolved again from the faces, `stockSource`
   in the snapshot. Coupon test on the two-setup flip block
   (`a_second_side_is_held_on_the_stock_the_first_side_left`).
3. Done: jaw faces from the gripped band (#179).
4. Open: authored clamps and keep-outs on a later setup (#176, the #45
   thread); tight default heights (#175).

## 7. Alternatives considered, and what is deferred

- **One box written to `setup["stock"]` at the boundary** (the first
  version). Fails C4 by F2 and cannot meet C1 and C2 with one value by F1.
- **The blank for every reader** (the state after #45 slice 1). Meets C1.
  Fails C2.
- **The part's box for later setups** (the state before #45). A safe
  contact model, since material is never inside the part. Fails C1, which
  was the bug in #119.
- **Resolve each setup's geometry inside the loop**, after its entry stock
  is known, so that targets and heights both read the entry enclosure. This
  is the only way to get O1 without breaking C4. It is a rewrite of
  `normalize_geometry` and belongs with the typed resolved setup of the
  document API (#125). Deferred to #175; the `enclosure` field is there
  for it.
- **Shrink the faces by the sampling error**, so the modelled jaws are never
  outside the real ones. Safe without relying on a clearance, but the jaw
  opening shown for a 50 mm block would be about 49.3 mm at the default
  spacing. Not proposed; C2 instead requires the clearance to cover the
  error. This is a judgment, not a deduction.

## 8. Verified and not verified

Verified by reading the code:

- The operation cache keys hash the whole setup document
  (`operation_cache.rs`, `operation_inputs_key`), so resolved jaws and the
  side limit are part of every key. A changed first side that moves the
  jaws cannot reuse a second-side plan made for other jaws.
  `incoming_stock` is part of the key too, which is right now that the
  drilling planner reads it for the vise base.
- The work origin does not depend on the setup's box.
- Rotary and indexed setups derive their box from `setup["stock"]` in the
  geometry stage. They are clearance readers and keep the blank.

Not verified:

- F1 on a machine. The #45 thread confirmed the reading of the code, and
  the coupon test shows both states: jaws on the blank's far face in an
  outline plan, on the faced surface once paths are planned.
- That `material_extents` is within the sampling error for a tilted cut.
  It is exact along each ray axis; the error is the bound for what lies
  between rays.
