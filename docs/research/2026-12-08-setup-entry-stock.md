# A setup's entry stock (#119)

8 December 2026. Design for issue #119. Code references are against
`claude/project-thread-nvm4up` at `625a513f` (the #45 slice that removes the
automatic flip), because that branch rewrites the files this touches and
lands first. Section 7 lists what I have not verified.

Every setup document carries a stock box. Heights, the table fit and the
vise read it. For the first setup it is the blank. For a later setup it was
the part's bounding box; after #45 slice 1 it is the blank again. Neither is
the stock that setup actually starts from.

## 1. What exists today

| Piece | Where | Notes |
| --- | --- | --- |
| The box | `setup["stock"]`, written by `plan::Frame::new` in the geometry stage | Before any toolpath is planned. The blank for every setup after #45 slice 1. |
| Readers | `HeightFrame::from_setup` (stock top and bottom), `environment::work_envelope` and `machine_fit_blocker` (table fit), `fixtures::resolve` (vise grip, keep-outs), `environment::vise_support`, `fixtures::seat_automatic_vise`, `fixtures::plan_blockers` | All read the JSON key. |
| The real stock | `engine::stock::JobStock`: one part-frame dexel state for the job, advanced in setup order and then operation order | Settled lazily, when an operation is about to plan. |
| What is recorded | `setup["incoming_stock"]`: the carried extents, captured at the first operation that plans in a later setup (`lib.rs`, `capture_entry_stock`) | Written after that setup's operations are planned. Only workholding assessment reads it. |

So the carried extents are already computed. They arrive too late to be the
box that heights and fixtures use, and under a different key.

## 2. Semantics

The **entry stock** of setup `k` is the job stock after every toolpath of
setups before `k` that planned and committed, in program order. Disabled,
unavailable and refused toolpaths leave it untouched, as they leave the job
stock untouched today.

The **entry box** is an axis-aligned box in setup `k`'s frame around the
entry stock.

**Failure model.** The entry stock can be unknown: nothing has been planned
yet (an outline plan), the stock was refused for size, or an earlier
toolpath's stock commit failed. The job stock then holds the last good
state, which has had less removed than the truth, or nothing at all. The
blank is always available.

**Concurrency.** One plan runs setups in order on one thread. Nothing here
is shared between plans except through the commit cache, which is keyed by
content.

## 3. Requirements by class

### Correctness

- **C1. Enclosure.** The entry box contains every point of material present
  when the setup starts. Retract and clearance heights are measured from its
  top, and the table fit from its extent, so a box that is too small is
  unsafe. The part's bounding box broke this whenever an earlier setup left
  material outside the part's box, which is the normal case for the stock
  under the part on the second side.
- **C2. One source.** The box is derived from the job stock, the same state
  the linker and the stock commits use. It is not a second estimate.
- **C3. Order.** A setup's box is fixed before anything in that setup that
  reads it is resolved: heights, the table fit, the vise, keep-outs. A later
  read gets the same value.

C1 is met by the blank, by the carried extents, and by anything between. The
choice among them is not a correctness question.

### Availability

- **A1. Always a box.** When the entry stock is unknown the box is the
  blank. Planning never waits on it and never fails for lack of it.

### Operational

- **O1. Tightness.** The carried extents, not the blank: default tops start
  at the material, the vise grips the width that is there, and the table
  fit judges what will be mounted. This is what #119 asks for.
- **O2. No extra sweeps.** The job stock is already settled before the first
  operation of a later setup plans. Reading the extents at the setup
  boundary moves that settle earlier in the same iteration; it does not add
  one.

### Safeguards against misuse

- **S1.** A test that a later setup's box encloses the committed stock, and
  one that it is tighter than the blank after a first-side facing.
- **S2.** One typed value and one function that produces it, so a reader
  cannot take the box from somewhere else.

## 4. Proposal

One value per setup, made at the setup boundary:

