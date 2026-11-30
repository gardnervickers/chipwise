# Workholding and verification

Use the job's `fixtures` object to configure vise jaws, clamps, and protected regions. The planner also reads saved jobs with the original array of STEP-coordinate fixture boxes.

```json
{
  "vise": {"gripDepth": 6, "jawWidth": 150, "axis": "X", "jawThickness": 15, "clearance": 1},
  "items": [
    {"id": "C1", "kind": "clamp", "center": [0, -40], "size": [25, 15], "height": 20},
    {"id": "datum", "kind": "keepout", "corner": "-X-Y", "size": [20, 20], "depth": "all"}
  ]
}
```

Coordinates and dimensions are in millimeters in the active setup's work frame. Boxes accept XY center and size, XY min and max with a Z range, or full XYZ min and max. A height is measured from stock top. Corner keep-outs are anchored to the part bounding box. A through-depth keep-out covers the surrounding stock at that footprint. The optional `appliesTo` field takes `"all"` or a list of operation IDs. A physical obstacle still has to clear every operation that runs with it installed.

A setup marked `fixture: "vise"` uses a default grip of max(6 mm, 15% of its stock height), 150 mm jaws along X, and 15 mm jaw thickness. Authored dimensions override those defaults. Use `gripDepth: 0` to plan without jaw geometry or the side-depth limit. Setup choices `clamp` and `none` also omit the vise. A legacy job-wide vise applies when a setup has no fixture selection.

Camlib restricts cutter motion below each applicable box's top. Facing and roughing widen the planning footprint to account for the shank or holder when it can reach the fixture at the operation's floor. Protected hole footprints are deferred individually, with a note and a `skippedFeatures` record in the operation outcome. A hole group runs its remaining centers, and a thread waits when its pilot is deferred. The solid fixture sweep checks the flute, neck, shank, and holder against the finite boxes. The automatic clearance and retract allowance is 5 mm above the tallest fixture. The vise uses two jaw prisms outside the stock. Side cutting stops at the jaw top plus the job’s `clearance` in millimetres, which defaults to 1 mm. A 0.03 mm minimum clears the closed jaw surface and accounts for post tolerance. An operation may use a shallower Floor Z. Drills and bores inside the blank remain subject to the solid fixture sweep. The effective fields and their sources are in `operations[].calculated.fixtureParams`.

Each setup simulates material removal, checks rapid and noncutting tool contact against evolving stock, and compares the remaining stock with the finished mesh for gouges and leftover material. Noncutting contact with the part is covered where the simulated stock encloses the finished part. A 180° flip puts previously removed pockets underneath the stock. Each setup checks tool contact from its configured envelope because a single upper height per XY cell cannot represent those voids. Final comparison credits an opposing setup for fully cleared margin cells when every overlapping stock cell proves the cut through the corresponding excess interval. It reports the remaining stock in regions and retains the raw per-setup cell measurements for diagnostics.

The engine interprets the exact posted LinuxCNC text and compares its decoded motion with `chipwise.planned-motions/1`. This uses nominal work coordinates and the declared post-change tool pose. Actual control moves during M6, calibrated tool lengths and offsets, and machine geometry require machine data. The result is included in simulation as `postedVerification`. Fixture and stock sweeps run on the planned path. The independent readback checks that posting preserves that path to the configured tolerance. Verification notes can be accepted by stable ID and saved in the job. A facing gouge offers a corrected floor when there is stock to face. For other attributed contacts, the problem can defer the affected operation and replan. Errors block export, including an unavailable or incomplete part comparison for a setup with motions. A refused operation's attempted moves have no posted line because the engine rolls back its stock changes and keeps the completed operations available for review.
