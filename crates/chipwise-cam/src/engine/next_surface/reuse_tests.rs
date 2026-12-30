//! Surface finishing plans reused across edits of the rates they only write
//! out (#595), on the dome coupon at a coarse finish tolerance and wide
//! stepover, so that each plan takes about half a second.

use serde_json::{Value, json};

use crate::{
    Job, OperationPlanningSource, OperationTargets, Part, Planned, Planner, analyse_step,
    engine::{
        NextRegistry,
        spec::{
            OpKind,
            params::{FEED, PLUNGE, RAMP, SCALLOP_HEIGHT, SPINDLE_RPM, STEPOVER},
        },
    },
};
use chipwise_toolpath::{Feed, MachineEvent, MoveKind, Span, Toolpath};

/// The dome with an authored Parallel pass on its spherical cap, after the
/// suggested facing when `faced`.
struct Dome {
    part: Part,
    planner: Planner,
    /// The job as first planned.
    job: Job,
    finish: String,
    facing: String,
}

impl Dome {
    /// The dome and its first plan.
    fn new(overrides: Value, faced: bool) -> (Self, Planned) {
        let part = analyse_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/dome.step"
        ))
        .unwrap();
        let mut job = Planner::default()
            .plan_preview_with_registry(
                &part,
                Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        job.finish_tolerance_mm = 0.5;
        for operation in &mut job.operations {
            operation.enabled &= faced && operation.kind == OpKind::Facing;
        }
        let facing = job
            .operations
            .iter()
            .find(|operation| operation.kind == OpKind::Facing)
            .unwrap()
            .id
            .clone();
        let Value::Object(mut overrides) = overrides else {
            unreachable!()
        };
        // These tests intentionally disable roughing and exercise distinct
        // ramp and plunge rates in a full blank. Ask for that entry policy.
        overrides.insert("allow_finish_ramps".into(), json!(true));
        overrides.insert("ramp_angle_deg".into(), json!(10.0));
        overrides.insert("finish_leads".into(), json!("none"));
        let finish = job
            .add_operation(
                "parallel",
                "top",
                OperationTargets {
                    faces: vec![6], // The coupon's spherical cap.
                    ..Default::default()
                },
                None,
                overrides,
            )
            .unwrap();
        let mut planner = Planner::default();
        let cold = planner.plan_preview(&part, job).unwrap();
        let dome = Self {
            part,
            planner,
            job: cold.job.clone(),
            finish,
            facing,
        };
        (dome, cold)
    }

    /// The finish's cutting data in the first plan.
    fn rate(&self, key: &str) -> f64 {
        let operation = self.job.operations.iter().find(|op| op.id == self.finish);
        operation.unwrap().calculated.as_ref().unwrap()[key]
            .as_f64()
            .unwrap()
    }

    /// The first plan's job with the finish's `edits` set.
    fn edited(&self, edits: &[(&str, Value)]) -> Job {
        let mut job = self.job.clone();
        let finish = job
            .operations
            .iter_mut()
            .find(|op| op.id == self.finish)
            .unwrap();
        for (key, value) in edits {
            finish.overrides.insert((*key).into(), value.clone());
        }
        job
    }

    /// Plan `job` with this cache, checking each reused plan against a
    /// fresh one, and name the toolpaths planned rather than reused.
    fn plan(&mut self, job: &Job) -> (Planned, Vec<String>) {
        self.planner.verify_read_reuse_for_test(true);
        let plan = self.planner.plan_preview(&self.part, job.clone());
        self.planner.verify_read_reuse_for_test(false);
        let plan = plan.unwrap();
        let planned = plan
            .operation_outcomes
            .iter()
            .filter(|outcome| {
                outcome
                    .planning
                    .is_some_and(|planning| planning.source == OperationPlanningSource::Planned)
            })
            .map(|outcome| outcome["id"].as_str().unwrap().to_owned())
            .collect();
        (plan, planned)
    }

    /// Plan `job` and whether the finish, the only toolpath it changes,
    /// was planned again.
    fn replans(&mut self, job: &Job) -> (Planned, bool) {
        let (plan, planned) = self.plan(job);
        assert!(planned.iter().all(|id| *id == self.finish), "{planned:?}");
        (plan, !planned.is_empty())
    }

    /// A plan of `job` with every store off.
    fn fresh(&self, job: &Job) -> Vec<u8> {
        let plan = Planner::without_plan_reuse()
            .plan_preview(&self.part, job.clone())
            .unwrap();
        bytes(&plan)
    }

    fn intent<'a>(&self, plan: &'a Planned) -> &'a crate::intent::MachiningIntent {
        plan.operation_outcomes
            .iter()
            .find(|op| op["id"] == self.finish)
            .and_then(|op| op.intent())
            .expect("the published dome retains its contact objective")
    }

    fn path<'a>(&self, plan: &'a Planned) -> &'a Toolpath {
        plan.programs
            .iter()
            .flat_map(|setup| &setup.toolpaths)
            .find(|path| path.op.0 == self.finish)
            .expect("the finish is published")
    }

    /// The published path without its rates: what a link choice moves.
    fn motion(&self, plan: &Planned) -> Value {
        fn strip(value: &mut Value) {
            match value {
                Value::Object(fields) => {
                    fields.retain(|key, _| key != "feed" && key != "rpm");
                    fields.values_mut().for_each(strip);
                }
                Value::Array(items) => items.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let mut value = serde_json::to_value(self.path(plan)).unwrap();
        strip(&mut value);
        value
    }

    /// The distinct rates the published path runs moves of `kind` at.
    fn rates(&self, plan: &Planned, kind: MoveKind) -> Vec<f64> {
        let mut rates: Vec<f64> = self
            .path(plan)
            .spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|step| step.kind == kind)
            .filter_map(|step| match step.feed {
                Feed::PerMinute(rate) => Some(rate),
                _ => None,
            })
            .collect();
        rates.sort_by(f64::total_cmp);
        rates.dedup();
        rates
    }

    fn spindle(&self, plan: &Planned) -> Vec<f64> {
        self.path(plan)
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::Event(MachineEvent::Spindle { rpm, .. }) => Some(*rpm),
                _ => None,
            })
            .collect()
    }
}

