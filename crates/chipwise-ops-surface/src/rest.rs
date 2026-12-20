//! Residue sources shared by the fixed-axis rest strategies.

use std::f64::consts::TAU;
mod finish;
pub use finish::{FinishPattern, RestFinish};

use chipwise_camcore::{
    chart::StandardChart,
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
    select::{Selection, Target},
};
use chipwise_contact::{ContactError, LocateQuery, Locator, locate::Contact};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::plane2d::Region2;
use chipwise_geom::{
    Aabb3, Bvh, Chart, FaceId, Part, Point2, Point3, PointIn, Rigid, Unit3, UnitIn,
};

/// Geometry of a nominal previous cutter and the stock it left on the part.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ReferenceTool {
    /// Cutter diameter in mm.
    pub diameter_mm: f64,
    /// Nose radius in mm. Zero denotes a flat end and half the diameter a ball.
    pub corner_radius_mm: f64,
    /// Uniform machining allowance of the previous operation.
    pub allowance_mm: f64,
}

/// Source of excess material.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RestSource {
    /// Use the stock supplied by the operation chain.
    #[default]
    InProcess,
    /// Use the nominal cutter envelope, intersected with stock when supplied.
    Reference(ReferenceTool),
}

/// Parameters common to the three rest strategies.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RestSettings {
    /// Source of the residual material.
    pub source: RestSource,
    /// Uniform allowance to retain, in mm.
    pub allowance_mm: f64,
    /// Excess thickness below which stock is ignored, in mm.
    pub tolerance_mm: f64,
    /// Connected components below this volume are skipped.
    pub min_volume_mm3: f64,
    /// Extra distance across the boundary of a cut region, in mm.
    pub overlap_mm: f64,
}

/// Reason a stock region or cutting level was skipped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RestNoteKind {
    /// The sampled volume is smaller than the minimum set by the operation.
    BelowMinimumVolume,
    /// No reachable cutting pass was found for this region and selection.
    Unreachable,
    /// The nominal part section is open at this cutting level.
    OpenPartSection {
        /// Scheduled cutting level along the chart axis, in mm.
        level_z_mm: f64,
    },
}

/// Diagnostic about stock left in the part frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RestNote {
    /// Why the region or cutting level was skipped.
    pub kind: RestNoteKind,
    /// Thickest residue sample or open section endpoint, in the part frame.
    pub location: Point3,
    /// Sampled region volume above the allowance and tolerance, in mm³. Zero for section notes.
    pub volume_mm3: f64,
    /// Maximum sampled thickness beyond the allowance, in mm. Zero for section notes.
    pub max_thickness_mm: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct RestFrame {
    pub(crate) chart_to_part: Rigid<Chart, Part>,
    pub(crate) axis: Unit3,
}

impl RestFrame {
    pub(crate) fn new(ctx: &PatternCtx<'_>) -> Result<Self, PlanError> {
        let Some(StandardChart::Plane(chart_to_part)) = ctx.chart.standard() else {
            return Err(pattern_error(
                ctx,
                PlanErrorKind::UnsupportedChart,
                "Rest machining requires a planar fixed-axis chart.",
            ));
        };
        let axis = chart_to_part.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
        Ok(Self {
            chart_to_part,
            axis,
        })
    }

    pub(crate) fn point(self, q: Point2, height: f64) -> Point3 {
        self.chart_to_part
            .apply_point(PointIn::new(q.extend(height)))
            .into_inner()
    }

    pub(crate) fn local(self, point: Point3) -> Point3 {
        self.chart_to_part
            .inverse()
            .apply_point(PointIn::new(point))
            .into_inner()
    }

    pub(crate) fn local_bounds(self, bounds: Aabb3) -> Aabb3 {
        let mut local = Aabb3::empty();
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                for z in [bounds.min.z, bounds.max.z] {
                    local.include_point(self.local(Point3::new(x, y, z)));
                }
            }
        }
        local
    }

    pub(crate) fn level(self, height: f64) -> Result<Rigid<Chart, Part>, chipwise_geom::GeomError> {
        let [x, y] = [Unit3::X, Unit3::Y].map(|unit| {
            self.chart_to_part
                .apply_unit(UnitIn::new(unit))
                .into_inner()
        });
        Rigid::from_axes(self.point(Point2::ZERO, height), x, y, 1e-9)
    }
}

