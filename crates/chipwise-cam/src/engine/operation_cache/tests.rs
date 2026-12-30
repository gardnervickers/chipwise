use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_stockview::{AnalyticStock, Built, StockBlank, StockBuilder};
use chipwise_toolpath::{
    CoolantMode, Feed, MachineEvent, Move, MoveKind, OpId, Span, ToolId, Toolpath,
};
use serde_json::json;

use super::*;
use crate::{
    OperationPlanningSource, Part, Planned, Planner, analyse_step,
    engine::{
        NextPlanInput, NextRegistry, PlanChain,
        stock::{Dexels, dexel},
    },
};

const SAMPLE: &[u8] = include_bytes!("../../../../../cam/fixtures/step-units/cube-mm.step");

#[derive(Clone, Default)]
struct CountingPlanner(Arc<Mutex<Vec<String>>>);

impl NextPlanner for CountingPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        self.0.lock().unwrap().push(op.id().to_owned());
        let collision = op.overrides().get("test_collision") == Some(&Value::Bool(true));
        let bounds = input.stock_bounds;
        let y = bounds.min[1].midpoint(bounds.max[1]);
        let z = input.part.bbox.max[2] - if collision { 0.5 } else { 0.0 };
        let curve = Curve3::line(
            Point3::new(bounds.min[0] - 20., y, z),
            Point3::new(bounds.max[0] + 20., y, z),
        )
        .unwrap();
        let tool = if op.overrides().get("test_unknown_tool") == Some(&Value::Bool(true)) {
            "missing"
        } else {
            input.tool.unwrap()["id"].as_str().unwrap()
        };
        let feed = if collision {
            Feed::Rapid
        } else {
            Feed::PerMinute(
                op.overrides()
                    .get("test_feed")
                    .and_then(Value::as_f64)
                    .unwrap_or(120.),
            )
        };
        let mut moves = vec![Move {
            curve,
            kind: if collision {
                MoveKind::Rapid
            } else {
                MoveKind::Cut
            },
            feed,
            tag: Default::default(),
        }];
        let end = curve.end();
        // Cuts back along the same line: the same material, cut twice.
        if op.overrides().get("test_retrace") == Some(&Value::Bool(true)) {
            moves.push(Move {
                curve: Curve3::line(end, curve.start()).unwrap(),
                kind: MoveKind::Cut,
                feed,
                tag: Default::default(),
            });
        }
        // Retracts clear of the stock: a longer path that cuts nothing more.
        if let Some(height) = op.overrides().get("test_retract").and_then(Value::as_f64) {
            let from = moves.last().unwrap().curve.end();
            moves.push(Move {
                curve: Curve3::line(from, Point3::new(from.x, from.y, bounds.max[2] + height))
                    .unwrap(),
                kind: MoveKind::Rapid,
                feed: Feed::Rapid,
                tag: Default::default(),
            });
        }
        Ok(PlannedOperation::with_path(
            Toolpath {
                op: OpId(op.id().to_owned()),
                tool: ToolId(tool.into()),
                spans: vec![Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves,
                }],
                tolerance: Default::default(),
            },
            0.0,
        )
        .with_spindle_rpm(10_000.0))
    }
}

struct Coupon {
    part: Part,
    job: Job,
    ids: [String; 3],
    registry: NextRegistry,
    planner: CountingPlanner,
}

impl Coupon {
    fn new() -> Self {
        let part = analyse_step(SAMPLE).unwrap();
        let mut job = Planner::default()
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        let first = job
            .operations
            .iter()
            .find(|op| op.kind == OpKind::Facing)
            .unwrap()
            .id
            .clone();
        let second = job.duplicate_operation(&first).unwrap();
        let third = job.duplicate_operation(&second).unwrap();
        let planner = CountingPlanner::default();
        let mut registry = NextRegistry::default();
        registry.register_operation_strategy("facing", planner.clone(), "CountingPlanner");
        Self {
            part,
            job,
            ids: [first, second, third],
            registry,
            planner,
        }
    }

    fn plan(&self, cache: &mut Planner, job: &Job) -> Planned {
        cache
            .plan_preview_with_registry(
                &self.part,
                crate::Planner::default()
                    .with_suggested_setups(&self.part, job.clone())
                    .unwrap(),
                &self.registry,
            )
            .unwrap()
    }

    fn plan_final(&self, cache: &mut Planner, job: &Job) -> Planned {
        crate::plan_inner(&self.part, job.clone(), cache, &self.registry, true).unwrap()
    }

    fn assert_calls(&self, expected: &[&str]) {
        assert_eq!(
            std::mem::take(&mut *self.planner.0.lock().unwrap()),
            expected
        );
    }

    fn assert_paths(&self, plan: &Planned, expected: &[&str]) {
        assert_eq!(
            plan.programs
                .iter()
                .flat_map(|setup| &setup.toolpaths)
                .map(|path| path.op.0.as_str())
                .collect::<Vec<_>>(),
            expected,
            "{:?}",
            plan.export.blocking_reasons
        );
    }
}

fn uncached() -> Planner {
    let mut planner = Planner::default();
    planner.operations.paths = TraceStore::disabled();
    planner.operations.reads = TraceStore::disabled();
    planner.operations.commits.entries = TraceStore::disabled();
    planner.setups = crate::engine::resolved_setup::SetupTraces::disabled();
    planner
}

fn operation<'a>(job: &'a mut Job, id: &str) -> &'a mut Operation {
    job.operations
        .iter_mut()
        .find(|operation| operation.id == id)
        .unwrap()
}

fn bytes(plan: &Planned) -> Vec<u8> {
    serde_json::to_vec(plan).unwrap()
}

/// The flip coupon's two setups, planned again unchanged with the largest
/// stock cache, reuse every path and every stock commit.
#[test]
fn unchanged_flip_coupon_reuses_every_operation() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/flip.step"
    ))
    .unwrap();
    let mut planner = Planner::default();
    planner.operations.commits.max_bytes = stock_cache_limit::CEILING_BYTES;
    let cold = assert_unchanged_plan("flip coupon", &part, &Job::default(), &mut planner);
    assert_eq!(cold.programs.len(), 2);
}

fn assert_unchanged_plan(name: &str, part: &Part, inputs: &Job, planner: &mut Planner) -> Planned {
    let inputs = &Planner::default()
        .with_suggested_setups(part, inputs.clone())
        .unwrap();
    let start = Instant::now();
    let cold = planner.plan_preview(part, inputs.clone()).unwrap();
    let cold_elapsed = start.elapsed();
    eprintln!(
        "{name} path cache: {} entries, {} bytes",
        planner.operations.paths.entries.len(),
        planner.operations.paths.bytes,
    );
    planner.operations.commits.report_storage(name);
    let commits = &mut planner.operations.commits;
    let cold_commits =
        std::mem::take(&mut commits.hits) + std::mem::take(&mut commits.misses).len();

    let start = Instant::now();
    let restored = serde_json::from_slice(&serde_json::to_vec(inputs).unwrap()).unwrap();
    // The fixture request is intentionally absent from the serialized job.
    let restored = planner.with_suggested_setups(part, restored).unwrap();
    let warm = planner.plan_preview(part, restored).unwrap();
    let warm_elapsed = start.elapsed();
    let mut path_hits = 0;
    let path_misses: Vec<_> = warm
        .operation_outcomes
        .iter()
        .filter_map(|outcome| match outcome.planning?.source {
            OperationPlanningSource::Reused => {
                path_hits += 1;
                None
            }
            OperationPlanningSource::Planned => outcome["id"].as_str(),
        })
        .collect();
    let commits = &planner.operations.commits;
    let commit_misses = &commits.misses;
    eprintln!(
        "{name}: cold {cold_elapsed:.3?}, unchanged {warm_elapsed:.3?}, {path_hits} path hits, {} path misses, {} commit hits, {} commit misses",
        path_misses.len(),
        commits.hits,
        commit_misses.len(),
    );
    assert_eq!(
        path_hits + path_misses.len(),
        cold.operation_outcomes
            .iter()
            .filter(|op| op.planning.is_some())
            .count(),
    );
    assert!(path_hits > 0 && cold_commits > 0);
    assert!(
        path_misses.is_empty() && commit_misses.is_empty(),
        "path misses: {path_misses:?}, commit misses: {commit_misses:?}"
    );
    assert_eq!(commits.hits, cold_commits);
    assert!(bytes(&cold) == bytes(&warm), "{name}: plan bytes changed");
    cold
}

/// The carried mount uses the requested jaw geometry on every edit.
#[test]
fn edited_carried_fixture_matches_a_plan_with_traces_disabled() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/flip.step"
    ))
    .unwrap();
    let mut cache = Planner::default();
    let mut job = cache.with_suggested_setups(&part, Job::default()).unwrap();
    let first = cache.plan_preview(&part, job.clone()).unwrap();
    assert_eq!(first.plan["setups"][1]["incoming_stock_source"], "carried");
    job.setups[1].vise = Some(serde_json::from_value(json!({"jawWidth": 22.25})).unwrap());
    let warm = cache.plan_preview(&part, job.clone()).unwrap();
    let fresh = uncached().plan_preview(&part, job).unwrap();
    assert_eq!(warm.plan["setups"][1]["vise"]["jawWidth"], 22.25);
    assert_eq!(bytes(&warm), bytes(&fresh));
}

/// A post writes the planned toolpaths and plans nothing: choosing another
/// one reuses every operation.
#[test]
fn a_post_change_reuses_every_operation() {
    let test = Coupon::new();
    let mut cache = Planner::default();
    let cold = test.plan(&mut cache, &test.job);
    test.assert_calls(&test.ids.each_ref().map(String::as_str));
    let mut iso = cold.job.clone();
    iso.postprocessor = "iso-tcp".into();
    let reposted = test.plan(&mut cache, &iso);
    test.assert_calls(&[]);
    assert_eq!(cold.programs[0].toolpaths, reposted.programs[0].toolpaths);
}

/// The published job names the source of its work offset, "job", where the
/// first plan resolved one, "auto". An indexed operation keys on its own
/// setup at the index too, and that difference alone replans nothing.
#[test]
fn an_indexed_operation_is_reused_once_the_offset_source_is_named() {
    let test = Coupon::new();
    let mut auto_setups = test.job.clone();
    auto_setups.machine = "xyza-table".into();
    for setup in &mut auto_setups.setups {
        setup.work_offset.clear();
    }
    for op in &mut auto_setups.operations {
        if test.ids.contains(&op.id) {
            op.orientation = Some(serde_json::from_value(json!({"kind":"rotary","a":90})).unwrap());
        }
    }
    let mut cache = Planner::default();
    let cold = test.plan(&mut cache, &auto_setups);
    test.assert_calls(&test.ids.each_ref().map(String::as_str));
    assert_eq!(cold.programs[0].rotary_indexes.len(), 3, "each is indexed");
    assert!(
        cold.job
            .setups
            .iter()
            .all(|setup| !setup.work_offset.is_empty())
    );
    let published = test.plan(&mut cache, &cold.job);
    test.assert_calls(&[]);
    assert_eq!(cold.programs[0].toolpaths, published.programs[0].toolpaths);
}

/// Planning stock is cut by geometry alone, so a feed edit leaves every
/// later stock as it was: the edited toolpath is planned again and every
/// commit and later plan is reused, with the result of a plan made cold.
#[test]
fn a_feed_edit_reuses_every_commit_and_every_later_plan() {
    let test = Coupon::new();
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[&test.ids[0], &test.ids[1], &test.ids[2]]);
    cache.operations.commits.misses.clear();
    let mut edited = cold.job.clone();
    operation(&mut edited, &test.ids[0])
        .overrides
        .insert("test_feed".into(), json!(150.0));
    let warm = test.plan_final(&mut cache, &edited);
    test.assert_calls(&[&test.ids[0]]);
    assert!(cache.operations.commits.misses.is_empty());
    let fresh = test.plan_final(&mut uncached(), &edited);
    assert_eq!(bytes(&warm), bytes(&fresh));
    let snapshot = |plan: &Planned| {
        let stock = dexel(plan.committed_stock().unwrap());
        (
            stock.time_s().to_bits(),
            stock.remaining_mm3().to_bits(),
            serde_json::to_vec(&stock.history()).unwrap(),
        )
    };
    assert_eq!(snapshot(&warm), snapshot(&fresh));
    assert_eq!(snapshot(&cold), snapshot(&fresh));
}

impl Coupon {
    /// The coupon with its planner keyed by the settings it read.
    fn recorded(planner: impl NextPlanner + 'static) -> Self {
        let mut test = Self::new();
        test.registry = NextRegistry::default();
        test.registry
            .register_recorded_strategy("facing", planner, "recorded coupon");
        test
    }
}