fn bytes(plan: &Planned) -> Vec<u8> {
    serde_json::to_vec(plan).unwrap()
}

fn machine_feed(plan: &Planned) -> f64 {
    plan.plan["job_settings"]["machine"]["value"]["maxFeed"]
        .as_f64()
        .unwrap()
}

fn parallel(feed: Option<f64>, faced: bool) -> (Dome, Planned) {
    let mut overrides = json!({(STEPOVER.key()): 3.0});
    if let Some(feed) = feed {
        overrides[FEED.key()] = json!(feed);
    }
    Dome::new(overrides, faced)
}

#[test]
fn scallop_height_edit_reset_and_restore_match_fresh_finishes() {
    let (mut dome, cold) = Dome::new(json!({(STEPOVER.key()): 3.0, "tool":"bm6"}), false);
    let key = SCALLOP_HEIGHT.key();
    let target = 0.010;
    let edited = dome.edited(&[(key, json!(target))]);
    let (warm, replanned) = dome.replans(&edited);
    assert!(replanned);
    assert_ne!(dome.motion(&warm), dome.motion(&cold));
    let crate::intent::Target::Surface(goal) = &dome.intent(&warm).target else {
        panic!("expected a surface objective");
    };
    assert_eq!(goal.scallop_height_mm, Some(target));
    assert_eq!(goal.finish_tolerance_mm, target * 0.5);
    assert_eq!(warm.job.finish_tolerance_mm, 0.5);

    let id = dome.finish.clone();
    let reading = |plan: &Planned| {
        plan.job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap()
            .readouts["scallopHeight"]
            .clone()
    };
    assert_eq!(reading(&warm)["targetMm"], target);
    assert!(
        bytes(&warm) == dome.fresh(&edited),
        "edited plan differs from fresh"
    );

    let (reset, _) = dome.replans(&cold.job);
    assert!(
        reading(&reset).is_null(),
        "reset kept earlier sampled evidence"
    );
    assert!(
        bytes(&reset) == bytes(&cold),
        "reset differs from original fixed spacing"
    );

    let restored = crate::authoring::read_job(&serde_json::to_vec(&edited).unwrap()).unwrap();
    let (restored_plan, _) = dome.replans(&restored);
    assert_eq!(dome.motion(&restored_plan), dome.motion(&warm));
    assert_eq!(reading(&restored_plan), reading(&warm));

    for (invalid, words) in [
        (
            dome.edited(&[(key, json!(target)), ("tool", json!("em6"))]),
            "ball-nose",
        ),
        (
            dome.edited(&[(key, json!(0.000_1))]),
            "supported resolution",
        ),
    ] {
        let (refused, _) = dome.replans(&invalid);
        assert!(
            reading(&refused).is_null(),
            "refusal published earlier sampled evidence"
        );
        let finish = &refused
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == dome.finish)
            .unwrap();
        assert_eq!(finish["status"], "refused");
        assert!(
            finish["reason"].as_str().unwrap().contains(words),
            "{finish:?}"
        );
    }
}

