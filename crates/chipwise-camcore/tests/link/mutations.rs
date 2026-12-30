#[path = "audit.rs"]
mod audit;

use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Chart, FaceId, FaceInfo, Part, Point3, PointIn, Rigid, SurfaceHint, TriMesh, Unit3,
    UnitIn, Vec3,
    glam::{DMat3, DQuat},
};
use chipwise_stockview::{AnalyticStock, DexelSettings, DexelStock, StockBlank, StockView};
use chipwise_toolpath::{Feed, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};
use rayon::ThreadPoolBuilder;

use crate::{
    axis::{Admissible, SolverAxes},
    chart::PlaneChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, FinishStockLimit, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind,
        resolve,
    },
};

use super::{
    Between, EntrySelection, EntryStyle, FinishStockLimits, LeadSelection, LeadStyle, LinkKind,
    LinkOptions, LinkReport, StandardLinker, StockLinking, TestFault, TestLink,
};

struct Rows(Vec<Pass>);

impl Pattern for Rows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

fn row(id: u32, start: Point3, end: Point3) -> Pass {
    Pass::Poses {
        info: PassInfo::cut(id, start.z),
        samples: [start, end]
            .into_iter()
            .map(|tip| PoseSample {
                tip,
                axis: Unit3::Z,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.0),
                contact: None,
                tag: Default::default(),
            })
            .collect(),
    }
}

#[test]
fn retreat_never_invents_a_pose_within_an_axis_change() {
    let Pass::Poses { info, mut samples } = row(1, Point3::ZERO, Vec3::X) else {
        unreachable!()
    };
    let mut end = samples[1].clone();
    end.tip = 2.0 * Vec3::X;
    end.axis = Unit3::new(Vec3::Z + Vec3::Y).unwrap();
    samples.push(end);
    let mut pass = super::ResolvedPass {
        info,
        samples,
        curves: vec![],
        guide_parameters: Some(vec![0.0, 1.0, 2.0]),
        axis_decisions: vec![],
        off_contact: vec![],
        split_before: None,
        split_after: Some(super::SplitReason::PoseCollision),
    };
    let shorter = pass
        .retained_after_backoff(0.25, true)
        .unwrap()
        .piece(&pass)
        .unwrap();
    assert_eq!(shorter.samples, pass.samples[..2]);
    assert_eq!(shorter.guide_parameters.unwrap(), [0.0, 1.0]);
    pass.samples[2].axis = Unit3::Z;
    let straight = pass
        .retained_after_backoff(0.25, true)
        .unwrap()
        .piece(&pass)
        .unwrap();
    assert_eq!(straight.samples[2].tip, 1.75 * Vec3::X);
    assert_eq!(straight.guide_parameters.unwrap(), [0.0, 1.0, 1.75]);
}

struct Coupon {
    part: TriMesh,
    assembly: Assembly,
    blank: StockBlank,
    rows: Rows,
    /// Programmed rapid rate, mm/min; none rapids at the link feed.
    rapid: Option<f64>,
    /// A block the user placed in the setup, which no tool may touch.
    keep_out: Option<TriMesh>,
    /// Where the plane chart lies in the part frame.
    chart: Rigid<Chart, Part>,
}

impl Coupon {
    fn new(bounds: Aabb3, rows: Vec<Pass>) -> Self {
        let part = box_part();
        let diameter = 0.5;
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Flat { diameter }, 2.5).unwrap(),
            AssemblyGeometry {
                stickout: 3.0,
                shank_diameter: diameter,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        Self {
            part,
            assembly,
            blank: StockBlank::Box(bounds),
            rows: Rows(rows),
            rapid: None,
            keep_out: None,
            chart: Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap(),
        }
    }

    fn stock(&self) -> DexelStock {
        DexelStock::new(
            self.blank,
            DexelSettings {
                spacing: Some(0.12),
                finish_tolerance: 0.02,
            },
        )
        .unwrap()
    }

    fn scene(&self) -> ClearanceScene<'_> {
        let mut scene = ClearanceScene::new();
        scene
            .add_part("finished floor", &self.part, 0.0, 0.0)
            .unwrap();
        if let Some(keep_out) = &self.keep_out {
            scene
                .add_mesh("keep-out", ObstacleKind::Fixture, keep_out, 0.0)
                .unwrap();
        }
        scene
    }

    fn plan(
        &self,
        stock: &dyn StockView,
        options: LinkOptions,
        fault: Option<TestFault>,
    ) -> (Toolpath, LinkReport) {
        self.try_plan(stock, options, fault).unwrap()
    }

    fn try_plan(
        &self,
        stock: &dyn StockView,
        options: LinkOptions,
        fault: Option<TestFault>,
    ) -> Result<(Toolpath, LinkReport), PlanError> {
        self.link_resolved(stock, options, fault, |_| Vec::new())
    }

    fn link_resolved(
        &self,
        stock: &dyn StockView,
        options: LinkOptions,
        fault: Option<TestFault>,
        edit: impl FnOnce(&mut Vec<super::ResolvedPass>) -> Vec<(usize, usize)>,
    ) -> Result<(Toolpath, LinkReport), PlanError> {
        let chart = PlaneChart::new(self.chart);
        let job = OpInput {
            op: OpId("stock connector witness".into()),
            tool: ToolId("endmill".into()),
            chart: &chart,
            region: None,
            pattern: &self.rows,
            policy: &SolverAxes,
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: 0.0,
            clearance_margin: 1.0,
            feeds: MoveFeeds {
                rapid: self.rapid,
                cut: 100.0,
                lead: 50.0,
                plunge: 30.0,
                ramp: 70.0,
                link: 150.0,
                retract: 100.0,
            },
            parameters: Default::default(),
        };
        let scene = self.scene();
        let bvh = Bvh::new(&self.part);
        let env = PlanEnv {
            pose_obstacles: None,
            part: &self.part,
            part_bvh: &bvh,
            scene: &scene,
            assembly: &self.assembly,
            admissible: &Admissible::All,
            tolerance: audit::BUDGET,
            stock: None,
            cancellation: Default::default(),
            progress: None,
        };
        let mut resolved = resolve(&job, &env)?;
        let prepared_contacts = edit(&mut resolved.passes);
        let mut linker = StandardLinker::new(options, Some(stock));
        if let Some(fault) = fault {
            linker = linker.with_test_fault(fault);
        }
        let (spans, report) = if !prepared_contacts.is_empty() {
            let (spans, report, _) = linker.link_pieces(
                &resolved.passes,
                &job,
                &env,
                super::CutClearance::Resolved {
                    owed: crate::pipeline::Owed::ALL,
                    shortcuts: false,
                    prepared_contacts: &prepared_contacts,
                },
            )?;
            (spans, report)
        } else {
            linker.link_with_report(&resolved.passes, &job, &env)?
        };
        Ok((
            Toolpath {
                op: job.op,
                tool: job.tool,
                spans,
                tolerance: resolved.tolerance,
            },
            report,
        ))
    }
}

