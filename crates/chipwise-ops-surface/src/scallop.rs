//! Geodesic constant-cusp finishing guides on a tessellated surface.

mod field;
mod levels;
mod mesh;
mod metric;
pub(crate) use metric::analytic_normal;
mod selection;
#[cfg(test)]
mod tests;

use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use chipwise_camcore::{
    axis::{AxisEnv, AxisPolicy},
    pattern::{GuideFootprint, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
    select::Selection,
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Bvh, FaceId, Point3, Polyline3, TriMesh, Unit3, mesh::subdivide::subdivide, plane2d::Region2,
    tolerance::ToleranceStage,
};

use self::{
    field::Marcher,
    levels::Guide,
    metric::{MetricAxis, Nose, Surface},
};

const MIN_COVERAGE: f64 = 0.95;
const MAX_WORKING_TRIANGLES: usize = 2_000_000;

/// Geodesic front initialization and resulting cut order.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    /// Advance in from the open boundary of each selected component.
    #[default]
    OutsideIn,
    /// Advance out from the given points, projected to the selected surface.
    /// At least one point must resolve to each selected component.
    InsideOut(Vec<Point3>),
}

/// Geometry and timing from the most recent guide generation.
#[derive(Debug, Clone, Default)]
pub struct Diagnostics {
    /// Fraction of selected surface area supported by the extracted guides.
    pub coverage: f64,
    /// Fraction supported on each selected source face.
    pub face_coverage: BTreeMap<FaceId, f64>,
    /// Working triangles after trimming and subdivision.
    pub triangles: usize,
    /// Near-coincident exposed edges with unresolved CAD edge identity.
    pub unresolved_seam_edges: usize,
    /// CAD faces incident to those exposed edges.
    pub unresolved_seam_faces: Vec<FaceId>,
    /// Working vertices whose local curvature model required a spacing bound
    /// or the nominal spacing proxy.
    pub bounded_metric_vertices: usize,
    /// Elapsed wall time for both marches and the local metric.
    pub field_time: Duration,
    /// Elapsed wall time for level extraction, coverage and guide construction.
    pub guide_time: Duration,
}

impl Diagnostics {
    /// Planning notes suitable for the operation readout.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.unresolved_seam_edges > 0 {
            notes.push(format!(
                "Scallop found {} exposed edges that may be unresolved tessellation seams on faces {:?}. Fronts follow the imported connectivity.",
                self.unresolved_seam_edges,
                self.unresolved_seam_faces.iter().map(|id| id.0).collect::<Vec<_>>(),
            ));
        }
        if self.bounded_metric_vertices > 0 {
            notes.push(format!(
                "Scallop bounded or used nominal spacing at {} working vertices where the swept curvature model was outside its fitted range.",
                self.bounded_metric_vertices,
            ));
        }
        notes
    }
}

/// A surface pattern for [camcore's operation pipeline](chipwise_camcore::pipeline::OpInput).
///
/// The mesh is in the part frame, with CAD face IDs matching the pipeline's
/// part. Attach the shared operation selection for witness-based limits.
/// Supply the same axis policy to the pattern and operation to account for
/// tilted cutter geometry in the metric. Camcore still resolves, checks and
/// links every guide using the operation's projection and axis policy.
pub struct Scallop<'a> {
    surface: &'a TriMesh,
    cusp_mm: f64,
    axis: MetricAxis<'a>,
    uniform_spacing_mm: Option<f64>,
    spiral: bool,
    smoothed_contact_guides: bool,
    /// Boundary or point sources for the geodesic field.
    pub source: Source,
    diagnostics: Mutex<Option<Diagnostics>>,
}

impl<'a> Scallop<'a> {
    /// Create an outside-in pattern for a positive crest height, in mm.
    ///
    /// The default weighted metric supports ball and bull-nose cutters. Its
    /// nominal spindle direction follows the chart unless a policy is supplied.
    pub fn new(surface: &'a TriMesh, cusp_mm: f64) -> Self {
        Self {
            surface,
            cusp_mm,
            axis: MetricAxis::default(),
            uniform_spacing_mm: None,
            spiral: false,
            smoothed_contact_guides: false,
            source: Source::OutsideIn,
            diagnostics: Mutex::new(None),
        }
    }