/// The operations a plan ran the planner for rather than reused.
fn replanned(plan: &Planned) -> Vec<String> {
    plan.operation_outcomes
        .iter()
        .filter(|outcome| {
            outcome
                .planning
                .is_some_and(|planning| planning.source == OperationPlanningSource::Planned)
        })
        .map(|outcome| outcome["id"].as_str().unwrap().to_owned())
        .collect()
}

/// A plan is keyed by the settings its planner read. An edit to another
/// setting, or to the coolant, which is read when a plan is published,
/// reuses every plan. An edit to a setting it read plans that operation
/// again, and undoing the edit reuses the first plan. Every reuse is
/// checked against a fresh plan, and every result has the bytes of a plan
/// made with every store off.
#[test]
fn an_edit_to_a_setting_the_planner_did_not_read_reuses_its_plan() {
    let test = Coupon::recorded(CountingPlanner::default());
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    assert_eq!(replanned(&cold), test.ids);
    let first = test.ids[0].as_str();
    let mut job = cold.job.clone();
    for (key, value, replans) in [
        ("test_unread", Some(json!(1.0)), &[][..]),
        ("coolant", Some(json!("mist")), &[][..]),
        ("test_feed", Some(json!(150.0)), &[first][..]),
        ("test_feed", None, &[][..]),
    ] {
        let overrides = &mut operation(&mut job, first).overrides;
        match value {
            Some(value) => overrides.insert(key.into(), value),
            None => overrides.remove(key),
        };
        cache.verify_read_reuse_for_test(true);
        let warm = test.plan_final(&mut cache, &job);
        cache.verify_read_reuse_for_test(false);
        assert_eq!(replanned(&warm), replans, "{key}");
        let fresh = test.plan_final(&mut uncached(), &job);
        assert!(
            bytes(&warm) == bytes(&fresh),
            "{key}: differs from a fresh plan"
        );
    }
    // The coolant edit reached the program without a plan.
    assert!(bytes(&cold) != bytes(&test.plan_final(&mut cache, &job)));
}

/// A planner that reads a whole setting map is keyed by every setting.
#[test]
fn a_plan_that_read_a_whole_setting_map_is_keyed_by_every_setting() {
    struct WholeMap(CountingPlanner);
    impl NextPlanner for WholeMap {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            let _ = input.operation.overrides().to_value();
            self.0.plan(input, chain)
        }
    }
    let test = Coupon::recorded(WholeMap(CountingPlanner::default()));
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    let mut job = cold.job.clone();
    operation(&mut job, &test.ids[0])
        .overrides
        .insert("test_unread".into(), json!(1.0));
    let warm = test.plan_final(&mut cache, &job);
    assert_eq!(replanned(&warm), [test.ids[0].clone()]);
    assert!(bytes(&warm) == bytes(&test.plan_final(&mut uncached(), &job)));
}

/// The coupon feed, from `test_feed`.
fn test_feed(operation: crate::engine::PlanOperation<'_>) -> Option<f64> {
    Some(
        operation
            .overrides()
            .get("test_feed")
            .and_then(Value::as_f64)
            .unwrap_or(120.0),
    )
}

/// Cuts the coupon line at a stamped feed, and back along it when the feed
/// is over 130 mm/min. With `leak`, it also reports the feed it was given.
struct Stamping {
    leak: bool,
}

impl NextPlanner for Stamping {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let feed = op.stamp(&[MoveKind::Cut], Arc::new(test_feed)).unwrap();
        let retrace = op.ask(Arc::new(|op| test_feed(op).unwrap() > 130.0));
        let bounds = input.stock_bounds;
        let y = bounds.min[1].midpoint(bounds.max[1]);
        let z = input.part.bbox.max[2];
        let (from, to) = (
            Point3::new(bounds.min[0] - 20., y, z),
            Point3::new(bounds.max[0] + 20., y, z),
        );
        let cut = |from, to| Move {
            curve: Curve3::line(from, to).unwrap(),
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(feed),
            tag: Default::default(),
        };
        let mut moves = vec![cut(from, to)];
        if retrace {
            moves.push(cut(to, from));
        }
        let mut planned = PlannedOperation::with_path(
            Toolpath {
                op: OpId(op.id().to_owned()),
                tool: ToolId(input.tool.unwrap()["id"].as_str().unwrap().into()),
                spans: vec![Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves,
                }],
                tolerance: Default::default(),
            },
            0.0,
        )
        .with_spindle_rpm(10_000.0);
        if self.leak {
            planned.execution = Some(crate::engine::OperationExecution {
                readouts: json!({ "feed": feed }),
                notes: Vec::new(),
            });
        }
        Ok(planned)
    }
}

/// A feed the planner only writes out has a typed stamp: an edit to it
/// reuses the plan with the new feed written in, until the question the
/// planner asked of it answers differently. Every reuse is checked against
/// a fresh plan made with the value, and every result against a plan made
/// with every store off.
#[test]
fn a_stamped_feed_is_reused_until_a_question_about_it_changes() {
    let test = Coupon::recorded(Stamping { leak: false });
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    let first = test.ids[0].as_str();
    let mut job = cold.job.clone();
    for (feed, replans) in [
        (125.0, &[][..]),
        // Over 130 mm/min it cuts back along the line.
        (150.0, &[first][..]),
        (140.0, &[][..]),
        // A legitimate feed equal to the old numerical sentinel.
        (1000.0078125, &[][..]),
        // Return to the previous link decision, then cross back again.
        (125.0, &[][..]),
        (150.0, &[][..]),
    ] {
        operation(&mut job, first)
            .overrides
            .insert("test_feed".into(), json!(feed));
        cache.verify_read_reuse_for_test(true);
        let warm = test.plan_final(&mut cache, &job);
        cache.verify_read_reuse_for_test(false);
        assert_eq!(replanned(&warm), replans, "{feed}");
        let fresh = test.plan_final(&mut uncached(), &job);
        assert!(
            bytes(&warm) == bytes(&fresh),
            "{feed}: differs from a fresh plan"
        );
    }
}

/// Cuts the coupon line and two short lines beyond it, a gap of
/// [Linked::GAPS] before each, and crosses each gap the quicker way, as a
/// linker chooses with the rates: along the floor at the cutting feed, or
/// up [Linked::LIFT] at that feed, across at [Linked::RAPID] and down at
/// [Linked::PLUNGE]. A tie stays on the floor. The feeds are stamped and
/// each choice is a question.
struct Linked;

impl Linked {
    const LIFT: f64 = 1.0;
    const RAPID: f64 = 1280.0;
    const PLUNGE: f64 = 256.0;
    /// The floor takes `gap / feed` minutes and the lift
    /// `LIFT / feed + gap / RAPID + LIFT / PLUNGE`, so the floor is no
    /// slower from `(gap - LIFT) / (gap / RAPID + LIFT / PLUNGE)` up: from
    /// 4 / (1/256 + 1/256) = 512 mm/min across the first gap and from
    /// 9 / (1/128 + 1/256) = 768 mm/min across the second. Every term of
    /// the first is a power of two at 512 mm/min, so that tie is exact.
    const GAPS: [f64; 2] = [5.0, 10.0];

    fn stays_down(gap: f64, feed: f64) -> bool {
        gap / feed <= Self::LIFT / feed + gap / Self::RAPID + Self::LIFT / Self::PLUNGE
    }
}

impl NextPlanner for Linked {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        use MoveKind::{Cut, Link, Plunge, Rapid, Retract};
        let op = input.operation;
        let feed = op
            .stamp(&[Cut, Link, Retract], Arc::new(test_feed))
            .unwrap();
        let plunge = op
            .stamp(&[Plunge], Arc::new(|_| Some(Linked::PLUNGE)))
            .unwrap();
        let tool = input.tool.unwrap();
        let bounds = input.stock_bounds;
        let y = bounds.min[1].midpoint(bounds.max[1]);
        let z = input.part.bbox.max[2];
        let at = |x: f64, lift: f64| Point3::new(x, y, z + lift);
        let mut moves = Vec::new();
        let mut line = |from, to, kind, feed| {
            moves.push(Move {
                curve: Curve3::line(from, to).unwrap(),
                kind,
                feed,
                tag: Default::default(),
            })
        };
        let fed = Feed::PerMinute(feed);
        // The gaps lie in air, a cutter's width clear of the stock.
        let mut x = bounds.max[0] + 20.0 + tool["diameter"].as_f64().unwrap();
        line(at(bounds.min[0] - 20.0, 0.0), at(x, 0.0), Cut, fed);
        for gap in Self::GAPS {
            let stays = op.ask(Arc::new(move |op| {
                Self::stays_down(gap, test_feed(op).unwrap())
            }));
            if stays {
                line(at(x, 0.0), at(x + gap, 0.0), Link, fed);
            } else {
                let lift = Self::LIFT;
                line(at(x, 0.0), at(x, lift), Retract, fed);
                line(at(x, lift), at(x + gap, lift), Rapid, Feed::Rapid);
                line(
                    at(x + gap, lift),
                    at(x + gap, 0.0),
                    Plunge,
                    Feed::PerMinute(plunge),
                );
            }
            x += gap;
            line(at(x, 0.0), at(x + 1.0, 0.0), Cut, fed);
            x += 1.0;
        }
        Ok(PlannedOperation::with_path(
            Toolpath {
                op: OpId(op.id().to_owned()),
                tool: ToolId(tool["id"].as_str().unwrap().into()),
                spans: vec![Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves,
                }],
                tolerance: Default::default(),
            },
            0.0,
        )
        .with_spindle_rpm(10_000.0))
    }
}

/// A plan whose links were chosen with the feed stands until a choice comes
/// out differently (#575). [Linked] crosses over at 768 and at 512 mm/min,
/// so a feed edit plans again only when it crosses one of them, from either
/// side, and the tie at 512 mm/min is on the side that stays down.
/// Returning to the feed of an earlier plan plans nothing, the one two
/// plans back included. A feed equal to the plunge rate joins two rates
/// the plans kept apart, so it is planned on its own. The lifts in each
/// published path are those the closed form gives, every reuse is checked
/// against a fresh plan, and every result against a plan made with every
/// store off.
#[test]
fn a_link_chosen_with_the_feed_is_planned_again_only_across_its_crossover() {
    let test = Coupon::recorded(Linked);
    let first = test.ids[0].as_str();
    let mut job = test.job.clone();
    let set = |job: &mut Job, feed: f64| {
        operation(job, first)
            .overrides
            .insert("test_feed".into(), json!(feed));
    };
    set(&mut job, 800.0);
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &job);
    let mut job = cold.job.clone();
    let lifts = |plan: &Planned| {
        plan.programs
            .iter()
            .flat_map(|setup| setup.toolpaths.iter())
            .filter(|path| path.op.0 == first)
            .flat_map(|path| &path.spans)
            .map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves
                    .iter()
                    .filter(|step| step.kind == MoveKind::Plunge)
                    .count(),
                _ => 0,
            })
            .sum::<usize>()
    };
    assert_eq!(lifts(&cold), 0);
    for (feed, lifted, replans) in [
        (900.0, 0, false),
        (769.0, 0, false),
        // Below 768 mm/min the lift across the second gap is quicker.
        (767.0, 1, true),
        (513.0, 1, false),
        (512.0, 1, false),
        // Below 512 mm/min the lift across the first gap is quicker too.
        (511.0, 2, true),
        (400.0, 2, false),
        // Two plans back, then each of the others again.
        (800.0, 0, false),
        (767.0, 1, false),
        (511.0, 2, false),
        // The cutting feed meets the plunge rate.
        (Linked::PLUNGE, 2, true),
        (400.0, 2, false),
        (800.0, 0, false),
    ] {
        set(&mut job, feed);
        cache.verify_read_reuse_for_test(true);
        let warm = test.plan_final(&mut cache, &job);
        cache.verify_read_reuse_for_test(false);
        let expected: &[&str] = if replans { &[first] } else { &[] };
        assert_eq!(replanned(&warm), expected, "{feed}");
        assert_eq!(lifts(&warm), lifted, "{feed}");
        let fresh = test.plan_final(&mut uncached(), &job);
        assert!(
            bytes(&warm) == bytes(&fresh),
            "{feed}: differs from a fresh plan"
        );
    }
}

/// A planner that uses a stamped feed beyond its declared output is
/// keyed by the settings used to compute it.
#[test]
fn a_stamp_used_beyond_writing_it_out_plans_with_the_value() {
    let test = Coupon::recorded(Stamping { leak: true });
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    let first = test.ids[0].as_str();
    let mut job = cold.job.clone();
    operation(&mut job, first)
        .overrides
        .insert("test_feed".into(), json!(125.0));
    let warm = test.plan_final(&mut cache, &job);
    assert_eq!(replanned(&warm), [first]);
    assert!(bytes(&warm) == bytes(&test.plan_final(&mut uncached(), &job)));
}

