#[path = "fixtures/roughing.rs"]
mod fixture;

use std::{collections::BTreeMap, fs, path::PathBuf, sync::Mutex, time::Instant};

use chipwise_camcheck::{
    Case, Fixture, L4Options, NamedTransform, Operation,
    benchmark::{ColdPlanTimings, cold_plan_trials},
    gate::{Gate, Location, standard_gates},
    posted::post_case,
    roughing::{CuttingQuality, CycleSplit, MaterialSide, MoveEngagement, leading_contact},
    sweep::{Level, Motion, MoveOrigin, motion},
};
use chipwise_camcore::{
    axis::{ChartNormal, MachineAdmissible},
    chart::{Chart, PlaneChart},
    link::StandardLinker,
    pattern::{Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, ProgressSink, Stage, plan,
    },
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_geom::{
    Bvh, Curve3, Part, Point2, Point3, Rigid, Unit3, Vec3, glam::DQuat, plane2d::EdgeKind,
    tolerance::ToleranceBudget,
};
use chipwise_ops_prismatic::{
    adaptive::{
        Adaptive, AdaptiveSection, LevelFamily, PlanarLevels, RoughingLevel, RoughingParams,
        link_options,
    },
    facing::CutDirection,
    pocket::Pocket,
};
use chipwise_sim::{
    stock::{
        Settings, StockShape,
        planning::{ProfileSlab, SlabRadius, sweep},
    },
    tool::Component,
};
use chipwise_stockview::{AnalyticStock, StockView};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, SpindleDirection, ToolId, Toolpath};

const TOL: f64 = 0.05;
const PITCH: f64 = 0.10;
const RADIUS: f64 = 1.5;
const ALLOWANCE: f64 = 0.18;
const FEED: f64 = 500.0;
const ENTRY_FEED: f64 = 150.0;
const CLEARANCE: f64 = 2.0;
const TARGET_DEG: f64 = 70.0;
const OP: &str = "roughing";
const POSTS: L4Options<'_> = L4Options::new("xyz");

#[derive(Default)]
struct Profile(Mutex<Vec<(Stage, Instant)>>);

impl ProgressSink for Profile {
    fn report(&self, _fraction: f64, stage: Stage) {
        self.0.lock().unwrap().push((stage, Instant::now()));
    }
}

impl Profile {
    fn seconds(self) -> BTreeMap<String, f64> {
        self.0
            .into_inner()
            .unwrap()
            .windows(2)
            .map(|pair| {
                (
                    format!("{:?}", pair[0].0),
                    (pair[1].1 - pair[0].1).as_secs_f64(),
                )
            })
            .collect()
    }
}

fn parameters() -> RoughingParams {
    let max_engagement = TARGET_DEG.to_radians();
    RoughingParams {
        floor: fixture::FLOOR,
        stepdown: 0.65,
        stepover: RADIUS * (1.0 - max_engagement.cos()),
        radial_allowance: ALLOWANCE,
        bottom_allowance: ALLOWANCE,
        max_engagement,
        cut_direction: CutDirection::Climb,
    }
}

fn build(
    case: &Case,
    chart: &dyn Chart,
    pattern: &dyn Pattern,
    stock: &dyn StockView,
    mount: Rigid<Part, Part>,
    params: RoughingParams,
    profile: Option<&Profile>,
) -> Result<Toolpath, PlanError> {
    let assembly = case.tools[0].assembly().unwrap();
    let mut scene = ClearanceScene::new();
    scene.add_part("coupon", &case.part, 0.0, 0.0).unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    let machine = chipwise_kinematics::profiles::named("xyz").unwrap();
    let setup = chipwise_kinematics::Setup {
        work_from_part: mount.to_matrix().transpose().to_cols_array(),
        ..Default::default()
    };
    let bvh = Bvh::new(&case.part);
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: &bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &setup,
        },
        tolerance: ToleranceBudget::roughing(),
        stock: Some(stock),
        cancellation: Default::default(),
        progress: profile.map(|profile| profile as &dyn ProgressSink),
    };
    let job = OpInput {
        op: OpId(OP.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart,
        region: None,
        pattern,
        policy: &ChartNormal,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: params.floor + params.bottom_allowance,
        feeds: MoveFeeds {
            cut: FEED,
            lead: ENTRY_FEED,
            plunge: ENTRY_FEED,
            ramp: ENTRY_FEED,
            link: FEED,
            retract: FEED,
            rapid: None,
        },
        clearance_margin: CLEARANCE,
        parameters: Default::default(),
    };
    plan(
        &job,
        &mut env,
        &StandardLinker::new(link_options(), Some(stock)),
    )
}

