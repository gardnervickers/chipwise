//! Host-visible objectives precede drafts and travel with the selected candidate.

use super::*;
use chipwise::{
    intent::{MachiningIntent, Target},
    strategy::{
        self, OpInput, OpKind, Pass, Pattern, PatternCtx, PlanChain, PlanError, PlannedOperation,
        Strategy, StrategyError, StrategyInput,
        geom::{Point2, Polyline2},
        link::{EntryStyle, LinkOptions},
        pattern::PassInfo,
        pipeline::{CollisionResponse, MoveFeeds, Projection},
        toolpath::{OpId, ToolId},
    },
};

#[test]
fn proposals_belong_to_their_attempt_and_the_plan_restores_the_retained_one() {
    let engine = Engine::new(EngineOptions::default());
    let mut doc = coupon(PROFILES[0]);
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let seen = Arc::new(Mutex::new(Vec::<MachiningIntent>::new()));
    let events = seen.clone();
    control.intent = Some(Arc::new(move |goal| {
        events.lock().unwrap().push(goal.clone())
    }));
    let drafts = seen.clone();
    control.draft_geometry = Some(Arc::new(move |preview| {
        let events = drafts.lock().unwrap();
        let goal = events.last().unwrap();
        assert_eq!(goal.operation, preview.operation);
        assert!(matches!(goal.target, Target::Facing(_)));
    }));
    let first = engine.plan(&doc, &control).unwrap();
    let proposals = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(
        proposals
            .iter()
            .filter(|event| event.operation == FACE_SIDE)
            .count(),
        2
    );
    let cached = engine.plan(&doc, &control).unwrap();
    assert!(seen.lock().unwrap().is_empty());
    assert!(first.intent(VISE, FACE_TOP).is_none());
    for (setup, op) in [
        (ROTARY, FACE_TOP),
        (ROTARY, FACE_SIDE),
        (ROTARY, ROUGH),
        (VISE, FACE_BOTTOM),
    ] {
        let kept = first.intent(setup, op).unwrap();
        let observed = proposals.iter().rfind(|goal| goal.operation == op).unwrap();
        assert_eq!(observed, kept);
        assert_eq!(Some(kept), cached.intent(setup, op));
        let encoded = serde_json::to_vec(kept).unwrap();
        let restored: MachiningIntent = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(*kept, restored);
        match (&kept.target, &observed.target) {
            (Target::Facing(a), Target::Facing(b)) => assert!(Arc::ptr_eq(a, b)),
            (Target::Roughing(a), Target::Roughing(b)) => {
                assert!(Arc::ptr_eq(a, b));
                assert_eq!(kept.tool, "em6");
                assert!(a.picks.is_none());
                assert!(a.requested_floor < 0.);
            }
            _ => panic!("unexpected goal for {op}"),
        }
    }
    doc.edit(|job| set_index(job, FACE_SIDE, -90.));
    let edited = engine.plan(&doc, &control).unwrap();
    let cold = Engine::new(EngineOptions::default())
        .plan(&doc, &PlanControl::default())
        .unwrap();
    assert_ne!(
        edited.intent(ROTARY, FACE_SIDE),
        first.intent(ROTARY, FACE_SIDE)
    );
    for op in [FACE_TOP, FACE_SIDE, ROUGH] {
        assert_eq!(edited.intent(ROTARY, op), cold.intent(ROTARY, op));
    }
}

