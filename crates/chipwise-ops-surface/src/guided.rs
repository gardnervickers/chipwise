//! Continuous fixed-axis ball contact between two ordered surface guides.
//! The rails specify the lay. The operation specifies the tool direction.
mod ribbon;
mod surface;

use crate::{
    parallel::CuttingDirection,
    ridge::{RidgeOptions, RidgeProbe},
};
use chipwise_camcore::{
    chart::StandardChart,
    pattern::{
        DirectionHint, GuideFootprint, Pass, PassInfo, Pattern, PatternCtx, SchedulingConstraints,
    },
    pipeline::{CancellationToken, OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
    select::{ContactDomain, Selection, Target},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use chipwise_geom::{Bvh, Chart, Part, Point2, Point3, PointIn, Polyline2, Rigid, TriMesh};
use chipwise_toolpath::Toolpath;
use ribbon::{Pair, Ribbon};
use surface::{Sample, Surface};

/// Paired curves resolved in part coordinates from a single selection.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GuidedRows {
    /// Ordered rail vertices in millimetres. A closed rail repeats its start.
    pub rails: [Vec<Point3>; 2],
    /// Both rails are closed and must nest in the operation plane.
    pub closed: bool,
    /// Upper bound on sampled transverse spacing in millimetres.
    pub stepover_mm: f64,
    /// Travel relative to the following pass, from first rail toward second.
    pub direction: CuttingDirection,
}

/// Conditions under which the rail projection and ball offset are valid.
pub struct GuideSurface<'a> {
    /// Same drive mesh as the locator, in the part frame.
    pub mesh: &'a TriMesh,
    /// Selected upward faces.
    pub selection: &'a Selection,
    /// Plane normal to the locked tool axis.
    pub frame: Rigid<Chart, Part>,
    /// Physical ball radius in mm.
    pub radius_mm: f64,
    /// Stock measured along the contact normal.
    pub allowance_mm: f64,
    /// Requested interpass height, if any.
    pub scallop_height_mm: Option<f64>,
    /// Combined planning budget in mm.
    pub tolerance_mm: f64,
    /// Imported face deflection in mm. Used only at the rim of the strip.
    pub mesh_deflection_mm: f64,
}

/// Chart rows and the contact samples needed to challenge the linked cuts.
///
/// Embed with the same physical mesh, selected faces, ball and normal
/// allowance used in [GuidedRows::prepare]. Require every row, preserve
/// input order and direction when linking, and call [Self::survey] on
/// the linked path. The pattern alone cannot verify a linked result.
pub struct GuidedFinish {
    frame: Rigid<Chart, Part>,
    radius: f64,
    allowance: f64,
    survey_limit: f64,
    tolerance: f64,
    rows: Vec<(Polyline2, bool)>,
    stations: Vec<(Sample, Option<u32>)>,
    spacing: f64,
}

/// Sampled residual from the linked ball sweeps, relative to the allowance.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedSurvey {
    /// Number of complete directed rows requested.
    pub rows: usize,
    /// Sample count including edges and interpass midpoints.
    pub samples: usize,
    /// Maximum sampled step across successive rows or twice an edge interval.
    pub max_spacing_mm: f64,
    /// Largest sampled normal residual relative to the requested allowance.
    pub max_residual_mm: f64,
}

const LIMIT: usize = 1_000_000;
const LARGE: &str =
    "Too many guide stations for the requested spacing. Split the face or increase the stepover.";
const STOP: &str = "Planning was canceled.";

// A row aimed exactly at a CAD edge asks the contact check to certify
// points on both incident faces. End just inside the open strip instead.
// Bound the retreat by the unspent lateral reach of a ball on a plane,
// even if the retreat and a transverse half-step point the same way.
// The original rim witnesses are retained. Curved ends still owe the
// ordinary linked-sweep test and can refuse.
fn inset_ends(row: &mut Vec<Point2>, margin: f64) -> Result<(), &'static str> {
    for _ in 0..2 {
        let mut remaining = margin;
        let mut boundary = None;
        for (i, span) in row.windows(2).enumerate() {
            let d = span[0].distance(span[1]);
            if d > remaining + 1e-8 {
                boundary = Some((i, span[0].lerp(span[1], remaining.max(0.) / d)));
                break;
            }
            remaining -= d;
        }
        let Some((start, p)) = boundary else {
            return Err("The open strip is too short for the requested edge coverage.");
        };
        row.drain(..start);
        row[0] = p;
        row.reverse();
    }
    Ok(())
}

