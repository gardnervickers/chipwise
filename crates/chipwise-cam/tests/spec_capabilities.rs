//! Check each spec's library capabilities against the shared strategy claims,
//! and the app's adapter cells against their own declarations.

use std::collections::HashSet;

use chipwise_cam::spec::{
    AxisMode::{self, Fixed, Radial, SolverOwned},
    ChartKind::{self, Cylinder, Plane, Tilted},
    Machine::{self, Xyz, XyzaTable, XyzacTableTable},
    OpKind, Strategy, specs,
};
use chipwise_chain::capabilities::{Claim, Expect};

type Cell = (ChartKind, AxisMode, Machine);

/// The library strategy backing each native kind, if any.
fn library(kind: OpKind) -> Option<Strategy> {
    Some(match kind {
        OpKind::Facing => Strategy::Facing,
        OpKind::ParallelFinish => Strategy::Parallel,
        OpKind::WaterlineFinish => Strategy::Waterline,
        OpKind::SwarfFinish => Strategy::Swarf,
        OpKind::ScallopFinish => Strategy::Scallop,
        OpKind::FlatFinish => Strategy::Floor,
        OpKind::OutsideProfile => Strategy::Contour,
        OpKind::Slot => Strategy::Slot,
        OpKind::Spot
        | OpKind::Tap
        | OpKind::Drilling
        | OpKind::Reaming
        | OpKind::Holes
        | OpKind::Counterbore
        | OpKind::Thread
        | OpKind::Bore => Strategy::Holes,
        OpKind::EdgeChamfer => Strategy::Chamfer,
        OpKind::Rest => Strategy::Rest,
        OpKind::RestRough => Strategy::RestRough,
        OpKind::Pencil => Strategy::Pencil,
        OpKind::Trace => Strategy::Trace,
        OpKind::WrappedPocket => Strategy::WrappedPocket,
        OpKind::WrappedTrace => Strategy::WrappedTrace,
        OpKind::RotaryRough => Strategy::RotaryRough,
        OpKind::RotaryFinish => Strategy::RotaryFinish,
        OpKind::SteepShallowFinish => Strategy::SteepShallow,
        OpKind::Roughing | OpKind::Groove | OpKind::GuidedFinish => return None,
    })
}

const PLANAR_FIXED: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
    (Tilted, Fixed, XyzaTable),
    (Tilted, Fixed, XyzacTableTable),
];
const SETUP_FIXED: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
];
const SOLVED_WALL: &[Cell] = &[
    (Plane, SolverOwned, Xyz),
    (Plane, SolverOwned, XyzaTable),
    (Plane, SolverOwned, XyzacTableTable),
];
const WRAPPED_SOLVER: &[Cell] = &[
    (Cylinder, SolverOwned, XyzaTable),
    (Cylinder, SolverOwned, XyzacTableTable),
];
const ROTARY_RADIAL: &[Cell] = &[
    (Cylinder, Radial, XyzaTable),
    (Cylinder, Radial, XyzacTableTable),
];

/// The cells each app adapter exposes, in wire order.
fn app_cells(kind: OpKind) -> &'static [Cell] {
    match kind {
        OpKind::SwarfFinish => SOLVED_WALL,
        OpKind::SteepShallowFinish | OpKind::RestRough => SETUP_FIXED,
        OpKind::WrappedPocket | OpKind::WrappedTrace | OpKind::RotaryRough => WRAPPED_SOLVER,
        OpKind::RotaryFinish => ROTARY_RADIAL,
        OpKind::Facing
        | OpKind::Roughing
        | OpKind::GuidedFinish
        | OpKind::ParallelFinish
        | OpKind::WaterlineFinish
        | OpKind::ScallopFinish
        | OpKind::FlatFinish
        | OpKind::Rest
        | OpKind::Pencil
        | OpKind::OutsideProfile
        | OpKind::Spot
        | OpKind::Tap
        | OpKind::Drilling
        | OpKind::Reaming
        | OpKind::Holes
        | OpKind::Counterbore
        | OpKind::Thread
        | OpKind::Bore
        | OpKind::Groove
        | OpKind::Slot
        | OpKind::EdgeChamfer
        | OpKind::Trace => PLANAR_FIXED,
    }
}

fn passes(claims: &[Claim]) -> Vec<Cell> {
    claims
        .iter()
        .filter(|&&(.., expect)| expect == Expect::Pass)
        .map(|&(chart, axis, machine, _)| (chart, axis, machine))
        .collect()
}

/// Check a library row against the claims of the strategy it names. A
/// mapped strategy needs evidence, but refusals alone are enough: the gate
/// matrix verifies each typed code.
fn library_row(
    library: Option<&str>,
    supported: &[Cell],
    name: &str,
    claims: &[Claim],
) -> Result<(), String> {
    if claims.is_empty() {
        return Err(format!("{name} has no claims"));
    }
    if library != Some(name) {
        return Err(format!("library {library:?}, expected {name}"));
    }
    if supported != passes(claims) {
        return Err(format!("supported is not the pass projection of {name}"));
    }
    Ok(())
}