enum LevelMutation {
    Skip,
    CloseEdges,
    RemoveRadialAllowance,
}

struct MutantLevels<'a> {
    source: &'a dyn LevelFamily,
    fault: LevelMutation,
}

impl LevelFamily for MutantLevels<'_> {
    fn uses_chart_lift(&self) -> bool {
        self.source.uses_chart_lift()
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        let mut levels = self.source.levels(ctx, params)?;
        if matches!(self.fault, LevelMutation::Skip) {
            assert!(levels.len() >= 3);
            levels.remove(1);
        }
        Ok(levels)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let params = if matches!(self.fault, LevelMutation::RemoveRadialAllowance) {
            RoughingParams {
                radial_allowance: 0.0,
                ..*params
            }
        } else {
            *params
        };
        let mut section = self.source.section(ctx, level, &params)?;
        if matches!(self.fault, LevelMutation::CloseEdges) {
            for edge in &mut section.edges {
                edge.kind = EdgeKind::Closed;
            }
        }
        Ok(section)
    }
}

fn operation(path: Toolpath) -> Operation {
    Operation {
        path,
        allowance_mm: ALLOWANCE,
        target_faces: ["pocket-floor", "outside-floor", "walls"]
            .map(str::to_owned)
            .to_vec(),
    }
}

fn schedule_gate(origins: &[MoveOrigin], axis: Unit3, params: RoughingParams) -> (Gate, Vec<f64>) {
    let mut depths = Vec::<f64>::new();
    let mut witness = None;
    let floor = params.floor + params.bottom_allowance;
    for cut in origins.iter().filter(|source| source.kind == MoveKind::Cut) {
        let start = cut.from.tip.dot(axis.get());
        let end = cut.to.tip.dot(axis.get());
        let previous = depths.last().copied().unwrap_or(fixture::TOP);
        if (start - end).abs() > 1e-7
            || start > previous + 1e-7
            || previous - end > params.stepdown + 1e-7
        {
            witness.get_or_insert_with(|| Location::from_origin(cut, cut.to.tip));
        }
        if (start - previous).abs() > 1e-7 {
            depths.push(start);
        }
    }
    let passed = witness.is_none()
        && depths
            .last()
            .is_some_and(|cut| (*cut - floor).abs() <= 1e-7)
        && depths.len() >= ((fixture::TOP - floor) / params.stepdown).ceil() as usize;
    (
        Gate::at_most(
            "level-schedule",
            "scheduled_level_violations",
            Some(f64::from(!passed)),
            0.0,
            witness.or_else(|| Some(Location::default().with_operation(OP))),
        ),
        depths,
    )
}

fn entry_gate(origins: &[MoveOrigin], center: Point3, axis: Unit3) -> Gate {
    let mut probes = BTreeMap::<u32, (Option<Point3>, bool, Option<&MoveOrigin>)>::new();
    let radial = |point: Point3| ((point - center).cross(axis.get())).length();
    for source in origins {
        let Some(pass_id) = source.tag.pass else {
            continue;
        };
        let (ramp_start, plunges, cut) = probes.entry(pass_id).or_default();
        if cut.is_some() {
            continue;
        }
        match source.kind {
            MoveKind::Cut => *cut = Some(source),
            MoveKind::Ramp => {
                ramp_start.get_or_insert(source.from.tip);
            }
            MoveKind::Plunge => {
                let p = source.to.tip;
                *plunges |= p.dot(axis.get()) < fixture::TOP - 1e-7
                    && radial(p) < fixture::STOCK_RADIUS + RADIUS - 1e-7;
            }
            _ => {}
        }
    }
    let mut open = 0;
    let mut closed = 0;
    let mut witness = None;
    for (ramp_start, plunges, cut) in probes.into_values() {
        let Some(cut) = cut else {
            continue;
        };
        let r = radial(cut.from.tip);
        let good = if r > fixture::PART_RADIUS {
            open += 1;
            !plunges && ramp_start.is_none() && r + 1e-7 >= fixture::STOCK_RADIUS + RADIUS
        } else {
            closed += 1;
            !plunges
                && ramp_start.is_some_and(|p| {
                    (p - center).dot(axis.get()) > cut.from.tip.dot(axis.get()) + 1e-7
                })
        };
        if !good {
            witness.get_or_insert_with(|| Location::from_origin(cut, cut.from.tip));
        }
    }
    Gate::at_most(
        "open-and-enclosed-entry",
        "entry_violations",
        Some(f64::from(witness.is_some() || open == 0 || closed == 0)),
        0.0,
        witness,
    )
}