    /// Evaluate local cutter geometry with the operation's policy and
    /// optionally its reachable-axis projection and scene services.
    pub fn with_cusp_metric(
        mut self,
        policy: &'a dyn AxisPolicy,
        env: Option<AxisEnv<'a>>,
    ) -> Self {
        self.axis = MetricAxis {
            policy: Some(policy),
            env,
        };
        self
    }

    /// Use a constant geodesic stepover in mm. This bypasses local cusp weighting.
    pub fn with_uniform_spacing(mut self, stepover_mm: f64) -> Self {
        self.uniform_spacing_mm = Some(stepover_mm);
        self
    }

    /// Connect a single family of nested closed levels through short
    /// transitions. A split front, open level or long transition is refused.
    pub fn with_spiral(mut self, spiral: bool) -> Self {
        self.spiral = spiral;
        self
    }

    /// Smooth ball-nose contact contours within the fitting tolerance.
    /// Use this when the chart's nominal axis describes the surface normal.
    /// Tip seeds use that normal and the cusp policy's axis, if supplied.
    /// The pipeline locates contact using the operation's projection and tool axis.
    pub fn with_smoothed_contact_guides(mut self) -> Self {
        self.smoothed_contact_guides = true;
        self
    }

    /// Get the latest working mesh and guide diagnostics from this instance.
    pub fn diagnostics(&self) -> Option<Diagnostics> {
        self.diagnostics.lock().unwrap().clone()
    }

    fn plan_guides(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        chart_region: Option<&Region2>,
        refine: bool,
    ) -> Result<Vec<Pass>, String> {
        let nose = Nose::new(ctx.cutter);
        let nominal = match self.uniform_spacing_mm {
            Some(step) => step,
            None => {
                if !self.cusp_mm.is_finite() || self.cusp_mm <= 0.0 {
                    return Err("Enter a positive scallop cusp height in millimetres.".into());
                }
                nose.ok_or("Constant-cusp scallop needs a ball or bull-nose cutter.")?
                    .nominal_spacing(self.cusp_mm)
            }
        };
        if !nominal.is_finite() || nominal <= 0.0 {
            return Err("Enter a finite positive scallop stepover.".into());
        }
        let selected = selection::select(self.surface, ctx, selection)?;
        let selected = selection::height(selected, ctx, selection.height)?;
        let seams =
            mesh::unresolved_seams(&selected, ctx.tolerance.share(ToleranceStage::Tessellation));
        let working = if refine {
            subdivide(&selected, nominal, MAX_WORKING_TRIANGLES).map_err(|error| {
                format!(
                    "The scallop mesh could not be refined at a {nominal:.4} mm stepover. {error}"
                )
            })?
        } else {
            selected
        };
        let working = selection::chart_region(working, ctx, chart_region)?;

        let started = Instant::now();
        let topology_error = |message| format!("{message}{}", seam_suffix(seams.edges));
        let marcher = Marcher::new(&working, ctx.cancellation).map_err(topology_error)?;
        let (vertices, seeds): (Vec<_>, &[_]) = match &self.source {
            Source::OutsideIn => (
                marcher.boundary_edges().iter().flatten().copied().collect(),
                &[],
            ),
            Source::InsideOut(points) => (Vec::new(), points),
        };
        let first = marcher
            .solve(&vertices, seeds, None)
            .map_err(topology_error)?;
        let surface = Surface::new(&working);
        let (field, scale, bounded) = match (self.uniform_spacing_mm, nose) {
            (None, Some(nose)) => {
                let (scale, bounded) = surface.scale(ctx, &first, self.axis, nose, self.cusp_mm)?;
                let field = marcher.solve(&vertices, seeds, Some(&scale))?;
                (field, Some(scale), bounded)
            }
            _ => (first, None, 0),
        };
        let interval = if scale.is_some() { 1.0 } else { nominal };
        let field_time = started.elapsed();

        let started = Instant::now();
        let levels = levels::extract(&marcher, &field, interval, nominal, scale.as_deref())?;
        let mut diagnostics = Diagnostics {
            coverage: levels.coverage,
            face_coverage: levels.face_coverage,
            triangles: working.triangles().len(),
            unresolved_seam_edges: seams.edges,
            unresolved_seam_faces: seams.faces.into_iter().collect(),
            bounded_metric_vertices: bounded,
            field_time,
            guide_time: started.elapsed(),
        };
        *self.diagnostics.lock().unwrap() = Some(diagnostics.clone());
        if diagnostics.coverage < MIN_COVERAGE {
            return Err(format!(
                "Scallop guides reach only {:.1}% of the selected surface. Check the face boundaries and seam connectivity, or use a parallel finish for this region.{}",
                100.0 * diagnostics.coverage,
                seam_suffix(diagnostics.unresolved_seam_edges),
            ));
        }

        let mut guides = levels.guides;
        for guide in &mut guides {
            start_on_a_straight(guide);
        }
        if self.spiral {
            guides = vec![spiral(
                guides,
                nominal * if scale.is_some() { 4.0 } else { 1.0 },
            )?];
        }
        let bvh = Bvh::new(&working);
        let mut passes = Vec::with_capacity(guides.len());
        for guide in guides {
            ctx.cancellation
                .check(ctx.op, Stage::Pattern)
                .map_err(|error| error.to_string())?;
            let info = PassInfo::cut(
                u32::try_from(passes.len()).map_err(|_| "Too many scallop guides.")?,
                ctx.depth,
            );
            let path = self.prepare_guide(ctx, &bvh, &surface, guide.points, nose, info)?;
            passes.extend(cutting_pass(info, path));
        }
        if passes.is_empty() {
            return Err("The scallop rings collapse at this tolerance. Select a larger surface or reduce the finishing tolerance.".into());
        }
        diagnostics.guide_time = started.elapsed();
        *self.diagnostics.lock().unwrap() = Some(diagnostics);
        Ok(passes)
    }

