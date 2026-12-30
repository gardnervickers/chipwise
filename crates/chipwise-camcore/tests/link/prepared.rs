use std::sync::Mutex;

use chipwise_camcore::{
    axis::{Fixed, SolverAxes},
    link::{
        DecodedPreparedLeg, PreparedAudit, PreparedIntent, PreparedLeg, PreparedSource,
        PreparedStream, PreparedTurn,
    },
    pipeline::{
        DirectRetractLinker, PlanErrorKind, PreparedPreview, Projection, Stage, plan,
        preview_prepared,
    },
};
use chipwise_tools::{Holder, HolderSegment};

use super::*;

// One chosen output step for these synthetic audit tests.
const STEP: f64 = 0.001;

struct Prepared {
    refused_offer: Vec<PreparedLeg>,
    accepted_offer_axis: Option<Unit3>,
    conflicting_offer_axis: Option<Unit3>,
    stream: PreparedStream,
    report: Mutex<Option<PreparedAudit>>,
}

impl Pattern for Prepared {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        panic!("prepared motions must not go through the default resolver")
    }

    fn prepared_posted_step(&self) -> Option<f64> {
        Some(STEP)
    }

    fn generate_prepared(&self, _: &PatternCtx<'_>) -> Result<PreparedStream, PlanError> {
        Ok(self.stream.clone())
    }

    fn generate_prepared_judged(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn chipwise_camcore::pattern::PreparedJudge,
    ) -> Result<PreparedStream, PlanError> {
        if let Some(axis) = self.accepted_offer_axis {
            judge
                .offer(axis, &self.stream.legs)
                .unwrap_or_else(|refusal| {
                    panic!("offered axis should be clear: {}", refusal.error)
                });
        }
        if let Some(axis) = self.conflicting_offer_axis {
            let before = std::ptr::from_ref(judge.stock()).cast::<()>();
            let refusal = judge
                .offer(axis, &self.stream.legs)
                .expect_err("conflicting axis must be refused at the offer");
            assert_eq!(refusal.leg, 0);
            assert_eq!(refusal.error.stage, Stage::AxisPolicy);
            assert_eq!(refusal.error.kind, PlanErrorKind::AxisPolicyConflict);
            assert_eq!(refusal.error.location, Some(self.stream.legs[0].from));
            assert_eq!(
                std::ptr::from_ref(judge.stock()).cast::<()>(),
                before,
                "refusal advanced stock",
            );
        }
        if !self.refused_offer.is_empty() {
            let refusal = judge
                .offer(self.stream.axis, &self.refused_offer)
                .expect_err("colliding tentative links still require replanning");
            assert_eq!(refusal.leg, self.refused_offer.len() - 1);
        }
        self.generate_prepared(ctx)
    }

    fn record_prepared_audit(&self, report: &PreparedAudit) -> Result<(), PlanError> {
        *self.report.lock().unwrap() = Some(report.clone());
        Ok(())
    }
}

fn pattern(legs: Vec<PreparedLeg>) -> Prepared {
    Prepared {
        refused_offer: Vec::new(),
        accepted_offer_axis: None,
        conflicting_offer_axis: None,
        stream: PreparedStream {
            op: OpId("prepared".into()),
            tool: ToolId("cutter".into()),
            axis: Unit3::Z,
            legs,
        },
        report: Mutex::new(None),
    }
}

fn leg(
    from: Point3,
    to: Point3,
    kind: MoveKind,
    intent: PreparedIntent,
    chord: u32,
) -> PreparedLeg {
    PreparedLeg {
        from,
        to,
        turn: None,
        kind,
        intent,
        source: PreparedSource {
            level: 0,
            pass: 0,
            chord,
        },
        feed: Feed::PerMinute(100.0),
    }
}

fn run(
    pattern: &Prepared,
    stock: &DexelStock,
    tool: &Assembly,
    fixture: Option<&TriMesh>,
) -> Result<Toolpath, PlanError> {
    with_job(pattern, stock, tool, fixture, |job, env| {
        plan(job, env, &DirectRetractLinker).map(|linked| linked.path)
    })
}

fn preview(
    pattern: &Prepared,
    stock: &DexelStock,
    tool: &Assembly,
    fixture: Option<&TriMesh>,
) -> Result<PreparedPreview, PlanError> {
    with_job(pattern, stock, tool, fixture, |job, env| {
        preview_prepared(job, env)
    })
}

fn with_job<T>(
    pattern: &dyn Pattern,
    stock: &DexelStock,
    tool: &Assembly,
    fixture: Option<&TriMesh>,
    test: impl FnOnce(&OpInput<'_>, &mut PlanEnv<'_>) -> T,
) -> T {
    let part = box_mesh(Point3::new(8.0, 8.0, -3.0), Point3::new(9.0, 9.0, -2.0));
    let bvh = Bvh::new(&part);
    let chart = plane(DQuat::IDENTITY);
    let mut scene = part_scene(&part);
    if let Some(mesh) = fixture {
        scene
            .add_mesh("test fixture", ObstacleKind::Fixture, mesh, 0.0)
            .unwrap();
    }
    let mut env = env(&bvh, &scene, tool);
    env.stock = Some(stock);
    let mut job = job("prepared", &chart, pattern);
    job.projection = Projection::CheckOnly;
    let fixed = Fixed(Unit3::Z);
    job.policy = &fixed;
    test(&job, &mut env)
}

fn lane() -> (DexelStock, Point3, Point3) {
    (
        box_stock(Point3::new(-0.5, -0.15, 0.0), Point3::new(0.5, 0.15, 0.3)),
        Point3::new(-2.0, 0.0, -0.25),
        Point3::new(2.0, 0.0, -0.25),
    )
}

#[test]
fn prepared_offer_refuses_axis_conflict_before_stock_advances() {
    let (stock, left, right) = lane();
    let mut prepared = pattern(vec![leg(
        left,
        right,
        MoveKind::Cut,
        PreparedIntent::Remove,
        1,
    )]);
    prepared.conflicting_offer_axis = Some(Unit3::X);
    let path = run(&prepared, &stock, &flat(1., 4.), None).unwrap();
    assert!(path.cutting_length() > 0.);
    assert_eq!(path.start_pose().unwrap().axis, Unit3::Z);
}

