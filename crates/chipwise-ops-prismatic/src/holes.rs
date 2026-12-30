// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapts drill-depth and full-interior bore behavior from camlib src/holes.rs
// at d05c0df8d74d6b766e1460da4c70010005e676f8. See chipwise-geom's LICENSE.camlib.md.

//! Hole making at a fixed tool axis, in the part frame.
//!
//! Drill depth locates the cylindrical shoulder at the feature floor, then
//! adds the drill point height `radius / tan(included_angle / 2)` to reach the
//! tip. Through drilling adds breakthrough below the full-diameter exit.
//! Spotting puts the requested spot diameter at the mouth using the same
//! cone rule. A recognized thread sets the tapping stroke to its major
//! envelope depth. The incoming full-diameter pilot must extend a further
//! tap lead past that stroke. Legacy holes without a thread envelope reserve
//! the tap lead within their specified depth. The lead defaults to one pitch.
//! An explicit tip depth bypasses the default depth conversion. Axial stock
//! allowance shortens the resulting depth.
//!
//! The R plane follows the highest incoming material under the local tool
//! footprint. The linker can certify a lower, local R plane for drilling
//! when the larger shank footprint raised the automatic plane.
//! A bore larger than the tool enters on an overlapping inner helix and
//! widens at each level that needs cutting. When the first level is above
//! the stock, a smaller tangent helix can reach the cutting orbit in air.
//! The wall is finished at full depth with tangent arc leads before returning
//! to the centre for withdrawal.
//! Thread mills enter the pilot on center and orbit at the thread pitch with
//! tangent arc leads. A single-point cutter traverses the full depth. A
//! multi-form cutter with enough flute length for the thread traverses one
//! pitch. A right-hand bottom-up path climbs with a clockwise
//! spindle. Top-down reverses the orbital motion while preserving handedness.

mod helix;
mod parameters;
mod schedule;
pub use schedule::DrillSchedule;
mod target;
pub use target::{PreparedHoles, ResolvedHole, ResolvedHoles, SpotCut, point_height};
mod stock;

use chipwise_camcore::{
    axis::Fixed,
    chart::StandardChart,
    link::StandardLinker,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{
        self, OmittedCut, OpInput, PlanEnv, PlanError, PlanErrorKind, PoseHit, PoseObstacles,
        Projection, Stage,
    },
    select::{AvoidGeometry, Selection},
};
use chipwise_contact::ToolPose;
use chipwise_geom::{Point2, Point3, Unit3, tolerance::ToleranceStage};
use chipwise_stockview::{
    motion::{self, Column, StockMotion},
    proof::{Budget, Stop},
};
use chipwise_toolpath::{HoleCycle, HoleTarget, Toolpath};
use serde::{Deserialize, Serialize};

use self::{helix::Interpolated, stock::StockLevels};

/// The machine's first finding on the axial strokes and on the lines between
/// consecutive holes at the initial and R planes. An unresolved query is a
/// finding, so an unanswerable check refuses the cycle.
fn machine_cycle_hit(
    machine: Option<&dyn PoseObstacles>,
    axis: Unit3,
    targets: &[(HoleCycle, HoleTarget)],
    finish_at: Option<Point3>,
) -> Option<PoseHit> {
    let machine = machine?;
    let pose = |tip| ToolPose { tip, axis };
    let home = |hole: &HoleTarget| hole.top + axis.get() * hole.retract;
    targets.iter().enumerate().find_map(|(index, (_, hole))| {
        let stroke = (home(hole), hole.top - axis.get() * hole.depth);
        let onward = match targets.get(index + 1) {
            Some((_, next)) => vec![(home(hole), home(next)), (hole.top, next.top)],
            None => finish_at
                .map(|finish| (home(hole), finish))
                .into_iter()
                .collect(),
        };
        std::iter::once(stroke)
            .chain(onward)
            .find_map(|(from, to)| machine.motion_hit(pose(from), pose(to)))
    })
}

/// Axial feature measured from the mouth or upper boss rim toward the part.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hole {
    /// Centre of the hole opening in part-frame millimetres.
    pub mouth: Point3,
    /// Outward unit vector from the hole into the spindle.
    pub axis: Unit3,
    /// Cylindrical feature or authored thread length in millimetres.
    pub depth_mm: f64,
    /// Nominal hole diameter, or the specified external root diameter in millimetres.
    pub diameter_mm: f64,
    /// Whether the cylindrical feature exits into free space.
    pub through: bool,
    /// Thread pitch from the hole feature in millimetres per revolution.
    pub thread_pitch_mm: Option<f64>,
    /// Thread dimensions from recognition or an explicit cylindrical target.
    pub thread: Option<Thread>,
    /// An explicit final programmed tip depth from the mouth in millimetres.
    pub tip_depth_mm: Option<f64>,
}

/// Thread dimensions measured from the mouth or upper boss rim.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    /// Major diameter of the thread in millimetres.
    pub major_diameter_mm: f64,
    /// Axial extent of the thread in millimetres.
    pub depth_mm: f64,
    /// Pitch of the thread in millimetres per revolution.
    pub pitch_mm: f64,
}

