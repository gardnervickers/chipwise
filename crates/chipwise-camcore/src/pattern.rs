//! Patterns produce ordered passes independently of contact, axis policy and links.

use chipwise_cutter::Cutter;
use chipwise_geom::{
    Point2, Point3, Polyline2, Polyline3, Vec2,
    plane2d::{Containment, Contour2, Region2, Seg2},
    tolerance::ToleranceBudget,
};
use chipwise_stockview::StockView;
use chipwise_toolpath::{CompensationSide, MoveKind, OpId, PoseSample};
use serde::{Deserialize, Serialize};

use crate::{
    chart::Chart,
    pipeline::{
        CancellationToken, FingerprintHasher, OpInput, PlanEnv, PlanError, PlanErrorKind,
        Projection, Stage,
    },
    select::Selection,
};

mod chart_path;
mod contour_path;

pub use chart_path::{ChartPath, SegmentIntent};
pub(crate) use chart_path::{LiftedChartPath, LiftedEdge};
pub use contour_path::{ContourPath, Tab};

/// Travel preference for the linker. The generator supplies points in that order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectionHint {
    /// Travel along the underlying chart or guide.
    Forward,
    /// Travel opposite to the underlying chart or guide.
    Reverse,
}

/// A named phase within one operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PassSection {
    /// Follow the floor boundary after the parallel finishing strokes.
    BoundaryCleanup,
}

impl PassSection {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::BoundaryCleanup => "Boundary cleanup",
        }
    }
}

/// Straight tool-centre segment inside the pattern's machining region, in
/// part coordinates. A ramp may use any prefix from `join` towards `inside`.
/// The linker still has to check the actual descent, tool and stock.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EntryRunway {
    /// Original start. A clipped, moved or reversed start cannot inherit it.
    pub join: Point3,
    /// Limit of the allowed approach in the cut plane.
    pub inside: Point3,
}

/// Short finishing step proposed in part coordinates. A split, reversal or
/// new endpoint invalidates the offer. The shared linker checks the sweep.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FinishLink {
    /// Pass that ends at the start of this step.
    pub from: u32,
    /// End of the preceding cut.
    pub start: Point3,
    /// A point on a circular step. Absent for a straight step.
    pub via: Option<Point3>,
    /// Start of the next cut.
    pub end: Point3,
}

/// Metadata shared by all sources of pass geometry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PassInfo {
    /// Operation-local pass identifier, preserved across splits.
    pub id: u32,
    /// Movement intent for guide-based passes.
    pub kind: MoveKind,
    /// Signed chart-level offset in mm.
    pub depth: f64,
    /// Travel preference for the linker.
    pub direction: DirectionHint,
    /// The pass geometry already contains its material entry and exit.
    /// The linker still checks the approach through air and all connections.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prepared_entry: bool,
    /// Progress into stock at this chart depth. Where cutter footprints
    /// overlap, a lower numbered front must run before a higher one.
    /// Passes on the same front and unrelated cuts impose no such order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_front: Option<u32>,
    /// Measured depth below the closed rim at a roughing component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_cavity_depth_mm: Option<f64>,
    /// Part-frame seam of a cut that may start anywhere along its loop.
    /// Any prefix before the first visit to this point is an optional
    /// run-in. Only a complete return to the same pose can close the loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_seam: Option<Point3>,
    /// A step within the pattern's finishing region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_link: Option<FinishLink>,
    /// Further limit axial finish stock for this pass and its leads (mm).
    /// The shared linker also enforces the operation's finish limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_axial_limit_mm: Option<f64>,
    /// An optional approach across the pattern's interior at this start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_runway: Option<EntryRunway>,
    /// Controller wear side for a cutting piece with checked linear lead-in and lead-out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear: Option<CompensationSide>,
    /// An operation section announced once when its first piece is linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<PassSection>,
}