fn geometry_gates(origins: &[MoveOrigin], center: Point3, axis: Unit3) -> [Gate; 2] {
    let radial = |point: Point3| {
        let v = point - center;
        v - v.dot(axis.get()) * axis.get()
    };
    let mut peak_excursion = 0.0_f64;
    let mut excursion_witness = None;
    let mut radius_deficit = 0.0_f64;
    let mut radius_witness = None;
    let mut previous: Option<&MoveOrigin> = None;
    for source in origins {
        if source.kind != MoveKind::Cut {
            previous = None;
            continue;
        }
        let a = radial(source.from.tip);
        let b = radial(source.to.tip);
        let v = b - a;
        if v.length_squared() <= 1e-16 {
            previous = None;
            continue;
        }
        let closest = a + v * (-a.dot(v) / v.length_squared()).clamp(0.0, 1.0);
        let min = closest.length();
        let max = a.length().max(b.length());
        // The polygonal island and outside wall sit within their analytic
        // cylinders by at most the known tessellation sagitta.
        let delta = if max > fixture::PART_RADIUS {
            fixture::PART_RADIUS + ALLOWANCE + RADIUS
                - fixture::mesh_sagitta(fixture::PART_RADIUS)
                - min
        } else {
            (fixture::ISLAND_RADIUS + ALLOWANCE + RADIUS
                - fixture::mesh_sagitta(fixture::ISLAND_RADIUS)
                - min)
                .max(max - (fixture::POCKET_RADIUS - ALLOWANCE - RADIUS))
        };
        if delta > peak_excursion {
            peak_excursion = delta;
            excursion_witness = Some(Location::from_origin(source, source.to.tip));
        }
        if let Some(before) = previous
            && before.tag.pass == source.tag.pass
            && before.to.tip.distance(source.from.tip) <= 1e-7
        {
            let u = source.from.tip - before.from.tip;
            let w = source.to.tip - source.from.tip;
            let cross = u.cross(w).length();
            let radius = if cross > 1e-12 {
                u.length() * w.length() * (u + w).length() / (2.0 * cross)
            } else if u.dot(w) < 0.0 {
                0.0
            } else {
                f64::INFINITY
            };
            if RADIUS / 2.0 - radius > radius_deficit {
                radius_deficit = RADIUS / 2.0 - radius;
                radius_witness = Some(Location::from_origin(source, source.from.tip));
            }
        }
        previous = Some(source);
    }
    [
        Gate::at_most(
            "exact-centre-domain",
            "max_centre_excursion_mm",
            Some(peak_excursion),
            2e-6,
            excursion_witness,
        ),
        Gate::at_most(
            "min-cut-radius",
            "max_cut_radius_deficit_mm",
            Some(radius_deficit),
            2e-6,
            radius_witness,
        ),
    ]
}

struct Engagement {
    peak: f64,
    p95: f64,
    mae: f64,
    quality: CuttingQuality,
    witness: Option<Location>,
}

fn engagement(case: &Case, motion: &Motion, direction: CutDirection) -> Engagement {
    let initial = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let slab = ProfileSlab {
        z: [0.0, 3.5],
        radius: SlabRadius::Linear {
            low: RADIUS,
            high: RADIUS,
        },
        component: Component::Cutter,
    };
    let cutting_moves: Vec<_> = motion
        .moves
        .iter()
        .copied()
        .filter(|timed| !timed.rapid)
        .collect();
    let replay_stock = sweep(
        &cutting_moves,
        case.stock,
        &BTreeMap::from([(case.tools[0].number(), vec![slab])]),
        Settings {
            spacing: Some(PITCH),
            finish_tolerance: TOL,
        },
        None,
    )
    .unwrap()
    .stock;
    let history = replay_stock.engagement_replay();
    let expected =
        MaterialSide::for_milling(direction == CutDirection::Climb, SpindleDirection::Cw);
    let mut quality = CuttingQuality::default();
    let mut samples = Vec::new();
    let mut peak = 0.0_f64;
    let mut witness = None;
    let mut total = 0.0;
    let mut error = 0.0;
    for (motion, origin) in motion.moves.iter().zip(&motion.origins) {
        let is_cut = matches!(origin.kind, MoveKind::Cut | MoveKind::Lead);
        if !is_cut && origin.kind != MoveKind::Link {
            continue;
        }
        let travel = origin.to.tip - origin.from.tip;
        let axis = origin.from.axis.get();
        let lateral = travel - travel.dot(axis) * axis;
        let Some(heading) = Unit3::new(lateral) else {
            continue;
        };
        let divisions = (lateral.length() / (RADIUS / 32.0)).ceil() as usize;
        let weight = (motion.t1 - motion.t0) / divisions as f64;
        let mut move_engagement = MoveEngagement::default();
        for i in 0..divisions {
            let u = (i as f64 + 0.5) / divisions as f64;
            let tip = origin.from.tip.lerp(origin.to.tip, u);
            let time = motion.t0 + (motion.t1 - motion.t0) * u;
            let contact = leading_contact(heading.get(), axis, |outward| {
                let probe = tip + 0.025 * axis + RADIUS * outward;
                initial.occupied(probe).unwrap().inside
                    && !history.removed_before(probe.to_array(), time)
            });
            move_engagement.observe(
                contact,
                expected,
                tip,
                travel.length() / divisions as f64,
                weight,
            );
            if !is_cut {
                continue;
            }
            let load = f64::from(contact.total());
            if load > peak {
                peak = load;
                witness = Some(Location::from_origin(origin, tip));
            }
            samples.push((load, weight));
            error += (load - TARGET_DEG).abs() * weight;
            total += weight;
        }
        quality.record(origin, move_engagement);
    }
    assert!(total > 0.0, "engagement needs measured cutting motion");
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cumulative = 0.0;
    let p95 = samples
        .into_iter()
        .find(|&(_, weight)| {
            cumulative += weight;
            cumulative >= 0.95 * total
        })
        .unwrap()
        .0;
    Engagement {
        peak,
        p95,
        mae: error / total,
        quality,
        witness,
    }
}