/// The coupon spindle speed, from `test_rpm`.
fn test_rpm(operation: crate::engine::PlanOperation<'_>) -> Option<f64> {
    Some(
        operation
            .overrides()
            .get("test_rpm")
            .and_then(Value::as_f64)
            .unwrap_or(10_000.0),
    )
}

/// Plans like [`Stamping`] at a stamped spindle speed. `test_gap` adds a
/// cut back that starts a millimetre from where the first ends, and
/// `test_empty` plans no motion at all.
struct Published;

impl NextPlanner for Published {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let op = input.operation;
        let rpm = op.stamp_spindle_speed(Arc::new(test_rpm)).unwrap();
        let flag = |key| op.overrides().get(key) == Some(&json!(true));
        let (gap, empty) = (flag("test_gap"), flag("test_empty"));
        let mut planned = Stamping { leak: false }
            .plan(input, chain)?
            .with_spindle_rpm(rpm);
        let spans = &mut planned.path.as_mut().unwrap().spans;
        if empty {
            spans.clear();
        } else if gap && let Span::ConstantAxis { moves, .. } = &mut spans[0] {
            let mut back = moves[0].clone();
            let (from, to) = (back.curve.start(), back.curve.end());
            back.curve = Curve3::line(to + Point3::Y, from + Point3::Y).unwrap();
            moves.push(back);
        }
        Ok(planned)
    }
}

/// A plan is validated each time it is published, after its stamped feed
/// and spindle speed are written in, whether planned fresh or reused. A
/// feed or speed that is not positive refuses the reused plan without
/// planning it again, any positive one publishes, and one that is not a
/// number stamps the default. A path planned invalid, or with no motion
/// behind its spindle start, is refused on every reuse too. A refused path
/// cuts none of the stock later toolpaths plan on, and undoing the edit
/// reuses the first plan.
#[test]
fn a_final_path_is_validated_each_time_a_plan_is_published() {
    let test = Coupon::recorded(Published);
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut cache = Planner::default();
    // Plan the later toolpaths on the blank a refused first one leaves them.
    let mut job = test.job.clone();
    operation(&mut job, first).enabled = false;
    test.plan_final(&mut cache, &job);
    let cold = test.plan_final(&mut cache, &test.job);
    for (key, value, replans, publishes) in [
        // Written in as the reused plan is published.
        ("test_rpm", json!(0.0), false, false),
        ("test_rpm", json!(-10_000.0), false, false),
        ("test_rpm", json!(1.0), false, true),
        ("test_rpm", json!("fast"), false, true),
        ("test_feed", json!(0.0), false, false),
        ("test_feed", json!(-120.0), false, false),
        ("test_feed", json!(0.001), false, true),
        ("test_feed", json!("fast"), false, true),
        // Planned that way.
        ("test_gap", json!(true), true, false),
        ("test_empty", json!(true), true, false),
    ] {
        let case = format!("{key} {value}");
        let mut job = test.job.clone();
        operation(&mut job, first)
            .overrides
            .insert(key.into(), value.clone());
        let warm = test.plan_final(&mut cache, &job);
        let expected: &[&str] = if replans { &[first] } else { &[] };
        assert_eq!(replanned(&warm), expected, "{case}");
        let again = test.plan_final(&mut cache, &job);
        assert!(replanned(&again).is_empty(), "{case}");
        let fresh = bytes(&test.plan_final(&mut uncached(), &job));
        assert!(bytes(&warm) == fresh, "{case}: differs from a fresh plan");
        assert!(bytes(&again) == fresh, "{case}: a reuse differs");
        let (status, kept) = if publishes {
            ("planned", &[first, second, third][..])
        } else {
            ("refused", &[second, third][..])
        };
        let outcome = warm
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == first)
            .unwrap();
        assert_eq!(outcome["status"], status, "{case}: {:?}", outcome["reason"]);
        test.assert_paths(&warm, kept);
        let stock = dexel(warm.committed_stock().unwrap());
        let cuts: Vec<_> = stock
            .history()
            .iter()
            .map(|cut| cut.op.0.as_str())
            .collect();
        assert_eq!(cuts, kept, "{case}");
        if publishes {
            let stamped = |name, default| {
                if key == name {
                    value.as_f64().unwrap_or(default)
                } else {
                    default
                }
            };
            let path = warm.programs[0]
                .toolpaths
                .iter()
                .find(|path| path.op.0 == first)
                .unwrap();
            assert!(matches!(
                path.spans[0],
                Span::Event(MachineEvent::Spindle { rpm, .. }) if rpm == stamped("test_rpm", 10_000.0)
            ));
            let feed = Feed::PerMinute(stamped("test_feed", 120.0));
            let cuts = path.spans.iter().filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            });
            assert!(cuts.flatten().all(|cut| cut.feed == feed), "{case}");
        }
    }
    let restored = test.plan_final(&mut cache, &test.job);
    assert!(replanned(&restored).is_empty());
    assert!(bytes(&restored) == bytes(&cold));
}

/// Paths kept as a workspace keeps them: written out and read back.
#[derive(Default)]
struct StoredPaths {
    entries: Mutex<HashMap<Key, Value>>,
    writes: Mutex<Vec<String>>,
}

impl OperationPathStore for StoredPaths {
    fn load(&self, key: Key) -> Option<PlannedOperation> {
        serde_json::from_value(self.entries.lock().unwrap().get(&key)?.clone()).ok()
    }

    fn store(&self, key: Key, operation: &PlannedOperation) {
        let op = &operation.path.as_ref().unwrap().op.0;
        self.writes.lock().unwrap().push(op.clone());
        let value = serde_json::to_value(operation).unwrap();
        self.entries.lock().unwrap().insert(key, value);
    }
}

impl StoredPaths {
    /// Rewrite the one stored path of operation `op`.
    fn edit(&self, op: &str, edit: impl Fn(&mut PlannedOperation)) {
        let mut edited = 0;
        for value in self.entries.lock().unwrap().values_mut() {
            let mut planned: PlannedOperation = serde_json::from_value(value.clone()).unwrap();
            if planned.path.as_ref().unwrap().op.0 == op {
                edit(&mut planned);
                *value = serde_json::to_value(&planned).unwrap();
                edited += 1;
            }
        }
        assert_eq!(edited, 1, "{op}");
    }
}

/// Every cutting feed of a planned path, whatever its span.
fn cut_feeds(planned: &mut PlannedOperation) -> Vec<&mut Feed> {
    let mut feeds = Vec::new();
    for span in &mut planned.path.as_mut().unwrap().spans {
        match span {
            Span::ConstantAxis { moves, .. } => feeds.extend(
                moves
                    .iter_mut()
                    .filter(|m| m.kind.is_cutting())
                    .map(|m| &mut m.feed),
            ),
            Span::Spline { kind, feed, .. } if kind.is_cutting() => feeds.push(feed),
            Span::Simultaneous { samples, .. } => feeds.extend(
                samples
                    .iter_mut()
                    .filter(|s| s.kind.is_cutting())
                    .map(|s| &mut s.feed),
            ),
            _ => {}
        }
    }
    feeds
}

/// A stored path is used only if it would publish, as a fresh plan must.
/// One that cuts with no spindle speed, at a speed or feed that is not
/// positive, or names a collision on a span it lacks, is planned again
/// and stored over, giving the plan a cold start gave. A stored path that
/// never cuts needs no speed and is used as stored, with no start.
#[test]
fn a_stored_path_that_would_not_publish_is_planned_again() {
    let test = Coupon::new();
    // The coupon's facing alone, planned by the production registry: a
    // cutting operation whose path is stored, and the last cut, so a stored
    // path that cuts nothing leaves no later operation on other stock.
    let op = test.ids[0].clone();
    let mut job = test.job.clone();
    for operation in &mut job.operations {
        operation.enabled = operation.id == op;
    }
    let job = Planner::default()
        .with_suggested_setups(&test.part, job)
        .unwrap();
    let store = Arc::new(StoredPaths::default());
    // A new planner each time, as after a restart: only the store remains.
    let restart = || {
        let plan = Planner::with_operation_paths(store.clone())
            .plan_preview_with_registry(&test.part, job.clone(), NextRegistry::production())
            .unwrap();
        (plan, std::mem::take(&mut *store.writes.lock().unwrap()))
    };
    let (cold, writes) = restart();
    assert_eq!(replanned(&cold), [op.clone()]);
    assert_eq!(writes, [op.clone()]);
    test.assert_paths(&cold, &[op.as_str()]);
    let stored = store.entries.lock().unwrap().clone();
    assert_eq!(stored.len(), 1);
    let (warm, writes) = restart();
    assert!(replanned(&warm).is_empty() && writes.is_empty());
    assert!(bytes(&warm) == bytes(&cold));
    assert!(*store.entries.lock().unwrap() == stored);

    let cases: [(&str, fn(&mut PlannedOperation)); 10] = [
        ("missing objective", |planned| planned.intent = None),
        ("another setup", |planned| {
            Arc::make_mut(planned.intent.as_mut().unwrap())
                .setup
                .push_str("-other");
        }),
        ("another cutter", |planned| {
            Arc::make_mut(planned.intent.as_mut().unwrap())
                .tool
                .push_str("-other");
        }),
        ("another operation", |planned| {
            Arc::make_mut(planned.intent.as_mut().unwrap())
                .operation
                .push_str("-other");
        }),
        ("no spindle speed", |planned| planned.spindle_rpm = None),
        ("a spindle speed of zero", |planned| {
            planned.spindle_rpm = Some(0.0)
        }),
        ("a negative feed", |planned| {
            let feeds = cut_feeds(planned);
            assert!(!feeds.is_empty(), "the stored path has no cutting feed");
            for feed in feeds {
                *feed = Feed::PerMinute(-1.0);
            }
        }),
        ("a hold with no collision", |planned| {
            planned.collisions_kept = true
        }),
        ("a rapid through the original blank", |planned| {
            planned.path.as_mut().unwrap().spans = vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(Point3::new(-20., 12., 24.), Point3::new(50., 12., 24.))
                        .unwrap(),
                    kind: MoveKind::Rapid,
                    feed: Feed::Rapid,
                    tag: Default::default(),
                }],
            }];
        }),
        ("a collision past the last span", |planned| {
            let span = planned.path.as_ref().unwrap().spans.len();
            use chipwise_camcore::pipeline::PathCollision;
            let cause = PathCollision::stock_contact(chipwise_stockview::Component::Holder);
            planned.collisions.push(PathCollision::new(
                span,
                0,
                0.0,
                Point3::ZERO,
                "stored",
                cause,
            ));
        }),
    ];
    for (case, edit) in cases {
        *store.entries.lock().unwrap() = stored.clone();
        store.edit(&op, edit);
        assert!(
            *store.entries.lock().unwrap() != stored,
            "{case}: edited nothing"
        );
        let (repaired, writes) = restart();
        assert_eq!(replanned(&repaired), [op.clone()], "{case}");
        assert_eq!(writes, [op.clone()], "{case}");
        assert!(
            bytes(&repaired) == bytes(&cold),
            "{case}: differs from cold"
        );
        assert!(
            *store.entries.lock().unwrap() == stored,
            "{case}: not repaired"
        );
    }

    // A stored path keeps the cuts its linker left out, unplaced as well as
    // placed, through the store's own words; its comments say nothing.
    let comment = Span::Event(MachineEvent::Comment(
        "Cut left out at 1 2 3: No admissible entry reaches this piece.".into(),
    ));
    let why = "No admissible entry reaches this piece.";
    let omitted = vec![
        crate::problems::tests::no_entry(Some([0.0; 3]), None, Some(2.5), why),
        crate::problems::tests::no_entry(None, None, None, why),
    ];
    *store.entries.lock().unwrap() = stored.clone();
    store.edit(&op, |planned| {
        planned.spindle_rpm = None;
        planned.path.as_mut().unwrap().spans = vec![Span::Event(MachineEvent::Comment(
            "Cut left out at 1 2 3: No admissible entry reaches this piece.".into(),
        ))];
        planned.omitted = vec![
            crate::problems::tests::no_entry(Some([0.0; 3]), None, Some(2.5), why),
            crate::problems::tests::no_entry(None, None, None, why),
        ];
    });
    let (reused, writes) = restart();
    assert!(replanned(&reused).is_empty() && writes.is_empty());
    test.assert_paths(&reused, &[op.as_str()]);
    let program = &reused.programs[0];
    assert_eq!(program.toolpaths[0].spans, [comment]);
    assert_eq!(program.omitted[&op], omitted);
    let outcome = reused
        .operation_outcomes
        .iter()
        .find(|row| row["id"] == op)
        .unwrap();
    assert_eq!(outcome["cutOmissions"]["count"], 2);
    assert_eq!(outcome["cutOmissions"]["firstReason"], why);
    let rows = program.skipped_cuts(None);
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_eq!(rows[0]["xyzPart"], serde_json::json!([0.0, 0.0, 0.0]));
    assert!(rows[1].get("xyzPart").is_none(), "{}", rows[1]);
}

