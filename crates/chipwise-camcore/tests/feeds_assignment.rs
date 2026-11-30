use chipwise_camcore::feeds::{
    AssignmentMode, AssignmentPolicy, CornerReduction, EngagementInput, FeedsError, OperationClass,
    OperationFeeds, OperationInput, RadialEngagement, assign_feeds, calculate_operation,
    calculator_family,
};
use chipwise_feeds::{CoolantMode, MachineProfile, ToolProfile};
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_toolpath::{
    CompensationSide, CycleKind, Feed, HoleCycle, HoleTarget, MachineEvent, Move, MoveKind, OpId,
    Span, SpindleDirection, ToolId, Toolpath, ToolpathDocument, ValidateOptions,
};
use chipwise_tools::ToolKind;

fn machine() -> MachineProfile {
    MachineProfile {
        name: "Test spindle".into(),
        min_rpm: 300.0,
        max_rpm: 10_000.0,
        peak_torque_rpm: 1_200.0,
        spindle_power_kw: 5.0,
        max_feed_mm_min: 5_000.0,
        description: String::new(),
        power_scale: 1.0,
        torque_scale: 1.0,
        surface_speed_scale: 1.0,
        chipload_scale: 1.0,
        max_thrust_n: None,
        speed_ranges: vec![],
        max_accel_mm_s2: None,
        energy_factors: vec![],
        holder_compliance_um_per_n: 0.0,
    }
}

fn tool() -> ToolProfile {
    ToolProfile {
        name: "flat 8 mm".into(),
        tool_material: "carbide".into(),
        diameter_mm: 8.0,
        flutes: 3,
        stickout_mm: 18.0,
        flute_length_mm: Some(12.0),
        helix_angle_deg: 30.0,
        modulus_gpa: None,
        ballnose: false,
        max_deflection_mm: 0.03,
        description: String::new(),
        tool_id: None,
        tool_number: None,
        family: "flat_endmill".into(),
        status: "active".into(),
        manufacturer: String::new(),
        product_name: String::new(),
        product_url: String::new(),
        coating: String::new(),
        source_label: String::new(),
        notes: String::new(),
        tags: vec![],
        material_adjustments: Default::default(),
        material_overrides: Default::default(),
        corner_radius_mm: None,
        tip_diameter_mm: None,
        included_angle_deg: None,
        geometry_sources: Default::default(),
        shank_diameter_mm: None,
        shoulder_length_mm: None,
    }
}

fn simple_feeds() -> OperationFeeds {
    calculate_operation(&OperationInput {
        material: "aluminum",
        machine: &machine(),
        tool: &tool(),
        class: OperationClass::Contour,
        coolant: CoolantMode::Flood,
        engagement: EngagementInput::Fixed {
            doc_mm: 1.0,
            radial: RadialEngagement::WidthMm(0.2),
        },
    })
    .unwrap()
}

const KINDS: [MoveKind; 7] = [
    MoveKind::Lead,
    MoveKind::Cut,
    MoveKind::Plunge,
    MoveKind::Ramp,
    MoveKind::Link,
    MoveKind::Retract,
    MoveKind::Rapid,
];

fn path_with_kinds() -> Toolpath {
    Toolpath {
        op: OpId("assignment".into()),
        tool: ToolId("flat".into()),
        tolerance: Default::default(),
        spans: vec![
            Span::ConstantAxis {
                axis: Unit3::Z,
                moves: KINDS
                    .into_iter()
                    .enumerate()
                    .map(|(i, kind)| Move {
                        curve: Curve3::line(
                            Point3::new(i as f64, 0.0, 0.0),
                            Point3::new(i as f64 + 1.0, 0.0, 0.0),
                        )
                        .unwrap(),
                        kind,
                        feed: Feed::PerMinute(0.0),
                        tag: Default::default(),
                    })
                    .collect(),
            },
            Span::Cycle {
                axis: Unit3::Z,
                cycle: HoleCycle {
                    kind: CycleKind::Drill,
                    feed: Feed::Rapid,
                    dwell_s: None,
                    peck: None,
                    reentry: None,
                    lift: None,
                    shift: None,
                    shift_angle: None,
                    pitch: None,
                },
                holes: vec![HoleTarget {
                    top: Point3::new(7.0, 0.0, -1.0),
                    depth: 2.0,
                    retract: 1.0,
                }],
            },
        ],
    }
}

