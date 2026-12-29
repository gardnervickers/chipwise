//! Chart-oriented waterline finishing using the contact engine's level sets.

mod flats;
mod levels;

use crate::crest::{Crest, Family};

use chipwise_camcore::{
    pattern::{GuideFootprint, Pass, PassInfo, Pattern, PatternCtx, SchedulingConstraints},
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Projection, Stage},
    select::{Selection, Target},
};
use chipwise_contact::{
    ContactError, LocateQuery, Locator,
    level::{LevelContact, LevelOptions, PlanarLevel, build_level_stack},
};
use chipwise_geom::{
    Aabb2, Bvh, Chart, Part, Point2, Point3, PointIn, Polyline3, Rigid, Unit2, Unit3,
    plane2d::Region2, tolerance::ToleranceStage,
};
use chipwise_toolpath::{Contact, Feed, MoveKind, PoseSample};

/// Waterline pattern with an independent tool-axis policy supplied through
/// [`chipwise_camcore::pipeline::OpInput`]. The caller's chart defines the
/// origin and reference normal for the level family. Level geometry is
/// solved against the reference axis. With an independent axis policy, the
/// pipeline locates the cutter along the reference contact normals on the
/// loops and along the level axis on flat cleanup rows.
///
/// Set the operation's depth to the lowest allowed level. Select the standard
/// linker's `OrderingMode::ByRegion` for region-first, top-down ordering.
/// Use [`Self::fixed`] when the tool follows the reference axis exactly.
/// Attach an operation Selection to trim level loops and flat cleanup using
/// the shared resolver.
pub struct Waterline<'a> {
    /// Finished-part acceleration structure, shared across all levels.
    pub part: &'a Bvh<'a>,
    /// Stock to leave in mm, matching the operation's allowance.
    pub allowance: f64,
    /// Maximum axial spacing between regularly scheduled levels in mm.
    pub stepdown: f64,
    /// Detect upward-facing flat regions and finish them at their exact heights.
    pub detect_flats: bool,
    /// Largest normal deviation from the reference axis for flat detection, in radians.
    pub flat_angle_tolerance: f64,
    /// Maximum raster spacing for detected flats in mm.
    pub stepover: f64,
    /// Optional scallop height in mm. An analytic sphere with a ball cutter
    /// uses its meridional cusp envelope. Other surfaces use a local planar
    /// estimate from tessellated slopes and the cutter's rounded portion.
    pub max_scallop: Option<f64>,
}

impl<'a> Waterline<'a> {
    /// Preserve the cutter locations returned by the level solver for a fixed
    /// tool axis aligned with the chart's reference normal. The standard
    /// framework checks clearance and performs all linking for these poses.
    /// Pass the matching fixed policy and cut feed through the operation input.
    pub fn fixed(&self, axis: Unit3, cut_feed: f64) -> FixedWaterline<'_, 'a> {
        FixedWaterline {
            waterline: self,
            axis,
            cut_feed,
            pass_limit: None,
            crest_mm: None,
        }
    }
}

/// Exact-height form of [`Waterline`] for a fixed reference-aligned tool axis.
pub struct FixedWaterline<'p, 'a> {
    waterline: &'p Waterline<'a>,
    axis: Unit3,
    cut_feed: f64,
    pass_limit: Option<usize>,
    crest_mm: Option<f64>,
}

impl FixedWaterline<'_, '_> {
    /// Adapt level spacing and flat cleanup to a geometric crest target in mm.
    /// Use a ball mill with the fixed axis normal to the plane chart. Leave
    /// [`Waterline::max_scallop`] unset. Stepdown and flat stepover remain caps.
    /// For sampled evidence run [`crate::ridge::RidgeProbe::survey_crest`]
    /// on the linked cuts.
    pub fn with_crest(mut self, target_mm: f64) -> Self {
        self.crest_mm = Some(target_mm);
        self
    }

    /// Limit generation to an initial prefix for a planning probe.
    pub fn prefix(mut self, passes: usize) -> Self {
        self.pass_limit = Some(passes);
        self
    }
}

impl Pattern for Waterline<'_> {
    fn contact_domain(&self) -> Option<&chipwise_camcore::select::ContactDomain> {
        Some(chipwise_camcore::select::ContactDomain::mesh())
    }

    fn guide_footprint(&self) -> GuideFootprint {
        GuideFootprint::Tip
    }

    fn requires_containment_overlap(&self) -> bool {
        true
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_passes(ctx, None, None, ctx.region)
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        self.generate_passes(ctx, None, Some(selection), region)
    }
}