fn peak_gate(load: &Engagement) -> Gate {
    Gate::at_most(
        "peak-engagement",
        "engagement_max_deg",
        Some(load.peak),
        1.1 * TARGET_DEG,
        load.witness.clone(),
    )
}

fn plan_coupon(
    center: Point2,
    rotation: DQuat,
    pocket: bool,
    cut_direction: CutDirection,
) -> (
    Case,
    Rigid<Part, Part>,
    ColdPlanTimings,
    f64,
    BTreeMap<String, f64>,
) {
    let frame = Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
    let mount = frame.inverse();
    let mut case = fixture::annulus(center).transformed(&frame).unwrap();
    case.transforms.push(NamedTransform {
        name: "mount".into(),
        rigid: mount,
    });
    let chart = PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap());
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let levels = PlanarLevels { part: &case.part };
    let params = RoughingParams {
        cut_direction,
        ..parameters()
    };
    let adapt = Adaptive {
        params,
        levels: &levels,
        feed_mm_min: FEED,
        entry_feed_mm_min: ENTRY_FEED,
    };
    let pocket_pattern = Pocket {
        params,
        levels: &levels,
        feed_mm_min: FEED,
        entry_feed_mm_min: ENTRY_FEED,
    };
    let pattern: &dyn Pattern = if pocket { &pocket_pattern } else { &adapt };
    let mut reference = None;
    let ((path, profile), timings) = cold_plan_trials(
        "roughing coupon:",
        || {
            let profile = Profile::default();
            let path = build(
                &case,
                &chart,
                pattern,
                &stock,
                mount,
                params,
                Some(&profile),
            )
            .unwrap_or_else(|error| panic!("coupon plan: {error}"));
            (path, profile)
        },
        |(path, _)| {
            let bytes = serde_json::to_vec(path).unwrap();
            let reference = reference.get_or_insert_with(|| bytes.clone());
            assert!(
                *reference == bytes,
                "cold coupon trials produced different paths"
            );
        },
    );
    let single = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let (repeat, single_seconds) = single.install(|| {
        let start = Instant::now();
        let path = build(&case, &chart, pattern, &stock, mount, params, None);
        (path, start.elapsed().as_secs_f64())
    });
    let mut repeated_case = case.clone();
    repeated_case.operations.push(operation(repeat.unwrap()));
    case.operations.push(operation(path));
    let l4 = L4Options {
        setup: Some("mount"),
        ..POSTS
    };
    assert_eq!(
        serde_json::to_vec(&case.operations[0].path).unwrap(),
        serde_json::to_vec(&repeated_case.operations[0].path).unwrap()
    );
    assert_eq!(
        post_case(&case, l4).unwrap().program.text,
        post_case(&repeated_case, l4).unwrap().program.text
    );
    (case, frame, timings, single_seconds, profile.seconds())
}

