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
    // A doubt with no contact found is a warning: it does not hold the
    // program. The contacts beside it do.
    let unsure = &findings[2];
    assert_eq!(unsure.class, Class::Inconclusive);
    assert_eq!(unsure.severity, Severity::Warning);
    assert!(!unsure.blocks_post() && !unsure.dangerous());
    assert!(findings[0].blocks_post() && findings[1].blocks_post());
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
    assert_eq!(unsure.severity, Severity::Warning);
    assert!(!unsure.blocks_post() && !unsure.dangerous());
    assert!(hit.blocks_post());
}

/// A 2 mm ball on a 10 mm flute, with no holder.
fn ball() -> Assembly {
    serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Ball { diameter: 2.0 }, 10.0).unwrap(),
        "geometry": {
            "stickout": 20.0, "shank_diameter": 2.0, "neck": null,
            "gauge_length": null, "spindle_nose": null
        },
        "holder": null
    }))
    .unwrap()
}

/// A block 10 x 10 mm whose top face is at Z5.
fn block() -> TriMesh {
    box_mesh(Point3::ZERO, Point3::new(10.0, 10.0, 5.0))
}

fn part_scene(block: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("part", block, 0.0, 0.0).unwrap();
    scene
}

/// A pass along X at Y5 with the ball's tip `depth` below the block's top.
fn dip(depth: f64, line: usize, op: usize) -> JointMove {
    let z = 5.0 - depth;
    let mut movement = JointMove::new(
        MoveKind::Linear,
        [-3.0, 5.0, z, 0.0, 0.0, 0.0],
        [13.0, 5.0, z, 0.0, 0.0, 0.0],
        0.0,
        16.0,
    );
    movement.tool = Some(0);
    movement.op = Some(op);
    movement.line = line;
    movement
}

#[test]
fn a_cut_deeper_than_tolerance_is_a_gouge_with_its_depth_and_a_shallower_one_is_not() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let block = block();
    let scene = part_scene(&block);
    let ball = ball();
    let tolerance = 0.05;
    // On the surface, inside the tolerance, and beyond it.
    for (depth, gouges) in [(0.0, false), (0.03, false), (0.08, true)] {
        let chords = chords(&machine, &[dip(depth, 21, 1)], 0, 1.0, &same).unwrap();
        let found = sweep_part(&scene, &ball, &chords, tolerance).unwrap();
        assert_eq!(!found.is_empty(), gouges, "{depth}: {found:#?}");
        if !gouges {
            continue;
        }
        let ops = vec!["rough".to_owned(), "surface".to_owned()];
        let context = Context {
            tolerance,
            ..context(&ops)
        };
        let findings = gouge_findings(&chords, &found, &context);
        assert_eq!(findings.len(), 1, "{findings:#?}");
        let finding = &findings[0];
        assert_eq!(finding.code, crate::code::GOUGE);
        assert_eq!(
            (finding.class, finding.severity),
            (Class::Gouge, Severity::Error)
        );
        assert!(finding.blocks_post() && finding.dangerous());
        assert_eq!(finding.op.as_deref(), Some("surface"));
        assert_eq!(finding.line, Some(21));
        assert_eq!(finding.tool_part, Some(ToolPart::Cutter));
        assert_eq!(finding.body, Some(Body::Part));
        assert_eq!(finding.limit, Some(tolerance));
        let observed = finding.observed.unwrap();
        assert!((observed - depth).abs() < 0.01, "{observed} for {depth}");
        let at = finding.at.unwrap();
        assert_eq!(at.frame, Frame::Part);
        assert!((at.xyz[2] - 5.0).abs() < 0.1, "{at:?}");
    }
}

