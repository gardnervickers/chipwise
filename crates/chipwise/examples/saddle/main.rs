//! Compare finishing patterns against a known two-patch saddle after NC replay.
//! cargo run --profile quick -p chipwise --example saddle

mod engagement;
mod reference;
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    freeform::{FaceId, FreeformFace},
    strategy::{
        self, OpKind, Pass, Pattern, PatternCtx, PlanChain, PlanError, PlannedOperation, Strategy,
        StrategyError, StrategyInput,
    },
};
use chipwise_camcore::{
    pattern::{LineDirection, ParallelLines, PassInfo},
    pipeline::{PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Point3, Polyline3};
use serde_json::{Value, json};
use std::{error::Error, sync::Arc, time::Instant};

const STEP: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/saddle.step");
const KIND: OpKind = OpKind::ParallelFinish;
const PITCH: f64 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Raster {
    Standard,
    Diagonal,
    EdgeRows,
    NormalOffset,
}
use Raster::*;

// For this specific saddle and setup, locate rows by the desired contact
// point instead of the ball center. Only XY comes from the STEP face normal.
// The production mesh locator still decides the tip height and clearance.
fn edge_rows(
    ctx: &PatternCtx<'_>,
    faces: Option<&[FreeformFace<'_>; 2]>,
) -> Result<Vec<Pass>, PlanError> {
    let invalid = |msg| {
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            msg,
        )
    };
    let CutterShape::Ball { diameter } = ctx.cutter.shape() else {
        return Err(invalid("expected a ball tool"));
    };
    let reach = *diameter / 2.;
    let count = (10.0 / PITCH).ceil() as u32;
    (0..=count)
        .map(|row| {
            let y = -5. + 10. * f64::from(row) / f64::from(count);
            let points = (0..=20)
                .map(|i| {
                    let x = (-5. + 0.5 * f64::from(i)) * if row % 2 == 0 { 1. } else { -1. };
                    let Some(faces) = faces else {
                        return Ok(Point3::new(x, y, -2.));
                    };
                    // The two STEP patches meet at x=0. Use the left face on
                    // the seam. Refuse a missed station instead of inventing a normal.
                    let face = &faces[usize::from(x > 0.)];
                    let hit = face.project([x, y, 2.], [0., 0., -1.], 4.).map_err(|err| {
                        PlanError::new(
                            ctx.op,
                            Stage::Pattern,
                            Some(Point3::new(x, y, 2.)),
                            PlanErrorKind::InvalidInput,
                            err.to_string(),
                        )
                    })?;
                    let [nx, ny, _] = hit.normal;
                    Ok(Point3::new(x + nx * reach, y + ny * reach, -2.))
                })
                .collect::<Result<Vec<_>, PlanError>>()?;
            Ok(Pass::Guide {
                info: PassInfo::cut(row, ctx.depth),
                path: Polyline3::new(points).map_err(|_| invalid("invalid saddle guide"))?,
                projection: None,
            })
        })
        .collect()
}
enum Guides<'a> {
    Diagonal,
    Edges(Option<[FreeformFace<'a>; 2]>),
}
impl Pattern for Guides<'_> {
    fn requires_containment_overlap(&self) -> bool {
        true
    }
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        if let Self::Edges(faces) = self {
            return edge_rows(ctx, faces.as_ref());
        }
        // At the origin the positive principal direction is (1,1).
        ParallelLines {
            angle: std::f64::consts::FRAC_PI_4,
            stepover: PITCH,
            direction: LineDirection::Zigzag,
            extend: 0.0,
        }
        .generate(ctx)
    }
}
impl Strategy for Raster {
    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        let face = |i| {
            input
                .part
                .freeform_face(FaceId(i))
                .map_err(|error| StrategyError::Input {
                    operation: input.operation.id().to_owned(),
                    message: error.to_string(),
                })
        };
        let guides = match self {
            Standard => return strategy::builtin(KIND).plan(input, chain),
            Diagonal => Guides::Diagonal,
            EdgeRows => Guides::Edges(None),
            NormalOffset => Guides::Edges(Some([face(0)?, face(1)?])),
        };
        strategy::builtin(KIND).plan(input, &|op, links| {
            chain(&op.with_pattern(&guides).as_input(), links)
        })
    }
}

