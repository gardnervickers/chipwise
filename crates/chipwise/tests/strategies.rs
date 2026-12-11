//! A downstream host changes facing row order without building a CAM adapter.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    strategy::{
        self, OpKind, Pass, Pattern, PatternCtx, PlanChain, PlanError, PlannedOperation, Strategy,
        StrategyError, StrategyInput,
    },
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct OtherSide<'a>(&'a dyn Pattern);

impl Pattern for OtherSide<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut rows = self.0.generate(ctx)?;
        // Start on the opposite edge without changing the order of levels.
        for level in rows.chunk_by_mut(|a, b| a.info().depth == b.info().depth) {
            level.reverse();
        }
        Ok(rows)
    }
}

struct FaceFromOtherSide(Arc<AtomicUsize>);

impl Strategy for FaceFromOtherSide {
    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        strategy::builtin(OpKind::Facing).plan(input, &|op, links| {
            chain(&op.with_pattern(&OtherSide(op.pattern)).as_input(), links)
        })
    }
}

fn run(engine: &Engine, doc: &Document, keep: bool) -> (String, Vec<String>) {
    let mut control = PlanControl::default();
    control.keep_final_stock = keep;
    let plan = engine.plan(doc, &control).unwrap();
    assert_eq!(plan.final_stock().is_some(), keep);
    let verification = engine.verify(doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .post(doc, &plan, &verification, &Default::default())
        .unwrap();
    assert_eq!(posted.files.len(), 1);
    (
        posted.files[0].text.clone(),
        verification.findings().map(|f| f.id()).collect(),
    )
}

#[test]
fn facing_pattern_is_local_to_each_engine() {
    let calls = Arc::new(AtomicUsize::new(0));
    let custom = || {
        let mut strategies = strategy::defaults();
        strategies.register(OpKind::Facing, FaceFromOtherSide(calls.clone()));
        let mut options = EngineOptions::default();
        options.strategies = Some(Arc::new(strategies));
        Engine::new(options)
    };
    let normal = Engine::new(EngineOptions::default());
    let other = custom();
    let job: Job = serde_json::from_value(serde_json::json!({
        "machine":"pm728vt", "material":"aluminum", "workholding":"none", "plan_every_face":false,
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing",
          "enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
    })).unwrap();
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut doc = Document::new(part, job);
    let baseline = run(&normal, &doc, false);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let alternate = run(&other, &doc, false);
    assert_ne!(baseline.0, alternate.0);
    let first = calls.load(Ordering::Relaxed);
    assert!(first > 0);
    doc.edit(|job| job.step.filename = "renamed.step".into());
    assert_eq!(run(&other, &doc, true), alternate);
    assert!(calls.load(Ordering::Relaxed) > first);
    assert_eq!(run(&normal, &doc, true), baseline);
    assert_eq!(run(&custom(), &doc, true), alternate);
}