fn acceptance(center: Point2, rotation: DQuat, pocket: bool) -> (Vec<Gate>, f64) {
    let params = parameters();
    let (case, frame, timings, single_elapsed, profile) =
        plan_coupon(center, rotation, pocket, params.cut_direction);
    let elapsed = timings.min_s;
    let part_center = frame
        .apply_point(chipwise_geom::PointIn::new(center.extend(0.0)))
        .into_inner();
    let axis = Unit3::new(rotation * Vec3::Z).unwrap();
    let posted = post_case(
        &case,
        L4Options {
            setup: Some("mount"),
            ..POSTS
        },
    )
    .unwrap();
    let replay = posted.replay(&case, PITCH).unwrap();
    let cycle_split = CycleSplit::measure(&replay);
    let metrics = replay.measure(&case, PITCH).unwrap();
    let load = engagement(&case, &replay.sweep.motion, params.cut_direction);
    let mut lift_count = 0;
    let mut lift_time = 0.0;
    let mut in_lift = false;
    for (movement, origin) in replay
        .sweep
        .motion
        .moves
        .iter()
        .zip(&replay.sweep.motion.origins)
    {
        let retracting = origin.kind == MoveKind::Retract;
        if retracting {
            lift_count += usize::from(!in_lift);
            lift_time += movement.t1 - movement.t0;
        }
        in_lift = retracting;
    }
    let origins = motion(&case, Level::L3).unwrap().origins;
    let (schedule, actual) = schedule_gate(&origins, axis, params);
    let mut gates = standard_gates(&case, &metrics);
    gates.extend(replay.fidelity_gates);
    gates.push(schedule);
    gates.push(entry_gate(&origins, part_center, axis));
    gates.extend(geometry_gates(&origins, part_center, axis));
    gates.push(peak_gate(&load));
    gates.push(Gate::at_most(
        "p95-engagement-error",
        "engagement_p95_absolute_error_deg",
        Some((load.p95 - TARGET_DEG).abs()),
        5.0,
        None,
    ));
    let quality = [Gate::at_most(
        "mean-engagement-error",
        "engagement_mae_deg",
        Some(load.mae),
        22.0,
        None,
    )];
    gates.push(load.quality.air_gate(0.20));
    gates.push(load.quality.air_distance_gate(0.20));
    gates.push(load.quality.direction_gate());
    gates.push(load.quality.link_gate());
    gates.push(Gate::at_most(
        "lift-count",
        "lift_count",
        Some(lift_count as f64),
        8.0,
        None,
    ));
    gates.push(Gate::at_most(
        "lift-time",
        "lift_time_s",
        Some(lift_time),
        4.0,
        None,
    ));
    gates.push(Gate::at_most(
        "plan-time",
        "plan_time_s",
        Some(elapsed),
        1.0,
        None,
    ));
    eprintln!(
        "roughing coupon pocket={pocket} plan {elapsed:.6}s min, {:.6}s median, {:?} s with {} workers, {single_elapsed:.6}s with one, levels {actual:?}, engagement peak/p95/MAE {:.1}/{:.1}/{:.1} degrees, lifts {lift_count} in {lift_time:.3}s",
        timings.median_s, timings.trials_s, timings.rayon_threads, load.peak, load.p95, load.mae,
    );
    if let Some(target) = std::env::var_os("CARGO_TARGET_DIR") {
        let dir = PathBuf::from(target).join("wp22").join("coupons");
        fs::create_dir_all(&dir).unwrap();
        let strategy = if pocket { "pocket" } else { "adaptive" };
        let mounting = if rotation != DQuat::IDENTITY {
            "tilted"
        } else if center != Point2::ZERO {
            "fractional"
        } else {
            "upright"
        };
        let snapshot = serde_json::json!({
            "case": case.id,
            "strategy": strategy,
            "mounting": mounting,
            "plan_time_s": elapsed,
            "plan_time_one_worker_s": single_elapsed,
            "plan_stages_s": profile,
            "plan_timing": timings,
            "sim_spacing_mm": PITCH,
            "levels_mm": actual,
            "engagement_max_deg": load.peak,
            "engagement_p95_deg": load.p95,
            "engagement_mae_deg": load.mae,
            "air_cut_fraction": load.quality.air_cut_fraction(),
            "cutting_quality": load.quality,
            "lift_count": lift_count,
            "lift_time_s": lift_time,
            "removed_volume_mm3": metrics.removed_volume_mm3,
            "leftover_volume_mm3": metrics.leftover_volume_mm3,
            "posted_bytes": posted.program.text.len(),
            "cycle_split": cycle_split,
            "gates": gates,
            "quality": quality,
        });
        fs::write(
            dir.join(format!("annulus-{strategy}-{mounting}.json")),
            serde_json::to_vec_pretty(&snapshot).unwrap(),
        )
        .unwrap();
    }
    (gates, load.p95)
}

fn assert_pass(gates: &[Gate]) {
    let failures: Vec<_> = gates.iter().filter(|gate| !gate.pass).collect();
    assert!(failures.is_empty(), "acceptance failures: {failures:#?}");
}

