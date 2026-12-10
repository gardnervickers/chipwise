//! Check the app's library capability metadata against the gate's coupon claims.

use std::collections::HashSet;

use chipwise_cam::spec::{AxisMode as Axis, ChartKind, Machine, OpKind, specs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Pass,
    Refuse,
    Gap(&'static str),
}

type Claim = (Strategy, ChartKind, Axis, &'static str, Expect);

const XYZ: &str = "xyz";
const XYZA: &str = "xyza-table";
const XYZAC: &str = "xyzac-table-table";

const FIXED_AXIS_IGNORED: &str = "cutting axes depart from the requested Fixed axis";
const LEAD_LEAN_IGNORED: &str = "planner returned cuts without evaluating LeadLean";
const STOCK_CONTOUR_FALLBACK: &str = "stock contour silently drops roughing on a cylinder";

#[path = "../../chipwise-gate/tests/matrix/claims.rs"]
mod claims;

#[test]
fn specs_match_their_library_rows() {
    use Strategy::*;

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
}
