//! Adaptive Wavefront roughs along a tool axis off the part's X, Y and Z:
//! the angled-hole coupon roughed with the tool tilted 30° (#202).

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use chipwise_cam::{Job, Operation, spec::targets::ROUGHING};
use coupon::{Coupon, outcome};
use serde_json::json;

const ANGLED_HOLE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/angled-hole.step");
const ROUGH: &str = "3c1275d1-1008-407e-ba03-abb216640731";

#[test]
fn wavefront_roughs_along_a_tilted_tool_axis() {
    // A tilted operation needs a machine that holds the tool there. With no
    // vise, arrivals from outside the stock are not held off by its jaws.
    let job = Job {
        machine: "xyzac-table-table".into(),
        workholding: Some(serde_json::from_value(json!("none")).unwrap()),
        ..Default::default()
    };
    let coupon = Coupon::open_with(ANGLED_HOLE, job);
    let (sin, cos) = (30f64.to_radians().sin(), 30f64.to_radians().cos());
    let mut op = Operation {
        id: ROUGH.into(),
        setup: "top".into(),
        kind: ROUGHING.into(),
        targets: Some(Default::default()),
        orientation: Some(
            serde_json::from_value(json!({"kind": "tool_axis", "axis": [0.0, -sin, cos]})).unwrap(),
        ),
        ..Default::default()
    };
    op.overrides.insert("tool".into(), json!("em8"));
    // Few levels keep the test quick; the tilt is what it checks.
    op.overrides.insert("stepdown_mm".into(), json!(6.0));
    let planned = coupon.plan(vec![op]);
    let rough = outcome(&planned, ROUGH);
    assert_eq!(rough["status"], "planned", "{rough}");
    let program = &planned.programs[0];
    let path = program
        .toolpaths
        .iter()
        .find(|path| path.op.0 == ROUGH)
        .expect("the tilted roughing has a toolpath");
    let tilted = path.spans.iter().any(|span| match span {
        chipwise_toolpath::Span::ConstantAxis { axis, moves } => {
            !moves.is_empty() && (axis.get().to_array()[1] + sin).abs() < 1e-6
        }
        _ => false,
    });
    assert!(tilted, "it cuts along the tilted axis");
}