#[test]
fn deep_pocket_chip_evacuation_posts_and_replays() {
    let mut case = fixture::deep_annulus();
    case.fixtures.push(
        Fixture::box_from_bounds(
            "side clamp",
            Point3::new(14.0, -3.0, -10.0),
            Point3::new(17.0, 3.0, 2.0),
        )
        .unwrap(),
    );
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let levels = PlanarLevels { part: &case.part };
    let params = RoughingParams {
        floor: fixture::DEEP_FLOOR,
        stepdown: 2.0,
        ..parameters()
    };
    let pocket = Pocket {
        params,
        levels: &levels,
        feed_mm_min: FEED / 3.0,
        entry_feed_mm_min: ENTRY_FEED,
    };
    let path = build(
        &case,
        &chart,
        &pocket,
        &stock,
        Rigid::identity(),
        params,
        None,
    )
    .unwrap();
    let moves: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .collect();
    let mut retracts = 0;
    let mut returns = 0;
    for (index, motion) in moves.iter().enumerate() {
        if !motion.tag.chip_clearance {
            continue;
        }
        match motion.kind {
            MoveKind::Retract => {
                retracts += 1;
                let [start, raised] = [motion.curve.start(), motion.curve.end()];
                let back = moves[index + 1];
                assert!(back.tag.chip_clearance && back.kind == MoveKind::Link);
                assert!(matches!(back.feed, Feed::PerMinute(feed) if feed > 0.0));
                assert!(matches!(motion.feed, Feed::PerMinute(feed) if feed > 0.0));
                assert_eq!(back.curve.start(), raised);
                assert_eq!(back.curve.end(), start);
                assert_eq!(raised.truncate(), start.truncate());
                assert!(raised.z >= fixture::DEEP_STOCK_TOP + CLEARANCE - TOL);
                assert!(start.z < -2.5 * 2.0 * RADIUS, "clear at {start:?}");
                // The other branch of this same part is an open outside band.
                assert!(
                    start.truncate().length() < fixture::POCKET_RADIUS,
                    "clear at {start:?}"
                );
            }
            MoveKind::Link => returns += 1,
            kind => panic!("unexpected chip evacuation move {kind:?}"),
        }
    }
    assert!(retracts >= 2, "chip evacuation retracts: {retracts}");
    assert_eq!(returns, retracts);

    case.operations.push(operation(path));
    let posted = post_case(&case, POSTS).unwrap();
    let replay = posted.replay(&case, 0.18).unwrap();
    let metrics = replay.measure(&case, 0.18).unwrap();
    assert_pass(&replay.fidelity_gates);
    assert!(metrics.collisions.is_empty(), "{:?}", metrics.collisions);
    assert_eq!(metrics.gouge_max_mm, 0.0);
    let after = posted.program.cycle_time_jerk_s.unwrap();
    for span in &mut case.operations[0].path.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            moves.retain(|motion| !motion.tag.chip_clearance);
        }
    }
    let before = post_case(&case, POSTS)
        .unwrap()
        .program
        .cycle_time_jerk_s
        .unwrap();
    assert!(after > before, "cycle time {before:.2} s → {after:.2} s");
    eprintln!(
        "Deep pocket coupon: {retracts} chip clears, {before:.2} s → {after:.2} s (+{:.2} s)",
        after - before
    );
}

#[test]
#[ignore = "WP-22 posted oracle and ci-profile timing tier"]
fn pocket_coupon_posted() {
    let (gates, _) = acceptance(Point2::ZERO, DQuat::IDENTITY, true);
    assert_pass(&gates);
}

#[test]
#[ignore = "WP-22 tilted fixed-axis posted oracle"]
fn adaptive_coupon_tilted_posted() {
    let tilted =
        DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians());
    let (gates, _) = acceptance(Point2::ZERO, tilted, false);
    assert_pass(&gates);
}

#[test]
#[ignore = "WP-22 fractional-cell posted engagement replay"]
fn adaptive_coupon_fractional_phase() {
    let (reference_gates, reference) = acceptance(Point2::ZERO, DQuat::IDENTITY, false);
    let shift = Point2::new(0.37, -0.23) * (RADIUS / 22.0);
    let (fraction_gates, fraction) = acceptance(shift, DQuat::IDENTITY, false);
    assert_pass(&reference_gates);
    assert_pass(&fraction_gates);
    assert!(
        (reference - fraction).abs() <= 5.0,
        "{reference}° versus {fraction}°"
    );
}