```rust
/// What a setup starts from, in its own frame.
pub(crate) struct EntryStock {
    pub(crate) bounds: Bounds,
    pub(crate) source: EntrySource,
}

pub(crate) enum EntrySource {
    /// Nothing cut yet, or the carried stock is not known.
    Blank,
    /// The job stock after the setups before this one.
    Carried,
}
```

`JobStock::entry(setup, blank)` produces it:

1. For the first setup, or when no committed stock exists: the blank's box
   in the setup frame, `Blank`.
2. Otherwise the committed stock's material extents, grown by the stock's
   sampling error, clipped to the blank, moved into the setup frame:
   `Carried`. Material never leaves the blank, so the clip cannot break C1.
   The growth covers material between rays.

The planning loop calls it once at the top of each setup's iteration, after
settling the job stock, and before the table fit, the stickout pass, the
vise seating and the operations. It writes the box to `setup["stock"]` and
to `setup["incoming_stock"]`, with the source beside it, and the existing
readers keep reading `setup["stock"]`. The lazy capture at the first
operation goes.

The one reader that runs before the loop is `fixtures::resolve`, in
`normalize_geometry`. Its stock-dependent part (vise grip depth, keep-out
placement) has to run again for a later setup once its box is known. Which
of us moves it is the open question with the #45 thread (section 6).

### What a plan without paths shows

An outline plan settles no stock, so every later setup has the blank's box
and says so (`Blank`). Its heights are the blank's until paths are planned.
That is today's behaviour after #45 slice 1, and it is safe by C1.

### What changes for the operator

On a two-sided job, the second side's default top and retract follow the
stock the first side left. After facing 2 mm off the first side and cutting
the outside, the second setup no longer starts 2 mm of air above nothing and
no longer treats the cut-away margin as stock to clear.

## 5. Alternatives considered

- **Keep the blank for every setup** (the stopgap). Meets C1 and A1. Costs
  air moves and a wrong grip width on every later setup.
- **The part's box plus the stock options of later setups.** A second
  estimate of the carried stock. It breaks C2, and it was the bug.
- **Resolve everything per setup inside the loop**, with no geometry stage
  for later setups. The cleanest order, and where a typed resolved setup
  (frame, entry stock, fixtures, work offset) would live. It is a rewrite of
  `normalize_geometry` and belongs with the document API (#125). The
  proposal above is the part of it that #119 needs and does not prevent it.
- **Carry a tighter shape than a box** (a height field for the top). Heights
  could then follow a stepped carried top. Nothing reads more than a box
  today; the entry stock itself is available to any planner through the
  stock view.

## 6. Order of work and the split with #45

The #45 thread owns which setups exist, their frames and origins, fixtures
and their panel. This work owns the stock a setup starts from.

1. After #45 slice 1 lands: `EntryStock`, `JobStock::entry`, the call at the
   setup boundary, `setup["stock"]` written from it, the lazy capture
   removed. Tests on a two-setup block coupon.
2. The stock-dependent part of fixture resolution re-run at the boundary,
   by whichever thread we agree.
3. Follow-up, not this issue: readers take `&EntryStock` instead of the JSON
   key, as part of the typed setup in #125.

## 7. Not verified

- That nothing between `normalize_geometry` and the loop reads a later
  setup's box and keeps the answer. `fixtures::plan_blockers` runs after the
  loop and would see the final box; `machine_fit_blocker` runs in the loop.
- That `material_extents` grown by the sampling error encloses the model's
  material for a tilted cut. It is exact along each ray axis; the growth is
  the bound for what lies between rays.
- The operation cache keys include what an operation reads from its setup.
  If a key leaves out the stock box, a changed first side could reuse a
  second-side plan made for another box. To be checked before step 1 lands.
- Rotary and indexed setups build their own setup documents
  (`index_frame_templates`). Whether they should take the entry box is to be
  checked with the rotary owner.