/// Cylindrical single-start thread milling parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadMill {
    /// Cut from the modeled major diameter inward to the specified root.
    /// In this case Hole::diameter_mm denotes the root, never a pilot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// Number of successive radial cuts to the finish diameter.
    pub radial_passes: usize,
    /// Repeats at the final orbit radius.
    pub spring_passes: usize,
    /// Start the cutting helix at its upper end.
    pub top_down: bool,
    /// Generate a left-hand thread.
    pub left_hand: bool,
    /// Type of thread mill selected from the tool catalog.
    pub form: ThreadMillForm,
}

/// Axial distribution of a thread mill's cutting teeth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThreadMillForm {
    /// One cutting profile follows the entire axial length of the thread.
    SinglePoint,
    /// An axial row of profiles cuts the thread in one revolution.
    MultiForm,
}

/// Largest radial stock a reamer removes. A pilot further undersize, or
/// none at all, is refused at the reamer's entry.
pub const MAX_REAM_STOCK_MM: f64 = 0.25;

/// The intended hole operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoleKind {
    /// Machine a location for a later drill without opening the entire hole.
    SpotDrill,
    /// Make a hole with a drill, optionally pecking or dwelling.
    Drilling,
    /// Finish an existing hole with fed withdrawal.
    Reaming,
    /// Rigid synchronous tapping.
    Tapping,
    /// Helical interpolation of a recognized internal thread.
    ThreadMill,
    /// A counterbore with optional bottom dwell at tool diameter.
    Counterbore,
    /// Interpolate a hole larger than the cutter.
    Bore,
}

/// Operation settings and already selected part-frame holes.
#[derive(Debug, Clone, PartialEq)]
pub struct Holes {
    /// The operation's selected hole features.
    pub holes: Vec<Hole>,
    /// Setup tool axis, directed out toward the spindle.
    pub axis: Unit3,
    /// Requested operation kind.
    pub kind: HoleKind,
    /// Nominal cutter diameter in millimetres.
    pub tool_diameter_mm: f64,
    /// Included drill or spot point angle in radians. Falls back to the tool.
    pub point_angle_rad: Option<f64>,
    /// Diameter to spot at the mouth. Defaults to the smaller nominal diameter.
    pub spot_diameter_mm: Option<f64>,
    /// Positive distance between pecks in millimetres.
    pub peck_mm: Option<f64>,
    /// Short axial retraction per peck, or absent for full retraction.
    pub chip_break_mm: Option<f64>,
    /// Dwell at the bottom, in seconds.
    pub dwell_s: Option<f64>,
    /// Stop the spindle before withdrawing from an axial reaming cycle (G86).
    pub bore_stop: bool,
    /// Tool or operation pitch, in millimetres per revolution.
    pub tap_pitch_mm: Option<f64>,
    /// Extra pilot depth for the tap lead, in millimetres.
    /// Legacy threads reserve this length within the tap stroke instead.
    pub tap_lead_mm: Option<f64>,
    /// Required open pilot diameter for tapping. When absent, verifying the
    /// pilot is the library caller's responsibility.
    pub tap_pilot_diameter_mm: Option<f64>,
    /// Maximum axial descent per revolution when interpolating a larger hole.
    pub helix_pitch_mm: Option<f64>,
    /// Radial stock reserved for the wall finish pass. Zero skips the pass.
    /// When absent, reserve up to 0.15 mm or half the finish orbit radius.
    pub bore_finish_allowance_mm: Option<f64>,
    /// Helical cutting settings for thread milling.
    pub thread_mill: Option<ThreadMill>,
    /// Extra full-diameter depth for through drilling, in millimetres.
    pub breakthrough_mm: f64,
    /// Material to leave axially at the final depth, in millimetres.
    pub axial_stock_mm: f64,
    /// Material to leave on each sidewall, in millimetres.
    pub radial_stock_mm: f64,
    /// Distance above local stock for the R plane, in millimetres.
    pub retract_mm: f64,
    /// Optional initial plane as an absolute signed level in the operation chart.
    /// When absent, the stock and part envelope plus clearance margin is used.
    pub initial_clearance_mm: Option<f64>,
    /// Explicit R plane for every hole. When absent, each hole's R plane is
    /// `retract_mm` above its local stock surface.
    pub r_plane: Option<RPlane>,
}

/// A user-chosen cycle R plane. It must stay above the stock at every hole.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub enum RPlane {
    /// Signed level along the hole axis in the operation chart.
    Level(f64),
    /// Distance above each hole's own mouth.
    AboveMouth(f64),
}

/// A hole excluded from the planned toolpath and its part-frame location.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub enum HoleNote {
    /// The feature axis does not match this setup.
    AxisMismatch {
        /// Part-frame centre of the excluded hole mouth.
        mouth: Point3,
    },
    /// The requested cut would not remove material beyond tolerance.
    WithinTolerance {
        /// Part-frame centre of the excluded hole mouth.
        mouth: Point3,
        /// Requested machining tolerance, independent of stock sampling.
        tolerance_mm: f64,
        /// Radial band excluded from the column, zero for a full-radius check.
        edge_mm: f64,
    },
    /// The entire requested footprint is clear to full depth.
    AlreadyCleared {
        /// Part-frame centre of the excluded hole mouth.
        mouth: Point3,
    },
}

