//! Fixed-axis rest roughing with stock-clipped level regions.

use std::{collections::BTreeSet, sync::Mutex};

use chipwise_camcore::{
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
    select::{Selection, Target},
};
use chipwise_contact::{LevelContact, LevelOptions, PlanarLevel, build_level};
use chipwise_geom::{
    Aabb2, Bvh, Point2, Point3,
    plane2d::{
        BooleanOp, Contour2, ContourClassifier, EdgeKind, OffsetOptions, Plane2dError, Region2,
        Seg2,
    },
    tolerance::ToleranceStage,
};
use chipwise_toolpath::{Contact, Feed, MoveKind, MoveTag, PoseSample};
use rayon::prelude::*;

use crate::rest::{
    ReferenceTool, Residue, RestNote, RestNoteKind, RestSettings, RestSource, contact_error,
    invalid,
};

/// A fixed-axis rest roughing pattern using closed offset rings.
pub struct RestRough<'a> {
    /// Full protected part.
    pub part: &'a Bvh<'a>,
    /// Residue and allowance settings.
    pub settings: RestSettings,
    /// Maximum axial depth per level in mm.
    pub stepdown_mm: f64,
    /// Ring spacing in mm, capped by a quarter of the cutter diameter.
    pub stepover_mm: f64,
    /// Feed for explicit selected cuts, in mm/min.
    pub cut_feed: f64,
    /// Typed residue notes from this plan attempt.
    pub notes: &'a Mutex<Vec<RestNote>>,
}

impl Pattern for RestRough<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_selected(ctx, &Selection::default(), ctx.region)
    }

    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        _: &[chipwise_geom::plane2d::Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        Err(crate::rest::require_containment_area(ctx))
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        _region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        let mut residue = Residue::new(ctx, self.part, self.settings, selection)?;
        let radius = ctx.cutter.profile().max_radius();
        let spacing = self.stepover_mm.min(radius * 0.5);
        if !self.stepover_mm.is_finite()
            || spacing <= 0.0
            || !self.stepdown_mm.is_finite()
            || self.stepdown_mm <= 0.0
        {
            return Err(invalid(
                ctx,
                "Rest roughing needs positive axial and radial steps.",
            ));
        }
        let contact = LevelContact::new(
            self.part,
            ctx.cutter,
            self.settings.allowance_mm,
            ctx.tolerance,
        )
        .map_err(|error| contact_error(ctx, None, error))?;
        let reference_floor = match self.settings.source {
            RestSource::Reference(tool) if tool.corner_radius_mm == 0.0 => {
                let cutter = tool.cutter(ctx)?;
                let contact =
                    LevelContact::new(self.part, &cutter, tool.allowance_mm, ctx.tolerance)
                        .map_err(|error| contact_error(ctx, None, error))?;
                Some((tool, contact))
            }
            _ => None,
        };
        let options = OffsetOptions {
            tolerance_mm: ctx
                .tolerance
                .share(ToleranceStage::Contact)
                .clamp(1e-7, 0.001),
        };
        let mut result = Vec::new();
        let mut open_levels = BTreeSet::new();
        for component in &residue.components {
            let start = result.len();
            let domain = Aabb2 {
                min: component.bounds.min.truncate(),
                max: component.bounds.max.truncate(),
            }
            .expanded(radius + self.settings.overlap_mm);
            let top = component.bounds.max.z;
            let bottom = ctx.depth.max(component.bounds.min.z - self.stepdown_mm);
            let count = ((top - bottom) / self.stepdown_mm).ceil();
            if count > 10_000.0 {
                return Err(invalid(ctx, "Rest roughing needs too many levels."));
            }
            if top >= bottom {
                // Every level uses the same incoming snapshot. Collect in
                // descending height order before assigning the final pass IDs.
                let levels: Vec<_> = (1..=(count as usize).max(1))
                    .into_par_iter()
                    .map(|index| {
                        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                        let height = (top - index as f64 * self.stepdown_mm).max(bottom);
                        let spec = RingLevel {
                            domain,
                            height,
                            spacing,
                            options,
                        };
                        match level_region(
                            &residue,
                            self.part,
                            &contact,
                            reference_floor.as_ref(),
                            domain,
                            height,
                            spacing,
                            options,
                        )? {
                            LevelOutcome::Ready(level) => self
                                .level_passes(&residue, selection, &level, spec)
                                .map(LevelPasses::Ready),
                            LevelOutcome::OpenPartSection { location } => {
                                Ok(LevelPasses::OpenPartSection { height, location })
                            }
                        }
                    })
                    .collect();
                for level in levels {
                    match level? {
                        LevelPasses::Ready(passes) => {
                            for mut pass in passes {
                                let info = match &mut pass {
                                    Pass::Chart { info, .. }
                                    | Pass::Guide { info, .. }
                                    | Pass::Poses { info, .. } => info,
                                };
                                info.id = result.len() as u32;
                                result.push(pass);
                            }
                        }
                        LevelPasses::OpenPartSection { height, location } => {
                            if open_levels.insert(height.to_bits()) {
                                residue.notes.push(RestNote {
                                    kind: RestNoteKind::OpenPartSection { level_z_mm: height },
                                    location,
                                    volume_mm3: 0.0,
                                    max_thickness_mm: 0.0,
                                });
                            }
                        }
                    }
                }
            }
            if result.len() == start && component.volume > 0.0 {
                residue.notes.push(RestNote {
                    kind: RestNoteKind::Unreachable,
                    location: component.location,
                    volume_mm3: component.volume,
                    max_thickness_mm: component.thickness,
                });
            }
        }
        *self
            .notes
            .lock()
            .map_err(|error| invalid(ctx, error.to_string()))? = residue.notes;
        Ok(result)
    }
}