/// Surface access and allowance are planning inputs, even when the
/// selected seam or link ultimately happens to be the same.
#[test]
fn surface_access_and_allowance_edits_match_an_independent_plan() {
    let (mut dome, _) = parallel(None, false);
    let mut edits = Vec::new();
    for (name, value) in [
        ("finish_leads", json!("auto")),
        ("finish_start", json!([7., -4., 1.])),
        ("finish_end", json!([-4., 2., 3.])),
        ("stock_to_leave_mm", json!(0.15)),
        ("allow_finish_ramps", json!(false)),
    ] {
        edits.push((name, value));
        let job = dome.edited(&edits);
        let (warm, replanned) = dome.replans(&job);
        assert!(replanned, "expected {name} to invalidate the earlier plan");
        if name != "allow_finish_ramps" {
            dome.path(&warm);
        }
        assert!(
            bytes(&warm) == dome.fresh(&job),
            "warm/fresh mismatch after {name}"
        );
        let (again, replanned) = dome.replans(&job);
        assert!(!replanned, "unchanged plan was rebuilt after {name}");
        assert!(bytes(&warm) == bytes(&again));
    }
}

/// An edit of feed, plunge and spindle speed reuses the finish with the new
/// rates. Compare the result with a fresh plan, including contacts and omitted cuts.
#[test]
fn surface_finish_rates_are_written_into_the_plan_they_leave_unchanged() {
    let (mut dome, cold) = parallel(None, false);
    let motion = dome.motion(&cold);
    let (feed, plunge, rpm) = (
        dome.rate(FEED.key()),
        dome.rate(PLUNGE.key()),
        dome.rate(SPINDLE_RPM.key()),
    );
    assert_eq!(dome.rates(&cold, MoveKind::Cut), [feed]);
    assert_eq!(dome.rates(&cold, MoveKind::Ramp), [plunge]);

    let job = dome.edited(&[
        (FEED.key(), json!(feed * 0.9)),
        (PLUNGE.key(), json!(plunge * 0.9)),
        (SPINDLE_RPM.key(), json!(rpm * 0.9)),
    ]);
    let (warm, replanned) = dome.replans(&job);
    assert!(!replanned);
    assert_eq!(dome.intent(&warm), dome.intent(&cold));
    let crate::intent::Target::Surface(goal) = &dome.intent(&warm).target else {
        panic!()
    };
    let crate::intent::SurfaceFinish::Parallel { selection, rows } = &goal.finish else {
        panic!()
    };
    assert_eq!(
        selection.target,
        chipwise_camcore::select::Target::Faces(vec![chipwise_geom::FaceId(6)])
    );
    assert_eq!(rows.stepover_mm, 3.);
    assert_eq!(dome.motion(&warm), motion);
    assert_eq!(dome.rates(&warm, MoveKind::Cut), [feed * 0.9]);
    assert_eq!(dome.rates(&warm, MoveKind::Ramp), [plunge * 0.9]);
    assert_eq!(dome.spindle(&warm), [rpm * 0.9]);
    assert!(
        bytes(&warm) == dome.fresh(&job),
        "differs from a fresh plan"
    );

    let (warm, replanned) = dome.replans(&cold.job);
    assert!(!replanned);
    assert!(
        bytes(&warm) == bytes(&cold),
        "undo differs from the first plan"
    );
}

