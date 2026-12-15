//! Flank finishing between paired rulings in the part frame.

mod geometry;
mod positioning;

use std::sync::Mutex;

use chipwise_camcore::{
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, Linked, Linker, OpInput, PlanEnv, PlanError, PlanErrorKind, PlanOptions,
        PlanStats, Stage, plan_with_stats,
    },
};
use chipwise_geom::{FaceId, Point3, Unit3};
use chipwise_toolpath::{OpId, Toolpath};
use serde::Serialize;

/// Source of the swarf wall.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SwarfInput {
    /// Derive rulings from the selected faces. A whole-part target requests every face.
    Faces {
        /// A part-frame direction pointing from the lower edge toward the spindle.
        /// It disambiguates open trims and orients the analytic rulings.
        toward_spindle: Unit3,
    },
    /// Pair part-frame polylines by normalized arc length.
    Guides {
        /// Guide at the tip end of the rulings, in millimetres.
        lower: Vec<Point3>,
        /// Guide at the spindle end of the rulings, in millimetres.
        upper: Vec<Point3>,
    },
    /// Pair guides in their authored directions, with optional physical station anchors.
    PairedGuides {
        /// Guide at the tip end of the rulings, in millimetres.
        lower: Vec<Point3>,
        /// Guide at the spindle end of the rulings, in millimetres.
        upper: Vec<Point3>,
        /// How stations on the two guides correspond.
        synchronization: SwarfSynchronization,
    },
}

/// Station correspondence for an independently directed guide pair.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum SwarfSynchronization {
    /// Pair equal fractions measured from the two authored starts.
    #[default]
    Directed,
    /// Match the given physical pairs in forward order. An open pair also
    /// matches its endpoints. For closed rails the first pair is the seam.
    Manual {
        /// Ordered pairs of part-frame points, in millimetres.
        pairs: Vec<SwarfStationPair>,
    },
}

/// A physical station on each directed rail.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarfStationPair {
    /// Point on the tip-end guide.
    pub lower: Point3,
    /// Point on the spindle-end guide.
    pub upper: Point3,
}

/// Travel direction for a clockwise spindle viewed from the spindle end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SwarfDirection {
    /// Keep retained material on the right.
    #[default]
    Climb,
    /// Keep retained material on the left.
    Conventional,
}

/// Tuning controls for swarf. Set radial stock-to-leave through [OpInput::allowance].
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SwarfOptions {
    /// Maximum distance between a straight ruling and the selected mesh, in mm.
    pub near_ruled_tolerance_mm: f64,
    /// Maximum guide and tool-tip segment length, in mm.
    pub max_segment_mm: f64,
    /// Largest refined axis turn per millimetre of guide travel.
    pub max_fanning_deg_per_mm: f64,
    /// Maximum deviation from the profile-adjusted ruling axis in degrees.
    /// Zero preserves the two-point pose for comparison.
    pub max_tilt_deg: f64,
    /// Axial step-down in mm. None requires the wall to fit in one pass.
    pub axial_step_mm: Option<f64>,
    /// Minimum axial height of the tip above the lower boundary, in mm.
    pub floor_offset_mm: f64,
    /// Travel direction.
    pub direction: SwarfDirection,
}

impl Default for SwarfOptions {
    fn default() -> Self {
        Self {
            near_ruled_tolerance_mm: 0.05,
            max_segment_mm: 0.5,
            max_fanning_deg_per_mm: 90.0,
            max_tilt_deg: 3.0,
            axial_step_mm: None,
            floor_offset_mm: 0.0,
            direction: SwarfDirection::Climb,
        }
    }
}

/// Location of a peak predicted deviation from the requested stock allowance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SwarfErrorSample {
    /// Nonnegative deviation in mm.
    pub mm: f64,
    /// Part-frame witness in mm.
    pub point: Point3,
}

/// Peak deviations estimated at the sampled poses of one pass.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SwarfDeviation {
    /// Largest intrusion below the requested allowance.
    pub max_overcut: SwarfErrorSample,
    /// Largest remaining thickness above the requested allowance.
    pub max_undercut: SwarfErrorSample,
}

impl SwarfDeviation {
    fn zero(point: Point3) -> Self {
        let zero = SwarfErrorSample { mm: 0.0, point };
        Self {
            max_overcut: zero,
            max_undercut: zero,
        }
    }

    fn record(&mut self, signed: f64, point: Point3) {
        let peak = if signed < 0.0 {
            &mut self.max_overcut
        } else {
            &mut self.max_undercut
        };
        if signed.abs() > peak.mm {
            *peak = SwarfErrorSample {
                mm: signed.abs(),
                point,
            };
        }
    }

    fn merge(&mut self, other: Self) {
        self.record(-other.max_overcut.mm, other.max_overcut.point);
        self.record(other.max_undercut.mm, other.max_undercut.point);
    }

