# Cutting profiles and Cut load

Choose the kind of cut and how gently to run it. Chipwise suggests a profile
from the Fusion operation and cutter. You can change that suggestion. It then
searches for a productive combination of spindle speed, feed, depth and width
within the selected profile and the configured tool and machine limits.

## The two controls

**Profile** supplies cutting assumptions, allowed depth/width ranges and the
optimization preference. Adaptive clearing suggests Roughing; a contour
suggests Wall finishing. Selecting Slotting explicitly assumes full cutter
width. Facing, floor and surface finishing, chamfering and hole processes have
their own profiles. These suggestions do not classify the actual remaining
stock. The selected profile is the declaration the calculation uses.

**Cut load** asks for a lighter cut within that declaration. The native engine
first solves the same full profile envelope, independently of the current
applied recipe. It then solves again with a reduced modeled average tangential
force budget. Depth, width and feed can change together. Lower load need not
mean lower feed: a deep, narrow cut can have lower modeled force while retaining
productive chip thickness. The profile's chipload and speed floors remain.

The slider position is not a percentage of measured force or fixture capacity.
Version 1 uses these explicit policy anchors, with interpolation between them:

| Position | Label | Fraction of the full profile reference force budget |
| --- | --- | --- |
| 0 | Chill | 0.35 |
| 50 | Normal | 0.75 |
| 100 | Heavy | 1.00 |

The reference uses identical profile bounds, explicit inputs and hard limits at
all positions. Repeated Apply does not use the previously reduced recipe as a
new reference. Changing a declared bound changes the envelope and its reference.
Peak force is reported separately; this control budgets average force.

## What wins when goals conflict

1. Resolve the selected process, its assumptions and the controls actually
   available in Fusion.
2. Enforce tool reach, applicable cutting data, machine ceilings and required
   finish constraints. A smaller user limit can tighten these requirements.
3. Add the chosen load budget without reducing the cutting-data floors or
   relaxing those limits.
4. Optimize material-removal rate with the profile's declared depth preference.
   Roughing, wall finishing and facing favor deeper cuts within that search.

Depth-preferred profiles also solve the exact maximum-depth boundary with the
other variables free under the same load budget and limits. When its weighted
utility is within the declared 0.1% tie tolerance, that fully checked boundary
wins. This avoids a nearly-full-depth cut creating an extra cleanup level;
the recommended depth is never rounded upward without solving that cut.

This is a modeled cut objective. It does not predict the shortest complete
toolpath or optimize unknown linking travel. A depth-level estimate, when
available, comes from programmed heights and maximum stepdown. Actual generated
passes still depend on the Fusion strategy and its other settings.

If a fixed process and its cutting-data floor cannot fit a lower budget,
Chipwise reports that conflict. It does not make the chipload arbitrarily small
to produce a nominally successful answer.

## Commands and assumptions

A writable stepdown or stepover lets Chipwise change the corresponding native
pass control. A finishing contour without radial passes has no commanded WOC:
its profile declares incoming radial engagement for the load estimate. Apply
does not turn on extra radial passes to make that assumption true.

Adaptive load is modeled at its programmed peak. Apply writes the corresponding
nominal optimal load and absolute deviation, and checks Fusion's derived peak.
A bore's helix advance is separate from ordinary milling DOC. Thread pitch,
chamfer feature width, hole size and cusp height never become ordinary pass
increments just because they are length-valued parameters.

Circular contact feed and native tool-center feed have separate references.
Planar internal contours use an XY conversion. Boring and thread milling include
the commanded pitch when converting to full 3D tool-center helix speed, retaining
the same orbit time. The steady cutting-load model remains a declared
approximation; a kinematic conversion does not reconstruct engagement.
For multiple bore diameters or thread passes, one common native feed bounds
contour advance across every supplied circle. Cutting-data floors apply to the
modeled reference cut; other circles or passes can run at lower peripheral feed.

Ball and chamfer contact depth affects effective cutting diameter. Uncommanded
contact remains an assumption. Chamfer calculations require explicit included
angle and tip diameter; an ambiguous Fusion angle field is not sufficient.
Indexable facing requires declared insert chipload and axial depth limits.

