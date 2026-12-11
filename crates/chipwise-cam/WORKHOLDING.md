# Workholding and verification

Use the job's `fixtures` object for clamps and protected regions, and each setup's `vise` for that setup's jaws. The job model also reads saved jobs with the original array of STEP-coordinate fixture boxes.

```json
{
  "items": [
    {"id": "C1", "kind": "clamp", "center": [0, -40], "size": [25, 15], "height": 20},
    {"id": "datum", "kind": "keepout", "corner": "-X-Y", "size": [20, 20], "depth": "all"}
  ]
}
```

Coordinates and dimensions are in millimeters in the active setup's work frame. Boxes accept XY center and size, XY min and max with a Z range, or full XYZ min and max. A height is measured from the top of the stock the setup starts from, which on a later setup is what the earlier setups left. Corner keep-outs are anchored to the part bounding box. A through-depth keep-out covers that stock at its footprint. The optional `appliesTo` field takes `"all"` or a list of operation IDs. A physical obstacle still has to clear every operation that runs with it installed.

A setup marked `fixture: "vise"` uses a default grip of max(6 mm, 15% of its stock height), 150 mm jaws along X, and 15 mm jaw thickness. The setup's own `vise` (`{"gripDepth": 6, "jawWidth": 150, "axis": "X", "jawThickness": 15, "clearance": 1}`) overrides those defaults for that setup only; there is no job-wide vise. Use `gripDepth: 0` to omit the jaw geometry and side-depth limit. Setup choices `clamp` and `none` also omit the vise.

The vise resolves to two jaw prisms outside the stock. Its configuration records
the jaw top and the clearance allowance, which defaults to 1 mm. Setup geometry
and the fixture mesh expose those prisms and the authored boxes.

The legacy planner's avoidance, fixture sweep and stock review were retired
with it. The strategy registry is empty, so the workbench displays the
fixtures and initial stock and reports that toolpaths are unavailable in
the verification view. Future strategies receive the setup's fixture model
for clearance checks.
