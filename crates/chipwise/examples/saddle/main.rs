//! Compare finishing patterns against a known two-patch saddle after NC replay.
//! cargo run --profile quick -p chipwise --example saddle
//!
//! Use -- --shortlist for bounded selection or -- --search-all for its oracle.
//! Add -- --compare to compare finishing on both parts at 5 and 10 µm.
mod comparison;
mod direction;
mod lobe;
mod probe;
mod search;
mod study;
use comparison::{Coupon, Trial};
use direction::Frame;
mod engagement;
mod envelope;
mod geometry;
mod reference;
mod relief;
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
    Adaptive,
    Directed(Frame, bool),
    TightUniform,
    UniformIntervals(u32),
    Scallop,
}
use Raster::*;

// For these coupons and this setup, locate rows by the desired contact
// point instead of the ball center. Only XY comes from the STEP face normal.
// The production mesh locator still decides the tip height and clearance.
fn edge_rows(
    ctx: &PatternCtx<'_>,
    faces: &[FreeformFace<'_>],
    rows: &[f64],
    frame: Frame,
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
    rows.iter()
        .enumerate()
        .map(|(row, &y)| {
            let points = (0..=20)
                .map(|i| {
                    let x = (-5. + 0.5 * f64::from(i)) * if row % 2 == 0 { 1. } else { -1. };
                    let [x, y] = frame.xy(x, y);
                    if faces.is_empty() {
                        return Ok(Point3::new(x, y, -2.));
                    };
                    let hit = comparison::project(faces, x, y).map_err(|err| {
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
                info: PassInfo::cut(row as u32, ctx.depth),
                path: Polyline3::new(points).map_err(|_| invalid("invalid saddle guide"))?,
                projection: None,
            })
        })
        .collect()
}
enum Guides<'a> {
    Diagonal(f64),
    Edges(Vec<FreeformFace<'a>>, &'a [f64], Frame),
}
impl Pattern for Guides<'_> {
    fn requires_containment_overlap(&self) -> bool {
        true
    }
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let pitch = match self {
            Self::Edges(faces, rows, frame) => return edge_rows(ctx, faces, rows, *frame),
            Self::Diagonal(pitch) => *pitch,
        };
        // At the origin the positive principal direction is (1,1).
        ParallelLines {
            angle: std::f64::consts::FRAC_PI_4,
            stepover: pitch,
            direction: LineDirection::Zigzag,
            extend: 0.0,
        }
        .generate(ctx)
    }
}
impl Strategy for Trial {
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
        let guides = match self.raster {
            Standard | Scallop => {
                return strategy::builtin(if self.raster == Scallop {
                    OpKind::ScallopFinish
                } else {
                    KIND
                })
                .plan(input, chain);
            }
            Diagonal => Guides::Diagonal(self.pitch),
            EdgeRows => Guides::Edges(Vec::new(), &self.rows, Frame::X),
            NormalOffset | Adaptive | Directed(..) | TightUniform | UniformIntervals(_) => {
                Guides::Edges(
                    self.coupon
                        .faces()
                        .iter()
                        .copied()
                        .map(face)
                        .collect::<Result<_, _>>()?,
                    &self.rows,
                    self.raster.frame(),
                )
            }
        };
        strategy::builtin(KIND).plan(input, &|op, links| {
            chain(&op.with_pattern(&guides).as_input(), links)
        })
    }
}

fn run(
    part: &Part,
    machine: &str,
    tool: &str,
    raster: Raster,
    coupon: Coupon,
    target: Option<f64>,
) -> Result<Value, Box<dyn Error>> {
    edited(
        prepare(part, machine, tool, raster, coupon, target, None)?,
        part,
    )
}

fn edited(mut candidate: Candidate<'_>, part: &Part) -> Result<Value, Box<dyn Error>> {
    candidate
        .doc
        .edit(|job| job.step.filename = "renamed.step".into());
    let start = Instant::now();
    candidate.plan = candidate
        .engine
        .plan(&candidate.doc, &PlanControl::default())?;
    measure(
        candidate,
        part,
        Some(Edit {
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.,
        }),
    )
}

struct Edit {
    elapsed_ms: f64,
}

struct Candidate<'a> {
    capture: Option<probe::Capture>,
    engine: Engine,
    doc: Document,
    plan: chipwise::Plan,
    machine: &'a str,
    tool: &'a str,
    trial: Trial,
    expected_radius: f64,
    settings: Value,
    spacing_ms: f64,
    cold_ms: f64,
}

