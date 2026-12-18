//! Retained material across open and closed contours in the part frame.

use chipwise_cam::{GeometryChain, Job, Part, Planned, Planner, analyse_step};
use chipwise_geom::Point3;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::{Value, json};

// A 40 × 30 × 10 mm plate with a central hole, with no tabs in the STEP.
const PLATE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");

#[test]
fn window_and_opposed_cuts_leave_the_requested_bridges_in_the_blank() {
    let part = analyse_step(PLATE).unwrap();
    // Both operations in the rotary window have 0.25 mm of overlap.
    // A phase error on the opposite guide would cut through a bridge.
    let window =
        include_str!("../../../cam/acceptance/trials/parts/replays/window-tabs.chipwise.json");
    let opposed = include_str!(
        "../../../cam/acceptance/trials/parts/replays/rotary-window-tabs.chipwise.json"
    );
    let ends =
        include_str!("../../../cam/acceptance/trials/parts/replays/rotary-end-tabs.chipwise.json");
    for (file, expected, middle, closed) in [
        (window, 4, 1., true),
        (opposed, 5, 5., true),
        (ends, 4, 5., false),
    ] {
        let mut saved = serde_json::from_str::<Value>(file).unwrap();
        let job: Job = serde_json::from_value(saved["engine"].take()).unwrap();
        let planned = Planner::default()
            .plan_with_final_stock(&part, job)
            .unwrap();
        for op in &planned.job.operations {
            assert_eq!(op.status.as_deref(), Some("planned"), "{:?}", op.reason);
        }
        let stock = planned.committed_stock().unwrap();
        let occupied = |xy: Point3, z| stock.occupied(xy + Point3::Z * z).unwrap().inside;
        // Scan along the cutter centre lines, in model coordinates. A 4 mm
        // tool around this 40 × 30 plate traces X ±22 and Y ±17. Count
        // disjoint material intervals without assuming their placement.
        let mut count = 0;
        for (across, along, reach, length) in [
            (Point3::X, Point3::Y, 22., 15),
            (Point3::Y, Point3::X, 17., 20),
        ] {
            if !closed && across == Point3::Y {
                continue;
            }
            for sign in [-1., 1.] {
                let mut width = 0.;
                for i in -length * 4..=length * 4 {
                    let xy = across * (reach * sign) + along * (f64::from(i) / 4.);
                    let inside = occupied(xy, middle + 0.5);
                    assert_eq!(inside, occupied(xy, middle - 0.5), "{xy:?}");
                    assert!(!occupied(xy, middle + 1.6));
                    if middle > 1.6 {
                        assert!(!occupied(xy, middle - 1.6));
                    }
                    if inside {
                        width += 0.25;
                    } else if width > 0. {
                        assert!((2.5..=3.5).contains(&width), "width {width} at {xy:?}");
                        count += 1;
                        width = 0.;
                    }
                }
                assert_eq!(width, 0., "an uncut end is not a tab");
            }
        }
        assert_eq!(count, expected);
    }
}

const A0: &str = "43c571cb-bc85-4d51-b22f-dd0eadec2310";
const A90: &str = "7e52d663-abda-4e05-a5f9-3f1862ffc6dd";
const A270: &str = "694369e2-4bdc-4b5d-a377-47497d84848d";
const A180: &str = "9a290310-9f5c-45eb-a4c9-7765e5234017";

fn edge(part: &Part, y: f64, z: f64, reversed: bool) -> GeometryChain {
    let matches: Vec<_> = part.mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(index, _)| {
            let mut chain = GeometryChain {
                edges: vec![format!("edge-{index}")],
                ..Default::default()
            };
            let points = part.resolve_chain(&chain).ok()?;
            let a = points.first()?;
            let b = points.last()?;
            if !points.iter().all(|p| p[1] == y && p[2] == z) || (a[0] - b[0]).abs() != 40.0 {
                return None;
            }
            chain.reversed = (a[0] > b[0]) != reversed;
            Some(chain)
        })
        .collect();
    let [chain] = matches.try_into().expect("one straight exterior STEP edge");
    chain
}

fn operation(
    id: &str,
    angle: f64,
    chain: GeometryChain,
    tool: &str,
    bottom: Value,
    tabs: bool,
) -> Value {
    let mut op = json!({
        "id": id,
        "setup": "indexed",
        "kind": "outside_profile",
        "targets": {"chains": [chain]},
        "orientation": {"kind": "rotary", "a": angle},
        "overrides": {
            "tool": tool,
            "side": "outside",
            "tangential_extension_mm": 8.0,
            "multiple_depths": true,
            "stepdown_mm": 2.0
        }
    });
    if bottom.is_number() {
        op["overrides"]["floor_z_mm"] = bottom;
    } else {
        op["overrides"]["heights"] = json!({"bottom": bottom});
    }
    if tabs {
        op["overrides"]["tabs"] = json!({
            "plane": "center", "count": 2, "width": 3.0, "height": 2.0,
            "placement": "auto", "shape": "rectangle"
        });
    }
    op
}