impl PassInfo {
    /// Metadata for a forward cutting pass at the given chart level.
    pub const fn cut(id: u32, depth: f64) -> Self {
        Self {
            id,
            depth,
            kind: MoveKind::Cut,
            direction: DirectionHint::Forward,
            prepared_entry: false,
            stock_front: None,
            closed_cavity_depth_mm: None,
            loop_seam: None,
            finish_link: None,
            finish_axial_limit_mm: None,
            entry_runway: None,
            wear: None,
            section: None,
        }
    }
}

/// Ordered geometry for a pass. Each source may produce multiple checked
/// pieces. Supply geometry and poses in execution order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Pass {
    /// A curve in continuous chart coordinates with optional varying depth.
    Chart {
        /// Pass metadata.
        info: PassInfo,
        /// Path in continuous chart coordinates.
        path: ChartPath,
        /// Contact projection override for this pass.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projection: Option<Projection>,
    },
    /// A part-frame guide at its own floor. Contact searches from above it.
    Guide {
        /// Pass metadata.
        info: PassInfo,
        /// Guide points in the part frame.
        path: Polyline3,
        /// Contact projection override for this pass.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projection: Option<Projection>,
    },
    /// Explicit poses, such as rulings from a flank contact solver.
    /// Use [crate::axis::SolverAxes] or a matching [crate::axis::Fixed].
    /// The pipeline checks reachability, gouge and clearance without relocating them.
    /// An arriving fed [MoveKind::Link] may propose a connection between cuts
    /// for the standard linker to check against stock in execution order.
    Poses {
        /// Pass metadata.
        info: PassInfo,
        /// Poses in the part frame, with arriving move metadata.
        samples: Vec<PoseSample>,
    },
}

impl Pass {
    /// Trace a chart polyline at the pass depth with the operation defaults.
    pub fn chart_polyline(info: PassInfo, path: Polyline2) -> Self {
        Self::Chart {
            info,
            path: path.into(),
            projection: None,
        }
    }

    /// The pass identifier, depth and travel metadata.
    pub fn info(&self) -> PassInfo {
        match self {
            Self::Chart { info, .. } | Self::Guide { info, .. } | Self::Poses { info, .. } => *info,
        }
    }
}

/// Read-only scene and defaults available to a pattern.
pub struct PatternCtx<'a> {
    /// Operation identifier for diagnostics.
    pub op: &'a OpId,
    /// Coordinate mapping and local length metric.
    pub chart: &'a dyn Chart,
    /// Filled region after job selection, or the chart's default domain if absent.
    pub region: Option<&'a Region2>,
    /// Tool used by the operation.
    pub cutter: &'a Cutter,
    /// Error budget in mm.
    pub tolerance: &'a ToleranceBudget,
    /// Incoming stock, when supplied.
    pub stock: Option<&'a dyn StockView>,
    /// Default level offset in mm.
    pub depth: f64,
    /// Shared cancellation token for long generators.
    pub cancellation: &'a CancellationToken,
}

impl PatternCtx<'_> {
    fn error(&self, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        PlanError::new(self.op, Stage::Pattern, None, kind, message)
    }
}

/// The chronological audit of prepared motion, offered to the planner that
/// generates it. The stock it judges against is the operation's incoming
/// stock after every accepted leg, in order.
pub trait PreparedJudge {
    /// Audit `legs` as the motion that follows everything accepted so far.
    /// Accepted legs advance the stock. A refusal changes nothing.
    fn offer(
        &mut self,
        axis: chipwise_geom::Unit3,
        legs: &[crate::link::PreparedLeg],
    ) -> Result<(), PreparedRefusal>;

    /// Try a group of offers against the evolving stock. A false verdict or
    /// error discards all accepted motion in the group. Judges without
    /// transactional support decline without calling `work`.
    fn try_group(
        &mut self,
        _work: &mut dyn FnMut(&mut dyn PreparedJudge) -> Result<bool, PlanError>,
    ) -> Result<bool, PlanError> {
        Ok(false)
    }

    /// The stock after the accepted legs.
    fn stock(&self) -> &dyn chipwise_stockview::StockView;
}

/// Why an offer was refused.
pub struct PreparedRefusal {
    /// Index, within the offer, of the first refused leg.
    pub leg: usize,
    /// The audit's finding for that leg.
    pub error: PlanError,
}