/// The last path each operation was shown with while it was planned.
fn shown(planner: &mut Planner) -> Arc<Mutex<HashMap<String, Option<Toolpath>>>> {
    let shown = Arc::new(Mutex::new(HashMap::new()));
    planner.set_built(Some(Box::new({
        let shown = shown.clone();
        move |built| {
            let path = built.path.map(|path| Toolpath::clone(path));
            shown
                .lock()
                .unwrap()
                .insert(built.operation.to_owned(), path);
        }
    })));
    shown
}

/// Each published path's coolant events, by operation, after checking it
/// is the path shown while it was planned.
fn posted_coolant(
    plan: &Planned,
    shown: &Mutex<HashMap<String, Option<Toolpath>>>,
) -> HashMap<String, Vec<CoolantMode>> {
    let shown = std::mem::take(&mut *shown.lock().unwrap());
    plan.programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .map(|path| {
            let id = &path.op.0;
            assert_eq!(shown[id].as_ref(), Some(path), "{id}: shown differs");
            let events = path.spans.iter().filter_map(|span| match span {
                Span::Event(MachineEvent::Coolant(mode)) => Some(*mode),
                _ => None,
            });
            (id.clone(), events.collect())
        })
        .collect()
}

/// Each `unsupported_coolant` warning's text, by operation, after checking
/// there is one an operation at most, naming its setup, that none holds the
/// post, and that its typed cause names the same toolpath and gives its line.
fn coolant_warnings(plan: &Planned) -> HashMap<String, String> {
    let mut warnings = HashMap::new();
    for blocker in plan.readiness["blockers"].as_array().unwrap() {
        if blocker["kind"] != "unsupported_coolant" {
            continue;
        }
        assert_eq!(blocker["severity"], "warning");
        let op = blocker["target"]["op"].as_str().unwrap();
        let setup = &plan
            .job
            .operations
            .iter()
            .find(|o| o.id == op)
            .unwrap()
            .setup;
        assert_eq!(blocker["target"]["setup"], **setup, "{op}");
        let text = blocker["text"].as_str().unwrap().to_owned();
        assert!(!plan.export.blocking_reasons.contains(&text), "{text}");
        let cause: crate::CoolantCause =
            serde_json::from_value(blocker["coolantCause"].clone()).unwrap();
        assert_eq!(cause.operation.as_deref(), Some(op), "{text}");
        assert_eq!(cause.setup.as_deref(), Some(setup.as_str()), "{text}");
        assert_eq!(cause.actual, CoolantMode::Off, "{text}");
        assert_ne!(cause.request, crate::CoolantRequest::Automatic, "{text}");
        assert_eq!(text, posted_off(&cause.reason()));
        assert!(
            warnings.insert(op.to_owned(), text).is_none(),
            "{op}: twice"
        );
    }
    warnings
}

fn posted_off(reason: &str) -> String {
    format!("{reason}, so it is posted with the coolant off.")
}

/// Plans as [`CountingPlanner`], ending its path with the coolant event
/// `test_coolant` names. `test_dry` plans a path that never cuts and so
/// has no start.
struct Coolants(CountingPlanner);

impl NextPlanner for Coolants {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let overrides = input.operation.overrides();
        let event = overrides
            .get("test_coolant")
            .map(|mode| serde_json::from_value(mode.clone()).unwrap());
        let dry = overrides.get("test_dry") == Some(&json!(true));
        let mut planned = self.0.plan(input, chain)?;
        let spans = &mut planned.path.as_mut().unwrap().spans;
        if dry {
            *spans = vec![Span::Event(MachineEvent::Comment("dry".into()))];
            planned.spindle_rpm = None;
        }
        spans.extend(event.map(|mode| Span::Event(MachineEvent::Coolant(mode))));
        Ok(planned)
    }
}

/// A coolant the machine or the post cannot give is posted off as a plan
/// is published, its start's and its path's own alike, so the path shown
/// while planning is the path posted. Which coolant the post can give is
/// read after reuse: another post, or its M7 given to air in place of
/// mist, plans nothing, and every result has the bytes of a plan made with
/// every store off. Each toolpath posted with a coolant off is one
/// warning, naming its setting when that is what the post cannot give, or
/// else the first its path asked for.
#[test]
fn an_unavailable_coolant_is_posted_off_as_it_is_shown_and_keys_no_plan() {
    let mut test = Coupon::new();
    test.registry = NextRegistry::default();
    test.registry
        .register_operation_strategy("facing", Coolants(test.planner.clone()), "coolants");
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut job = test.job.clone();
    job.coolant = crate::Coolant::Air;
    // The first follows the job; the second asks for flood and ends with
    // a coolant no post gives; the third asks for mist and ends with air.
    for (id, overrides) in [
        (
            second,
            json!({"coolant":"flood","test_coolant":"through_tool"}),
        ),
        (third, json!({"coolant":"mist","test_coolant":"air"})),
    ] {
        let overrides = overrides.as_object().unwrap().clone();
        operation(&mut job, id).overrides.extend(overrides);
    }
    let mut cache = Planner::default();
    let warm_shown = shown(&mut cache);
    let cold = test.plan(&mut cache, &job);
    test.assert_calls(&[first, second, third]);
    let job = cold.job.clone();
    let through_tool = |post: &str| {
        format!(
            "Neither the generic-mill machine profile nor the {post} post declares through-tool coolant"
        )
    };
    let air = |post: &str| format!("The {post} post does not declare air blast");
    use CoolantMode::{Air, Flood, Mist, Off};
    for (post, air_via_m7, coolant, warnings) in [
        (
            "linuxcnc",
            false,
            [vec![Off], vec![Flood, Off], vec![Mist, Off]],
            [air("LinuxCNC"), through_tool("LinuxCNC"), air("LinuxCNC")],
        ),
        // The setting is named before what the path asked for.
        (
            "linuxcnc",
            true,
            [vec![Air], vec![Flood, Off], vec![Off, Air]],
            [
                String::new(),
                through_tool("LinuxCNC"),
                "The LinuxCNC post does not declare mist".into(),
            ],
        ),
        (
            "iso-tcp",
            false,
            [vec![Off], vec![Flood, Off], vec![Mist, Off]],
            [
                air("Generic ISO"),
                through_tool("Generic ISO"),
                air("Generic ISO"),
            ],
        ),
        (
            "linuxcnc",
            false,
            [vec![Off], vec![Flood, Off], vec![Mist, Off]],
            [air("LinuxCNC"), through_tool("LinuxCNC"), air("LinuxCNC")],
        ),
    ] {
        let case = format!("{post} air via M7 {air_via_m7}");
        let mut job = job.clone();
        job.postprocessor = post.into();
        job.post_options.air_via_m7 = air_via_m7;
        let warm = test.plan(&mut cache, &job);
        test.assert_calls(&[]);
        let mut fresh = uncached();
        let fresh_shown = shown(&mut fresh);
        let fresh = test.plan(&mut fresh, &job);
        test.assert_calls(&[first, second, third]);
        assert!(bytes(&warm) == bytes(&fresh), "{case}: differs from fresh");
        let posted = posted_coolant(&warm, &warm_shown);
        assert_eq!(posted, posted_coolant(&fresh, &fresh_shown), "{case}");
        let found = coolant_warnings(&warm);
        for ((id, coolant), reason) in test.ids.iter().zip(coolant).zip(warnings) {
            assert_eq!(posted[id], coolant, "{case}: {id}");
            let expected = (!reason.is_empty()).then(|| posted_off(&reason));
            assert_eq!(found.get(id), expected.as_ref(), "{case}: {id}");
        }
    }

    // A path with no start still warns for its setting; a refused plan
    // posts nothing and does not warn.
    let mut edited = job.clone();
    operation(&mut edited, first)
        .overrides
        .insert("test_dry".into(), json!(true));
    operation(&mut edited, second)
        .overrides
        .insert("test_unknown_tool".into(), json!(true));
    let plan = test.plan(&mut cache, &edited);
    let posted = posted_coolant(&plan, &warm_shown);
    assert!(posted[first].is_empty());
    assert!(!posted.contains_key(second));
    let warnings = coolant_warnings(&plan);
    assert_eq!(warnings.get(first), Some(&posted_off(&air("LinuxCNC"))));
    assert!(!warnings.contains_key(second));
    assert_eq!(warnings.get(third), Some(&posted_off(&air("LinuxCNC"))));

    // A path published with a coolant posted off and then dropped because
    // its stock failed to sweep posts nothing and does not warn. At the
    // job's own tolerance each one warns.
    let control = test.plan_final(&mut cache, &job);
    test.assert_paths(&control, &[first, second, third]);
    assert_eq!(coolant_warnings(&control).len(), 3);
    let mut swept = job.clone();
    swept.finish_tolerance_mm = 0.001;
    let dropped = test.plan_final(&mut cache, &swept);
    test.assert_paths(&dropped, &[]);
    for id in &test.ids {
        let outcome = dropped
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == **id)
            .unwrap();
        assert_eq!(outcome["status"], "refused", "{id}");
        assert_eq!(outcome["diagnostic"]["code"], "stock_too_large", "{id}");
    }
    assert!(coolant_warnings(&dropped).is_empty());
}

/// Automatic coolant's reason names what cannot give the recommended
/// coolant, the post included. For a planner keyed by the settings it read,
/// another post that leaves the coolant as it was plans nothing again, and
/// each operation's setting shows that post's reason as a plan made with
/// every store off does. A post that gives the recommended coolant changes
/// it, and plans every operation again.
#[test]
fn a_post_that_changes_only_the_automatic_coolant_reason_plans_nothing() {
    let test = Coupon::recorded(CountingPlanner::default());
    let ids = test.ids.each_ref().map(String::as_str);
    let mut job = test.job.clone();
    job.material = "acetal".into();
    job.coolant = crate::Coolant::Auto;
    let mut cache = Planner::default();
    assert_eq!(replanned(&test.plan_final(&mut cache, &job)), ids);
    let recommends = "The acetal material profile recommends air blast.";
    let off = |post: &str| {
        format!(
            "{recommends} The {post} post does not declare air blast. Automatic coolant uses off."
        )
    };
    for (post, air_via_m7, value, reason, replans) in [
        ("iso-tcp", false, "off", off("Generic ISO"), false),
        ("linuxcnc", false, "off", off("LinuxCNC"), false),
        ("linuxcnc", true, "air", recommends.into(), true),
        ("linuxcnc", false, "off", off("LinuxCNC"), false),
    ] {
        let case = format!("{post} air via M7 {air_via_m7}");
        let mut job = job.clone();
        job.postprocessor = post.into();
        job.post_options.air_via_m7 = air_via_m7;
        cache.verify_read_reuse_for_test(true);
        let warm = test.plan_final(&mut cache, &job);
        cache.verify_read_reuse_for_test(false);
        let expected = if replans { &ids[..] } else { &[] };
        assert_eq!(replanned(&warm), expected, "{case}");
        let fresh = test.plan_final(&mut uncached(), &job);
        assert_eq!(replanned(&fresh), ids, "{case}");
        assert!(bytes(&warm) == bytes(&fresh), "{case}: differs from fresh");
        for id in ids {
            let setting = &warm
                .job
                .operations
                .iter()
                .find(|op| op.id == id)
                .unwrap()
                .params["coolant"];
            assert_eq!(setting["value"], value, "{case}: {id}");
            assert_eq!(setting["source"], "auto", "{case}: {id}");
            assert_eq!(setting["reason"], reason, "{case}: {id}");
        }
    }
}

