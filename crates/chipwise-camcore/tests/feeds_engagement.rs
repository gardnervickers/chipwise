use chipwise_camcore::feeds::{
    EngagementInput, FeedsError, OperationClass, OperationFeeds, OperationInput, RadialEngagement,
    calculate_operation,
    engagement::{
        ConstantChipThickness, EngagementFeedPolicy, FeedScale, FeedScaleReason, Nominal,
        ScheduleOptions, apply_schedule, schedule_feeds,
    },
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_feeds::{
    CoolantMode, CutConstraints, CutPoint, MachineProfile, ProfileSnapshot, Range,
    RecommendationRequest, ToolProfile,
    calculator::{builtin_material, builtin_strategy, builtin_tool_family},
    evaluate_cut,
};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_stockview::{
    DexelSettings, DexelStock, EngagementDensity, EngagementSample, StockBlank, StockView,
    ToolTable,
};
use chipwise_toolpath::{
    Feed, InterpRule, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath, ValidateOptions,
};
use chipwise_tools::{Holder, HolderSegment};
use std::f64::consts::PI;

const DIAMETER: f64 = 6.0;
const DOC: f64 = 1.0;

fn test_machine() -> MachineProfile {
    MachineProfile {
        name: "engagement-test".into(),
        min_rpm: 100.0,
        max_rpm: 18_000.0,
        peak_torque_rpm: 4_000.0,
        max_feed_mm_min: 12_000.0,
        spindle_power_kw: 5.0,
        description: String::new(),
        power_scale: 1.0,
        torque_scale: 1.0,
        surface_speed_scale: 1.0,
        chipload_scale: 1.0,
        max_thrust_n: None,
        speed_ranges: Vec::new(),
        max_accel_mm_s2: None,
        energy_factors: Vec::new(),
        holder_compliance_um_per_n: 0.0,
    }
}

fn test_tool() -> ToolProfile {
    ToolProfile {
        name: "engagement-test".into(),
        tool_material: "carbide".into(),
        diameter_mm: DIAMETER,
        flutes: 3,
        stickout_mm: 14.0,
        flute_length_mm: Some(12.0),
        helix_angle_deg: 30.0,
        modulus_gpa: None,
        ballnose: false,
        max_deflection_mm: 0.0254,
        description: String::new(),
        tool_id: None,
        tool_number: None,
        family: "flat_endmill".into(),
        status: "draft".into(),
        manufacturer: String::new(),
        product_name: String::new(),
        product_url: String::new(),
        coating: String::new(),
        source_label: String::new(),
        notes: String::new(),
        tags: Vec::new(),
        material_adjustments: Default::default(),
        material_overrides: Default::default(),
        corner_radius_mm: None,
        tip_diameter_mm: None,
        included_angle_deg: None,
        geometry_sources: Default::default(),
        shank_diameter_mm: Some(DIAMETER),
        shoulder_length_mm: None,
    }
}

fn nominal(machine: &MachineProfile, doc: f64) -> OperationFeeds {
    calculate_operation(&OperationInput {
        class: OperationClass::FullWidthRoughing,
        engagement: EngagementInput::Fixed {
            doc_mm: doc,
            radial: RadialEngagement::WidthMm(DIAMETER),
        },
        material: "aluminum",
        machine,
        coolant: CoolantMode::Flood,
        tool: &test_tool(),
    })
    .unwrap()
}

fn request(machine: &MachineProfile, nominal: &OperationFeeds) -> RecommendationRequest {
    let mut machine = machine.clone();
    machine.power_scale = machine.power_scale.min(0.85);
    RecommendationRequest {
        profiles: ProfileSnapshot {
            machine,
            tool: test_tool(),
            family: builtin_tool_family("flat_endmill").unwrap(),
            material: builtin_material("aluminum").unwrap(),
            strategy: Some(builtin_strategy("slotting").unwrap()),
            provenance: Default::default(),
        },
        constraints: CutConstraints {
            doc_mm: Range::new(0.05, 12.0).unwrap(),
            woc_mm: Range::new(0.01, DIAMETER).unwrap(),
            surface_speed_m_min: Range::fixed(nominal.readouts.surface_speed_m_min),
            chipload_mm: Range::new(0.001, 1.0).unwrap(),
            adaptive: false,
            plunge_rate_scale: 1.0,
            max_deflection_mm: None,
            radial_chip_thinning: Some(true),
            max_cutting_force_n: None,
            max_cusp_height_mm: None,
            min_relative_tool_life: None,
            deflection_policy: "limit".into(),
            max_bending_stress_mpa: None,
            pilot_diameter_mm: None,
        },
        restarts: 1,
        initialization_tries: 1,
        seed: 0,
        workholding_mode: "normal".into(),
    }
}

fn assembly() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: DIAMETER }, 12.0).unwrap(),
        AssemblyGeometry {
            stickout: 14.0,
            shank_diameter: DIAMETER,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn tools() -> ToolTable {
    let mut tools = ToolTable::new();
    tools.insert(ToolId("flat".into()), assembly());
    tools
}

fn stock() -> DexelStock {
    stock_with_top(DOC)
}

fn stock_with_top(top: f64) -> DexelStock {
    DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: p(-10.0, -5.0, -2.0),
            max: p(10.0, 5.0, top),
        }),
        DexelSettings {
            spacing: Some(0.15),
            finish_tolerance: 0.01,
        },
    )
    .unwrap()
}

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn movement(from: Point3, to: Point3, kind: MoveKind, feed: Feed) -> Move {
    Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed,
        tag: Default::default(),
    }
}