/// Planned motion and the reasons individual holes were skipped.
#[derive(Debug)]
pub struct HolePlan {
    /// Valid canonical path, when material remains in at least one hole.
    pub path: Option<Toolpath>,
    /// Hole notes in input order.
    pub notes: Vec<HoleNote>,
    /// Cuts the linker left out of the interpolated holes.
    pub omitted: Vec<OmittedCut>,
}

struct Cut {
    mouth: Point3,
    center: Point2,
    mouth_level: f64,
    r_level: f64,
    local_descent: f64,
    tip_level: f64,
    mode: CutMode,
}

enum CutMode {
    Cycle(HoleCycle),
    Interpolate {
        orbits: BoreOrbits,
        pitch: f64,
    },
    ThreadMill {
        pilot_orbit: f64,
        finish_orbit: f64,
        feed: chipwise_camcore::feeds::ThreadFeed,
        settings: ThreadMill,
    },
}

/// Tool-center radii for a helical bore with an optional finish pass.
#[derive(Clone, Copy)]
pub struct BoreOrbits {
    finish: f64,
    rough: f64,
    rings: f64,
}

impl BoreOrbits {
    /// Radial stock to reserve by default for the flank cut.
    pub fn default_finish_allowance(finish_radius_mm: f64) -> f64 {
        0.15_f64.min(finish_radius_mm.max(0.0) / 2.0)
    }

    /// Size the roughing rings to cover the hole center and leave the requested
    /// finish stock. Reject allowances that consume the entire orbit.
    pub fn new(
        finish_radius_mm: f64,
        tool_radius_mm: f64,
        finish_allowance_mm: Option<f64>,
    ) -> Option<Self> {
        let allowance =
            finish_allowance_mm.unwrap_or_else(|| Self::default_finish_allowance(finish_radius_mm));
        let rough = finish_radius_mm - allowance;
        let rings = (rough / tool_radius_mm).ceil();
        (allowance.is_finite()
            && allowance >= 0.0
            && rough.is_finite()
            && rough > 0.0
            && rings.is_finite()
            && rings >= 1.0)
            .then_some(Self {
                finish: finish_radius_mm,
                rough,
                rings,
            })
    }

    fn seed_radius(self) -> f64 {
        self.rough / self.rings
    }

    /// Smallest centerline radius in material, including the finish leads.
    /// A tangent entry in proven free space may use a smaller radius.
    pub fn smallest_radius(self) -> f64 {
        if self.rough < self.finish {
            self.seed_radius().min(self.finish / 2.0)
        } else {
            self.seed_radius()
        }
    }
}

impl Holes {
    /// Plan hole cycles and helical cuts using the caller's shared scene.
    ///
    /// The caller supplies an axis-aligned plane chart. It resolves selection
    /// membership before passing the holes here. Physical avoid zones in the
    /// operation are still checked when cutting and linking.
    pub fn plan(
        &self,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
        linker: &StandardLinker<'_>,
    ) -> Result<HolePlan, PlanError> {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        self.resolve(job, env.assembly.cutter().shape())?
            .plan_impl(job, env, linker, None)
    }
}

impl PreparedHoles {
    /// Inspect a complete cycle even when one or more plunges meet a fixture.
    /// The caller must block posting if there is any returned contact.
    pub fn preview(
        &self,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
        linker: &StandardLinker<'_>,
        blocked: &mut Vec<(usize, usize, PlanError)>,
    ) -> Result<HolePlan, PlanError> {
        self.plan_impl(job, env, linker, Some(blocked))
    }