fn plan(part: &Part, stock_above: f64, operations: [Value; 2]) -> Planned {
    let job: Job = serde_json::from_value(json!({
        "material": "aluminum",
        "machine": "xyza-table",
        "prefs": {"keepOperationOrder": true},
        "stock": {"kind":"relative","xMin":4.0,"xMax":4.0,"yMin":4.0,"yMax":0.0,
                  "zMin":1.0,"zMax":stock_above},
        "setups": [{
            "id": "indexed",
            "origin": {"z":"custom","custom":[0.0,0.0,5.0]},
            "rotary_axis": {"point":[0.0,0.0,5.0],"direction":[1.0,0.0,0.0]}
        }],
        "workholding": "none",
        "operations": operations
    }))
    .unwrap();
    Planner::default().plan_with_final_stock(part, job).unwrap()
}

fn top_bottom(part: &Part, tabs: bool) -> Planned {
    // The X rotary is at model Z5, separate from the blank centre Z6.
    // The floor requests overlap by 0.5 mm. The reversed A180 pick
    // keeps the cutter on the same physical side of the plate.
    plan(
        part,
        3.0,
        [
            operation(
                A0,
                0.0,
                edge(part, -15.0, 10.0, false),
                "em4",
                json!(0.75),
                tabs,
            ),
            operation(
                A180,
                180.0,
                edge(part, -15.0, 0.0, true),
                "em4",
                json!(-1.25),
                tabs,
            ),
        ],
    )
}

/// Lowest horizontal tool-centre traverse at a given model X on the slot
/// centreline. Heights compare in the physical direction of that cut.
fn cut_height(planned: &Planned, id: &str, angle: f64, up: Point3, at: Point3) -> f64 {
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(
        op.status.as_deref(),
        Some("planned"),
        "{id}: {:?}",
        op.reason
    );
    let [program] = planned.programs.as_slice() else {
        panic!("the cuts must use the same rotary setup");
    };
    near(program.rotary_indexes[id][3].rem_euclid(360.0), angle);
    let across = up.cross(Point3::X);
    let path = program
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap();
    let mut deepest = f64::INFINITY;
    for span in &path.spans {
        if let Span::ConstantAxis { axis, moves } = span {
            near(axis.get().dot(up), 1.0);
            for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                let start = motion.curve.start();
                let end = motion.curve.end();
                if (start - at).dot(across).abs() < 1e-4
                    && (end - at).dot(across).abs() < 1e-4
                    && (start - end).dot(up).abs() < 1e-4
                    && start.x.min(end.x) < at.x
                    && at.x < start.x.max(end.x)
                {
                    deepest = deepest.min((start - at).dot(up));
                }
            }
        }
    }
    assert!(deepest.is_finite(), "{id}: no profile traverse at {at:?}");
    deepest
}

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.01, "{actual} vs {expected}");
}

#[test]
fn opposed_open_contours_plan_against_one_blank() {
    let part = analyse_step(PLATE).unwrap();
    let planned = top_bottom(&part, false);
    for (id, angle, up) in [(A0, 0.0, Point3::Z), (A180, 180.0, -Point3::Z)] {
        for x in [-23.0, -10.0, 0.0, 10.0, 23.0] {
            near(
                cut_height(&planned, id, angle, up, Point3::new(x, -17.0, 6.0)),
                -0.25,
            );
        }
    }
}

#[test]
fn opposed_open_contours_leave_both_halves_of_the_same_tabs() {
    let part = analyse_step(PLATE).unwrap();
    let planned = top_bottom(&part, true);

    // The blank is Z[-1, 13]. Both cuts retain 1 mm above its centre Z6.
    check_tabs(
        &planned,
        [(A0, 0.0, Point3::Z), (A180, 180.0, -Point3::Z)],
        Point3::new(0.0, -17.0, 6.0),
        4.0,
    );
}

#[test]
fn chain_and_operation_travel_leave_the_same_automatic_sites() {
    let part = analyse_step(PLATE).unwrap();
    let mut upper = operation(
        A0,
        0.,
        edge(&part, -15., 10., false),
        "em4",
        json!(0.75),
        true,
    );
    // The top mixes local and common travel. The bottom uses the common
    // distance only. Neither the extra reach nor its asymmetry is material.
    upper["targets"]["chains"][0]["startExtension"] = json!(7.);
    upper["targets"]["chains"][0]["endExtension"] = json!(4.);
    upper["overrides"]["tangential_extension_mm"] = json!(2.);
    let lower = operation(
        A180,
        180.,
        edge(&part, -15., 0., true),
        "em4",
        json!(-1.25),
        true,
    );
    let planned = plan(&part, 3., [upper, lower]);
    check_tabs(
        &planned,
        [(A0, 0., Point3::Z), (A180, 180., -Point3::Z)],
        Point3::new(0., -17., 6.),
        4.,
    );
    // The selected STEP edge runs from X−20 to X+20. Verify both the
    // travel and its association with the authored ends after reversal.
    for x in [-28.7, 25.7] {
        near(
            cut_height(&planned, A0, 0., Point3::Z, Point3::new(x, -17., 6.)),
            -0.25,
        );
    }
}