/// Read-only geometry scheduling input from the final link policy.
/// A possible step still requires the linker's normal admission checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SchedulingConstraints {
    cutting_step_reach_mm: f64,
}

impl SchedulingConstraints {
    /// A finite nonnegative reach for cutting steps. Zero disables them.
    pub fn cutting_steps(reach_mm: f64) -> Option<Self> {
        (reach_mm.is_finite() && reach_mm >= 0.).then_some(Self {
            cutting_step_reach_mm: reach_mm,
        })
    }

    /// Maximum cutting step length in millimetres.
    pub fn cutting_step_reach_mm(self) -> f64 {
        self.cutting_step_reach_mm
    }
}

/// Chart area a pattern needs from a selected face. This only establishes
/// where to generate candidate guides. The resolver checks each guide's
/// actual tip or contact separately, including any authored containment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideFootprint {
    /// The unshifted face shadow. Use for tip guides and for strategies
    /// that derive contact positions directly from the mesh or level set.
    Tip,
    /// Project every guide onto contact with the operation's projection.
    Contact,
    /// The pattern can mix projected and independently positioned guides.
    Mixed,
}

/// A reusable operation pattern. Results have stable IDs and traversal order.
pub trait Pattern: Send + Sync {
    /// Generate the passes for the operation.
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError>;

    /// Opt into an ordered prepared stream and supply its linear posting step in mm.
    fn prepared_posted_step(&self) -> Option<f64> {
        None
    }

    /// Supply the complete part-frame motion, including its connectors.
    fn generate_prepared(
        &self,
        ctx: &PatternCtx<'_>,
    ) -> Result<crate::link::PreparedStream, PlanError> {
        Err(ctx.error(
            PlanErrorKind::InvalidInput,
            "Prepared motion was not supplied.",
        ))
    }

    /// Supply the complete motion as [`Pattern::generate_prepared`] does,
    /// with the chronological audit at hand. A planner may offer motion to
    /// the judge as it goes and choose another way when a leg is refused.
    /// When the accepted legs are an unchanged prefix of the final stream
    /// they are not audited again.
    fn generate_prepared_judged(
        &self,
        ctx: &PatternCtx<'_>,
        _judge: &mut dyn PreparedJudge,
    ) -> Result<crate::link::PreparedStream, PlanError> {
        self.generate_prepared(ctx)
    }

    /// Receive the chronological audit receipt, including on whole-operation refusal.
    fn record_prepared_audit(&self, _report: &crate::link::PreparedAudit) -> Result<(), PlanError> {
        Ok(())
    }

    /// Optionally generate passes using the part and tool assembly. The pattern
    /// handles face selection itself for check-only guides. Explicit pose
    /// passes can supply surface witnesses for the resolver's face filters.
    /// The resolver still applies containment, avoid, machine, and clearance
    /// checks. Ordinary patterns use the chart-based generation methods.
    /// The final link policy may supply scheduling constraints. Geometry-only
    /// resolution supplies none.
    fn generate_scene_poses(
        &self,
        _ctx: &PatternCtx<'_>,
        _job: &OpInput<'_>,
        _env: &PlanEnv<'_>,
        _scheduling: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        None
    }

    /// The default searches both the face shadow and projected tool reach.
    fn guide_footprint(&self) -> GuideFootprint {
        GuideFootprint::Mixed
    }

    /// Require a filled containment selection to overlap the incoming stock,
    /// or the part when no stock is supplied. Surface patterns use this to
    /// reject disjoint selections before generating passes.
    fn requires_containment_overlap(&self) -> bool {
        false
    }

    /// Closed volumes where the cutting tool may remove design material.
    fn authorized_removal(
        &self,
        _ctx: &PatternCtx<'_>,
    ) -> Result<chipwise_geom::removal::RemovalVolumes, PlanError> {
        Ok(Default::default())
    }

