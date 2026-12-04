#[path = "audit.rs"]
mod audit;

use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, FaceId, FaceInfo, Point3, Rigid, SurfaceHint, TriMesh, Unit3, Vec3, glam::DQuat,
};
use chipwise_stockview::{AnalyticStock, DexelSettings, DexelStock, StockBlank, StockView};
use chipwise_toolpath::{Feed, MoveKind, OpId, PoseSample, ToolId, Toolpath};
use rayon::ThreadPoolBuilder;

use crate::{
    axis::{Admissible, ChartNormal},
    chart::PlaneChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, resolve},
};

use super::{
    EntryStyle, FinishStockLimits, LinkKind, LinkOptions, LinkReport, StandardLinker, StockLinking,
    TestFault,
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

struct Coupon {
    part: TriMesh,
    assembly: Assembly,
    blank: StockBlank,
    rows: Rows,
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
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
        let job = OpInput {
            op: OpId("stock connector witness".into()),
            tool: ToolId("endmill".into()),
            chart: &chart,
            region: None,
            pattern: &self.rows,
            policy: &ChartNormal,
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: 0.0,
            clearance_margin: 1.0,
            feeds: MoveFeeds {
                rapid: None,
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
        let resolved = resolve(&job, &env)?;
        let mut linker = StandardLinker::new(options, Some(stock));
        if let Some(fault) = fault {
            linker = linker.with_test_fault(fault);
        }
        let (spans, report) = linker.link_with_report(&resolved.passes, &job, &env)?;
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
            assert!(
                error
                    .message
                    .contains("Incoming stock engages 0.42 mm of cutter width"),
                "{error}"
            );
        } else {
            assert!(result.unwrap().0.cutting_length() > 0.0);
        }
    }
}

fn finish_options(max_depth_mm: f64) -> LinkOptions {
    LinkOptions {
        stock_linking: StockLinking::Incoming,
        finish_stock: Some(FinishStockLimits {
            max_depth_mm,
            skin_mm: 0.2,
            max_width_mm: 0.2,
        }),
        ..LinkOptions::default()
    }
}

fn box_part() -> TriMesh {
    let verts = (0..8)
        .map(|i| {
            Point3::new(
                if i & 1 == 0 { -2.5 } else { 2.5 },
                if i & 2 == 0 { -1.3 } else { 1.3 },
                if i & 4 == 0 { -1.2 } else { -0.55 },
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
        min_lift_height: 0.45,
        max_stay_down_distance: 2.5,
        direct_link_max_length: 2.5,
        stock_margin: 0.25,
        ..LinkOptions::default()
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

    // AnalyticStock has the same blank but no internal replay. This exposes
    // the faulty connector to the independent dexel audit instead of letting
    // the production linker's replay reject it before delivery.
    let analytic = AnalyticStock::new(coupon.blank, 0.005).unwrap();
    let (mutant, report) = coupon.plan(&analytic, web_options(), Some(TestFault::IgnoreStock));
    assert_eq!(report.pieces[1].incoming, LinkKind::Direct);
    let failure = audit::audit(&mutant, &scene, &coupon.assembly, &stock).unwrap_err();
    assert_eq!(failure.item, 0);
    assert!(
        failure.reason.contains("Link simulator collisions")
            || failure.reason.contains("link would remove"),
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
            .filter(|motion| matches!(motion.kind, MoveKind::Link | MoveKind::Rapid))
            .map(|motion| motion.curve.start().z.min(motion.curve.end().z))
            .fold(f64::INFINITY, f64::min)
    };
    let margin = web_options().stock_margin;
    let flush = height(web_options());
    assert!(flush >= top + margin - 1e-6, "{flush}");
    let gap = 0.5;
    let clear = height(LinkOptions {
        min_lift_stock_gap: gap,
        ..web_options()
    });
    assert!(clear >= top + margin + gap - 1e-6, "{clear}");
}

#[test]
fn real_linker_ignoring_swept_stock_margin_emits_a_near_miss_rejected_by_audit() {
    let coupon = web(0.0, 0.13);
    let stock = coupon.stock();
    let scene = coupon.scene();
    let options = web_options();
    let (baseline, report) = coupon.plan(&stock, options.clone(), None);
    assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
    audit::audit_with_margin(
        &baseline,
        &scene,
        &coupon.assembly,
        &stock,
        options.stock_margin,
    )
    .unwrap();

    let margin = options.stock_margin;
    let (mutant, report) = coupon.plan(&stock, options, Some(TestFault::IgnoreStockMargin));
    assert_eq!(report.pieces[1].incoming, LinkKind::Direct);
    let failure =
        audit::audit_with_margin(&mutant, &scene, &coupon.assembly, &stock, margin).unwrap_err();
    assert_eq!(failure.item, 0);
    assert!(
        failure.reason.contains("required whole-tool stock margin"),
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
    let options = LinkOptions {
        max_stay_down_distance: 0.1,
        direct_link_max_length: 0.1,
        ..web_options()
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
        entry: vec![EntryStyle::FromOutsideStock { max_distance: 8.0 }],
        min_lift_height: 0.35,
        max_stay_down_distance: 0.85,
        direct_link_max_length: 0.01,
        stock_margin: 0.12,
        ..LinkOptions::default()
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
            LinkOptions {
                local_stock_clearance,
                ..options.clone()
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

fn blocked_entry_coupon() -> (Coupon, LinkOptions) {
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
    (coupon, options)
}

#[test]
fn rolling_commits_an_opening_before_retrying_a_blocked_piece() {
    let (coupon, options) = blocked_entry_coupon();
    let stock = coupon.stock();
    let blocked = coupon
        .try_plan(&stock, options.clone(), Some(TestFault::SkipStockCommits))
        .unwrap_err();
    assert_eq!(blocked.kind, PlanErrorKind::NoAdmissibleEntry);

    for local_stock_clearance in [false, true] {
        let (path, report) = coupon.plan(
            &stock,
            LinkOptions {
                local_stock_clearance,
                ..options.clone()
            },
            None,
        );
        assert_eq!(report.pieces.len(), 15);
        assert_eq!(report.stock_commits, 2);
        assert!(audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.0);
    }
}

#[test]
fn prepared_roughing_requires_committed_stock_for_the_next_landing() {
    let (coupon, options) = blocked_entry_coupon();
    let options = LinkOptions {
        prepared_roughing: true,
        ordering: super::OrderingMode::AsPrepared,
        ..options
    };
    let stock = coupon.stock();
    let (path, report) = coupon.plan(&stock, options.clone(), None);
    assert_eq!(report.pieces.len(), 15);
    assert_eq!(report.stock_commits, 2);
    assert!(audit::audit(&path, &coupon.scene(), &coupon.assembly, &stock).unwrap() > 0.0);

    let uncommitted = coupon
        .try_plan(&stock, options.clone(), Some(TestFault::SkipStockCommits))
        .unwrap_err();
    assert_eq!(uncommitted.kind, PlanErrorKind::NoAdmissibleEntry);

    let analytic = AnalyticStock::new(coupon.blank, 0.02).unwrap();
    let error = coupon.try_plan(&analytic, options, None).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.message.contains("DexelStock"), "{error}");
}

#[test]
fn prepared_fed_link_uses_prior_cuts_and_a_tangent_exterior_endpoint() {
    let p = |x, y| Point3::new(x, y, 0.2);
    let from = p(0.0, 0.0);
    let tangent = p(0.0625, -0.25);
    let make_pass = |cover_strip| {
        let mut pass = row(0, p(-0.85, -0.125), from);
        let Pass::Poses { info, samples } = &mut pass else {
            unreachable!()
        };
        info.prepared_entry = true;
        let template = samples[0].clone();
        let lead = if cover_strip {
            [p(0.85, -0.125), p(0.0, -0.125)]
        } else {
            [p(-0.85, -0.50), p(0.0, -0.50)]
        };
        samples.splice(
            1..1,
            lead.into_iter().map(|tip| PoseSample {
                tip,
                ..template.clone()
            }),
        );
        samples.push(PoseSample {
            tip: tangent,
            kind: MoveKind::Link,
            ..template.clone()
        });
        samples.push(PoseSample {
            tip: p(0.5, -0.40),
            ..template
        });
        pass
    };
    let mut coupon = Coupon::new(
        Aabb3 {
            min: Point3::new(-0.5, 0.0, 0.3),
            max: Point3::new(0.5, 0.8, 0.9),
        },
        vec![make_pass(true)],
    );
    let stock = coupon.stock();
    let options = LinkOptions {
        ordering: super::OrderingMode::AsPrepared,
        prepared_roughing: true,
        entry: Vec::new(),
        stock_margin: 0.0,
        ..LinkOptions::default()
    };
    let (path, _) = coupon.plan(&stock, options.clone(), None);
    assert!(path.spans.iter().any(|span| match span {
        chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves.iter().any(|motion| {
            motion.kind == MoveKind::Link
                && motion.curve.start() == from
                && motion.curve.end() == tangent
        }),
        _ => false,
    }));

    coupon.rows.0[0] = make_pass(false);
    let err = coupon.try_plan(&stock, options, None).unwrap_err();
    assert_eq!(err.kind, PlanErrorKind::CollisionUnresolved);
    assert!(err.message.contains("supplied non-cutting move"));
}

#[test]
fn incoming_stock_uses_a_clear_lift_instead_of_relying_on_earlier_removal() {
    let (coupon, options) = batch_window();
    let stock = coupon.stock();
    let (path, report) = coupon.plan(
        &stock,
        LinkOptions {
            stock_linking: StockLinking::Incoming,
            ..options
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