#[test]
fn aborting_at_resolution_cannot_publish_a_draft_or_leak_an_observer() {
    let doc = coupon(PROFILES[0]);
    let engine = Engine::new(EngineOptions::default());
    for panic in [false, true] {
        let mut control = PlanControl::default();
        let cancel = control.cancel.clone();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let observed = seen.clone();
        control.intent = Some(Arc::new(move |goal| {
            observed.lock().unwrap().push(goal.operation.clone());
            if panic {
                panic!("abandon at resolution");
            }
            cancel.cancel();
        }));
        control.draft_geometry = Some(Arc::new(|_| panic!("draft after cancellation")));
        control.preview = Some(Arc::new(|_| panic!("preview after cancellation")));
        if panic {
            let error = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine.plan(&doc, &control)
            }))
            .err()
            .unwrap();
            assert_eq!(error.downcast_ref::<&str>(), Some(&"abandon at resolution"));
        } else {
            assert!(matches!(engine.plan(&doc, &control), Err(Error::Canceled)));
        }
        drop(control);
        assert_eq!(Arc::strong_count(&seen), 1);
        assert_eq!(*seen.lock().unwrap(), [FACE_TOP]);
    }
    let retried = engine.plan(&doc, &PlanControl::default()).unwrap();
    let fresh = Engine::new(EngineOptions::default())
        .plan(&doc, &PlanControl::default())
        .unwrap();
    assert_eq!(
        retried.intent(ROTARY, FACE_TOP),
        fresh.intent(ROTARY, FACE_TOP)
    );
    assert_eq!(retried.toolpaths(ROTARY), fresh.toolpaths(ROTARY));
}

/// One deliberately partial witness pass. The target remains the whole face.
struct Strip(f64);
impl Pattern for Strip {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let line = Polyline2::new(vec![Point2::new(-30., 0.), Point2::new(30., 0.)]).unwrap();
        Ok(vec![Pass::chart_polyline(PassInfo::cut(0, self.0), line)])
    }
}

struct SampleFace;
impl Strategy for SampleFace {
    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        let input = input.with_generator(|intent, input, chain| {
            let Target::Facing(face) = &intent.target else {
                panic!()
            };
            let pass = Strip(face.cut_z);
            let mut links = LinkOptions::default();
            links.entry.styles = vec![EntryStyle::FromOutsideStock { max_distance: 40. }];
            let job = OpInput {
                op: OpId(intent.operation.clone()),
                tool: ToolId(intent.tool.clone()),
                chart: &face.frame.chart(),
                policy: &face.frame.policy(),
                pattern: &pass,
                region: None,
                projection: Projection::CheckOnly,
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.,
                depth: face.cut_z,
                feeds: MoveFeeds {
                    cut: 321.,
                    lead: 321.,
                    plunge: 100.,
                    ramp: 180.,
                    link: 321.,
                    retract: 321.,
                    rapid: None,
                },
                clearance_margin: 3.,
                parameters: Default::default(),
            };
            // A replacement owns its motion and output settings. It can choose
            // to keep the authored spindle speed without inheriting evidence.
            let rpm = input
                .operation
                .resolved("spindle_rpm")
                .and_then(|v| v.as_f64())
                .unwrap();
            chain(&job, links).map(|planned| planned.with_spindle_rpm(rpm))
        });
        strategy::builtin(OpKind::Facing).plan(input, chain)
    }
}

#[test]
fn an_external_strategy_can_reuse_resolution_and_supply_its_own_motion() {
    let mut doc = coupon(PROFILES[0]);
    doc.edit(|job| job.operations.truncate(1));
    let builtin = Engine::new(EngineOptions::default())
        .plan(&doc, &PlanControl::default())
        .unwrap();
    let mut registry = strategy::defaults();
    registry.register(OpKind::Facing, SampleFace);
    let mut options = EngineOptions::default();
    options.strategies = Some(Arc::new(registry));
    let replacement = Engine::new(options)
        .plan(&doc, &PlanControl::default())
        .unwrap();
    let goal = builtin.intent(ROTARY, FACE_TOP).unwrap();
    assert_eq!(
        replacement.intent(ROTARY, FACE_TOP),
        Some(goal),
        "{:?}",
        replacement.planned().operation_outcomes
    );
    let [sample] = replacement.toolpaths(ROTARY) else {
        panic!("missing sample")
    };
    assert_eq!(sample.op.0, FACE_TOP);
    assert!(sample.spans.len() < builtin.toolpaths(ROTARY)[0].spans.len());
    let Target::Facing(aim) = &goal.target else {
        panic!()
    };
    let tip = aim
        .frame
        .frame
        .inverse()
        .apply_point(strategy::geom::PointIn::new(sample.bounds().min))
        .into_inner();
    assert!((tip.z - aim.cut_z).abs() < 1e-6);
}