/// A draft is stored and kept without its start, so a stored draft is
/// published with the coolant the machine and the post can give when it
/// is read: posted off and warned of where they cannot, and as asked once
/// they can, with no plan made again. A machine is a cutting input and
/// plans again; going back to the first one plans nothing. Each result is
/// the same restored from disk, reused in memory and made with every
/// store off.
#[test]
fn a_stored_draft_is_published_with_the_coolant_available_when_it_is_read() {
    let test = Coupon::new();
    let op = test.ids[0].clone();
    let mut job = test.job.clone();
    for operation in &mut job.operations {
        operation.enabled = operation.id == op;
    }
    let job = Planner::default()
        .with_suggested_setups(&test.part, job)
        .unwrap();
    let store = Arc::new(StoredPaths::default());
    let plan = |planner: &mut Planner, job: &Job| {
        let shown = shown(planner);
        let plan = planner
            .plan_preview_with_registry(&test.part, job.clone(), NextRegistry::production())
            .unwrap();
        let posted = posted_coolant(&plan, &shown);
        (plan, posted)
    };
    let mut warm = Planner::default();
    let linuxcnc = "The LinuxCNC post does not declare air blast";
    use CoolantMode::{Air, Flood, Off};
    for (machine, coolant, post, air_via_m7, posted, reason, replans) in [
        (
            "generic-mill",
            "air",
            "linuxcnc",
            false,
            Off,
            Some(linuxcnc),
            true,
        ),
        ("generic-mill", "air", "linuxcnc", true, Air, None, false),
        (
            "generic-mill",
            "air",
            "iso-tcp",
            false,
            Off,
            Some("The Generic ISO post does not declare air blast"),
            false,
        ),
        (
            "generic-mill",
            "air",
            "linuxcnc",
            false,
            Off,
            Some(linuxcnc),
            false,
        ),
        (
            "compact-er11-router",
            "air",
            "linuxcnc",
            true,
            Air,
            None,
            true,
        ),
        (
            "compact-er11-router",
            "air",
            "linuxcnc",
            false,
            Off,
            Some(linuxcnc),
            false,
        ),
        (
            "compact-er11-router",
            "flood",
            "linuxcnc",
            false,
            Off,
            Some("The compact-er11-router machine profile does not declare flood"),
            true,
        ),
        (
            "generic-mill",
            "flood",
            "linuxcnc",
            false,
            Flood,
            None,
            true,
        ),
        ("generic-mill", "air", "linuxcnc", true, Air, None, false),
    ] {
        let case = format!("{machine} {coolant} {post} air via M7 {air_via_m7}");
        let mut job = job.clone();
        job.machine = machine.into();
        job.coolant = serde_json::from_value(json!(coolant)).unwrap();
        job.postprocessor = post.into();
        job.post_options.air_via_m7 = air_via_m7;
        // A new planner, as after a restart: only the store remains.
        let (restored, restored_posted) =
            plan(&mut Planner::with_operation_paths(store.clone()), &job);
        let writes = std::mem::take(&mut *store.writes.lock().unwrap());
        let expected: &[&str] = if replans { &[op.as_str()] } else { &[] };
        assert_eq!(replanned(&restored), expected, "{case}");
        assert_eq!(writes, expected, "{case}");
        let (reused, reused_posted) = plan(&mut warm, &job);
        assert_eq!(replanned(&reused), expected, "{case}");
        let (fresh, fresh_posted) = plan(&mut uncached(), &job);
        assert!(
            bytes(&restored) == bytes(&fresh),
            "{case}: restored differs"
        );
        assert!(bytes(&reused) == bytes(&fresh), "{case}: reused differs");
        assert_eq!(restored_posted, fresh_posted, "{case}");
        assert_eq!(reused_posted, fresh_posted, "{case}");
        assert_eq!(fresh_posted[&op], [posted], "{case}");
        let warnings = coolant_warnings(&restored);
        assert_eq!(warnings, coolant_warnings(&fresh), "{case}");
        assert_eq!(warnings.get(&op), reason.map(posted_off).as_ref(), "{case}");
    }
}

/// A planner reaches the job's operations, and so its own settings, only
/// through the whole job, which keys its plan by every setting.
#[test]
fn a_plan_that_read_the_whole_job_is_keyed_by_every_setting() {
    struct Around(CountingPlanner);
    impl NextPlanner for Around {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            let id = input.operation.id();
            let hidden = input
                .job()
                .raw()
                .operations
                .iter()
                .find(|operation| operation.id == id)
                .and_then(|operation| operation.overrides.get("test_hidden")?.as_f64());
            let mut planned = self.0.plan(input, chain)?;
            planned.allowance = hidden.unwrap_or(0.0);
            Ok(planned)
        }
    }
    let test = Coupon::recorded(Around(CountingPlanner::default()));
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    let mut job = cold.job.clone();
    operation(&mut job, &test.ids[0])
        .overrides
        .insert("test_hidden".into(), json!(1.0));
    cache.verify_read_reuse_for_test(true);
    let warm = test.plan_final(&mut cache, &job);
    cache.verify_read_reuse_for_test(false);
    assert_eq!(replanned(&warm), [test.ids[0].clone()]);
    assert!(bytes(&warm) == bytes(&test.plan_final(&mut uncached(), &job)));
}

#[test]
fn a_general_provider_keys_sibling_metadata_even_in_a_builtin_registry() {
    struct Sibling(CountingPlanner);
    impl NextPlanner for Sibling {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            let marker = input
                .job
                .operations
                .iter()
                .any(|op| op.name == "edited sibling");
            let mut planned = self.0.plan(input, chain)?;
            planned.allowance = if marker { 2.0 } else { 1.0 };
            Ok(planned)
        }
    }
    let mut test = Coupon::new();
    test.registry = NextRegistry::with_builtin_strategies();
    test.registry
        .register_cacheable("facing", Sibling(test.planner.clone()), "sibling coupon");
    let mut job = test.job.clone();
    job.operations
        .iter_mut()
        .for_each(|op| op.enabled = test.ids.contains(&op.id));
    let mut cache = Planner::default();
    let old = test.plan(&mut cache, &job);
    operation(&mut job, &test.ids[2]).name = "edited sibling".into();
    let warm = test.plan(&mut cache, &job);
    let fresh = test.plan(&mut uncached(), &job);
    assert_ne!(
        old.programs[0].allowances[&test.ids[0]],
        fresh.programs[0].allowances[&test.ids[0]]
    );
    assert_eq!(bytes(&warm), bytes(&fresh));
}

#[test]
fn changing_contact_backend_rechecks_the_operation() {
    use chipwise_contact::ContactBackend;
    struct UsesBackend(CountingPlanner);
    impl NextPlanner for UsesBackend {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            let scalar = input.contact_backend == ContactBackend::Scalar;
            let mut planned = self.0.plan(input, chain)?;
            planned.allowance = if scalar { 1.0 } else { 2.0 };
            Ok(planned)
        }
    }
    let mut test = Coupon::new();
    test.registry.register_cacheable(
        "facing",
        UsesBackend(test.planner.clone()),
        "backend coupon",
    );
    let mut cache = Planner::default().with_contact_backend(ContactBackend::Scalar);
    let scalar = test.plan(&mut cache, &test.job);
    cache = cache.with_contact_backend(ContactBackend::Simd);
    let simd = test.plan(&mut cache, &test.job);
    assert_ne!(scalar.programs[0].allowances, simd.programs[0].allowances);
    let fresh = test.plan(
        &mut uncached().with_contact_backend(ContactBackend::Simd),
        &test.job,
    );
    assert_eq!(bytes(&simd), bytes(&fresh));
}

/// A plan that read the record of the commit before it is reused only on
/// the same commit history, even with opaque reads and equal material.
#[test]
fn a_plan_that_read_the_last_commit_is_reused_only_on_the_same_history() {
    struct Clock(CountingPlanner);
    impl NextPlanner for Clock {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            input.chain.reads.opaque();
            let time = input
                .chain
                .stock
                .and_then(|stock| stock.last_commit())
                .map_or(0.0, |record| record.time_s[1]);
            let mut planned = self.0.plan(input, chain)?;
            planned.allowance = time;
            Ok(planned)
        }
    }
    let mut test = Coupon::new();
    test.registry = NextRegistry::with_builtin_strategies();
    test.registry.register_operation_strategy(
        "facing",
        Clock(test.planner.clone()),
        "opaque clock",
    );
    let mut job = test.job.clone();
    job.operations
        .iter_mut()
        .for_each(|op| op.enabled = test.ids.contains(&op.id));
    let mut cache = Planner::default();
    let old = test.plan(&mut cache, &job);
    test.planner.0.lock().unwrap().clear();
    operation(&mut job, &test.ids[0])
        .overrides
        .insert("test_retract".into(), json!(30.0));
    let warm = test.plan(&mut cache, &job);
    test.assert_calls(&[&test.ids[0], &test.ids[1], &test.ids[2]]);
    let fresh = test.plan(&mut uncached(), &job);
    assert_ne!(
        old.programs[0].allowances[&test.ids[1]],
        fresh.programs[0].allowances[&test.ids[1]]
    );
    assert_eq!(bytes(&warm), bytes(&fresh));
}

/// A longer path that cuts the same material leaves later plans that read
/// only material as they were. Their commits run again on the new history.
#[test]
fn an_edit_that_leaves_the_same_material_reuses_later_plans() {
    let test = Coupon::new();
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[&test.ids[0], &test.ids[1], &test.ids[2]]);
    cache.operations.commits.misses.clear();
    let mut edited = cold.job.clone();
    operation(&mut edited, &test.ids[0])
        .overrides
        .insert("test_retract".into(), json!(30.0));
    let warm = test.plan_final(&mut cache, &edited);
    test.assert_calls(&[&test.ids[0]]);
    assert_eq!(cache.operations.commits.misses, test.ids);
    assert_eq!(
        bytes(&warm),
        bytes(&test.plan_final(&mut uncached(), &edited))
    );
}

/// A plan that read the cutting history is planned again when an edit
/// before it cuts the same material twice.
#[test]
fn a_plan_that_read_the_cutting_history_is_reused_only_on_the_same_cuts() {
    struct Cutting(CountingPlanner);
    impl NextPlanner for Cutting {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            let bounds = input.stock_bounds;
            let covered = input.chain.stock.is_some_and(|stock| {
                stock
                    .probe(
                        &chipwise_stockview::Region::CutHistoryBox(Aabb3 {
                            min: Point3::from_array(bounds.min),
                            max: Point3::from_array(bounds.max),
                        }),
                        0.0,
                    )
                    .is_clear()
            });
            let mut planned = self.0.plan(input, chain)?;
            planned.allowance = if covered { 1.0 } else { 0.0 };
            Ok(planned)
        }
    }
    let mut test = Coupon::new();
    test.registry.register_operation_strategy(
        "facing",
        Cutting(test.planner.clone()),
        "cutting history",
    );
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[&test.ids[0], &test.ids[1], &test.ids[2]]);
    let mut edited = cold.job.clone();
    operation(&mut edited, &test.ids[0])
        .overrides
        .insert("test_retrace".into(), json!(true));
    let warm = test.plan_final(&mut cache, &edited);
    test.assert_calls(&[&test.ids[0], &test.ids[1], &test.ids[2]]);
    assert_eq!(
        bytes(&warm),
        bytes(&test.plan_final(&mut uncached(), &edited))
    );
}

#[test]
fn an_untracked_provider_observes_external_changes_on_a_warm_plan() {
    use std::sync::atomic::{AtomicU64, Ordering};
    struct External(Arc<AtomicU64>, CountingPlanner);
    impl NextPlanner for External {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            let mut planned = self.1.plan(input, chain)?;
            planned.allowance = self.0.load(Ordering::Relaxed) as f64;
            Ok(planned)
        }
    }
    let mut test = Coupon::new();
    let setting = Arc::new(AtomicU64::new(1));
    test.registry
        .register("facing", External(setting.clone(), test.planner.clone()));
    let mut cache = Planner::default();
    let old = test.plan(&mut cache, &test.job);
    setting.store(2, Ordering::Relaxed);
    let warm = test.plan(&mut cache, &test.job);
    let fresh = test.plan(&mut uncached(), &test.job);
    assert_ne!(old.programs[0].allowances, fresh.programs[0].allowances);
    assert_eq!(bytes(&warm), bytes(&fresh));
}

#[test]
fn operation_edits_reuse_the_prefix_and_stop_when_path_bytes_match() {
    let test = Coupon::new();
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut cache = Planner::default();
    let mut auto_setups = test.job.clone();
    auto_setups.setups.clear();
    let cold = test.plan(&mut cache, &auto_setups);
    test.assert_calls(&[first, second, third]);
    test.assert_paths(&cold, &[first, second, third]);
    assert_eq!(bytes(&cold), bytes(&test.plan(&mut cache, &auto_setups)));
    test.assert_calls(&[]);

    let mut edited = cold.job.clone();
    operation(&mut edited, second)
        .overrides
        .insert("test_feed".into(), json!(150.0));
    let changed = test.plan(&mut cache, &edited);
    test.assert_calls(&[second]);
    assert_ne!(
        cold.programs[0].toolpaths[1],
        changed.programs[0].toolpaths[1]
    );

    operation(&mut edited, second)
        .overrides
        .insert("test_unused".into(), json!(true));
    let unchanged = test.plan(&mut cache, &edited);
    test.assert_calls(&[second]);
    assert_eq!(
        changed.programs[0].toolpaths,
        unchanged.programs[0].toolpaths
    );

    operation(&mut edited, second).enabled = false;
    test.assert_paths(&test.plan(&mut cache, &edited), &[first, third]);
    test.assert_calls(&[third]);
    operation(&mut edited, second).enabled = true;
    assert_eq!(bytes(&unchanged), bytes(&test.plan(&mut cache, &edited)));
    test.assert_calls(&[]);

    let setup = &edited
        .operations
        .iter()
        .find(|op| op.id == first)
        .unwrap()
        .setup
        .clone();
    let mut order = vec![first.into(), third.into(), second.into()];
    order.extend(
        edited
            .operations
            .iter()
            .filter(|op| op.setup == *setup && op.kind != OpKind::Facing)
            .map(|op| op.id.clone()),
    );
    edited.reorder_operations(setup, &order).unwrap();
    let reordered = test.plan(&mut cache, &edited);
    test.assert_paths(&reordered, &[first, third, second]);
    test.assert_calls(&[second]);
    assert_eq!(
        bytes(&reordered),
        bytes(&test.plan(&mut Planner::default(), &edited))
    );
    test.assert_calls(&[first, third, second]);
}