/// Rates the plan kept equal or apart must stay so. A ramp feed set apart
/// from the plunge rate, which the computed ramp equals, plans again with
/// the same motion; the plunge rate again reuses. The machine limit does not
/// introduce a separate air feed.
#[test]
fn a_surface_finish_is_planned_again_when_its_rates_meet_or_part() {
    let (mut dome, cold) = parallel(None, false);
    let motion = dome.motion(&cold);
    let plunge = dome.rate(PLUNGE.key());
    let machine = machine_feed(&cold);
    assert!(dome.rate(FEED.key()) < machine);
    assert_eq!(dome.rates(&cold, MoveKind::Link), [dome.rate(FEED.key())]);
    for (edit, value, replans) in [
        (RAMP.key(), 0.5 * plunge, true),
        (RAMP.key(), plunge, false),
        (FEED.key(), machine, false),
    ] {
        let (warm, replanned) = dome.replans(&dome.edited(&[(edit, json!(value))]));
        assert_eq!(replanned, replans, "{edit} {value}");
        assert_eq!(dome.motion(&warm), motion, "{edit} {value}");
        let kind = if edit == RAMP.key() {
            MoveKind::Ramp
        } else {
            MoveKind::Cut
        };
        assert_eq!(dome.rates(&warm, kind), [value]);
    }
}

/// A small feed edit leaves the one-way rows and their connections in place.
/// At low feed the linker changes a connection. Undoing and redoing that
/// edit reuses both plans. Changing stepover generates new rows.
#[test]
fn a_feed_edit_plans_a_surface_finish_again_only_across_a_link_choice() {
    let (mut dome, cold) = Dome::new(json!({(STEPOVER.key()): 3.0, "linking": "oneWay"}), false);
    let motion = dome.motion(&cold);
    let feed = dome.rate(FEED.key());
    let (warm, replanned) = dome.replans(&dome.edited(&[(FEED.key(), json!(feed * 0.95))]));
    assert!(!replanned);
    assert_eq!(dome.motion(&warm), motion);

    let (slow, crossed) = [0.1, 0.01, 0.001]
        .into_iter()
        .find_map(|ratio| {
            let slow = dome.edited(&[(FEED.key(), json!(feed * ratio))]);
            let (crossed, replanned) = dome.replans(&slow);
            (replanned && dome.motion(&crossed) != motion).then_some((slow, crossed))
        })
        .expect("lower feed changes a link choice and the plan");
    let (warm, replanned) = dome.replans(&cold.job);
    assert!(!replanned);
    assert!(bytes(&warm) == bytes(&cold));
    let (warm, replanned) = dome.replans(&slow);
    assert!(!replanned);
    assert!(bytes(&warm) == bytes(&crossed));

    let (warm, replanned) = dome.replans(&dome.edited(&[(STEPOVER.key(), json!(2.5))]));
    assert!(replanned);
    assert_ne!(dome.motion(&warm), motion);
}

/// The incoming stock and the rates together. After a facing edit that
/// leaves the same faced top, a feed edit still reuses the finish with the
/// new feed written in. Without the facing the finish meets other stock
/// and plans again, as a fresh plan does.
#[test]
fn a_surface_finish_reuses_its_rates_only_on_stock_its_plan_holds_for() {
    let (mut dome, cold) = parallel(None, true);
    let feed = dome.rate(FEED.key());
    let mut job = dome.edited(&[(FEED.key(), json!(feed * 0.9))]);
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.id == dome.facing)
        .unwrap();
    let stepover = facing.calculated.as_ref().unwrap()[STEPOVER.key()]
        .as_f64()
        .unwrap();
    facing
        .overrides
        .insert(STEPOVER.key().into(), json!(stepover * 0.9));
    let (warm, planned) = dome.plan(&job);
    assert_eq!(planned, [dome.facing.clone()]);
    assert_eq!(dome.rates(&warm, MoveKind::Cut), [feed * 0.9]);
    assert!(
        bytes(&warm) == dome.fresh(&job),
        "differs from a fresh plan"
    );

    for op in &mut job.operations {
        op.enabled &= op.id != dome.facing;
    }
    let (warm, planned) = dome.plan(&job);
    assert_eq!(planned, [dome.finish.clone()]);
    assert_ne!(dome.motion(&warm), dome.motion(&cold));
    assert!(
        bytes(&warm) == dome.fresh(&job),
        "differs from a fresh plan"
    );
}