fn path(moves: Vec<Move>) -> Toolpath {
    Toolpath {
        op: OpId("engagement".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }],
        tolerance: Default::default(),
    }
}

fn slot_and_side(feed: f64) -> Toolpath {
    let rate = Feed::PerMinute(feed);
    let start = p(-14.0, 0.0, 0.0);
    let turn = p(14.0, 0.0, 0.0);
    let side = p(14.0, 0.75, 0.0);
    let back = p(-14.0, 0.75, 0.0);
    let air = p(-14.0, 10.0, 0.0);
    path(vec![
        movement(start, turn, MoveKind::Cut, rate),
        movement(turn, side, MoveKind::Link, rate),
        movement(side, back, MoveKind::Cut, rate),
        movement(back, air, MoveKind::Rapid, Feed::Rapid),
        movement(air, p(0.0, 10.0, 0.0), MoveKind::Cut, rate),
    ])
}

fn options() -> ScheduleOptions {
    ScheduleOptions {
        density: EngagementDensity {
            angular_samples: 144,
            axial_step_mm: 0.125,
            path_step_mm: None,
        },
        ..Default::default()
    }
}

fn check(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.12} != {expected:.12} within {tolerance}"
    );
}

#[test]
fn feeds_engagement_default_and_coarse_steps_resolve_the_slot_after_a_light_cut() {
    let feeds = nominal(&test_machine(), DOC);
    let programmed = feeds.cutting_feed_mm_min;
    let rate = Feed::PerMinute(programmed);
    let tools = tools();
    let original = stock();
    let slot = path(vec![movement(
        p(-14.0, 0.0, 0.0),
        p(4.0, 0.0, 0.0),
        MoveKind::Cut,
        rate,
    )]);
    let defaults = ScheduleOptions::default();
    let (stock, _) = original
        .commit_with_engagement(&slot, &tools, defaults.commit, defaults.density)
        .unwrap();
    let side = path(vec![movement(
        p(-14.0, 0.75, 0.0),
        p(14.0, 0.75, 0.0),
        MoveKind::Cut,
        rate,
    )]);
    let policy = ConstantChipThickness::default();
    let run = |step| {
        let mut options = defaults;
        options.density.path_step_mm = step;
        schedule_feeds(&stock, &side, &tools, options, &feeds, &policy).unwrap()
    };
    let default = run(None);
    let coarse = run(Some(28.0));
    assert_eq!(default.summary, coarse.summary);
    assert_eq!(default.moves(), coarse.moves());
    assert_eq!(default.summary.samples, 56);
    assert_eq!(run(Some(0.25)).summary.samples, 112);
    assert!(default.summary.max_angle_rad > 3.1);
    let packets = &default.moves()[0].feeds;
    assert!(
        packets
            .iter()
            .any(|packet| packet.feed_mm_min > programmed * 1.1)
    );
    // The slot resumes before x = 7. Any packet extending into that part
    // of the cut must run at or below the programmed slot feed.
    for packet in packets
        .iter()
        .filter(|packet| packet.end_fraction > 21.0 / 28.0)
    {
        assert!(
            packet.feed_mm_min <= programmed * (1.0 + 1e-12),
            "{packets:?}"
        );
    }
}