impl GuidedRows {
    /// Resolve the two rails into a checked, consistently oriented strip.
    /// Bound spacing in both surface and ball-center coordinates at every
    /// sampled station. Use one count along the entire strip to avoid seams.
    pub fn prepare(
        &self,
        drive: GuideSurface<'_>,
        stop: &CancellationToken,
    ) -> Result<GuidedFinish, String> {
        if stop.is_cancelled() {
            return Err(STOP.into());
        }
        let GuideSurface {
            mesh,
            selection,
            frame,
            radius_mm: r,
            allowance_mm: leave,
            scallop_height_mm: crest,
            tolerance_mm: tol,
            mesh_deflection_mm: deflection,
        } = drive;
        let Target::Faces(faces) = &selection.target else {
            return Err("Pick the surface between both guides.".into());
        };
        if !(r > 0.
            && r.is_finite()
            && leave >= 0.
            && leave.is_finite()
            && tol > 0.
            && tol.is_finite()
            && deflection >= 0.
            && deflection.is_finite()
            && self.stepover_mm > 0.
            && self.stepover_mm.is_finite())
        {
            return Err("Guided finishing needs a ball mill, a positive stepover and nonnegative stock to leave.".into());
        }
        let chord = ToleranceBudget::finishing()
            .scaled_to(tol)
            .map_err(|e| e.to_string())?
            .share(ToleranceStage::Fitting);
        let mut cap = self.stepover_mm;
        if let Some(height) = crest {
            if !(height > tol && height < r) {
                return Err("Scallop height must exceed the planning tolerance and stay below the ball radius.".into());
            }
            let h = height - tol;
            cap = cap.min(2. * (h * (2. * r - h)).sqrt());
        }
        if cap >= 2. * r {
            return Err(
                "Set stepover below the ball diameter for continuous surface coverage.".into(),
            );
        }
        let to_chart = |p| {
            frame
                .inverse()
                .apply_point(PointIn::new(p))
                .into_inner()
                .truncate()
        };
        let rails = self
            .rails
            .each_ref()
            .map(|rail| rail.iter().copied().map(to_chart).collect());
        let ribbon = Ribbon::new(rails, self.closed, tol, || stop.is_cancelled())?;
        let edge_tol = (deflection + tol).min(cap * 0.125);
        let surface = Surface::new(mesh, frame, faces, &ribbon.area, edge_tol, || {
            stop.is_cancelled()
        })?;
        for &q in self.rails.iter().flatten() {
            let on_drive = surface.locate(to_chart(q))?;
            if on_drive.point.distance(q) > deflection + tol + edge_tol {
                return Err("Pick guides on the selected surface. A guide at a different height can project onto this strip.".into());
            }
        }
        let mut stations: Vec<Pair> = vec![ribbon.stations[0]];
        for w in ribbon.stations.windows(2) {
            let [a, b] = [0, 1].map(|i| w[0][i].distance(w[1][i]));
            let count = (a.max(b) / cap.min(r * 0.5)).ceil().max(1.) as usize;
            if count > LIMIT - stations.len() {
                return Err(LARGE.into());
            }
            for j in 1..=count {
                let t = j as f64 / count as f64;
                stations.push([0, 1].map(|i| w[0][i].lerp(w[1][i], t)));
            }
        }
        let width = stations
            .iter()
            .map(|[a, b]| a.distance(*b))
            .fold(0., f64::max);
        let mut count = ((width - 1e-9) / cap).ceil().max(1.) as usize;
        let left = (stations[1][0] - stations[0][0]).perp_dot(stations[0][1] - stations[0][0]) > 0.;
        for _ in 0..5 {
            if count > LIMIT / stations.len() / 2 || count > 65536 {
                return Err(LARGE.into());
            }
            let mut paths = vec![Vec::with_capacity(stations.len()); count];
            let mut witnesses = Vec::new();
            let mut spacing = 0_f64;
            for &[a, b] in &stations {
                if stop.is_cancelled() {
                    return Err(STOP.into());
                }
                let mut previous: Option<Sample> = None;
                for j in 0..=count * 2 {
                    if j % 256 == 0 && stop.is_cancelled() {
                        return Err(STOP.into());
                    }
                    let q = a.lerp(b, j as f64 / (2. * count as f64));
                    let sample = surface.locate(q)?;
                    let center = sample.center(r + leave);
                    let pass = if j % 2 == 1 {
                        paths[j / 2].push(to_chart(center));
                        Some((j / 2) as u32)
                    } else {
                        None
                    };
                    witnesses.push((sample, pass));
                    if let Some(prev) = previous {
                        // Also bound the two half steps ending on each rail.
                        spacing = spacing
                            .max(2. * sample.point.distance(prev.point))
                            .max(2. * center.distance(prev.center(r + leave)));
                    }
                    previous = Some(sample);
                }
            }
            if spacing > cap + 1e-8 {
                count = (count as f64 * spacing / cap).ceil() as usize;
                continue;
            }
            let flat = r - (r * r - 0.25 * cap * cap).sqrt();
            let survey_limit = crest.unwrap_or(flat + tol);
            let reach = |h: f64| {
                let h = h.min(r);
                (h * (2. * r - h)).sqrt()
            };
            let margin = edge_tol
                .min(reach(tol))
                .min((reach(survey_limit) - spacing * 0.5).max(0.));
            let mut rows = Vec::with_capacity(count);
            for (i, mut row) in paths.into_iter().enumerate() {
                let reverse = match self.direction {
                    CuttingDirection::Zigzag => i % 2 == 1,
                    CuttingDirection::Climb => left,
                    CuttingDirection::Conventional => !left,
                };
                if reverse {
                    row.reverse();
                }
                if self.closed {
                    *row.last_mut().unwrap() = row[0];
                } else {
                    inset_ends(&mut row, margin)?;
                }
                // The union of knots on the two rails can produce chart
                // segments shorter than a motion block. Use the fitting
                // share to bound the whole removed chord. The original
                // stations still check the final cutting sweeps.
                let collapsed =
                    "The offset ball path collapses. Try a smaller ball or a less curved surface.";
                let line = Polyline2::new(row)
                    .and_then(|p| p.simplify(chord))
                    .map_err(|_| collapsed)?;
                if line.points().len() < if self.closed { 4 } else { 2 } {
                    return Err(collapsed.into());
                }
                rows.push((line, reverse));
            }
            return Ok(GuidedFinish {
                frame,
                radius: r,
                allowance: leave,
                survey_limit,
                tolerance: tol,
                rows,
                stations: witnesses,
                spacing,
            });
        }
        Err("Cannot meet the requested spacing throughout the strip. Check for sharp changes or use a smaller cutter.".into())
    }
}