    fn plan_impl(
        &self,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
        linker: &StandardLinker<'_>,
        blocked: Option<&mut Vec<(usize, usize, PlanError)>>,
    ) -> Result<HolePlan, PlanError> {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        let mut result = HolePlan {
            path: None,
            notes: Vec::new(),
            omitted: Vec::new(),
        };
        let Some(first) = self.target.sites.first().map(|site| &site.hole) else {
            return Ok(result);
        };
        self.validate_use(job, env)?;
        let Some(StandardChart::Plane(frame)) = job.chart.standard() else {
            return Err(PlanError::new(
                &job.op,
                Stage::Pattern,
                None,
                PlanErrorKind::UnsupportedChart,
                "Hole planning needs a plane chart.",
            ));
        };
        let zero = job
            .chart
            .lift(Point2::ZERO, 0.0)
            .map_err(|error| invalid(job, None, error.to_string()))?;
        if zero.normal.angle_to(&self.target.axis) > 1e-9 {
            return Err(invalid(
                job,
                None,
                "The hole chart and setup axis disagree.",
            ));
        }
        // Both cycle strokes and interpolated holes use this axis. Check
        // it against the caller before the interpolation fixes its policy.
        job.check_explicit_axis(first.mouth, self.target.axis)?;
        let projected = env.admissible.project(self.target.axis);
        let reach = env.assembly.reach();
        let angular_mm = 2.0 * reach * (projected.error_rad / 2.0).sin();
        let orientation_budget = env.tolerance.share(ToleranceStage::Orientation);
        if !angular_mm.is_finite() || angular_mm > orientation_budget {
            return Err(PlanError::new(
                &job.op,
                Stage::Admissibility,
                Some(first.mouth),
                PlanErrorKind::UnreachableOrientation {
                    error_rad: projected.error_rad,
                },
                "The machine cannot reach the selected hole axis.",
            ));
        }
        let tol = env.tolerance.total();
        let axis = self.target.axis.get();
        let mut orientation_mm = angular_mm;
        let mut cuts = Vec::new();
        for site in &self.target.sites {
            let hole = &site.hole;
            env.cancellation.check(&job.op, Stage::Pattern)?;
            let axis_error = (hole.axis.get() - axis).length() * hole.depth_mm + angular_mm;
            if hole.axis.angle_to(&self.target.axis) > 1e-4 || axis_error > orientation_budget {
                result
                    .notes
                    .push(HoleNote::AxisMismatch { mouth: hole.mouth });
                continue;
            }
            let center = job
                .chart
                .to_chart(hole.mouth)
                .map_err(|error| invalid(job, Some(hole.mouth), error.to_string()))?;
            let mouth_level = (hole.mouth - zero.point).dot(axis);
            let mode = self.mode(job, site, env)?;
            if let CutMode::ThreadMill { settings, .. } = mode
                && settings.external
            {
                stock::check_boss(job, env, site)?;
            }
            let radius = site.cut_diameter_mm / 2.;
            let tip_depth = site.tip_travel_mm;
            let drill_angle = self
                .target
                .point_angle_rad
                .filter(|_| matches!(self.target.kind, HoleKind::SpotDrill | HoleKind::Drilling));
            let edge_tolerance = tol.min(radius / 8.0);
            let levels = match env.stock {
                Some(stock) => {
                    stock::levels(stock, &frame, center, radius, drill_angle, edge_tolerance)
                        .map_err(|error| stock_error(job, hole.mouth, error))?
                }
                None => StockLevels {
                    surface: Some(mouth_level),
                    tip_at_contact: Some(mouth_level),
                },
            };
            let tip_level = mouth_level - tip_depth;

            let bottom = hole.mouth - axis * tip_depth;
            let canceled = || env.cancellation.is_cancelled();
            let mut budget = Budget::new(1_000_000, 1024 * 1024, &canceled);
            let unresolved = |why| {
                use chipwise_camcore::pipeline::{LinkRefusal, StockMotionFailure};
                let failure = match why {
                    Stop::Canceled => {
                        return PlanError::new(
                            &job.op,
                            Stage::Pattern,
                            Some(hole.mouth),
                            PlanErrorKind::Cancelled,
                            "Planning was cancelled.",
                        );
                    }
                    Stop::Invalid => {
                        return invalid(
                            job,
                            Some(hole.mouth),
                            "Cannot bound the requested hole in the stock model.",
                        );
                    }
                    Stop::Unknown(reason) => StockMotionFailure::Unresolved {
                        component: None,
                        reason,
                    },
                };
                let mut error = PlanError::new(
                    &job.op,
                    Stage::Pattern,
                    Some(hole.mouth),
                    PlanErrorKind::CollisionUnresolved,
                    format!("Cannot verify the stock at this hole. {failure}"),
                );
                error.link_refusal = Some(LinkRefusal::StockMotion { leg: None, failure });
                error
            };
            // An absent or low sampled tip contact proposes a skip. It is
            // not evidence that the complete requested hole was removed.
            let mut approach_bound = levels.surface;
            if levels
                .tip_at_contact
                .is_none_or(|level| level <= tip_level + tol)
                && let Some(stock) = env.stock
            {
                let column = motion::column(
                    stock,
                    bottom + axis * tol,
                    self.target.axis,
                    radius,
                    tol,
                    &mut budget,
                )
                .map_err(unresolved)?;
                let mouth = hole.mouth;
                let within = |edge_mm| HoleNote::WithinTolerance {
                    mouth,
                    tolerance_mm: tol,
                    edge_mm,
                };
                // Only a proven empty column can improve the skip decision
                // or its explanation. Unknown never stands for empty space.
                let empty = |start, radius, budget: &mut Budget<'_>| match motion::column(
                    stock,
                    start,
                    self.target.axis,
                    radius,
                    tol,
                    budget,
                ) {
                    Ok(Column::Empty) => Ok(true),
                    Ok(Column::Upper(_)) | Err(Stop::Unknown(_)) => Ok(false),
                    Err(stop) => Err(unresolved(stop)),
                };
                let skip = match column {
                    Column::Empty => Some(if empty(bottom, radius, &mut budget)? {
                        HoleNote::AlreadyCleared { mouth }
                    } else {
                        within(0.)
                    }),
                    Column::Upper(top) => {
                        // This is an upper bound for a candidate R plane.
                        // Do not invent contact at a neighboring height.
                        approach_bound = Some(tip_level + tol + top);
                        match mode {
                            // Match RoundFootprint's exclusion at the rim only
                            // for removal. Approach and pilot retain full scope.
                            CutMode::Interpolate { .. } => empty(
                                bottom + axis * tol,
                                (radius - edge_tolerance).next_up(),
                                &mut budget,
                            )?
                            .then(|| within(edge_tolerance)),
                            CutMode::ThreadMill { .. } => None,
                            CutMode::Cycle(_) => StockMotion::new(stock, env.assembly)
                                .and_then(|motion| {
                                    motion.already_cut(
                                        bottom + axis * (tol + top),
                                        bottom,
                                        self.target.axis,
                                        tol,
                                        &mut budget,
                                    )
                                })
                                .map_err(unresolved)?
                                .then(|| within(0.)),
                        }
                    }
                };
                if let Some(note) = skip {
                    result.notes.push(note);
                    continue;
                }
            }
            if let Some(pilot) = site.pilot_diameter_mm {
                let stock = env.stock.ok_or_else(|| {
                    invalid(
                        job,
                        Some(hole.mouth),
                        if self.target.kind == HoleKind::Reaming {
                            "Reaming needs incoming stock to verify the pilot."
                        } else {
                            "Threading needs incoming stock to verify the pilot."
                        },
                    )
                })?;
                // Allow the transverse uncertainty of the in-process stock
                // reconstruction at the edge of a nominally sized pilot.
                let radius = pilot / 2.0 - 2.0 * tol;
                if radius <= 0.0 {
                    return Err(invalid(
                        job,
                        Some(hole.mouth),
                        "The pilot diameter cannot be resolved within tolerance.",
                    ));
                }
                let pilot_levels = stock::pilot_levels(stock, &frame, center, radius, tol)
                .map_err(|error| stock_error(job, hole.mouth, error))?
                .ok_or_else(|| {
                    invalid(
                        job,
                        Some(hole.mouth),
                        "The incoming stock tolerance needs too many rays to verify this pilot.",
                    )
                })?;

                // The pilot's full diameter must reach the tip: a tap's lead
                // and a reamer cut at their nominal diameter to the tip. The
                // drill point beyond is the chip and reversal room.
                if pilot_levels
                    .surface
                    .is_some_and(|level| level > tip_level + tol)
                    || !matches!(
                        motion::column(
                            stock,
                            bottom + axis * tol,
                            self.target.axis,
                            radius,
                            tol,
                            &mut budget
                        )
                        .map_err(unresolved)?,
                        Column::Empty
                    )
                {
                    let depth = mouth_level - tip_level;
                    let message = match self.target.kind {
                        HoleKind::Reaming => format!(
                            "Drill a pilot within {:.2} mm of the reamed diameter, {depth:.2} mm deep, before reaming.",
                            2.0 * MAX_REAM_STOCK_MM,
                        ),
                        HoleKind::Tapping if hole.thread.is_some() => format!(
                            "The tap needs a {pilot:.2} mm pilot {depth:.2} mm deep at full diameter: {:.2} mm of full thread and a {:.2} mm lead.",
                            depth - site.tap_lead_mm,
                            site.tap_lead_mm,
                        ),
                        HoleKind::ThreadMill => {
                            return Err(PlanError::new(
                                &job.op,
                                Stage::Pattern,
                                Some(hole.mouth),
                                PlanErrorKind::ThreadPilotMissing,
                                format!(
                                    "Drill a pilot Ø{pilot:.2} mm at least {depth:.2} mm deep before threading."
                                ),
                            ));
                        }
                        _ => "Drill a pilot to the required diameter and depth before threading."
                            .into(),
                    };
                    return Err(invalid(job, Some(hole.mouth), message));
                }
            }
            let Some(surface) = approach_bound else {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "The hole has no stock surface.",
                ));
            };
            if self.target.kind != HoleKind::ThreadMill
                && surface - tip_level > env.assembly.cutter().flute_length() + tol
            {
                let required = surface - tip_level;
                let flute = env.assembly.cutter().flute_length();
                let action = if matches!(mode, CutMode::Interpolate { .. }) {
                    " Choose an end mill with longer flutes that fits the bore."
                } else {
                    ""
                };
                return Err(PlanError::new(
                    &job.op,
                    Stage::Pattern,
                    Some(hole.mouth),
                    PlanErrorKind::InsufficientFluteLength,
                    format!(
                        "This hole needs {required:.2} mm of axial cutting reach. The tool has {flute:.2} mm.{action}"
                    ),
                ));
            }
            let r_level = match self.r_plane {
                None => {
                    // The linker keeps the tool's station at the R plane
                    // clear of stock by its margin, shank and all. Stock in
                    // that wider ring standing above the plane, such as the
                    // walls a smaller spot left in material above the mouth,
                    // lifts the plane over it. The holder above the stickout
                    // is left to the linker.
                    let reserve = chipwise_camcore::link::travel_clearance(env.stock, tol)
                        .max(linker.options().stock.margin);
                    let level = surface + self.retract_mm.max(reserve + tol);
                    let shank = (0..=env.assembly.stickout().ceil() as usize)
                        .filter_map(|z| env.assembly.radius_at(z as f64))
                        .fold(radius, f64::max);
                    let ring = match env.stock {
                        Some(stock) => {
                            stock::levels(
                                stock,
                                &frame,
                                center,
                                shank + linker.options().stock.margin,
                                None,
                                edge_tolerance,
                            )
                            .map_err(|error| stock_error(job, hole.mouth, error))?
                            .surface
                        }
                        None => None,
                    };
                    match ring {
                        Some(ring) if ring >= level => ring + self.retract_mm.max(reserve + tol),
                        _ => level,
                    }
                }
                Some(RPlane::Level(level)) => level,
                Some(RPlane::AboveMouth(distance)) => mouth_level + distance,
            };
            if self.r_plane.is_some() && r_level.is_finite() && r_level - surface <= 1e-6 {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "The retract height is at or below the stock at this hole.",
                ));
            }
            if !r_level.is_finite() || !tip_level.is_finite() || r_level - surface <= 1e-6 {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "Unrepresentable hole levels.",
                ));
            }
            orientation_mm = orientation_mm.max(axis_error);
            let local_descent = if self.target.kind == HoleKind::Drilling && self.r_plane.is_none()
            {
                r_level - (surface + self.retract_mm)
            } else {
                0.0
            };
            cuts.push(Cut {
                mouth: hole.mouth,
                center,
                mouth_level,
                r_level,
                local_descent,
                tip_level,
                mode,
            });
        }
        if cuts.is_empty() {
            return Ok(result);
        }
        let cuts = if linker.options().schedule.ordering
            == chipwise_camcore::link::OrderingMode::AsPrepared
        {
            cuts
        } else {
            ordered(cuts)
        };
        let interpolated = Interpolated::new(job, env, &cuts, &zero)?;
        let mut interpolated_path = if interpolated.is_empty() {
            None
        } else {
            let selection = Selection {
                avoid: job
                    .selection()
                    .avoid
                    .iter()
                    .filter(|zone| !matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
                    .cloned()
                    .collect(),
                ..Selection::default()
            };
            let milling = OpInput {
                pattern: &interpolated,
                region: None,
                policy: &Fixed(self.target.axis),
                projection: Projection::CheckOnly,
                ..job.clone()
            };
            let selected = milling.with_selection(&selection);
            let linked = pipeline::plan(&selected.as_input(), env, &linker.with_local_stock())?;
            result.omitted = linked.omitted;
            Some(linked.path)
        };
        let mut cycles = Vec::new();
        for cut in &cuts {
            if let CutMode::Cycle(cycle) = cut.mode {
                cycles.push((cut, cycle));
            }
        }
        let mut path = if cycles.is_empty() {
            interpolated_path
                .take()
                .ok_or_else(|| invalid(job, None, "No hole motion was planned."))?
        } else {
            let initial = self.initial_plane(job, env, zero.point, &cuts)?;
            let local_descent: Vec<_> = cycles.iter().map(|(cut, _)| cut.local_descent).collect();
            let targets = cycles
                .into_iter()
                .map(|(cut, cycle)| {
                    let top = cut.mouth + axis * (cut.r_level - cut.mouth_level);
                    (
                        cycle,
                        HoleTarget {
                            top,
                            depth: cut.r_level - cut.tip_level,
                            retract: initial - cut.r_level,
                        },
                    )
                })
                .collect::<Vec<_>>();
            let finish_at = interpolated_path.as_ref().and_then(Toolpath::start_pose);
            let finish_at = finish_at.map(|p| p.tip);
            // The cycle linker certifies the fixed scene. Check the machine
            // here, on the same strokes and transfer lines, then link.
            let machine = env.pose_obstacles.take();
            // A fixture witness refers to a cycle item and stroke fraction.
            // Refuse on contact before replacing the cycle with explicit moves.
            let blocked = blocked.filter(|_| !self.schedule.explicit());
            let checked = machine_cycle_hit(machine, self.target.axis, &targets, finish_at)
                .map_or(Ok(()), |hit| {
                    Err(PlanError::machine(&job.op, Stage::Linking, hit))
                })
                .and_then(|()| match blocked {
                    contacts if local_descent.iter().any(|&distance| distance > 0.0) => linker
                        .link_cycles_with_local_approaches(
                            self.target.axis,
                            &targets,
                            finish_at,
                            job,
                            env,
                            &local_descent,
                            contacts,
                        ),
                    Some(contacts) => linker.preview_cycles(
                        self.target.axis,
                        &targets,
                        finish_at,
                        job,
                        env,
                        contacts,
                    ),
                    None => linker.link_cycles(self.target.axis, &targets, finish_at, job, env),
                });
            env.pose_obstacles = machine;
            Toolpath {
                op: job.op.clone(),
                tool: job.tool.clone(),
                spans: self.schedule.expand(job, env, checked?)?,
                tolerance: Default::default(),
            }
        };
        if let Some(milling) = interpolated_path {
            path = cycles_then_milling(path, milling).map_err(|message| {
                PlanError::new(
                    &job.op,
                    Stage::Linking,
                    None,
                    PlanErrorKind::InvalidInput,
                    message,
                )
            })?;
        }
        path.tolerance
            .record(ToleranceStage::Orientation, orientation_mm)
            .map_err(|error| invalid(job, Some(cuts[0].mouth), error.to_string()))?;
        path.validate(&chipwise_camcore::pipeline::operation_limits(
            env.tolerance,
            env.assembly,
        ))
        .map_err(|errors| {
            let first = errors.first();
            PlanError::new(
                &job.op,
                Stage::Validation,
                first.and_then(|error| error.location),
                PlanErrorKind::Validation,
                first.map_or_else(|| "Invalid hole toolpath.".into(), ToString::to_string),
            )
        })?;
        result.path = Some(path);
        Ok(result)
    }

    fn initial_plane(
        &self,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        origin: Point3,
        cuts: &[Cut],
    ) -> Result<f64, PlanError> {
        let axis = self.target.axis.get();
        let r_max = cuts
            .iter()
            .map(|cut| cut.r_level)
            .fold(f64::NEG_INFINITY, f64::max);
        if let Some(level) = self.initial_clearance_mm {
            if level < r_max {
                return Err(invalid(
                    job,
                    Some(cuts[0].mouth),
                    "The initial plane is below a hole R plane.",
                ));
            }
            return Ok(level);
        }
        env.cancellation.check(&job.op, Stage::Pattern)?;
        let stock_height = env
            .stock
            .map(|stock| crate::stock_extent(stock, origin, self.target.axis))
            .transpose()
            .map_err(|err| stock_error(job, cuts[0].mouth, err))?
            .flatten()
            .map(|[_, high]| high);
        let height = |p: &Point3| (*p - origin).dot(axis);
        let part_height = env.part.vertices().iter().map(height);
        let obstacle_heights = env.scene.obstacles().filter_map(|obstacle| {
            // The maximum of a linear projection over a triangle is at a
            // vertex. Opaque sources retain their enclosing box.
            let source = &obstacle.source;
            let high = if let Some(mesh) = source.fingerprint_mesh() {
                mesh.vertices().iter().map(height).reduce(f64::max)?
            } else {
                chipwise_stockview::StockBlank::Box(source.bounds()?)
                    .support_from(origin, self.target.axis)
            };
            Some(high + obstacle.required_clearance)
        });
        let envelope = part_height
            .chain(stock_height)
            .chain(obstacle_heights)
            .fold(f64::NEG_INFINITY, f64::max);
        let initial = r_max.max(envelope + job.clearance_margin.max(self.retract_mm));
        if !initial.is_finite() {
            return Err(invalid(
                job,
                Some(cuts[0].mouth),
                "Unrepresentable initial hole plane.",
            ));
        }
        Ok(initial)
    }
}