fn prepare<'a>(
    part: &Part,
    machine: &'a str,
    tool: &'a str,
    raster: Raster,
    coupon: Coupon,
    target: Option<f64>,
    capture: Option<probe::Capture>,
) -> Result<Candidate<'a>, Box<dyn Error>> {
    let start = Instant::now();
    let expected_radius = match tool {
        "bm3" => 1.5,
        "bm6" => 3.,
        _ => return Err("unknown tool".into()),
    };
    let trial = Trial::new(part, coupon, raster, expected_radius, target)?;
    let spacing_ms = start.elapsed().as_secs_f64() * 1000.;
    let (kind, mut settings) = if raster == Scallop {
        (
            OpKind::ScallopFinish,
            json!({"tool":tool,"max_cusp_height_mm":target}),
        )
    } else {
        (
            KIND,
            json!({"tool":tool,"stepover_mm":trial.pitch,"pass_angle_deg":0.0}),
        )
    };
    if target.is_some() {
        // Fixed simulation inputs per cutter, shared by every strategy. The
        // catalog otherwise suggests different feeds for different patterns.
        let (feed, plunge) = if tool == "bm6" {
            (590., 40.)
        } else {
            (235., 20.)
        };
        settings["feed_mm_min"] = json!(feed);
        settings["plunge_mm_min"] = json!(plunge);
        settings["ramp_mm_min"] = json!(plunge);
        settings["spindle_rpm"] = json!(4000.);
    }
    let mut job: Job = serde_json::from_value(json!({
        "machine":machine,"material":"aluminum","workholding":"none",
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.},
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":kind.as_str(),
          "enabled":true,"targets":{"faces":coupon.faces()},"overrides":settings}]
    }))?;
    if let Some(capture) = &capture {
        capture.configure(&mut job)?;
    }
    let doc = Document::new(part.clone(), job);
    let mut opts = EngineOptions::default();
    if let Some(capture) = &capture {
        let mut registry = strategy::defaults();
        registry.register(
            kind,
            probe::Observed {
                trial: trial.clone(),
                capture: capture.clone(),
                radius: expected_radius,
                top: part.bounds().max[2],
            },
        );
        opts.strategies = Some(Arc::new(registry));
    } else if !matches!(raster, Standard | Scallop) {
        let mut registry = strategy::defaults();
        registry.register(KIND, trial.clone());
        opts.strategies = Some(Arc::new(registry));
    }
    let engine = Engine::new(opts);
    let start = Instant::now();
    let cold = engine.plan(&doc, &PlanControl::default())?;
    let cold_ms = start.elapsed().as_secs_f64() * 1000.;
    if cold.toolpaths("top").is_empty() {
        return Err(format!(
            "empty path {:?} {:?}",
            cold.warnings(),
            cold.planned().operation_outcomes
        )
        .into());
    }
    Ok(Candidate {
        capture,
        engine,
        doc,
        plan: cold,
        machine,
        tool,
        trial,
        expected_radius,
        settings,
        spacing_ms,
        cold_ms,
    })
}
// The original benchmark measures an edit and collects diagnostics at three
// resolutions. Search checks the original plan at the finest resolution only.
fn measure(
    candidate: Candidate<'_>,
    part: &Part,
    edit: Option<Edit>,
) -> Result<Value, Box<dyn Error>> {
    let Candidate {
        capture,
        engine,
        doc,
        plan,
        machine,
        tool,
        trial,
        expected_radius,
        settings,
        spacing_ms,
        cold_ms,
    } = candidate;
    let Trial {
        target,
        coupon,
        raster,
        ..
    } = trial;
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
    if (radius - expected_radius).abs() > 1e-8 {
        return Err("tool radius changed".into());
    }
    // Posted links can be untagged feed moves at the travel rate. Check the
    // peak on NC lines where replay actually attributed material removal.
    let removed = setup.stock().removed_volume_by_line();
    let feed = setup
        .motion()
        .moves
        .iter()
        .filter(|m| m.tool.is_some() && !m.is_non_cutting())
        .filter(|m| removed.get(&m.line).is_some_and(|volume| *volume > 0.0))
        .filter_map(|m| match m.feed {
            Some(chipwise_sim::motion::Feed::PerMin(f)) => Some(f),
            _ => None,
        })
        .max_by(f64::total_cmp);
    if target.is_some() && feed != settings["feed_mm_min"].as_f64() {
        return Err(format!(
            "posted peak feed {feed:?} differs from requested feed {}",
            settings["feed_mm_min"]
        )
        .into());
    }
    let cutting_mm: f64 = plan
        .toolpaths("top")
        .iter()
        .map(|p| p.cutting_length())
        .sum();
    let slow_feed_s: f64 = setup
        .motion()
        .moves
        .iter()
        .filter(|m| matches!(m.feed,Some(chipwise_sim::motion::Feed::PerMin(f)) if Some(f)<feed))
        .map(|m| m.t1 - m.t0)
        .sum();
    let Some(edit) = edit else {
        let fine = reference::measure(setup, radius, 0.125, &trial, part.bounds().max[2])?;
        return Ok(
            json!({"target_mm":target,"machine_s":setup.replay().machine_total,"fine":fine}),
        );
    };
    let stock = engagement::measure(setup, radius);
    let mut surface = vec![
        reference::measure(setup, radius, 0.5, &trial, part.bounds().max[2])?,
        reference::measure(setup, radius, 0.25, &trial, part.bounds().max[2])?,
    ];
    if target.is_some() {
        surface.push(reference::measure(
            setup,
            radius,
            0.125,
            &trial,
            part.bounds().max[2],
        )?);
    }
    let mut result = json!({
        "cutting_mm":cutting_mm,"peak_feed_mm_min":feed,"settings":settings,
        "coupon":format!("{coupon:?}"),"target_mm":target,"pitch_mm":trial.pitch,
        "slow_feed_s":slow_feed_s,"rows_y_mm":trial.rows,"spacing_ms":spacing_ms,"blank_top":part.bounds().max[2],
        "machine":machine, "tool":tool, "raster":format!("{raster:?}"),
        "replay_s":setup.motion().total, "cold_ms":cold_ms,"edit_ms":edit.elapsed_ms,
        "machine_s":setup.replay().machine_total, "moves":setup.motion().moves.len(),
        "files":post.files.len(),"stock":stock,"surface":surface,"radius_mm":radius
    });
    if let Some(capture) = capture {
        result["probe"] = capture.diagnostics(
            part,
            &plan,
            setup,
            &trial,
            feed.ok_or("no measured peak feed")?,
            &result["surface"][2],
        )?;
    }
    Ok(result)
}