impl Pattern for FixedWaterline<'_, '_> {
    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        contours: &[chipwise_geom::plane2d::Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        if self.crest_mm.is_none() {
            return self.waterline.generate_on(ctx, contours);
        }
        Err(crate::crest::boundary_only(ctx))
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        _env: &PlanEnv<'_>,
        _scheduling: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        self.crest_mm?;
        crate::crest::check_job(ctx, job, self.waterline.allowance)
            .err()
            .map(Err)
    }

    fn contact_domain(&self) -> Option<&chipwise_camcore::select::ContactDomain> {
        Some(chipwise_camcore::select::ContactDomain::mesh())
    }

    fn guide_footprint(&self) -> GuideFootprint {
        self.waterline.guide_footprint()
    }

    fn requires_containment_overlap(&self) -> bool {
        self.waterline.requires_containment_overlap()
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.waterline
            .generate_passes(ctx, Some(self), None, ctx.region)
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        self.waterline
            .generate_passes(ctx, Some(self), Some(selection), region)
    }
}

impl Waterline<'_> {
    fn generate_passes(
        &self,
        ctx: &PatternCtx<'_>,
        fixed: Option<&FixedWaterline<'_, '_>>,
        selection: Option<&Selection>,
        legacy_region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        self.validate(ctx)?;
        let mesh = self.part.mesh();
        let frame = LevelFrame::new(ctx, mesh.bounds().center())?;
        if let Some(fixed) = fixed
            && (fixed.axis.angle_to(&frame.axis) > 1e-10
                || !fixed.cut_feed.is_finite()
                || fixed.cut_feed <= 0.0)
        {
            return Err(invalid(
                ctx,
                "Supply a positive cut feed and a fixed axis aligned with the waterline reference normal.",
            ));
        }
        let budget = ctx.tolerance;
        let contact_tolerance = budget.share(ToleranceStage::Contact);
        let local: Vec<_> = mesh.vertices().iter().map(|&p| frame.local(p)).collect();
        let radius = ctx.cutter.profile().max_radius() + self.allowance;
        let domain = Aabb2::from_points(local.iter().map(|p| p.truncate()))
            .expanded(radius + 4.0 * contact_tolerance);
        let top = local.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max) + self.allowance;
        let bottom = ctx
            .depth
            .max(local.iter().map(|p| p.z).fold(f64::INFINITY, f64::min));
        let feature = radius.max(8.0 * contact_tolerance);
        let options = LevelOptions {
            initial_spacing: 0.5 * feature,
            min_feature: feature,
        };
        // A reference-aligned cutter can skip flat cleanup when the
        // requested slopes exclude the entire flat-detection band.
        let flat_band_selected = selection
            .and_then(|selection| selection.slope)
            .is_none_or(|(min, _)| min <= self.flat_angle_tolerance);
        let flats = if self.detect_flats && (fixed.is_none() || flat_band_selected) {
            flats::detect(self, ctx, &frame, &local, bottom)?
        } else {
            Vec::new()
        };
        let needs_witness = selection.is_some_and(|selection| {
            matches!(selection.target, Target::Faces(_))
                || selection.slope.is_some()
                || selection.height.is_some()
        });
        let sample_fixed_loops = fixed.is_some() && needs_witness;
        let mode = match (fixed, selection, needs_witness) {
            (Some(_), Some(_), false) => PassMode::CheckOnly,
            (Some(fixed), _, _) => PassMode::Exact(fixed),
            (None, _, _) => PassMode::Locate,
        };
        let crest = fixed.and_then(|f| f.crest_mm).map(|target_mm| Crest {
            mesh,
            allowance_mm: self.allowance,
            target_mm,
        });
        let adaptive = if let Some(goal) = &crest {
            if self.max_scallop.is_some() {
                return Err(invalid(
                    ctx,
                    "Choose either fixed-axis crest control or the legacy waterline estimate.",
                ));
            }
            let family = Family::Levels {
                flat_triangles: flats
                    .iter()
                    .flat_map(|flat| flat.triangles.iter().copied())
                    .collect(),
            };
            Some(goal.schedule(ctx, selection, family, [bottom, top], self.stepdown)?)
        } else {
            None
        };
        let flat_pattern = Waterline {
            stepover: match crest {
                Some(goal) => self.stepover.min(goal.flat_pitch(ctx)?),
                None => self.stepover,
            },
            ..*self
        };
        let schedule = levels::schedule(self, ctx, &frame, &flats, [bottom, top], adaptive)?;
        // Small level loops can meet a positional budget with corners too
        // broad for a continuously varying lead/lean tangent. Reserve most
        // of that budget for the subsequent pose-by-pose contact solve.
        let level_budget = if fixed.is_some() {
            *budget
        } else {
            budget
                .scaled_to(budget.total() / 16.0)
                .map_err(|error| invalid(ctx, error.to_string()))?
        };
        let contact = LevelContact::new(self.part, ctx.cutter, self.allowance, &level_budget)
            .map_err(|error| contact_error(ctx, None, error))?;
        let locator = (fixed.is_none() || needs_witness)
            .then(|| Locator::new(self.part, ctx.cutter, self.allowance, budget))
            .transpose()
            .map_err(|error| contact_error(ctx, None, error))?;
        let mut passes = Vec::new();
        let pass_limit = fixed.and_then(|fixed| fixed.pass_limit);
        // Bound work in flight. Each chart also polls during refinement.
        for batch in schedule.chunks(8) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let charts = batch
                .iter()
                .map(|level| {
                    PlanarLevel::new(&contact, frame.chart_to_part, level.height)
                        .map(|chart| chart.with_stop(ctx.cancellation.flag()))
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| contact_error(ctx, None, error))?;
            for (level, result) in
                batch
                    .iter()
                    .zip(build_level_stack(&charts, domain, &options, &level_budget))
            {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let result = result.map_err(|error| contact_error(ctx, None, error))?;
                if let Some(spot) = result.unresolved.first() {
                    return Err(PlanError::new(
                        ctx.op,
                        Stage::Contact,
                        Some(frame.point(spot.bounds.center(), level.height)),
                        PlanErrorKind::ToleranceNotAchievable,
                        format!(
                            "Could not certify the waterline boundary at {:.6} mm ({:?}).",
                            level.height, spot.reason
                        ),
                    ));
                }
                for boundary in result.loops {
                    let points = boundary.tips.points();
                    let dense;
                    let tips = if sample_fixed_loops {
                        dense = sample_chords(ctx, points)?;
                        dense.as_slice()
                    } else {
                        points
                    };
                    let witnesses = locator
                        .as_ref()
                        .map(|locator| contacts(ctx, locator, &frame, tips, fixed.is_some()))
                        .transpose()?;
                    append_passes(
                        ctx,
                        &mut passes,
                        level.height,
                        tips,
                        frame.axis,
                        mode,
                        legacy_region,
                        witnesses.as_deref(),
                    )?;
                }
                for &index in &level.flats {
                    let Some(free) = &result.free else {
                        continue;
                    };
                    let row_ctx = PatternCtx {
                        region: legacy_region,
                        ..*ctx
                    };
                    for row in flats::rows(
                        &flat_pattern,
                        &row_ctx,
                        &frame,
                        level.height,
                        &flats[index],
                        free,
                    )? {
                        let ends = [row.from(), row.to()].map(|q| frame.point(q, level.height));
                        let (guides, witnesses) =
                            if let Some(locator) = locator.as_ref().filter(|_| fixed.is_some()) {
                                let guides = sample_chords(ctx, &ends)?;
                                let witnesses = probe_contacts(
                                    ctx,
                                    locator,
                                    frame.axis,
                                    &guides,
                                    std::iter::repeat(frame.axis),
                                    true,
                                )?;
                                (guides, Some(witnesses))
                            } else {
                                (ends.to_vec(), None)
                            };
                        append_passes(
                            ctx,
                            &mut passes,
                            level.height,
                            &guides,
                            frame.axis,
                            mode,
                            None,
                            witnesses.as_deref(),
                        )?;
                    }
                }
                if let Some(limit) = pass_limit
                    && passes.len() >= limit
                {
                    passes.truncate(limit);
                    return Ok(passes);
                }
            }
        }
        Ok(passes)
    }

    fn validate(&self, ctx: &PatternCtx<'_>) -> Result<(), PlanError> {
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if self.part.mesh().triangles().is_empty()
            || !ctx.depth.is_finite()
            || !self.allowance.is_finite()
            || self.allowance < 0.0
            || !positive(self.stepdown)
            || !positive(self.stepover)
            || !(0.0..std::f64::consts::FRAC_PI_2).contains(&self.flat_angle_tolerance)
            || self.max_scallop.is_some_and(|value| !positive(value))
        {
            return Err(invalid(
                ctx,
                "Supply a nonempty part, finite bottom and allowance, positive waterline spacing, and a valid flat angle.",
            ));
        }
        Ok(())
    }
}