#[test]
fn prepared_final_axis_conflict_refuses_strict_and_preview_paths() {
    let stock = box_stock(Point3::new(9., 9., 0.), Point3::new(10., 10., 1.));
    let from = Point3::new(-2., 0., 0.);
    let to = Point3::new(2., 0., 0.);
    for prefix_axis in [None, Some(Unit3::Z)] {
        let mut prepared = pattern(vec![leg(
            from,
            to,
            MoveKind::Link,
            PreparedIntent::Travel,
            1,
        )]);
        prepared.stream.axis = Unit3::X;
        prepared.accepted_offer_axis = prefix_axis;
        let tool = flat(1., 4.);
        for error in [
            run(&prepared, &stock, &tool, None).unwrap_err(),
            preview(&prepared, &stock, &tool, None).unwrap_err(),
        ] {
            assert_eq!(error.stage, Stage::AxisPolicy);
            assert_eq!(error.kind, PlanErrorKind::AxisPolicyConflict);
            assert_eq!(error.location, Some(from));
        }
    }
}

#[test]
fn prepared_audit_replays_enabling_cut_before_fed_travel() {
    let (stock, left, right) = lane();
    let cut = leg(left, right, MoveKind::Cut, PreparedIntent::Remove, 1);
    let back = leg(right, left, MoveKind::Link, PreparedIntent::Travel, 2);
    let replacement = pattern(vec![cut, back]);
    let path = run(&replacement, &stock, &flat(1.0, 4.0), None).unwrap();
    with_job(
        &pattern(vec![back]),
        &stock,
        &flat(1.0, 4.0),
        None,
        |job, env| {
            let swapped = job.with_pattern(&replacement);
            assert_eq!(
                plan(&swapped.as_input(), env, &DirectRetractLinker)
                    .unwrap()
                    .path,
                path
            );
        },
    );
    assert_eq!(path.spans.len(), 2);
    let error = run(&pattern(vec![back]), &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(error.message.contains("stock cutter contact"), "{error}");
    assert!(error.message.contains("source chord 2"), "{error}");
}

#[test]
fn prepared_groups_roll_back_stock_and_evidence_before_a_fresh_retry() {
    use chipwise_camcore::pattern::PreparedJudge;
    use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};

    struct Grouped {
        plan: Prepared,
        prefix: usize,
        end: GroupEnd,
    }
    #[derive(Clone, Copy)]
    enum GroupEnd {
        Discard,
        Error,
        Cancel,
        Unwind,
        EmptyUnwind,
    }
    struct AbandonedGroup;
    impl Pattern for Grouped {
        fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            self.plan.generate(ctx)
        }

        fn prepared_posted_step(&self) -> Option<f64> {
            Some(STEP)
        }

        fn generate_prepared_judged(
            &self,
            ctx: &PatternCtx<'_>,
            judge: &mut dyn PreparedJudge,
        ) -> Result<PreparedStream, PlanError> {
            let axis = self.plan.stream.axis;
            let (prefix, rest) = self.plan.stream.legs.split_at(self.prefix);
            let offer = |judge: &mut dyn PreparedJudge, legs: &[PreparedLeg]| {
                judge.offer(axis, legs).map_err(|refusal| refusal.error)
            };
            offer(judge, prefix)?;
            let before = std::ptr::from_ref(judge.stock()).cast::<()>();
            // The first travel grazes the closed top of the box without
            // crossing a ray. A later travel crosses the middle of the box.
            // Report the earlier unresolved approach, without reaching or
            // publishing the cut that follows either refusal.
            let left = rest[0].from;
            let right = rest[0].to;
            let top_left = Point3::new(left.x, left.y, 0.3);
            let top_right = Point3::new(right.x, right.y, 0.3);
            let rejected = [
                leg(
                    top_left,
                    top_right,
                    MoveKind::Link,
                    PreparedIntent::Travel,
                    10,
                ),
                leg(top_right, right, MoveKind::Link, PreparedIntent::Travel, 11),
                leg(right, left, MoveKind::Link, PreparedIntent::Travel, 12),
                rest[0],
            ];
            let Err(refusal) = judge.offer(axis, &rejected) else {
                panic!("tangent approach passed")
            };
            assert_eq!(refusal.leg, 0, "{}", refusal.error);
            assert!(
                matches!(
                    refusal.error.link_refusal,
                    Some(chipwise_camcore::pipeline::LinkRefusal::StockMotion {
                        leg: Some((0, 0)),
                        ..
                    })
                ),
                "{}",
                refusal.error
            );
            assert_eq!(std::ptr::from_ref(judge.stock()).cast::<()>(), before);
            let mut group = |judge: &mut dyn PreparedJudge| {
                if matches!(self.end, GroupEnd::EmptyUnwind) {
                    panic_any(AbandonedGroup);
                }
                offer(judge, &rest[..1])?;
                assert_ne!(std::ptr::from_ref(judge.stock()).cast::<()>(), before);
                // The nested group uses stock removed by the first offer.
                // Withdrawing the outer group also withdraws this motion.
                assert!(judge.try_group(&mut |judge| {
                    offer(judge, &rest[1..])?;
                    Ok(true)
                })?);
                match self.end {
                    GroupEnd::Discard => Ok(false),
                    GroupEnd::Error => Err(PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::Cancelled,
                        "Withdraw grouped trial",
                    )),
                    GroupEnd::Cancel => {
                        // The complete group was certified, but cancellation
                        // wins before its stock and motion can publish.
                        ctx.cancellation.cancel();
                        Ok(true)
                    }
                    GroupEnd::Unwind | GroupEnd::EmptyUnwind => panic_any(AbandonedGroup),
                }
            };
            let withdrawn = if matches!(self.end, GroupEnd::Unwind | GroupEnd::EmptyUnwind) {
                let unwind = catch_unwind(AssertUnwindSafe(|| judge.try_group(&mut group)))
                    .expect_err("group panic was swallowed");
                assert!(unwind.is::<AbandonedGroup>());
                Ok(false)
            } else {
                judge.try_group(&mut group)
            };
            match self.end {
                GroupEnd::Discard | GroupEnd::Unwind | GroupEnd::EmptyUnwind => {
                    assert!(!withdrawn?)
                }
                GroupEnd::Error => {
                    assert_eq!(withdrawn.unwrap_err().kind, PlanErrorKind::Cancelled)
                }
                GroupEnd::Cancel => {
                    assert_eq!(std::ptr::from_ref(judge.stock()).cast::<()>(), before);
                    let error = withdrawn.expect_err("cancelled group must refuse publication");
                    assert_eq!(error.kind, PlanErrorKind::Cancelled);
                    return Err(error);
                }
            }
            assert_eq!(std::ptr::from_ref(judge.stock()).cast::<()>(), before);
            assert!(
                offer(judge, &rest[1..]).is_err(),
                "discarded cut did not clear travel"
            );
            assert!(judge.try_group(&mut |judge| {
                offer(judge, &rest[..1])?;
                offer(judge, &rest[1..])?;
                Ok(true)
            })?);
            self.plan.generate_prepared(ctx)
        }

        fn record_prepared_audit(&self, report: &PreparedAudit) -> Result<(), PlanError> {
            self.plan.record_prepared_audit(report)
        }
    }

    let (stock, left, right) = lane();
    let tool = flat(1.0, 4.0);
    let options = CommitOptions {
        budget: BUDGET.scaled_to(STEP).unwrap(),
        ..CommitOptions::default()
    };
    let mut tools = ToolTable::new();
    tools.insert(ToolId("cutter".into()), tool.clone());
    for prefix in [0, 1] {
        let mut legs = Vec::new();
        if prefix > 0 {
            legs.push(leg(
                left + Vec3::Z,
                left,
                MoveKind::Link,
                PreparedIntent::Travel,
                1,
            ));
        }
        legs.push(leg(left, right, MoveKind::Cut, PreparedIntent::Remove, 2));
        legs.push(leg(right, left, MoveKind::Link, PreparedIntent::Travel, 3));
        let plain = pattern(legs.clone());
        let fresh = preview(&plain, &stock, &tool, None).unwrap();
        for end in [
            GroupEnd::Discard,
            GroupEnd::Error,
            GroupEnd::Cancel,
            GroupEnd::EmptyUnwind,
            GroupEnd::Unwind,
        ] {
            let grouped = Grouped {
                plan: pattern(legs.clone()),
                prefix,
                end,
            };
            let retried = with_job(&grouped, &stock, &tool, None, |job, env| {
                preview_prepared(job, env)
            });
            if matches!(end, GroupEnd::Cancel) {
                let Err(error) = retried else {
                    panic!("cancelled group returned a preview");
                };
                assert_eq!(error.kind, PlanErrorKind::Cancelled);
                assert!(grouped.plan.report.lock().unwrap().is_none());
                continue;
            }
            let retried = retried.unwrap();
            assert_eq!(retried.path, fresh.path);
            assert!(retried.collisions.is_empty());
            let result = grouped.plan.report.lock().unwrap();
            let baseline = plain.report.lock().unwrap();
            assert_eq!(
                serde_json::to_value(&result.as_ref().unwrap().levels).unwrap(),
                serde_json::to_value(&baseline.as_ref().unwrap().levels).unwrap(),
            );
            let (expected, _) = stock
                .commit_with_contacts(&fresh.path, &tools, options)
                .unwrap();
            let handoff = retried.audited.unwrap();
            let (taken, contacts, reused) = stock
                .commit_with_contacts_from(&retried.path, &tools, options, None, &handoff)
                .unwrap();
            assert!(contacts.is_empty());
            assert!(reused > 0);
            assert_eq!(taken.cutting_fingerprint(), expected.cutting_fingerprint());
            assert_eq!(
                taken.material_fingerprint(),
                expected.material_fingerprint()
            );
        }
    }
}