#[test]
fn specs_take_their_library_rows_from_the_shared_claims() {
    let mut represented = HashSet::new();
    let mut failures = Vec::new();
    for spec in specs() {
        let kind = spec.native_kind;
        let capabilities = &spec.capabilities;
        let Some(strategy) = library(kind) else {
            assert_eq!(capabilities.library, None, "{kind}");
            assert!(capabilities.supported.is_empty(), "{kind}");
            continue;
        };
        represented.insert(strategy);
        if let Err(error) = library_row(
            capabilities.library,
            capabilities.supported,
            strategy.name(),
            strategy.claims(),
        ) {
            failures.push(format!("{kind}: {error}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    // Solved axes reach the app only through a library spec.
    for &strategy in Strategy::ALL {
        for &(chart, axis, machine, expect) in strategy.claims() {
            if axis == SolverOwned && expect == Expect::Pass {
                assert!(
                    represented.contains(&strategy),
                    "solver-owned claim has no library spec for {strategy:?} on {chart:?}/{}",
                    machine.profile(),
                );
            }
        }
    }
}

#[test]
fn library_rows_need_evidence_but_not_a_pass() {
    let refused: &[Claim] = &[
        (Plane, Fixed, Xyz, Expect::RefuseCode("plan.unreachable")),
        (
            Tilted,
            Fixed,
            XyzaTable,
            Expect::RefuseCode("lower.singular"),
        ),
    ];
    assert_eq!(
        library_row(Some("Refused"), &[], "Refused", refused),
        Ok(())
    );
    assert!(library_row(Some("Bare"), &[], "Bare", &[]).is_err());
    // A refused cell is still not a supported one.
    assert!(library_row(Some("Refused"), &[(Plane, Fixed, Xyz)], "Refused", refused).is_err());
}

#[test]
fn supported_is_the_ordered_pass_projection_of_every_strategy() {
    let strategies: HashSet<_> = Strategy::ALL.iter().copied().collect();
    assert_eq!(strategies.len(), Strategy::ALL.len(), "duplicate strategy");
    let mut interleaved = Vec::new();
    for &strategy in Strategy::ALL {
        assert_eq!(strategy.name(), format!("{strategy:?}"));
        let claims = strategy.claims();
        let cells: HashSet<_> = claims.iter().map(|&(c, a, m, _)| (c, a, m)).collect();
        assert_eq!(
            cells.len(),
            claims.len(),
            "{strategy:?} claims a cell twice"
        );
        let expected = passes(claims);
        assert_eq!(strategy.supported(), expected, "{strategy:?}");
        // A refusal before a pass rules out deriving the row by prefix.
        let first_refusal = claims.iter().position(|claim| claim.3 != Expect::Pass);
        let last_pass = claims.iter().rposition(|claim| claim.3 == Expect::Pass);
        if let (Some(refusal), Some(pass)) = (first_refusal, last_pass)
            && refusal < pass
        {
            interleaved.push(strategy);
        }
    }
    assert!(
        !interleaved.is_empty(),
        "projection only exercised on prefix rows"
    );
}

#[test]
fn app_cells_stay_declared_apart_from_the_claims() {
    let mut differs = Vec::new();
    for spec in specs() {
        let kind = spec.native_kind;
        assert_eq!(spec.app_supported, app_cells(kind), "{kind}");
        let cells: HashSet<_> = spec.app_supported.iter().collect();
        assert_eq!(
            cells.len(),
            spec.app_supported.len(),
            "duplicate cells for {kind}"
        );
        let library: HashSet<_> = spec.capabilities.supported.iter().collect();
        if cells != library {
            differs.push(kind);
        }
    }
    // Swarf's solved walls are an app-only mode.
    assert!(
        differs.contains(&OpKind::SwarfFinish),
        "SwarfFinish app cells follow its claims"
    );
}

/// Steep and shallow keeps its own app cells, the setup's axis, and each is
/// a cell the composed library finish passed, while the library also passes
/// cells the app does not expose.
#[test]
fn steep_shallow_exposes_only_cells_its_library_passed() {
    let spec = specs()
        .iter()
        .find(|spec| spec.native_kind == OpKind::SteepShallowFinish)
        .unwrap();
    assert_eq!(spec.capabilities.library, Some("SteepShallow"));
    assert_eq!(spec.app_supported, SETUP_FIXED);
    for cell in SETUP_FIXED {
        assert_eq!(
            Strategy::SteepShallow.lookup(*cell),
            Some(Expect::Pass),
            "{cell:?}"
        );
    }
    assert!(spec.capabilities.supported.len() > SETUP_FIXED.len());
}

/// The rotary specs take their rows from the gate's rotary domain: only
/// the cylinder, only solver-owned or radial axes, and every cell the app
/// exposes is one the library passed. Their host cells are unchanged.
#[test]
fn rotary_specs_expose_only_cells_their_library_passed() {
    let rotary = [
        (OpKind::WrappedPocket, WRAPPED_SOLVER),
        (OpKind::WrappedTrace, WRAPPED_SOLVER),
        (OpKind::RotaryRough, WRAPPED_SOLVER),
        (OpKind::RotaryFinish, ROTARY_RADIAL),
    ];
    for (kind, app) in rotary {
        let spec = specs()
            .iter()
            .find(|spec| spec.native_kind == kind)
            .unwrap();
        let strategy = library(kind).unwrap();
        assert_eq!(spec.capabilities.library, Some(strategy.name()), "{kind}");
        assert_eq!(spec.app_supported, app, "{kind}");
        for &(chart, axis, ..) in strategy.claims() {
            assert_eq!(chart, Cylinder, "{kind}");
            assert!(matches!(axis, SolverOwned | Radial), "{kind}");
        }
        for cell in app {
            assert_eq!(
                strategy.lookup(*cell),
                Some(Expect::Pass),
                "{kind} exposes {cell:?}"
            );
        }
    }
}