#[test]
fn feeds_engagement_density_covers_curves_and_simultaneous_motion() {
    let feeds = nominal(&test_machine(), DOC);
    let stock = stock();
    let tools = tools();
    let options = ScheduleOptions::default();
    let motion = |curve| Move {
        curve,
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(100.0),
        tag: Default::default(),
    };
    let center = p(0.0, 40.0, 0.0);
    let first = p(100.0, 40.0, 0.0);
    let arc = Curve3::arc_from_center(first, p(0.0, 140.0, 0.0), center, Unit3::Z, 1e-9).unwrap();
    let helix = Curve3::helix(first, p(0.0, 140.0, 3.0), center, Unit3::Z, 0, 1e-9).unwrap();
    for curve in [arc, helix] {
        let path = path(vec![motion(curve)]);
        let (single_per_chord, _) = stock
            .commit_with_engagement(&path, &tools, options.commit, options.density)
            .unwrap();
        let schedule = schedule_feeds(&stock, &path, &tools, options, &feeds, &Nominal).unwrap();
        assert!(schedule.summary.samples > single_per_chord.last_commit().unwrap().move_count);
        assert_eq!(schedule.moves()[0].feeds.len(), 1);
    }

    let sample = |tip, axis| PoseSample {
        tip,
        axis,
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(100.0),
        contact: None,
        tag: Default::default(),
    };
    let mut path = path(vec![]);
    path.spans = vec![Span::Simultaneous {
        samples: vec![sample(first, Unit3::Z), sample(first + Point3::X, Unit3::Y)],
        rule: InterpRule::TipLinearAxisSlerp,
    }];
    let schedule = schedule_feeds(&stock, &path, &tools, options, &feeds, &Nominal).unwrap();
    // Translation alone needs two samples. The rotating tool envelope needs more.
    assert!(schedule.summary.samples > 2);
    assert_eq!(schedule.moves()[0].feeds.len(), 1);
}

#[test]
fn feeds_engagement_rejects_path_sample_budget_overflow() {
    let feeds = nominal(&test_machine(), DOC);
    let path = slot_and_side(feeds.cutting_feed_mm_min);
    let mut options = ScheduleOptions::default();
    options.density.path_step_mm = Some(1e-6);
    let error = schedule_feeds(&stock(), &path, &tools(), options, &feeds, &Nominal).unwrap_err();
    assert!(matches!(
        error,
        FeedsError::Stock(chipwise_stockview::StockError::LimitExceeded(_))
    ));
}