#[test]
fn prepared_audit_refuses_whole_path_after_a_clear_prefix() {
    let (stock, left, right) = lane();
    let before = stock.remaining_mm3();
    let air = leg(
        right + Vec3::X,
        right,
        MoveKind::Link,
        PreparedIntent::Travel,
        1,
    );
    let blocked = leg(right, left, MoveKind::Link, PreparedIntent::Travel, 2);
    let pattern = pattern(vec![air, blocked]);
    let error = run(&pattern, &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(
        error.message.contains("source chord 2, move 1 (Link)"),
        "{error}"
    );
    let report = pattern.report.lock().unwrap();
    let report = report.as_ref().unwrap();
    assert_eq!(report.levels[&0].clear, 1);
    assert_eq!(report.levels[&0].contacts, 1);
    assert_eq!(stock.remaining_mm3(), before);
}

#[test]
fn preview_reports_each_blocked_travel_and_replays_subsequent_cut() {
    let (stock, left, right) = lane();
    let before = stock.remaining_mm3();
    let pattern = pattern(vec![
        leg(left, right, MoveKind::Link, PreparedIntent::Travel, 1),
        leg(right, left, MoveKind::Link, PreparedIntent::Travel, 2),
        leg(left, right, MoveKind::Cut, PreparedIntent::Remove, 3),
        leg(right, left, MoveKind::Link, PreparedIntent::Travel, 4),
    ]);
    let preview = preview(&pattern, &stock, &flat(1., 4.), None).unwrap();
    assert_eq!(preview.path.spans.len(), 4);
    assert_eq!(preview.collisions.len(), 2);
    // A path with a contact stages no stock, so it hands none on.
    assert!(preview.audited.is_none());
    for (index, hit) in preview.collisions.iter().enumerate() {
        let leg = &pattern.stream.legs[index];
        assert_eq!((hit.span, hit.item), (index, 0));
        assert!((0.0..1.0).contains(&hit.fraction));
        assert_eq!(
            hit.at,
            leg.curve().point_at(leg.curve().length() * hit.fraction)
        );
        assert!(hit.at.x.abs() < 1.0);
        assert_eq!(
            hit.text,
            "Cutter collides with remaining stock during travel."
        );
        // The contact is typed: what met what, at its own station.
        let finding = hit.finding();
        assert_eq!(finding.code.as_str(), "plan.stock_contact");
        assert_eq!(finding.class, chipwise_finding::Class::Collision);
        assert_eq!(finding.tool_part, Some(chipwise_finding::ToolPart::Cutter));
        assert_eq!(finding.body, Some(chipwise_finding::Body::Stock));
        let at = finding.at.unwrap();
        assert_eq!(at.frame, chipwise_finding::Frame::Part);
        assert_eq!(at.xyz, hit.at.to_array());
        let station = chipwise_finding::Span {
            span: index as u32,
            index: 0,
        };
        assert_eq!(finding.source, Some(station));
        assert_eq!(finding.move_fraction.unwrap().get(), hit.fraction);
        assert!(finding.observed.is_some());
        assert!(finding.blocks_post());
    }
    // The second leg retraces the first, so both pass every point between
    // them. Each contact keeps its own identity.
    let [out, back] = [0, 1].map(|index| preview.collisions[index].finding());
    assert_ne!(out.id(), back.id());
    let same_place = chipwise_finding::Finding {
        at: out.at,
        move_fraction: out.move_fraction,
        ..back.clone()
    };
    assert_ne!(out.id(), same_place.id());
    assert!(
        preview
            .first_refusal
            .unwrap()
            .message
            .contains("source chord 1")
    );
    assert_eq!(stock.remaining_mm3(), before);
    let report = pattern.report.lock().unwrap();
    let counts = &report.as_ref().unwrap().levels[&0];
    assert_eq!((counts.audited, counts.clear, counts.contacts), (4, 2, 2));
}

/// #531: travel that grazes real stock by less than the stock model's
/// sampling error. The column audit lets travel sit that far into stock;
/// the replay of the leg, which meets the stock on its own rays, sees the
/// graze the posted replay reports. A 2 mm cutter at Z -0.5 runs beside
/// stock: along the side of a block standing over y >= 0, square to the
/// grid, and at 30° to the grid past a round bar 4 mm across, on rays 0.1
/// and 0.07 mm apart. Stock 20 µm inside the cutter refuses the leg, as
/// half a millimetre does; 50 µm clear of it the leg stands.
#[test]
fn prepared_travel_grazing_stock_inside_the_sampling_error_is_refused() {
    let tool = flat(2.0, 4.0);
    let radius = 1.0;
    let travel = |spacing: f64, square: bool, overlap: f64| {
        let blank = if square {
            StockBlank::Box(Aabb3 {
                min: Point3::new(0.0, 0.0, -1.0),
                max: Point3::new(4.0, 2.0, 1.0),
            })
        } else {
            StockBlank::Cylinder {
                start: Point3::new(2.0, 2.0, -1.0),
                end: Point3::new(2.0, 2.0, 1.0),
                radius: 2.0,
            }
        };
        let settings = DexelSettings {
            spacing: Some(spacing),
            finish_tolerance: 0.02,
        };
        let stock = DexelStock::new(blank, settings).unwrap();
        if overlap < 0.1 {
            assert!(chipwise_stockview::StockModel::sampling_error(&stock) > overlap);
        }
        // Square to the side the line runs along y = overlap - radius. At
        // 30° it passes that far inside the cutter's rim of the bar, its
        // nearest approach to the bar's axis at right angles to the line.
        let (direction, through) = if square {
            (Vec3::X, Point3::new(2.0, overlap - radius, -0.5))
        } else {
            let direction = Vec3::new(0.75_f64.sqrt(), 0.5, 0.0);
            let normal = Vec3::new(0.5, -(0.75_f64.sqrt()), 0.0);
            (
                direction,
                Point3::new(2.0, 2.0, -0.5) + normal * (2.0 + radius - overlap),
            )
        };
        let from = through - direction * 3.0;
        let to = through + direction * 3.0;
        let pattern = pattern(vec![leg(
            from,
            to,
            MoveKind::Link,
            PreparedIntent::Travel,
            1,
        )]);
        run(&pattern, &stock, &tool, None)
    };
    for spacing in [0.1, 0.07] {
        for square in [true, false] {
            let case = format!("{spacing} mm rays, square {square}");
            assert!(travel(spacing, square, -0.05).is_ok(), "{case}");
            for overlap in [0.02, 0.5] {
                assert!(
                    travel(spacing, square, overlap).is_err(),
                    "{case}, {overlap} mm in"
                );
            }
        }
    }
}

#[test]
fn preview_excludes_collisions_from_an_offer_the_planner_discarded() {
    let (stock, left, right) = lane();
    let start = right + Vec3::X;
    let safe = leg(start, right, MoveKind::Link, PreparedIntent::Travel, 1);
    let mut pattern = pattern(vec![
        safe,
        leg(right, left, MoveKind::Cut, PreparedIntent::Remove, 2),
    ]);
    pattern.refused_offer = vec![
        safe,
        leg(right, left, MoveKind::Link, PreparedIntent::Travel, 2),
    ];
    let preview = preview(&pattern, &stock, &flat(1., 4.), None).unwrap();
    assert_eq!(preview.path.spans.len(), 2);
    assert!(preview.collisions.is_empty());
    assert!(preview.first_refusal.is_none());
    let report = pattern.report.lock().unwrap();
    let counts = &report.as_ref().unwrap().levels[&0];
    assert_eq!((counts.audited, counts.clear, counts.contacts), (2, 2, 0));
}

#[test]
fn preview_rechecks_accepted_motion_when_the_final_axis_changes() {
    let stock = box_stock(Point3::new(9., 9., 0.), Point3::new(10., 10., 1.));
    let fixture = box_mesh(Point3::new(-0.2, -0.2, 1.0), Point3::new(0.2, 0.2, 1.5));
    let mut pattern = pattern(vec![leg(
        Point3::new(-2., 0., 0.),
        Point3::new(2., 0., 0.),
        MoveKind::Link,
        PreparedIntent::Travel,
        1,
    )]);
    pattern.accepted_offer_axis = Some(Unit3::X);
    let preview = with_job(
        &pattern,
        &stock,
        &flat(1., 4.),
        Some(&fixture),
        |job, env| {
            let job = OpInput {
                policy: &SolverAxes,
                ..job.clone()
            };
            preview_prepared(&job, env)
        },
    )
    .unwrap();
    assert_eq!(preview.collisions.len(), 1);
    assert_eq!(preview.collisions[0].text, "Cutter cannot clear a fixture.");
    // The refusal for this contact supplies its cause.
    let finding = preview.collisions[0].finding();
    assert_eq!(finding.code.as_str(), "plan.assembly_contact");
    assert_eq!(finding.class, chipwise_finding::Class::Collision);
    assert_eq!(finding.tool_part, Some(chipwise_finding::ToolPart::Cutter));
    assert!(matches!(
        finding.body,
        Some(chipwise_finding::Body::Fixture(_))
    ));
    assert_eq!(
        finding.detail.as_deref(),
        Some("Cutter cannot clear a fixture.")
    );
}

#[test]
fn preview_refuses_indeterminate_travel_and_invalid_motion() {
    let (stock, left, right) = lane();
    let travel = leg(left, right, MoveKind::Link, PreparedIntent::Travel, 1);
    let ball = assembly(CutterShape::Ball { diameter: 1.0 }, 1.0, 4.0);
    assert!(
        preview(&pattern(vec![travel]), &stock, &ball, None)
            .unwrap_err()
            .message
            .contains("needs a flat cylindrical cutter")
    );
    let detached = leg(
        right + Vec3::X,
        left,
        MoveKind::Link,
        PreparedIntent::Travel,
        2,
    );
    assert!(
        preview(
            &pattern(vec![travel, detached]),
            &stock,
            &flat(1., 4.),
            None
        )
        .err()
        .unwrap()
        .message
        .contains("discontinuous motion")
    );
}

#[test]
fn prepared_assembly_refuses_corrupted_connector() {
    let (stock, left, right) = lane();
    let cut = leg(left, right, MoveKind::Cut, PreparedIntent::Remove, 1);
    let detached = leg(
        right + Vec3::Y,
        left,
        MoveKind::Link,
        PreparedIntent::Travel,
        2,
    );
    let error = run(&pattern(vec![cut, detached]), &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(error.message.contains("discontinuous motion"), "{error}");
}

#[test]
fn prepared_audit_sweeps_holder_and_fixture_between_clear_endpoints() {
    let stock = box_stock(Point3::new(9., 9., 0.), Point3::new(10., 10., 1.));
    let from = Point3::new(-4., 0., 0.);
    let to = Point3::new(4., 0., 0.);
    let leg = leg(from, to, MoveKind::Link, PreparedIntent::Travel, 1);
    let fixture = box_mesh(Point3::new(-0.2, -0.2, 0.3), Point3::new(0.2, 0.2, 0.7));
    let error = run(&pattern(vec![leg]), &stock, &flat(1., 4.), Some(&fixture)).unwrap_err();
    assert!(
        error.message.contains("fixed scene assembly contact"),
        "{error}"
    );
    let holder = Holder {
        segments: vec![HolderSegment {
            height: 2.,
            lower_diameter: 4.,
            upper_diameter: 4.,
        }],
        ..Holder::default()
    };
    let tool = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 1. }, 4.).unwrap(),
        AssemblyGeometry {
            stickout: 7.,
            shank_diameter: 1.,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        Some(&holder),
    )
    .unwrap();
    let high_fixture = box_mesh(Point3::new(-0.2, 1.2, 7.4), Point3::new(0.2, 1.4, 8.));
    let error = run(&pattern(vec![leg]), &stock, &tool, Some(&high_fixture)).unwrap_err();
    let witness = error.assembly_contact.unwrap();
    assert!(format!("{:?}", witness.tool_component).contains("Holder"));
    assert!(witness.distance < 0.);
}