#[test]
#[ignore = "WP-22 conventional milling posted stock replay"]
fn adaptive_coupon_conventional() {
    let requested = CutDirection::Conventional;
    let (case, _, _, _, _) = plan_coupon(Point2::ZERO, DQuat::IDENTITY, false, requested);
    let posted = post_case(
        &case,
        L4Options {
            setup: Some("mount"),
            ..POSTS
        },
    )
    .unwrap();
    let replay = posted.replay(&case, PITCH).unwrap();
    let quality = engagement(&case, &replay.sweep.motion, requested).quality;
    assert_pass(&[
        quality.direction_gate(),
        quality.air_gate(0.20),
        quality.air_distance_gate(0.20),
        quality.link_gate(),
    ]);
}

#[test]
#[ignore = "WP-22 planner mutation and linked schedule oracle"]
fn skipped_level_fails_schedule_gate() {
    let mut case = fixture::annulus(Point2::ZERO);
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let levels = PlanarLevels { part: &case.part };
    let skip = MutantLevels {
        source: &levels,
        fault: LevelMutation::Skip,
    };
    let params = parameters();
    let reference = Adaptive {
        params,
        levels: &levels,
        feed_mm_min: FEED,
        entry_feed_mm_min: ENTRY_FEED,
    };
    let mutation = Adaptive {
        levels: &skip,
        ..reference
    };
    let reference = build(
        &case,
        &chart,
        &reference,
        &stock,
        Rigid::identity(),
        params,
        None,
    )
    .unwrap();
    let broken = build(
        &case,
        &chart,
        &mutation,
        &stock,
        Rigid::identity(),
        params,
        None,
    )
    .unwrap();
    case.operations.push(operation(reference));
    let origins = motion(&case, Level::L3).unwrap().origins;
    let (good, _) = schedule_gate(&origins, Unit3::Z, params);
    assert!(good.pass, "{good:?}");
    case.operations[0] = operation(broken);
    let origins = motion(&case, Level::L3).unwrap().origins;
    let (failed, _) = schedule_gate(&origins, Unit3::Z, params);
    assert!(!failed.pass, "{failed:?}");
    assert_eq!(failed.location.unwrap().op_id.as_deref(), Some(OP));
}

#[test]
#[ignore = "WP-22 planner mutation and linked air-entry oracle"]
fn treating_open_edges_as_closed_fails_air_entry_gate() {
    let mut case = fixture::annulus(Point2::ZERO);
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let levels = PlanarLevels { part: &case.part };
    let closed = MutantLevels {
        source: &levels,
        fault: LevelMutation::CloseEdges,
    };
    let params = RoughingParams {
        stepdown: 2.0,
        ..parameters()
    };
    let make = |family: &dyn LevelFamily| {
        let pattern = Adaptive {
            params,
            levels: family,
            feed_mm_min: FEED,
            entry_feed_mm_min: ENTRY_FEED,
        };
        build(
            &case,
            &chart,
            &pattern,
            &stock,
            Rigid::identity(),
            params,
            None,
        )
    };
    let reference = make(&levels).unwrap();
    let mutation = make(&closed).unwrap();
    case.operations.push(operation(reference));
    let origins = motion(&case, Level::L3).unwrap().origins;
    assert!(entry_gate(&origins, Point3::ZERO, Unit3::Z).pass);
    case.operations[0] = operation(mutation);
    let origins = motion(&case, Level::L3).unwrap().origins;
    let failed = entry_gate(&origins, Point3::ZERO, Unit3::Z);
    assert!(!failed.pass, "{failed:?}");
    assert_eq!(failed.name, "open-and-enclosed-entry");
}

#[test]
#[ignore = "WP-22 planner mutation and analytic wall allowance oracle"]
fn dropping_radial_allowance_fails_the_exact_centre_domain_gate() {
    let mut case = fixture::annulus(Point2::ZERO);
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let levels = PlanarLevels { part: &case.part };
    let no_allowance = MutantLevels {
        source: &levels,
        fault: LevelMutation::RemoveRadialAllowance,
    };
    let params = RoughingParams {
        stepdown: 2.0,
        ..parameters()
    };
    let reference = Adaptive {
        params,
        levels: &levels,
        feed_mm_min: FEED,
        entry_feed_mm_min: ENTRY_FEED,
    };
    let mutation = Adaptive {
        levels: &no_allowance,
        ..reference
    };
    let reference = build(
        &case,
        &chart,
        &reference,
        &stock,
        Rigid::identity(),
        params,
        None,
    )
    .unwrap();
    let mutation = build(
        &case,
        &chart,
        &mutation,
        &stock,
        Rigid::identity(),
        params,
        None,
    )
    .unwrap();
    case.operations.push(operation(reference));
    let origins = motion(&case, Level::L3).unwrap().origins;
    assert!(geometry_gates(&origins, Point3::ZERO, Unit3::Z)[0].pass);

    case.operations[0] = operation(mutation);
    let origins = motion(&case, Level::L3).unwrap().origins;
    let [gate, _] = geometry_gates(&origins, Point3::ZERO, Unit3::Z);
    assert!(!gate.pass, "{gate:?}");
    assert_eq!(gate.name, "exact-centre-domain");
    assert_eq!(gate.location.unwrap().op_id.as_deref(), Some(OP));
}

