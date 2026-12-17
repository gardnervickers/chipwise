//! Every strategy's coupon claims, grouped per strategy.
//!
//! Observed on the gate's coupons. Refusal can occur during pattern
//! generation, contact, linking or lowering, and is specific to those inputs.
//! Within a strategy, passing claims appear in the order the app exposes them.

use super::{AxisMode::*, ChartKind::*, Claim, Expect, Expect::*, Machine::*};

const ASSEMBLY_CONTACT: Expect = RefuseCode("plan.assembly_contact");
const AXIS_POLICY_CONFLICT: Expect = RefuseCode("plan.axis_policy_conflict");
const CLEARANCE: Expect = RefuseCode("plan.clearance");
const ENTRY_BLOCKED: Expect = RefuseCode("plan.entry_blocked");
const INVALID_INPUT: Expect = RefuseCode("plan.invalid_input");
const LOWER_SINGULAR: Expect = RefuseCode("lower.singular");
const MOTION_REMOVED: Expect = RefuseCode("plan.motion_removed");
const UNREACHABLE: Expect = RefuseCode("plan.unreachable");
const UNSUPPORTED_CHART: Expect = RefuseCode("plan.unsupported_chart");

// The cylinder proof remains ignored as facing_bar_on_cylinder_chart in
// ops-prismatic/tests/facing.rs: a periodic chart has no planar stock section.
// Facing authors chart-normal poses and refuses a guide-only axis policy.
pub(super) const FACING: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

pub(super) const CONTOUR: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, Pass),
    (Tilted, LeadLean, XyzacTableTable, Pass),
    (Cylinder, Fixed, Xyz, Pass),
    (Cylinder, Fixed, XyzaTable, Pass),
    (Cylinder, Fixed, XyzacTableTable, Pass),
    (Cylinder, LeadLean, Xyz, Pass),
    (Cylinder, LeadLean, XyzaTable, Pass),
    (Cylinder, LeadLean, XyzacTableTable, Pass),
];

// A cylindrical stock section cannot use the planar roughing calculation.
pub(super) const STOCK_CONTOUR: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, ENTRY_BLOCKED),
    (Tilted, Fixed, XyzacTableTable, ENTRY_BLOCKED),
    (Tilted, LeadLean, Xyz, ENTRY_BLOCKED),
    (Tilted, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Tilted, LeadLean, XyzacTableTable, ENTRY_BLOCKED),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

// Trace supplies chart-normal poses, including changing axes around the cylinder.
// Changing the axis would change the meaning of the supplied tip path.
// The app lists the solved cylinder on both rotaries before the single rotary.
pub(super) const TRACE: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, SolverOwned, XyzacTableTable, Pass),
    (Cylinder, SolverOwned, XyzaTable, Pass),
];

// A hole cycle requires the feature axis instead of a guide-only axis policy.
pub(super) const HOLES: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

pub(super) const FLOOR: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, INVALID_INPUT),
    (Plane, LeadLean, XyzaTable, INVALID_INPUT),
    (Plane, LeadLean, XyzacTableTable, INVALID_INPUT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, INVALID_INPUT),
    (Tilted, LeadLean, XyzaTable, INVALID_INPUT),
    (Tilted, LeadLean, XyzacTableTable, INVALID_INPUT),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

// The axis policy is checked before the chart, so a leaned cutter is refused
// as an invalid axis on every chart, as on the plane.
pub(super) const WALL: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, INVALID_INPUT),
    (Plane, LeadLean, XyzaTable, INVALID_INPUT),
    (Plane, LeadLean, XyzacTableTable, INVALID_INPUT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, INVALID_INPUT),
    (Tilted, LeadLean, XyzaTable, INVALID_INPUT),
    (Tilted, LeadLean, XyzacTableTable, INVALID_INPUT),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, INVALID_INPUT),
    (Cylinder, LeadLean, XyzaTable, INVALID_INPUT),
    (Cylinder, LeadLean, XyzacTableTable, INVALID_INPUT),
];