#[test]
fn feeds_assign_every_kind_and_cycle_in_both_modes() {
    let feeds = simple_feeds();
    let cut = Feed::PerMinute(feeds.cutting_feed_mm_min);
    let entry = feeds.feed(MoveKind::Plunge);
    let mut original = path_with_kinds();
    if let Span::ConstantAxis { moves, .. } = &mut original.spans[0] {
        moves[0].feed = Feed::PerRevolution(0.02);
        moves[1].feed = Feed::PerMinute(321.0);
    }
    let mut filled = original.clone();
    let mut overwritten = original;
    for (path, mode) in [
        (&mut filled, AssignmentMode::FillMissing),
        (&mut overwritten, AssignmentMode::Overwrite),
    ] {
        assign_feeds(
            path,
            &feeds,
            AssignmentPolicy {
                mode,
                ..Default::default()
            },
        )
        .unwrap();
        path.validate(&ValidateOptions::default()).unwrap();
        assert_eq!(
            path.spans[0],
            Span::Event(MachineEvent::Spindle {
                rpm: feeds.spindle_rpm,
                direction: SpindleDirection::Cw,
            })
        );
        let Span::ConstantAxis { moves, .. } = &path.spans[1] else {
            panic!()
        };
        let expected = if mode == AssignmentMode::FillMissing {
            [
                Feed::PerRevolution(0.02),
                Feed::PerMinute(321.0),
                entry,
                entry,
                cut,
                cut,
                Feed::Rapid,
            ]
        } else {
            [cut, cut, entry, entry, cut, cut, Feed::Rapid]
        };
        assert_eq!(
            moves.iter().map(|motion| motion.feed).collect::<Vec<_>>(),
            expected
        );
        let Span::Cycle { cycle, .. } = &path.spans[2] else {
            panic!()
        };
        assert_eq!(cycle.feed, cut);
    }
    let model = chipwise_kinematics::MachineModel::from_json(include_str!(
        "../../chipwise-kinematics/profiles/xyz.json"
    ))
    .unwrap();
    let source = ToolpathDocument::new(vec![filled]);
    let decoded = ToolpathDocument::from_json_str(&source.to_json_string().unwrap()).unwrap();
    assert_eq!(decoded, source);
    let lowered = chipwise_kinematics::lower(
        &decoded.toolpaths,
        &model,
        &Default::default(),
        &Default::default(),
        None,
    )
    .unwrap();
    let first = lowered.moves().next().unwrap();
    assert_eq!(first.feed, Feed::PerRevolution(0.02));
    assert_eq!(first.spindle_rpm, Some(feeds.spindle_rpm));
}

#[test]
fn feeds_assign_rigid_tap_as_pitch_and_restore_spindle_after_stop() {
    let mut tap = tool();
    tap.family = "drill".into();
    tap.diameter_mm = 6.0;
    tap.tool_material = "hss".into();
    let feeds = calculate_operation(&OperationInput {
        material: "aluminum",
        machine: &machine(),
        tool: &tap,
        class: OperationClass::Tapping {
            pitch_mm: 1.0,
            tap_drill_mm: Some(5.0),
        },
        coolant: CoolantMode::Flood,
        engagement: EngagementInput::CalculatorDefault,
    })
    .unwrap();
    let mut path = path_with_kinds();
    let Span::Cycle { cycle, .. } = &mut path.spans[1] else {
        panic!()
    };
    cycle.kind = CycleKind::RigidTap;
    cycle.pitch = Some(1.0);
    path.spans.insert(1, Span::Event(MachineEvent::SpindleStop));
    assign_feeds(&mut path, &feeds, AssignmentPolicy::default()).unwrap();
    assert!(
        matches!(path.spans[3], Span::Event(MachineEvent::Spindle { rpm, .. }) if rpm == feeds.spindle_rpm)
    );
    let Span::Cycle { cycle, .. } = &path.spans[4] else {
        panic!()
    };
    assert_eq!(cycle.feed, Feed::PerRevolution(1.0));
    assert_eq!(
        feeds.programmed_mm_min(MoveKind::Ramp),
        Some(feeds.spindle_rpm)
    );
    assert_eq!(
        feeds.feed(MoveKind::Link),
        Feed::PerMinute(feeds.cutting_feed_mm_min)
    );
}