/// A parallel finish, one band, reuses its plan across a feed edit, and so
/// it does under a feed height, where rapids fed below it run at the
/// plunge rate.
#[test]
fn a_parallel_finish_reuses_its_plan_across_a_feed_edit_under_a_feed_height() {
    let (mut parallel, cold) = parallel(None, false);
    let (feed, plunge) = (parallel.rate(FEED.key()), parallel.rate(PLUNGE.key()));
    assert_eq!(parallel.rates(&cold, MoveKind::Link), [feed]);
    let (_, replanned) = parallel.replans(&parallel.edited(&[(FEED.key(), json!(feed * 0.9))]));
    assert!(!replanned);
    let heights = json!({"feed": {"from": "stockTop", "offset": 2}});
    let (warm, replanned) = parallel.replans(&parallel.edited(&[("heights", heights.clone())]));
    assert!(replanned);
    assert_eq!(parallel.rates(&warm, MoveKind::Link), [plunge, feed]);
    let job = parallel.edited(&[("heights", heights), (FEED.key(), json!(feed * 0.9))]);
    let (warm, replanned) = parallel.replans(&job);
    assert!(!replanned);
    assert_eq!(parallel.rates(&warm, MoveKind::Cut), [feed * 0.9]);
    assert_eq!(parallel.rates(&warm, MoveKind::Link), [plunge, feed * 0.9]);
}

#[test]
fn air_links_follow_the_cutting_feed_across_the_machine_limit() {
    let machine = 5000.0;
    let (mut above, cold) = parallel(Some(1.2 * machine), false);
    assert_eq!(machine_feed(&cold), machine);
    assert_eq!(above.rates(&cold, MoveKind::Link), [1.2 * machine]);
    let job = above.edited(&[(FEED.key(), json!(0.9 * machine))]);
    let (warm, replanned) = above.replans(&job);
    assert!(!replanned);
    assert_eq!(above.rates(&warm, MoveKind::Link), [0.9 * machine]);
    assert!(
        bytes(&warm) == above.fresh(&job),
        "differs from a fresh plan"
    );
}

#[test]
fn crossover_changes_the_selected_rows_and_round_trips_across_warm_edits() {
    let (mut dome, cold) = Dome::new(
        json!({"stepover_mm":3.0,"tool":"bm6","slope_to_deg":14.}),
        false,
    );
    let key = crate::spec::settings::CROSSOVER.native;
    let edited = dome.edited(&[(key, json!(4.0))]);
    let (warm, replanned) = dome.replans(&edited);
    assert!(replanned);
    assert_ne!(dome.motion(&warm), dome.motion(&cold));
    assert!(bytes(&warm) == dome.fresh(&edited));
    let restored = crate::authoring::read_job(&serde_json::to_vec(&edited).unwrap()).unwrap();
    let (reopened, _) = dome.replans(&restored);
    assert_eq!(dome.motion(&reopened), dome.motion(&warm));
    assert_eq!(dome.intent(&reopened), dome.intent(&warm));
    assert!(bytes(&reopened) == dome.fresh(&restored));
    let zero = dome.edited(&[(key, json!(0.))]);
    let (reset, _) = dome.replans(&zero);
    assert_eq!(dome.motion(&reset), dome.motion(&cold));
    let (undo, _) = dome.replans(&cold.job);
    assert!(bytes(&undo) == bytes(&cold));
}