#[test]
fn prepared_decoded_coverage_refuses_a_lost_source_chord() {
    let a = Point3::ZERO;
    let b = Point3::X;
    let c = b + Point3::Y;
    let pattern = pattern(vec![
        leg(a, b, MoveKind::Ramp, PreparedIntent::Remove, 1),
        leg(b, c, MoveKind::Cut, PreparedIntent::Remove, 2),
    ]);
    let first = DecodedPreparedLeg {
        span: 0,
        from: a,
        to: b,
    };
    let second = DecodedPreparedLeg {
        span: 1,
        from: b,
        to: c,
    };
    pattern
        .stream
        .verify_decoded_coverage(&[first, second], STEP)
        .unwrap();
    let second = DecodedPreparedLeg {
        span: 1,
        from: b,
        to: c,
    };
    let error = pattern
        .stream
        .verify_decoded_coverage(&[second], STEP)
        .unwrap_err();
    assert!(error.message.contains("source chord 1"), "{error}");
}

#[test]
fn decoded_coverage_distinguishes_the_two_visits_to_a_circle_seam() {
    let seam = Point3::X;
    let circle = PreparedLeg {
        turn: Some(PreparedTurn {
            center: Point3::ZERO,
            normal: Unit3::Z,
            turns: 0,
        }),
        ..leg(seam, seam, MoveKind::Cut, PreparedIntent::Remove, 1)
    };
    let pattern = pattern(vec![circle]);
    let curve = circle.curve();
    let short = DecodedPreparedLeg {
        span: 0,
        from: seam,
        to: curve.point_at(STEP / 2.0),
    };
    assert!(
        pattern
            .stream
            .verify_decoded_coverage(&[short], STEP)
            .is_err(),
        "motion close to the seam has not delivered a turn"
    );
    let decoded: Vec<_> = curve
        .flatten(STEP / 4.0)
        .windows(2)
        .map(|pair| DecodedPreparedLeg {
            span: 0,
            from: pair[0],
            to: pair[1],
        })
        .collect();
    pattern
        .stream
        .verify_decoded_coverage(&decoded, STEP)
        .unwrap();

    // Identical positions on successive visits cannot satisfy a second
    // turn without another traversal around the circle.
    let twice = PreparedLeg {
        turn: circle.turn.map(|turn| PreparedTurn { turns: 1, ..turn }),
        ..circle
    };
    let twice = PreparedStream {
        legs: vec![twice],
        ..pattern.stream
    };
    assert!(twice.verify_decoded_coverage(&decoded, STEP).is_err());
    let replayed: Vec<_> = decoded
        .iter()
        .chain(&decoded)
        .map(|piece| DecodedPreparedLeg {
            span: piece.span,
            from: piece.from,
            to: piece.to,
        })
        .collect();
    twice.verify_decoded_coverage(&replayed, STEP).unwrap();
}