    fn prepare_guide(
        &self,
        ctx: &PatternCtx<'_>,
        bvh: &Bvh<'_>,
        surface: &Surface<'_>,
        points: Vec<Point3>,
        nose: Option<Nose>,
        info: PassInfo,
    ) -> Result<Polyline3, String> {
        let contact_share = ctx.tolerance.share(ToleranceStage::Contact);
        let fitting_share = ctx.tolerance.share(ToleranceStage::Fitting);
        if self.smoothed_contact_guides {
            return self.prepare_smoothed_guide(ctx, points, nose, info);
        }
        let mut parameter = 0.0;
        let mut result = Vec::with_capacity(points.len());
        let count = points.len();
        let queries: Vec<_> = points.iter().map(|&point| (point, contact_share)).collect();
        let hits = bvh.closest_point_batch(&queries);
        for (i, (&point, hit)) in points.iter().zip(hits).enumerate() {
            let hit = hit.ok_or("A scallop guide could not be placed on its working surface.")?;
            let n = surface.normal(&hit);
            let before = points[i.saturating_sub(1)];
            let after = points[(i + 1).min(count - 1)];
            let feed = Unit3::new(after - before)
                .or_else(|| Unit3::new(point - before))
                .unwrap_or_else(|| Unit3::new(n.get().any_orthonormal_vector()).unwrap());
            parameter += point.distance(before);
            let axis = self.axis.at(ctx, point, n, feed, info, parameter)?;
            // Seed the locate with the support tip, slightly below the
            // working surface along the nominal projection direction. The
            // framework locates against the complete part and allowance.
            let tip = nose.map_or(point, |nose| nose.tip(point, n, axis));
            let tip = tip - guide_axis(ctx, point)?.get() * (2.0 * contact_share);
            if result.last() != Some(&tip) {
                result.push(tip);
            }
        }
        finish_guide(result, 0.25 * fitting_share)
    }