/// An uncertain pass crosses a 2 mm bore at its midpoint and cuts
/// 0.08 mm below the face outside it. Supply the first sweep's uncertainty
/// directly so this test does not depend on an evaluation budget.
#[test]
fn a_midpoint_in_authorized_removal_cannot_clear_an_uncertain_pass() {
    use chipwise_geom::removal::RemovalCylinder;

    let machine = Xyz::new(IDENTITY).unwrap();
    let moves = [dip(0.08, 21, 0), dip(0.08, 22, 1)];
    let chords = chords(&machine, &moves, 0, 1.0, &same).unwrap();
    let ops = ["bore".to_owned(), "other".to_owned()];
    let context = context(&ops);
    let bore = RemovalCylinder::new(Point3::new(5., 5., 5.), Unit3::Z, 3., 1.).unwrap();
    let removal = RemovalVolumes::from_cylinders(vec![bore]);
    let midpoint = Point3::new(5., 5., 4.92);
    assert!(removal.contains(midpoint));
    let authorized = BTreeMap::from([(ops[0].clone(), removal)]);
    let uncertain = |chord| Gouge {
        chord,
        s: 0.5,
        point: midpoint,
        depth: None,
    };
    let check = |bare| {
        apply_authorized_removal(&block(), &ball(), &chords, bare, &authorized, &context).unwrap()
    };
    let gouges = check(vec![uncertain(0), uncertain(1)]);
    let findings = gouge_findings(&chords, &gouges, &context);
    assert_eq!(findings.len(), 2, "{findings:#?}");
    assert_eq!(findings[0].code, crate::code::GOUGE);
    assert_eq!(findings[0].line, Some(21));
    assert!(!authorized[&ops[0]].contains(gouges[0].point));
    assert!((findings[0].observed.unwrap() - 0.08).abs() < 0.01);
    assert!(findings[0].blocks_post());

    // The next operation has no authorization. Its unresolved interval
    // remains visible at the original line and does not hold a post.
    assert_eq!(findings[1].code, GOUGE_UNRESOLVED);
    assert_eq!(findings[1].line, Some(22));
    assert_eq!(findings[1].class, Class::Inconclusive);
    assert_eq!(findings[1].severity, Severity::Warning);
    assert!(!findings[1].blocks_post());

    // A measured witness inside the bore retains the original exemption.
    let confirmed = check(vec![Gouge {
        depth: Some(0.08),
        ..uncertain(0)
    }]);
    assert!(confirmed.is_empty());
}

/// A move the sweep cannot certify within its budget is swept again in
/// pieces of the same motion: a clear move is then certified clear, and a
/// gouge is still found with its depth (ux40 r2 S8).
#[test]
fn an_uncertified_move_is_certified_in_pieces_and_a_gouge_still_found() {
    let block = block();
    let scene = part_scene(&block);
    let ball = ball();
    let pose = |x: f64, z: f64| ToolPose {
        tip: Point3::new(x, 5.0, z),
        axis: Unit3::Z,
    };
    // A sweep allowed too few evaluations for the whole 16 mm pass.
    let options = SweepOptions {
        tolerance: 0.05,
        max_evaluations: 64,
        ..SweepOptions::default()
    };
    for (depth, gouges) in [(0.0, false), (0.08, true)] {
        let curve =
            LinearMove::for_gouge(pose(-3.0, 5.0 - depth), pose(13.0, 5.0 - depth), &ball).unwrap();
        let whole = swept_gouge_batch(&scene, &ball, &[curve], options)
            .remove(0)
            .unwrap();
        if !gouges {
            assert!(
                matches!(whole.status, SweepStatus::Unknown { .. }),
                "{:?}",
                whole.status
            );
        }
        let found = refine(&scene, &ball, &curve, options, REFINE_LEVELS).unwrap();
        match found {
            None => assert!(!gouges, "{depth}"),
            Some((_, point, Some(found))) => {
                assert!(gouges, "{depth}: {found} at {point:?}");
                assert!((found - depth).abs() < 0.01, "{found} for {depth}");
            }
            Some(doubt) => panic!("{depth}: still uncertified {doubt:?}"),
        }
    }
}

