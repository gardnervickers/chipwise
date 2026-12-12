use super::{
    AxisMode::{self, *},
    ChartKind::{self, *},
    Expect::{self, *},
    Machine::{self, *},
    Strategy,
};

const MACHINES: [Machine; 3] = [Xyz, XyzaTable, XyzacTableTable];

#[test]
fn names_are_the_variant_names() {
    for strategy in Strategy::ALL {
        assert_eq!(strategy.name(), format!("{strategy:?}"));
    }
}

#[test]
fn machines_name_their_kinematics_profiles() {
    let profiles: Vec<_> = MACHINES.iter().map(|m| m.profile()).collect();
    assert_eq!(profiles, ["xyz", "xyza-table", "xyzac-table-table"]);
}

#[test]
fn expectations_display_pass_or_their_code() {
    assert_eq!(Pass.to_string(), "pass");
    assert_eq!(
        RefuseCode("plan.empty_region").to_string(),
        "refusal code plan.empty_region"
    );
    assert_eq!(
        Modes(&[("helix", Pass), ("sector", RefuseCode("plan.clearance"))]).to_string(),
        "modes helix: pass; sector: refusal code plan.clearance"
    );
}

// A cell whose modes differ is evidence, but never a supported cell.
#[test]
fn modes_never_project_to_supported() {
    for &strategy in Strategy::ALL {
        for &(chart, axis, machine, expect) in strategy.claims() {
            if matches!(expect, Modes(_)) {
                assert!(!strategy.supported().contains(&(chart, axis, machine)));
            }
        }
    }
    assert!(
        Strategy::ALL
            .iter()
            .flat_map(|strategy| strategy.claims())
            .any(|claim| matches!(claim.3, Modes(_))),
        "no claim exercises modes"
    );
}

#[test]
fn supported_is_the_passing_claims_in_order() {
    for &strategy in Strategy::ALL {
        let passing: Vec<_> = strategy
            .claims()
            .iter()
            .filter(|claim| claim.3 == Pass)
            .map(|&(chart, axis, machine, _)| (chart, axis, machine))
            .collect();
        assert_eq!(strategy.supported(), passing, "{strategy:?}");
    }
}

// The app lists Trace's solved cylinder on both rotaries before the single
// rotary.
#[test]
fn trace_lists_both_rotaries_first() {
    let solved: Vec<_> = Strategy::Trace
        .supported()
        .iter()
        .filter(|cell| cell.1 == SolverOwned)
        .map(|cell| cell.2)
        .collect();
    assert_eq!(solved, [XyzacTableTable, XyzaTable]);
}

fn lookup(
    strategy: Strategy,
    chart: ChartKind,
    axis: AxisMode,
    machine: Machine,
) -> Option<Expect> {
    strategy.lookup((chart, axis, machine))
}

#[test]
fn lookup_separates_pass_refusal_and_absence() {
    use Strategy::*;

    // Guided requests pass where the planner evaluates the guide, and
    // refuse with the exact code where the strategy owns its axis.
    assert_eq!(
        lookup(Contour, Cylinder, LeadLean, XyzacTableTable),
        Some(Pass)
    );
    assert_eq!(
        lookup(Facing, Plane, LeadLean, Xyz),
        Some(RefuseCode("plan.axis_policy_conflict"))
    );
    assert_eq!(
        lookup(Floor, Plane, LeadLean, Xyz),
        Some(RefuseCode("plan.invalid_input"))
    );
    // The same chart and axis refuse differently across machines.
    assert_eq!(
        lookup(Chamfer, Tilted, LeadLean, Xyz),
        Some(RefuseCode("plan.motion_removed"))
    );
    assert_eq!(
        lookup(Chamfer, Tilted, LeadLean, XyzaTable),
        Some(RefuseCode("plan.entry_blocked"))
    );
    assert_eq!(
        lookup(Scallop, Cylinder, LeadLean, XyzacTableTable),
        Some(RefuseCode("lower.singular"))
    );

    // The composed finish passes where both its bands do and refuses with
    // the band's own code where one cannot enter.
    assert_eq!(lookup(SteepShallow, Cylinder, Fixed, Xyz), Some(Pass));
    assert_eq!(
        lookup(SteepShallow, Tilted, LeadLean, XyzaTable),
        Some(RefuseCode("plan.entry_blocked"))
    );
    assert_eq!(lookup(SteepShallow, Cylinder, SolverOwned, XyzaTable), None);

    // Solver-owned cells: claimed on both rotaries for Trace, only on two
    // rotaries for Swarf, and never observed on three axes or other charts.
    assert_eq!(lookup(Trace, Cylinder, SolverOwned, XyzaTable), Some(Pass));
    assert_eq!(
        lookup(Trace, Cylinder, SolverOwned, XyzacTableTable),
        Some(Pass)
    );
    assert_eq!(
        lookup(Swarf, Cylinder, SolverOwned, XyzacTableTable),
        Some(Pass)
    );
    assert_eq!(lookup(Swarf, Cylinder, SolverOwned, XyzaTable), None);
    assert_eq!(lookup(Trace, Cylinder, SolverOwned, Xyz), None);
    assert_eq!(lookup(Trace, Plane, SolverOwned, XyzacTableTable), None);
    assert_eq!(lookup(Facing, Cylinder, SolverOwned, XyzacTableTable), None);

    // Rotary strategies are observed only on their own cylinder cells.
    assert_eq!(
        lookup(WrappedPocket, Cylinder, SolverOwned, XyzaTable),
        Some(Pass)
    );
    assert_eq!(
        lookup(RotaryRough, Cylinder, SolverOwned, Xyz),
        Some(RefuseCode("plan.unreachable"))
    );
    assert_eq!(
        lookup(RotaryFinish, Cylinder, Radial, XyzacTableTable),
        Some(Pass)
    );
    assert!(matches!(
        lookup(RotaryFinish, Cylinder, Radial, Xyz),
        Some(Modes(_))
    ));
    assert_eq!(lookup(WrappedTrace, Cylinder, Fixed, XyzaTable), None);
    assert_eq!(lookup(RotaryFinish, Plane, LeadLean, Xyz), None);
}

#[test]
fn lookup_returns_every_claim() {
    for &strategy in Strategy::ALL {
        for &(chart, axis, machine, expect) in strategy.claims() {
            assert_eq!(strategy.lookup((chart, axis, machine)), Some(expect));
        }
    }
}