#[test]
fn contact_splits_do_not_authorize_cutting_across_an_omitted_piece() {
    use super::SplitReason;

    let tip = |x| Point3::new(x, 0.0, 1.0);
    let coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.6, -0.2, -0.4),
            max: Point3::new(0.6, 0.2, 0.5),
        },
        vec![
            row(0, tip(-1.5), tip(-0.2)),
            row(0, tip(-0.1), tip(0.1)),
            row(0, tip(0.2), tip(1.5)),
        ],
    );
    let mut options = LinkOptions::default();
    options.transfers.join_contact_transitions = true;
    options.transfers.max_stay_down_distance = Some(1.0);
    let stock = coupon.stock();
    let cases = [
        // Adjacent directed pieces in a prepared sequence may feed the join.
        (true, true, false, false, true),
        // The accepted tail is A, but C's authorized predecessor is B.
        (true, true, true, false, false),
        // Rechecking supplied cut geometry does not vouch for its contact sequence.
        (false, true, false, false, false),
        // An authored entry is independent of authorization to continue.
        (true, false, false, false, true),
        // Full retract takes precedence even for a genuine prepared handoff.
        (true, true, false, true, false),
    ];
    for (trusted, prepared, omitted, retract, fed_join) in cases {
        let mut policy = options.clone();
        policy.transfers.full_retract_between_pieces = retract;
        policy.schedule.skip_unlinkable = omitted;
        let (path, report) = coupon
            .link_resolved(&stock, policy, None, |passes| {
                passes[0].info.prepared_entry = true;
                passes[0].split_after = Some(SplitReason::ContactUnresolved);
                let next = if omitted { 2 } else { 1 };
                passes[next].info.prepared_entry = prepared;
                passes[next].split_before = Some(SplitReason::ContactUnresolved);
                // Make B impossible to enter while A and C remain above stock.
                if omitted {
                    for sample in &mut passes[1].samples {
                        sample.tip.z = 0.2;
                    }
                    passes[1].info.prepared_entry = true;
                    vec![(1, 2)]
                } else if trusted {
                    vec![(0, 1)]
                } else {
                    vec![]
                }
            })
            .unwrap();
        let linked: Vec<_> = report
            .pieces
            .iter()
            .map(|piece| piece.piece_index)
            .collect();
        let expected: &[usize] = if omitted { &[0, 2] } else { &[0, 1, 2] };
        assert_eq!(linked, expected);
        assert_eq!(report.omitted.len(), usize::from(omitted));
        let target = if omitted { 0.2 } else { -0.1 };
        let has_fed_join = path.spans.iter().any(|span| matches!(
            span,
            Span::Simultaneous { samples, .. } if samples.windows(2).any(|pair|
                pair[0].tip == tip(-0.2) && pair[1].tip == tip(target) && pair[1].kind == MoveKind::Cut)
        ));
        assert_eq!(
            has_fed_join,
            fed_join,
            "{:?}",
            (trusted, prepared, omitted, retract)
        );
        if retract {
            assert_eq!(report.pieces[1].incoming, LinkKind::FullRetract);
        }
    }
}

#[test]
fn short_contact_join_still_checks_a_fixture_at_the_shank() {
    use super::SplitReason;

    let tip = |x| Point3::new(x, 0.0, 1.0);
    let start = tip(-0.0075);
    let end = tip(0.0075);
    let mut coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.6, -0.2, -0.4),
            max: Point3::new(0.6, 0.2, 0.5),
        },
        vec![row(0, tip(-0.5), start), row(0, end, tip(0.5))],
    );
    // A 15 µm join is below the existing 20 µm part tolerance credit.
    // The fixture reaches the shank at the midpoint, above the flutes.
    coupon.assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 0.004 }, 0.08).unwrap(),
        AssemblyGeometry {
            stickout: 0.20,
            shank_diameter: 0.004,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut options = LinkOptions::default();
    options.transfers.join_contact_transitions = true;
    options.transfers.max_stay_down_distance = Some(1.0);
    let stock = coupon.stock();
    for blocked in [false, true] {
        coupon.keep_out = blocked.then(|| {
            block(
                Point3::new(-0.002, -0.01, 1.10),
                Point3::new(0.002, 0.01, 1.13),
            )
        });
        let (path, report) = coupon
            .link_resolved(&stock, options.clone(), None, |passes| {
                passes[0].split_after = Some(SplitReason::ContactUnresolved);
                passes[1].split_before = Some(SplitReason::ContactUnresolved);
                vec![(0, 1)]
            })
            .unwrap();
        assert_eq!(report.pieces.len(), 2);
        let fed = path.spans.iter().any(|span| {
            matches!(
                span,
                Span::Simultaneous { samples, .. } if samples.windows(2).any(|pair|
                    pair[0].tip == start && pair[1].tip == end && pair[1].kind == MoveKind::Cut)
            )
        });
        assert_eq!(fed, !blocked, "fixture present: {blocked}");
    }
}

#[test]
fn on_demand_finish_replays_only_the_earlier_layer() {
    let bounds = Aabb3 {
        min: Point3::new(-0.6, -0.2, -0.4),
        max: Point3::new(0.6, 0.2, 0.9),
    };
    let upper = row(0, Point3::new(-1., 0., 0.45), Point3::new(1., 0., 0.45));
    let lower = row(1, Point3::X, -Point3::X);
    let coupon = Coupon::new(bounds, vec![upper, lower.clone()]);
    let stock = coupon.stock();
    let mut policy = finish_options(0.5);
    policy.stock.finish.as_mut().unwrap().max_width_mm = 0.51;
    let refused = |error: PlanError| {
        assert_eq!(error.kind, PlanErrorKind::ExcessFinishStock);
        let evidence = error.finish_stock.unwrap();
        assert_eq!(evidence.dimension, FinishStockLimit::Depth);
        assert!(evidence.observed_mm.unwrap() > evidence.checked_limit_mm);
    };
    refused(coupon.try_plan(&stock, policy.clone(), None).unwrap_err());
    policy.stock.linking = StockLinking::OnDemand;
    refused(
        coupon
            .try_plan(&stock, policy.clone(), Some(TestFault::SkipStockCommits))
            .unwrap_err(),
    );
    // A read-only provider cannot turn an earlier move into proof of removal.
    let analytic = AnalyticStock::new(coupon.blank, 0.02).unwrap();
    refused(
        coupon
            .try_plan(&analytic, policy.clone(), None)
            .unwrap_err(),
    );
    for local in [false, true] {
        policy.stock.local_clearance = local;
        let (path, report) = coupon.plan(&stock, policy.clone(), None);
        assert_eq!(report.pieces.len(), 2);
        assert_eq!(report.stock_commits, 1);
        assert!(audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.);
    }
    // A cut cannot supply its own clearance, nor can a different row.
    for prior in [
        Vec::new(),
        vec![row(
            0,
            Point3::new(-1., 0.8, 0.45),
            Point3::new(1., 0.8, 0.45),
        )],
    ] {
        let mut rows = prior;
        rows.push(lower.clone());
        let shifted = Coupon::new(bounds, rows);
        refused(shifted.try_plan(&stock, policy.clone(), None).unwrap_err());
    }
}

#[test]
fn on_demand_rechecks_successive_layers_but_leaves_clear_batches_alone() {
    let bounds = Aabb3 {
        min: Point3::new(-0.2, -0.65, -0.4),
        max: Point3::new(0.2, 0.65, 1.2),
    };
    // Run along Y. Every lower stroke needs the one above it, including
    // after the first replay. One rewind to the original blank won't do.
    let rows = |levels: &[f64]| {
        levels
            .iter()
            .enumerate()
            .map(|(i, &z)| {
                let offset = Vec3::Z * z;
                let along = if i % 2 == 0 { Vec3::Y } else { -Vec3::Y };
                row(i as u32, offset - along, offset + along)
            })
            .collect()
    };
    let layers = Coupon::new(bounds, rows(&[0.8, 0.4, 0.0]));
    let stock = layers.stock();
    let mut policy = finish_options(0.5);
    policy.stock.linking = StockLinking::OnDemand;
    policy.stock.finish.as_mut().unwrap().max_width_mm = 0.51;
    let (path, report) = layers.plan(&stock, policy.clone(), None);
    assert_eq!(report.stock_commits, 2);
    assert_eq!(report.pieces.len(), 3);
    audit::audit(&path, &layers.scene(), &layers.assembly, &stock).unwrap();

    let skin = Coupon::new(bounds, rows(&[1.15, 1.1, 1.05]));
    let (_, clear) = skin.plan(&stock, policy.clone(), None);
    assert_eq!(clear.stock_commits, 0);
    assert_eq!(clear.pieces.len(), 3);
    // Removal from the first operation was private. Skipping the middle
    // layer in a new job must fail even on the very same stock object.
    let missing = Coupon::new(bounds, rows(&[0.8, 0.0]));
    let error = missing.try_plan(&stock, policy, None).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::ExcessFinishStock);
    let evidence = error.finish_stock.unwrap();
    assert_eq!(evidence.dimension, FinishStockLimit::Depth);
    // A witness can be a stock sample within one cell of the cut surface.
    let height = evidence.observed_mm.unwrap();
    assert!(height > evidence.checked_limit_mm);
    assert!((height - 0.8).abs() <= stock.spacing()[2], "{evidence:?}");
}