Hole processes retain their geometry and synchronization. Tapping changes speed
within its process data, keeps feed equal to pitch times RPM, and makes no claim
that slower speed reduces torque. Reaming keeps its feed-per-revolution floor
and requires the pilot diameter. Thread milling can change radial passes and
feed under a force budget while retaining thread dimensions. Unknown per-hole
depths need an explicit Hole depth for drilling depth corrections.

Specialized profiles honor their supported explicit cutting limits. Unsupported
overrides are refused with a reason. Known programmed depths are checked against
declared tool projection; where projection is missing or only a proxy, reach is
reported as unverified. Reamer flute length is not treated as total tool reach.
Independent native finish goals that the selected model cannot preserve retain
Source data; computed cusp readbacks are not promoted into new finish goals.

An operation without an applicable load model can use Source data. That profile
keeps explicit operation cutting data within machine bounds; it does not apply
a hidden feed multiplier or claim to model fixture load.

## Entry and user overrides

The entry phase is checked separately. A supported configured helix uses a
full-width slotting reference at cutting RPM under the operation's already
selected absolute force budget. It does not apply the slider fraction again to
the shallow entry's smaller standalone reference. Slotting chipload bounds and
tool/machine limits still apply, as does the internal-circle feed conversion.
Angle and geometry remain programmed by Fusion. A missing operation budget or
an unavailable or infeasible entry reference preserves the existing ramp feed
with a reason. A checked peripheral reference does not establish bottom-edge
capacity or cutter ramp suitability.

Finishing profiles can declare that axial entry is already clear. Without an
active ramp, that declaration allows plunge positioning at cutting feed within
the machine limit. Clearance is an assumption. A user-entered plunge feed takes
precedence where supported.

Advanced explicit bounds override profile defaults. Empty bounds inherit the
profile. Saved tool dimensions, machine limits and facing insert data remain
independent of profile selection. Legacy Intensity values migrate as control
positions, with a notice that the new load semantics differ; their old physical
meaning is not preserved.

## Guarantees and limits

**Conditional correctness:** the unit/feed-reference conversions, active model
limits and role-aware native writes must agree with the supplied data. Apply
checks the operation fingerprint and current native control contract. Writes
and readback run on Fusion's UI thread; this assumes serialized API mutations
and detection of intervening relevant CAM edits. A failed transaction attempts
to restore its prior expressions and reports incomplete rollback.

When Apply runs inside the native operation editor, Chipwise retains the first
editor baseline and the controls its successful writes own. On explicit native
Cancel, Fusion restores the cutting values; Chipwise verifies those values and
repairs original expressions that would otherwise lose their dependencies.
The document, operation and tool must still match. Failed restoration is
reported. Completed edits keep their applied values, and cancelling without a
Chipwise Apply does not trigger this repair. Native tool JSON and harmless
unit/float serialization are not restored byte for byte.

Outside the native editor, automatic regeneration asks Fusion to regenerate
invalid toolpaths throughout the document, including dependent operations and
paths that were already stale. Fusion owns dependency scheduling; this can take
longer than regenerating the edited operation alone. In a native editor, finish
with OK and regenerate in Fusion.

**Availability:** Source data retains a narrower useful workflow for recognized
processes without an applicable model. A missing or stale configured native
backend fails visibly rather than selecting a different calculator.

The palette requests its shared profile catalog after Fusion answers a workspace
read. Later workspace snapshots can also supply the catalog if its pushed reply
was missed. A catalog failure stays visible with a Retry control. Catalog
recovery only repeats read requests.

**Operational improvements:** cached catalogs, persistent selections and stable
card/input state reduce setup and UI movement. They do not strengthen the
cutting model. Preference identity tolerates native geometry round-trip noise
and the observed equivalent flat/face-mill tip defaults; calculation inputs and
stale-result fingerprints retain the exact native values.

**Safeguards against misuse:** visible assumptions, compatible profile choices
and distinctions between assumed and commanded engagement help prevent applying
light-cut data to an undeclared heavy cut. They cannot measure workholding,
prove chatter stability or certify a physical cut.

The versioned policy lives in
`crates/chipwise-feeds/src/tables/cut_profiles.json`. Representative modeled
cuts and their physical-validation boundaries are described in
[profile-cut-examples.md](profile-cut-examples.md).