pub(super) const CHAMFER: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, ENTRY_BLOCKED),
    (Tilted, Fixed, XyzacTableTable, ENTRY_BLOCKED),
    (Tilted, LeadLean, Xyz, MOTION_REMOVED),
    (Tilted, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Tilted, LeadLean, XyzacTableTable, ENTRY_BLOCKED),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

// A closed slot exactly the cutter's width, certified layer by layer against
// in-process stock. A leaned cutter cannot stand in it: on the plane its
// entry meets the walls, and on the tilted chart the lean flips with the feed
// at the cap, which the finishing limits refuse. Xyz keeps LeadLean upright,
// which suits the plane but meets the tilted slot's walls. Slotting needs a
// planar chart.
pub(super) const SLOT: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Plane, LeadLean, XyzacTableTable, ENTRY_BLOCKED),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, CLEARANCE),
    (Tilted, LeadLean, XyzaTable, INVALID_INPUT),
    (Tilted, LeadLean, XyzacTableTable, INVALID_INPUT),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

pub(super) const PARALLEL: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, Pass),
    (Tilted, LeadLean, XyzacTableTable, Pass),
    (Cylinder, Fixed, Xyz, Pass),
    (Cylinder, Fixed, XyzaTable, Pass),
    (Cylinder, Fixed, XyzacTableTable, Pass),
    (Cylinder, LeadLean, Xyz, Pass),
    (Cylinder, LeadLean, XyzaTable, Pass),
    (Cylinder, LeadLean, XyzacTableTable, Pass),
];

pub(super) const WATERLINE: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, Pass),
    (Tilted, LeadLean, XyzacTableTable, Pass),
    (Cylinder, Fixed, Xyz, Pass),
    (Cylinder, Fixed, XyzaTable, Pass),
    (Cylinder, Fixed, XyzacTableTable, Pass),
    (Cylinder, LeadLean, Xyz, Pass),
    (Cylinder, LeadLean, XyzaTable, Pass),
    (Cylinder, LeadLean, XyzacTableTable, Pass),
];

// Composed by the library's split, band planning and join, on a mesa whose
// flanks take levels and whose shoulder and top take rows, both bands over
// one region and floor on every chart. A leaned cutter on a rotary cannot
// enter a level beside a flank still standing in the blank.
pub(super) const STEEP_SHALLOW: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Plane, LeadLean, XyzacTableTable, ENTRY_BLOCKED),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Tilted, LeadLean, XyzacTableTable, ENTRY_BLOCKED),
    (Cylinder, Fixed, Xyz, Pass),
    (Cylinder, Fixed, XyzaTable, Pass),
    (Cylinder, Fixed, XyzacTableTable, Pass),
    (Cylinder, LeadLean, Xyz, Pass),
    (Cylinder, LeadLean, XyzaTable, Pass),
    (Cylinder, LeadLean, XyzacTableTable, Pass),
];

pub(super) const SCALLOP: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, ENTRY_BLOCKED),
    (Tilted, LeadLean, XyzacTableTable, Pass),
    (Cylinder, Fixed, Xyz, Pass),
    (Cylinder, Fixed, XyzaTable, Pass),
    (Cylinder, Fixed, XyzacTableTable, Pass),
    (Cylinder, LeadLean, Xyz, Pass),
    (Cylinder, LeadLean, XyzaTable, Pass),
    (Cylinder, LeadLean, XyzacTableTable, LOWER_SINGULAR),
];

pub(super) const REST: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, Pass),
    (Tilted, LeadLean, XyzacTableTable, Pass),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

// Level fibres now map their local endpoints back to the caller's exactly
// (contact `level/fibres.rs`), so the tilted fibre ends no longer drift by
// an ulp from the range they cover, and these tilted cells cut like Rest's.
pub(super) const REST_ROUGH: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, Pass),
    (Plane, LeadLean, XyzaTable, Pass),
    (Plane, LeadLean, XyzacTableTable, Pass),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, Pass),
    (Tilted, LeadLean, XyzaTable, Pass),
    (Tilted, LeadLean, XyzacTableTable, Pass),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