#[test]
fn finish_stock_refuses_excess_height_with_a_midspan_off_axis_witness() {
    let coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.2, 0.1, -0.4),
            max: Point3::new(0.2, 0.2, 1.0),
        },
        vec![row(0, -Point3::X, Point3::X)],
    );
    let stock = AnalyticStock::new(coupon.blank, 0.02).unwrap();
    let error = coupon
        .try_plan(&stock, finish_options(0.2), None)
        .unwrap_err();
    assert_eq!(
        error.kind,
        crate::pipeline::PlanErrorKind::ExcessFinishStock
    );
    let point = error.location.unwrap();
    assert!(point.x.abs() < 0.01 && (0.1..0.2).contains(&point.y));
    assert_eq!(point.z, 0.0);
    // The witness is off-axis. The uncut path remains on the original row.
    let trace = &error.omitted.as_deref().unwrap().traces[0];
    assert_eq!(trace.code.as_str(), "plan.finish_stock");
    assert!(trace.tips.iter().all(|tip| tip[1] == 0.0));
    assert_eq!(trace.tips[0], (-Point3::X).to_array());
    assert_eq!(trace.tips.last(), Some(&Point3::X.to_array()));
    let evidence = error.finish_stock.expect("depth evidence");
    assert_eq!(evidence.dimension, FinishStockLimit::Depth);
    assert!((evidence.observed_mm.unwrap() - 1.).abs() < 0.005);
    assert_eq!(evidence.configured_limit_mm, 0.2);
    assert_eq!(evidence.checked_limit_mm, 0.2 + audit::BUDGET.total());
    let finding = error.finding();
    assert_eq!(finding.class, chipwise_finding::Class::Excess);
    assert_eq!(finding.limit, Some(0.2));
    assert_eq!(finding.observed, evidence.observed_mm);
    assert_eq!(finding.at.unwrap().xyz, point.to_array());
    assert!(
        error.message.contains("Incoming stock stands 1.00 mm"),
        "{error}"
    );
}

#[test]
fn finish_stock_allows_a_shallow_skin_and_refuses_a_deeper_full_width_slot() {
    for (height, refused) in [(0.18, false), (0.37, true)] {
        let coupon = Coupon::new(
            Aabb3 {
                min: Point3::new(-0.8, -0.6, -0.4),
                max: Point3::new(0.8, 0.6, height),
            },
            vec![row(0, -Point3::X, Point3::X)],
        );
        let stock = AnalyticStock::new(coupon.blank, 0.02).unwrap();
        let result = coupon.try_plan(&stock, finish_options(0.5), None);
        if refused {
            let error = result.unwrap_err();
            assert_eq!(
                error.kind,
                crate::pipeline::PlanErrorKind::ExcessFinishStock
            );
            assert!(error.location.is_some());
            let evidence = error.finish_stock.expect("width evidence");
            let FinishStockLimit::EquivalentWidth {
                contact_rad,
                checked_angle_rad,
                sample_height_mm,
            } = evidence.dimension
            else {
                panic!("expected angular engagement, got {evidence:?}");
            };
            assert!(contact_rad > 0. && contact_rad <= std::f64::consts::PI);
            assert!(sample_height_mm > 0.0 && sample_height_mm < height);
            assert!(checked_angle_rad > 0. && checked_angle_rad < contact_rad);
            let immersion = evidence.observed_mm.unwrap();
            assert!((0.415..0.425).contains(&immersion), "{evidence:?}");
            assert_eq!(evidence.configured_limit_mm, 0.2);
            assert_eq!(evidence.checked_limit_mm, 0.2 + audit::BUDGET.total());
            let finding = error.finding();
            assert_eq!(finding.class, chipwise_finding::Class::Excess);
            assert_eq!(finding.observed, Some(immersion));
            assert_eq!(finding.limit, Some(0.2));
            assert!(
                error.message.contains("flank contact")
                    && error
                        .message
                        .contains(&format!("{:.1}°", contact_rad.to_degrees()))
                    && error
                        .message
                        .contains(&format!("{:.1}°", checked_angle_rad.to_degrees()))
                    && !error.message.contains("0.42 mm"),
                "{error}"
            );
        } else {
            assert!(result.unwrap().0.cutting_length() > 0.0);
        }
    }
}

#[test]
fn finish_stock_unresolved_wall_sweep_has_no_excess_measurement() {
    let coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.2, 0.1, -0.4),
            max: Point3::new(0.2, 0.2, 1.0),
        },
        vec![row(0, -Point3::X, Point3::X)],
    );
    let stock = AnalyticStock::new(coupon.blank, 0.02).unwrap();
    let mut options = finish_options(0.2);
    options.stock.finish_wall = true;
    // A checked wall band wider than the cutter radius leaves no axial
    // sweep cylinder. The query cannot certify that band.
    options.stock.finish.as_mut().unwrap().max_width_mm = 0.3;
    let error = coupon.try_plan(&stock, options, None).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::FinishStockUnresolved);
    let evidence = error.finish_stock.unwrap();
    assert_eq!(evidence.dimension, FinishStockLimit::Width);
    assert_eq!(evidence.configured_limit_mm, 0.3);
    assert_eq!(evidence.checked_limit_mm, 0.3 + audit::BUDGET.total());
    assert_eq!(evidence.observed_mm, None);
    let finding = error.finding();
    assert_eq!(finding.code.as_str(), "plan.finish_stock_unresolved");
    assert_eq!(
        error.omitted.as_deref().unwrap().traces[0].code,
        finding.code
    );
    assert_eq!(finding.class, chipwise_finding::Class::Inconclusive);
    assert_eq!(finding.observed, None);
    assert_eq!(finding.at.unwrap().xyz, error.location.unwrap().to_array());
}

#[test]
fn finishing_enforces_both_operation_and_pass_axial_limits() {
    let pass = |id, y, skin| {
        let mut piece = row(id, Point3::new(-2., y, 0.), Point3::new(2., y, 0.));
        let Pass::Poses { info, .. } = &mut piece else {
            unreachable!()
        };
        info.finish_axial_limit_mm = Some(skin);
        piece
    };
    let coupon_with_skin = |skin| {
        Coupon::new(
            Aabb3 {
                min: Point3::new(-0.8, -0.8, -0.4),
                max: Point3::new(0.8, 0.8, 0.36),
            },
            vec![pass(0, -0.5, 0.42), pass(1, 0.5, skin)],
        )
    };
    let strict_band = coupon_with_skin(0.04);
    let loose_passes = coupon_with_skin(0.42);
    let stock = AnalyticStock::new(strict_band.blank, 0.02).unwrap();
    for (wall, width) in [(true, 0.06), (false, 0.6)] {
        let mut options = finish_options(0.8);
        options.stock.finish_wall = wall;
        let global = options.stock.finish.as_mut().unwrap();
        global.max_width_mm = width;
        global.skin_mm = 0.5;
        let error = strict_band
            .try_plan(&stock, options.clone(), None)
            .unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::ExcessFinishStock);
        assert!(error.location.unwrap().y > 0.0, "{error}");
        assert!(loose_passes.try_plan(&stock, options.clone(), None).is_ok());

        let global = options.stock.finish.as_mut().unwrap();
        global.max_depth_mm = 0.18;
        global.skin_mm = 0.18;
        let error = loose_passes.try_plan(&stock, options, None).unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::ExcessFinishStock);
        assert!(error.location.unwrap().y < 0.0, "{error}");
    }

    assert_eq!(
        loose_passes
            .try_plan(&stock, LinkOptions::default(), None)
            .unwrap_err()
            .kind,
        PlanErrorKind::InvalidInput
    );
}