/// A chord already answered is not swept again, and what the memo gives
/// back is what the sweep gives. A different part, tool, tolerance or
/// blend bound is a different question.
#[test]
fn the_memo_answers_only_what_was_asked_before_and_as_the_sweep_would() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let block = block();
    let ball = ball();
    let tolerance = 0.05;
    // Clear, inside the tolerance and gouging, each on its own line.
    let moves = [dip(0.0, 21, 0), dip(0.03, 22, 0), dip(0.08, 23, 1)];
    let chords = chords(&machine, &moves, 0, 1.0, &same).unwrap();
    let fresh = sweep_part(&part_scene(&block), &ball, &chords, tolerance).unwrap();
    assert_eq!(fresh.len(), 1, "{fresh:#?}");

    let memo = GougeMemo::default();
    let scene = PartScene::new(&block).unwrap();
    let asked = chords.len();
    assert_eq!(
        scene.sweep(&ball, &chords, tolerance, Some(&memo)).unwrap(),
        fresh
    );
    assert_eq!(memo.counts(), (0, asked));
    assert_eq!(
        scene.sweep(&ball, &chords, tolerance, Some(&memo)).unwrap(),
        fresh
    );
    assert_eq!(memo.counts(), (asked, asked), "nothing was swept twice");
    // The same part made again is the same part.
    let again = block.clone();
    let same_part = PartScene::new(&again).unwrap();
    assert_eq!(
        same_part
            .sweep(&ball, &chords, tolerance, Some(&memo))
            .unwrap(),
        fresh
    );
    assert_eq!(memo.counts(), (2 * asked, asked));

    // One move changed: only its chords are swept, and the answer is the
    // fresh one for the new moves.
    let edited = [moves[0], dip(0.2, 22, 0), moves[2]];
    let edited_chords = super::chords(&machine, &edited, 0, 1.0, &same).unwrap();
    let before = memo.counts();
    let found = scene
        .sweep(&ball, &edited_chords, tolerance, Some(&memo))
        .unwrap();
    assert_eq!(
        found,
        sweep_part(&part_scene(&block), &ball, &edited_chords, tolerance).unwrap()
    );
    assert_eq!(found.len(), 2);
    let after = memo.counts();
    assert!(
        after.1 > before.1 && after.1 - before.1 < asked,
        "{before:?} {after:?}"
    );

    // Each of these is another question: all of it is swept.
    let swept = |sweep: &dyn Fn() -> Vec<Gouge>| {
        let before = memo.counts();
        let found = sweep();
        let after = memo.counts();
        assert_eq!(after.0, before.0, "nothing was taken from the memo");
        (found, after.1 - before.1)
    };
    // A looser tolerance, under which the 0.08 mm cut is no gouge.
    let (found, count) = swept(&|| scene.sweep(&ball, &chords, 0.12, Some(&memo)).unwrap());
    assert_eq!((found.len(), count), (0, asked));
    // A taller part, which every pass cuts into.
    let taller = box_mesh(Point3::ZERO, Point3::new(10.0, 10.0, 5.5));
    let (found, count) = swept(&|| {
        PartScene::new(&taller)
            .unwrap()
            .sweep(&ball, &chords, tolerance, Some(&memo))
            .unwrap()
    });
    assert_eq!((found.len(), count), (asked, asked));
    // A flat end mill of the same diameter.
    let flat: Assembly = serde_json::from_value(serde_json::json!({
        "cutter": Cutter::new(CutterShape::Flat { diameter: 2.0 }, 10.0).unwrap(),
        "geometry": {
            "stickout": 20.0, "shank_diameter": 2.0, "neck": null,
            "gauge_length": null, "spindle_nose": null
        },
        "holder": null
    }))
    .unwrap();
    let (found, count) = swept(&|| scene.sweep(&flat, &chords, tolerance, Some(&memo)).unwrap());
    assert_eq!(
        found,
        sweep_part(&part_scene(&block), &flat, &chords, tolerance).unwrap()
    );
    assert_eq!(count, asked);
    // The same moves blended by the controller, which allows them more.
    let blended: Vec<_> = moves
        .iter()
        .map(|movement| {
            let mut movement = *movement;
            movement.blend_mm = 0.05;
            movement
        })
        .collect();
    let blended_chords = super::chords(&machine, &blended, 0, 1.0, &same).unwrap();
    let (found, count) = swept(&|| {
        scene
            .sweep(&ball, &blended_chords, tolerance, Some(&memo))
            .unwrap()
    });
    assert_eq!((found.len(), count), (0, blended_chords.len()));
}

#[test]
fn a_blended_chord_is_allowed_its_bound_before_it_gouges() {
    let machine = Xyz::new(IDENTITY).unwrap();
    let block = block();
    let scene = part_scene(&block);
    let ball = ball();
    // 0.08 mm deep at a 0.05 mm tolerance gouges when the path is exact,
    // and cannot be told from the path's own error when the controller may
    // blend it by 0.05 mm.
    let exact = dip(0.08, 21, 0);
    let mut blended = exact;
    blended.blend_mm = 0.05;
    let found = |movement: JointMove| {
        let chords = chords(&machine, &[movement], 0, 1.0, &same).unwrap();
        sweep_part(&scene, &ball, &chords, 0.05).unwrap()
    };
    assert_eq!(found(exact).len(), 1);
    assert!(found(blended).is_empty());
}

