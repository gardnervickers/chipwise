# Stock in a tilted setup (#199)

Status: findings and a proposed order of work. Written 2026-12-08 by the M2
stock-layer thread. The measurement in section 1 changed what this issue
should do first, so read that before the proposal.

Issue #199 says: since #195 a setup may be tilted to the model; the planner
holds the blank as the box round it in the setup's frame; that is correct
but cuts air and lifts higher than needed; carry oriented boxes so stock
reads are exact.

## 1. What a tilted setup does today

Measured on `cam/fixtures/coupons/blind-hole.step` (a 40 x 30 x 12 plate)
with the blank grown 1 mm on every side, one setup tilted 30 degrees about
X, no workholding, the production registry. The harness is the ignored test
`explore_a_tilted_setup` in `crates/chipwise-cam/tests/tilted_setup.rs`;
"in air" is cutting length with no blank within 3 mm of the tool axis over
the lowest 6 mm of the tool, a rough measure.

| Operation | Result at main `2bba422c` |
| --- | --- |
| Suggested facing, default face mill `fm25` | Refused: "Could not commit stock ... A tool shoulder may touch stock" |
| The same facing with endmill `em8` | Planned: 154 mm of cutting, 22 mm (14%) in air; highest tip 7.0 mm above the blank's top along the setup's Z |
| Suggested roughing (Adaptive Wavefront) | Refused: "roughs along the part's X, Y or Z only for now" |
| `setup["part_bounds"]` Z range | -16.4 to -11.8 mm; the part really spans -26.8 to -1.4 |

Four findings.

**F1. The part's box is wrong in a tilted setup. This is a correctness
bug, not a loose bound.** `fixtures::transform_bounds` transforms two
opposite corners of the model box, with the comment "STEP setup frames only
permute and reverse axes". That stopped being true with #195. On this
coupon the setup's part top is reported 10.4 mm below the real one. Heights,
the facing level and hole depths read `part_bounds`. The same function
places authored fixture boxes. Fixed on this branch by transforming all
eight corners (bit-identical for a frame that permutes axes).

**F2. The default face mill cannot commit in a tilted setup.** The stock
commit must show that a tool shoulder never touches stock
(`chipwise-stockview/src/commit.rs`, `shoulder_bounds`). It asks the stock
about a model-aligned box round the swept shoulder disc. Round a disc
tilted 30 degrees that box reaches 6 mm below the disc for a 25 mm cutter,
into stock the disc never meets, so the commit is refused. The stock kernel
answers "is this region empty" only for model-aligned boxes and cylinders
and for flat cutters along X, Y or Z (`cutter_contact.rs` returns
unresolved for any other axis).

**F3. Roughing does not plan in a tilted setup at all.** Adaptive
Wavefront refuses any tool axis other than the part's X, Y or Z. That is
the adaptive owner's.