#[test]
fn decoded_arc_must_stay_within_post_step_between_midpoint_and_endpoint() {
    let from = Point3::X;
    let to = Point3::new(0.2_f64.cos(), 0.2_f64.sin(), 0.0);
    let arc = PreparedLeg {
        turn: Some(PreparedTurn {
            center: Point3::ZERO,
            normal: Unit3::Z,
            turns: 0,
        }),
        ..leg(from, to, MoveKind::Cut, PreparedIntent::Remove, 1)
    };
    let pattern = pattern(vec![arc]);
    let decoded = DecodedPreparedLeg {
        span: 0,
        from: 0.9901 * from,
        to,
    };
    let step = 0.01;
    let radial_departure = |t: f64| 1.0 - decoded.from.lerp(decoded.to, t).length();
    assert!(radial_departure(0.0) < step);
    assert!(radial_departure(0.5) < step);
    assert!(radial_departure(0.25) > step);
    assert!(
        pattern
            .stream
            .verify_decoded_coverage(&[decoded], step)
            .is_err()
    );
}

#[test]
fn decoded_tilted_helix_checks_displaced_chords_with_axial_rise() {
    let rotation = DQuat::from_rotation_y(0.71);
    let center = Point3::new(2.0, -3.0, 4.0);
    let point = |local: Vec3| center + rotation * local;
    let axis = Unit3::new(rotation * Vec3::Z).unwrap();
    let to = point(Vec3::new(0.2_f64.cos(), 0.2_f64.sin(), 0.12));
    let helix = PreparedLeg {
        turn: Some(PreparedTurn {
            center,
            normal: axis,
            turns: 0,
        }),
        ..leg(point(Vec3::X), to, MoveKind::Cut, PreparedIntent::Remove, 1)
    };
    assert!(matches!(helix.curve(), Curve3::Helix { .. }));
    let mut stream = pattern(vec![helix]).stream;
    stream.axis = axis;
    let decoded = |radius, axial| DecodedPreparedLeg {
        span: 0,
        from: point(Vec3::new(radius, 0.0, axial)),
        to,
    };
    assert!(
        stream
            .verify_decoded_coverage(&[decoded(0.9902, 0.001)], 0.01)
            .is_err()
    );
    stream
        .verify_decoded_coverage(&[decoded(0.998, 0.001)], 0.01)
        .unwrap();
}