#[test]
fn feeds_engagement_slot_side_and_air_match_the_native_chip_thinning_model() {
    let machine = test_machine();
    let feeds = nominal(&machine, DOC);
    let programmed = feeds.cutting_feed_mm_min;
    let stock = stock();
    let probe = p(0.0, 0.0, 0.75);
    let original_volume = stock.remaining_mm3();
    assert!(stock.occupied(probe).unwrap().inside);
    let mut path = slot_and_side(programmed);
    let tools = tools();
    let policy = ConstantChipThickness {
        max_factor: 3.0,
        air_factor: 1.2,
        ..Default::default()
    };
    let options = options();
    let (_, samples) = stock
        .commit_with_engagement(&path, &tools, options.commit, options.density)
        .unwrap();
    assert_eq!(samples.len(), 3);
    let (slot, side) = (&samples[0], &samples[1]);
    check(slot.engagement.max_angle_rad, PI, 0.002);
    check(side.engagement.ae_mm.unwrap(), 0.75, 0.002);
    assert!(!side.engagement.summary_uses_unresolved);
    let native = evaluate_cut(
        &request(&machine, &feeds),
        &CutPoint {
            doc_mm: side.engagement.ap_mm,
            woc_mm: side.engagement.ae_mm.unwrap(),
            surface_speed_m_min: feeds.readouts.surface_speed_m_min,
            chipload_mm: feeds.readouts.chipload_mm,
        },
    );
    assert!(native.feed_mm_min > programmed * 1.4);
    let schedule = schedule_feeds(&stock, &path, &tools, options, &feeds, &policy).unwrap();
    let items = schedule.moves();
    assert_eq!(
        items.iter().map(|m| (m.span, m.item)).collect::<Vec<_>>(),
        vec![(0, 0), (0, 2), (0, 4)]
    );
    check(
        items[0].feeds[0].feed_mm_min,
        programmed,
        programmed * 1e-12,
    );
    // Direct policy parity is measured at the reference pose. Scheduling
    // uses the minimum of the samples throughout each packet and its guard.
    check(
        policy.scale(&feeds, side).unwrap().factor * programmed,
        native.feed_mm_min,
        programmed * 1e-12,
    );
    assert!(
        items[1]
            .feeds
            .iter()
            .any(|packet| packet.feed_mm_min > programmed * 1.4)
    );
    assert!(
        items[2]
            .feeds
            .iter()
            .any(|packet| packet.feed_mm_min == programmed * 1.2)
    );
    check(schedule.summary.max_angle_rad, PI, 0.002);
    check(schedule.summary.p95_angle_rad, PI, 0.002);
    assert!(schedule.summary.time_change_s < 0.0);
    assert_eq!(stock.remaining_mm3(), original_volume);
    assert!(stock.occupied(probe).unwrap().inside);
    assert!(!schedule.successor.occupied(probe).unwrap().inside);
    assert_eq!(
        schedule.successor.last_commit().unwrap().collisions.len(),
        0
    );

    let capped = ConstantChipThickness {
        max_factor: 1.1,
        ..Default::default()
    };
    check(capped.scale(&feeds, side).unwrap().factor, 1.1, 1e-12);
    assert_eq!(
        capped.scale(&feeds, side).unwrap().reason,
        FeedScaleReason::FactorLimit
    );
    check(capped.scale(&feeds, &samples[2]).unwrap().factor, 1.0, 0.0);

    apply_schedule(&mut path, &schedule).unwrap();
    path.validate(&ValidateOptions::default()).unwrap();
    let Span::ConstantAxis { moves, .. } = &path.spans[0] else {
        panic!()
    };
    assert!(
        moves
            .iter()
            .any(|motion| motion.kind == MoveKind::Link
                && motion.feed == Feed::PerMinute(programmed))
    );
    assert!(
        moves
            .iter()
            .any(|motion| motion.kind == MoveKind::Rapid && motion.feed == Feed::Rapid)
    );
    assert!(matches!(
        apply_schedule(&mut path, &schedule),
        Err(FeedsError::InvalidInput(_))
    ));
}

#[test]
fn feeds_engagement_power_limit_and_fallbacks_are_explicit() {
    let mut machine = test_machine();
    // Make the unreserved power constraint bind at the reference dimensions,
    // so the 85% reserve binds ahead of the calculated reference-force limit.
    machine.spindle_power_kw = nominal(&machine, 0.125).readouts.power_kw * 0.95;
    let feeds = nominal(&machine, 0.125);
    let native_request = request(&machine, &feeds);
    let stock = stock();
    let wall = path(vec![movement(
        p(-14.0, 0.0, 0.0),
        p(14.0, 0.0, 0.0),
        MoveKind::Cut,
        Feed::PerMinute(feeds.cutting_feed_mm_min),
    )]);
    let options = options();
    let (_, mut samples) = stock
        .commit_with_engagement(&wall, &tools(), options.commit, options.density)
        .unwrap();
    let sample = &mut samples[0];
    let policy = ConstantChipThickness {
        min_factor: 0.9,
        ..Default::default()
    };
    let point = CutPoint {
        doc_mm: sample.engagement.ap_mm,
        woc_mm: sample.engagement.ae_mm.unwrap(),
        chipload_mm: feeds.readouts.chipload_mm,
        surface_speed_m_min: feeds.readouts.surface_speed_m_min,
    };
    assert!(
        evaluate_cut(&native_request, &point)
            .violations
            .contains_key("power_max")
    );
    let scaled = policy.scale(&feeds, sample).unwrap();
    assert_eq!(scaled.reason, FeedScaleReason::LoadLimit);
    assert!(scaled.factor < policy.min_factor);
    let limited = evaluate_cut(
        &native_request,
        &CutPoint {
            chipload_mm: point.chipload_mm * scaled.factor,
            ..point
        },
    );
    let budget = machine.spindle_power_kw * 0.85;
    assert!(
        limited.power_kw <= budget * (1.0 + 1e-9),
        "{limited:?}, budget {budget}"
    );
    check(limited.power_kw, budget, budget * 1e-6);

    sample.engagement.summary_uses_unresolved = true;
    let unresolved = policy.scale(&feeds, sample).unwrap();
    assert_eq!(unresolved.reason, FeedScaleReason::Unresolved);
    assert_eq!(unresolved.factor, 1.0);

    let thin = stock_with_top(0.05);
    let mut fine = options;
    fine.density.axial_step_mm = 0.05;
    let uncertain = schedule_feeds(&thin, &wall, &tools(), fine, &feeds, &policy).unwrap();
    assert!(uncertain.summary.unresolved_samples > 1);
    assert_eq!(uncertain.summary.time_change_s, 0.0);

    let plunge = path(vec![movement(
        p(0.0, 0.0, 2.0),
        p(0.0, 0.0, 0.0),
        MoveKind::Plunge,
        Feed::PerRevolution(0.02),
    )]);
    let schedule = schedule_feeds(&stock, &plunge, &tools(), options, &feeds, &policy).unwrap();
    assert!(schedule.summary.samples > 1);
    assert_eq!(schedule.summary.axial_samples, schedule.summary.samples);
    assert_eq!(schedule.summary.time_change_s, 0.0);
    let mut applied = plunge.clone();
    apply_schedule(&mut applied, &schedule).unwrap();
    assert_eq!(plunge, applied);
}