    /// Generate passes that can supply contact witnesses when selection needs
    /// them. The resolver applies the selection to the resulting motion.
    /// `region` is the caller's explicit region before selection derivation.
    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        _selection: &Selection,
        _region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        self.generate(ctx)
    }

    /// Append this pattern's stable identity and all generation parameters.
    /// The default opts the operation out of caching.
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.mark_uncacheable();
    }

    /// Generate passes for a tool-centre containment trace. The default traces
    /// each supplied contour at the operation depth. Contour strategies may
    /// override this to add depth levels or per-segment motion intent.
    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        contours: &[Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        contours
            .iter()
            .enumerate()
            .map(|(i, contour)| {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let id = u32::try_from(i).map_err(|_| {
                    ctx.error(PlanErrorKind::InvalidInput, "Too many containment loops.")
                })?;
                Ok(Pass::Chart {
                    info: PassInfo::cut(id, ctx.depth),
                    path: ChartPath::new(contour.segments().to_vec()),
                    projection: None,
                })
            })
            .collect()
    }

    /// Selection attached through [`crate::pipeline::OpInput::with_selection`].
    /// Patterns without an attachment inherit the whole-part default.
    #[doc(hidden)]
    fn operation_selection(&self) -> Option<&Selection> {
        None
    }

    /// Domain for directed surface witness tracks. A pattern with unrelated
    /// contact semantics (for example ruled flank contact) leaves this absent.
    fn contact_domain(&self) -> Option<&crate::select::ContactDomain> {
        None
    }

    /// Operation-local surface used to locate cutting contacts. A drive
    /// surface has no authority to change the clearance scene or stock.
    #[doc(hidden)]
    fn drive_surface(&self) -> Option<&chipwise_geom::Bvh<'_>> {
        None
    }
}

/// Direction of successive parallel rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineDirection {
    /// All rows run along the specified angle.
    OneWay,
    /// Alternate the travel direction of successive rows.
    Zigzag,
}

/// Parallel scan lines clipped against a filled chart region and its holes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParallelLines {
    /// Angle in radians from the first chart axis toward the second.
    pub angle: f64,
    /// Desired row separation in part-frame mm at the pass depth.
    pub stepover: f64,
    /// Traversal direction between rows.
    pub direction: LineDirection,
    /// Extend each clipped end by this many part-frame mm along its row.
    /// A positive extension intentionally allows travel outside the region.
    pub extend: f64,
}

// A quarter turn expressed in the chart's radian constants is exactly
// axis-aligned. A residual cosine can make the projected width exceed a
// whole number of steps and add a row. Use the same direction for width,
// metric, clipping and endpoints. Never round a nearby angle or width.
fn row_tangent(angle: f64) -> Vec2 {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    let turn = angle % TAU;
    if turn == 0.0 {
        Vec2::X
    } else if turn.abs() == PI {
        -Vec2::X
    } else if turn.abs() == FRAC_PI_2 {
        Vec2::Y * turn.signum()
    } else if turn.abs() == 3.0 * FRAC_PI_2 {
        Vec2::Y * -turn.signum()
    } else {
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        Vec2::new(cos, sin)
    }
}

impl Pattern for ParallelLines {
    fn guide_footprint(&self) -> GuideFootprint {
        GuideFootprint::Contact
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/parallel-lines");
        h.write_f64(self.angle);
        h.write_f64(self.stepover);
        h.write_str(match self.direction {
            LineDirection::OneWay => "one-way",
            LineDirection::Zigzag => "zigzag",
        });
        h.write_f64(self.extend);
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_rows(ctx, |_, _, _| Ok(None))
    }
}

