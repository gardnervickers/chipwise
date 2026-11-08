# Chipwise calculator: current behavior and a proposed direction

Historical discussion draft, November 7, 2026. Inspected source: `78b5bd0`.
The implementation following this discussion is documented in
[cutting-profiles.md](cutting-profiles.md); this draft retains the earlier
behavior and design reasoning.

## The calculator today, in plain language

> Give Chipwise the cutter, material, machine and a description of the cut. It
> tries combinations of spindle speed, feed, depth and width, estimates their
> loads, and rejects combinations outside the configured limits. It generally
> favors removing material quickly, with additional rules that favor deeper
> contour/adaptive cuts or shorter travel for supported facing paths. The user
> controls the bounds and how much of the configured load budget it can use.
> Its answer is conditional on the supplied data and model assumptions.

The current flow is:

1. **Choose a model and starting data.** Fusion strategy and cutter type select
   a calculation profile. Material/tool tables, machine configuration, saved
   tool data and user overrides supply starting ranges and limits. Some inputs
   are manufacturer data, some are generic estimates, and some are declarations.
2. **Estimate a steady cut.** For a candidate, calculate RPM, feed, chip
   thickness, removal rate, power, torque, forces and tool bending. Apply
   supported geometry/feed corrections, such as internal circular interpolation.
3. **Check the active limits.** These include machine RPM/feed/power/torque,
   depth versus tool geometry, requested ranges, and applicable force, bending
   or other constraints. Which constraints apply depends on the model/profile.
   Some issues produce warnings instead of rejecting the candidate.
4. **Rank the candidates.** The core objective is material-removal rate. The
   Fusion policy adds different preferences for particular operation families.
5. **Translate the answer into native controls.** The adapter distinguishes
   modeled quantities from Fusion commands: peak adaptive engagement versus
   nominal optimal load, for example, and peripheral versus tool-center feed.

### What it prioritizes now

| Situation | Present selection policy |
| --- | --- |
| General modeled cut | Maximize removal rate among candidates passing active constraints. |
| Supported contour | Try maximum permitted stepdown first; use bounded shallower trials if necessary. Incoming finish stock is declared, not generally measured. |
| Supported adaptive cut | Prefer maximum permitted stepdown. In the default deeper-cut policy, nominal engagement and deviation can be reduced together. Preserve-engagement is available. |
| Supported rectangular face | Compare bounded alternatives using estimated raster travel time. Other facing contexts retain the general policy. |
| Boring, drilling, tapping and thread milling | Use their separate models and parameter semantics; a bore's helix pitch is not an ordinary milling stepdown. |
| Geometry without a supported load model | Tune existing operation data within machine bounds, with explicit limits on what this establishes. |

This is not yet a unified choice between cycle time, dimensional accuracy,
surface quality and tool life. In particular, a preference for deeper cuts can
win without a full-path time comparison.

### How the user influences it now

- **Intensity** changes several quantities together. For modeled milling it
  generally increases the available chipload range, scales the configured
  power/torque budget from 50% to 100%, and scales the deflection allowance from
  0.75 to 1.25 times its profile value. Facing and drilling have special chipload
  handling. Source-data tuning instead scales existing feeds. Thus 50% intensity
  does not mean 50% physical load, and does not have one meaning across all modes.
- **Cutting mode** selects a profile such as roughing, finishing or HSM where
  supported. It is not a continuous quality-versus-time weighting control.
- **Minimum/maximum stepdown, maximum engagement or finish allowance** constrain
  the search. A finish allowance describes stock the calculation assumes will
  be cut; editing it does not remove that stock from the actual workpiece.
- **Adaptive engagement policy** chooses deeper-cut optimization or preservation
  of existing radial controls.
- **Tool/material data, facing insert limits, speed/RPM bounds, chip thinning,
  and plunge override** influence particular calculations or feed conversions.

There is already useful context extraction, but not a general model of the
remaining stock and tool contact throughout every path. Finishing clear-entry
and incoming-stock policies still include explicit assumptions. Ramp selection
does not establish bottom-edge cutting capacity. The model does not establish
chatter stability, actual workholding rigidity or physical machining acceptance.

The Face2 example exposed the boundary: the search found a shorter path within
the supplied 2 mm axial limit and chipload range. Those limits remained
user-assumed. A generated-path timing check did not strengthen their physical
basis. Better optimization and better evidence about the cut are separate work.

## Revised direction: profiles plus a load control

This revision reflects the discussion after the initial draft:

- Use Fusion strategy/tool context to suggest a profile, and let the user change it.
- Base the calculation on the selected profile's visible assumptions and ranges.
- Keep optimization of spindle speed, feed, stepdown and stepover together.
- Provide a separate load control for a gentler cut within that profile.
- Keep stock reconstruction and detailed toolpath-engagement inference outside this design.

### Product pitch

> Choose the kind of cut and how gently you want to run it. Chipwise suggests a
> profile from the Fusion operation, then finds a productive combination of
> speed, feed, stepdown and stepover within that profile and the configured tool
> and machine limits. You can change the profile, adjust the load, or override
> the bounds. The profile's assumptions stay visible.

### Two primary user controls

**Profile** describes the intended kind of cut and supplies the search envelope:
applicable cutting-speed/chipload data, axial/radial bounds, and explicit
preferences for depth versus width. It can also carry an appropriate finish or
modeled-deflection requirement. It does not attest that the actual remaining
stock matches its assumptions.