struct LevelFrame {
    chart_to_part: Rigid<Chart, Part>,
    part_to_chart: Rigid<Part, Chart>,
    axis: Unit3,
}

impl LevelFrame {
    fn new(ctx: &PatternCtx<'_>, center: Point3) -> Result<Self, PlanError> {
        let chart_error = |error: chipwise_geom::GeomError| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                Some(center),
                PlanErrorKind::InvalidInput,
                error.to_string(),
            )
        };
        let q = ctx
            .chart
            .domain()
            .map(|bounds| bounds.center())
            .map_or_else(|| ctx.chart.to_chart(center), Ok)
            .map_err(chart_error)?;
        let sample = ctx.chart.lift(q, 0.0).map_err(chart_error)?;
        let u = ctx
            .chart
            .lift_tangent(q, 0.0, Unit2::X)
            .map_err(chart_error)?;
        let z = sample.normal.get();
        let y = Unit3::new(z.cross(u.get())).ok_or_else(|| {
            invalid(
                ctx,
                "The waterline reference tangent and axis must be independent.",
            )
        })?;
        let x = Unit3::new(y.get().cross(z)).ok_or_else(|| {
            invalid(
                ctx,
                "The waterline reference tangent and axis must be independent.",
            )
        })?;
        let chart_to_part = Rigid::from_axes(sample.point, x, y, 1e-12).map_err(chart_error)?;
        Ok(Self {
            chart_to_part,
            part_to_chart: chart_to_part.inverse(),
            axis: sample.normal,
        })
    }

    fn point(&self, q: Point2, height: f64) -> Point3 {
        self.chart_to_part
            .apply_point(PointIn::new(q.extend(height)))
            .into_inner()
    }

    fn local(&self, point: Point3) -> Point3 {
        self.part_to_chart
            .apply_point(PointIn::new(point))
            .into_inner()
    }
}