impl ParallelLines {
    /// Clip caller-spaced rows with the same boundaries, direction and pass
    /// numbering as the fixed raster. The callback receives the chart origin
    /// at the region's bounding-box center, unit transverse direction and full
    /// projected width. Return increasing signed chart offsets relative to that
    /// origin or `None` for the ordinary centered stepover.
    pub fn generate_rows(
        &self,
        ctx: &PatternCtx<'_>,
        schedule: impl FnOnce(Point2, Vec2, f64) -> Result<Option<Vec<f64>>, PlanError>,
    ) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message| ctx.error(PlanErrorKind::InvalidInput, message);
        let resolution = |message| ctx.error(PlanErrorKind::ToleranceNotAchievable, message);
        if !(self.angle.is_finite()
            && self.stepover.is_finite()
            && self.stepover > 0.0
            && self.extend.is_finite()
            && self.extend >= 0.0
            && ctx.depth.is_finite())
        {
            return Err(invalid(
                "Supply a finite angle and depth, positive stepover and nonnegative extension.",
            ));
        }
        let domain_region;
        let region = if let Some(region) = ctx.region {
            region
        } else {
            let domain = ctx
                .chart
                .domain()
                .ok_or_else(|| invalid("Select a finite machining region."))?;
            domain_region = Region2::rectangle(domain.min, domain.max)
                .map_err(|error| ctx.error(PlanErrorKind::InvalidInput, error.to_string()))?;
            &domain_region
        };
        let bounds = region.bounds();
        if bounds.is_empty() {
            return Err(ctx.error(PlanErrorKind::RegionEmpty, "The machining region is empty."));
        }
        if !ctx.chart.uniform_metric() {
            return Err(invalid(
                "Parallel lines require a uniform chart metric to certify physical stepover. Supply explicit chart paths at physically chosen stations for a varying metric.",
            ));
        }
        let origin = bounds.center();
        let half = bounds.extent() / 2.0;
        let tangent = row_tangent(self.angle);
        let across = tangent.perp();
        let metric = ctx.chart.metric(origin, ctx.depth).map_err(|error| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                None,
                PlanErrorKind::InvalidInput,
                error.to_string(),
            )
        })?;
        let step = self.stepover / metric.transverse_stretch(tangent);
        let extension = self.extend / metric.length(tangent);
        let width = 2.0 * across.abs().dot(half);
        let count = (width / step).ceil().max(1.0);
        let epsilon = 128.0 * f64::EPSILON * bounds.min.abs().max(bounds.max.abs()).max_element();
        if !(step.is_finite()
            && step > epsilon
            && extension.is_finite()
            && width.is_finite()
            && count < 1_000_000.0)
        {
            return Err(resolution(
                "The stepover or region exceeds the supported chart resolution.",
            ));
        }

        let mut passes = Vec::new();
        let mut crossings = Vec::new();
        let offsets = schedule(origin, across, width)?;
        let rows = offsets.as_ref().map_or(count as usize, Vec::len);
        if let Some(offsets) = &offsets
            && (rows >= 1_000_000
                || offsets
                    .iter()
                    .any(|x| !x.is_finite() || x.abs() > 0.5 * width)
                || offsets.windows(2).any(|w| w[1] - w[0] <= epsilon))
        {
            return Err(resolution(
                "Raster rows must be distinct, ordered and within the region bounds.",
            ));
        }
        for row in 0..rows {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let offset = match &offsets {
                Some(offsets) => offsets[row],
                None => (row as f64 - (rows - 1) as f64 / 2.0) * step,
            };
            let line_origin = origin + offset * across;
            let mut clipped = clip_line(region, line_origin, tangent, epsilon, &mut crossings);
            let reverse = self.direction == LineDirection::Zigzag && row % 2 != 0;
            if reverse {
                clipped.reverse();
            }
            for [a, b] in clipped {
                let from = line_origin + (a - extension) * tangent;
                let to = line_origin + (b + extension) * tangent;
                let points = if reverse {
                    vec![to, from]
                } else {
                    vec![from, to]
                };
                let id = u32::try_from(passes.len())
                    .map_err(|_| resolution("Too many clipped passes."))?;
                let mut info = PassInfo::cut(id, ctx.depth);
                if reverse {
                    info.direction = DirectionHint::Reverse;
                }
                let path = Polyline2::new(points).map_err(|error| {
                    ctx.error(PlanErrorKind::ToleranceNotAchievable, error.to_string())
                })?;
                passes.push(Pass::chart_polyline(info, path));
            }
        }
        if passes.is_empty() {
            return Err(ctx.error(
                PlanErrorKind::RegionEmpty,
                "No scan line intersects the machining region.",
            ));
        }
        Ok(passes)
    }
}