impl Pattern for Holes {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            self.holes.first().map(|hole| hole.mouth),
            PlanErrorKind::InvalidInput,
            "Use the hole strategy entry point to plan cycles and helical passes.",
        ))
    }
}

fn ordered(mut cuts: Vec<Cut>) -> Vec<Cut> {
    cuts.sort_by(|a, b| {
        a.center
            .x
            .total_cmp(&b.center.x)
            .then_with(|| a.center.y.total_cmp(&b.center.y))
            .then_with(|| a.mouth_level.total_cmp(&b.mouth_level))
    });
    let mut from = cuts.first().map_or(Point2::ZERO, |cut| cut.center);
    let mut result = Vec::with_capacity(cuts.len());
    while !cuts.is_empty() {
        let next = cuts
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.center
                    .distance_squared(from)
                    .total_cmp(&b.center.distance_squared(from))
            })
            .map_or(0, |(index, _)| index);
        let cut = cuts.remove(next);
        from = cut.center;
        result.push(cut);
    }
    result
}

fn stock_error(
    job: &OpInput<'_>,
    mouth: Point3,
    error: chipwise_stockview::StockError,
) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::Pattern,
        Some(mouth),
        PlanErrorKind::CollisionUnresolved,
        format!("Could not measure remaining stock at the hole. {error}"),
    )
}

