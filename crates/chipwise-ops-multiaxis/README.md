# Multiaxis CAM strategies

## Swarf finishing

`swarf::Swarf` generates flank cuts in part coordinates. The tool axis
points from the tip toward the spindle. Distances are in millimetres.

- `SwarfInput::Faces` reads the operation's camcore `Selection`. Supply
  face IDs and a part-frame direction toward the spindle. The next-engine
  adapter accepts face names and resolves them to IDs. Plane, cylinder
  and cone hints define the ruling directions and mesh boundaries define
  the trims. On a freeform mesh, the planner fits straight rulings between
  the lower and upper trim chains it can identify from the supplied
  spindle direction. Provide paired guides where the trims are ambiguous.
- `SwarfInput::Guides` takes lower and upper polylines in the part frame.
  The planner aligns their traversal, then pairs them by normalized arc
  length. It samples both guides, retains polyline corners, and checks
  each ruling against the target surface. Closed guide pairs must each
  repeat their start point.
- `SwarfInput::PairedGuides` keeps the authored sense of each polyline.
  Directed synchronization pairs normalized arc lengths. Manual
  synchronization interpolates between physical anchor pairs, including an
  explicit seam pair on a closed rail. Both use the same contact and motion
  checks.
- Operation selection also supplies containment and avoid zones. Camcore
  checks the cutter motion against these constraints and the complete
  part, fixtures and other configured obstacles.

Create the pattern with `Swarf::new(input, options)` and use it as the
operation's `pattern` with `OpInput::with_selection`. Select `SolverAxes`
for the explicit axes from the flank solver. The operation supplies feeds,
cutter setup, chart for containment and the stock allowance.
Use the standard linker with as-given ordering to preserve the axial
sequence. A caller can use `Swarf::plan` to obtain the linked path,
deviation report and measured camcore plan stats together. When using
the normal camcore pipeline or the gate harness, read `Swarf::report`
from the operation's pattern instance after the pipeline succeeds.

```rust,ignore
let swarf = Swarf::new(
    SwarfInput::Faces { toward_spindle: setup_axis },
    SwarfOptions::default(),
);
let selection = Selection {
    target: Target::Faces(vec![wall_face]),
    ..Selection::default()
};
let job = OpInput {
    pattern: &swarf,
    policy: &chipwise_camcore::axis::SolverAxes,
    ..job
};
let selected = job.with_selection(&selection);
let plan = swarf.plan(&selected.as_input(), &mut env, &linker, &PlanOptions::default())?;
```

### Positioning and refinement

The planner starts with a two-point placement parallel to the ruling,
offset along its outward mid normal. It uses the exposed cutting profile
to set the flank height, radius and axis. A tapered flank gets a matching
axis correction. Bull and ball end mills use the straight cutting side
above the corner or tip. The corner or ball can leave material near the
floor, which the deviation estimate includes. A tool with no exposed
straight flank is refused.

Local refinement searches a bounded tilt neighborhood and balances signed
deviation along the cutting interval of each ruling. The contact crate's
gouge-at-a-pose query assesses the full cutting envelope against the
part. This detects overcut away from the sampled ruling and participates
in accepting refined poses. Camcore checks the resulting exact axes
against the machine and checks the pose and swept motion. Smoothing can
validate the explicit motion but leaves those axes fixed. Use Fail or
Trim for collision handling. A blocked flute, shaft, holder or cutting
chord is reported at the failing position, or trimmed when requested.
Near the planner's penetration limit the local search can prefer a
more outward pose even when this increases the predicted leftover.

### Options and report

| Setting | Default | Effect |
| --- | ---: | --- |
| `near_ruled_tolerance_mm` | 0.05 | Fit limit for the distance of sample rulings from the target mesh |
| `max_segment_mm` | 0.5 | Maximum guide and tool-tip segment length. Round walls can use a finer spacing to bound chord error. |
| `max_fanning_deg_per_mm` | 90 | Refuse moves above this axis turn per guide distance |
| `max_tilt_deg` | 3 | Limit on local tilt from the starting flank axis. Zero keeps the two-point pose. |
| `axial_step_mm` | none | Cut in axial increments when the wall is taller than the usable flute. The deepest cut is generated last. |
| `floor_offset_mm` | 0 | Keep the tip this far above the lower trim, measured along each ruling |
| `direction` | climb | Traverse in climb or conventional direction for a clockwise spindle |
| `OpInput::allowance` | caller supplied | Nonnegative normal stock-to-leave. Use the same allowance when registering the part in the clearance scene. |

Each generated pass reports the worst predicted overcut and undercut
relative to stock-to-leave, together with their part-frame locations,
for both the two-point and refined poses. This is a sampled pose estimate
before containment and clearance trimming. The canonical path is checked
separately, and posted stock replay can show leftover at unsampled
locations, including trims and transitions. Twist and taper can leave
stock above the finishing tolerance even on a part that fits straight
rulings within the input tolerance.

The mesh fit expects a single strip with corresponding upper and lower
trims per selected face. A severe twist, crossed pairing, extra openings,
non-ruled surface, or unusable direction can require separate selections
or paired guides. The operation can also fail when a machine cannot
reach the exact axes or no safe entry or exit can be found.