fn finish_options(max_depth_mm: f64) -> LinkOptions {
    LinkOptions {
        stock: crate::link::StockOptions {
            linking: StockLinking::Incoming,
            finish: Some(FinishStockLimits {
                max_depth_mm,
                skin_mm: 0.2,
                max_width_mm: 0.2,
            }),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn box_part() -> TriMesh {
    block(Point3::new(-2.5, -1.3, -1.2), Point3::new(2.5, 1.3, -0.55))
}

fn block(min: Point3, max: Point3) -> TriMesh {
    let verts = (0..8)
        .map(|i| {
            Point3::new(
                if i & 1 == 0 { min.x } else { max.x },
                if i & 2 == 0 { min.y } else { max.y },
                if i & 4 == 0 { min.z } else { max.z },
            )
        })
        .collect::<Vec<_>>();
    let faces = vec![
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 6],
        [5, 7, 6],
        [0, 1, 4],
        [1, 5, 4],
        [2, 6, 3],
        [3, 6, 7],
        [0, 4, 2],
        [2, 4, 6],
        [1, 3, 5],
        [3, 7, 5],
    ];
    let face_of = vec![FaceId(0); faces.len()];
    TriMesh::new(
        verts,
        faces,
        face_of,
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap()
}

fn web(top: f64, cut_z: f64) -> Coupon {
    let p = |x, y| Point3::new(x, y, cut_z);
    Coupon::new(
        Aabb3 {
            min: Point3::new(-0.48, -0.8, -0.50),
            max: Point3::new(0.48, 0.8, top),
        },
        vec![
            row(1, p(-1.0, -0.6), p(-1.0, 0.0)),
            row(2, p(1.0, 0.0), p(1.0, 0.6)),
        ],
    )
}

fn web_options() -> LinkOptions {
    LinkOptions {
        transfers: crate::link::TransferOptions {
            min_lift_height: 0.45,
            max_stay_down_distance: Some(2.5),
            direct_link_max_length: 2.5,
            ..Default::default()
        },
        stock: crate::link::StockOptions {
            margin: 0.25,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn real_linker_ignoring_stock_emits_a_link_rejected_by_replay() {
    let coupon = web(0.85, 0.20);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let (baseline, report) = coupon.plan(&stock, web_options(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
    audit::audit(&baseline, &scene, &coupon.assembly, &stock).unwrap();

    // The same blank, without chronological local dexel commits. Disabling
    // the old swept probe still leaves the continuous stock proof in charge.
    let analytic = AnalyticStock::new(coupon.blank, 0.005).unwrap();
    let (legacy, report) = coupon.plan(&analytic, web_options(), Some(TestFault::IgnoreStock));
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
    audit::audit(&legacy, &scene, &coupon.assembly, &stock).unwrap();

    let chord = TestLink {
        from: Point3::new(-1., 0., 0.20),
        to: Point3::new(1., 0., 0.20),
    };
    let (mutant, report) = coupon.plan(
        &analytic,
        web_options(),
        Some(TestFault::IgnoreLinkStock(chord)),
    );
    assert_eq!(report.pieces[1].incoming, LinkKind::Direct);
    let failure = audit::audit(&mutant, &scene, &coupon.assembly, &stock).unwrap_err();
    assert_eq!(failure.item, 0);
    assert!(
        failure.violation == Some(audit::Violation::StockContact(MoveKind::Link)),
        "{failure:?}"
    );
}

#[test]
fn minimum_lift_transfers_clear_the_stock_top_by_its_gap() {
    let top = 0.85;
    let coupon = web(top, 0.20);
    let stock = coupon.stock();
    let height = |options: LinkOptions| {
        let (path, report) = coupon.plan(&stock, options, None);
        assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
        path.spans
            .iter()
            .filter_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            // A fed drop down a column may be a link too.
            .filter(|motion| {
                let d = motion.curve.end() - motion.curve.start();
                matches!(motion.kind, MoveKind::Link | MoveKind::Rapid) && d.x.hypot(d.y) > 1e-9
            })
            .map(|motion| motion.curve.start().z.min(motion.curve.end().z))
            .fold(f64::INFINITY, f64::min)
    };
    let margin = web_options().stock.margin;
    let flush = height(web_options());
    assert!(flush >= top + margin - 1e-6, "{flush}");
    let gap = 0.5;
    let clear = height({
        let mut policy = web_options();
        policy.transfers.min_lift_stock_gap = gap;
        policy
    });
    assert!(clear >= top + margin + gap - 1e-6, "{clear}");
}

#[test]
fn the_quickest_way_round_a_web_is_a_retract_when_rapids_are_fast() {
    // The second row is far beyond the web. A minimum lift over the web
    // feeds the whole way across; a retract rapids it.
    let p = |x, y| Point3::new(x, y, 0.20);
    let mut coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.48, -0.8, -0.50),
            max: Point3::new(0.48, 0.8, 0.85),
        },
        vec![
            row(1, p(-1.0, -0.6), p(-1.0, 0.0)),
            row(2, p(40.0, 0.0), p(40.0, 0.6)),
        ],
    );
    coupon.rapid = Some(10_000.0);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let options = {
        let mut policy = web_options();
        policy.transfers.max_stay_down_distance = None;
        policy
    };
    let (path, report) = coupon.plan(&stock, options.clone(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::FullRetract);
    audit::audit(&path, &scene, &coupon.assembly, &stock).unwrap();

    // Staying low lifts only over the web, however long that takes.
    let (path, report) = coupon.plan(
        &stock,
        {
            let mut policy = options.clone();
            policy.transfers.between = Between::StayLow;
            policy
        },
        None,
    );
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
    audit::audit(&path, &scene, &coupon.assembly, &stock).unwrap();

    // Without fast rapids the lift over the web is the quicker way.
    drop(scene);
    coupon.rapid = None;
    let (_, report) = coupon.plan(&stock, options, None);
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
}

#[test]
fn staying_low_stays_down_however_far_the_next_piece_is() {
    // Two rows 30 mm apart over open air, past any fixed stay-down reach.
    let p = |x, y| Point3::new(x, y, 0.20);
    let mut coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.48, -0.8, -0.50),
            max: Point3::new(0.48, 0.8, 0.0),
        },
        vec![
            row(1, p(0.0, -0.6), p(0.0, 0.0)),
            row(2, p(30.0, 0.0), p(30.0, 0.6)),
        ],
    );
    coupon.rapid = Some(10_000.0);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let options = {
        let mut policy = web_options();
        policy.transfers.max_stay_down_distance = None;
        policy
    };
    let (_, report) = coupon.plan(&stock, options.clone(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::FullRetract);
    let (path, report) = coupon.plan(
        &stock,
        {
            let mut policy = options;
            policy.transfers.between = Between::StayLow;
            policy
        },
        None,
    );
    assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
    audit::audit(&path, &scene, &coupon.assembly, &stock).unwrap();
}

#[test]
fn exterior_row_links_keep_the_stock_and_keep_out_checks() {
    let arrival = |coupon: &Coupon, between| {
        let stock = coupon.stock();
        let (path, report) = coupon.plan(
            &stock,
            {
                let mut policy = web_options();
                policy.transfers.between = between;
                policy.transfers.exterior_row_links = true;
                policy.clearance.retract_floor_point = Some(Point3::new(0., 0., 4.));
                policy
            },
            None,
        );
        audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
        report.pieces[1].incoming
    };
    for between in [Between::Quickest, Between::StayLow] {
        let mut coupon = web(0., 0.85);
        assert_eq!(arrival(&coupon, between), LinkKind::Direct);
        // A same-height shortcut across uncut stock or a clamp must fail.
        assert_ne!(arrival(&web(0.85, 0.2), between), LinkKind::Direct);
        coupon.keep_out = Some(block(
            Point3::new(-0.3, -0.8, 0.6),
            Point3::new(0.3, 0.8, 3.),
        ));
        assert_eq!(arrival(&coupon, between), LinkKind::FullRetract);
    }
}

#[test]
fn a_keep_out_lifts_only_the_links_that_pass_near_it() {
    // The retract surface stays over the block, as for any authored
    // keep-out. A lift over the web far from the block stays low; one
    // whose way across meets the block goes over it.
    let floor = {
        let mut policy = web_options();
        policy.clearance.retract_floor_point = Some(Point3::new(0.0, 0.0, 4.0));
        policy
    };
    let lowest_transfer = |coupon: &Coupon| {
        let stock = coupon.stock();
        let (path, report) = coupon.plan(&stock, floor.clone(), None);
        audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
        let top = path
            .spans
            .iter()
            .filter_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| {
                let (a, b) = (motion.curve.start(), motion.curve.end());
                a.x.min(b.x) < 0.0 && a.x.max(b.x) > 0.0
            })
            .map(|motion| motion.curve.start().z.min(motion.curve.end().z))
            .fold(f64::INFINITY, f64::min);
        (report.pieces[1].incoming, top)
    };
    let mut coupon = web(0.85, 0.20);
    coupon.keep_out = Some(block(
        Point3::new(10.0, -0.5, 0.9),
        Point3::new(11.0, 0.5, 3.0),
    ));
    let (far, low) = lowest_transfer(&coupon);
    assert_eq!(far, LinkKind::MinimumLift);
    assert!(low < 2.0, "{low}");

    coupon.keep_out = Some(block(
        Point3::new(-0.3, -0.8, 0.9),
        Point3::new(0.3, 0.8, 3.0),
    ));
    let (near, high) = lowest_transfer(&coupon);
    assert_eq!(near, LinkKind::FullRetract);
    assert!(high > 3.0, "{high}");
}

#[test]
fn a_piece_that_starts_where_the_last_one_ended_needs_no_link() {
    // The second row starts a roundoff away from the end of the first.
    let p = |x, y| Point3::new(x, y, 0.20);
    let coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.48, -0.8, -0.50),
            max: Point3::new(0.48, 0.8, 0.85),
        },
        vec![
            row(1, p(-1.0, -0.6), p(-1.0, 0.0)),
            row(2, p(-1.0, 1.0e-9), p(-1.0, 0.6)),
        ],
    );
    let stock = coupon.stock();
    let (path, report) = coupon.plan(&stock, web_options(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::Direct);
    audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
}

#[test]
fn a_local_transfer_that_may_rapid_is_lifted_to_the_rapid_margin() {
    // The lift over the web clears the stock by the link margin alone. A
    // strategy that lets proved transfers rapid gets the lift raised to the
    // rapid margin, so the transfer is a rapid and not a fed move.
    let coupon = web(0.85, 0.20);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let transfer = |options: LinkOptions| {
        let (path, report) = coupon.plan(&stock, options, None);
        assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
        audit::audit(&path, &scene, &coupon.assembly, &stock).unwrap();
        path.spans
            .iter()
            .filter_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .find(|motion| {
                let d = motion.curve.end() - motion.curve.start();
                d.z.abs() < 1e-9 && (d.x.abs() - 2.0).abs() < 1e-9
            })
            .map(|motion| (motion.kind, motion.curve.start().z))
            .expect("a transfer across the web")
    };
    let (fed, low) = transfer(web_options());
    assert_eq!(fed, MoveKind::Link);
    let (rapid, high) = transfer({
        let mut policy = web_options();
        policy.transfers.rapid_air_links = true;
        policy
    });
    assert_eq!(rapid, MoveKind::Rapid);
    assert!(high >= low, "lift {low} -> {high} mm");
}

#[test]
fn a_lead_starts_in_the_slot_the_pieces_before_it_cut() {
    // Two rows open a slot through the blank. The third starts beside the
    // slot and leads in from its middle, which is solid in the stock from
    // before the operation. The linker replays the rows already linked and
    // then finds the lead's start in open air.
    let p = |x, y| Point3::new(x, y, 0.20);
    let coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-1.2, -0.8, -0.50),
            max: Point3::new(1.2, 0.8, 0.85),
        },
        vec![
            row(1, p(-0.15, -1.4), p(-0.15, 1.4)),
            row(2, p(0.15, 1.4), p(0.15, -1.4)),
            row(3, p(0.5, 0.0), p(1.8, 0.0)),
        ],
    );
    let stock = coupon.stock();
    let (path, report) = coupon.plan(
        &stock,
        LinkOptions {
            leads: crate::link::LeadOptions {
                inbound: vec![LeadStyle::TangentLine { length: 0.5 }, LeadStyle::None],
                cutting: true,
                ..Default::default()
            },
            stock: crate::link::StockOptions {
                margin: 0.1,
                ..Default::default()
            },
            ..Default::default()
        },
        None,
    );
    assert_eq!(
        report.pieces[2].lead_in,
        LeadSelection::Style {
            index: 0,
            scale: 1.0
        }
    );
    assert_eq!(report.pieces[2].lead_in_blocked, None);
    // The rows before it were replayed into the stock first.
    assert!(report.stock_commits >= 2, "{}", report.stock_commits);
    audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
}