    fn prepare_smoothed_guide(
        &self,
        ctx: &PatternCtx<'_>,
        points: Vec<Point3>,
        nose: Option<Nose>,
        info: PassInfo,
    ) -> Result<Polyline3, String> {
        let contact = ctx.tolerance.share(ToleranceStage::Contact);
        let fitting = ctx.tolerance.share(ToleranceStage::Fitting);
        let points = crate::smooth_guide::points(points, 0.75 * fitting);
        let count = points.len();
        let closed = count > 2 && points.first() == points.last();
        let mut parameter = 0.0;
        let mut result = Vec::with_capacity(count);
        for (i, &point) in points.iter().enumerate() {
            let previous = if closed && i == 0 {
                count - 2
            } else {
                i.saturating_sub(1)
            };
            let next = if closed && i == count - 1 {
                1
            } else {
                (i + 1).min(count - 1)
            };
            let normal = guide_axis(ctx, point)?;
            let feed = Unit3::new(points[next] - points[previous])
                .or_else(|| Unit3::new(point - points[previous]))
                .unwrap_or_else(|| normal.any_orthonormal_pair().0);
            if i > 0 {
                parameter += point.distance(points[previous]);
            }
            // A continuous normal and the smoothed surface tangent seed the
            // compensated tip before the contact solver checks the full part.
            let axis = self.axis.at(ctx, point, normal, feed, info, parameter)?;
            let tip = nose.map_or(point, |nose| nose.tip(point, normal, axis));
            result.push(tip - normal.get() * (2.0 * contact));
        }
        finish_guide(result, 0.25 * fitting)
    }
}

fn guide_axis(ctx: &PatternCtx<'_>, point: Point3) -> Result<Unit3, String> {
    let q = ctx
        .chart
        .to_chart(point)
        .map_err(|error| error.to_string())?;
    ctx.chart
        .nominal_axis(q, ctx.depth)
        .map_err(|error| error.to_string())
}

// At the peak of a dome a whole closed level can fit inside the fitting
// tolerance. Polyline3 keeps just its seam point, which has no tangent.
fn cutting_pass(info: PassInfo, path: Polyline3) -> Option<Pass> {
    (path.points().len() > 1).then_some(Pass::Guide {
        info,
        path,
        projection: None,
    })
}

fn finish_guide(points: Vec<Point3>, tolerance: f64) -> Result<Polyline3, String> {
    Polyline3::new(simplify(points, tolerance))
        .map_err(|error| format!("Invalid scallop guide. {error}"))
}

impl Pattern for Scallop<'_> {
    fn contact_domain(&self) -> Option<&chipwise_camcore::select::ContactDomain> {
        Some(chipwise_camcore::select::ContactDomain::mesh())
    }

    fn guide_footprint(&self) -> GuideFootprint {
        GuideFootprint::Tip
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_selected(ctx, &Selection::default(), ctx.region)
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        explicit: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        *self.diagnostics.lock().unwrap() = None;
        if self.smoothed_contact_guides && !matches!(ctx.cutter.shape(), CutterShape::Ball { .. }) {
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                "Smoothed scallop contact guides require a ball-nose cutter.",
            ));
        }
        let spatial = !selection.containment.is_empty()
            || selection.avoid.iter().any(|zone| {
                matches!(
                    zone.geometry,
                    chipwise_camcore::select::AvoidGeometry::Boundary { .. }
                )
            });
        // The shared target silhouette may represent several sheets at the
        // same chart location. Face eligibility is decided directly on the mesh.
        let chart_region = if spatial {
            ctx.region.or(explicit)
        } else {
            explicit
        };
        match self.plan_guides(ctx, selection, chart_region, true) {
            Ok(passes) => Ok(passes),
            Err(message) => {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                Err(PlanError::new(
                    ctx.op,
                    Stage::Pattern,
                    None,
                    PlanErrorKind::ToleranceNotAchievable,
                    message,
                ))
            }
        }
    }
}

fn seam_suffix(edges: usize) -> String {
    if edges == 0 {
        String::new()
    } else {
        format!(" The import has {edges} exposed edges that may be unresolved seams.")
    }
}

