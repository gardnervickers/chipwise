//! A part a host builds from its own exact geometry, with its own face ids.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, Plan, PlanControl,
    brep::{Curve, PartBuilder, Surface, Use},
    job::{FaceReference, OperationTargets, Setup},
};

const X: [f64; 3] = [1., 0., 0.];
const Y: [f64; 3] = [0., 1., 0.];
const Z: [f64; 3] = [0., 0., 1.];
const DOWN: [f64; 3] = [0., 0., -1.];

/// A 40 x 30 x 10 plate with an 8 mm hole through its middle, named the
/// way a CAD host might name its faces.
fn plate_with_hole(reverse_faces: bool) -> Part {
    plate_with_named_top(reverse_faces, "Face<top>")
}

fn plate_with_named_top(reverse_faces: bool, top: &str) -> Part {
    let (a, b, c, r) = (40., 30., 10., 4.);
    let mut part = PartBuilder::new();
    let corner: Vec<_> = (0..8)
        .map(|i| {
            part.vertex([
                if i & 1 == 1 { a } else { 0. },
                if i & 2 == 2 { b } else { 0. },
                if i & 4 == 4 { c } else { 0. },
            ])
        })
        .collect();
    let mut line = |from: usize, to: usize| part.edge(Curve::Line, corner[from], corner[to]);
    let [x0, x1, x2, x3, y0, y1, y2, y3, z0, z1, z2, z3] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ]
    .map(|(from, to)| line(from, to).unwrap());
    let top_rim = part.vertex([a / 2. + r, b / 2., c]);
    let bottom_rim = part.vertex([a / 2. + r, b / 2., 0.]);
    let circle = |z| Curve::Circle {
        center: [a / 2., b / 2., z],
        axis: Z,
        x: X,
        radius: r,
    };
    let top_circle = part.edge(circle(c), top_rim, top_rim).unwrap();
    let bottom_circle = part.edge(circle(0.), bottom_rim, bottom_rim).unwrap();
    let seam = part.edge(Curve::Line, bottom_rim, top_rim).unwrap();
    let (f, rv) = (Use::forward, Use::reverse);
    let plane = |origin, normal, x| Surface::Plane { origin, normal, x };
    let mut faces: [(&str, Surface, bool, Vec<Vec<Use>>); 7] = [
        (
            "Face<bottom>",
            plane([0., 0., 0.], DOWN, X),
            false,
            vec![vec![f(y0), f(x1), rv(y1), rv(x0)], vec![f(bottom_circle)]],
        ),
        (
            top,
            plane([0., 0., c], Z, X),
            false,
            vec![vec![f(x2), f(y3), rv(x3), rv(y2)], vec![rv(top_circle)]],
        ),
        (
            "Face<front>",
            plane([0., 0., 0.], [0., -1., 0.], X),
            false,
            vec![vec![f(x0), f(z1), rv(x2), rv(z0)]],
        ),
        (
            "Face<back>",
            plane([0., b, 0.], Y, X),
            false,
            vec![vec![f(z2), f(x3), rv(z3), rv(x1)]],
        ),
        (
            "Face<left>",
            plane([0., 0., 0.], [-1., 0., 0.], Y),
            false,
            vec![vec![f(z0), f(y2), rv(z2), rv(y0)]],
        ),
        (
            "Face<right>",
            plane([a, 0., 0.], X, Y),
            false,
            vec![vec![f(y1), f(z3), rv(y3), rv(z1)]],
        ),
        (
            "Face<hole>",
            Surface::Cylinder {
                origin: [a / 2., b / 2., 0.],
                axis: Z,
                x: X,
                radius: r,
            },
            true,
            vec![vec![f(seam), f(top_circle), rv(seam), rv(bottom_circle)]],
        ),
    ];
    if reverse_faces {
        faces.reverse();
    }
    for (id, surface, reversed, loops) in faces {
        let loops: Vec<&[Use]> = loops.iter().map(Vec::as_slice).collect();
        part.face(id, surface, reversed, &loops).unwrap();
    }
    part.build("plate").unwrap()
}

#[test]
fn a_built_part_keeps_the_host_face_ids_and_its_hole_is_recognized() {
    let part = plate_with_hole(false);
    let bounds = part.bounds();
    assert_eq!((bounds.min, bounds.max), ([0., 0., 0.], [40., 30., 10.]));
    let hole = part.face_index("Face<hole>").unwrap();
    assert_eq!(part.host_face_id(hole), Some("Face<hole>"));
    let faces = part.inner().analysis["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 7);
    assert_eq!(faces[hole]["kind"], "cylinder", "{}", faces[hole]);
    let top = part.face_index("Face<top>").unwrap();
    assert_eq!(faces[top]["direction"], serde_json::json!([0., 0., 1.]));
    let features = part.inner().analysis["features"].as_array().unwrap();
    assert!(
        features.iter().any(|feature| feature["faces"]
            .as_array()
            .is_some_and(|faces| faces.iter().any(|face| face.as_u64() == Some(hole as u64)))),
        "{features:#?}"
    );
}

#[test]
fn the_same_geometry_names_the_same_part() {
    assert_eq!(
        plate_with_hole(false).sha256(),
        plate_with_hole(false).sha256()
    );
}

fn document_with_picks(
    part: Part,
    kind: &str,
    targets: OperationTargets,
) -> (Document, String, String) {
    let setup = Setup::default();
    let setup_id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        ..Job::default()
    };
    let operation = job
        .add_operation(
            kind,
            &setup_id,
            targets,
            None,
            [("tool".into(), serde_json::json!("em4"))]
                .into_iter()
                .collect(),
        )
        .unwrap();
    let document = Document::new(part, job);
    // Exercise the saved authored reference, as well as the in-memory type.
    let document = Document::load(document.part().clone(), &document.save()).unwrap();
    (document, setup_id, operation)
}

