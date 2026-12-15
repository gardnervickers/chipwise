use chipwise_cam::engine::environment::fixture_meshes;
use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
use chipwise_finding::{Body, Severity, Span};
use chipwise_kinematics::{IDENTITY, Pose, Xyz};
use chipwise_sim::motion::{JointMove, MoveKind, MoveSource};
use chipwise_verify::Context;
use serde_json::json;

use super::*;

const SETUP: Frame = Frame {
    origin: [0.; 3],
    rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
};

fn assembly() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 6. }, 10.).unwrap(),
        AssemblyGeometry {
            stickout: 20.,
            shank_diameter: 6.,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn fixtures(frame: Frame, boxes: serde_json::Value) -> Vec<ResolvedFixture> {
    fixture_meshes(
        &json!({
            "origin_model": frame.origin, "rotation": frame.rows,
            "incoming_stock": {"min":[0.,-10.,0.], "max":[100.,10.,10.]},
            "fixtures": boxes,
        }),
        &["cut", "other", "free"],
    )
    .unwrap()
}

fn pass(frame: Frame, z: [f64; 2], op: Option<usize>, line: usize, bound: f64) -> Chord {
    let mut movement = JointMove::new(
        MoveKind::Linear,
        [0., 0., z[0], 0., 0., 0.],
        [100., 0., z[1], 0., 0., 0.],
        line as f64,
        line as f64 + 1.,
    );
    movement.tool = Some(0);
    movement.op = op;
    movement.line = line;
    movement.source = Some(MoveSource {
        span: 2,
        index: line as u32 + 5,
    });
    movement.blend_mm = bound;
    let machine = Xyz::new(IDENTITY).unwrap();
    clearance::chords(&machine, &[movement], 0, 2., &|pose| Pose {
        tip: frame.model(pose.tip),
        axis: frame.model_direction(pose.axis),
    })
    .unwrap()[0]
}

fn options(margin: f64) -> SweepOptions {
    SweepOptions {
        tolerance: super::super::CLEARANCE_TOLERANCE_MM,
        required_margin: margin,
        ..SweepOptions::default()
    }
}

fn check(
    frame: Frame,
    boxes: &[ResolvedFixture],
    chords: &[Chord],
    margin: f64,
) -> Vec<chipwise_finding::Finding> {
    let context = Context {
        setup: Some("side"),
        ops: &["cut".into(), "other".into(), "free".into()],
        tolerance: 0.05,
        mesh_deflection: 0.,
        excess: false,
    };
    let contacts = sweep(
        boxes,
        &assembly(),
        chords,
        options(margin),
        &frame,
        context.ops,
        &AtomicBool::new(false),
    )
    .unwrap();
    clearance::fixture_findings(chords, &contacts, &context)
}

#[test]
fn inactive_witness_cannot_hide_an_applicable_clamp() {
    let boxes = fixtures(
        SETUP,
        json!([
            {"id":"removed", "min":[40.,-10.,0.], "max":[60.,10.,12.], "appliesTo":["other"]},
            {"id":"in place", "min":[75.,-10.,0.], "max":[85.,10.,7.], "appliesTo":["cut"]},
        ]),
    );
    let cut = pass(SETUP, [3.; 2], Some(0), 17, 0.);
    // A sweep with both bodies returns a single, inapplicable witness.
    let mut all = ClearanceScene::new();
    for fixture in &boxes {
        all.add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.)
            .unwrap();
    }
    let unscoped = clearance::sweep_scene(&all, &assembly(), &[cut], options(0.), None).unwrap();
    assert_eq!(unscoped.len(), 1);
    assert_eq!(unscoped[0].witness.as_ref().unwrap().0, "removed");

    let free = pass(SETUP, [3.; 2], Some(2), 18, 0.);
    let again = pass(SETUP, [3.; 2], Some(0), 19, 0.);
    let other = pass(SETUP, [3.; 2], Some(1), 20, 0.);
    let found = check(SETUP, &boxes, &[cut, free, again, other], 0.);
    assert_eq!(found.len(), 3, "{found:?}");
    for (index, op, name, line) in [
        (0, "cut", "in place", 17),
        (1, "cut", "in place", 19),
        (2, "other", "removed", 20),
    ] {
        let f = &found[index];
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(f.body, Some(Body::Fixture(name.into())));
        assert_eq!(f.setup.as_deref(), Some("side"));
        assert_eq!(f.op.as_deref(), Some(op));
        assert_eq!(f.line, Some(line));
        assert_eq!(
            f.source,
            Some(Span {
                span: 2,
                index: line as u32 + 5
            })
        );
        assert!((line as f64..=line as f64 + 1.).contains(&f.t.unwrap()));
    }
    assert!(check(SETUP, &boxes, &[free], 0.).is_empty());
    for unknown in [None, Some(99)] {
        let movement = Chord {
            op: unknown,
            ..free
        };
        let found = check(SETUP, &boxes, &[movement], 0.);
        assert_eq!(found[0].body, Some(Body::Fixture("removed".into())));
        assert_eq!(found[0].op, None);
    }
}