#[derive(Clone, Copy)]
struct RingLevel {
    domain: Aabb2,
    height: f64,
    spacing: f64,
    options: OffsetOptions,
}

enum LevelPasses {
    Ready(Vec<Pass>),
    OpenPartSection { height: f64, location: Point3 },
}

impl RestRough<'_> {
    fn level_passes(
        &self,
        residue: &Residue<'_>,
        selection: &Selection,
        level: &LevelRegion,
        spec: RingLevel,
    ) -> Result<Vec<Pass>, PlanError> {
        let RingLevel {
            domain,
            height,
            spacing,
            options,
        } = spec;
        let ctx = residue.ctx;
        if level.centres.components().is_empty() {
            return Ok(Vec::new());
        }
        let count = (domain.extent().max_element() / spacing).ceil();
        if count > 10_000.0 {
            return Err(invalid(ctx, "Rest roughing needs too many offset rings."));
        }
        let geometry = |error: Plane2dError| invalid(ctx, error.to_string());
        let free =
            ContourClassifier::new(&level.free, -options.tolerance_mm * 0.1).map_err(geometry)?;
        let front =
            ContourClassifier::new(&level.front, -options.tolerance_mm * 0.1).map_err(geometry)?;
        let mut stock_front = level.front.clone();
        let mut result = Vec::new();
        let mut append = |region: &Region2, allowed: &ContourClassifier<'_>, stock_front: u32| {
            for ring in region
                .components()
                .iter()
                .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes))
            {
                for run in clipped_ring(ctx, ring, allowed, options)? {
                    append_ring(
                        residue,
                        self.part,
                        selection,
                        run,
                        height,
                        stock_front,
                        spacing,
                        self.cut_feed,
                        &mut result,
                    )?;
                }
            }
            Ok::<_, PlanError>(())
        };
        // Trace material-offset rings without turning their clipped portions
        // into cutting chords along the part wall. Sweep the wall last.
        for index in 0..=count as usize {
            if stock_front.components().is_empty() {
                break;
            }
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            append(&stock_front, &free, index as u32)?;
            stock_front = next_ring(&level.front, &stock_front, spacing, index, options).map_err(
                |error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        Some(residue.frame.point(domain.center(), height)),
                        PlanErrorKind::ToleranceNotAchievable,
                        format!(
                            "Could not construct rest roughing ring {}. {error}",
                            index + 1
                        ),
                    )
                },
            )?;
        }
        append(&level.free, &front, count as u32 + 1)?;
        Ok(result)
    }
}