impl Pattern for GuidedFinish {
    fn contact_domain(&self) -> Option<&ContactDomain> {
        Some(ContactDomain::mesh())
    }
    fn guide_footprint(&self) -> GuideFootprint {
        GuideFootprint::Contact
    }
    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        _: &PlanEnv<'_>,
        _: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        crate::crest::check_job(ctx, job, self.allowance)
            .err()
            .map(Err)
    }
    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        _: &[chipwise_geom::Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "Use the guide pair to limit this strip. A boundary trace replaces the rows.",
        ))
    }
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        if !matches!(ctx.chart.standard(),Some(StandardChart::Plane(frame)) if frame==self.frame)
            || !matches!(ctx.cutter.shape(),CutterShape::Ball{diameter} if *diameter==2.*self.radius)
        {
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                "Use the same chart and ball cutter for guide construction and contact.",
            ));
        }
        self.rows
            .iter()
            .enumerate()
            .map(|(i, (row, rev))| {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let mut info = PassInfo::cut(i as u32, ctx.depth);
                if *rev {
                    info.direction = DirectionHint::Reverse;
                }
                Ok(Pass::chart_polyline(info, row.clone()))
            })
            .collect()
    }
}

impl GuidedFinish {
    /// Actual spacing budget for selecting links after physical refinement.
    pub fn max_spacing_mm(&self) -> f64 {
        self.spacing
    }

    /// Sample the linked cutting envelopes at every row, both rims and
    /// between every adjacent pair. A missed row cannot borrow its neighbor.
    /// This checks finite stations before lowering, not the machined surface.
    pub fn survey(
        &self,
        surface: &Bvh<'_>,
        path: &Toolpath,
        stop: &CancellationToken,
    ) -> Result<GuidedSurvey, String> {
        let options = RidgeOptions::new(self.radius, self.allowance, self.survey_limit);
        let sweep = RidgeProbe::new(surface, path, options)
            .ok_or("No guided cutting motion reached the selected faces.")?;
        let mut max = f64::NEG_INFINITY;
        for (i, &(s, id)) in self.stations.iter().enumerate() {
            if i % 64 == 0 && stop.is_cancelled() {
                return Err(STOP.into());
            }
            // A row has to reach its own contacts. Every nearby cut has
            // to stay above the lower limit, regardless of its pass ID.
            let floor = s.point + s.normal.get() * (self.allowance - self.tolerance - 1e-8);
            if sweep.cut_contains(floor) {
                let [x, y, z] = s.point.to_array();
                return Err(format!(
                    "A guided cut goes below the normal allowance by more than {:.5} mm near part ({x:.3}, {y:.3}, {z:.3}) mm. Check the cutter and surface.",
                    self.tolerance
                ));
            }
            let value = sweep
                .guided_height(s.point, s.normal, id)
                .map(|h| h - self.allowance);
            let limit = if id.is_some() {
                self.tolerance.min(self.survey_limit)
            } else {
                self.survey_limit
            };
            if !value.is_some_and(|h| h <= limit + 1e-8 && h >= -self.tolerance - 1e-8) {
                let [x, y, z] = s.point.to_array();
                let residual = value
                    .map(|h| format!("a residual of {h:.5} mm"))
                    .unwrap_or_else(|| "no matching cut".to_owned());
                return Err(format!(
                    "Guided finish found {residual} near part ({x:.3}, {y:.3}, {z:.3}) mm. Check access, cutter size and stepover."
                ));
            }
            max = max.max(value.unwrap());
        }
        Ok(GuidedSurvey {
            rows: self.rows.len(),
            samples: self.stations.len(),
            max_spacing_mm: self.spacing,
            max_residual_mm: max,
        })
    }
}

#[cfg(test)]
mod tests;