fn run(part: &Part, machine: &str, tool: &str, raster: Raster) -> Result<Value, Box<dyn Error>> {
    let job: Job = serde_json::from_value(json!({
        "machine":machine,"material":"aluminum","workholding":"none","plan_every_face":false,
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.},
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":KIND.as_str(),
          "enabled":true,"targets":{"faces":[0,1]},"overrides":{"tool":tool,"stepover_mm":PITCH,"pass_angle_deg":0.0}}]
    }))?;
    let mut doc = Document::new(part.clone(), job);
    let mut opts = EngineOptions::default();
    if raster != Standard {
        let mut registry = strategy::defaults();
        registry.register(KIND, raster);
        opts.strategies = Some(Arc::new(registry));
    }
    let engine = Engine::new(opts);
    let start = Instant::now();
    let cold = engine.plan(&doc, &PlanControl::default())?;
    let cold_ms = start.elapsed().as_secs_f64() * 1000.;
    if cold.toolpaths("top").is_empty() {
        return Err(format!("empty path {:?}", cold.warnings()).into());
    }
    doc.edit(|job| job.step.filename = "renamed.step".into());
    let start = Instant::now();
    let plan = engine.plan(&doc, &PlanControl::default())?;
    let edit_ms = start.elapsed().as_secs_f64() * 1000.;
    let verification = engine.verify(&doc, &plan, &Default::default())?;
    let [setup] = verification.setups() else {
        return Err("expected one setup".into());
    };
    if !setup.posted() || !setup.stock_chain_complete() {
        return Err(format!(
            "incomplete replay {:?}",
            verification
                .findings()
                .map(|f| f.text())
                .collect::<Vec<_>>()
        )
        .into());
    }
    let post = engine.post(&doc, &plan, &verification, &Default::default())?;
    let [ball] = setup.replay().tools.as_slice() else {
        return Err("expected a single ball tool".into());
    };
    let radius = ball.diameter * 0.5;
    if post.files.len() != 1 || post.files[0].text.is_empty() {
        return Err("expected one released program".into());
    }
    for fraction in [0.25_f64, 0.5, 0.75] {
        let rho = ball
            .revolved
            .profile()
            .radius_at(radius * fraction)
            .ok_or("missing tool profile")?;
        if (rho - radius * (fraction * (2. - fraction)).sqrt()).abs() > 1e-6 {
            return Err("reference requires a ball nose".into());
        }
    }
    let stock = engagement::measure(setup, radius);
    let surface = [
        reference::measure(setup, radius, 0.5)?,
        reference::measure(setup, radius, 0.25)?,
    ];
    Ok(json!({
        "machine":machine, "tool":tool, "raster":format!("{raster:?}"),
        "replay_s":setup.motion().total, "cold_ms":cold_ms,"edit_ms":edit_ms,
        "machine_s":setup.replay().machine_total, "moves":setup.motion().moves.len(),
        "files":post.files.len(),"stock":stock,"surface":surface,"radius_mm":radius
    }))
}

#[allow(dead_code)]
fn main() -> Result<(), Box<dyn Error>> {
    let part = Part::from_step(STEP)?;

    for machine in ["generic-tcp-trunnion", "pm728vt", "generic-vmc-linuxcnc"] {
        for tool in ["bm3", "bm6"] {
            for raster in [Standard, Diagonal, EdgeRows, NormalOffset] {
                println!("{}", run(&part, machine, tool, raster)?);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn normal_offset_reaches_the_low_corners_on_both_grids() {
    let part = Part::from_step(STEP).unwrap();
    let control = run(&part, "pm728vt", "bm6", EdgeRows).unwrap();
    let offset = run(&part, "pm728vt", "bm6", NormalOffset).unwrap();
    for result in [&control, &offset] {
        assert!(result["stock"]["engagement_pose_samples"].as_u64().unwrap() > 0);
        assert!(result["machine_s"].as_f64().unwrap() > 0.);
        assert_eq!(result["radius_mm"], 3.);
    }
    for spacing in 0..2 {
        for phase in 0..2 {
            let grid = &offset["surface"][spacing]["grids"][phase];
            assert_eq!(grid["area_over_50um_mm2"], 0.0);
            assert_eq!(grid["max_gouge_mm"], 0.0);
            assert!(
                grid["max_excess_mm"].as_f64().unwrap()
                    < control["surface"][spacing]["grids"][phase]["max_excess_mm"]
                        .as_f64()
                        .unwrap()
            );
        }
    }
}
