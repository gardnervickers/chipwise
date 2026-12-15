use chipwise_camcheck::coupon::swarf::drafted_wall;
use chipwise_camcore::{
    axis::{Admissible, SolverAxes},
    chart::PlaneChart,
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanErrorKind, Projection, resolve,
    },
    select::{Selection, Target},
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{FaceId, Point3, Rigid, Unit3, tolerance::ToleranceBudget};
use chipwise_ops_multiaxis::swarf::{
    Swarf, SwarfInput, SwarfOptions, SwarfStationPair, SwarfSynchronization,
};
use chipwise_toolpath::{OpId, ToolId};

#[test]
fn short_flute_requires_steps_and_cuts_the_floor_offset_last() {
    let case = drafted_wall().unwrap();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.5 }, 1.8).unwrap();
    let assembly = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: 5.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut scene = ClearanceScene::new();
    scene.add_part("draft", &case.part, 0.0, 0.03).unwrap();
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: scene.part_bvh(&case.part).unwrap(),
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    let input = SwarfInput::Faces {
        toward_spindle: Unit3::Z,
    };
    let options = SwarfOptions {
        floor_offset_mm: 0.15,
        ..Default::default()
    };
    let single = Swarf::new(input.clone(), options);
    let axes = Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap();
    let chart = PlaneChart::new(axes);
    let job = OpInput {
        op: OpId("stepped-swarf".into()),
        tool: ToolId("short-flat".into()),
        chart: &chart,
        region: None,
        pattern: &single,
        policy: &SolverAxes,
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.03,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 240.0,
            lead: 240.0,
            plunge: 100.0,
            ramp: 100.0,
            link: 240.0,
            retract: 240.0,
            rapid: None,
        },
        clearance_margin: 3.0,
        parameters: Default::default(),
    };
    let selection = Selection {
        target: Target::Faces(vec![FaceId(1)]),
        ..Default::default()
    };
    let selected = job.with_selection(&selection);
    let error = resolve(&selected.as_input(), &mut env).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    assert!(error.location.is_some());
    assert!(error.message.contains("flute reach"));

    let stepped = Swarf::new(
        input,
        SwarfOptions {
            axial_step_mm: Some(0.8),
            ..options
        },
    );
    let job = OpInput {
        pattern: &stepped,
        ..job
    };
    let selected = job.with_selection(&selection);
    let result = resolve(&selected.as_input(), &mut env).unwrap();
    assert_eq!(result.passes.len(), 3);
    for pass in &result.passes {
        assert!(pass.samples.first().unwrap().tip.x < pass.samples.last().unwrap().tip.x);
        for sample in &pass.samples {
            // The flat cutter follows the 8-degree draft with the allowed local tilt.
            let tilt = sample.axis.angle_to(&Unit3::Z).to_degrees();
            assert!(
                (tilt - 8.0).abs() <= options.max_tilt_deg + 1e-6,
                "{tilt:.6}°"
            );
        }
    }
    let depths: Vec<_> = result
        .passes
        .iter()
        .map(|pass| {
            let sample = &pass.samples[0];
            sample.tip.dot(sample.axis.get())
        })
        .collect();
    assert!(
        depths.windows(2).all(|pair| pair[0] > pair[1]),
        "{depths:?}"
    );
    assert!(
        (depths[2] - options.floor_offset_mm).abs() < 1e-8,
        "{depths:?}"
    );
}

#[test]
fn manual_pair_changes_checked_cut_axes_and_refuses_the_wrong_rail_sense() {
    let case = drafted_wall().unwrap();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 1.5 }, 4.0).unwrap(),
        AssemblyGeometry {
            stickout: 10.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut scene = ClearanceScene::new();
    scene.add_part("draft", &case.part, 0.0, 0.03).unwrap();
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: scene.part_bvh(&case.part).unwrap(),
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap());
    let selection = Selection {
        target: Target::Faces(vec![FaceId(1)]),
        ..Default::default()
    };
    let upper_at = |x| Point3::new(x, -3.0 * 8_f64.to_radians().tan(), 3.0);
    let plan = |synchronization, reverse_upper, env: &mut PlanEnv<'_>| {
        let mut upper = vec![upper_at(-3.5), upper_at(-2.0), upper_at(0.8), upper_at(3.5)];
        if reverse_upper {
            upper.reverse();
        }
        let strategy = Swarf::new(
            SwarfInput::PairedGuides {
                lower: vec![Point3::X * -3.5, Point3::X * 3.5],
                upper,
                synchronization,
            },
            SwarfOptions {
                max_tilt_deg: 0.0,
                ..Default::default()
            },
        );
        let job = OpInput {
            op: OpId("paired-swarf".into()),
            tool: ToolId("flat".into()),
            chart: &chart,
            region: None,
            pattern: &strategy,
            policy: &SolverAxes,
            projection: Projection::CheckOnly,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.03,
            depth: 0.0,
            clearance_margin: 3.0,
            parameters: Default::default(),
            feeds: MoveFeeds {
                cut: 240.0,
                lead: 240.0,
                plunge: 100.0,
                ramp: 100.0,
                link: 240.0,
                retract: 240.0,
                rapid: None,
            },
        };
        resolve(&job.with_selection(&selection).as_input(), env)
    };
    let aligned = plan(SwarfSynchronization::Directed, false, &mut env).unwrap();
    let manual = SwarfSynchronization::Manual {
        pairs: vec![SwarfStationPair {
            lower: Point3::ZERO,
            upper: upper_at(0.8),
        }],
    };
    let changed = plan(manual.clone(), false, &mut env).unwrap();
    assert!(
        aligned
            .passes
            .iter()
            .flat_map(|pass| &pass.samples)
            .all(|s| s.axis.get().x.abs() < 1e-10)
    );
    let expected = Unit3::new(upper_at(0.8)).unwrap();
    assert!(
        changed
            .passes
            .iter()
            .flat_map(|pass| &pass.samples)
            .any(|s| s.axis.angle_to(&expected) < 1e-8)
    );
    let error = plan(manual, true, &mut env).unwrap_err();
    assert!(error.message.contains("crossed or folded"), "{error:?}");
}