#[test]
fn turned_support_allows_touch_and_rejects_penetration_within_the_relief() {
    let frame = Frame {
        origin: [11., 27., -38.],
        rows: [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
    };
    let boxes = fixtures(
        frame,
        json!([
            {"id":"seat", "min":[-5.,-10.,-2.], "max":[105.,10.,0.], "appliesTo":["cut"]},
            {"id":"lower", "min":[-5.,-10.,-5.], "max":[105.,10.,-2.], "appliesTo":"all"},
        ]),
    );
    let touch = pass(frame, [0.; 2], Some(0), 1, 0.);
    let down = pass(frame, [0., -0.035], Some(0), 2, 0.);
    let up = pass(frame, [-0.035, 0.], Some(0), 4, 0.);
    let free = pass(frame, [-2.; 2], Some(1), 5, 0.);
    let found = check(frame, &boxes, &[touch, down, touch, up, free], 0.);
    assert_eq!(found.len(), 2, "{found:?}");
    for (f, line) in found.iter().zip([2, 4]) {
        assert_eq!(f.line, Some(line));
        assert_eq!(f.body, Some(Body::Fixture("seat".into())));
        assert_eq!(f.severity, Severity::Error);
    }
    let blend = pass(frame, [0.01; 2], Some(0), 6, 0.04);
    let margin = pass(frame, [0.02; 2], Some(0), 7, 0.);
    for (chord, required) in [(blend, 0.), (margin, 0.05)] {
        let found = check(frame, &boxes, &[chord], required);
        assert_eq!(found[0].body, Some(Body::Fixture("seat".into())));
    }
    let mut turned = touch;
    let up = touch.from.axis;
    turned.to.axis = Unit3::new(chipwise_geom::Vec3::new(1., 0.1, 0.)).unwrap();
    assert_eq!(floor(&turned, &frame, up), f64::NEG_INFINITY);
    std::mem::swap(&mut turned.from, &mut turned.to);
    assert_eq!(floor(&turned, &frame, up), f64::NEG_INFINITY);
}

#[test]
fn identical_lowering_mesh_does_not_hide_a_physical_vise_base() {
    use chipwise_cam::traces::input_key;

    let base = fixture_meshes(
        &json!({
            "origin_model": SETUP.origin, "rotation": SETUP.rows,
            "incoming_stock": {"min":[0.,-10.,0.], "max":[100.,10.,10.]},
            "vise":{"underStockClearance": 2.}
        }),
        &["cut"],
    )
    .unwrap();
    let mesh = &base[0].mesh;
    // The same lowered geometry could have come from an ordinary box
    // whose real top is below the tool, without any numerical relief.
    let plain = fixture_meshes(
        &json!({
            "origin_model": SETUP.origin, "rotation": SETUP.rows,
            "fixtures":[{"id":base[0].name,"min":mesh.bounds().min.to_array(),
                "max":mesh.bounds().max.to_array(),"appliesTo":"all"}]
        }),
        &["cut"],
    )
    .unwrap();
    assert_eq!(mesh, &plain[0].mesh);
    assert_ne!(
        input_key(&check_inputs(&base)).unwrap(),
        input_key(&check_inputs(&plain)).unwrap()
    );
    let below = pass(SETUP, [-2.03; 2], Some(0), 23, 0.);
    assert!(check(SETUP, &plain, &[below], 0.).is_empty());
    let found = check(SETUP, &base, &[below], 0.);
    assert_eq!(found[0].body, Some(Body::Fixture(base[0].name.clone())));
}
