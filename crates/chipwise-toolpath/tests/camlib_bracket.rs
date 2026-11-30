#![cfg(feature = "camlib")]

use camlib::motion::{Event, WorkFrame};
use chipwise_toolpath::{CycleKind, Span, ValidateOptions, from_camlib};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    frame: WorkFrame,
    events: Vec<Event>,
}

#[test]
fn real_bracket_operations_convert_and_validate() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/camlib/bracket.json")).unwrap();
    let toolpaths = from_camlib(&fixture.events, &fixture.frame).unwrap();
    let [drill, pocket, contour] = toolpaths.as_slice() else {
        panic!("expected three operation runs, got {}", toolpaths.len());
    };
    assert_eq!(drill.op.0, "top-holes-33937eacb67c3637");
    assert_eq!(pocket.op.0, "top-slot-78f234ceb06d9593");
    assert_eq!(contour.op.0, "top-outside_profile-a4505e7fe97c2e80");

    let opts = ValidateOptions::default();
    for toolpath in &toolpaths {
        toolpath
            .validate(&opts)
            .unwrap_or_else(|errors| panic!("{:?}: {errors:?}", toolpath.op));
    }

    let drill_spans: Vec<_> = drill
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::Cycle { cycle, holes, .. } if cycle.kind == CycleKind::Peck => Some(holes),
            _ => None,
        })
        .collect();
    // The first source cycle enters from Z10 but returns to R1 (work Z).
    // The importer preserves that approach explicitly and joins the two
    // compatible cycles at the actual return level.
    let [holes] = drill_spans.as_slice() else {
        panic!("expected one span for both peck cycles");
    };
    assert_eq!(holes.len(), 2);
    assert_eq!(holes[0].retract, 0.0);
    assert_eq!(holes[0].top.to_array(), [-30.0, -25.0, 27.0]);
    assert_eq!(holes[1].top.to_array(), [10.0, -25.0, 27.0]);

    for (path, tag, count) in [(pocket, "helix", 30), (contour, "arc", 20)] {
        let curves = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|movement| serde_json::to_value(movement.curve).unwrap()[tag].is_object())
            .count();
        assert_eq!(curves, count, "{:?}", path.op);
    }

    assert_eq!(
        drill.start_pose().unwrap().tip.to_array(),
        [-62.0, -42.0, 37.0]
    );
}