/// Plans like [`CountingPlanner`], except that an arc lead-in is refused
/// the way the linker refuses one under wear compensation, and so is every
/// lead-in of an operation marked `test_no_lead_fits`.
struct WearLead(CountingPlanner);

impl NextPlanner for WearLead {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, Stage};
        let op = input.operation;
        if op.overrides().get("lead_in_line_mm").is_none()
            || op.overrides().get("test_no_lead_fits") == Some(&json!(true))
        {
            let mut source = PlanError::new(
                &OpId(op.id().to_owned()),
                Stage::Linking,
                None,
                PlanErrorKind::NoAdmissibleEntry,
                "Compensation start rejected.",
            );
            use chipwise_camcore::pipeline::LinkRefusal;
            match op.overrides().get("test_refusal").and_then(Value::as_str) {
                Some("exit") => {
                    source.kind = PlanErrorKind::CollisionUnresolved;
                    source.link_refusal = Some(LinkRefusal::WearLeadOut);
                    source.message = "Wear compensation needs a checked linear lead-in".into();
                }
                Some("generic") => {
                    source.message = "Wear compensation needs a checked linear lead-in".into();
                }
                _ => source.link_refusal = Some(LinkRefusal::WearLeadIn),
            }
            return Err(NextPlanError::Pipeline {
                linear_lead_proven: false,
                source: Box::new(source),
                stage: "Plan".into(),
                message: String::new(),
            });
        }
        self.0.plan(input, chain)
    }
}

/// A wear refusal over an arc lead-in says a 2 mm line lead-in would plan
/// only after planning the operation that way and committing its cut.
#[test]
fn a_wear_lead_refusal_reports_whether_a_line_lead_in_would_plan() {
    let mut test = Coupon::new();
    test.registry.register(
        crate::engine::spec::targets::FACING,
        WearLead(test.planner.clone()),
    );
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut job = test.job.clone();
    operation(&mut job, third)
        .overrides
        .insert("lead_in_line_mm".into(), json!(2.0));
    operation(&mut job, second)
        .overrides
        .insert("test_no_lead_fits".into(), json!(true));
    let planned = test.plan(&mut Planner::default(), &job);
    let diagnostic = |id: &str| {
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id)
            .unwrap();
        assert_eq!(outcome["status"], "refused", "{id}");
        outcome["diagnostic"].clone()
    };
    assert_eq!(diagnostic(first)["code"], "wear_lead");
    assert_eq!(diagnostic(first)["linearLeadProven"], true);
    assert_eq!(diagnostic(second)["code"], "wear_lead");
    assert!(diagnostic(second).get("linearLeadProven").is_none());
    // The trial with a line lead-in is not the operation's result.
    test.assert_paths(&planned, &[third]);
}

#[test]
fn a_wear_lead_refusal_only_retries_a_typed_start() {
    let mut test = Coupon::new();
    test.registry.register(
        crate::engine::spec::targets::FACING,
        WearLead(test.planner.clone()),
    );
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut job = test.job.clone();
    for (id, reason) in [(first, "generic"), (second, "exit")] {
        operation(&mut job, id)
            .overrides
            .insert("test_refusal".into(), json!(reason));
    }
    operation(&mut job, third)
        .overrides
        .insert("lead_in_line_mm".into(), json!(2.0));
    let planned = test.plan(&mut Planner::default(), &job);
    // A trial lead-in would reach CountingPlanner for either of the
    // first two operations, even if its resulting path were discarded.
    test.assert_calls(&[third]);
    test.assert_paths(&planned, &[third]);
}

#[test]
fn corrupt_and_evicted_entries_are_misses() {
    let test = Coupon::new();
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut cache = Planner::default();
    let cold = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[first, second, third]);
    let warm = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[]);
    assert_eq!(bytes(&cold), bytes(&warm));
    let original_bytes = cache.operations.paths.bytes;
    let cached = cache.operations.paths.entries[1].value.as_mut().unwrap();
    cached.planned.allowance = 42.0;
    let repaired = test.plan_final(&mut cache, &test.job);
    assert_eq!(bytes(&cold), bytes(&repaired));
    test.assert_calls(&[second]);
    assert_eq!(cache.operations.paths.entries.len(), 3);
    assert_eq!(cache.operations.paths.bytes, original_bytes);

    // Go one byte over the budget and verify the least recently used
    // prefix left. Paths are kept by size, however many there are.
    let over = MAX_PATH_BYTES - cache.operations.paths.bytes + 1;
    let beyond = Beyond {
        cutting: None,
        history: None,
    };
    cache.operations.paths.insert(
        digest("filler").unwrap(),
        beyond,
        Err(NextPlanError::UnsupportedKind {
            kind: "filler".into(),
        }),
        over,
    );
    assert_eq!(cache.operations.paths.entries.len(), 3);
    let oldest = &cache.operations.paths.entries.front().unwrap().value;
    assert_eq!(
        oldest.as_ref().unwrap().planned.path.as_ref().unwrap().op.0,
        second
    );
    // Leave room to insert the rebuilt prefix without evicting the suffix.
    cache.operations.paths.bytes -= cache.operations.paths.entries.pop_back().unwrap().bytes;
    let reloaded = test.plan_final(&mut cache, &test.job);
    assert_eq!(bytes(&cold), bytes(&reloaded));
    test.assert_calls(&[first]);
    assert_eq!(
        dexel(cold.committed_stock().unwrap()).remaining_mm3(),
        dexel(reloaded.committed_stock().unwrap()).remaining_mm3()
    );
}

#[test]
fn oversize_stock_is_refused_at_the_authored_tolerance() {
    let test = Coupon::new();
    let mut job = test.job.clone();
    job.finish_tolerance_mm = 0.001;
    let refused = test.plan_final(&mut Planner::default(), &job);
    test.assert_paths(&refused, &[]);
    assert!(refused.committed_stock().is_none());
    let outcome = refused
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == test.ids[0])
        .unwrap();
    let reason = outcome["reason"].as_str().unwrap();
    assert!(
        reason.contains("0.001 mm job tolerance")
            && reason.contains("It fits at a tolerance of 0.02 mm or coarser"),
        "{reason}"
    );
    // The refusal is carried as the stock model's finding, not its words.
    assert_eq!(outcome["diagnostic"]["code"], "stock_too_large");
    assert_eq!(outcome["diagnostic"]["stage"], "Stock");
    let finding = outcome.planning_finding.as_ref().unwrap();
    assert_eq!(finding.code, chipwise_finding::code::STOCK_TOO_LARGE);
    assert_eq!(finding.op.as_deref(), Some(test.ids[0].as_str()));
    assert!(finding.observed.unwrap() > finding.limit.unwrap());
}

#[test]
fn failed_commits_leave_the_last_good_stock_for_the_suffix() {
    let test = Coupon::new();
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut edited = test.job.clone();
    operation(&mut edited, second).enabled = false;
    let mut cache = Planner::default();
    let control = test.plan_final(&mut cache, &edited);
    test.assert_calls(&[first, third]);
    for fault in ["test_unknown_tool", "test_collision"] {
        let mut edited = edited.clone();
        let op = operation(&mut edited, second);
        op.enabled = true;
        op.overrides.insert(fault.into(), json!(true));
        let plan = test.plan_final(&mut cache, &edited);
        test.assert_calls(&[second]);
        let outcome = plan
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == second)
            .unwrap();
        if fault == "test_collision" {
            test.assert_paths(&plan, &[first, second, third]);
            assert_eq!(outcome["status"], "planned");
            // The contact is kept typed, and nowhere else.
            assert!(outcome.get("errors").is_none(), "{outcome:?}");
            assert!(outcome.holds_collision());
            let contact = &outcome.retained_contacts()[0];
            assert_eq!(contact.code.as_str(), "plan.stock_contact");
            assert_eq!(contact.class, chipwise_finding::Class::Collision);
            assert_eq!(contact.tool_part, Some(chipwise_finding::ToolPart::Cutter));
            assert_eq!(contact.body, Some(chipwise_finding::Body::Stock));
            assert_eq!(contact.op.as_deref(), Some(second));
            assert_eq!(contact.setup.as_deref(), outcome["setup"].as_str());
            assert!(contact.blocks_post());
            // After the spindle start and coolant events.
            let source = contact.source.unwrap();
            assert_eq!((source.span, source.index), (2, 0));
            let path = plan
                .programs
                .iter()
                .flat_map(|program| program.toolpaths.iter())
                .find(|path| path.op.0 == second)
                .unwrap();
            let Span::ConstantAxis { moves, .. } = &path.spans[2] else {
                panic!("the contact is on a fixed-axis span");
            };
            assert_eq!(moves[0].kind, chipwise_toolpath::MoveKind::Rapid);
            // The continuous witness is inside the incoming material and
            // swept cutter. It is not a sampled tip or an inferred clock.
            assert!(contact.move_fraction.is_none());
            let at = contact.at.unwrap();
            assert_eq!(at.frame, chipwise_finding::Frame::Part);
            let [x, y, z] = at.xyz;
            let from = moves[0].curve.start();
            assert!(x > from.x && x < moves[0].curve.end().x);
            assert!(z > from.z && z < test.part.bbox.max[2]);
            let tools = crate::effective_tool_library(&plan.job).unwrap();
            let tool = tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["id"] == path.tool.0)
                .unwrap();
            assert!((y - from.y).abs() < tool["diameter"].as_f64().unwrap() * 0.5);
            assert_eq!(
                contact.detail.as_deref(),
                Some("Cutter overlaps incoming stock.")
            );
            assert!(
                outcome["stockOmission"]
                    .as_str()
                    .unwrap()
                    .contains("Simulation")
            );
            assert!(!plan.export.eligible);
            let kept: Vec<_> = outcome
                .retained_contacts()
                .iter()
                .map(chipwise_finding::Finding::id)
                .collect();
            assert!(
                plan.readiness["blockers"].as_array().unwrap().iter().any(
                    |b| b["kind"] == "collision"
                        && b["target"]["op"] == second
                        && b["text"]
                            .as_str()
                            .unwrap()
                            .contains("ignore its stock removal")
                        // The one blocker names each contact it stands for.
                        && b["target"]["findings"] == json!(kept)
                )
            );
            // Planned again, the path is reused, no commit is staged and the
            // contact is the same one.
            let again = test.plan_final(&mut cache, &edited);
            test.assert_calls(&[]);
            let reused = again
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == second)
                .unwrap();
            assert_eq!(reused.retained_contacts(), outcome.retained_contacts());
        } else {
            test.assert_paths(&plan, &[first, third]);
            assert!(outcome.get("stockOmission").is_none());
            assert_eq!(outcome["status"], "refused");
            let reason = outcome["reason"].as_str().unwrap();
            assert!(
                reason.contains("Tool missing is outside the effective catalog"),
                "{reason}"
            );
            assert!(
                reason.contains("Later operations use the last good stock"),
                "{reason}"
            );
        }
        let stock = dexel(plan.committed_stock().unwrap());
        assert_eq!(
            dexel(control.committed_stock().unwrap()).remaining_mm3(),
            stock.remaining_mm3()
        );
        assert_eq!(
            stock
                .history()
                .iter()
                .map(|record| record.op.0.as_str())
                .collect::<Vec<_>>(),
            [first, third]
        );
    }
}

/// A planner's caches outlive a job. Nothing planned or committed under one
/// stock builder is reused under another, and each builder's entries stay
/// good for it.
#[test]
fn a_plan_cached_under_one_stock_builder_is_not_reused_under_another() {
    struct Renamed;
    impl StockBuilder for Renamed {
        fn identity(&self) -> [u8; 32] {
            [7; 32]
        }
        fn build(
            &self,
            blank: StockBlank,
            tolerance: f64,
        ) -> Result<Built, chipwise_finding::Finding> {
            Dexels::default().build(blank, tolerance)
        }
    }
    let test = Coupon::new();
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut cache = Planner::default();
    let built_in = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[first, second, third]);
    let swept = std::mem::take(&mut cache.operations.commits.misses);
    assert!(!swept.is_empty());

    cache.stock_builder = Some(Arc::new(Renamed));
    let renamed = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[first, second, third]);
    assert_eq!(std::mem::take(&mut cache.operations.commits.misses), swept);
    // It builds the same stock, so it plans the same job.
    assert_eq!(bytes(&built_in), bytes(&renamed));

    cache.stock_builder = None;
    let again = test.plan_final(&mut cache, &test.job);
    test.assert_calls(&[]);
    assert!(cache.operations.commits.misses.is_empty());
    assert_eq!(bytes(&built_in), bytes(&again));
}