/// From #138. The stock sweep measures a gouge where its rays cross it. A
/// narrow groove whose deepest line runs between two rows of rays measures
/// shallower than it is, and can pass. The part sweep has no rays.
#[test]
fn a_gouge_between_the_stock_rays_is_found_by_the_part_sweep() {
    use chipwise_dexel::{
        part::PartMesh,
        stock::{Settings, StockShape},
        tool::Tool,
    };
    use chipwise_sim::verdict::simulate;

    let machine = Xyz::new(IDENTITY).unwrap();
    let tolerance = 0.05;
    let depth = 0.08;
    // Rays 0.5 mm apart on this 10 mm block sit at 0.25, 0.75, ..., so the
    // pass at Y5 runs midway between two rows, and the block's top at Z5 is
    // between two levels of horizontal rays.
    let pitch = 0.5;
    let movement = dip(depth, 21, 0);

    let corner = |i: usize| {
        [
            if i & 1 == 0 { 0.0 } else { 10.0 },
            if i & 2 == 0 { 0.0 } else { 10.0 },
            if i & 4 == 0 { 0.0 } else { 5.0 },
        ]
    };
    let quads = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let triangles = quads
        .iter()
        .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
        .collect();
    let part = PartMesh::new((0..8).map(corner).collect(), triangles).unwrap();
    let cutter =
        Tool::from_shape(1, CutterShape::Ball { diameter: 2.0 }, 10.0, 20.0, 2.0, &[]).unwrap();
    let stock = simulate(
        &machine,
        &[movement],
        StockShape::Box {
            min: [0.0; 3],
            max: [10.0, 10.0, 5.0],
        },
        &[cutter],
        Some(&part),
        Settings {
            spacing: Some(pitch),
            finish_tolerance: tolerance,
        },
    )
    .unwrap();
    let ops = vec!["surface".to_owned()];
    let context = Context {
        tolerance,
        ..context(&ops)
    };
    let from_rays = crate::stock_findings(&stock, &context);
    assert!(
        from_rays
            .iter()
            .all(|finding| finding.class != Class::Gouge),
        "the rays were expected to miss it: {from_rays:#?}"
    );

    let block = block();
    let scene = part_scene(&block);
    let chords = chords(&machine, &[movement], 0, 1.0, &same).unwrap();
    let found = sweep_part(&scene, &ball(), &chords, tolerance).unwrap();
    let findings = gouge_findings(&chords, &found, &context);
    assert_eq!(findings.len(), 1, "{findings:#?}");
    let observed = findings[0].observed.unwrap();
    assert!((observed - depth).abs() < 0.01, "{observed}");
}

#[test]
fn a_run_of_gouging_chords_is_one_finding_at_its_deepest_point() {
    let pose = ToolPose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };
    let chord = |line: usize, op: usize| Chord {
        from: pose,
        to: pose,
        bound_mm: 0.0,
        t0: line as f64,
        t1: line as f64 + 1.0,
        line,
        op: Some(op),
        source: None,
    };
    let chords = [chord(1, 0), chord(2, 0), chord(3, 0), chord(4, 1)];
    let gouge = |chord: usize, depth: Option<f64>| Gouge {
        chord,
        s: 0.5,
        point: Point3::new(chord as f64, 0.0, 0.0),
        depth,
    };
    let gouges = [
        gouge(0, Some(0.2)),
        gouge(1, Some(0.6)),
        gouge(2, None),
        gouge(3, Some(0.3)),
    ];
    let ops = vec!["rough".to_owned(), "surface".to_owned()];
    let findings = gouge_findings(&chords, &gouges, &context(&ops));
    let summary: Vec<_> = findings
        .iter()
        .map(|finding| {
            (
                finding.op.as_deref().unwrap(),
                finding.code.as_str(),
                finding.observed,
                finding.line,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("rough", "replay.gouge", Some(0.6), Some(2)),
            ("rough", "replay.gouge_unresolved", None, Some(3)),
            ("surface", "replay.gouge", Some(0.3), Some(4)),
        ]
    );
    assert_eq!(findings[0].at.unwrap().xyz[0], 1.0);
    // A doubt with no gouge found is a warning: it does not hold the
    // program. The gouges beside it do.
    assert_eq!(findings[1].class, Class::Inconclusive);
    assert_eq!(findings[1].severity, Severity::Warning);
    assert!(!findings[1].blocks_post() && !findings[1].dangerous());
    assert!(findings[0].blocks_post() && findings[2].blocks_post());
}