/// Follow a caller-supplied chart polyline. The curve itself defines the
/// region to trace. [`Self::new`] preserves the supplied chart coordinates.
/// Use [`Self::shortest_wrap`] for input measured modulo a chart period.
#[derive(Debug, Clone, PartialEq)]
pub struct TraceCurve {
    /// Path in chart millimetres.
    pub chart_polyline: Polyline2,
    /// Signed chart level in mm.
    pub depth: f64,
    shortest_wrap: bool,
}

impl TraceCurve {
    /// Trace continuous chart coordinates, including edges longer than a period.
    pub const fn new(chart_polyline: Polyline2, depth: f64) -> Self {
        Self {
            chart_polyline,
            depth,
            shortest_wrap: false,
        }
    }

    /// Interpret each periodic coordinate using the branch nearest the
    /// preceding unwrapped vertex. The first vertex keeps its original branch.
    pub const fn shortest_wrap(chart_polyline: Polyline2, depth: f64) -> Self {
        Self {
            chart_polyline,
            depth,
            shortest_wrap: true,
        }
    }
}

impl Pattern for TraceCurve {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/trace-curve");
        h.write_value(&self.chart_polyline);
        h.write_f64(self.depth);
        h.write_value(&self.shortest_wrap);
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        if !self.depth.is_finite() {
            return Err(ctx.error(PlanErrorKind::InvalidInput, "Supply a finite trace depth."));
        }
        let path = if self.shortest_wrap {
            let mut points = self.chart_polyline.points().to_vec();
            for i in 1..points.len() {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                points[i] = ctx.chart.unwrap_near(points[i], points[i - 1]);
            }
            Polyline2::new(points)
                .map_err(|error| ctx.error(PlanErrorKind::InvalidInput, error.to_string()))?
        } else {
            self.chart_polyline.clone()
        };
        Ok(vec![Pass::chart_polyline(
            PassInfo::cut(0, self.depth),
            path,
        )])
    }
}

fn clip_line(
    region: &Region2,
    origin: Point2,
    tangent: Vec2,
    epsilon: f64,
    crossings: &mut Vec<f64>,
) -> Vec<[f64; 2]> {
    crossings.clear();
    let across = tangent.perp();
    for contour in region
        .components()
        .iter()
        .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
    {
        for &edge in contour.segments() {
            match edge {
                Seg2::Line { from, to } => {
                    let a = from - origin;
                    let b = to - origin;
                    let f = a.dot(across);
                    let g = b.dot(across);
                    if f.abs() <= epsilon {
                        crossings.push(a.dot(tangent));
                    }
                    if g.abs() <= epsilon {
                        crossings.push(b.dot(tangent));
                    }
                    if (f < -epsilon && g > epsilon) || (g < -epsilon && f > epsilon) {
                        crossings.push(a.lerp(b, f / (f - g)).dot(tangent));
                    }
                }
                Seg2::Arc { from, center, .. } => {
                    let radius = from.distance(center);
                    let relative = center - origin;
                    let height = relative.dot(across).abs();
                    if height <= radius {
                        let half = ((radius - height) * (radius + height)).sqrt();
                        for s in [relative.dot(tangent) - half, relative.dot(tangent) + half] {
                            let point = origin + s * tangent;
                            if edge.closest_point(point).distance(point) <= epsilon {
                                crossings.push(s);
                            }
                        }
                    }
                }
            }
        }
    }
    crossings.sort_by(f64::total_cmp);
    crossings.dedup_by(|a, b| (*a - *b).abs() <= epsilon);
    let mut inside: Vec<[f64; 2]> = Vec::new();
    for pair in crossings.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if region.contains(origin + a.midpoint(b) * tangent, epsilon) != Containment::Outside {
            if let Some(last) = inside.last_mut().filter(|last| last[1] == a) {
                last[1] = b;
            } else {
                inside.push([a, b]);
            }
        }
    }
    inside
}