fn contacts(
    ctx: &PatternCtx<'_>,
    locator: &Locator<'_>,
    frame: &LevelFrame,
    tips: &[Point3],
    trim_blocked: bool,
) -> Result<Vec<Option<Contact>>, PlanError> {
    let unique = &tips[..tips.len() - 1];
    let n = unique.len();
    let directions = unique
        .iter()
        .enumerate()
        .map(|(i, &tip)| {
            let next = unique[(i + 1) % n];
            let prior = unique[(i + n - 1) % n];
            Unit3::new((next - prior).cross(frame.axis.get()))
                .or_else(|| Unit3::new((next - tip).cross(frame.axis.get())))
                .ok_or_else(|| invalid(ctx, "Waterline boundary contains a zero-length tangent."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut witnesses = probe_contacts(ctx, locator, frame.axis, unique, directions, trim_blocked)?;
    if let Some(first) = witnesses.first().copied() {
        witnesses.push(first);
    }
    Ok(witnesses)
}

fn probe_contacts(
    ctx: &PatternCtx<'_>,
    locator: &Locator<'_>,
    axis: Unit3,
    tips: &[Point3],
    directions: impl IntoIterator<Item = Unit3>,
    trim_blocked: bool,
) -> Result<Vec<Option<Contact>>, PlanError> {
    let probe = 2.0 * ctx.tolerance.share(ToleranceStage::Contact);
    let queries: Vec<_> = tips
        .iter()
        .zip(directions)
        .map(|(&guide, direction)| LocateQuery {
            guide,
            axis,
            direction,
            t_min: -probe,
            t_max: probe,
        })
        .collect();
    locator
        .locate_batch(&queries)
        .into_iter()
        .zip(tips)
        .map(|(result, &tip)| match result {
            Ok(witness) => Ok(witness.cc_normal.map(|normal| Contact {
                point: witness.cc_point,
                normal,
            })),
            // A probe can remain tangent to another face along its entire
            // cast. A fixed tip without a witness cannot qualify for contact
            // selection and is omitted before the resolver checks clearance.
            Err(ContactError::StartInCollision { .. }) if trim_blocked => Ok(None),
            Err(error) => Err(contact_error(ctx, Some(tip), error)),
        })
        .collect()
}

fn sample_chords(ctx: &PatternCtx<'_>, points: &[Point3]) -> Result<Vec<Point3>, PlanError> {
    // Explicit poses bypass resolver guide sampling. Bound the witness
    // spacing without changing the level-solver geometry.
    let mut samples = vec![points[0]];
    for ends in points.windows(2) {
        let [a, b] = [ends[0], ends[1]];
        let count = (a.distance(b) / 0.25).ceil().max(1.0) as usize;
        samples
            .try_reserve(count)
            .map_err(|_| invalid(ctx, "Too many waterline witness samples."))?;
        for i in 1..count {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            samples.push(a.lerp(b, i as f64 / count as f64));
        }
        samples.push(b);
    }
    Ok(samples)
}

#[derive(Clone, Copy)]
enum PassMode<'a, 'p, 'm> {
    Exact(&'a FixedWaterline<'p, 'm>),
    CheckOnly,
    Locate,
}

fn append_passes(
    ctx: &PatternCtx<'_>,
    passes: &mut Vec<Pass>,
    height: f64,
    points: &[Point3],
    reference_axis: Unit3,
    mode: PassMode<'_, '_, '_>,
    legacy_region: Option<&Region2>,
    witnesses: Option<&[Option<Contact>]>,
) -> Result<(), PlanError> {
    let contained = |p: Point3| {
        legacy_region.is_none_or(|region| {
            ctx.chart
                .to_chart(p)
                .is_ok_and(|q| region.signed_clearance(q) >= 0.0)
        })
    };
    let contact = |i: usize| witnesses.and_then(|points| points[i]);
    let has_witness = |i: usize| {
        !matches!(mode, PassMode::Exact(_)) || witnesses.is_none() || contact(i).is_some()
    };
    let mut start = None;
    for i in 1..=points.len() {
        let next_is_selected = i < points.len()
            && has_witness(i - 1)
            && has_witness(i)
            && contained(points[i - 1])
            && contained(points[i])
            && contained(points[i - 1].midpoint(points[i]));
        if next_is_selected {
            start.get_or_insert(i - 1);
        } else if let Some(start) = start.take() {
            let info = PassInfo::cut(
                u32::try_from(passes.len())
                    .map_err(|_| invalid(ctx, "Too many waterline passes."))?,
                height,
            );
            passes.push(if let PassMode::Exact(fixed) = mode {
                Pass::Poses {
                    info,
                    samples: (start..i)
                        .map(|j| PoseSample {
                            tip: points[j],
                            axis: fixed.axis,
                            kind: MoveKind::Cut,
                            feed: Feed::PerMinute(fixed.cut_feed),
                            contact: contact(j),
                            tag: Default::default(),
                        })
                        .collect(),
                }
            } else if matches!(mode, PassMode::CheckOnly) {
                Pass::Guide {
                    info,
                    path: Polyline3::new(points[start..i].to_vec())
                        .map_err(|error| invalid(ctx, error.to_string()))?,
                    projection: Some(Projection::CheckOnly),
                }
            } else {
                // Every locate starts at a nonnegative parameter. Back up from
                // the reference tip so tilting can move the tip in either
                // direction along the projection ray.
                let inset = ctx.cutter.profile().max_radius()
                    + 2.0 * ctx.tolerance.share(ToleranceStage::Contact);
                let vertices = points[start..i]
                    .iter()
                    .zip(start..i)
                    .map(|(&tip, j)| {
                        let axis = contact(j).map_or(reference_axis, |witness| witness.normal);
                        (tip - inset * axis.get(), axis)
                    })
                    .collect();
                let (points, directions): (Vec<_>, Vec<_>) = crate::smooth_guide::with_directions(
                    vertices,
                    ctx.tolerance.share(ToleranceStage::Fitting),
                )
                .into_iter()
                .unzip();
                let path =
                    Polyline3::new(points).map_err(|error| invalid(ctx, error.to_string()))?;
                if path.points().len() != directions.len() {
                    return Err(invalid(ctx, "A projected waterline guide lost a vertex."));
                }
                Pass::Guide {
                    info,
                    path,
                    projection: Some(if directions.iter().all(|axis| *axis == directions[0]) {
                        Projection::Fixed(directions[0])
                    } else {
                        Projection::PerVertex(directions)
                    }),
                }
            });
        }
    }
    Ok(())
}

fn invalid(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::InvalidInput,
        message,
    )
}

fn contact_error(ctx: &PatternCtx<'_>, fallback: Option<Point3>, error: ContactError) -> PlanError {
    let location = match &error {
        ContactError::NonFinite { location, .. }
        | ContactError::InvalidPushDirection { location } => *location,
        ContactError::ZeroDirection { location, .. }
        | ContactError::InvalidInterval { location, .. }
        | ContactError::InvalidGrid { location, .. }
        | ContactError::InvalidGuide { location, .. }
        | ContactError::Unsupported { location, .. }
        | ContactError::StartInCollision { location, .. }
        | ContactError::Precision { location }
        | ContactError::Clearance { location, .. } => Some(*location),
        _ => None,
    };
    let message = error.to_string();
    PlanError::new(
        ctx.op,
        Stage::Contact,
        location.or(fallback),
        PlanErrorKind::Contact(Box::new(error)),
        message,
    )
}