pub(crate) struct Component {
    pub(crate) bounds: Aabb3,
    pub(crate) location: Point3,
    pub(crate) volume: f64,
    pub(crate) thickness: f64,
}

pub(crate) struct Residue<'a> {
    pub(crate) ctx: &'a PatternCtx<'a>,
    pub(crate) frame: RestFrame,
    pub(crate) settings: RestSettings,
    pub(crate) components: Vec<Component>,
    pub(crate) notes: Vec<RestNote>,
    pub(crate) heights: [f64; 2],
    reference: Option<(ReferenceTool, Locator<'a>)>,
}

impl<'a> Residue<'a> {
    pub(crate) fn new(
        ctx: &'a PatternCtx<'a>,
        part: &'a Bvh<'a>,
        settings: RestSettings,
        selection: &Selection,
    ) -> Result<Self, PlanError> {
        let frame = RestFrame::new(ctx)?;
        if [
            settings.allowance_mm,
            settings.tolerance_mm,
            settings.min_volume_mm3,
            settings.overlap_mm,
        ]
        .into_iter()
        .any(|v| !v.is_finite() || v < 0.0)
            || settings.tolerance_mm == 0.0
            || !(settings.allowance_mm + settings.tolerance_mm).is_finite()
        {
            return Err(invalid(
                ctx,
                "Rest settings need positive tolerance and finite nonnegative stock, volume and overlap.",
            ));
        }
        let reference = match settings.source {
            RestSource::InProcess if ctx.stock.is_none() => {
                return Err(invalid(
                    ctx,
                    "In-process rest machining needs an incoming stock view.",
                ));
            }
            RestSource::InProcess => None,
            RestSource::Reference(tool) => {
                let cutter = tool.cutter(ctx)?;
                let locator = Locator::new(part, &cutter, tool.allowance_mm, ctx.tolerance)
                    .map_err(|error| contact_error(ctx, None, error))?;
                Some((tool, locator))
            }
        };
        let local = Aabb3::from_points(part.mesh().vertices().iter().map(|&p| frame.local(p)));
        if local.is_empty() {
            return Err(invalid(ctx, "Rest machining needs a nonempty part."));
        }
        let mut components = Vec::new();
        let mut notes = Vec::new();
        if let Some(stock) = ctx.stock {
            let radius = ctx.cutter.profile().max_radius() + settings.overlap_mm;
            let chart_bounds = ctx
                .region
                .map(Region2::bounds)
                .or_else(|| ctx.chart.domain());
            let scoped = if let Target::Faces(faces) = &selection.target {
                let selected = Aabb3::from_points(
                    faces
                        .iter()
                        .flat_map(|&face| {
                            part.mesh()
                                .face_triangle_ranges(face)
                                .iter()
                                .flat_map(|range| range.clone())
                        })
                        .flat_map(|i| part.mesh().triangle(i as u32))
                        .flatten()
                        .map(|p| frame.local(p)),
                );
                if selected.is_empty() {
                    return Err(invalid(
                        ctx,
                        "The rest operation has no matching target faces.",
                    ));
                }
                selected.expanded(radius)
            } else {
                let top = local.max.z + local.extent().max_element();
                let domain = chart_bounds.unwrap_or(chipwise_geom::Aabb2 {
                    min: local.min.truncate() - Point2::splat(radius),
                    max: local.max.truncate() + Point2::splat(radius),
                });
                Aabb3 {
                    min: domain.min.extend(ctx.depth),
                    max: domain.max.extend(top),
                }
            };
            let xy = chart_bounds.map_or(scoped, |region| {
                let region = region.expanded(radius);
                Aabb3 {
                    min: scoped.min.max(region.min.extend(scoped.min.z)),
                    max: scoped.max.min(region.max.extend(scoped.max.z)),
                }
            });
            let mut world = Aabb3::empty();
            if !xy.is_empty() {
                for x in [xy.min.x, xy.max.x] {
                    for y in [xy.min.y, xy.max.y] {
                        for z in [xy.min.z.max(ctx.depth), xy.max.z] {
                            if z <= xy.max.z {
                                world.include_point(frame.point(Point2::new(x, y), z));
                            }
                        }
                    }
                }
            }
            let regions = if world.is_empty() {
                Vec::new()
            } else {
                stock
                    .rest_regions_in(
                        part.mesh(),
                        settings.allowance_mm + settings.tolerance_mm,
                        world,
                    )
                    .map_err(|error| invalid(ctx, error.to_string()))?
                    .regions
            };
            for region in regions {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                if let Target::Faces(faces) = &selection.target
                    && !region.faces.iter().any(|face| faces.contains(face))
                {
                    continue;
                }
                let bounds = frame.local_bounds(region.bounds);
                if ctx.region.is_some_and(|area| {
                    !area.bounds().intersects(
                        &chipwise_geom::Aabb2 {
                            min: bounds.min.truncate(),
                            max: bounds.max.truncate(),
                        }
                        .expanded(settings.overlap_mm),
                    )
                }) {
                    continue;
                }
                if region.volume_mm3 < settings.min_volume_mm3 {
                    notes.push(RestNote {
                        kind: RestNoteKind::BelowMinimumVolume,
                        location: region.representative,
                        volume_mm3: region.volume_mm3,
                        max_thickness_mm: region.max_thickness_mm - settings.allowance_mm,
                    });
                } else {
                    components.push(Component {
                        bounds,
                        location: region.representative,
                        volume: region.volume_mm3,
                        thickness: region.max_thickness_mm - settings.allowance_mm,
                    });
                }
            }
        } else {
            components.push(Component {
                bounds: local,
                location: frame.point(
                    local.min.midpoint(local.max).truncate(),
                    local.min.midpoint(local.max).z,
                ),
                volume: 0.0,
                thickness: f64::INFINITY,
            });
        }
        let reference_allowance = reference
            .as_ref()
            .map_or(0.0, |(tool, _)| tool.allowance_mm);
        Ok(Self {
            ctx,
            frame,
            settings,
            components,
            notes,
            reference,
            heights: [
                local.min.z - 1.0,
                local.max.z + settings.allowance_mm.max(reference_allowance) + 1.0,
            ],
        })
    }

