//! Check the app's library capability metadata against the gate's coupon claims.

use std::collections::HashSet;

use chipwise_cam::spec::{AxisMode as Axis, ChartKind, Machine, OpKind, specs};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Strategy {
    Facing,
    Contour,
    StockContour,
    Trace,
    Holes,
    Floor,
    Wall,
    Chamfer,
    Parallel,
    Waterline,
    Scallop,
    Rest,
    RestRough,
    Pencil,
    Swarf,
}

// Mirrors the gate's claim type: a refusal names its exact typed code.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Pass,
    RefuseCode(&'static str),
}

type Claim = (Strategy, ChartKind, Axis, &'static str, Expect);

const XYZ: &str = "xyz";
const XYZA: &str = "xyza-table";
const XYZAC: &str = "xyzac-table-table";

#[path = "../../chipwise-gate/tests/matrix/claims.rs"]
mod claims;

#[test]
fn specs_match_their_library_rows() {
    use Strategy::*;

    let mut represented_rows = HashSet::new();
    for spec in specs() {
        let row = match spec.native_kind {
            OpKind::Facing => Facing,
            OpKind::ParallelFinish => Parallel,
            OpKind::WaterlineFinish => Waterline,
            OpKind::SwarfFinish => Swarf,
            OpKind::ScallopFinish => Scallop,
            OpKind::FlatFinish => Floor,
            OpKind::OutsideProfile => Contour,
            OpKind::Spot
            | OpKind::Tap
            | OpKind::Drilling
            | OpKind::Reaming
            | OpKind::Holes
            | OpKind::Counterbore
            | OpKind::Thread
            | OpKind::Bore => Holes,
            OpKind::WallFinish => Wall,
            OpKind::EdgeChamfer => Chamfer,
            OpKind::Rest => Rest,
            OpKind::RestRough => RestRough,
            OpKind::Pencil => Pencil,
            OpKind::Trace => Trace,
            OpKind::Roughing
            | OpKind::Slot
            | OpKind::WrappedPocket
            | OpKind::RotaryFinish
            | OpKind::RotaryRough
            | OpKind::WrappedTrace
            | OpKind::SteepShallowFinish => {
                assert_eq!(spec.capabilities.library, None);
                assert!(spec.capabilities.supported.is_empty());
                continue;
            }
        };
        represented_rows.insert(row);
        let library = format!("{row:?}");
        assert_eq!(
            spec.capabilities.library,
            Some(library.as_str()),
            "{}",
            spec.native_kind
        );
        let expected: HashSet<_> = claims::CLAIMS
            .iter()
            .filter(|&&(strategy, _, _, _, expect)| strategy == row && expect == Expect::Pass)
            .map(|&(_, chart, axis, machine, _)| {
                let machine = match machine {
                    XYZ => Machine::Xyz,
                    XYZA => Machine::XyzaTable,
                    XYZAC => Machine::XyzacTableTable,
                    other => panic!("Unknown gate matrix machine {other}"),
                };
                (chart, axis, machine)
            })
            .collect();
        let supported = spec.capabilities.supported;
        let actual: HashSet<_> = supported.iter().copied().collect();
        assert_eq!(
            actual.len(),
            supported.len(),
            "duplicate cells for {}",
            spec.native_kind
        );
        assert_eq!(actual, expected, "{}", spec.native_kind);
    }
    for &(strategy, chart, axis, machine, expect) in claims::CLAIMS {
        if axis == Axis::SolverOwned && expect == Expect::Pass {
            assert!(
                represented_rows.contains(&strategy),
                "solver-owned gate claim has no library spec for {strategy:?} on {chart:?}/{machine}",
            );
        }
    }
}