fn invalid(job: &OpInput<'_>, at: Option<Point3>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::Pattern,
        at,
        PlanErrorKind::InvalidInput,
        message,
    )
}

/// The cycles, then the milled holes, as one toolpath: both drafts of one
/// operation and tool, as `steep_shallow::join` composes surface bands.
/// Neither may set the spindle, coolant or tool, since the operation is
/// started once when it is finished. The cycle linker ends the cycles where
/// the milling starts, so it owns the connector and none is added here; the
/// structural check of the whole path follows. The cycles keep their span
/// numbers, which their contacts name. Tolerance use merges stage by stage.
fn cycles_then_milling(cycles: Toolpath, milling: Toolpath) -> Result<Toolpath, &'static str> {
    use chipwise_toolpath::composition::{JoinError, join_drafts};
    join_drafts(cycles, milling, [], |_, _| Ok(None))
        .map(|(path, _)| path)
        .map_err(|error| match error {
            JoinError::Operation | JoinError::Tool => {
                "The hole cycles and milling belong to different operations or tools."
            }
            JoinError::ProcessState => {
                "A hole toolpath part sets the spindle, coolant or tool itself."
            }
            JoinError::PassIds | JoinError::Spans => {
                "The hole toolpath has too many passes or spans."
            }
            JoinError::Transition => "The hole cycles cannot connect to the milling.",
        })
}