    pub(crate) fn contact(&self, locator: &Locator<'_>, q: Point2) -> Result<Contact, PlanError> {
        let query = self.contact_query(q);
        locator
            .locate(&query)
            .map_err(|error| contact_error(self.ctx, Some(query.guide), error))
    }

    pub(crate) fn contacts(
        &self,
        locator: &Locator<'_>,
        points: impl IntoIterator<Item = Point2>,
    ) -> Result<Vec<Contact>, PlanError> {
        let queries: Vec<_> = points.into_iter().map(|q| self.contact_query(q)).collect();
        locator
            .locate_batch(&queries)
            .into_iter()
            .zip(queries)
            .map(|(result, query)| {
                result.map_err(|error| contact_error(self.ctx, Some(query.guide), error))
            })
            .collect()
    }

    fn contact_query(&self, q: Point2) -> LocateQuery {
        LocateQuery::axial(
            self.frame.point(q, self.heights[0]),
            self.frame.axis,
            0.0,
            self.heights[1] - self.heights[0],
        )
    }

    pub(crate) fn in_stock(&self, point: Point3) -> Result<bool, PlanError> {
        self.ctx.stock.map_or(Ok(true), |stock| {
            stock
                .occupied(point)
                .map(|occupancy| occupancy.inside)
                .map_err(|error| {
                    PlanError::new(
                        self.ctx.op,
                        Stage::Pattern,
                        Some(point),
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                })
        })
    }

    pub(crate) fn in_reference(&self, point: Point3, preferred: Point2) -> Result<bool, PlanError> {
        let Some((tool, locator)) = &self.reference else {
            return Ok(true);
        };
        let p = self.frame.local(point);
        let radius = tool.diameter_mm / 2.0;
        let corner = tool.corner_radius_mm;
        let reachable = |offset: Point2| -> Result<bool, PlanError> {
            let radial = offset.length().min(radius);
            let rounded = (radial - (radius - corner)).max(0.0);
            let nose = corner - (corner * corner - rounded * rounded).max(0.0).sqrt();
            let contact = self.contact(locator, p.truncate() + offset)?;
            Ok(!contact.touched
                || self.frame.local(contact.tip).z + nose <= p.z + locator.numerical_tolerance())
        };
        if reachable(Point2::ZERO)? {
            return Ok(false);
        }
        // First try the surface-normal direction, then search the neighbourhood
        // of possible cutter centres from the profile axis out to its flank.
        for i in 1..=4 {
            if reachable(preferred.normalize_or_zero() * (radius * f64::from(i) / 4.0))? {
                return Ok(false);
            }
        }
        for i in 1..=4 {
            for j in 0..16 {
                let (sin, cos) = (TAU * f64::from(j) / 16.0).sin_cos();
                if reachable(Point2::new(cos, sin) * (radius * f64::from(i) / 4.0))? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn excess_at(&self, witness: Point3, normal: Unit3) -> Result<bool, PlanError> {
        let point =
            witness + normal.get() * (self.settings.allowance_mm + self.settings.tolerance_mm);
        if !self.in_stock(point)? {
            return Ok(false);
        }
        let preferred = (self.frame.local(point) - self.frame.local(witness)).truncate();
        self.in_reference(point, preferred)
    }
}

impl ReferenceTool {
    pub(crate) fn cutter(self, ctx: &PatternCtx<'_>) -> Result<Cutter, PlanError> {
        let radius = self.diameter_mm / 2.0;
        if !self.diameter_mm.is_finite()
            || self.diameter_mm <= 0.0
            || !(0.0..=radius).contains(&self.corner_radius_mm)
            || !self.allowance_mm.is_finite()
            || self.allowance_mm < 0.0
        {
            return Err(invalid(
                ctx,
                "Reference cutter needs a positive diameter, a corner radius from zero to half its diameter, and nonnegative allowance.",
            ));
        }
        let diameter = self.diameter_mm;
        let shape = if self.corner_radius_mm == 0.0 {
            CutterShape::Flat { diameter }
        } else if self.corner_radius_mm == radius {
            CutterShape::Ball { diameter }
        } else {
            CutterShape::Bull {
                diameter,
                corner_radius: self.corner_radius_mm,
            }
        };
        Cutter::new(shape, self.diameter_mm).map_err(|error| invalid(ctx, error.to_string()))
    }
}

pub(crate) fn chosen_face(selection: &Selection, face: FaceId) -> bool {
    match &selection.target {
        Target::WholePart => true,
        Target::Faces(faces) => faces.contains(&face),
    }
}

pub(crate) fn require_containment_area(ctx: &PatternCtx<'_>) -> PlanError {
    invalid(
        ctx,
        "Rest machining needs a containment area. Use a centre, inside or outside boundary.",
    )
}

pub(crate) fn invalid(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    pattern_error(ctx, PlanErrorKind::InvalidInput, message)
}

fn pattern_error(
    ctx: &PatternCtx<'_>,
    kind: PlanErrorKind,
    message: impl Into<String>,
) -> PlanError {
    let location = ctx
        .chart
        .lift(Point2::ZERO, ctx.depth)
        .ok()
        .map(|point| point.point);
    PlanError::new(ctx.op, Stage::Pattern, location, kind, message)
}

pub(crate) fn contact_error(
    ctx: &PatternCtx<'_>,
    location: Option<Point3>,
    error: ContactError,
) -> PlanError {
    let message = error.to_string();
    PlanError::new(
        ctx.op,
        Stage::Contact,
        location,
        PlanErrorKind::Contact(Box::new(error)),
        message,
    )
}