#[test]
fn decoded_coverage_requires_a_valid_nominal_circular_descriptor() {
    let from = Point3::X;
    let to = 1.02 * Point3::new(0.01_f64.cos(), 0.01_f64.sin(), 0.0);
    let arc = PreparedLeg {
        turn: Some(PreparedTurn {
            center: Point3::ZERO,
            normal: Unit3::Z,
            turns: 0,
        }),
        ..leg(from, to, MoveKind::Cut, PreparedIntent::Remove, 1)
    };
    let step = 0.001;
    assert!(arc.curve().validate(step).is_err());
    let pattern = pattern(vec![arc]);
    let decoded = DecodedPreparedLeg { span: 0, from, to };
    assert!(
        pattern
            .stream
            .verify_decoded_coverage(&[decoded], step)
            .is_err()
    );
}

#[test]
fn decoded_terminal_rounding_cannot_reuse_stroke_progress() {
    let stream = pattern(vec![leg(
        Point3::ZERO,
        Point3::X,
        MoveKind::Cut,
        PreparedIntent::Remove,
        1,
    )])
    .stream;
    let chord = |from, to| DecodedPreparedLeg {
        span: 0,
        from: Vec3::X * from,
        to: Vec3::X * to,
    };
    assert!(
        stream
            .verify_decoded_coverage(&[chord(0.0, 0.999), chord(0.992, 0.996)], 0.01)
            .is_err()
    );
    stream
        .verify_decoded_coverage(&[chord(0.0, 0.996)], 0.01)
        .unwrap();
    stream
        .verify_decoded_coverage(&[chord(0.0, 0.996), chord(0.996, 0.999)], 0.01)
        .unwrap();
}

#[test]
fn decoded_strokes_cannot_get_credit_across_an_interruption() {
    let pattern = pattern(vec![leg(
        Point3::ZERO,
        Point3::X,
        MoveKind::Cut,
        PreparedIntent::Remove,
        1,
    )]);
    let first = DecodedPreparedLeg {
        span: 0,
        from: Point3::ZERO,
        to: Point3::X * 0.5,
    };
    let missing = DecodedPreparedLeg {
        span: 0,
        from: Point3::X * (0.5 + STEP / 2.0),
        to: Point3::X,
    };
    let resumed = DecodedPreparedLeg {
        from: first.to,
        ..missing
    };
    assert!(
        pattern
            .stream
            .verify_decoded_coverage(&[first, missing], STEP)
            .is_err()
    );
    let first = DecodedPreparedLeg {
        span: 0,
        from: Point3::ZERO,
        to: Point3::X * 0.5,
    };
    pattern
        .stream
        .verify_decoded_coverage(&[first, resumed], STEP)
        .unwrap();
}

#[test]
fn prepared_audit_clears_the_column_at_a_terminal_cut_station() {
    let stock = box_stock(Point3::new(-0.5, -1.0, 0.0), Point3::new(0.5, 1.0, 0.3));
    let entry = Point3::new(0.8, 2.0, 0.0);
    let station = Point3::new(0.8, 0.0, 0.0);
    let exit = station + Vec3::Z;
    let pattern = pattern(vec![
        leg(entry, station, MoveKind::Cut, PreparedIntent::Remove, 1),
        leg(station, exit, MoveKind::Link, PreparedIntent::Travel, 2),
    ]);
    let path = run(&pattern, &stock, &flat(1.0, 4.0), None).unwrap();
    assert_eq!(path.spans.len(), 2);
    let report = pattern.report.lock().unwrap();
    let counts = &report.as_ref().unwrap().levels[&0];
    assert_eq!(counts.clear, 2);
    assert!(counts.columns_tested > 0);

    // This top-plane point is inside the cutter and the old blank, so a
    // coarse contour at the top cannot certify contact. The terminal cut
    // cleared its column before the lift.
    let witness = Point3::new(0.4, 0.0, 0.3);
    // Query just inside the original top face to avoid classifying the
    // blank's boundary itself as solid.
    assert!(stock.occupied(witness - STEP * Vec3::Z).unwrap().inside);
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), flat(1.0, 4.0));
    let prefix = Toolpath {
        spans: vec![path.spans[0].clone()],
        ..path
    };
    let replay = stock
        .commit(
            &prefix,
            &tools,
            CommitOptions {
                budget: BUDGET.scaled_to(STEP).unwrap(),
                ..CommitOptions::default()
            },
        )
        .unwrap();
    assert!(!replay.occupied(witness - STEP * Vec3::Z).unwrap().inside);
}