#[test]
fn a_cutting_step_feeds_straight_to_the_next_row_only_when_asked() {
    // Two rows on either side of a web. Without a cutting step the tool
    // lifts over the web. With one it feeds across, cutting through it.
    let coupon = web(0.85, 0.20);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let (_, report) = coupon.plan(&stock, web_options(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);

    let (path, report) = coupon.plan(
        &stock,
        {
            let mut policy = web_options();
            policy.transfers.cutting_step_max_length = 2.5;
            policy
        },
        None,
    );
    assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
    audit::audit(&path, &scene, &coupon.assembly, &stock).unwrap();
    let steps: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|motion| motion.kind == MoveKind::Lead)
        .collect();
    let [step] = steps.as_slice() else {
        panic!("expected one fed step between the rows: {steps:?}");
    };
    assert!((step.curve.length() - 2.0).abs() < 1e-9);

    // A step longer than the limit is linked through air as before.
    let (_, report) = coupon.plan(
        &stock,
        {
            let mut policy = web_options();
            policy.transfers.cutting_step_max_length = 1.5;
            policy
        },
        None,
    );
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
}

#[test]
fn axial_moves_between_pieces_feed_only_near_the_stock() {
    let coupon = web(0.85, 0.20);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let options = {
        let mut policy = web_options();
        policy.transfers.full_retract_between_pieces = true;
        policy
    };
    let (path, _) = coupon.plan(&stock, options, None);
    audit::audit(&path, &scene, &coupon.assembly, &stock).unwrap();
    let moves: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .collect();
    // Each approach after the first rapids down its column and feeds the
    // rest, as a link through the air over the stock.
    let split: Vec<_> = moves
        .windows(2)
        .filter(|pair| {
            let down = |motion: &chipwise_toolpath::Move| {
                let d = motion.curve.end() - motion.curve.start();
                d.z < 0.0 && d.x.hypot(d.y) < 1e-9
            };
            pair[0].kind == MoveKind::Rapid
                && matches!(pair[1].kind, MoveKind::Link | MoveKind::Plunge)
                && down(pair[0])
                && down(pair[1])
        })
        .collect();
    assert!(!split.is_empty());
    for pair in split {
        let (rapid, fed) = (pair[0].curve.length(), pair[1].curve.length());
        assert!(fed < rapid, "rapid {rapid} mm, fed {fed} mm");
    }
}