// Remove vertices only where the entire intervening polyline stays within
// the chord budget. Preserve both sides of closed guides and sharp turns.
fn simplify(points: Vec<Point3>, tolerance: f64) -> Vec<Point3> {
    if points.len() < 3 || tolerance <= 0.0 {
        return points;
    }
    let last = points.len() - 1;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[last] = true;
    let mut pending = vec![(0, last)];
    while let Some((a, b)) = pending.pop() {
        if b <= a + 1 {
            continue;
        }
        let start = points[a];
        let delta = points[b] - start;
        let inv = delta.length_squared().recip();
        let (mut far, mut split) = (0.0, a + 1);
        for (i, &point) in points.iter().enumerate().take(b).skip(a + 1) {
            let t = if inv.is_finite() {
                ((point - start).dot(delta) * inv).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = point.distance_squared(start + t * delta);
            if distance > far {
                far = distance;
                split = i;
            }
        }
        if far > tolerance * tolerance {
            keep[split] = true;
            pending.extend([(a, split), (split, b)]);
        }
    }
    points
        .into_iter()
        .zip(keep)
        .filter_map(|(point, keep)| keep.then_some(point))
        .collect()
}

/// Cosine of the turn at one vertex (15 degrees) above which a closed guide
/// still runs straight.
const STRAIGHT_COS: f64 = 0.966;

/// Start a closed guide in the middle of its longest straight run. A level
/// starts wherever the march met it, often in a corner, where the cutter
/// has no room to come down beside a wall that still carries its
/// allowance. Midway along a wall it can drop onto the guide as rows and
/// levels do.
fn start_on_a_straight(guide: &mut Guide) {
    let points = &mut guide.points;
    if !guide.closed || points.len() < 4 || points.first() != points.last() {
        return;
    }
    points.pop();
    let count = points.len();
    let bends_at = |i: usize| {
        let before = points[i] - points[(i + count - 1) % count];
        let after = points[(i + 1) % count] - points[i];
        match (before.try_normalize(), after.try_normalize()) {
            (Some(a), Some(b)) => a.dot(b) < STRAIGHT_COS,
            _ => false,
        }
    };
    let bends: Vec<usize> = (0..count).filter(|&i| bends_at(i)).collect();
    let start = match bends.as_slice() {
        // Smooth all round, such as a level around a dome.
        [] => 0,
        _ => {
            // The straight runs lie between consecutive bends; with one
            // bend, the run goes all the way round.
            let steps = |from: usize, to: usize| match (to + count - from) % count {
                0 => count,
                steps => steps,
            };
            let length = |from: usize, to: usize| {
                (0..steps(from, to))
                    .map(|k| points[(from + k) % count].distance(points[(from + k + 1) % count]))
                    .sum::<f64>()
            };
            let (from, to, run) = bends
                .iter()
                .zip(bends.iter().cycle().skip(1))
                .map(|(&from, &to)| (from, to, length(from, to)))
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .expect("a bend");
            // Walk to the run's middle.
            let mut walked = 0.0;
            let mut middle = from;
            for k in 0..steps(from, to) {
                if walked >= run / 2.0 {
                    break;
                }
                walked += points[(from + k) % count].distance(points[(from + k + 1) % count]);
                middle = (from + k + 1) % count;
            }
            middle
        }
    };
    points.rotate_left(start);
    points.push(points[0]);
}

fn spiral(guides: Vec<Guide>, max_gap: f64) -> Result<Guide, String> {
    let mut rows = guides.into_iter();
    let Some(mut spiral) = rows.next() else {
        return Err("No scallop levels can be connected into a spiral.".into());
    };
    if !spiral.closed {
        return Err("A scallop spiral requires closed levels.".into());
    }
    let mut level = spiral.level;
    for mut row in rows {
        if !row.closed || row.level != level + 1 || row.component != spiral.component {
            return Err(
                "The scallop front splits or opens. Use separate scallop passes on this region."
                    .into(),
            );
        }
        let end = *spiral.points.last().unwrap();
        row.points.pop();
        let Some((start, distance)) = row
            .points
            .iter()
            .enumerate()
            .map(|(i, &point)| (i, point.distance(end)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return Err("A scallop spiral level contains no usable guide.".into());
        };
        if distance > max_gap * 1.5 {
            return Err("Two scallop levels are too far apart to form a spiral.".into());
        }
        row.points.rotate_left(start);
        let last = row.points[0];
        spiral.points.extend(row.points);
        spiral.points.push(last);
        level = row.level;
    }
    spiral.closed = false;
    Ok(spiral)
}