#[test]
fn prepared_audit_refuses_a_thin_live_dexel_column() {
    // Both transverse dimensions are narrower than the native sampling pitch.
    // The blank still contains a live dexel and must not disappear between
    // centres on a coarser clearance lattice.
    let thin = PITCH / 2.0;
    let stock = box_stock(Point3::new(-thin, -thin, 0.0), Point3::new(0.0, 0.0, 0.3));
    let leg = leg(
        Point3::new(-2.0, -thin / 2.0, -0.25),
        Point3::new(2.0, -thin / 2.0, -0.25),
        MoveKind::Link,
        PreparedIntent::Travel,
        1,
    );
    let pattern = pattern(vec![leg]);
    let error = run(&pattern, &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(
        error.message.contains("dexel stock cutter contact"),
        "{error}"
    );
    let report = pattern.report.lock().unwrap();
    let counts = &report.as_ref().unwrap().levels[&0];
    assert_eq!(counts.contacts, 1);
    assert!(counts.columns_tested > 0);
}

fn thin_strip_after_cut() -> (DexelStock, Prepared) {
    // Narrower than one native pitch and entirely inside a coarse replay
    // bin. Only the prefix is cut, so the untouched rays must survive.
    let half_width = PITCH / 4.0;
    let stock = box_stock(
        Point3::new(-1.0, -half_width, 0.0),
        Point3::new(1.0, half_width, 0.3),
    );
    let a = Point3::new(-2.0, 0.0, -0.25);
    let b = Point3::new(0.0, 0.0, -0.25);
    let c = Point3::new(2.0, 0.0, -0.25);
    let pattern = pattern(vec![
        leg(a, b, MoveKind::Cut, PreparedIntent::Remove, 1),
        leg(b, c, MoveKind::Link, PreparedIntent::Travel, 2),
    ]);
    (stock, pattern)
}

#[test]
fn prepared_sparse_bins_preserve_a_thin_live_column_after_a_cut() {
    let (stock, pattern) = thin_strip_after_cut();
    let error = run(&pattern, &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(error.message.contains("source chord 2"), "{error}");
    assert!(
        error.message.contains("dexel stock cutter contact"),
        "{error}"
    );
    let receipt = pattern.report.lock().unwrap();
    let level = &receipt.as_ref().unwrap().levels[&0];
    assert_eq!((level.clear, level.contacts, level.unresolved), (1, 1, 0));
}

#[test]
fn prepared_sparse_audit_reports_the_same_contact_across_thread_counts() {
    let (stock, pattern) = thin_strip_after_cut();
    let tool = flat(1.0, 4.0);
    let measure = |threads| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let error = run(&pattern, &stock, &tool, None).unwrap_err();
            let receipt = pattern.report.lock().unwrap();
            let receipt = receipt.as_ref().unwrap();
            let level = &receipt.levels[&0];
            (
                error,
                level.audited,
                level.clear,
                level.contacts,
                level.unresolved,
                level.columns_tested,
            )
        })
    };
    let single = measure(1);
    assert!(
        single.0.message.contains("dexel stock cutter contact"),
        "{}",
        single.0
    );
    assert_eq!(single, measure(4));
}

fn helix_ramp() -> PreparedLeg {
    // One descending turn of radius 0.3 about the lane's centre, entering
    // from above the blank and finishing 0.1 mm into it.
    PreparedLeg {
        turn: Some(PreparedTurn {
            center: Point3::new(0.0, 0.0, 0.4),
            normal: Unit3::Z,
            turns: 0,
        }),
        ..leg(
            Point3::new(0.3, 0.0, 0.4),
            Point3::new(0.3, 0.0, 0.2),
            MoveKind::Ramp,
            PreparedIntent::Remove,
            1,
        )
    }
}

#[test]
fn prepared_helix_ramp_is_audited_and_assembled_as_one_helix() {
    let (stock, _, _) = lane();
    let ramp = helix_ramp();
    let before = stock.remaining_mm3();
    let pattern = pattern(vec![ramp]);
    let path = run(&pattern, &stock, &flat(1.0, 4.0), None).unwrap();
    let Span::ConstantAxis { moves, .. } = &path.spans[0] else {
        panic!("fixed-axis span")
    };
    assert!(matches!(moves[0].curve, Curve3::Helix { turns: 0, .. }));
    let receipt = pattern.report.lock().unwrap();
    assert_eq!(receipt.as_ref().unwrap().levels[&0].clear, 1);

    // The audited helix removes stock when committed from the same blank.
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), flat(1.0, 4.0));
    let budget = BUDGET.scaled_to(STEP).unwrap();
    let options = CommitOptions {
        budget,
        ..CommitOptions::default()
    };
    assert!(
        stock
            .commit(&path, &tools, options)
            .unwrap()
            .remaining_mm3()
            < before
    );

    let decoded: Vec<_> = ramp
        .curve()
        .flatten(STEP / 4.0)
        .windows(2)
        .map(|pair| DecodedPreparedLeg {
            span: 0,
            from: pair[0],
            to: pair[1],
        })
        .collect();
    pattern
        .stream
        .verify_decoded_coverage(&decoded, STEP)
        .unwrap();
    // A straight plunge between the helix endpoints skips the whole turn.
    let shortcut = DecodedPreparedLeg {
        span: 0,
        from: ramp.from,
        to: ramp.to,
    };
    let error = pattern
        .stream
        .verify_decoded_coverage(&[shortcut], STEP)
        .unwrap_err();
    assert!(error.message.contains("source chord 1"), "{error}");
    let reversed: Vec<_> = decoded
        .iter()
        .rev()
        .map(|piece| DecodedPreparedLeg {
            span: 0,
            from: piece.to,
            to: piece.from,
        })
        .collect();
    assert!(
        pattern
            .stream
            .verify_decoded_coverage(&reversed, STEP)
            .is_err()
    );
}

