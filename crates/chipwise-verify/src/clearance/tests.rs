use chipwise_contact::clearance::ObstacleKind;
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
use chipwise_kinematics::{IDENTITY, Xyz};
use chipwise_sim::motion::JointMove;

use super::*;

const TOLERANCE: f64 = 0.01;

/// A closed box with outward faces.
fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let corner = |i: u32| {
        Point3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        )
    };
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles: Vec<_> = quads
        .iter()
        .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
        .collect();
    let tags = vec![FaceId(1); triangles.len()];
    let faces = vec![FaceInfo {
        id: FaceId(1),
        hint: SurfaceHint::Freeform,
    }];
    TriMesh::new(
        (0..8).map(corner).collect(),
        triangles,
        tags,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

/// A 6 mm flat endmill, 20 mm long below a 20 mm wide holder.
fn assembly() -> Assembly {
    serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Flat { diameter: 6.0 }, 10.0).unwrap(),
        "geometry": {
            "stickout": 20.0, "shank_diameter": 6.0, "neck": null,
            "gauge_length": null, "spindle_nose": null
        },
        "holder": {
            "id": "holder", "name": "Holder",
            "segments": [{"lower_diameter": 20.0, "upper_diameter": 20.0, "height": 30.0}]
        }
    }))
    .unwrap()
}

/// A clamp 10 mm tall standing on Z0 between X 40 and 50.
fn clamp() -> TriMesh {
    box_mesh(Point3::new(40.0, -10.0, 0.0), Point3::new(50.0, 10.0, 10.0))
}

fn scene(clamp: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh("clamp", ObstacleKind::Fixture, clamp, 0.0)
        .unwrap();
    scene
}

fn options() -> SweepOptions {
    SweepOptions {
        tolerance: TOLERANCE,
        ..SweepOptions::default()
    }
}

/// A pass along X at height `z`, as the controller decodes it.
fn pass(z: f64, line: usize, op: usize, t0: f64) -> JointMove {
    let mut movement = JointMove::new(
        MoveKind::Linear,
        [0.0, 0.0, z, 0.0, 0.0, 0.0],
        [100.0, 0.0, z, 0.0, 0.0, 0.0],
        t0,
        t0 + 10.0,
    );
    movement.tool = Some(0);
    movement.op = Some(op);
    movement.line = line;
    movement.source = Some(MoveSource { span: 2, index: 5 });
    movement
}

fn same(pose: Pose) -> Pose {
    pose
}

fn context(ops: &[String]) -> Context<'_> {
    Context {
        setup: Some("top"),
        ops,
        tolerance: 0.05,
        mesh_deflection: 0.0,
        excess: false,
    }
}

#[test]
fn a_straight_move_is_one_chord_and_other_tools_are_left_out() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let mut other = pass(30.0, 9, 0, 10.0);
    other.tool = Some(1);
    let moves = [pass(30.0, 7, 0, 0.0), other];
    let chords = chords(&machine, &moves, 0, 1.0, &same).unwrap();
    assert_eq!(chords.len(), 1);
    let chord = &chords[0];
    assert_eq!(chord.from.tip, Point3::new(0.0, 0.0, 30.0));
    assert_eq!(chord.to.tip, Point3::new(100.0, 0.0, 30.0));
    assert_eq!((chord.line, chord.op), (7, Some(0)));
    assert_eq!((chord.t0, chord.t1), (0.0, 10.0));
    assert_eq!(chord.bound_mm, 0.0);

    // The bodies' frame may differ from the replay's.
    let lifted = |pose: Pose| Pose {
        tip: [pose.tip[0], pose.tip[1], pose.tip[2] + 5.0],
        ..pose
    };
    let chords = super::chords(&machine, &moves, 0, 1.0, &lifted).unwrap();
    assert_eq!(chords[0].from.tip.z, 35.0);
}

#[test]
fn the_cutter_through_a_clamp_is_a_located_fixture_contact() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let clamp = clamp();
    let scene = scene(&clamp);
    let assembly = assembly();
    // Tip at Z5 runs through the clamp; tip at Z40 clears it and the holder.
    let moves = [pass(40.0, 7, 0, 0.0), pass(5.0, 8, 1, 10.0)];
    let chords = chords(&machine, &moves, 0, 1.0, &same).unwrap();
    let contacts = sweep_scene(&scene, &assembly, &chords, options(), None).unwrap();
    assert_eq!(contacts.len(), 1, "{contacts:#?}");
    let contact = &contacts[0];
    assert_eq!(contact.chord, 1);
    let (fixture, component) = contact.witness.clone().unwrap();
    assert_eq!(fixture, "clamp");
    assert_eq!(component, ComponentKind::Cutter);
    // The witness is on the clamp, at a time the 3 mm cutter overlaps it:
    // tip X 37 to 53 on a pass that takes 10 s for 100 mm from t = 10.
    assert!((39.9..=50.1).contains(&contact.point.x), "{contact:?}");
    let time = contact.time(&chords[1]);
    assert!((13.6..=15.4).contains(&time), "{time}");

    let ops = vec!["face".to_owned(), "slot".to_owned()];
    let findings = fixture_findings(&chords, &contacts, &context(&ops));
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding.code, FIXTURE_CONTACT);
    assert_eq!(
        (finding.class, finding.severity),
        (Class::Collision, Severity::Error)
    );
    assert!(finding.blocks_post() && finding.dangerous());
    assert_eq!(finding.setup.as_deref(), Some("top"));
    assert_eq!(finding.op.as_deref(), Some("slot"));
    assert_eq!(finding.line, Some(8));
    assert_eq!(finding.source, Some(Span { span: 2, index: 5 }));
    assert_eq!(finding.tool_part, Some(ToolPart::Cutter));
    assert_eq!(finding.body, Some(Body::Fixture("clamp".into())));
    assert_eq!(finding.at.unwrap().frame, Frame::Part);
    assert_eq!(finding.text(), "Cutter contacts fixture 'clamp'");
}