#[cfg(test)]
mod compound_tests {
    use chipwise_geom::Vec3;
    use chipwise_toolpath::{
        CoolantMode, CycleKind, Feed, Move, MoveKind, MoveTag, OpId, SpindleDirection, ToolId,
        ValidationCode,
    };
    use chipwise_toolpath::{MachineEvent, Span, ValidateOptions};

    use super::*;

    fn roughing() -> ValidateOptions {
        ValidateOptions {
            budget: chipwise_geom::tolerance::ToleranceBudget::roughing(),
            ..ValidateOptions::default()
        }
    }

    /// A drill cycle at the origin returning 1 mm above it, then the
    /// linker's transfer to `to`.
    fn cycles(to: Point3) -> Toolpath {
        let home = Point3::new(0.0, 0.0, 1.0);
        let mut path = Toolpath {
            op: OpId("holes".into()),
            tool: ToolId("mill".into()),
            spans: vec![
                Span::Cycle {
                    axis: Unit3::Z,
                    cycle: HoleCycle {
                        kind: CycleKind::Drill,
                        feed: Feed::PerMinute(100.0),
                        dwell_s: None,
                        peck: None,
                        reentry: None,
                        lift: None,
                        shift: None,
                        shift_angle: None,
                        pitch: None,
                    },
                    holes: vec![HoleTarget {
                        top: Point3::ZERO,
                        depth: 2.0,
                        retract: 1.0,
                    }],
                },
                line(home, to, MoveKind::Link, None),
            ],
            tolerance: Default::default(),
        };
        path.tolerance
            .record(ToleranceStage::Orientation, 0.001)
            .unwrap();
        path
    }

