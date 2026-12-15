//! Mold preview timings from the app's finishing strategy and the shared pipeline.

use std::{sync::Mutex, time::Instant};

use chipwise_camcore::{
    axis::MachineAdmissible,
    link::StandardLinker,
    pipeline::{self, PlanEnv, ProgressSink, Stage},
};
use chipwise_geom::Bvh;

use super::*;
use crate::engine::environment::{assembly, fixture_meshes};
use crate::{SetupFixture, effective_tool_library};

#[test]
#[ignore = "mold preview benchmark"]
fn mold_timing_parallel_vise() {
    mold_preview("parallel_finish", None, true);
}

#[test]
#[ignore = "mold preview benchmark"]
fn mold_timing_parallel_no_fixtures() {
    mold_preview("parallel_finish", None, false);
}

#[test]
#[ignore = "mold preview benchmark"]
fn mold_timing_waterline_vise() {
    mold_preview("waterline_finish", None, true);
}

#[test]
#[ignore = "mold preview benchmark"]
fn mold_timing_waterline_shallow_vise() {
    mold_preview("waterline_finish", Some(-1.25), true);
}

fn mold_preview(kind: &str, floor: Option<f64>, vise: bool) {
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let suggested = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap();
    let mut job = suggested.job.clone();
    let id = add_mold_finish(&mut job, &part, kind);
    let finish = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    if let Some(floor) = floor {
        finish.overrides.insert("floor_z_mm".into(), json!(floor));
    }
    let id = finish.id.clone();
    if !vise {
        job.setups
            .iter_mut()
            .find(|setup| setup.id == finish.setup)
            .unwrap()
            .fixture = Some(SetupFixture::None);
    }
    for op in &mut job.operations {
        op.enabled = op.id == id;
    }

    let mut registry = NextRegistry::default();
    registry.register(kind, TimedFinishing { vise });
    eprintln!("{kind} floor override {floor:?}, vise {vise}");
    let start = Instant::now();
    let preview = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let total = start.elapsed().as_secs_f64();
    let finish = preview
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let floor = &finish.calculated.as_ref().unwrap()["params"]["floor_z_mm"]["value"];
    eprintln!("preview {total:.3} s, floor {floor} mm");
    match registry.plan_operation(&preview, &id) {
        Ok(path) => eprintln!("validated cutting length {:.6} mm", path.cutting_length()),
        Err(error) => eprintln!("{error}"),
    }
}

#[derive(Default)]
pub(super) struct StageTiming(Mutex<Option<(Stage, Instant)>>);

impl StageTiming {
    pub(super) fn advance(&self, next: Option<Stage>) {
        let now = Instant::now();
        let mut previous = self.0.lock().unwrap();
        if previous.map(|(stage, _)| stage) == next {
            return;
        }
        if let Some((stage, start)) = *previous {
            eprintln!("{stage:?} {:.3} s", (now - start).as_secs_f64());
        }
        *previous = next.map(|stage| (stage, now));
    }
}

impl ProgressSink for StageTiming {
    fn report(&self, _: f64, stage: Stage) {
        self.advance(Some(stage));
    }
}

struct TimedFinishing {
    vise: bool,
}

impl NextPlanner for TimedFinishing {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let operation = input.operation;
        let geometry = ProgramGeometry::new(input.part, input.job().raw()).unwrap();
        let library = import_library(&effective_tool_library(input.job().raw()).unwrap()).unwrap();
        let setup = setup_mount(input.resolved_setup).unwrap();
        let fixtures = fixture_meshes(input.resolved_setup, &[operation.id()]).unwrap();
        assert_eq!(fixtures.len(), if self.vise { 2 } else { 0 });
        let fixtures: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();

        next_surface::FinishingPlanner.plan(input, &|op, options| {
            // Mirror the production chain's environment with a progress sink.
            let tool = environment::tool_definition(&library, operation.raw(), &op.tool.0).unwrap();
            let assembly = assembly(&library, &tool).unwrap();
            let mut setup = setup.clone();
            if let Some(gauge) = tool.assembly_gauge_length(library.holder_for(&tool)) {
                setup.gauge_lengths.insert(tool.id, gauge);
            }
            let scene = chain::clearance_scene(&geometry.part, &fixtures, op.allowance).unwrap();
            let timing = StageTiming::default();
            let mut env = PlanEnv {
                part: &geometry.part,
                part_bvh: &Bvh::new(&geometry.part),
                scene: &scene,
                pose_obstacles: None,
                assembly: &assembly,
                admissible: &MachineAdmissible {
                    model: &geometry.machine,
                    setup: &setup,
                },
                tolerance: geometry.tolerance,
                stock: Some(&geometry.stock),
                cancellation: Default::default(),
                progress: Some(&timing),
            };
            let linker = StandardLinker::new(options, Some(&geometry.stock));
            let start = Instant::now();
            let result = pipeline::plan(op, &mut env, &linker);
            timing.advance(None);
            eprintln!("pipeline {:.3} s", start.elapsed().as_secs_f64());
            let path = result.map_err(|error| NextPlanError::Strategy {
                operation: operation.id().to_owned(),
                stage: format!("{:?}", error.stage),
                location: None,
                message: error.to_string(),
            })?;
            Ok(PlannedOperation::linked(path, op.allowance).with_spindle_rpm(10_000.0))
        })
    }
}