#[test]
fn the_holder_over_a_clamp_is_found_though_the_cutter_clears_it() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let clamp = clamp();
    let scene = scene(&clamp);
    let assembly = assembly();
    // Off to the side by 8 mm: the 3 mm cutter radius clears the clamp's
    // Y 10 face, the 10 mm holder radius does not once the tip is low
    // enough to bring the holder (20 mm up the tool) below the clamp's top.
    let mut low = pass(-12.0, 7, 0, 0.0);
    low.from[1] = 18.0;
    low.to[1] = 18.0;
    let chords = chords(&machine, &[low], 0, 1.0, &same).unwrap();
    let contacts = sweep_scene(&scene, &assembly, &chords, options(), None).unwrap();
    assert_eq!(contacts.len(), 1, "{contacts:#?}");
    assert_eq!(
        contacts[0].witness.as_ref().unwrap().1,
        ComponentKind::Holder
    );
    let ops = vec!["face".to_owned()];
    let findings = fixture_findings(&chords, &contacts, &context(&ops));
    assert_eq!(findings[0].tool_part, Some(ToolPart::Holder));
    assert_eq!(findings[0].text(), "Holder contacts fixture 'clamp'");
}

#[test]
fn bounds_reject_far_chords_without_changing_the_result() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let clamp = clamp();
    let scene = scene(&clamp);
    let assembly = assembly();
    let moves = [pass(40.0, 7, 0, 0.0), pass(5.0, 8, 1, 10.0)];
    let chords = chords(&machine, &moves, 0, 1.0, &same).unwrap();
    let bounds = [clamp.bounds()];
    let bands = assembly.bounding_cylinders();
    let swept = sweep_scene(&scene, &assembly, &chords, options(), None).unwrap();
    let filtered = sweep_scene(
        &scene,
        &assembly,
        &chords,
        options(),
        Some((&bounds, &bands)),
    )
    .unwrap();
    assert_eq!(swept, filtered);
    // The high pass alone is rejected by its bounds and sweeps nothing.
    let high = sweep_scene(
        &scene,
        &assembly,
        &chords[..1],
        options(),
        Some((&bounds, &bands)),
    )
    .unwrap();
    assert!(high.is_empty());
}

#[test]
fn a_run_of_chords_on_one_fixture_is_one_finding_per_operation() {
    let from = ToolPose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };
    let chord = |line: usize, op: usize| Chord {
        from,
        to: from,
        bound_mm: 0.0,
        t0: line as f64,
        t1: line as f64 + 1.0,
        line,
        op: Some(op),
        source: None,
    };
    let chords = [
        chord(1, 0),
        chord(2, 0),
        chord(3, 1),
        chord(4, 1),
        chord(5, 1),
    ];
    let hit = |chord: usize, fixture: &str| Contact {
        chord,
        s: 0.5,
        point: Point3::new(chord as f64, 0.0, 0.0),
        witness: Some((fixture.into(), ComponentKind::Holder)),
    };
    let unresolved = Contact {
        chord: 4,
        s: 0.5,
        point: Point3::ZERO,
        witness: None,
    };
    // Chords 0 and 1 in the first operation, chord 2 in the next, then a
    // gap, then an uncertified piece.
    let contacts = [
        hit(0, "clamp"),
        hit(1, "clamp"),
        hit(2, "clamp"),
        unresolved,
    ];
    let ops = vec!["face".to_owned(), "slot".to_owned()];
    let findings = fixture_findings(&chords, &contacts, &context(&ops));
    let summary: Vec<_> = findings
        .iter()
        .map(|finding| {
            (
                finding.op.as_deref().unwrap(),
                finding.code.as_str(),
                finding.at.unwrap().xyz[0],
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("face", "replay.fixture_contact", 0.0),
            ("slot", "replay.fixture_contact", 2.0),
            ("slot", "replay.fixture_clearance_unresolved", 0.0),
        ]
    );
    let unsure = &findings[2];
    assert_eq!(unsure.class, Class::Inconclusive);
    assert!(unsure.blocks_post() && !unsure.dangerous());
}

#[test]
fn a_machine_collision_names_the_body_and_times_the_witness() {
    let movement = pass(30.0, 12, 1, 100.0);
    let collision = |unresolved| MachineCollision {
        first: "Spindle head".into(),
        second: "clamp".into(),
        tip: Point3::new(25.0, 0.0, 30.0),
        fraction: 0.25,
        unresolved,
    };
    let ops = vec!["face".to_owned(), "slot".to_owned()];
    let hit = machine_finding(&collision(false), &movement, &context(&ops));
    assert_eq!(hit.code, MACHINE_COLLISION);
    assert_eq!(hit.class, Class::Collision);
    assert!(hit.dangerous());
    assert_eq!(hit.op.as_deref(), Some("slot"));
    assert_eq!(hit.line, Some(12));
    assert_eq!(hit.machine_part.as_deref(), Some("Spindle head"));
    assert_eq!(hit.at.unwrap().xyz, [25.0, 0.0, 30.0]);
    assert_eq!(hit.t, Some(movement.time_at(0.25)));
    assert_eq!(hit.text(), "Spindle head hits clamp");

    let unsure = machine_finding(&collision(true), &movement, &context(&ops));
    assert_eq!(unsure.code, MACHINE_CLEARANCE_UNRESOLVED);
    assert_eq!(unsure.class, Class::Inconclusive);
    assert!(unsure.blocks_post() && !unsure.dangerous());
}