#[test]
fn feeds_engagement_rejects_collision_and_empty_path() {
    let feeds = nominal(&test_machine(), DOC);
    let stock = stock();
    let path = path(vec![movement(
        p(-14.0, 0.0, 0.0),
        p(14.0, 0.0, 0.0),
        MoveKind::Rapid,
        Feed::Rapid,
    )]);
    let err = schedule_feeds(&stock, &path, &tools(), options(), &feeds, &Nominal).unwrap_err();
    let FeedsError::Collisions(findings) = err else {
        panic!("{err}")
    };
    assert!(!findings.is_empty());
    assert!(stock.last_commit().is_none());
    let invalid = Toolpath {
        spans: Vec::new(),
        ..path
    };
    assert!(matches!(
        schedule_feeds(&stock, &invalid, &tools(), options(), &feeds, &Nominal),
        Err(FeedsError::InvalidInput(_))
    ));
}

#[test]
fn feeds_engagement_rejects_holder_collision_during_an_air_cut() {
    let feeds = nominal(&test_machine(), DOC);
    let holder = Holder {
        segments: vec![HolderSegment {
            lower_diameter: 11.0,
            upper_diameter: 11.0,
            height: 3.0,
        }],
        ..Default::default()
    };
    let body = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: DIAMETER }, 1.0).unwrap(),
        AssemblyGeometry {
            stickout: 2.0,
            shank_diameter: DIAMETER,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        Some(&holder),
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(ToolId("flat".into()), body);
    let stock = stock();
    let path = path(vec![movement(
        p(-10.0, 8.5, -1.5),
        p(10.0, 8.5, -1.5),
        MoveKind::Cut,
        Feed::PerMinute(feeds.cutting_feed_mm_min),
    )]);
    let error = schedule_feeds(&stock, &path, &tools, options(), &feeds, &Nominal).unwrap_err();
    let FeedsError::Collisions(findings) = error else {
        panic!("{error}");
    };
    assert!(
        findings
            .iter()
            .any(|finding| finding.component == chipwise_sim::tool::Component::Holder)
    );
    assert!(stock.last_commit().is_none());
}

struct ShortAndLongBoosts;

impl EngagementFeedPolicy for ShortAndLongBoosts {
    fn scale(
        &self,
        _: &OperationFeeds,
        sample: &EngagementSample,
    ) -> Result<FeedScale, FeedsError> {
        let x = sample.pose.tip.x;
        let factor = if (4.0..4.5).contains(&x) || x > 7.0 {
            2.0
        } else {
            1.0
        };
        Ok(FeedScale {
            factor,
            reason: FeedScaleReason::Nominal,
        })
    }
}