/// The preview hands on the stock its path's own commit makes: the
/// incoming stock cut by every leg in order. Travel it found clear and a
/// cut that removed nothing are swept with the next commit, in a run or
/// with a single cut, and the travel after the last cut is left to the
/// commit. Taking that stock gives the commit a fresh commit of the path
/// gives. An offer the planner withdrew leaves nothing in it. Shown on a
/// plate cut by lines and on a lane cut by one helix.
#[test]
fn prepared_preview_hands_on_the_stock_its_path_cuts() {
    let travel = |from, to, chord| leg(from, to, MoveKind::Link, PreparedIntent::Travel, chord);
    let cut = |from, to, chord| leg(from, to, MoveKind::Cut, PreparedIntent::Remove, chord);
    let p = Point3::new;
    let plate = box_stock(p(0.0, -1.0, 0.0), p(4.0, 1.0, 0.3));
    let lines = vec![
        travel(p(-3.0, 0.0, 2.0), p(-2.0, 0.0, 2.0), 1),
        travel(p(-2.0, 0.0, 2.0), p(-2.0, 0.0, -0.25), 2),
        cut(p(-2.0, 0.0, -0.25), p(2.0, 0.0, -0.25), 3),
        // Back over what the last cut cleared: it removes nothing.
        cut(p(2.0, 0.0, -0.25), p(1.0, 0.0, -0.25), 4),
        cut(p(1.0, 0.0, -0.25), p(1.0, 0.6, -0.25), 5),
        travel(p(1.0, 0.6, -0.25), p(1.0, 0.6, 2.0), 6),
        travel(p(1.0, 0.6, 2.0), p(3.5, -2.0, 2.0), 7),
        travel(p(3.5, -2.0, 2.0), p(3.5, -2.0, -0.25), 8),
        cut(p(3.5, -2.0, -0.25), p(3.5, 2.0, -0.25), 9),
        travel(p(3.5, 2.0, -0.25), p(3.5, 2.0, 2.0), 10),
    ];
    let tool = flat(1.0, 4.0);
    let mut tools = ToolTable::new();
    tools.insert(ToolId("cutter".into()), tool.clone());
    let (lane, _, _) = lane();
    let mut withdrawn = pattern(lines.clone());
    withdrawn.refused_offer = vec![
        travel(p(-3.0, 0.0, 2.0), p(-3.0, 1.0, 2.0), 1),
        travel(p(-3.0, 1.0, 2.0), p(3.0, 1.0, 2.0), 2),
        travel(p(3.0, 1.0, 2.0), p(3.0, 0.0, -0.25), 3),
    ];
    // A plate narrower than one pitch. The turn and the ordinary
    // straight cut run together. Travel back over the prefix may use
    // that clearance. A further 0.4 mm to the right still finds stock.
    let strip = box_stock(p(-1.5, -PITCH / 4., 0.), p(1.5, PITCH / 4., 0.3));
    let ramp = helix_ramp();
    let b = p(0.65, 0., 0.2);
    let line = cut(ramp.to, b, 2);
    let mut mixed = pattern(vec![ramp, line, travel(b, ramp.to, 3)]);
    mixed.refused_offer = vec![ramp, line, travel(b, p(1.05, 0., 0.2), 3)];
    let refused = run(&pattern(mixed.refused_offer.clone()), &strip, &tool, None).unwrap_err();
    assert!(refused.message.contains("source chord 3"), "{refused}");
    for (label, stock, prepared) in [
        ("lines", &plate, pattern(lines)),
        ("withdrawn offer", &plate, withdrawn),
        ("helix", &lane, pattern(vec![helix_ramp()])),
        ("turn and straight cut", &strip, mixed),
    ] {
        let preview = preview(&prepared, stock, &tool, None).unwrap();
        assert!(preview.collisions.is_empty(), "{label}");
        let audited = preview.audited.expect(label);
        let path = &preview.path;
        let curved = prepared.stream.legs.iter().any(|leg| leg.turn.is_some());
        // Ordinary operation replay and a much finer chord policy.
        // Only the former has the same sweeps for a turn. Both must
        // deliver exactly their own fresh history and material.
        for budget in [BUDGET, BUDGET.scaled_to(STEP).unwrap()] {
            let options = CommitOptions {
                budget,
                ..CommitOptions::default()
            };
            let (fresh, contacts) = stock.commit_with_contacts(path, &tools, options).unwrap();
            let (taken, taken_contacts, covered) = stock
                .commit_with_contacts_from(path, &tools, options, None, &audited)
                .unwrap();
            assert_eq!(
                covered > 0,
                !curved || budget == BUDGET,
                "{label} {budget:?}"
            );
            assert_eq!(
                format!("{taken_contacts:?}"),
                format!("{contacts:?}"),
                "{label}"
            );
            assert_eq!(
                format!("{:?}", taken.history()),
                format!("{:?}", fresh.history()),
                "{label}"
            );
            assert_eq!(
                taken.time_s().to_bits(),
                fresh.time_s().to_bits(),
                "{label}"
            );
            assert_eq!(
                taken.remaining_mm3().to_bits(),
                fresh.remaining_mm3().to_bits(),
                "{label}"
            );
            assert!(fresh.remaining_mm3() < stock.remaining_mm3(), "{label}");
            assert_eq!(taken.material_fingerprint(), fresh.material_fingerprint());
            assert_eq!(taken.cutting_fingerprint(), fresh.cutting_fingerprint());
        }
    }
}

#[test]
fn a_large_fitting_share_cannot_coarsen_a_turn_beyond_tessellation() {
    use chipwise_geom::tolerance::ToleranceBudget;

    let (stock, _, _) = lane();
    let tool = flat(1.0, 4.0);
    let mut tools = ToolTable::new();
    tools.insert(ToolId("cutter".into()), tool.clone());
    let budget =
        |fitting| ToleranceBudget::new(0.05, [0.001, 0.003, 0.010, fitting, 0.005]).unwrap();
    let prepared = pattern(vec![helix_ramp()]);
    let preview = with_job(&prepared, &stock, &tool, None, |job, env| {
        env.tolerance = budget(0.030);
        preview_prepared(job, env).unwrap()
    });
    let audited = preview.audited.unwrap();
    for (fitting, reusable) in [(0.030, false), (0.001, true)] {
        let options = CommitOptions {
            budget: budget(fitting),
            ..CommitOptions::default()
        };
        let (taken, _, covered) = stock
            .commit_with_contacts_from(&preview.path, &tools, options, None, &audited)
            .unwrap();
        let fresh = stock.commit(&preview.path, &tools, options).unwrap();
        assert_eq!(covered > 0, reusable);
        assert_eq!(taken.material_fingerprint(), fresh.material_fingerprint());
        assert_eq!(taken.cutting_fingerprint(), fresh.cutting_fingerprint());
    }
}

#[test]
fn prepared_assembly_refuses_circular_travel_and_tilted_turns() {
    let (stock, _, _) = lane();
    let travel = PreparedLeg {
        kind: MoveKind::Link,
        intent: PreparedIntent::Travel,
        ..helix_ramp()
    };
    let error = run(&pattern(vec![travel]), &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(
        error.message.contains("Circular prepared motion"),
        "{error}"
    );
    let mut tilted = helix_ramp();
    tilted.turn.as_mut().unwrap().normal = Unit3::X;
    let error = run(&pattern(vec![tilted]), &stock, &flat(1.0, 4.0), None).unwrap_err();
    assert!(
        error.message.contains("Circular prepared motion"),
        "{error}"
    );
}