#[test]
fn a_shared_planner_keys_paths_on_the_host_machine_snapshot() {
    let test = Coupon::new();
    let ids = test.ids.each_ref().map(String::as_str);
    let job = |blend| {
        let mut record = chipwise_kinematics::profiles::named("xyz")
            .unwrap()
            .machine()
            .clone();
        record.name = "host-mill".into();
        // Identical feed profiles and job bytes, different controller motion.
        record.controller_blend = Some(chipwise_tools::ControllerBlend::Tolerance(blend));
        let model = chipwise_kinematics::MachineModel::from_machine(&record).unwrap();
        let mut job = test.job.clone();
        job.machine = record.name;
        job.machine_catalog = Some(crate::MachineCatalog::new(vec![model]).unwrap());
        job
    };
    let mut planner = Planner::with_stock_cache_bytes(0);
    assert_eq!(planner.operations.commits.max_bytes, 0);
    assert!(planner.operations.commits.tiles().is_none());
    let first = job(0.01);
    let second = job(0.02);
    assert_eq!(
        serde_json::to_vec(&first).unwrap(),
        serde_json::to_vec(&second).unwrap()
    );
    test.plan_final(&mut planner, &first);
    test.assert_calls(&ids);
    test.plan_final(&mut planner, &second);
    test.assert_calls(&ids);
    test.plan_final(&mut planner, &job(0.01));
    test.assert_calls(&[]);
}

#[test]
fn a_stock_model_that_shares_nothing_is_charged_its_whole_size() {
    let blank = StockBlank::Box(Aabb3 {
        min: Point3::ZERO,
        max: Point3::new(20.0, 20.0, 10.0),
    });
    let stock = AnalyticStock::new(blank, 0.01).unwrap();
    let bytes = StockSnapshot::estimated_bytes(&stock);
    assert!(bytes > 0);
    let mut cache = CommitCache::new(1024, 1024);
    cache.retain_stock(&stock);
    cache.retain_stock(&stock);
    assert_eq!(cache.bytes, 2 * bytes);
    assert!(cache.allocations.is_empty());
    cache.release_stock(&stock);
    cache.release_stock(&stock);
    assert_eq!(cache.bytes, 0);
}

#[test]
fn sweeps_are_only_built_on_demand_and_a_last_path_edit_reuses_the_prefix() {
    let test = Coupon::new();
    let [first, second, third] = test.ids.each_ref().map(String::as_str);
    let mut job = test.job.clone();
    operation(&mut job, second).enabled = false;
    operation(&mut job, third).enabled = false;
    let mut cache = Planner::default();
    test.assert_paths(&test.plan(&mut cache, &job), &[first]);
    test.assert_calls(&[first]);
    assert_eq!(cache.operations.commits.len(), 0);

    operation(&mut job, third).enabled = true;
    test.assert_paths(&test.plan(&mut cache, &job), &[first, third]);
    test.assert_calls(&[third]);
    assert_eq!(cache.operations.commits.len(), 1);

    operation(&mut job, third)
        .overrides
        .insert("test_collision".into(), json!(true));
    let preview = test.plan(&mut cache, &job);
    test.assert_paths(&preview, &[first, third]);
    test.assert_calls(&[third]);
    assert_eq!(cache.operations.commits.len(), 1);
    assert!(!preview.export.eligible);
    assert!(
        preview
            .operation_outcomes
            .iter()
            .any(|outcome| outcome["id"] == third && outcome.holds_collision())
    );

    let final_plan = test.plan_final(&mut cache, &job);
    test.assert_calls(&[]);
    test.assert_paths(&final_plan, &[first, third]);
    assert!(!final_plan.export.eligible);
    // The rejected motion cannot even create a deferred commit.
    assert_eq!(cache.operations.commits.len(), 1);
    assert_eq!(
        dexel(final_plan.committed_stock().unwrap()).history().len(),
        1
    );
    assert!(
        final_plan
            .operation_outcomes
            .iter()
            .any(|outcome| { outcome["id"] == third && !outcome.retained_contacts().is_empty() })
    );
}

/// On the flip coupon's two setups, an edit to the last but one toolpath
/// replans it and reuses every one before it.
#[test]
fn unchanged_flip_coupon_reuses_every_operation_and_late_edit_reuses_prefix() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/flip.step"
    ))
    .unwrap();
    let mut planner = Planner::default();
    planner.operations.commits.max_bytes = stock_cache_limit::FLOOR_BYTES;
    let job = Planner::default()
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let cold = assert_unchanged_plan("flip", &part, &job, &mut planner);

    let mut paths = cold.programs.iter().flat_map(|setup| &setup.toolpaths);
    let count = paths.clone().count();
    assert!(count >= 4, "{count} toolpaths");
    let prefix: Vec<_> = paths.clone().take(count - 2).collect();
    let original = paths.nth(prefix.len()).unwrap();
    let mut edited_job = job;
    edited_job.operations.clone_from(&cold.job.operations);
    let edit = operation(&mut edited_job, &original.op.0);
    let feed = edit.calculated.as_ref().unwrap()["feed_mm_min"]
        .as_f64()
        .unwrap();
    edit.overrides
        .insert("feed_mm_min".into(), json!(feed * 0.9));

    let edited = planner.plan_preview(&part, edited_job).unwrap();
    let edited_paths: Vec<_> = edited
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .collect();
    for (before, after) in prefix.iter().zip(&edited_paths[..prefix.len()]) {
        assert!(before == after, "prefix path {} changed", before.op.0);
    }
    let changed = edited_paths
        .iter()
        .find(|path| path.op == original.op)
        .unwrap();
    assert!(
        *changed != original,
        "edited path {} is unchanged",
        original.op.0
    );
    let misses = &planner.operations.commits.misses;
    assert!(
        prefix.iter().all(|path| !misses.contains(&path.op.0)),
        "commits during the edit: {misses:?}"
    );
    while let Some(entry) = planner.operations.commits.entries.pop_oldest() {
        planner.operations.commits.release(&entry);
    }
    assert_eq!(planner.operations.commits.bytes, 0);
    assert!(planner.operations.commits.allocations.is_empty());
}

/// A preview whose later setup has nothing to cut commits no stock for it.
#[test]
fn a_two_setup_preview_does_not_commit_stock_when_the_second_side_cuts_nothing() {
    let part = analyse_step(include_bytes!("../../../../../cam/samples/bracket.step")).unwrap();
    let mut registry = NextRegistry::default();
    let facing = CountingPlanner::default();
    registry.register_operation_strategy("facing", facing.clone(), "CountingPlanner");
    let mut cache = Planner::default();
    let sides = Job {
        setups: ["top", "bottom"]
            .map(|side| crate::Setup {
                id: side.into(),
                axes: crate::SetupAxes::facing(side).unwrap(),
                secondary_roughing: side == "bottom",
                ..crate::Setup::default()
            })
            .into(),
        ..Job::default()
    };
    let mut job = cache
        .outline(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, sides)
                .unwrap(),
            &registry,
        )
        .unwrap()
        .job;
    assert_eq!(job.setups.len(), 2);
    for op in &mut job.operations {
        op.enabled = op.setup == "top" && op.kind == OpKind::Facing;
    }

    let preview = cache
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            &registry,
        )
        .unwrap();
    assert_eq!(preview.programs[0].toolpaths.len(), 1);
    assert!(preview.programs[1].toolpaths.is_empty());
    assert_eq!(cache.operations.commits.len(), 0);
}

/// Edits on the flip coupon, planned with the cache and every reused plan
/// planned again to compare, against a plan with every store off. The
/// replanned toolpaths are the rerun baseline later work keeps or lowers.
#[test]
fn flip_coupon_edit_scenarios() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/flip.step"
    ))
    .unwrap();
    let mut cache = Planner::default();
    let job = cache.with_suggested_setups(&part, Job::default()).unwrap();
    let cold = cache.plan_preview(&part, job).unwrap();
    let planned: Vec<String> = cold
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .map(|path| path.op.0.clone())
        .collect();
    let first = planned[0].clone();
    let middle = planned[planned.len() / 2].clone();
    let feed = cold
        .job
        .operations
        .iter()
        .find(|op| op.id == first)
        .unwrap()
        .calculated
        .as_ref()
        .unwrap()["feed_mm_min"]
        .as_f64()
        .unwrap();
    let last = planned[planned.len() - 1].clone();
    // Facing stamps the new feed onto an unchanged path. Applying that
    // same rate to wall finishing still reruns the last operation. Facing
    // must relink for clearance, but a coolant edit leaves the motion alone.
    let scenarios = [
        (
            "feed, first toolpath",
            &first,
            "feed_mm_min",
            json!(feed * 0.9),
            false,
        ),
        (
            "clearance, middle toolpath",
            &middle,
            "clearance_z_mm",
            json!(40.0),
            true,
        ),
        (
            "coolant, first toolpath",
            &first,
            "coolant",
            json!("mist"),
            false,
        ),
        (
            "feed, last toolpath",
            &last,
            "feed_mm_min",
            json!(feed * 0.9),
            true,
        ),
    ];
    for (name, id, key, value, replans) in scenarios {
        let mut job = cold.job.clone();
        operation(&mut job, id).overrides.insert(key.into(), value);
        cache.verify_read_reuse_for_test(true);
        let warm = cache.plan_preview(&part, job.clone());
        cache.verify_read_reuse_for_test(false);
        let warm = warm.unwrap();
        let fresh = uncached().plan_preview(&part, job).unwrap();
        assert!(
            bytes(&warm) == bytes(&fresh),
            "{name}: differs from a fresh plan"
        );
        let expected: Vec<&str> = if replans { vec![id] } else { Vec::new() };
        assert_eq!(replanned(&warm), expected, "{name}");
        let path = |plan: &Planned| {
            plan.programs
                .iter()
                .flat_map(|setup| &setup.toolpaths)
                .find(|path| &path.op.0 == id)
                .unwrap()
                .clone()
        };
        if key == "feed_mm_min" && !replans {
            let (before, after) = (path(&cold), path(&warm));
            assert!(before != after, "{name}: feed did not change");
            assert!(
                stock::untimed(&before) == stock::untimed(&after),
                "{name}: geometry changed"
            );
        }
        if key == "clearance_z_mm" {
            let (before, after) = (path(&cold), path(&warm));
            let op = warm.job.operations.iter().find(|op| &op.id == id).unwrap();
            let setup = warm.plan["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|setup| setup["id"] == op.setup)
                .unwrap();
            let to_setup = crate::plan::setup_transform(setup).unwrap();
            for pose in [Toolpath::start_pose, Toolpath::end_pose] {
                let z = |path| to_setup(pose(path).unwrap().tip.to_array())[2];
                assert!(z(&before) < 40.0);
                assert!((z(&after) - 40.0).abs() < 1e-9, "{name}: {}", z(&after));
            }
            let cuts = |path: &Toolpath| {
                path.spans
                    .iter()
                    .flat_map(|span| match span {
                        Span::ConstantAxis { moves, .. } => moves.as_slice(),
                        _ => &[],
                    })
                    .filter(|motion| motion.kind == MoveKind::Cut)
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let original = cuts(&before);
            assert!(!original.is_empty());
            assert_eq!(cuts(&after), original);
        }
        // Return the cache to the cold job for the next scenario.
        cache.plan_preview(&part, cold.job.clone()).unwrap();
    }
}

/// A stepover edit on the first toolpath of the flip coupon changes its
/// material only in places. The later commits run again on the changed
/// stock and take the ray tiles the edit left alone from the record of the
/// cold plan; the result is the bytes of a plan with every store off, and
/// each reused tile is swept again and compared.
#[test]
fn a_local_stock_edit_reuses_the_untouched_tiles_of_later_commits() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/flip.step"
    ))
    .unwrap();
    let mut cache = Planner::default();
    let job = cache.with_suggested_setups(&part, Job::default()).unwrap();
    let cold = cache.plan_preview(&part, job).unwrap();
    let first = cold.programs[0].toolpaths[0].op.0.clone();
    let tiles = cache.operations.commits.tiles.clone().unwrap();
    let before = tiles.stats();
    cache.operations.commits.misses.clear();
    let mut job = cold.job.clone();
    operation(&mut job, &first).overrides.insert(
        crate::engine::spec::params::STEPOVER.key().into(),
        json!(20.0),
    );
    cache.verify_read_reuse_for_test(true);
    let warm = cache.plan_preview(&part, job.clone());
    cache.verify_read_reuse_for_test(false);
    let warm = warm.unwrap();
    let fresh = uncached().plan_preview(&part, job).unwrap();
    assert!(bytes(&warm) == bytes(&fresh), "differs from a fresh plan");
    assert!(
        cache.operations.commits.misses.len() > 1,
        "the edit changes the material: {:?}",
        cache.operations.commits.misses
    );
    let after = tiles.stats();
    assert!(after.hits > before.hits, "{before:?} {after:?}");
}