fn next_ring(
    front: &Region2,
    previous: &Region2,
    spacing: f64,
    index: usize,
    options: OffsetOptions,
) -> chipwise_geom::plane2d::Result<Region2> {
    let depth = spacing * (index + 1) as f64;
    let front_error = front.approximation().total_error_mm();
    // A nonempty offset retains or increases its input's approximation.
    // Once the previous ring has spent the incremental allowance, only a
    // direct offset can pass the original-front check.
    if index > 0 && previous.approximation().total_error_mm() - front_error <= options.tolerance_mm
    {
        // Erosion by a disk composes by adding radii. Eroding the previous
        // ring avoids reprocessing the stock scallops already removed from it.
        let incremental_options = OffsetOptions {
            tolerance_mm: (options.tolerance_mm * 0.5).max(1e-7),
        };
        if let Ok(candidate) = previous.offset(-spacing, incremental_options) {
            let candidate = candidate.region;
            let added_error = candidate.approximation().total_error_mm() - front_error;
            // Bound cumulative construction error, and check each boundary
            // against the original front as for a direct offset. Check possible
            // collapse by offsetting the original front as well.
            if !candidate.components().is_empty()
                && added_error <= options.tolerance_mm
                && candidate
                    .components()
                    .iter()
                    .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes))
                    .flat_map(|contour| contour.segments())
                    .all(|segment| {
                        [0.0, 0.5].into_iter().all(|fraction| {
                            let distance = front.signed_clearance(segment.point_at(fraction));
                            (distance - depth).abs() <= options.tolerance_mm
                        })
                    })
            {
                return Ok(candidate);
            }
        }
    }
    Ok(front.offset(-depth, options)?.region)
}

fn free_region(
    residue: &Residue<'_>,
    contact: &LevelContact<'_>,
    domain: Aabb2,
    height: f64,
    feature: f64,
    options: OffsetOptions,
) -> Result<Region2, PlanError> {
    let ctx = residue.ctx;
    let frame = residue.frame;
    let level = PlanarLevel::new(contact, frame.chart_to_part, height)
        .map_err(|error| contact_error(ctx, None, error))?;
    let feature = feature.max(options.tolerance_mm * 8.0);
    // A grid station can coincide with a mesh seam or a contact
    // tangency. Shift the fibre stations before reporting an unresolved level.
    let mut failed = None;
    for factor in [0.5, 0.51, 0.43] {
        let result = build_level(
            &level,
            domain.expanded(options.tolerance_mm * factor),
            &LevelOptions {
                initial_spacing: factor * feature,
                min_feature: feature * 1.1,
            },
            ctx.tolerance,
        )
        .map_err(|error| contact_error(ctx, None, error))?;
        if let Some(region) = result.free {
            return Ok(region);
        }
        failed = result.unresolved.first().copied();
    }
    let Some(spot) = failed else {
        return Ok(Region2::default());
    };
    Err(PlanError::new(
        ctx.op,
        Stage::Contact,
        Some(frame.point(spot.bounds.center(), height)),
        PlanErrorKind::ToleranceNotAchievable,
        format!(
            "Could not resolve the rest roughing level boundary ({:?}).",
            spot.reason
        ),
    ))
}

/// Section and cutter-centre regions for one roughing level.
#[derive(Default)]
pub(crate) struct LevelRegion {
    pub(crate) centres: Region2,
    free: Region2,
    front: Region2,
}

pub(crate) enum LevelOutcome {
    Ready(LevelRegion),
    OpenPartSection { location: Point3 },
}

