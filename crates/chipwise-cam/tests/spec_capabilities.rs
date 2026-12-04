//! Check the app's library capability metadata against the gate's coupon claims.

use std::collections::HashSet;

use chipwise_cam::spec::{AxisMode as Axis, ChartKind, Machine, specs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strategy {
    Facing,
    Adaptive,
    Pocket,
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
            "facing" => Facing,
            "roughing" => Adaptive,
            "parallel_finish" => Parallel,
            "waterline_finish" => Waterline,
            "swarf_finish" => Swarf,
            "scallop_finish" => Scallop,
            "flat_finish" => Floor,
            "outside_profile" => Contour,
            "spot" | "tap" | "drilling" | "reaming" | "holes" | "counterbore" | "thread"
            | "bore" => Holes,
            "wall_finish" => Wall,
            "edge_chamfer" => Chamfer,
            "rest" => Rest,
            "rest_rough" => RestRough,
            "pencil" => Pencil,
            "trace" => Trace,
            "slot" | "wrapped_pocket" | "rotary_finish" | "rotary_rough" | "wrapped_trace" => {
                assert_eq!(spec.capabilities.library, None);
                assert!(spec.capabilities.supported.is_empty());
                continue;
            }
            kind => panic!("Choose a library row for {kind}"),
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