#[test]
fn slot_and_direction_mutations_fail_independent_engagement_gates() {
    let mut case = fixture::annulus(Point2::ZERO);
    case.stock = StockShape::Box {
        min: [-5.0, -5.0, -1.0],
        max: [5.0, 0.0, 0.0],
    };
    let stroke = |y, reverse| {
        let from = Point3::new(-2.0, y, -0.5);
        let to = Point3::new(2.0, y, -0.5);
        let (from, to) = if reverse { (to, from) } else { (from, to) };
        operation(Toolpath {
            op: OpId(OP.into()),
            tool: ToolId("flat3".into()),
            tolerance: Default::default(),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(from, to).unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(FEED),
                    tag: Default::default(),
                }],
            }],
        })
    };
    // The straight stock boundary intersects the leading arc at exactly
    // 70° and a full-width residue sweep contacts the entire semicircle.
    let side = RADIUS * TARGET_DEG.to_radians().cos();
    case.operations.push(stroke(side, false));
    let side_cut = engagement(
        &case,
        &motion(&case, Level::L3).unwrap(),
        CutDirection::Climb,
    );
    assert_eq!(side_cut.peak, TARGET_DEG);
    assert!(peak_gate(&side_cut).pass);
    assert!(side_cut.quality.direction_gate().pass);

    case.operations[0] = stroke(side, true);
    let reversed_motion = motion(&case, Level::L3).unwrap();
    let reversed = engagement(&case, &reversed_motion, CutDirection::Climb);
    assert_eq!(reversed.peak, TARGET_DEG);
    let failure = reversed.quality.direction_gate();
    assert!(!failure.pass);
    assert!((failure.value.unwrap() - 4.0).abs() < 1e-8);
    assert_eq!(failure.location.unwrap().op_id.as_deref(), Some(OP));
    let conventional = engagement(&case, &reversed_motion, CutDirection::Conventional);
    assert!(conventional.quality.direction_gate().pass);

    case.operations[0] = stroke(-2.5, false);
    let slot = engagement(
        &case,
        &motion(&case, Level::L3).unwrap(),
        CutDirection::Climb,
    );
    assert_eq!(slot.peak, 180.0);
    let failure = peak_gate(&slot);
    assert!(!failure.pass);
    assert_eq!(failure.location.unwrap().op_id.as_deref(), Some(OP));
}

#[test]
fn missing_allowance_and_sharp_join_fail_geometry_oracles() {
    let cuts = |xy: &[Point2]| {
        xy.windows(2)
            .enumerate()
            .map(|(item, pair)| {
                let pose = |q: Point2| chipwise_toolpath::Pose {
                    tip: q.extend(-0.65),
                    axis: Unit3::Z,
                };
                MoveOrigin {
                    op_id: OP.into(),
                    span: 0,
                    item,
                    kind: MoveKind::Cut,
                    from: pose(pair[0]),
                    to: pose(pair[1]),
                    tag: Default::default(),
                    chord_bound_mm: 0.0,
                }
            })
            .collect::<Vec<_>>()
    };
    let wall = fixture::PART_RADIUS + RADIUS;
    let with_allowance = wall + ALLOWANCE + 0.005;
    let p = Point2::new(with_allowance, 0.0);
    let q = Point2::new(with_allowance, 0.10);
    let r = Point2::new(with_allowance, 0.20);
    let good = geometry_gates(&cuts(&[p, q, r]), Point3::ZERO, Unit3::Z);
    assert!(good.iter().all(|gate| gate.pass));
    let no_allowance = cuts(&[Point2::new(wall, 0.0), Point2::new(wall, 0.10)]);
    let [allowance, _] = geometry_gates(&no_allowance, Point3::ZERO, Unit3::Z);
    assert!(!allowance.pass);
    assert_eq!(allowance.name, "exact-centre-domain");
    assert_eq!(allowance.location.unwrap().item, Some(0));
    let right_angle = cuts(&[p, q, q + Point2::new(0.10, 0.0)]);
    let [centre, radius] = geometry_gates(&right_angle, Point3::ZERO, Unit3::Z);
    assert!(centre.pass);
    assert!(!radius.pass);
    assert_eq!(radius.name, "min-cut-radius");
    assert_eq!(radius.location.unwrap().item, Some(1));
}