/// Compute the admissible tool-centre region for one level independently of
/// the filler. A future adaptive filler can consume these same regions.
pub(crate) fn level_region(
    residue: &Residue<'_>,
    part: &Bvh<'_>,
    contact: &LevelContact<'_>,
    reference: Option<&(ReferenceTool, LevelContact<'_>)>,
    domain: Aabb2,
    height: f64,
    spacing: f64,
    options: OffsetOptions,
) -> Result<LevelOutcome, PlanError> {
    let ctx = residue.ctx;
    let frame = residue.frame;
    // Query inside the cutting slab. At a coplanar floor, the section below
    // would still include the plate that is intentionally retained.
    let sample_height = height + residue.settings.tolerance_mm * 0.5;
    // The stock this level cuts is what stands above it. A slice near the
    // level cannot tell a floor that earlier roughing cut to this height
    // from stock (#139).
    let section_frame = frame
        .level(height)
        .map_err(|error| invalid(ctx, error.to_string()))?;
    let section = ctx
        .stock
        .map(|stock| {
            stock.section_above(&section_frame, Some(domain), residue.settings.tolerance_mm)
        })
        .transpose()
        .map_err(|error| invalid(ctx, error.to_string()))?;
    if section
        .as_ref()
        .is_some_and(|section| section.region.components().is_empty())
    {
        return Ok(LevelOutcome::Ready(LevelRegion::default()));
    }
    let free = free_region(
        residue,
        contact,
        domain,
        height,
        ctx.cutter.profile().max_radius(),
        options,
    )?;
    if free.components().is_empty() {
        return Ok(LevelOutcome::Ready(LevelRegion::default()));
    }
    let weld_budget = ctx.tolerance.share(ToleranceStage::Tessellation);
    let origin = frame.point(Point2::ZERO, sample_height);
    let part_section = |weld| {
        part.section_plane(origin, frame.axis, weld)
            .map_err(|error| invalid(ctx, error.to_string()))
    };
    let mut nominal = part_section(weld_budget.min(0.005))?;
    // Keep seams and small features as distinct as the mesh permits. If
    // independent faces leave open loops, use the remaining weld budget.
    for weld in [0.01, weld_budget] {
        if nominal.iter().all(|path| path.closed) || weld_budget <= 0.005 {
            break;
        }
        nominal = part_section(weld.min(weld_budget))?;
        if weld >= weld_budget {
            break;
        }
    }
    let open = nominal
        .iter()
        .find(|path| !path.closed)
        .map(|path| path.polyline.points()[0]);
    let nominal = if open.is_some() {
        None
    } else {
        let contours = nominal
            .iter()
            .map(|path| {
                let points = path.polyline.points();
                let bulges: Vec<_> = points[..points.len() - 1]
                    .iter()
                    .map(|&p| {
                        let q = frame.local(p);
                        [q.x, q.y, 0.0]
                    })
                    .collect();
                Contour2::from_bulges(&bulges, true, options.tolerance_mm)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| invalid(ctx, error.to_string()))?;
        Some(
            Region2::from_contours(contours, options.tolerance_mm)
                .map_err(|error| invalid(ctx, error.to_string()))?,
        )
    };
    let geometry = |error: Plane2dError| {
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            Some(frame.point(domain.center(), height)),
            PlanErrorKind::ToleranceNotAchievable,
            error.to_string(),
        )
    };
    let blank = Region2::rectangle(domain.min, domain.max).map_err(geometry)?;
    let stock = section.as_ref().map_or(&blank, |section| &section.region);
    let removed = if let Some((tool, contact)) = reference {
        // A flat cutter can remove a point at this height exactly when
        // a valid cutter centre lies within one radius at that height.
        let radius = tool.diameter_mm * 0.5;
        let centres = free_region(
            residue,
            contact,
            domain.expanded(radius),
            sample_height,
            radius,
            options,
        )?;
        Some(centres.offset(radius, options).map_err(geometry)?.region)
    } else {
        None
    };
    let sample_radius = ctx
        .cutter
        .profile()
        .radius_at(sample_height - height)
        .unwrap_or(0.0);
    let make_level = || -> chipwise_geom::plane2d::Result<LevelRegion> {
        let mut material = match nominal {
            Some(nominal) => {
                stock
                    .boolean(&nominal, BooleanOp::Difference, options)?
                    .region
            }
            None => {
                // The accessible footprint at the sample slice is the union of
                // cutter disks over the free centres. Usable cutting centres
                // are still clipped to the contact solution below.
                let footprint = free.offset(sample_radius, options)?.region;
                stock
                    .boolean(&footprint, BooleanOp::Intersection, options)?
                    .region
            }
        };
        if let Some(removed) = removed {
            material = material
                .boolean(&removed, BooleanOp::Difference, options)?
                .region;
        }
        // Keep the first ring inside the material's cutting footprint. At the
        // full-radius offset the cutter would only touch the stock boundary.
        let inset = spacing.min(sample_radius * 0.5);
        let reachable = material.offset(sample_radius - inset, options)?.region;
        let free = if let Some(selected) = ctx.region {
            free.boolean(selected, BooleanOp::Intersection, options)?
                .region
        } else {
            free
        };
        let centres = free
            .boolean(&reachable, BooleanOp::Intersection, options)?
            .region;
        Ok(LevelRegion {
            centres,
            free,
            front: reachable,
        })
    };
    match (make_level(), open) {
        (Ok(level), _) => Ok(LevelOutcome::Ready(level)),
        (
            Err(Plane2dError::Topology(_) | Plane2dError::Kernel(_) | Plane2dError::Resolution(_)),
            Some(location),
        ) => Ok(LevelOutcome::OpenPartSection { location }),
        (Err(error), _) => Err(geometry(error)),
    }
}

fn clipped_ring(
    ctx: &PatternCtx<'_>,
    ring: &Contour2,
    allowed: &ContourClassifier<'_>,
    options: OffsetOptions,
) -> Result<Vec<Vec<Seg2>>, PlanError> {
    let geometry = |error: chipwise_geom::plane2d::Plane2dError| invalid(ctx, error.to_string());
    let mut runs = Vec::new();
    let mut run = Vec::new();
    for edge in allowed.classify(ring).map_err(geometry)? {
        if edge.kind != EdgeKind::Closed {
            if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
            continue;
        }
        let length = edge.segment.length() * (edge.fraction.end - edge.fraction.start);
        if length <= 1e-8 {
            continue;
        }
        run.push(edge.subsegment(options.tolerance_mm).map_err(geometry)?);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    // A connected cut can straddle the contour's arbitrary starting vertex.
    // Keep that cut together when the formerly separated runs share an endpoint.
    if runs.len() > 1 && runs[0][0].from() == runs.last().unwrap().last().unwrap().to() {
        let mut tail = runs.pop().unwrap();
        tail.append(&mut runs[0]);
        runs[0] = tail;
    }
    Ok(runs)
}

fn append_ring(
    residue: &Residue<'_>,
    part: &Bvh<'_>,
    selection: &Selection,
    mut ring: Vec<Seg2>,
    height: f64,
    stock_front: u32,
    spacing: f64,
    cut_feed: f64,
    result: &mut Vec<Pass>,
) -> Result<(), PlanError> {
    let ctx = residue.ctx;
    // Each offset assumes the swept strip of its predecessor. Keep
    // this fact on every clipped run, including pose-filtered pieces.
    let info = |id| PassInfo {
        stock_front: Some(stock_front),
        ..PassInfo::cut(id, height)
    };
    let filtered_by_level = matches!(residue.settings.source,
        RestSource::Reference(tool) if tool.corner_radius_mm == 0.0);
    if matches!(selection.target, Target::WholePart)
        && selection.slope.is_none()
        && selection.height.is_none()
        && (filtered_by_level || matches!(residue.settings.source, RestSource::InProcess))
    {
        // A closed ring can start at any of its vertices without changing its
        // path or winding. Use the nearest vertex to the previous cut at this
        // level, preserving shell order and leaving linking to the verifier.
        if ring.first().unwrap().from() == ring.last().unwrap().to()
            && let Some(Pass::Chart { info, path, .. }) = result.last()
            && info.depth == height
            && let Some(previous) = path.segments.last()
        {
            let end = previous.to();
            let seam = ring
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    a.from()
                        .distance_squared(end)
                        .total_cmp(&b.from().distance_squared(end))
                })
                .map_or(0, |(index, _)| index);
            ring.rotate_left(seam);
        }
        result.push(Pass::Chart {
            info: info(result.len() as u32),
            path: ChartPath::new(ring),
            projection: Some(Projection::CheckOnlyAnalytic),
        });
        return Ok(());
    }
    let pitch = spacing.min(residue.settings.tolerance_mm * 2.0);
    let mut samples = Vec::new();
    let flush = |samples: &mut Vec<PoseSample>, result: &mut Vec<Pass>| {
        if samples.len() > 1 {
            result.push(Pass::Poses {
                info: info(result.len() as u32),
                samples: std::mem::take(samples),
            });
        } else {
            samples.clear();
        }
    };
    for segment in ring {
        let count = (segment.length() / pitch).ceil().max(1.0) as usize;
        if count > 100_000 {
            return Err(invalid(
                ctx,
                "Rest roughing selection needs too many samples.",
            ));
        }
        for index in 0..=count {
            let tip = residue
                .frame
                .point(segment.point_at(index as f64 / count as f64), height);
            if samples
                .last()
                .is_some_and(|previous: &PoseSample| previous.tip.distance(tip) < 1e-9)
            {
                continue;
            }
            let Some(hit) = part.closest_point(tip, f64::MAX) else {
                flush(&mut samples, result);
                continue;
            };
            let face = part.mesh().face_of()[hit.triangle as usize];
            let Some(normal) = part.mesh().triangle_normal(hit.triangle) else {
                flush(&mut samples, result);
                continue;
            };
            let witness = hit.point
                + normal.get() * (residue.settings.allowance_mm + residue.settings.tolerance_mm);
            let preferred = (residue.frame.local(tip) - residue.frame.local(hit.point)).truncate();
            if !crate::rest::chosen_face(selection, face)
                || !filtered_by_level && !residue.in_reference(witness, preferred)?
            {
                flush(&mut samples, result);
                continue;
            }
            samples.push(PoseSample {
                tip,
                axis: residue.frame.axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(cut_feed),
                contact: Some(Contact {
                    point: hit.point,
                    normal,
                }),
                tag: MoveTag {
                    source: vec![face.0],
                    ..Default::default()
                },
            });
        }
    }
    flush(&mut samples, result);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_rings_track_original_erosion_through_split_and_collapse() {
        let options = OffsetOptions {
            tolerance_mm: 0.001,
        };
        let contour = Contour2::from_bulges(
            &[
                [0.0, 0.0, 0.0],
                [5.0, 0.0, 0.0],
                [5.0, 2.0, 0.0],
                [8.0, 2.0, 0.0],
                [8.0, 0.0, 0.0],
                [13.0, 0.0, 0.0],
                [13.0, 5.0, 0.0],
                [8.0, 5.0, 0.0],
                [8.0, 3.0, 0.0],
                [5.0, 3.0, 0.0],
                [5.0, 5.0, 0.0],
                [0.0, 5.0, 0.0],
            ],
            true,
            options.tolerance_mm,
        )
        .unwrap();
        let front = Region2::from_contours(vec![contour], options.tolerance_mm).unwrap();
        let spacing = 0.3;
        let mut previous = front.clone();
        for index in 0..9 {
            let incremental = next_ring(&front, &previous, spacing, index, options).unwrap();
            let depth = spacing * (index + 1) as f64;
            let direct = front.offset(-depth, options).unwrap().region;
            assert_eq!(incremental.components().len(), direct.components().len());
            for ring in incremental
                .components()
                .iter()
                .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes))
            {
                for segment in ring.segments() {
                    for fraction in [0.0, 0.25, 0.5, 0.75] {
                        let point = segment.point_at(fraction);
                        assert!(direct.signed_clearance(point).abs() <= options.tolerance_mm);
                    }
                }
            }
            previous = incremental;
        }
        assert!(previous.components().is_empty());
    }
}