**F4. Where a tilted operation does plan, the box round the blank costs
little.** Facing already reads the real stock's section above its level
(#139), so it cut 14% air by the rough measure and did not sweep the whole of
the box's rectangle. Lift heights follow the box's top, and the
top of the box round a box is the blank's true highest point along the
setup's Z (section 2).

So the issue's premise does not hold as written. A tilted setup is not
"correct but wasteful": of its two suggested operations one is refused, the
other is refused with the default tool, and its part box was wrong. Making
tilted setups plan comes before making them tight.

### After steps 1 and 2 of section 4

With the part box fixed and the shoulder test able to prove a tilted
shoulder clear, the suggested facing plans with its default face mill
`fm25`. Test `a_tilted_setup_faces_its_stock_with_the_default_tool` holds
it: every sampled point of the blank more than 0.3 mm above the part's top
along the setup's Z is gone, none more than 0.3 mm below it is, 137 mm of
cutting with 10 mm (7%) in air by a finer measure (rings of points over the
cutter's disc), and the highest tip is 6.9 mm above the blank's top.
Roughing is still refused (#202).

### A feature square to the tilted setup

`cam/fixtures/coupons/angled-hole.step` is the same plate with its upper
edge cut off by a flat face leaning 30 degrees, and a 4 mm hole square to
that face through to the underside. In the same tilted setup the planner
suggests facing, roughing, a spot drill and the hole. Measured with the
ignored test `explore_the_angled_hole_coupon`, after steps 1 and 2:

**F5. The part's top was the corner of a box the part does not fill.** The
geometry stage and `fixtures::resolve` took the part's extent in the setup
as the box round its model box. The angled face is 4 mm below that box's
corner along the setup's Z, so facing was aimed 4 mm above the part, left
that much on the face and was reported as planned. Fixed on this branch:
in a tilted frame the part's extent comes from its own vertices
(`plan::part_extent`), as an indexed operation already takes it. A setup
square to the model keeps the turned model box, bit for bit. With the real
top, 5.4 mm of stock stands over the face: more than the face mill cuts in
one level, so its facing is now refused with "rough the stock first", which
is true, and roughing waits on #202. With an endmill the facing plans and
leaves the face bare (`a_tilted_setup_takes_its_part_top_from_the_part_itself`).

**F6. A through hole runs to the lowest corner of the box round the
blank.** This is the "bottom over a spot" row of section 2, now measured.
The hole leaves the blank 12.3 mm below the angled face along its own
axis. Its depth is taken to `setup["stock"]["min"][2]`, the blank's lowest
point along the setup's Z, 22.8 mm below the face. The suggested hole
operation is refused: "The remaining stock needs more axial cutting reach
than this tool provides". The same looseness applies to a hole off the
centre line of round stock in a square setup. See section 4, step 6.

## 2. What the box round the blank is, and who reads what

`setup["stock"]` is the smallest box square to the setup that contains the
blank. For a box blank its six faces touch the blank, so its top and bottom
are the blank's exact extremes along the setup's Z. What is loose is the
outline: the rectangle is larger than the blank's silhouette, and the top
over one spot can be far below the top overall. The same is true of round
stock in a square setup, so this is not only about tilt.

Readers of `setup["stock"]` in `chipwise-cam/src` at `2bba422c`, by what
they take from it (product code only):

| Takes | Readers | Loose in a tilted setup? |
| --- | --- | --- |
| Top Z only | heights (`spec/heights.rs`, `job.rs`), roughing `top_z` (`operation_targets/roughing.rs`, `engine/indexed.rs`), slot top, holes clearance, trace, wall safe distance, slot planner | Exact overall. Loose over a spot: a level started at the overall top where only an edge stands that high. |
| Bottom Z only | through depths (`holes.rs`, `job.rs`, `roughing/bores.rs`), `full_depth_z` | Exact overall. Loose over a spot: a through hole runs to the lowest corner, not to where its own axis leaves the blank. |
| Outline (X and Y) | facing entry distance and keep-outs (`facing.rs`), open sides of a roughing region (`roughing.rs`), picked area clip (`area_chains.rs`), `engine/heights.rs` | Loose: the rectangle, not the silhouette. |
| The whole box | table fit (`environment.rs`), fixture resolution (`fixtures.rs`), index frames (`engine/indexed.rs`) | A container; loose. |
| The faces, for contact | vise jaws, base and parallels, through `incoming_stock` and `gripped_stock` (#119, #179) | Not a matter of loose or tight. See C3. |

## 3. Requirements by class

Semantics and assumptions: one job stock in the model frame, advanced in
setup order then operation order (#119). A setup frame is any right-handed
frame (#195). "Container" means no material lies outside it.

### Correctness

- **C1. A box said to contain the part or a fixture contains it, in any
  setup frame.** Broken at `2bba422c` (F1). Fixed here.
- **C2. A clearance reader gets a container.** The box round the blank is
  one. Holds today. Any tighter answer must still be a container: a stock
  top read by sampling heights is not one, because a tilted face can stand
  higher between samples.
- **C3. A contact reader gets the faces the workholding really touches.**
  In a tilted setup the box's sides are not faces of the stock. A vise
  placed against them is modelled further out and lower than any real jaw
  on that stock could be, which is the unsafe direction (#119, F1 there).
  Not verified by a test here; read from `fixtures::resolve`. The minimal
  correct behaviour is to refuse or warn for automatic vise jaws on a
  setup whose stock faces are not square to it. Modelling a tilting
  fixture is a stronger guarantee with its own cost and is not proposed.

### Availability

- **A1. A tool with a shoulder commits in a tilted setup** (F2).
- **A2. Roughing plans in a tilted setup** (F3). Adaptive owner.

### Operational

- **O1. Less air and lower lifts.** Measured at 14% for facing. Not
  measurable for roughing or holes until A1 and A2 hold.

### Safeguards against misuse

- **S1. A tilted coupon in the suite**, so a frame assumption like F1's
  fails a test. There was none that planned a toolpath in a tilted setup.

## 4. Proposed order

1. **The part box (C1).** Done on this branch, with a test of the box
   against its closed form.
2. **An oriented empty-region test in the stock kernel, and the shoulder
   test on it (A1).** Done on this branch. `chipwise-dexel` gains
   `PlanningStock::excludes_oriented_box`: "this oriented box holds no
   material", decided on the native rays clipped to the box. A point's
   material is voted by the rays at the centre of its cell, up to half a
   cell diagonal away, so each ray is tested over the box grown by that
   much; the proof is conservative by that distance and never unsound (a
   fixed-seed test checks that no point of a box proved empty holds stock).
   The shoulder test tries the model-aligned box first, as before, and then
   the thin box square to the tool, so nothing changes for a square setup.
   It is the built-in model's own commit; nothing is asked of other models.
3. **An issue for Wavefront in a tilted setup (A2)**, for the adaptive
   owner. Not mine to build.
4. **C3**: decide refuse or warn, with the setup-foundations thread, which
   owns `fixtures.rs` and the workholding model.
5. **Measure again, then decide about tight reads (O1).** Only when tilted
   operations plan can the loose readers of section 2 be measured. If
   through depths or start levels then cost real time, the stock answer
   that replaces them is "the extremes of the material along a direction
   inside a prism over a region", which is exact for a box blank in closed
   form and a container for cut stock from its rays. It is deliberately not
   designed further here: there is no measurement yet that says which
   reader needs it.

6. **Through depth from the blank along the hole's own axis (F6).** Not
   built; proposed. The far end of a hole is where its axis leaves the
   blank, plus the breakthrough. The blank is convex (a box or a round
   bar), so the distance from a point to where a line leaves it is a
   concave function of the point, and for a hole of radius r about a centre
   c it is at most the distance at c plus r times the tangent of the angle
   between the axis and the face it leaves through. That is closed form on
   `StockBlank`, exact for a box, and a container for whatever stock is
   left, because cut stock lies inside the blank. It replaces
   `setup["stock"]["min"][2]` in `engine/holes.rs`, `job.rs` and
   `operation_targets/roughing/bores.rs`, taking the deepest of a group's
   holes where a group shares one depth. For a box blank square to the
   setup it is the same number as today. For round stock in a square setup
   it is shallower than today wherever a hole is off the bar's centre line,
   which moves those depths. Those files are not the stock layer's, so this
   waits for the coordinator's word.

The issue's own proposal, carrying the blank as an oriented box in the
plan, is not in this order. The planners that matter already read the real
stock through the stock view (facing does; roughing will when it plans), so
a second, oriented copy of the blank in the plan would be one more private
description of stock, which #75 and #142 removed. This is a judgment, and
step 5 is where it gets tested.

## 5. Answers for Wavefront on a tilted axis (#202)

The adaptive owner asked two things before starting #202.

**Can an operation's stock be modelled in the setup's frame, so the tool
axis is a ray direction and floors read exactly? Or should tilted reads be
conservative by `sampling_error()`?**

Neither a second model nor permanent conservatism is needed. Three options:

- *A second dexel grid in the setup's frame.* Floors along the tool axis
  would read exactly. But the job stock serves every setup and the replay,
  so cuts would have to reach both grids, and going between them resamples
  the stock along oblique lines, which loses up to the sampling error each
  way and cannot be both a container (for clearance) and exact (for rest).
  It is a second description of the stock, which #75 removed. Rejected.
- *Conservative reads today.* `section_above_in` already takes a tilted
  frame. Off the model's ray directions it samples the reconstructed stock
  along oblique lines, and its contract says so: read `sampling_error()`
  above the depth. Correct now, with no kernel work. The cost is the one
  named in the question: stock thinner than the sampling error above a
  level is not seen, so a level is taken as finished when up to that much
  is left, or re-cut if the planner reads at the level itself. For
  roughing, whose allowances are several times the sampling error, this is
  an operational cost only.
- *An exact read on the native rays, behind the same call.* Every native
  ray's ends are exact crossings of that ray with the swept tool, in any
  orientation. A floor cut to a tilted plane therefore leaves no uncut ray
  interval above the plane, and a skin left above it leaves one on every
  ray that pierces it. Reading "what stands above this plane" from the rays
  themselves, as the kernel already does for a plane square to a ray
  family, would be exact for a tilted plane too, at a resolution in the
  plane of about one ray pitch. This is a kernel addition in my layer. It
  is not built and not verified: I believe it from how `cartesian_height`
  treats the axial rays.

Recommendation: plan #202 against `section_above_in` with the tilted frame
and the documented `sampling_error()` lift. If the re-cut or the unseen
skin then shows in a measurement, I make the read exact inside the stock
layer and the caller drops the lift. No API changes either way.

**Is `swept_stock_probe` sound for a tilted assembly?**

Yes, and it is weaker there. Its exact path runs only when the tool axis is
within 1e-9 of a part axis (`part_axis` in `clearance/probe_sweep.rs`). Any
other fixed or changing axis goes to `swept_stock_clear`, which bounds the
swept bands with model-aligned boxes and asks the stock to prove each one
empty. It answers `Clear` only as a proof and `Unknown` otherwise; it never
answers `Material` for a tilted axis. So a tilted link is never passed
through stock. What is lost is availability: beside a wall or over a floor
the tool just cut, the boxes cannot be proved empty, so the answer is
`Unknown` where a square setup gets `Clear`, and the link lifts. I read the
entry points and the dispatch for this, not the subdivision proof in
`sweep.rs`, which predates this work and already serves changing axes.

The same kernel generalisation would lift that: a flat cutter sweep along
any fixed axis tested against the native rays (the test in
`cutter_contact.rs` returns unresolved off the part axes today). It comes
after the oriented empty-box test of step 2, which is its simpler,
conservative form.

## 6. Not verified

- C3 is read from code, not shown by a test.
- That facing's 14% is typical. One coupon, one angle, one rough measure
  (the test radius is 3 mm, the tool's is 4).
- Whether any reader of `part_bounds` gouged because of F1 before this fix.
  On this coupon the facing was refused by the shoulder rule first.
- Slot, trace and contour operations in a tilted setup: none is suggested
  on either coupon, and none was added by hand for this note.
- Linking against cut stock in a tilted setup. On both coupons the facing
  is the first operation, which reads the exact blank. No tilted operation
  has yet been linked against dexel stock, so whether tilted links lift
  needlessly there is unmeasured.