#[test]
fn feeds_engagement_distance_smoothing_splits_only_sustained_changes() {
    let feeds = nominal(&test_machine(), DOC);
    let original = path(vec![movement(
        p(0.0, 10.0, 0.0),
        p(20.0, 10.0, 0.0),
        MoveKind::Cut,
        Feed::PerMinute(100.0),
    )]);
    let stock = stock();
    let tools = tools();
    let mut options = options();
    options.density.path_step_mm = Some(0.5);
    options.min_run_mm = 1.5;
    let schedule = schedule_feeds(
        &stock,
        &original,
        &tools,
        options,
        &feeds,
        &ShortAndLongBoosts,
    )
    .unwrap();
    let entries = &schedule.moves()[0].feeds;
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.feed_mm_min)
            .collect::<Vec<_>>(),
        [100.0, 200.0, 100.0]
    );
    assert!(entries[0].end_fraction * 20.0 > 7.0);
    let boosted_length = (entries[1].end_fraction - entries[0].end_fraction) * 20.0;
    assert!(boosted_length >= options.min_run_mm);
    let mut applied = original.clone();
    apply_schedule(&mut applied, &schedule).unwrap();
    assert_eq!(applied.start_pose(), original.start_pose());
    assert_eq!(applied.end_pose(), original.end_pose());
    assert_eq!(applied.cutting_length(), original.cutting_length());
    let Span::ConstantAxis { moves, .. } = &applied.spans[0] else {
        panic!()
    };
    assert_eq!(moves.len(), 3);
    assert_eq!(moves[1].feed, Feed::PerMinute(200.0));
    check(schedule.summary.time_change_s, -0.3 * boosted_length, 1e-12);

    options.split_threshold = 1.01;
    let merged = schedule_feeds(
        &stock,
        &original,
        &tools,
        options,
        &feeds,
        &ShortAndLongBoosts,
    )
    .unwrap();
    assert_eq!(merged.moves()[0].feeds.len(), 1);
    let mut unchanged = original.clone();
    apply_schedule(&mut unchanged, &merged).unwrap();
    assert_eq!(unchanged, original);
}

struct BoostExceptAtJunction;

impl EngagementFeedPolicy for BoostExceptAtJunction {
    fn scale(
        &self,
        _: &OperationFeeds,
        sample: &EngagementSample,
    ) -> Result<FeedScale, FeedsError> {
        let factor = if (5.0..5.5).contains(&sample.pose.tip.x) {
            1.0
        } else {
            2.0
        };
        Ok(FeedScale {
            factor,
            reason: FeedScaleReason::Nominal,
        })
    }
}

#[test]
fn feeds_engagement_midpoint_guard_crosses_a_move_boundary_with_zero_smoothing() {
    let feeds = nominal(&test_machine(), DOC);
    let rate = Feed::PerMinute(100.0);
    let start = p(0.0, 10.0, 0.0);
    let junction = p(5.0, 10.0, 0.0);
    let path = path(vec![
        movement(start, junction, MoveKind::Cut, rate),
        movement(junction, p(10.0, 10.0, 0.0), MoveKind::Cut, rate),
    ]);
    let mut options = ScheduleOptions {
        min_run_mm: 0.0,
        ..Default::default()
    };
    options.density.path_step_mm = Some(0.5);
    let schedule = schedule_feeds(
        &stock(),
        &path,
        &tools(),
        options,
        &feeds,
        &BoostExceptAtJunction,
    )
    .unwrap();
    let before = &schedule.moves()[0].feeds;
    assert_eq!(before.first().unwrap().feed_mm_min, 100.0);
    assert!(before.iter().any(|packet| packet.feed_mm_min == 200.0));
    // The last midpoint of the first move saw the boost. Its packet still
    // runs at nominal because the next move sampled higher load near the joint.
    assert_eq!(before.last().unwrap().feed_mm_min, 100.0);
    assert_eq!(
        schedule.moves()[1].feeds.first().unwrap().feed_mm_min,
        100.0
    );
}

#[test]
fn feeds_engagement_schedule_matches_across_thread_counts() {
    let feeds = nominal(&test_machine(), DOC);
    let path = slot_and_side(feeds.cutting_feed_mm_min);
    let stock = stock();
    let tools = tools();
    let mut options = options();
    options.density.path_step_mm = Some(1.0);
    let run = |workers| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap()
            .install(|| {
                schedule_feeds(
                    &stock,
                    &path,
                    &tools,
                    options,
                    &feeds,
                    &ConstantChipThickness::default(),
                )
                .unwrap()
            })
    };
    let one = run(1);
    for threads in [2, 8] {
        let schedule = run(threads);
        assert_eq!(schedule.summary, one.summary);
        assert_eq!(schedule.moves(), one.moves());
        assert_eq!(
            schedule.successor.remaining_mm3(),
            one.successor.remaining_mm3()
        );
    }
}