    fn line(from: Point3, to: Point3, kind: MoveKind, pass: Option<u32>) -> Span {
        Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: chipwise_geom::Curve3::line(from, to).unwrap(),
                kind,
                feed: Feed::PerMinute(200.0),
                tag: MoveTag {
                    pass,
                    ..MoveTag::default()
                },
            }],
        }
    }

    /// A milled hole from `from` down 1 mm, its pass tagged 4.
    fn milling(from: Point3) -> Toolpath {
        let mut path = Toolpath {
            op: OpId("holes".into()),
            tool: ToolId("mill".into()),
            spans: vec![line(from, from - Vec3::Z, MoveKind::Cut, Some(4))],
            tolerance: Default::default(),
        };
        path.tolerance
            .record(ToleranceStage::Contact, 0.002)
            .unwrap();
        path
    }

    /// The cycles keep their spans and numbers, the milling follows unchanged
    /// with its own pass, and each part's tolerance use is kept.
    #[test]
    fn cycle_then_milling_keeps_both_parts_in_order_and_merges_tolerance() {
        let start = Point3::new(3.0, 0.0, 1.0);
        for milled in [milling(start), {
            // A milling part with a comment and a second hole after a link.
            let mut path = milling(start);
            let bottom = start - Vec3::Z;
            let next = Point3::new(6.0, 0.0, 0.0);
            path.spans
                .insert(0, Span::Event(MachineEvent::Comment("bore".into())));
            path.spans.push(line(bottom, next, MoveKind::Link, None));
            path.spans
                .push(line(next, next - Vec3::Z, MoveKind::Cut, Some(5)));
            path
        }] {
            let joined = cycles_then_milling(cycles(start), milled.clone()).unwrap();
            assert_eq!(joined.spans[..2], cycles(start).spans[..]);
            assert_eq!(joined.spans[2..], milled.spans[..]);
            assert_eq!(joined.tolerance.used(ToleranceStage::Orientation), 0.001);
            assert_eq!(joined.tolerance.used(ToleranceStage::Contact), 0.002);
            assert_eq!(joined.validate(&roughing()), Ok(()));
        }
    }

    /// The parts must be one operation and tool and set no process state;
    /// a seam the cycle linker left open is the structural check's to find,
    /// at the milling's first span, and nothing is added to bridge it.
    #[test]
    fn cycle_to_milling_refuses_other_parts_and_leaves_the_seam_to_validation() {
        let start = Point3::new(3.0, 0.0, 1.0);
        let mut other = milling(start);
        other.op = OpId("other".into());
        assert!(cycles_then_milling(cycles(start), other).is_err());
        let mut other = milling(start);
        other.tool = ToolId("drill".into());
        assert!(cycles_then_milling(cycles(start), other).is_err());
        for event in [
            MachineEvent::Spindle {
                rpm: 6_000.0,
                direction: SpindleDirection::Cw,
            },
            MachineEvent::SpindleStop,
            MachineEvent::Coolant(CoolantMode::Mist),
            MachineEvent::ToolChange {
                tool: ToolId("mill".into()),
                number: 2,
                length_register: 2,
            },
        ] {
            let mut started = milling(start);
            started.spans.insert(0, Span::Event(event.clone()));
            assert!(
                cycles_then_milling(cycles(start), started).is_err(),
                "{event:?}"
            );
            let mut started = cycles(start);
            started.spans.push(Span::Event(event.clone()));
            assert!(
                cycles_then_milling(started, milling(start)).is_err(),
                "{event:?}"
            );
        }

        // The linker stopped 0.5 mm short of the milling's start.
        let joined =
            cycles_then_milling(cycles(Point3::new(2.5, 0.0, 1.0)), milling(start)).unwrap();
        assert_eq!(joined.spans.len(), 3);
        let errors = joined.validate(&roughing()).unwrap_err();
        assert_eq!(
            errors
                .iter()
                .map(|error| (error.code, error.span))
                .collect::<Vec<_>>(),
            [(ValidationCode::SpanTipDiscontinuity, Some(2))]
        );
    }
}
