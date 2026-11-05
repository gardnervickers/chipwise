# Per-operation calculation intent

`mymill_feeds.operation_modes.resolve_operation_mode` is a pure resolver shared
by callers. `panel_cli.calculate_operation` accepts two independent request fields:

- `calculation_mode`: `default` (also the omitted default), `roughing`, `finishing`, `hsm`.
- `radial_chip_thinning`: `null`/omitted inherits the selected strategy profile;
  `true` explicitly uses engine correction; `false` disables engine correction.

A strategy profile sets its default with `radial_chip_thinning: true|false`.
A profile that leaves it out is on when it is adaptive or its name contains
`finishing`, and off otherwise, the same inference as `deflection_policy`. The
built-in `adaptive_roughing`, `profile_finishing` and `pocket_finishing` are
on; `standard`, `slotting` and `facing` are off. So a 2D Contour in its default
or Finishing mode raises the feed below half-diameter engagement and keeps the
chipload as the chip each tooth takes: a 1/4 in three-flute carbide end mill
finishing a 0.25 mm wall in 6061 feeds about 1,005 mm/min instead of 391,
where the chip would be 0.012 mm against a 0.031 mm chipload and the cutter
would rub. The palette then says by how much the feed was raised
and asks for the operation's feed optimization on inner corners, because a
corner engages more of the cutter than the straight wall. Roughing mode stays
off. The default needs no explicit `max_woc_mm`: the palette's full-width
default engagement has a multiplier of one.

## Supported choices

| Operation | Cutter | Modes beyond default |
| --- | --- | --- |
| `adaptive2d` | flat, single-flute, bullnose end mill | roughing, hsm |
| `contour2d` | flat, single-flute, bullnose end mill | roughing, finishing |
| Face, bore, drill, source baseline, other cutter geometry | any | none |

Use `operation_mode_capabilities(operation, cutter_family)` before a calculation.
It returns `supported_modes` as a JSON-ready list, `radial_chip_thinning_supported`
as a boolean, and `radial_chip_thinning_choices` as `[null, false, true]` for
supported operations or `[null]` otherwise. `supported_modes` is also exported
as a lower-level tuple helper. Native strategy names only: generic aliases do
not receive inferred capabilities.
Unsupported combinations and invalid enum/boolean values raise `ValueError`;
there is no silent fallback. Baseline requests also reject unsupported options.

Roughing uses the existing `standard` profile, finishing `profile_finishing`,
and HSM `adaptive_roughing`. These profile values may come from the external
configuration checkout. Built-in values use chipload scales 1.0, 0.55 and 1.1,
respectively. Omitted/default preserves the original operation profile and its
numerical behavior. The operation's original DOC/WOC envelope, explicit user
caps, surface-speed overrides and aggression budget remain independent of mode.
Changing calculation intent does not change Fusion's actual CAM operation type.

Finishing is a reduced-chipload cutting-data heuristic. The solver still maximizes
MRR within bounds; it does not optimize surface finish, tolerance, scallops, or
remaining stock. HSM assumes an adaptive operation and is not a transient-load
or stock-engagement model. Indexable facing retains explicit insert limits and
has no invented finishing choice. Bore remains the existing full-width load proxy.

Explicit radial correction is supported only on the two end-mill operation rows
above. Enabling it requires a positive explicit `max_woc_mm`; for contours this
is the fixed engagement assumption, for adaptive it is an upper search bound.
Correction uses the selected WOC and existing cutter geometry. It is not a stock
measurement. For bullnose cutters, the existing axial geometry model still applies.
Disable engine correction when CAM/toolmaker feed data already owns that correction.
HSM can be selected with radial correction disabled; finishing has correction on unless it is disabled.

The result includes a `calculation_mode` diagnostics object with `requested`,
`profile`, `supported_modes`, `radial_chip_thinning`, `radial_policy`, the effective
`radial_chip_thinning_enabled`, `objective`, `scope`, `engagement_basis`,
`finish_quality_validated=false`, and `transient_engagement_validated=false`.
Existing feed diagnostics expose target chipload versus corrected programmed feed.
The native operation profile's plunge-rate scale is retained when selecting intent;
entry/plunge/ramp feeds remain the existing heuristics (their values can change
with selected RPM/chipload); these modes validate only
steady cutting. Workholding mode is a separate existing core contract.

Source tests establish profile selection, bounds, correction policy and numerical
backward compatibility. They do not establish live Fusion Apply or physical results.