#[test]
fn real_linker_ignoring_swept_stock_margin_emits_a_near_miss_rejected_by_audit() {
    let coupon = web(0.0, 0.13);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let mut options = web_options();
    // Crossing at the tested margin feeds 2 mm across after lifting 0.45 mm,
    // then drops 0.45 mm. Keep that route available to the unmutated test.
    options.transfers.max_stay_down_distance = Some(3.0);
    let (baseline, report) = coupon.plan(&stock, options.clone(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
    audit::audit_with_margin(
        &baseline,
        &scene,
        &coupon.assembly,
        &stock,
        options.stock.margin,
    )
    .unwrap();

    let margin = options.stock.margin;
    let (legacy, report) = coupon.plan(&stock, options.clone(), Some(TestFault::IgnoreStockMargin));
    assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
    audit::audit_with_margin(&legacy, &scene, &coupon.assembly, &stock, margin).unwrap();

    let chord = TestLink {
        from: Point3::new(-1., 0., 0.13),
        to: Point3::new(1., 0., 0.13),
    };
    let (mutant, report) = coupon.plan(
        &stock,
        options,
        Some(TestFault::IgnoreLinkStockMargin(chord)),
    );
    assert_eq!(report.pieces[1].incoming, LinkKind::Direct);
    let failure =
        audit::audit_with_margin(&mutant, &scene, &coupon.assembly, &stock, margin).unwrap_err();
    assert_eq!(failure.item, 0);
    assert!(
        failure.violation == Some(audit::Violation::StockMargin),
        "{failure:?}"
    );
    // Replay without the margin would accept this physically collision-free
    // link. The swept clearance limit is the independent failure oracle.
    audit::audit(&mutant, &scene, &coupon.assembly, &stock).unwrap();
}

#[test]
fn minimum_lift_remains_available_beyond_stay_down_distance() {
    let coupon = web(0.85, 0.20);
    let stock = coupon.stock();
    let options = {
        let mut policy = web_options();
        policy.transfers.max_stay_down_distance = Some(0.1);
        policy.transfers.direct_link_max_length = 0.1;
        policy
    };
    let (path, report) = coupon.plan(&stock, options, None);
    assert_eq!(report.pieces[1].incoming, LinkKind::MinimumLift);
    audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
}

fn batch_window() -> (Coupon, LinkOptions) {
    let p = |x, y| Point3::new(x, y, 0.20);
    let mut rows = (0..14)
        .map(|id| {
            let y = -0.65 + f64::from(id) * 0.10;
            let sides = if id % 2 == 0 {
                [-1.85, 1.85]
            } else {
                [1.85, -1.85]
            };
            row(id, p(sides[0], y), p(sides[1], y))
        })
        .collect::<Vec<_>>();
    // The first batch cuts a slot considerably wider than the cutter. Its
    // last piece stops inside the slot to keep both link ends inside the
    // incoming solid blank.
    rows.extend([
        row(14, p(-1.85, 0.0), p(1.85, 0.0)),
        row(15, p(1.85, 0.0), p(0.45, 0.0)),
        row(16, p(-0.30, 0.0), p(0.10, 0.0)),
    ]);
    let coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-1.30, -0.9, 0.30),
            max: Point3::new(1.30, 0.9, 0.90),
        },
        rows,
    );
    let options = LinkOptions {
        entry: crate::link::EntryOptions {
            styles: vec![EntryStyle::FromOutsideStock { max_distance: 8.0 }],
            ..Default::default()
        },
        transfers: crate::link::TransferOptions {
            min_lift_height: 0.35,
            // Piece 17's own-cut return travels 0.35 mm up, 0.75 mm across and 0.35 mm down.
            max_stay_down_distance: Some(1.46),
            direct_link_max_length: 0.01,
            ..Default::default()
        },
        stock: crate::link::StockOptions {
            margin: 0.12,
            ..Default::default()
        },
        ..Default::default()
    };
    (coupon, options)
}

fn audit_batch(
    coupon: &Coupon,
    incoming: &DexelStock,
    path: &Toolpath,
    report: &LinkReport,
) -> Result<(), String> {
    let volume =
        audit::audit(path, &coupon.scene(), &coupon.assembly, incoming).map_err(|failure| {
            format!(
                "replay at {}:{}: {}",
                failure.span, failure.item, failure.reason
            )
        })?;
    if volume <= 0.0 {
        return Err("batch cut no stock".into());
    }
    // This job has an independent scheduling oracle: the slot is already
    // wide enough for the programmed lift-line-drop before piece 17.
    // A conservative extra retract is physically safe but misses that link.
    if report.stock_commits != 2 || report.pieces[16].incoming != LinkKind::StayDown {
        return Err(format!(
            "batch availability: {} commits, piece 17 uses {:?}",
            report.stock_commits, report.pieces[16].incoming
        ));
    }
    Ok(())
}

#[test]
fn in_process_commit_unlocks_a_stay_down_that_is_not_an_exact_retrace() {
    let (coupon, options) = batch_window();
    let stock = coupon.stock();
    for x in [-0.30, 0.0, 0.45] {
        assert!(stock.occupied(Point3::new(x, 0.0, 0.55)).unwrap().inside);
    }
    for local_stock_clearance in [false, true] {
        let (path, report) = coupon.plan(
            &stock,
            {
                let mut policy = options.clone();
                policy.stock.local_clearance = local_stock_clearance;
                policy
            },
            None,
        );
        audit_batch(&coupon, &stock, &path, &report).unwrap();
    }

    let (mutant, report) = coupon.plan(&stock, options, Some(TestFault::SkipStockCommits));
    assert_eq!(report.stock_commits, 0);
    assert_eq!(report.pieces[16].incoming, LinkKind::MinimumLift);
    let failure = audit_batch(&coupon, &stock, &mutant, &report).unwrap_err();
    assert!(failure.contains("batch availability"), "{failure}");
}

/// One piece that cuts three overlapping lanes and then feeds back along
/// the middle one. The stock snapshot predates the piece's own cuts, so the
/// linker certifies that link from its record of the lanes just cut
/// ([`ClearedPlane`]). The record is kept only as a certificate (#137): the
/// independent replay of the same motion into real stock must agree with
/// every move it lets through.
fn lanes_with_a_return() -> Coupon {
    let z = 0.20;
    let at = |x: f64, y: f64, kind| PoseSample {
        tip: Point3::new(x, y, z),
        axis: Unit3::Z,
        kind,
        feed: Feed::PerMinute(100.0),
        contact: None,
        tag: Default::default(),
    };
    let (cut, link) = (MoveKind::Cut, MoveKind::Link);
    let samples = vec![
        at(-1.2, 0.0, cut),
        at(1.2, 0.0, cut),
        at(1.2, 0.4, cut),
        at(-1.2, 0.4, cut),
        at(-1.2, 0.2, cut),
        at(0.0, 0.2, cut),
        at(1.2, 0.2, cut),
        // Back through the middle lane: not a retrace of any one cut.
        at(-1.2, 0.2, link),
        at(-1.2, 0.6, cut),
    ];
    Coupon::new(
        Aabb3 {
            min: Point3::new(-0.8, -0.6, -0.4),
            max: Point3::new(0.8, 0.6, 0.37),
        },
        vec![Pass::Poses {
            info: PassInfo::cut(0, z),
            samples,
        }],
    )
}