#[test]
fn native_sections_reserve_only_tile_bytes() {
    let bytes = 65536;
    let (planner, store) = Planner::with_native_sections(bytes, usize::MAX);
    assert_eq!(planner.operations.commits.max_bytes, bytes);
    assert!(planner.operations.commits.tiles().is_none());
    assert_eq!(store.is_some(), crate::traces::reuse_enabled());
    if let Some(store) = store {
        assert!(store.stats().bytes <= bytes as usize);
    }
    let (planner, store) = Planner::with_native_sections(bytes, 0);
    assert!(store.is_none());
    assert_eq!(planner.operations.commits.max_bytes, bytes);
    assert_eq!(
        planner.operations.commits.tiles().is_some(),
        Planner::with_stock_cache_bytes(bytes)
            .operations
            .commits
            .tiles()
            .is_some()
    );
}

#[test]
fn interrupted_read_check_can_be_verified_again_without_replanning() {
    struct Interrupt(crate::CancellationToken);
    impl NextPlanner for Interrupt {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            input.chain.reads.cancel_on_replay(self.0.clone());
            CountingPlanner::default().plan(input, chain)
        }
    }
    let token = crate::CancellationToken::default();
    let mut test = Coupon::new();
    // Only the built-in registry can key plans by their stock questions.
    test.registry = NextRegistry::with_builtin_strategies();
    test.registry.register_recorded_strategy(
        "facing",
        Interrupt(token.clone()),
        "cancel on replay",
    );
    for op in &mut test.job.operations {
        op.enabled = test.ids.contains(&op.id);
    }
    let mut cache = Planner::default();
    if !cache.operations.reads.is_enabled() {
        return;
    }
    let cold = test.plan_final(&mut cache, &test.job);
    assert_eq!(replanned(&cold), test.ids);
    // The first path starts on blank stock. Force the two operations
    // after it through the read logs on their committed snapshots.
    assert_eq!(cache.operations.reads.entries.len(), 2);
    let paths = &mut cache.operations.paths;
    assert_eq!(paths.entries.len(), 3);
    paths.entries.truncate(1);
    paths.bytes = paths.entries[0].bytes;
    let stats = cache.operations.reads.stats();
    cache.set_cancellation(token.clone());
    let stopped = crate::plan_inner(
        &test.part,
        test.job.clone(),
        &mut cache,
        &test.registry,
        true,
    );
    assert_eq!(stopped.err().as_deref(), Some(crate::PLAN_CANCELED));
    assert!(token.is_cancelled());
    let interrupted = cache.operations.reads.stats();
    assert_eq!(interrupted.hits, stats.hits);
    assert_eq!(interrupted.verification_misses, stats.verification_misses);
    assert!(cache.operations.costly_checks.is_empty());
    cache.set_cancellation(Default::default());
    let retry = test.plan_final(&mut cache, &test.job);
    assert!(replanned(&retry).is_empty());
    assert_eq!(cache.operations.reads.stats().hits, stats.hits + 2);
    assert_eq!(
        bytes(&retry),
        bytes(&test.plan_final(&mut uncached(), &test.job))
    );
}

#[test]
fn canceled_and_published_plans_each_call_the_strategy_once() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    struct StopFirst {
        token: crate::CancellationToken,
        calls: Arc<AtomicUsize>,
    }
    impl NextPlanner for StopFirst {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            // The leaked stamp requires the ordinary setting dependencies.
            let result = Stamping { leak: true }.plan(input, chain);
            if self.calls.fetch_add(1, Relaxed) == 0 {
                self.token.cancel();
            }
            result
        }
    }
    let token = crate::CancellationToken::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut test = Coupon::recorded(StopFirst {
        token: token.clone(),
        calls: calls.clone(),
    });
    for op in &mut test.job.operations {
        op.enabled = op.id == test.ids[0];
    }
    let mut cache = Planner::default();
    cache.set_cancellation(token);
    let stopped = crate::plan_inner(
        &test.part,
        test.job.clone(),
        &mut cache,
        &test.registry,
        true,
    );
    assert_eq!(stopped.err().as_deref(), Some(crate::PLAN_CANCELED));
    assert_eq!(calls.load(Relaxed), 1);
    cache.set_cancellation(Default::default());
    let retry = test.plan_final(&mut cache, &test.job);
    assert_eq!(
        calls.load(Relaxed),
        2,
        "one attempt per request, including leaked stamps"
    );
    assert_eq!(
        bytes(&retry),
        bytes(&test.plan_final(&mut uncached(), &test.job))
    );
}

#[test]
fn fresh_comparisons_belong_to_one_planner_even_on_the_same_thread() {
    let test = Coupon::new();
    let ids = test.ids.each_ref().map(String::as_str);
    let mut checked = Planner::default();
    let mut ordinary = Planner::default();
    let mut edited = test.job.clone();
    operation(&mut edited, ids[0])
        .overrides
        .insert("test_feed".into(), json!(155.0));
    let original = bytes(&test.plan(&mut checked, &test.job));
    test.assert_calls(&ids);
    let changed = bytes(&test.plan(&mut ordinary, &edited));
    test.assert_calls(&ids);
    assert!(original != changed);

    // A disabled store must always plan. With reuse enabled, only the
    // owner requesting a fresh comparison should run on a hit.
    let on_hit = |planner: &Planner| -> &[&str] {
        if planner.operations.is_enabled() {
            &[]
        } else {
            &ids
        }
    };
    checked.verify_read_reuse_for_test(true);
    assert!(bytes(&test.plan(&mut ordinary, &edited)) == changed);
    test.assert_calls(on_hit(&ordinary));
    ordinary.verify_read_reuse_for_test(false);
    assert!(bytes(&test.plan(&mut checked, &test.job)) == original);
    test.assert_calls(&ids);
    checked.verify_read_reuse_for_test(false);
    assert!(bytes(&test.plan(&mut checked, &test.job)) == original);
    test.assert_calls(on_hit(&checked));
}

#[test]
fn live_records_reuse_only_the_same_commit_chain() {
    let test = Coupon::new();
    let (mut planner, store) = Planner::with_native_sections(128 * 1024, 64 * 1024);
    planner.set_stock_record(true);
    planner.verify_read_reuse_for_test(true);
    let cold = test.plan_final(&mut planner, &test.job);
    let enabled = crate::traces::reuse_enabled();
    assert_eq!(store.is_some(), enabled);
    let commits = &mut planner.operations.commits;
    assert_eq!(commits.len(), 0);
    assert_eq!(commits.live.entries.len(), if enabled { 3 } else { 0 });
    commits.misses.clear();

    let warm = test.plan_final(&mut planner, &test.job);
    assert_eq!(bytes(&warm), bytes(&cold));
    let commits = &mut planner.operations.commits;
    assert_eq!(commits.hits, if enabled { 3 } else { 0 });
    assert!(commits.misses.is_empty());
    assert!(commits.live.bytes > 0 || !enabled);
    assert!(commits.bytes + commits.live.bytes <= commits.max_bytes as usize);
    // The most recently recorded view expires, but the first is still live.
    drop(warm);

    // Same material, different cutting history. Only the prefix still matches.
    let mut edited = test.job.clone();
    operation(&mut edited, &test.ids[1])
        .overrides
        .insert("test_retrace".into(), json!(true));
    let changed = test.plan_final(&mut planner, &edited);
    let fresh = test.plan_final(&mut uncached(), &edited);
    assert_eq!(bytes(&changed), bytes(&fresh));
    let history = |plan: &Planned| {
        serde_json::to_vec(&dexel(plan.committed_stock().unwrap()).history()).unwrap()
    };
    assert_eq!(history(&changed), history(&fresh));
    assert_ne!(history(&changed), history(&cold));
    let commits = &mut planner.operations.commits;
    if enabled {
        assert_eq!(commits.hits, 4);
        assert_eq!(commits.misses, test.ids[1..]);
    }
    commits.misses.clear();
    drop(cold);
    drop(changed);
    assert!(
        commits
            .live
            .entries
            .iter()
            .all(|e| e.value.restore(e.key).is_none())
    );
    let retry = test.plan_final(&mut planner, &edited);
    assert_eq!(history(&retry), history(&fresh));
    if enabled {
        assert_eq!(planner.operations.commits.misses, test.ids);
    }
}

#[test]
fn live_records_need_an_owner_and_yield_to_the_snapshot_budget() {
    let test = Coupon::new();
    let enabled = crate::traces::reuse_enabled();
    let mut planner = Planner::with_stock_cache_bytes(128 * 1024);
    planner.set_stock_record(true);
    let first = test.plan_final(&mut planner, &test.job);
    let cache = &mut planner.operations.commits;
    if !enabled {
        assert!(cache.live.entries.is_empty());
        return;
    }
    let charge = cache.live.entries.front().unwrap().bytes;
    assert!(charge > size_of::<Trace<StockKey, (), stock::LiveCommit>>());
    assert_eq!(cache.live.bytes, 3 * charge);
    let owner = first.committed_stock().unwrap();
    assert_eq!(Arc::strong_count(owner), 1);
    let weak = Arc::downgrade(owner);
    drop(first);
    assert!(weak.upgrade().is_none());

    // Keep one distinct older plan alive while more than a cacheful
    // of unrelated keys arrive and expire without another lookup.
    let older = test.plan_final(&mut planner, &test.job);
    let oldest_key = planner.operations.commits.live.entries.front().unwrap().key;
    let mut held = Vec::new();
    for i in 0..=2 * MAX_COMMIT_ENTRIES / 3 {
        let mut job = test.job.clone();
        operation(&mut job, &test.ids[0])
            .overrides
            .insert("test_retract".into(), json!(10.0 + i as f64));
        let transient = test.plan_final(&mut planner, &job);
        let cache = &planner.operations.commits;
        assert_eq!(cache.live.bytes, cache.live.entries.len() * charge);
        assert!(cache.live.entries.len() <= MAX_COMMIT_ENTRIES);
        if i <= MAX_COMMIT_ENTRIES / 3 {
            assert_eq!(cache.live.entries.len(), 6);
            assert!(cache.live.entries.front().unwrap().key == oldest_key);
        } else {
            held.push(transient);
        }
    }
    let cache = &mut planner.operations.commits;
    assert_eq!(cache.live.entries.len(), MAX_COMMIT_ENTRIES);
    assert_eq!(cache.live.bytes, MAX_COMMIT_ENTRIES * charge);
    assert!(
        cache
            .live
            .entries
            .iter()
            .all(|entry| entry.key != oldest_key)
    );
    drop(older);

    // A strong admission leaves one plan's worth of space. Only the
    // oldest remaining plan has live owners.
    held.truncate(1);
    cache.bytes = cache.max_bytes as usize - 3 * charge;
    cache.trim_live();
    assert_eq!(cache.live.bytes, 3 * charge);
    assert!(cache.live.entries.iter().all(|entry| entry.value.live()));
    cache.bytes += 2 * charge;
    cache.trim_live();
    assert_eq!(cache.live.bytes, charge);
    cache.bytes += 1;
    cache.trim_live();
    assert_eq!(cache.live.bytes, 0);
    cache.bytes = 0;

    for budget in [0, charge as u64 - 1, charge as u64] {
        let mut planner = Planner::with_stock_cache_bytes(budget);
        planner.set_stock_record(true);
        let plan = test.plan_final(&mut planner, &test.job);
        let cache = &planner.operations.commits;
        assert_eq!(
            cache.live.bytes,
            if budget == charge as u64 { charge } else { 0 }
        );
        assert_eq!(cache.bytes, 0);
        drop(plan);
    }
}

#[test]
fn live_records_respect_the_requested_views_and_builder() {
    let test = Coupon::new();
    for (record, keep, count) in [
        (false, false, 0),
        (false, true, 1),
        (true, false, 2),
        (true, true, 3),
    ] {
        let mut planner = Planner::with_stock_cache_bytes(128 * 1024);
        planner.set_stock_record(record);
        let run = |planner: &mut Planner| {
            crate::plan_inner(&test.part, test.job.clone(), planner, &test.registry, keep).unwrap()
        };
        let first = run(&mut planner);
        let second = run(&mut planner);
        assert_eq!(bytes(&first), bytes(&second));
        assert_eq!(
            planner.operations.commits.hits,
            if crate::traces::reuse_enabled() {
                count
            } else {
                0
            }
        );
        // Even a replacement with an equivalent builder must lose the
        // native-only shortcut, including previously recorded entries.
        planner = planner.with_stock_builder(Arc::new(Dexels::default()));
        let third = run(&mut planner);
        assert_eq!(bytes(&first), bytes(&third));
        assert!(!planner.operations.commits.live.is_enabled());
        assert!(planner.operations.commits.live.entries.is_empty());
    }
}