fn plan_picks(part: Part, kind: &str, targets: OperationTargets) -> (Plan, String, String) {
    let (document, setup_id, operation) = document_with_picks(part, kind, targets);
    let plan = Engine::new(EngineOptions::default())
        .plan(&document, &PlanControl::default())
        .unwrap();
    (plan, setup_id, operation)
}

fn outcome<'a>(plan: &'a Plan, operation: &str) -> &'a serde_json::Value {
    plan.planned()
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == operation)
        .unwrap()
}

#[test]
fn a_host_face_pick_follows_the_face_when_import_order_changes() {
    let first = plate_with_hole(false);
    let old_index = first.face_index("Face<top>").unwrap();
    let reference = first.face_reference(old_index).unwrap();
    assert_eq!(reference, FaceReference::Host("Face<top>".into()));

    let reordered = plate_with_hole(true);
    let new_index = reordered.face_index("Face<top>").unwrap();
    assert_ne!(old_index, new_index);
    assert_eq!(reordered.face_reference(new_index), Some(reference.clone()));
    let (plan, setup, op) = plan_picks(
        reordered.clone(),
        "facing",
        OperationTargets {
            face_references: vec![reference.clone()],
            ..Default::default()
        },
    );
    assert_eq!(
        outcome(&plan, &op)["status"],
        "planned",
        "{}",
        outcome(&plan, &op)
    );
    assert!(plan.toolpaths(&setup).iter().any(|path| path.op.0 == op));

    // An additional missing pick makes the selection unresolved even though
    // the first face remains present and the operation could face it alone.
    let (plan, setup, op) = plan_picks(
        reordered,
        "facing",
        OperationTargets {
            face_references: vec![reference, FaceReference::Host("deleted".into())],
            ..Default::default()
        },
    );
    let result = outcome(&plan, &op);
    assert_eq!(result["status"], "refused", "{result}");
    assert!(
        result["reason"].as_str().unwrap().contains("unresolved"),
        "{result}"
    );
    assert!(plan.toolpaths(&setup).iter().all(|path| path.op.0 != op));
}

#[test]
fn a_step_edge_pick_is_bound_to_its_import_snapshot() {
    let bytes = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");
    let part = Part::from_step(bytes).unwrap();
    let (slot, pick) = part.inner().mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            let values = edge.as_array().unwrap();
            values.len() == 6 && values[2] == 10.0 && values[5] == 10.0
        })
        .find_map(|(index, _)| {
            part.edge_reference(index)
                .map(|reference| (index, reference))
        })
        .expect("a straight edge at the top of the STEP plate");
    let (selected, setup, op) = plan_picks(
        part.clone(),
        "trace",
        OperationTargets {
            edge_references: vec![pick.clone()],
            ..Default::default()
        },
    );
    let (legacy, _, legacy_op) = plan_picks(
        part,
        "trace",
        OperationTargets {
            edges: vec![slot.to_string()],
            ..Default::default()
        },
    );
    let chosen = outcome(&selected, &op);
    assert_eq!(chosen["status"], "planned", "{chosen}");
    let path = |plan: &Plan, op: &str| {
        serde_json::to_value(
            &plan
                .toolpaths(&setup)
                .iter()
                .find(|path| path.op.0 == op)
                .unwrap()
                .spans,
        )
        .unwrap()
    };
    assert_eq!(path(&selected, &op), path(&legacy, &legacy_op));
    let changed = [bytes.as_slice(), b"\n"].concat();
    let changed = Part::from_step(&changed).unwrap();
    let (plan, setup, op) = plan_picks(
        changed,
        "trace",
        OperationTargets {
            edge_references: vec![pick],
            ..Default::default()
        },
    );
    let result = outcome(&plan, &op);
    assert_eq!(result["status"], "refused", "{result}");
    assert!(
        result["reason"]
            .as_str()
            .unwrap()
            .contains("edge is unresolved"),
        "{result}"
    );
    assert!(plan.toolpaths(&setup).iter().all(|path| path.op.0 != op));
}

#[test]
fn warm_planning_rechecks_host_face_names_even_when_step_bytes_are_equal() {
    let part = plate_with_hole(false);
    let renamed = plate_with_named_top(false, "Face<replacement>");
    assert_eq!(renamed.sha256(), part.sha256());
    let reference = part
        .face_reference(part.face_index("Face<top>").unwrap())
        .unwrap();
    let (document, setup, op) = document_with_picks(
        part,
        "facing",
        OperationTargets {
            face_references: vec![reference],
            ..Default::default()
        },
    );
    let engine = Engine::new(EngineOptions::default());
    let original = engine.plan(&document, &PlanControl::default()).unwrap();
    assert_eq!(outcome(&original, &op)["status"], "planned");
    let renamed = Document::new(renamed, document.job().clone());
    let warm = engine.plan(&renamed, &PlanControl::default()).unwrap();
    let cold = Engine::new(EngineOptions::default())
        .plan(&renamed, &PlanControl::default())
        .unwrap();
    assert_eq!(outcome(&warm, &op), outcome(&cold, &op));
    assert_eq!(outcome(&warm, &op)["status"], "refused");
    assert!(warm.toolpaths(&setup).iter().all(|path| path.op.0 != op));
}