#[test]
fn local_sides_and_offsets_follow_each_indexed_cutting_plane() {
    let part = analyse_step(PLATE).unwrap();
    let bottom = json!({"from":"stockCenter","offset":-0.25});
    // Both guides run along +X. Right in the first chart and left in the
    // other both point toward model +Z, even with a shared side override.
    let mut ops = [
        operation(
            A90,
            90.,
            edge(&part, 15., 10., false),
            "em6",
            bottom.clone(),
            true,
        ),
        operation(
            A270,
            270.,
            edge(&part, -15., 10., false),
            "em6",
            bottom,
            true,
        ),
    ];
    for (op, side) in ops.iter_mut().zip(["outside", "inside"]) {
        op["targets"]["chains"][0]["side"] = json!(side);
        op["targets"]["chains"][0]["offset"] = json!(0.5);
        op["overrides"]["tabs"]["placement"] = json!("spacing");
        op["overrides"]["tabs"]["spacing_mm"] = json!(20.);
    }
    let planned = plan(&part, 5., ops);
    check_tabs(
        &planned,
        [(A90, 90., Point3::Y), (A270, 270., -Point3::Y)],
        Point3::new(0., -2., 13.5),
        6.,
    );
}

#[test]
fn quarter_turn_contours_use_the_stock_centre_height_reference() {
    let part = analyse_step(PLATE).unwrap();
    let bottom = json!({"from":"stockCenter", "offset":-0.25});
    let planned = plan(
        &part,
        5.0,
        [
            operation(
                A90,
                90.0,
                edge(&part, 15.0, 10.0, false),
                "em6",
                bottom.clone(),
                true,
            ),
            operation(
                A270,
                270.0,
                edge(&part, -15.0, 10.0, true),
                "em6",
                bottom,
                true,
            ),
        ],
    );
    // In these views the original blank is Y[-19, 15], with bridge
    // material between Y-3 and Y-1. Both cutters run above the upper rim.
    check_tabs(
        &planned,
        [(A90, 90.0, Point3::Y), (A270, 270.0, -Point3::Y)],
        Point3::new(0.0, -2.0, 13.0),
        6.0,
    );
}

fn check_tabs(planned: &Planned, cuts: [(&str, f64, Point3); 2], centre: Point3, diameter: f64) {
    // The authored guide is 40 mm long. Two evenly spaced sites lie at its
    // quarter points, X = ±10, regardless of the 8 mm travel extensions.
    // Each tool-centre plateau is wider than the 3 mm material bridge
    // by the cutter diameter.
    for (id, angle, up) in cuts {
        let height = |x| cut_height(planned, id, angle, up, centre + Point3::X * x);
        let half_plateau = (3.0 + diameter) / 2.0;
        for tab in [-10.0, 10.0] {
            near(height(tab), 1.0);
            for side in [-1.0, 1.0] {
                near(height(tab + side * (half_plateau - 0.75)), 1.0);
                near(height(tab + side * (half_plateau + 0.75)), -0.25);
            }
        }
        for x in [-23.0, 0.0, 23.0] {
            near(height(x), -0.25);
        }
    }

    // Check removed and remaining material outside the part at the slot
    // centreline. Probe away from the analytic edges of each tab so the
    // discrete stock grid can represent the expected distinction.
    let stock = planned.committed_stock().unwrap();
    let up = cuts[0].2;
    let occupied = |x, height| {
        stock
            .occupied(centre + Point3::X * x + up * height)
            .unwrap()
            .inside
    };
    for tab in [-10.0, 10.0] {
        for x in [tab - 0.8, tab, tab + 0.8] {
            assert!(occupied(x, -0.5) && occupied(x, 0.5), "missing tab at X{x}");
            assert!(
                !occupied(x, -1.5) && !occupied(x, 1.5),
                "overheight at X{x}"
            );
        }
        for x in [tab - 2.2, tab + 2.2] {
            assert!(!occupied(x, 0.0), "wide tab at X{x}");
        }
    }
    for x in [-23.0, 0.0, 23.0] {
        assert!(!occupied(x, 0.0), "continuous web at X{x}");
    }
}