**Cut load: Gentle → Normal** adjusts the permitted modeled load within that
profile. Normal uses the profile's normal budget. Gentler settings reduce that
budget and run the optimization again. Exact labels, range and default remain
open; no numeric fractions are adopted by this document.

The load control should primarily express lower cutting-force demand, with
applicable power/torque and bending constraints retained. It must not silently
relax required finish limits, tool geometry limits, or machine ceilings. A
higher load setting remains inside those limits.

The optimizer can make a gentler cut by reducing depth, width, feed, or a
combination, while keeping the profile's applicable chipload and cutting-speed
bounds. A gentler recommendation can retain similar RPM/feed while removing
less material per pass. Multiplying the final feed by a percentage would not
provide this behavior. If no candidate fits the reduced budget and preserved
bounds, report that conflict instead of silently crossing the bounds.

This control expresses a requested margin. It does not measure fixture
stiffness or establish workholding capacity.

### Suggested starting profiles

| Fusion strategy | Initial suggestion | User correction |
| --- | --- | --- |
| Adaptive clearing | Roughing | A lighter or otherwise appropriate cutting profile. |
| Contour | Finishing | Profiling/slotting when that better describes the cut. |
| Face | Facing | An appropriate facing profile and applicable insert limits. |
| Parallel/scallop | Surface finishing | An appropriate supported surface/cutter profile. |
| Bore, drill, chamfer | Corresponding process profile | Another compatible profile or explicit values. |

These are defaults, not automatic physical classifications. Profile selection
should remain small and practical; named rough/finish presets are useful when
they change a meaningful cutting assumption, bound or objective.

### Optimization stays in the core workflow

The user does not need to prescribe depth and width for every calculation. The
selected profile supplies their permitted ranges and preferences; the solver
chooses an operating point along with RPM and feed. User-entered minimums,
maximums or fixed values override the appropriate defaults explicitly.

Examples of profile policy, without committing to numeric presets:

- **Adaptive roughing:** allow narrower radial cuts and deeper axial cuts, with
  the profile's productive-cut objective inside the load budget.
- **Finishing:** use the selected light-cut assumptions and finish constraints,
  with an explicit depth/width preference appropriate to the process.
- **Full slotting:** fix radial engagement to cutter width and optimize the
  remaining variables. Narrower engagement would describe a different cut.
- **Facing:** search within applicable insert axial/chipload limits and the
  selected facing profile's depth/width policy.

For a supported operation, an applied optimized depth or stepover must map to a
native control that actually produces the intended change. A single finishing
contour may have no radial-pass control: in that case its declared engagement
is a load assumption and the remaining variables are optimized. The UI should
make that distinction clear. This is a control/applicability rule, not a request
to infer stock. A calculated width must never be presented as an achieved cut
width solely because it was changed in the calculator.

### Explicit priority order

1. Resolve the selected profile, applicable model, declared assumptions and
   permitted variables.
2. Intersect profile bounds with required process, tool and machine limits.
3. Apply the chosen load budget without weakening those limits.
4. Optimize RPM, feed, depth and width within that envelope, using the profile's
   explicit objective and depth/width preferences.
5. Explain the selected point, limiting constraint and consequential assumptions.

Material-removal rate and full-operation cycle time are different objectives.
This design must identify which it uses; a productive modeled cut is not a
promise of the shortest Fusion toolpath. The separate facing travel estimator
and existing depth-first special cases should be reviewed against this shared
profile policy rather than becoming additional implicit rules.

### Requirements and practical improvements

- **Correctness, conditional on the declared inputs:** applicable models,
  consistent units/feed references, respected limits, and honest mapping from
  selected variables to native controls. Apply must use the analyzed current
  state; this assumes serialized writes and detection of intervening relevant
  CAM edits. Profile assumptions remain assumptions, not measured stock facts.
- **Availability:** a compatible source-data/manual mode can retain usefulness
  where no supported profile model exists, with its narrower scope stated.
- **Operational improvements:** caching, persistent selections, and profile
  defaults improve responsiveness and reduce repeated setup.
- **Safeguards against misuse:** visible assumptions and allowed-change controls
  reduce accidental use of a light-cut profile for a different physical cut.
  The load control does not certify workholding or waive physical limits.

### Existing machinery and next design decisions

The Rust core already includes normal/gentle/very-gentle workholding modes that
re-optimize under reduced modeled force and applicable deflection budgets while
preserving chipload/speed floors. That is relevant existing machinery to assess,
not proof that its current constants, scope or baseline objective are the right
implementation of the proposed single load control. The current Fusion
Intensity semantics described above remain unchanged.

Before implementation, define a small profile table: model applicability,
cutting-data source, depth/width search bounds, objective/preferences, and the
meaning of the normal load budget. Then define how the load control changes that
budget consistently. Validate representative profile choices and gentler
settings, including fixed/full-slot width and operations without a writable
radial-pass control. Retain joint depth/width optimization throughout this work.

## Source pointers

- `crates/chipwise-feeds/src/engine.rs`: candidate constraints, removal-rate
  objective, workholding-mode re-optimization and diagnostics.
- `mymill_feeds/panel_cli.py`: current Fusion policies, bounds and Intensity.
- `mymill_feeds/operation_modes.py`: current intent/profile mapping.
- `mymill_feeds/facing_passes.py`, `adaptive_plan.py`, `contour_feed.py`: existing
  specialized policies and modeled/native quantity contracts.
- `fusion_addins/MymillCuttingData/workspace_state.js`: UI defaults/overrides.

This draft records the discussion before implementation. See the current
profile documentation and validation results for the implemented behavior.