// Pencil supplies contact-resolved poses with the selected fixed axis.
pub(super) const PENCIL: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, Xyz, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, Fixed, XyzacTableTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, Xyz, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzaTable, UNSUPPORTED_CHART),
    (Cylinder, LeadLean, XyzacTableTable, UNSUPPORTED_CHART),
];

// Swarf supplies its own ruling axes, including the axial flanks of this cylinder.
// The operation can verify a compatible fixed axis or leave the axis to the solver.
pub(super) const SWARF: &[Claim] = &[
    (Plane, Fixed, Xyz, Pass),
    (Plane, Fixed, XyzaTable, Pass),
    (Plane, Fixed, XyzacTableTable, Pass),
    (Plane, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Plane, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Tilted, Fixed, Xyz, UNREACHABLE),
    (Tilted, Fixed, XyzaTable, Pass),
    (Tilted, Fixed, XyzacTableTable, Pass),
    (Tilted, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Tilted, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Fixed, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, LeadLean, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, LeadLean, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, LeadLean, XyzacTableTable, AXIS_POLICY_CONFLICT),
    (Cylinder, SolverOwned, XyzacTableTable, Pass),
];

// The rotary strategies plan only in a wrap frame about the rotary carrying
// a bar, so they are observed on the cylinder alone, with every mode the
// host uses. Their own radial poses need solver axes and a part rotary; a
// radial guide policy has no guides to evaluate on them.
pub(super) const WRAPPED_POCKET: &[Claim] = &[
    (Cylinder, SolverOwned, XyzaTable, Pass),
    (Cylinder, SolverOwned, XyzacTableTable, Pass),
    (Cylinder, SolverOwned, Xyz, UNREACHABLE),
    (Cylinder, Radial, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, Radial, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Radial, XyzacTableTable, AXIS_POLICY_CONFLICT),
];

// Engraved with its groove authorized, as the host composes it.
pub(super) const WRAPPED_TRACE: &[Claim] = &[
    (Cylinder, SolverOwned, XyzaTable, Pass),
    (Cylinder, SolverOwned, XyzacTableTable, Pass),
    (Cylinder, SolverOwned, Xyz, UNREACHABLE),
    (Cylinder, Radial, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, Radial, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Radial, XyzacTableTable, AXIS_POLICY_CONFLICT),
];

pub(super) const ROTARY_ROUGH: &[Claim] = &[
    (Cylinder, SolverOwned, XyzaTable, Pass),
    (Cylinder, SolverOwned, XyzacTableTable, Pass),
    (Cylinder, SolverOwned, Xyz, UNREACHABLE),
    (Cylinder, Radial, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, Radial, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, Radial, XyzacTableTable, AXIS_POLICY_CONFLICT),
];

// Finishing guides need a policy that evaluates them. On three axes the
// radial guide is projected onto the spindle axis, legal for a flexible
// request. The helix, sector, and one-way lines witness shank contact.
pub(super) const ROTARY_FINISH: &[Claim] = &[
    (Cylinder, Radial, XyzaTable, Pass),
    (Cylinder, Radial, XyzacTableTable, Pass),
    (
        Cylinder,
        Radial,
        Xyz,
        Modes(&[
            ("helix", ASSEMBLY_CONTACT),
            ("sector", ASSEMBLY_CONTACT),
            ("one-way lines", ASSEMBLY_CONTACT),
            ("zigzag lines", RefuseCode("plan.contact_query")),
            ("offset helix", Pass),
        ]),
    ),
    (Cylinder, SolverOwned, Xyz, AXIS_POLICY_CONFLICT),
    (Cylinder, SolverOwned, XyzaTable, AXIS_POLICY_CONFLICT),
    (Cylinder, SolverOwned, XyzacTableTable, AXIS_POLICY_CONFLICT),
];