#[test]
fn feeds_reduce_entry_and_inside_cut_with_explicit_material_side() {
    let feeds = simple_feeds();
    let mut path = path_with_kinds();
    path.spans.truncate(1);
    let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
        panic!()
    };
    moves.truncate(3);
    moves[2].kind = MoveKind::Cut;
    moves[2].curve = Curve3::line(Point3::new(2., 0., 0.), Point3::new(2., 1., 0.)).unwrap();
    let policy = AssignmentPolicy {
        entry_factor: 0.5,
        corner: Some(CornerReduction {
            material_side: CompensationSide::Left,
            min_factor: 0.2,
        }),
        ..Default::default()
    };
    let mut outside = path.clone();
    assign_feeds(&mut path, &feeds, policy).unwrap();
    assign_feeds(
        &mut outside,
        &feeds,
        AssignmentPolicy {
            corner: Some(CornerReduction {
                material_side: CompensationSide::Right,
                min_factor: 0.2,
            }),
            ..policy
        },
    )
    .unwrap();
    let Span::ConstantAxis { moves, .. } = &path.spans[1] else {
        panic!()
    };
    assert_eq!(
        moves[0].feed,
        Feed::PerMinute(0.5 * feeds.cutting_feed_mm_min)
    );
    assert_eq!(moves[1].feed, feeds.feed(MoveKind::Cut));
    assert_eq!(
        moves[2].feed,
        Feed::PerMinute(0.2 * feeds.cutting_feed_mm_min)
    );
    let Span::ConstantAxis { moves, .. } = &outside.spans[1] else {
        panic!()
    };
    assert_eq!(moves[2].feed, feeds.feed(MoveKind::Cut));
}

#[test]
fn feeds_bad_inputs_are_typed_and_assignment_is_transactional() {
    let machine = machine();
    let tool = tool();
    let mut input = OperationInput {
        class: OperationClass::Contour,
        engagement: EngagementInput::CalculatorDefault,
        material: "unknown alloy",
        machine: &machine,
        tool: &tool,
        coolant: CoolantMode::Flood,
    };
    assert!(matches!(
        calculate_operation(&input),
        Err(FeedsError::UnknownMaterial(_))
    ));
    input.material = "aluminum";
    for value in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        input.engagement = EngagementInput::Fixed {
            doc_mm: value,
            radial: RadialEngagement::WidthMm(0.2),
        };
        assert!(matches!(
            calculate_operation(&input),
            Err(FeedsError::InvalidInput(_))
        ));
        input.engagement = EngagementInput::Fixed {
            doc_mm: 1.0,
            radial: RadialEngagement::MaxAngleRad(value),
        };
        assert!(matches!(
            calculate_operation(&input),
            Err(FeedsError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        calculator_family(ToolKind::Probe, None),
        Err(FeedsError::UnknownToolFamily(_))
    ));
    let feeds = simple_feeds();
    let mut path = path_with_kinds();
    path.spans.clear();
    assert!(matches!(
        assign_feeds(&mut path, &feeds, AssignmentPolicy::default()),
        Err(FeedsError::InvalidInput(_))
    ));
    let mut path = path_with_kinds();
    if let Span::ConstantAxis { moves, .. } = &mut path.spans[0] {
        moves[0].feed = Feed::PerMinute(-1.0);
    }
    let original = path.clone();
    let result = assign_feeds(
        &mut path,
        &feeds,
        AssignmentPolicy {
            mode: AssignmentMode::FillMissing,
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(FeedsError::InvalidToolpath(_))));
    assert_eq!(original, path);
}