    fn max(self) -> f64 {
        self.max_overcut.mm.max(self.max_undercut.mm)
    }
}

/// Initial and refined estimates for one generated pass before selection trimming.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SwarfPassReport {
    /// Canonical operation-local pass ID.
    pub pass: u32,
    /// Source face for face-driven passes. Paired guides may cross face seams.
    pub face: Option<FaceId>,
    /// Error at the two-point placement before local optimization.
    pub two_point: SwarfDeviation,
    /// Error of the pose passed to the resolver.
    pub refined: SwarfDeviation,
}

/// Predicted error and contact work for the generated passes.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SwarfReport {
    /// Reports in generation order, with deepest cuts last.
    pub passes: Vec<SwarfPassReport>,
    /// Number of direct gouge-at-a-pose queries in swarf placement.
    pub pose_gouge_checks: usize,
}

/// Swarf output from the shared camcore planning pipeline.
#[derive(Debug)]
pub struct SwarfPlan {
    /// Checked, linked canonical path and the cuts left out of it.
    pub path: Linked<Toolpath>,
    /// Predicted deviation before posting.
    pub report: SwarfReport,
    /// Measured planning stages and work.
    pub stats: PlanStats,
}

/// Scene-aware swarf pattern. Use one instance per operation when consuming
/// [Self::report] after calling the shared camcore pipeline. Select
/// [`chipwise_camcore::axis::SolverAxes`] to use the flank solver's explicit axes.
pub struct Swarf {
    input: SwarfInput,
    options: SwarfOptions,
    report: Mutex<Option<SwarfReport>>,
}

impl Swarf {
    /// Configure a swarf pattern. Inputs are checked when it generates passes.
    pub fn new(input: SwarfInput, options: SwarfOptions) -> Self {
        Self {
            input,
            options,
            report: Mutex::new(None),
        }
    }

    /// Copy the most recently generated pass report. The caller must also
    /// check the result of planning, since the resolver can reject the poses.
    pub fn report(&self) -> Option<SwarfReport> {
        self.report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Run the shared pipeline and return this operation's report with its path.
    /// Preserves the selection on `job` and uses an operation-local report.
    pub fn plan(
        &self,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
        linker: &dyn Linker,
        options: &PlanOptions,
    ) -> Result<SwarfPlan, PlanError> {
        let pattern = Self::new(self.input.clone(), self.options);
        let operation = OpInput {
            pattern: &pattern,
            ..job.clone()
        };
        let selected = operation.with_selection(job.selection());
        let (path, stats) = plan_with_stats(&selected.as_input(), env, linker, options)?;
        let report = pattern.report().ok_or_else(|| {
            invalid(
                &job.op,
                None,
                "The swarf source did not produce a deviation report.",
            )
        })?;
        Ok(SwarfPlan {
            path,
            report,
            stats,
        })
    }

    fn generate_in_scene(
        &self,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<(Vec<Pass>, SwarfReport), PlanError> {
        let opt = self.options;
        if [
            opt.near_ruled_tolerance_mm,
            opt.max_segment_mm,
            opt.max_fanning_deg_per_mm,
        ]
        .into_iter()
        .any(|v| !v.is_finite() || v <= 0.0)
            || !(0.0..=15.0).contains(&opt.max_tilt_deg)
            || !opt.floor_offset_mm.is_finite()
            || opt.floor_offset_mm < 0.0
            || opt
                .axial_step_mm
                .is_some_and(|v| !v.is_finite() || v <= 0.0)
            || !job.allowance.is_finite()
            || job.allowance < 0.0
        {
            return Err(invalid(
                &job.op,
                None,
                "Supply positive swarf sampling and fit limits, a tilt from 0 to 15 degrees, and finite nonnegative floor and stock offsets.",
            ));
        }
        if !matches!(
            job.collision_response,
            CollisionResponse::Fail | CollisionResponse::Trim
        ) {
            return Err(invalid(
                &job.op,
                None,
                "Swarf needs Fail or Trim collision handling to preserve the exact flank poses.",
            ));
        }
        let walls = geometry::walls(&self.input, job, env, opt)?;
        positioning::passes(walls, job, env, opt)
    }
}

impl Pattern for Swarf {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(invalid(
            ctx.op,
            None,
            "Swarf needs the planning scene. Use the camcore pipeline or Swarf::plan.",
        ))
    }

    fn generate_scene_poses(
        &self,
        _: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        _scheduling: Option<chipwise_camcore::pattern::SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        let result = self.generate_in_scene(job, env);
        let mut slot = self
            .report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(match result {
            Ok((passes, report)) => {
                *slot = Some(report);
                Ok(passes)
            }
            Err(error) => {
                *slot = None;
                Err(error)
            }
        })
    }
}

fn invalid(op: &OpId, point: Option<Point3>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        op,
        Stage::Pattern,
        point,
        PlanErrorKind::InvalidInput,
        message,
    )
}
