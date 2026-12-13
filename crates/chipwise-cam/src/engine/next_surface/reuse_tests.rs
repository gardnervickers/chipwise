//! Surface finishing plans reused across edits of the rates they only write
//! out (#595), on the dome coupon at a coarse finish tolerance and wide
//! stepover, so that each plan takes about half a second.

use serde_json::{Value, json};

use crate::{
    Job, OperationPlanningSource, Part, Planned, Planner, analyse_step,
    engine::{
        NextRegistry,
        spec::{
            OpKind,
            params::{CROSSOVER_SLOPE, FEED, PLUNGE, RAMP, SPINDLE_RPM, STEPOVER},
        },
        verify_read_reuse_for_test,
    },
};
use chipwise_toolpath::{Feed, MachineEvent, MoveKind, Span, Toolpath};

/// The dome, finished by one added toolpath of `kind` on the faces and
/// setup of the suggested surface finish, after the suggested facing when
/// `faced`.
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
    fn new(kind: &str, overrides: Value, faced: bool) -> (Self, Planned) {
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
        let suggested = job
            .operations
            .iter()
            .find(|operation| operation.kind == OpKind::ParallelFinish)
            .expect("the job should include a surface finish");
        let setup = suggested.setup.clone();
        let targets = suggested.targets.clone().unwrap_or_default();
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
        let Value::Object(overrides) = overrides else {
            unreachable!()
        };
        let finish = job
            .add_operation(kind, &setup, targets, None, overrides)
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
        verify_read_reuse_for_test(true);
        let plan = self.planner.plan_preview(&self.part, job.clone());
        verify_read_reuse_for_test(false);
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

    /// Cut passes at one height, the steep band's levels, and across
    /// heights, the shallow band's rows.
    fn bands(&self, plan: &Planned) -> (usize, usize) {
        let mut passes = std::collections::BTreeMap::<u32, (f64, f64)>::new();
        for span in &self.path(plan).spans {
            let Span::ConstantAxis { moves, .. } = span else {
                continue;
            };
            for step in moves.iter().filter(|step| step.kind == MoveKind::Cut) {
                let Some(pass) = step.tag.pass else { continue };
                let range = passes.entry(pass).or_insert((f64::MAX, f64::MIN));
                for z in [step.curve.start().z, step.curve.end().z] {
                    *range = (range.0.min(z), range.1.max(z));
                }
            }
        }
        let levels = passes
            .values()
            .filter(|(low, high)| high - low < 1e-9)
            .count();
        (levels, passes.len() - levels)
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

/// A steep and shallow finish on the dome with both bands: levels down the
/// cap's sides steeper than 17.5 degrees and rows over its top below 22.5.
fn steep_and_shallow(feed: Option<f64>, faced: bool) -> (Dome, Planned) {
    let mut overrides = json!({(CROSSOVER_SLOPE.key()): 20.0, (STEPOVER.key()): 3.0});
    if let Some(feed) = feed {
        overrides[FEED.key()] = json!(feed);
    }
    Dome::new("steepShallow", overrides, faced)
}

/// The rates a steep and shallow finish only writes out are stamped: an
/// edit of the feed, plunge and spindle speed reuses both joined bands with
/// the new rates written in, and plans what a fresh plan does. Every reuse
/// is checked against a fresh plan of the finish, its contacts and omitted
/// cuts included.
#[test]
fn surface_finish_rates_are_written_into_the_plan_they_leave_unchanged() {
    let (mut dome, cold) = steep_and_shallow(None, false);
    let (levels, rows) = dome.bands(&cold);
    assert!(levels > 0 && rows > 0, "{levels} levels, {rows} rows");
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
/// the same motion; the plunge rate again reuses. A feed at the machine's
/// limit joins the rate the linker raises proved air links to, and plans
/// again with the same motion.
#[test]
fn a_surface_finish_is_planned_again_when_its_rates_meet_or_part() {
    let (mut dome, cold) = steep_and_shallow(None, false);
    let motion = dome.motion(&cold);
    let plunge = dome.rate(PLUNGE.key());
    let machine = machine_feed(&cold);
    assert!(dome.rate(FEED.key()) < machine);
    assert_eq!(dome.rates(&cold, MoveKind::Link), [machine]);
    for (edit, value, replans) in [
        (RAMP.key(), 0.5 * plunge, true),
        (RAMP.key(), plunge, false),
        (FEED.key(), machine, true),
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

/// A feed edit plans a steep and shallow finish again only where a link
/// choice made with the feed comes out differently. On the dome one does
/// between 0.15 and 0.1 of the calculated feed: at 0.15 the plan is reused
/// unmoved, at 0.1 it is planned again and moves. Undoing the edit and
/// making it again plans nothing. A stepover edit plans again.
#[test]
fn a_feed_edit_plans_a_surface_finish_again_only_across_a_link_choice() {
    let (mut dome, cold) = steep_and_shallow(None, false);
    let motion = dome.motion(&cold);
    let feed = dome.rate(FEED.key());
    let (warm, replanned) = dome.replans(&dome.edited(&[(FEED.key(), json!(feed * 0.15))]));
    assert!(!replanned);
    assert_eq!(dome.motion(&warm), motion);

    let slow = dome.edited(&[(FEED.key(), json!(feed * 0.1))]);
    let (crossed, replanned) = dome.replans(&slow);
    assert!(replanned);
    assert_ne!(dome.motion(&crossed), motion);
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
    let (mut dome, cold) = steep_and_shallow(None, true);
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
    let (mut parallel, cold) = Dome::new("parallel", json!({(STEPOVER.key()): 3.0}), false);
    let machine = machine_feed(&cold);
    let (feed, plunge) = (parallel.rate(FEED.key()), parallel.rate(PLUNGE.key()));
    let (_, replanned) = parallel.replans(&parallel.edited(&[(FEED.key(), json!(feed * 0.9))]));
    assert!(!replanned);
    let heights = json!({"feed": {"from": "stockTop", "offset": 2}});
    let (warm, replanned) = parallel.replans(&parallel.edited(&[("heights", heights.clone())]));
    assert!(replanned);
    assert_eq!(parallel.rates(&warm, MoveKind::Link), [plunge, machine]);
    let job = parallel.edited(&[("heights", heights), (FEED.key(), json!(feed * 0.9))]);
    let (warm, replanned) = parallel.replans(&job);
    assert!(!replanned);
    assert_eq!(parallel.rates(&warm, MoveKind::Cut), [feed * 0.9]);
    assert_eq!(parallel.rates(&warm, MoveKind::Link), [plunge, machine]);
}

/// A steep and shallow finish planned at a feed over the machine's limit
/// keeps its links at the feed, so an edit below the limit, where the
/// linker raises proved air links to it, plans again, as a fresh plan does.
#[test]
fn a_surface_finish_planned_over_the_machine_feed_is_planned_again_under_it() {
    let machine = 5000.0;
    let (mut above, cold) = steep_and_shallow(Some(1.2 * machine), false);
    assert_eq!(machine_feed(&cold), machine);
    assert_eq!(above.rates(&cold, MoveKind::Link), [1.2 * machine]);
    let job = above.edited(&[(FEED.key(), json!(0.9 * machine))]);
    let (warm, replanned) = above.replans(&job);
    assert!(replanned);
    assert_eq!(above.rates(&warm, MoveKind::Link), [machine]);
    assert!(
        bytes(&warm) == above.fresh(&job),
        "differs from a fresh plan"
    );
}