#[test]
fn cleared_lane_certificate_agrees_with_the_replayed_stock() {
    let coupon = lanes_with_a_return();
    let stock = coupon.stock();
    // The return runs through stock that stands in the incoming snapshot.
    assert!(stock.occupied(Point3::new(0.0, 0.2, 0.25)).unwrap().inside);
    let options = LinkOptions {
        stock: crate::link::StockOptions {
            margin: 0.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (path, _) = coupon.plan(&stock, options.clone(), None);
    let returns = path
        .spans
        .iter()
        .filter_map(|span| match span {
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|motion| {
            motion.kind == MoveKind::Link
                && matches!(motion.curve, chipwise_geom::Curve3::Line { from, to }
                    if from.distance(Point3::new(1.2, 0.2, 0.20)) < 1e-9
                        && to.distance(Point3::new(-1.2, 0.2, 0.20)) < 1e-9)
        })
        .count();
    assert_eq!(returns, 1, "the return link stays down");
    // The real stock, cut by the same motion in order, finds every
    // non-cutting move clear, the certified return included.
    assert!(audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.0);

    // With a stock margin the certificate does not apply, and the snapshot
    // alone cannot clear the return.
    let refused = coupon
        .try_plan(
            &stock,
            {
                let mut policy = options;
                policy.stock.margin = 0.05;
                policy
            },
            None,
        )
        .unwrap_err();
    assert_eq!(refused.kind, PlanErrorKind::CollisionUnresolved);
}

#[test]
fn rolling_commits_an_opening_before_retrying_a_blocked_piece() {
    let (mut coupon, options) = batch_window();
    coupon.rows.0.truncate(14);
    let mut last = row(
        14,
        Point3::new(-0.30, 0.0, 0.20),
        Point3::new(0.10, 0.0, 0.20),
    );
    if let Pass::Poses { info, .. } = &mut last {
        // The preceding rows supply the only approach to this cut.
        info.prepared_entry = true;
    }
    coupon.rows.0.push(last);
    let stock = coupon.stock();
    let blocked = coupon
        .try_plan(&stock, options.clone(), Some(TestFault::SkipStockCommits))
        .unwrap_err();
    assert_eq!(blocked.kind, PlanErrorKind::NoAdmissibleEntry);

    for local_stock_clearance in [false, true] {
        let (path, report) = coupon.plan(
            &stock,
            {
                let mut policy = options.clone();
                policy.stock.local_clearance = local_stock_clearance;
                policy
            },
            None,
        );
        assert_eq!(report.pieces.len(), 15);
        assert_eq!(report.stock_commits, 2);
        assert!(audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.0);
    }
}

#[test]
fn rolling_skips_a_batch_whose_only_pieces_are_left_out() {
    // Two cuts inside the solid blank that only earlier cuts could open,
    // then a row that enters from outside. The first is left out and the
    // second stops the batch for a retry, so the batch emits no motion. A
    // batch with no motion has nothing to replay (#107).
    let (mut coupon, options) = batch_window();
    let inside = |id, x0: f64, x1: f64, y| {
        let mut pass = row(id, Point3::new(x0, y, 0.20), Point3::new(x1, y, 0.20));
        if let Pass::Poses { info, .. } = &mut pass {
            info.prepared_entry = true;
        }
        pass
    };
    coupon.rows.0 = vec![
        inside(0, -0.30, 0.10, 0.0),
        inside(1, 0.20, 0.50, 0.3),
        row(
            2,
            Point3::new(-1.85, -0.65, 0.20),
            Point3::new(1.85, -0.65, 0.20),
        ),
    ];
    let stock = coupon.stock();
    let (path, report) = coupon.plan(
        &stock,
        {
            let mut policy = options;
            policy.schedule.skip_unlinkable = true;
            policy
        },
        None,
    );
    assert_eq!(report.pieces.len(), 1);
    assert_eq!(report.omitted.len(), 2, "{:?}", report.omitted);
    assert!(
        report
            .omitted
            .iter()
            .all(|cut| cut.scope == crate::pipeline::Omission::Piece && cut.at().is_some()),
        "{:?}",
        report.omitted
    );
    // The replay audit reads motion only.
    let motion = Toolpath {
        spans: path
            .spans
            .iter()
            .filter(|span| !matches!(span, chipwise_toolpath::Span::Event(_)))
            .cloned()
            .collect(),
        ..path
    };
    assert!(audit::audit(&motion, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.0);
}

#[test]
fn incoming_stock_uses_a_clear_lift_instead_of_relying_on_earlier_removal() {
    let (coupon, options) = batch_window();
    let stock = coupon.stock();
    let (path, report) = coupon.plan(
        &stock,
        {
            let mut policy = options;
            policy.stock.linking = StockLinking::Incoming;
            policy
        },
        None,
    );

    assert_eq!(report.stock_commits, 0);
    assert_eq!(report.pieces[16].incoming, LinkKind::MinimumLift);
    let removed = audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
    assert!(removed > 0.0);
}

#[test]
fn full_linked_output_and_report_are_byte_identical_across_thread_counts() {
    let (coupon, options) = batch_window();
    let stock = coupon.stock();
    let plan = || serde_json::to_vec(&coupon.plan(&stock, options.clone(), None)).unwrap();
    let single = ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(plan);
    let default = ThreadPoolBuilder::new().build().unwrap().install(plan);
    assert_eq!(single, default);
}

#[test]
fn links_clear_a_finished_top_that_is_the_stock_top() {
    // #53: no top allowance and no facing, so the stock top is the finished
    // top. Slots run either side of the part, joined across it and diagonally
    // over it; every move over the part must clear its top by the stock
    // margin, near or far.
    for (length, depth) in [(4.0, -0.3), (4.0, -2.0), (40.0, -2.0)] {
        let half = length / 2.0;
        let p = |x, y| Point3::new(x, y, depth);
        let mut coupon = Coupon::new(
            Aabb3 {
                min: Point3::new(-half - 0.5, -2.0, -3.0),
                max: Point3::new(half + 0.5, 2.0, 0.0),
            },
            vec![
                row(1, p(-half, -1.6), p(half, -1.6)),
                row(2, p(half, 1.6), p(-half, 1.6)),
                row(3, p(half, -1.6), p(-half, -1.6)),
            ],
        );
        coupon.part = block(Point3::new(-half, -1.3, -3.0), Point3::new(half, 1.3, 0.0));
        let stock = coupon.stock();
        let options = LinkOptions::default();
        let (path, _) = coupon.plan(&stock, options.clone(), None);
        audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap();
        let reach = 0.25;
        let over = |point: Point3| point.x.abs() < half + reach && point.y.abs() < 1.3 + reach;
        for motion in path
            .spans
            .iter()
            .filter_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| motion.kind != MoveKind::Cut)
        {
            let (a, b) = (motion.curve.start(), motion.curve.end());
            for i in 0..=32 {
                let point = a.lerp(b, f64::from(i) / 32.0);
                assert!(
                    !over(point) || point.z >= options.stock.margin - 1e-6,
                    "{length} {depth}: {:?} {a} -> {b}",
                    motion.kind
                );
            }
        }
    }
}

/// #546: two rows across the top of a round bar, linked with the bar along
/// the part's X and again in part frames turned about the bar, with the
/// axes permuted, and turned obliquely and shifted. The stock lies in its
/// round blank whatever box holds it, so every frame enters, links and
/// leaves the same way: each twin's moves are the reference's moved.
#[test]
fn a_round_bar_links_the_same_in_any_part_frame() {
    let tilt =
        |axis: Vec3, degrees: f64| DQuat::from_axis_angle(axis.normalize(), degrees.to_radians());
    let twins = [
        ("reference", DQuat::IDENTITY, Vec3::ZERO),
        ("clocked", tilt(Vec3::X, 50.0), Vec3::ZERO),
        (
            "cyclic",
            DQuat::from_mat3(&DMat3::from_cols(Vec3::Y, Vec3::Z, Vec3::X)),
            Vec3::ZERO,
        ),
        (
            "oblique",
            tilt(Vec3::new(1.0, 2.0, 3.0), 40.0),
            Vec3::new(12.5, -7.25, 3.0),
        ),
    ];
    // The finish's policy: incoming stock through the local box cache.
    let options = LinkOptions {
        stock: crate::link::StockOptions {
            linking: StockLinking::Incoming,
            local_clearance: true,
            ..Default::default()
        },
        ..Default::default()
    };
    // Rows 0.2 mm under the top of a bar 6 mm across, back and forth.
    let p = |x, y| Point3::new(x, y, 2.8);
    let rows = [
        row(1, p(-1.0, 0.0), p(1.0, 0.0)),
        row(2, p(1.0, 0.6), p(-1.0, 0.6)),
    ];
    let plan = |rotation: DQuat, shift: Vec3| {
        let twin = Rigid::<Part, Part>::from_rotation_translation(rotation, shift).unwrap();
        let point = |p| twin.apply_point(PointIn::new(p)).into_inner();
        let rows = rows
            .iter()
            .map(|pass| {
                let Pass::Poses { info, samples } = pass else {
                    unreachable!("rows are poses")
                };
                let samples = samples
                    .iter()
                    .map(|sample| PoseSample {
                        tip: point(sample.tip),
                        axis: twin.apply_unit(UnitIn::new(sample.axis)).into_inner(),
                        ..sample.clone()
                    })
                    .collect();
                Pass::Poses {
                    info: info.clone(),
                    samples,
                }
            })
            .collect();
        let blank = StockBlank::Cylinder {
            start: point(Point3::new(-2.0, 0.0, 0.0)),
            end: point(Point3::new(2.0, 0.0, 0.0)),
            radius: 3.0,
        };
        let mut coupon = Coupon::new(Aabb3::from_points([Point3::ZERO]), rows);
        coupon.part = block(Point3::new(-1.5, -1.0, -1.0), Point3::new(1.5, 1.0, 1.0))
            .transformed(&twin)
            .unwrap();
        coupon.chart = Rigid::from_rotation_translation(rotation, shift).unwrap();
        let stock = AnalyticStock::new(blank, audit::BUDGET.total()).unwrap();
        let (path, report) = coupon.plan(&stock, options.clone(), None);
        (twin, path, report)
    };
    let (_, reference, chosen) = plan(DQuat::IDENTITY, Vec3::ZERO);
    // The stock top over the first row is 0.2 mm: the first entry helixes
    // down from just over it, as the bar's own frame reads it.
    assert_eq!(
        chosen.pieces[0].entry,
        Some(EntrySelection::Style { index: 0 })
    );
    let decisions = |report: &LinkReport| -> Vec<_> {
        report
            .pieces
            .iter()
            .map(|piece| (piece.incoming, piece.entry, piece.lead_in, piece.lead_out))
            .collect()
    };
    let moves = |path: &Toolpath| -> Vec<chipwise_toolpath::Move> {
        path.spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.clone(),
                _ => Vec::new(),
            })
            .collect()
    };
    let expected = moves(&reference);
    for (name, rotation, shift) in &twins[1..] {
        let (twin, path, report) = plan(*rotation, *shift);
        assert_eq!(decisions(&report), decisions(&chosen), "{name}");
        assert_eq!(path.spans.len(), reference.spans.len(), "{name}");
        for (a, b) in reference.spans.iter().zip(&path.spans) {
            assert_eq!(
                std::mem::discriminant(a),
                std::mem::discriminant(b),
                "{name}"
            );
        }
        let found = moves(&path);
        assert_eq!(found.len(), expected.len(), "{name}");
        let moved = |p| twin.apply_point(PointIn::new(p)).into_inner();
        let roundoff = |v: Point3| 1e-9 * (1.0 + v.abs().max_element());
        for (index, (m, n)) in expected.iter().zip(&found).enumerate() {
            assert_eq!((m.kind, m.feed), (n.kind, n.feed), "{name} move {index}");
            for (u, v, at_start) in [
                (m.curve.start(), n.curve.start(), true),
                (m.curve.end(), n.curve.end(), false),
            ] {
                let u = moved(u);
                if u.distance(v) <= roundoff(v) {
                    continue;
                }
                // Without a setup the live height field lies on the part
                // frame's own lattice, and it proposes where an axial
                // approach or withdrawal changes between rapid and feed.
                // That one point may slide along the same line, by up to
                // the field's pitch.
                let pair = if at_start {
                    index.checked_sub(1)
                } else {
                    Some(index)
                };
                let line = pair
                    .filter(|&i| i + 1 < expected.len())
                    .map(|i| (&expected[i], &expected[i + 1]))
                    .filter(|(a, b)| (a.kind == MoveKind::Rapid) != (b.kind == MoveKind::Rapid))
                    .map(|(a, b)| (moved(a.curve.start()), moved(b.curve.end())));
                let on_line = line.is_some_and(|(top, bottom)| {
                    let along = (bottom - top).normalize();
                    let off = (v - top) - along * (v - top).dot(along);
                    off.length() <= roundoff(v) && u.distance(v) <= 0.5
                });
                assert!(
                    on_line,
                    "{name} move {index} {:?} {}: {u} vs {v}; reference {:?}",
                    m.kind,
                    if at_start { "start" } else { "end" },
                    expected
                        .iter()
                        .map(|m| (m.kind, m.curve.start(), m.curve.end()))
                        .collect::<Vec<_>>()
                );
            }
        }
    }
}

#[test]
fn finish_wall_retries_inside_the_tangent_stock_band() {
    use chipwise_geom::Curve3;
    use chipwise_stockview::{StockAbove, swept_stock_above};

    let from = Point3::new(-1.0, 0.0, 0.0);
    let to = Point3::new(1.0, 0.0, 0.0);
    let tolerance = audit::BUDGET.total();
    let mut policy = finish_options(0.1);
    policy.stock.finish_wall = true;
    let limits = policy.stock.finish.as_mut().unwrap();
    limits.skin_mm = 0.1;
    limits.max_width_mm = 0.01;
    let radius = 0.25 - (0.01 + tolerance);
    let stock_at = |wall| {
        let blank = StockBlank::Box(Aabb3 {
            min: Point3::new(-0.3, wall, -0.25),
            max: Point3::new(0.3, 0.7, 0.6),
        });
        AnalyticStock::new(blank, tolerance).unwrap()
    };
    let motion = crate::pipeline::FixedAxisCurve::new(Curve3::Line { from, to }, Unit3::Z);
    let tangent = stock_at(radius);
    let above =
        |stock: &dyn StockView, rad| swept_stock_above(stock, &motion, 0.1 + tolerance, rad);
    assert_eq!(above(&tangent, radius), StockAbove::Unresolved);
    assert!(matches!(
        above(&tangent, radius - tolerance),
        StockAbove::Clear { .. }
    ));

    let coupon = Coupon::new(Aabb3::from_points([Point3::ZERO]), vec![row(0, from, to)]);
    let intrusive = stock_at(radius - 2.0 * tolerance);
    assert!(matches!(
        above(&intrusive, radius),
        StockAbove::Occupied { .. }
    ));
    for scoped in [false, true] {
        policy.stock.local_clearance = scoped;
        coupon.try_plan(&tangent, policy.clone(), None).unwrap();
        let error = coupon
            .try_plan(&intrusive, policy.clone(), None)
            .unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::ExcessFinishStock);
        assert_eq!(
            error.finish_stock.unwrap().dimension,
            FinishStockLimit::Width
        );
    }
}