#[allow(dead_code)]
fn main() -> Result<(), Box<dyn Error>> {
    match std::env::args().nth(1).as_deref() {
        Some("--probe") => return probe::run(std::env::args().skip(2)),
        Some("--lobe") => return lobe::run(std::env::args().skip(2)),
        Some("--study") => return study::run(false),
        Some("--live-study") => return study::run(true),
        Some("--capture") => return study::capture(),
        Some("--geometry-six") => return geometry::compare(search::Policy::Six),
        Some("--geometry-axial") => return geometry::compare(search::Policy::Axial),
        Some("--geometry-diverse") => return geometry::compare(search::Policy::Diverse),
        Some("--geometry") => return geometry::compare(search::Policy::Geometry),
        Some("--geometry-all") => return geometry::compare(search::Policy::Exhaustive),
        Some("--shortlist") => return search::compare(false),
        Some("--search-all") => return search::compare(true),
        _ => {}
    }
    if std::env::args().nth(1).as_deref() == Some("--directions") {
        return direction::compare();
    }
    if std::env::args().nth(1).as_deref() == Some("--compare") {
        return comparison::compare();
    }
    let part = Part::from_step(STEP)?;

    for machine in ["generic-tcp-trunnion", "pm728vt", "generic-vmc-linuxcnc"] {
        for tool in ["bm3", "bm6"] {
            for raster in [Standard, Diagonal, EdgeRows, NormalOffset] {
                println!(
                    "{}",
                    run(&part, machine, tool, raster, Coupon::Saddle, None)?
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn normal_offset_reaches_the_low_corners_on_both_grids() {
    let part = Part::from_step(STEP).unwrap();
    let control = run(&part, "pm728vt", "bm6", EdgeRows, Coupon::Saddle, None).unwrap();
    let offset = run(&part, "pm728vt", "bm6", NormalOffset, Coupon::Saddle, None).unwrap();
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