#[test]
fn defer_an_interior_stroke_until_its_predecessors_open_the_stock() {
    let (mut coupon, mut policy) = batch_window();
    coupon.rows.0.truncate(14);
    coupon.rows.0.insert(
        0,
        row(0, Point3::new(-0.30, 0., 0.20), Point3::new(0.10, 0., 0.20)),
    );
    for (i, pass) in coupon.rows.0.iter_mut().enumerate() {
        if let Pass::Poses { info, .. } = pass {
            info.id = i as u32;
        }
    }
    policy.entry.styles = vec![EntryStyle::FromOutsideStock { max_distance: 0.25 }];
    let stock = coupon.stock();
    let blocked = coupon.try_plan(&stock, policy.clone(), None).unwrap_err();
    assert_eq!(blocked.kind, PlanErrorKind::NoAdmissibleEntry);
    policy.schedule.ordering = crate::link::OrderingMode::ShortestLink;
    let incoming = {
        let mut snapshot = policy.clone();
        snapshot.stock.linking = StockLinking::Incoming;
        snapshot
    };
    assert!(coupon.try_plan(&stock, incoming.clone(), None).is_err());
    assert!(
        coupon
            .try_plan(&stock, policy.clone(), Some(TestFault::SkipStockCommits))
            .is_err()
    );
    let (path, report) = coupon.plan(&stock, policy.clone(), None);
    assert!(report.trials > 0);
    assert!(report.stock_commits > 0 && report.omitted.is_empty());
    assert_eq!(report.pieces.len(), 15);
    assert_ne!(report.pieces[0].piece_index, 0);
    assert!(audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.);
    assert!(coupon.try_plan(&stock, incoming, None).is_err());
    assert!(stock.occupied(Point3::new(0., 0., 0.55)).unwrap().inside);
    assert_eq!(coupon.plan(&coupon.stock(), policy, None), (path, report));
}
