//! Resolve chart-space selection before pass generation.

use std::f64::consts::PI;

use chipwise_contact::DistanceSource;
use chipwise_geom::{
    Aabb2, Aabb3, FaceId, Point2, Point3, Polyline3, TriMesh, Vec2,
    glam::DMat2,
    plane2d::{BooleanOp, Contour2, OffsetOptions, Plane2dError, Region2, Seg2},
    region::restrict_faces,
    tolerance::ToleranceStage,
};
use chipwise_stockview::StockView;

use super::{
    AvoidGeometry, BoundaryGeometry, Target, ToolContainment, mesh_triangles, projection, reach,
};
use crate::{
    chart::{ChartGeometry, StandardChart},
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};

pub(crate) struct SelectionRegion {
    pub(crate) region: Option<Region2>,
    pub(crate) on: Vec<Contour2>,
    pub(crate) deviation_mm: f64,
    pub(crate) level_stretches: Option<[f64; 2]>,
    area: Vec<Rule>,
    footprints: Vec<FootprintRule>,
    target: Option<Region2>,
    on_groups: Vec<Vec<Contour2>>,
}

struct Rule {
    region: Region2,
    excluded: bool,
}

// Keep the uncompensated contour in the physical metric of this level.
// A disc of radius r fits whenever the signed distance to the permitted
// side, including the authored offset, is at least r.
struct FootprintRule {
    physical: Region2,
    chart_bounds: Aabb2,
    scale: Vec2,
    shift: f64,
    outside: bool,
}

impl SelectionRegion {
    pub(crate) fn is_active(&self, include_target: bool) -> bool {
        !self.area.is_empty()
            || !self.on_groups.is_empty()
            || (include_target && self.target.is_some())
    }

    pub(crate) fn contains(
        &self,
        chart: &dyn ChartGeometry,
        point: Point2,
        tolerance: f64,
        include_target: bool,
    ) -> bool {
        self.signed_clearance(chart, point, include_target) >= -tolerance
    }

    pub(crate) fn signed_clearance(
        &self,
        chart: &dyn ChartGeometry,
        point: Point2,
        include_target: bool,
    ) -> f64 {
        self.on_groups.iter().fold(
            self.area_clearance(chart, point, include_target),
            |best, contours| {
                best.min(contours.iter().fold(f64::NEG_INFINITY, |near, contour| {
                    near.max(periodic_clearance(chart, point, contour.bounds(), |q| {
                        -contour.closest_point(q).distance(q)
                    }))
                }))
            },
        )
    }

    /// Intersect directed chart intervals with every original area rule.
    /// A Boolean pattern seed may have snapped or flattened its boundaries.
    /// Never transfer that approximation to the authorized lift.
    pub(crate) fn line_intervals(
        &self,
        line: Seg2,
    ) -> Result<Vec<std::ops::Range<f64>>, Plane2dError> {
        let mut kept = Vec::from_iter(std::iter::once(0.0_f64..1.0));
        for rule in &self.area {
            let mut allowed = rule.region.segment_intervals(line)?;
            if rule.excluded {
                let mut start = 0.0;
                let mut outside = Vec::new();
                for inside in allowed {
                    if start < inside.start {
                        outside.push(start..inside.start);
                    }
                    start = inside.end;
                }
                if start < 1.0 {
                    outside.push(start..1.0);
                }
                allowed = outside;
            }
            let mut intersection = Vec::new();
            let mut j = 0;
            for span in kept {
                while j < allowed.len() && allowed[j].end <= span.start {
                    j += 1;
                }
                for other in allowed[j..].iter().take_while(|r| r.start < span.end) {
                    intersection.push(span.start.max(other.start)..span.end.min(other.end));
                }
            }
            kept = intersection;
        }
        Ok(kept)
    }

    pub(crate) fn has_footprints(&self) -> bool {
        !self.footprints.is_empty()
    }

    pub(crate) fn footprint_clearance(&self, chart: &dyn ChartGeometry, point: Point2) -> f64 {
        self.footprints.iter().fold(f64::INFINITY, |best, rule| {
            let distance = periodic_clearance(chart, point, rule.chart_bounds, |q| {
                rule.physical.signed_clearance(q * rule.scale)
            });
            best.min(if rule.outside { -distance } else { distance } + rule.shift)
        })
    }

    fn area_clearance(
        &self,
        chart: &dyn ChartGeometry,
        point: Point2,
        include_target: bool,
    ) -> f64 {
        let distance_to = |region: &Region2| {
            periodic_clearance(chart, point, region.bounds(), |q| {
                region.signed_clearance(q)
            })
        };
        let target = if include_target {
            self.target.as_ref()
        } else {
            None
        };
        let initial = target.map_or(f64::INFINITY, distance_to);
        self.area.iter().fold(initial, |distance, rule| {
            let clearance = distance_to(&rule.region);
            distance.min(if rule.excluded { -clearance } else { clearance })
        })
    }
}

pub(crate) fn derive_region(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    depth: f64,
    explicit_targets: bool,
) -> Result<SelectionRegion, PlanError> {
    let select = job.selection();
    let error = |kind, message| PlanError::new(&job.op, Stage::Pattern, None, kind, message);
    let invalid = |message| error(PlanErrorKind::InvalidInput, message);
    let empty = |description: &str| {
        error(
            PlanErrorKind::RegionEmpty,
            format!("The machining region is empty after {description}."),
        )
    };
    let geometry = |description: &str, detail: Plane2dError| {
        invalid(format!("Could not construct {description}. {detail}"))
    };
    let mut result = SelectionRegion {
        region: None,
        level_stretches: None,
        on: Vec::new(),
        deviation_mm: 0.0,
        area: Vec::new(),
        footprints: Vec::new(),
        target: None,
        on_groups: Vec::new(),
    };
    for (name, limits, domain) in [
        ("slope", select.slope, (0.0, PI)),
        ("height", select.height, (-f64::MAX, f64::MAX)),
    ] {
        if let Some((min, max)) = limits
            && !(min.is_finite()
                && max.is_finite()
                && domain.0 <= min
                && min <= max
                && max <= domain.1)
        {
            return Err(invalid(format!("Supply a finite increasing {name} range.")));
        }
    }
    let target = match &select.target {
        Target::WholePart => None,
        Target::Faces(faces) => {
            if faces.is_empty() {
                return Err(empty("selecting no target faces"));
            }
            check_faces(env.part, faces).map_err(invalid)?;
            Some(restrict_faces(env.part, faces))
        }
    };
    if select.containment.is_empty() && select.avoid.is_empty() && target.is_none() {
        return Ok(result);
    }
    result.region = job.region.cloned();
    let chart = job.chart;
    validate_periods(chart).map_err(|detail| geometry("the chart branch", detail))?;
    let share = env.tolerance.share(ToleranceStage::Tessellation);
    let options = OffsetOptions {
        tolerance_mm: (share / 16.0).clamp(1.0e-7, 0.01),
    };
    let radius = env.assembly.cutter().profile().max_radius();
    let mut construction = Construction {
        chart,
        options,
        depth,
        deviation_mm: 0.0,
    };
    // The supplied region establishes the branch. A filled containment can
    // bound an otherwise unbounded pattern, subject to its material domain.
    if let Some(explicit) = job.region
        && (!select.containment.is_empty()
            || select
                .avoid
                .iter()
                .any(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. })))
    {
        result.area.push(Rule {
            region: explicit.clone(),
            excluded: false,
        });
    }

    if !explicit_targets
        && select.containment.is_empty()
        && let Some(subset) = &target
    {
        let mesh = subset
            .materialize(env.part)
            .map_err(|detail| geometry("the target faces", detail.into()))?;
        // A drive face limits contact, not the cutter centre. Keep the
        // tip-only footprint separate: a pattern may still override an
        // individual guide with CheckOnly, which has no contact witness.
        let reach = reach::within_reach(
            chart,
            mesh_triangles(&mesh),
            radius + env.tolerance.total(),
            depth,
        )
        .map_err(|detail| geometry("the target face silhouette", detail))?;
        let mut footprint = |triangles: &[[Point3; 3]]| {
            let shadow = construction
                .shadow(triangles.iter().copied(), 0.0)
                .map_err(|detail| geometry("the target face silhouette", detail))?;
            let mut region = job.region.cloned();
            construction
                .intersect(&mut region, shadow.pattern)
                .map_err(|detail| geometry("the target region", detail))?;
            Ok::<_, PlanError>(region)
        };
        result.target = footprint(&reach)?;
        // Limit support normalization to one triangle-union grid step.
        let resolution = (options.tolerance_mm / 128.0).min(share);
        result.region = match reach::guide_triangles(job, env, &mesh, reach, resolution) {
            Some(guides) => {
                let region = footprint(&guides.triangles)?;
                construction.deviation_mm += guides.deviation_mm;
                region
            }
            None => result.target.clone(),
        };
        if result.region.as_ref().is_some_and(is_empty) {
            return Err(empty("projecting the selected target faces"));
        }
    }

    // Check overlap at the pattern's starting level. Other levels reuse
    // the operation's material and apply their own containment offsets.
    let check_material = depth == job.depth
        && chart.standard().is_some()
        && job.pattern.requires_containment_overlap();
    let mut material = None;
    let mut exclusions = Vec::new();
    for (index, boundary) in select.containment.iter().enumerate() {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        let name = format!("containment boundary {}", index + 1);
        let delta = boundary.tool.center_limit_offset(radius, boundary.offset);
        if !delta.is_finite() {
            return Err(invalid(format!("Supply a finite offset for {name}.")));
        }
        let shadow = match &boundary.geometry {
            BoundaryGeometry::Chart(contour) => {
                construction.contours(std::slice::from_ref(contour), delta)
            }
            BoundaryGeometry::ChartLoops(loops) => construction.contours(loops, delta),
            BoundaryGeometry::Part(path) => construction.edge_loop(path, delta),
            BoundaryGeometry::TargetSilhouette => {
                if let Some(subset) = &target {
                    let mesh = subset
                        .materialize(env.part)
                        .map_err(|detail| geometry(&name, detail.into()))?;
                    construction.shadow(mesh_triangles(&mesh), delta)
                } else {
                    construction.shadow(mesh_triangles(env.part), delta)
                }
            }
            BoundaryGeometry::StockSilhouette => {
                let stock = env.stock.ok_or_else(|| {
                    invalid("Supply incoming stock to use its silhouette for containment.".into())
                })?;
                let triangles = stock_triangles(stock).map_err(|detail| {
                    invalid(format!("Could not read the stock silhouette. {detail}"))
                })?;
                construction.shadow(triangles, delta)
            }
        }
        .map_err(|detail| geometry(&name, detail))?;
        if matches!(
            boundary.tool,
            ToolContainment::Inside | ToolContainment::Outside
        ) {
            result.footprints.push(
                construction
                    .footprint(
                        &shadow.source,
                        -boundary.offset,
                        boundary.tool == ToolContainment::Outside,
                    )
                    .map_err(|detail| geometry(&name, detail))?,
            );
        }
        let shape = shadow.pattern;

        match boundary.tool {
            ToolContainment::On => {
                if is_empty(&shape) {
                    return Err(empty(&name));
                }
                let on = if matches!(
                    boundary.geometry,
                    BoundaryGeometry::TargetSilhouette | BoundaryGeometry::StockSilhouette
                ) {
                    silhouette_contours(chart, &shape, options.tolerance_mm)
                        .map_err(|detail| geometry(&name, detail))?
                } else {
                    contours(&shape).cloned().collect()
                };
                if on.is_empty() {
                    return Err(empty(&name));
                }
                result.on_groups.push(on);
            }
            ToolContainment::Outside => {
                result.area.push(Rule {
                    region: shadow.sample.unwrap_or_else(|| shape.clone()),
                    excluded: true,
                });
                exclusions.push(shape);
            }
            ToolContainment::Center | ToolContainment::Inside | ToolContainment::Overhang => {
                result.area.push(Rule {
                    region: shadow.sample.unwrap_or_else(|| shape.clone()),
                    excluded: false,
                });
                let region = construction
                    .intersect(&mut result.region, shape)
                    .map_err(|detail| geometry(&name, detail))?;
                if is_empty(region) {
                    return Err(empty(&name));
                }
                // A stock silhouette is the union of every triangle of the
                // stock's boundary. Skip building it when a point well inside
                // the region is already known to lie over stock.
                if check_material
                    && !env.stock.is_some_and(|stock| {
                        stock_under_region(chart, stock, region, options.tolerance_mm)
                    })
                {
                    let material_name = if env.stock.is_some() {
                        "the incoming stock"
                    } else {
                        "the part"
                    };
                    let support = material.get_or_insert_with(|| {
                        let shadow = if let Some(stock) = env.stock {
                            let triangles = stock_triangles(stock).map_err(|detail| {
                                invalid(format!("Could not read the stock silhouette. {detail}"))
                            })?;
                            construction.shadow(triangles, 0.0)
                        } else {
                            construction.shadow(mesh_triangles(env.part), 0.0)
                        };
                        shadow.map(|shadow| shadow.pattern).map_err(|detail| {
                            geometry(&format!("the silhouette of {material_name}"), detail)
                        })
                    });
                    let support = support.as_ref().map_err(Clone::clone)?;
                    let overlap = construction
                        .combine(region, support, BooleanOp::Intersection)
                        .map_err(|detail| geometry(&name, detail))?;
                    if is_empty(&overlap) {
                        return Err(error(
                            PlanErrorKind::RegionEmpty,
                            format!(
                                "Containment boundary {} leaves no selected area over {material_name}. Move or resize the boundary to overlap {material_name}.",
                                index + 1
                            ),
                        ));
                    }
                }
            }
        }
    }
    if let Some(on) = result.on_groups.first() {
        result.on.clone_from(on);
    }

    for zone in &select.avoid {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        let name = format!("avoid zone '{}'", zone.name);
        if zone.name.trim().is_empty() || !zone.clearance.is_finite() || zone.clearance < 0.0 {
            return Err(invalid(
                "Supply a name and finite nonnegative clearance for every avoid zone.".into(),
            ));
        }
        let shape = match &zone.geometry {
            AvoidGeometry::Boundary { contour, tool } => {
                let delta = match tool {
                    ToolContainment::Inside => zone.clearance - radius,
                    ToolContainment::Outside => zone.clearance + radius,
                    ToolContainment::On | ToolContainment::Center => zone.clearance,
                    ToolContainment::Overhang => {
                        return Err(invalid(format!(
                            "Overhang is not a keep-out rule for {name}."
                        )));
                    }
                };
                let shadow = construction
                    .contours(std::slice::from_ref(contour), delta)
                    .map_err(|detail| geometry(&name, detail))?;
                if *tool == ToolContainment::Outside {
                    result.footprints.push(
                        construction
                            .footprint(&shadow.source, -zone.clearance, true)
                            .map_err(|detail| geometry(&name, detail))?,
                    );
                }
                let shape = shadow.pattern;
                result.area.push(Rule {
                    region: shape.clone(),
                    excluded: true,
                });
                shape
            }
            AvoidGeometry::Faces(faces) => {
                if faces.is_empty() {
                    return Err(invalid(format!("Select at least one face for {name}.")));
                }
                check_faces(env.part, faces)
                    .map_err(|detail| invalid(format!("{name}. {detail}")))?;
                let mesh = restrict_faces(env.part, faces)
                    .materialize(env.part)
                    .map_err(|detail| geometry(&name, detail.into()))?;
                construction
                    .shadow(mesh_triangles(&mesh), zone.clearance + radius)
                    .map(|shadow| shadow.pattern)
                    .map_err(|detail| geometry(&name, detail))?
            }
            AvoidGeometry::ProtectedFaces(_)
            | AvoidGeometry::ProtectedFlat { .. }
            | AvoidGeometry::RetainedFlat { .. } => continue,
            AvoidGeometry::Volume(mesh) => construction
                .shadow(mesh_triangles(mesh), zone.clearance + radius)
                .map(|shadow| shadow.pattern)
                .map_err(|detail| geometry(&name, detail))?,
        };
        exclusions.push(shape);
    }

    if result.region.is_none()
        && !exclusions.is_empty()
        && let Some(domain) = chart.domain()
    {
        result.region = Some(
            Region2::rectangle(domain.min, domain.max)
                .map_err(|detail| geometry("the chart domain", detail))?,
        );
    }
    if let Some(ref mut region) = result.region {
        for exclusion in exclusions {
            *region = construction
                .combine(region, &exclusion, BooleanOp::Difference)
                .map_err(|detail| geometry("the machining region", detail))?;
            if is_empty(region) {
                return Err(empty("applying the containment and avoid zones"));
            }
        }
    }

    if chart.standard().is_none() && !result.area.is_empty() {
        if chart.uniform_metric() {
            let at = result.area[0].region.bounds().center();
            let level = construction
                .level(at)
                .map_err(|detail| geometry("the chart metric", detail))?;
            result.level_stretches = Some([level.min, level.max]);
        } else if result
            .area
            .iter()
            .any(|r| r.region.approximation().total_error_mm() > 0.0)
        {
            return Err(invalid("A varying chart needs exact source contours to certify the physical trim tolerance.".into()));
        }
    }
    result.deviation_mm = construction.deviation_mm;
    if result.deviation_mm > share {
        return Err(error(
            PlanErrorKind::ToleranceNotAchievable,
            "The selection boundary exceeds the tessellation tolerance. Simplify the boundary or increase the tolerance.".into(),
        ));
    }
    Ok(result)
}

fn check_faces(mesh: &TriMesh, faces: &[FaceId]) -> Result<(), String> {
    if let Some(face) = faces
        .iter()
        .find(|face| mesh.face_triangle_ranges(**face).is_empty())
    {
        Err(format!(
            "Face {} has no triangles in the operation's part.",
            face.0
        ))
    } else {
        Ok(())
    }
}

fn stock_triangles(stock: &dyn StockView) -> Result<Vec<[Point3; 3]>, String> {
    let source = stock.distance_source().map_err(|error| error.to_string())?;
    let mut triangles = Vec::new();
    if let Some(bounds) = source.bounds() {
        source
            .boundary_candidates(&bounds, &mut |triangle| triangles.push(triangle.vertices))
            .map_err(|error| error.to_string())?;
    }
    Ok(triangles)
}

/// Whether some point well inside the region has stock on the chart normal
/// through it, so that the region and the stock's silhouette share area.
///
/// This certifies an overlap and never rules one out: false means only that
/// none of the few points tried was found over stock, and the caller then
/// builds the silhouette. The stock is asked whether points along each normal
/// are in material, which needs no boundary mesh. A point is tried only when
/// it is further inside the region than the boundary approximation and the
/// stock's sampling error together, so that material on its normal is area
/// the two share.
fn stock_under_region(
    chart: &dyn ChartGeometry,
    stock: &dyn StockView,
    region: &Region2,
    tolerance: f64,
) -> bool {
    if !matches!(chart.standard(), Some(StandardChart::Plane(_))) {
        return false;
    }
    let Some(bounds) = stock.material_bounds() else {
        return false;
    };
    let area = region.bounds();
    if area.is_empty() {
        return false;
    }
    let margin = 16.0 * tolerance + stock.sampling_error();
    // The middle of the region's box first, then the points around it.
    const FRACTIONS: [f64; 3] = [0.5, 0.25, 0.75];
    FRACTIONS
        .into_iter()
        .flat_map(|u| FRACTIONS.map(|v| area.min + area.extent() * Vec2::new(u, v)))
        .filter(|&q| region.signed_clearance(q) > margin)
        .any(|q| stock_on_normal(chart, stock, bounds, q))
}

/// Whether a point on the chart normal through the chart point is in stock.
fn stock_on_normal(
    chart: &dyn ChartGeometry,
    stock: &dyn StockView,
    bounds: Aabb3,
    q: Point2,
) -> bool {
    let Ok(lifted) = chart.lift(q, 0.0) else {
        return false;
    };
    let (origin, direction) = (lifted.point, lifted.normal.get());
    // The part of the normal line inside the stock's box.
    let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
    for axis in 0..3 {
        let (from, step) = (origin[axis], direction[axis]);
        let (low, high) = (bounds.min[axis], bounds.max[axis]);
        if step == 0.0 {
            if from < low || from > high {
                return false;
            }
        } else {
            let (a, b) = ((low - from) / step, (high - from) / step);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
    }
    if !(near.is_finite() && far.is_finite() && near < far) {
        return false;
    }
    const SAMPLES: u32 = 32;
    let points: Vec<_> = (0..SAMPLES)
        .map(|i| {
            let along = (f64::from(i) + 0.5) / f64::from(SAMPLES);
            origin + direction * (near + (far - near) * along)
        })
        .collect();
    stock
        .occupied_batch(&points)
        .into_iter()
        .any(|occupancy| occupancy.is_ok_and(|occupancy| occupancy.inside))
}

struct Construction<'a> {
    chart: &'a dyn ChartGeometry,
    options: OffsetOptions,
    depth: f64,
    deviation_mm: f64,
}

struct ShadowRegion {
    source: Region2,
    pattern: Region2,
    // Extra coverage across the clipping window preserves sample membership
    // through a seam where the filled pattern region has a synthetic edge.
    sample: Option<Region2>,
}

impl Construction<'_> {
    fn intersect<'a>(
        &mut self,
        region: &'a mut Option<Region2>,
        shape: Region2,
    ) -> Result<&'a Region2, Plane2dError> {
        let combined = match region.take() {
            Some(previous) => self.combine(&previous, &shape, BooleanOp::Intersection)?,
            None => shape,
        };
        Ok(region.insert(combined))
    }

    fn combine(
        &mut self,
        left: &Region2,
        right: &Region2,
        op: BooleanOp,
    ) -> Result<Region2, Plane2dError> {
        let tiled = copy_to_bounds(self.chart, right, left.bounds(), self.options)?;
        if is_empty(&tiled) && op == BooleanOp::Difference {
            return Ok(left.clone());
        }
        let result = left.boolean(&tiled, op, self.options)?;
        if !self.chart.uniform_metric() {
            // Only a seed for the pattern. The original area rules, before
            // Boolean quantization, determine membership on the chart path.
            return Ok(result.region);
        }
        let stretch = self.level(left.bounds().center())?.max.max(1.0);
        self.deviation_mm = self
            .deviation_mm
            .max(result.approximation.total_error_mm() * stretch);
        Ok(result.region)
    }

    fn contours(
        &mut self,
        contours: &[Contour2],
        delta: f64,
    ) -> Result<ShadowRegion, Plane2dError> {
        let source = Region2::from_contours(contours.to_vec(), self.options.tolerance_mm)?;
        let pattern = self.offset(&source, delta)?;
        Ok(ShadowRegion {
            source,
            pattern,
            sample: None,
        })
    }

    fn edge_loop(&mut self, path: &Polyline3, delta: f64) -> Result<ShadowRegion, Plane2dError> {
        let (source, correction) =
            projection::edge_loop(self.chart, path, self.options.tolerance_mm)?;
        let pattern = self.offset(&source, delta)?;
        let stretch = self.scale(source.bounds().center())?.max_element();
        self.deviation_mm = self
            .deviation_mm
            .max((pattern.approximation().total_error_mm() + correction) * stretch);
        Ok(ShadowRegion {
            source,
            pattern,
            sample: None,
        })
    }

    fn shadow(
        &mut self,
        triangles: impl IntoIterator<Item = [Point3; 3]>,
        delta: f64,
    ) -> Result<ShadowRegion, Plane2dError> {
        let minimum_stretch = self.scale(Point2::ZERO)?.min_element();
        let pad = delta.abs() / minimum_stretch;
        let projected = projection::shadow(self.chart, triangles, pad, self.options.tolerance_mm)?;
        let mut region = self.offset(&projected.region, delta)?;
        let mut sample = None;
        if let Some(window) = projected.window
            && !is_empty(&region)
            && (!window.contains_point(region.bounds().min)
                || !window.contains_point(region.bounds().max))
        {
            let clip = Region2::rectangle(window.min, window.max)?;
            let result = region.boolean(&clip, BooleanOp::Intersection, self.options)?;
            self.deviation_mm = self.deviation_mm.max(result.approximation.total_error_mm());
            sample = Some(std::mem::replace(&mut region, result.region));
        }
        if projected.correction_mm > 0.0 {
            let stretch = self.scale(Point2::ZERO)?.max_element().max(1.0);
            self.deviation_mm = self
                .deviation_mm
                .max((projected.correction_mm + region.approximation().total_error_mm()) * stretch);
        }
        Ok(ShadowRegion {
            source: projected.region,
            pattern: region,
            sample,
        })
    }

    fn footprint(
        &mut self,
        source: &Region2,
        shift: f64,
        outside: bool,
    ) -> Result<FootprintRule, Plane2dError> {
        if self.chart.standard().is_none() || !self.chart.uniform_metric() {
            return Err(Plane2dError::Resolution(
                "tool-edge containment requires an analytic plane or cylinder chart with a uniform level metric",
            ));
        }
        let chart_bounds = source.bounds();
        let scale = self.scale(if chart_bounds.is_empty() {
            Point2::ZERO
        } else {
            chart_bounds.center()
        })?;
        let physical = transform_region(
            source,
            DMat2::from_diagonal(scale),
            self.options.tolerance_mm,
            self.options.tolerance_mm / (4.0 * scale.max_element().max(1.0)),
        )?;
        if scale.x != scale.y {
            self.deviation_mm = self
                .deviation_mm
                .max(physical.approximation().total_error_mm() + self.options.tolerance_mm);
        }
        Ok(FootprintRule {
            physical,
            chart_bounds,
            scale,
            shift,
            outside,
        })
    }

    fn scale(&self, at: Point2) -> Result<Vec2, Plane2dError> {
        let metric = self.chart.metric(at, self.depth)?;
        let scale = Vec2::new(metric.uu.sqrt(), metric.vv.sqrt());
        if metric.uv != 0.0 || !scale.is_finite() || scale.min_element() <= 0.0 {
            return Err(Plane2dError::Resolution(
                "selection offsets require a positive orthogonal chart metric",
            ));
        }
        Ok(scale)
    }

    // A constant positive-definite metric is an intrinsic length model.
    // It says nothing about the projection of a tilted cutter footprint.
    fn level(&self, at: Point2) -> Result<LevelMap, Plane2dError> {
        let metric = self.chart.metric(at, self.depth)?;
        let a = metric.uu.sqrt();
        let b = metric.uv / a;
        let c = (metric.vv - b * b).sqrt();
        // Cholesky map L: |L q|² = qᵀ G q. Both singular values follow
        // from their sum and product, without subtracting near-equals.
        let map = DMat2::from_cols(Vec2::new(a, 0.0), Vec2::new(b, c));
        let max = if b == 0.0 {
            a.max(c)
        } else {
            (chipwise_trig::hypot(a + c, b) + chipwise_trig::hypot(a - c, b)) * 0.5
        };
        let min = (a / max) * c;
        if !(a > 0.0
            && c > 0.0
            && max.is_finite()
            && min > 0.0
            && map.determinant().is_finite()
            && map.determinant() > 0.0
            && map.inverse().is_finite())
        {
            return Err(Plane2dError::Resolution(
                "selection requires a positive definite chart metric",
            ));
        }
        Ok(LevelMap { map, min, max })
    }

    fn offset(&mut self, region: &Region2, delta: f64) -> Result<Region2, Plane2dError> {
        if delta == 0.0 || is_empty(region) {
            let error = region.approximation().total_error_mm();
            if error > 0.0 && !is_empty(region) {
                if !self.chart.uniform_metric() {
                    return Err(Plane2dError::Resolution(
                        "a varying chart needs exact source contours to certify the physical trim tolerance",
                    ));
                }
                self.deviation_mm = self
                    .deviation_mm
                    .max(error * self.level(region.bounds().center())?.max);
            }
            return Ok(region.clone());
        }
        if !self.chart.uniform_metric() {
            return Err(Plane2dError::Resolution(
                "selection offsets require a uniform metric at the pass depth",
            ));
        }
        let level = self.level(region.bounds().center())?;
        let tol = self.options.tolerance_mm;
        let physical = transform_region(region, level.map, tol, tol / (4.0 * level.max))?;
        let result = physical.offset(delta, self.options)?;
        let output = transform_region(
            &result.region,
            level.map.inverse(),
            tol / level.max,
            tol / 4.0,
        )?;
        let source = region.approximation().total_error_mm() * level.max;
        let rescale = if similarity(level.map) {
            0.0
        } else {
            tol / 2.0
        };
        self.deviation_mm = self
            .deviation_mm
            .max(source + result.approximation.total_error_mm() + rescale);
        Ok(output)
    }
}

fn is_empty(region: &Region2) -> bool {
    region.components().is_empty()
}

fn contours(region: &Region2) -> impl Iterator<Item = &Contour2> {
    region
        .components()
        .iter()
        .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
}

// Clipping a wrapping silhouette to one turn creates edges at the chart
// seam. They close the area representation but do not describe tool traces.
fn silhouette_contours(
    chart: &dyn ChartGeometry,
    region: &Region2,
    tolerance: f64,
) -> Result<Vec<Contour2>, Plane2dError> {
    let bounds = region.bounds();
    if !chart
        .period()
        .is_some_and(|period| period.y > 0.0 && (bounds.extent().y - period.y).abs() <= tolerance)
    {
        return Ok(contours(region).cloned().collect());
    }
    let is_seam = |segment: &Seg2| {
        matches!(segment, Seg2::Line { from, to } if [bounds.min.y, bounds.max.y].into_iter().any(|seam| {
            (from.y - seam).abs().max((to.y - seam).abs()) <= tolerance
        }))
    };
    let mut traces = Vec::new();
    for contour in contours(region) {
        let segments = contour.segments();
        let Some(first_seam) = segments.iter().position(is_seam) else {
            traces.push(contour.clone());
            continue;
        };
        let mut trace = Vec::new();
        for segment in segments
            .iter()
            .cycle()
            .skip(first_seam + 1)
            .take(segments.len())
        {
            if !is_seam(segment) {
                trace.push(*segment);
            } else if !trace.is_empty() {
                traces.push(Contour2::new(std::mem::take(&mut trace), false, tolerance)?);
            }
        }
    }
    Ok(traces)
}

struct LevelMap {
    map: DMat2,
    min: f64,
    max: f64,
}

fn similarity(map: DMat2) -> bool {
    map.y_axis.x == 0.0 && map.x_axis.x == map.y_axis.y
}

// Circular arcs become ellipses under a non-similarity. Flatten in the
// input coordinates, budgeting one quarter of the physical tolerance
// on the way into the metric and one quarter on the way back.
fn transform_region(
    region: &Region2,
    map: DMat2,
    tol: f64,
    chord: f64,
) -> Result<Region2, Plane2dError> {
    if map == DMat2::IDENTITY {
        return Ok(region.clone());
    }
    let mut loops = Vec::new();
    for contour in contours(region) {
        if !similarity(map)
            && contour
                .segments()
                .iter()
                .any(|seg| matches!(seg, Seg2::Arc { .. }))
        {
            loops.push(projection::polygon(
                contour
                    .flatten(chord)?
                    .points()
                    .iter()
                    .map(|q| map * *q)
                    .collect(),
            )?);
        } else {
            loops.push(map_contour(contour, |q| map * q, tol)?);
        }
    }
    Region2::from_contours(loops, tol)
}

fn map_contour(
    contour: &Contour2,
    point: impl Fn(Point2) -> Point2,
    tolerance: f64,
) -> Result<Contour2, Plane2dError> {
    let segments = contour
        .segments()
        .iter()
        .map(|seg| match *seg {
            Seg2::Line { from, to } => Seg2::Line {
                from: point(from),
                to: point(to),
            },
            Seg2::Arc {
                from,
                to,
                center,
                ccw,
            } => Seg2::Arc {
                from: point(from),
                to: point(to),
                center: point(center),
                ccw,
            },
        })
        .collect();
    Contour2::new(segments, true, tolerance)
}

fn validate_periods(chart: &dyn ChartGeometry) -> Result<(), Plane2dError> {
    let period = chart.period().unwrap_or(Vec2::ZERO);
    if period.is_finite() && period.x == 0.0 && period.y >= 0.0 {
        Ok(())
    } else {
        Err(Plane2dError::Resolution(
            "selection expects the cylinder arc length in the second chart coordinate",
        ))
    }
}

/// Intersect two regions in the first region's chart branch, including translated
/// copies of the second region wherever the chart is periodic.
pub fn intersect_chart_regions(
    chart: &dyn ChartGeometry,
    left: &Region2,
    right: &Region2,
    options: OffsetOptions,
) -> Result<Region2, Plane2dError> {
    let tiled = copy_to_bounds(chart, right, left.bounds(), options)?;
    Ok(left
        .boolean(&tiled, BooleanOp::Intersection, options)?
        .region)
}

/// Tile a region onto every periodic branch overlapping the given chart window.
pub fn copy_to_bounds(
    chart: &dyn ChartGeometry,
    region: &Region2,
    bounds: Aabb2,
    options: OffsetOptions,
) -> Result<Region2, Plane2dError> {
    let source = region.bounds();
    if is_empty(region)
        || bounds.is_empty()
        || source.max.x < bounds.min.x
        || source.min.x > bounds.max.x
    {
        return Ok(Region2::default());
    }
    let Some(period) = chart.period().map(|p| p.y).filter(|p| *p > 0.0) else {
        return Ok(if source.intersects(&bounds) {
            region.clone()
        } else {
            Region2::default()
        });
    };
    let first = ((bounds.min.y - source.max.y) / period).ceil();
    let last = ((bounds.max.y - source.min.y) / period).floor();
    if !first.is_finite()
        || !last.is_finite()
        || last - first > 128.0
        || first.abs().max(last.abs()) > i64::MAX as f64 / 2.0
    {
        return Err(Plane2dError::Resolution(
            "selection spans too many chart turns",
        ));
    }
    let mut result = Region2::default();
    for turn in first as i64..=last as i64 {
        let copy = if turn == 0 {
            region.clone()
        } else {
            let delta = Vec2::new(0.0, turn as f64 * period);
            let contours = contours(region)
                .map(|contour| map_contour(contour, |q| q + delta, options.tolerance_mm))
                .collect::<Result<Vec<_>, _>>()?;
            Region2::from_contours(contours, options.tolerance_mm)?
        };
        result = result.boolean(&copy, BooleanOp::Union, options)?.region;
    }
    Ok(result)
}

fn periodic_clearance(
    chart: &dyn ChartGeometry,
    point: Point2,
    bounds: Aabb2,
    distance: impl Fn(Point2) -> f64,
) -> f64 {
    let Some(period) = chart.period().map(|p| p.y).filter(|p| *p > 0.0) else {
        return distance(point);
    };
    if bounds.is_empty() {
        return f64::NEG_INFINITY;
    }
    let nearest = chart.unwrap_near(point, bounds.center());
    let mut clearance = distance(nearest);
    let turns = (bounds.extent().y / period / 2.0).ceil().clamp(1.0, 128.0) as u32;
    for turn in 1..=turns {
        let offset = Vec2::new(0.0, f64::from(turn) * period);
        clearance = clearance
            .max(distance(nearest + offset))
            .max(distance(nearest - offset));
    }
    clearance
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        axis::{Admissible, Fixed},
        chart::{Chart, CylinderChart, PlaneChart},
        pattern::{Pass, Pattern, PatternCtx},
        pipeline::{CancellationToken, CollisionResponse, MoveFeeds, Projection},
        select::{Avoid, Boundary, Selection},
    };
    use chipwise_contact::ClearanceScene;
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{
        Bvh, FaceInfo, Polyline3, Rigid, SurfaceHint, Unit3, Vec3, glam::DQuat,
        tolerance::ToleranceBudget,
    };
    use chipwise_stockview::{AnalyticStock, StockBlank};
    use chipwise_toolpath::{OpId, ToolId};

    struct SurfacePattern;

    impl Pattern for SurfacePattern {
        fn requires_containment_overlap(&self) -> bool {
            true
        }

        fn generate(&self, _ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            unreachable!("the test only derives the selection region")
        }
    }

    fn derive(
        chart: &dyn Chart,
        selection: &Selection,
        explicit: Option<&Region2>,
        depth: f64,
        with_stock: bool,
    ) -> Result<SelectionRegion, PlanError> {
        let vertices = [
            Point2::new(-5.0, -4.0),
            Point2::new(5.0, -4.0),
            Point2::new(5.0, 4.0),
            Point2::new(-5.0, 4.0),
        ]
        .map(|p| chart.lift(p, 0.0).unwrap().point);
        let part = TriMesh::new(
            vertices.to_vec(),
            vec![[0, 1, 2], [0, 2, 3]],
            vec![FaceId(17); 2],
            vec![FaceInfo {
                id: FaceId(17),
                hint: SurfaceHint::Freeform,
            }],
            Default::default(),
        )
        .unwrap();
        let blank = if chart.period().is_some() {
            StockBlank::Cylinder {
                start: Point3::new(-5.0, 0.0, 0.0),
                end: Point3::new(5.0, 0.0, 0.0),
                radius: 11.0,
            }
        } else {
            StockBlank::Box(part.bounds().expanded(1.0))
        };
        let stock = AnalyticStock::new(blank, 0.1).unwrap();
        let part_bvh = Bvh::new(&part);
        let scene = ClearanceScene::new();
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap(),
            AssemblyGeometry {
                stickout: 4.0,
                shank_diameter: 2.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let environment = PlanEnv {
            part: &part,
            part_bvh: &part_bvh,
            scene: &scene,
            pose_obstacles: None,
            assembly: &assembly,
            admissible: &Admissible::Single(Unit3::Z),
            tolerance: ToleranceBudget::finishing(),
            stock: with_stock.then_some(&stock),
            cancellation: CancellationToken::default(),
            progress: None,
        };
        let job = OpInput {
            op: OpId("region coupon".into()),
            tool: ToolId("2 mm end mill".into()),
            chart,
            region: explicit,
            pattern: &SurfacePattern,
            policy: &Fixed(Unit3::Z),
            projection: Projection::CheckOnly,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth,
            feeds: MoveFeeds {
                cut: 100.0,
                lead: 100.0,
                plunge: 100.0,
                ramp: 100.0,
                link: 100.0,
                retract: 100.0,
                rapid: None,
            },
            clearance_margin: 2.0,
            parameters: Default::default(),
        };
        let selected = job.with_selection(selection);
        derive_region(&selected.as_input(), &environment, depth, false)
    }

    fn plane(tilt: f64) -> PlaneChart {
        PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::from_rotation_x(tilt), Vec3::ZERO).unwrap(),
        )
    }

    #[test]
    fn circle_modes_preserve_analytic_offsets_in_each_reference_chart() {
        let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Z).unwrap();
        let upright = plane(0.0);
        let tilted = plane(30.0_f64.to_radians());
        let explicit = Region2::rectangle(Point2::splat(-9.0), Point2::splat(9.0)).unwrap();
        let pocket = Region2::circle(Point2::ZERO, 4.0).unwrap();
        let contour = &pocket.components()[0].outer;
        for chart in [&upright as &dyn Chart, &tilted, &cylinder] {
            for (tool, expected_radius) in [
                (ToolContainment::Center, 4.25),
                (ToolContainment::Inside, 2.75),
                (ToolContainment::Overhang, 5.25),
                (ToolContainment::Outside, 5.25),
                (ToolContainment::On, 4.25),
            ] {
                let select = Selection {
                    containment: vec![Boundary {
                        geometry: BoundaryGeometry::Chart(contour.clone()),
                        tool,
                        offset: 0.25,
                    }],
                    ..Selection::default()
                };
                let derived = derive(chart, &select, Some(&explicit), 0.0, true).unwrap();
                let region = derived.region.as_ref().unwrap();
                let boundary = match tool {
                    ToolContainment::Outside => &region.components()[0].holes[0],
                    ToolContainment::On => &derived.on[0],
                    _ => &region.components()[0].outer,
                };
                assert!(boundary.segments().iter().all(|segment| {
                    matches!(segment, Seg2::Arc { from, center, .. } if (from.distance(*center) - expected_radius).abs() < 1e-9)
                }), "{tool:?} {boundary:?}");
                let q = Point2::new(expected_radius, 0.0);
                assert!(derived.contains(chart, q, 1e-9, false));
                if let Some(period) = chart.period() {
                    assert!(derived.contains(chart, q + period * 5.0, 1e-9, false));
                }
                assert_eq!(
                    derived.contains(chart, Point2::ZERO, 1e-9, false),
                    matches!(
                        tool,
                        ToolContainment::Center
                            | ToolContainment::Inside
                            | ToolContainment::Overhang
                    ),
                );
            }
        }
    }

    #[test]
    fn signed_containment_moves_outer_and_inner_limits_in_opposite_directions() {
        let chart = plane(0.0);
        let circle = |radius| {
            Region2::circle(Point2::ZERO, radius).unwrap().components()[0]
                .outer
                .clone()
        };
        let loops = BoundaryGeometry::ChartLoops(vec![circle(12.0), circle(5.0)]);
        for (offset, tool, outer, inner) in [
            (0.2, ToolContainment::Inside, 10.8, 6.2),
            (-0.2, ToolContainment::Inside, 11.2, 5.8),
            (0.2, ToolContainment::Center, 12.2, 4.8),
            (-0.2, ToolContainment::Center, 11.8, 5.2),
            (0.2, ToolContainment::Overhang, 13.2, 3.8),
            (-0.2, ToolContainment::Overhang, 12.8, 4.2),
        ] {
            let selection = Selection {
                containment: vec![Boundary {
                    geometry: loops.clone(),
                    tool,
                    offset,
                }],
                ..Selection::default()
            };
            let derived = derive(&chart, &selection, None, 0.0, true).unwrap();
            let contains = |x| derived.contains(&chart, Point2::new(x, 0.0), 0.0, false);
            assert!(contains(8.0));
            assert!(contains(outer - 0.01) && !contains(outer + 0.01));
            assert!(!contains(inner - 0.01) && contains(inner + 0.01));
        }
    }

    #[test]
    fn projected_part_loop_crosses_the_cylinder_seam_and_obeys_level_scale() {
        let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Z).unwrap();
        let period = cylinder.period().unwrap().y;
        let loop_points = [
            Point2::new(-4.0, -4.0),
            Point2::new(4.0, -4.0),
            Point2::new(4.0, 4.0),
            Point2::new(-4.0, 4.0),
            Point2::new(-4.0, -4.0),
        ];
        let part_loop = Polyline3::new(
            loop_points
                .into_iter()
                .map(|q| cylinder.lift(q, 0.0).unwrap().point)
                .collect(),
        )
        .unwrap();
        let select = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::Part(part_loop),
                tool: ToolContainment::Inside,
                offset: 0.0,
            }],
            ..Selection::default()
        };
        let derived = derive(&cylinder, &select, None, 10.0, true).unwrap();
        let bounds = derived.region.as_ref().unwrap().bounds();
        assert!((bounds.min.x + 3.0).abs() < 1e-8, "{bounds:?}");
        assert!((bounds.max.x - 3.0).abs() < 1e-8, "{bounds:?}");
        assert!((bounds.min.y - (period - 3.5)).abs() < 1e-8, "{bounds:?}");
        assert!((bounds.max.y - (period + 3.5)).abs() < 1e-8, "{bounds:?}");
        assert!(derived.contains(&cylinder, Point2::new(0.0, 0.0), 0.0, false));
        assert!(!derived.contains(&cylinder, Point2::new(0.0, period / 2.0), 0.0, false));
    }

    #[test]
    fn outside_full_cylinder_shadow_excludes_the_interior_at_the_window_seam() {
        let cylinder = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Z).unwrap();
        let mut selection = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::StockSilhouette,
                tool: ToolContainment::Center,
                offset: 0.0,
            }],
            ..Selection::default()
        };
        let center = derive(&cylinder, &selection, None, 0.0, true).unwrap();
        let window = center.region.unwrap().bounds();
        let period = cylinder.period().unwrap().y;
        assert!((window.extent().y - period).abs() < 1.0e-5, "{window:?}");
        selection.containment[0].tool = ToolContainment::Outside;
        let outside = derive(&cylinder, &selection, None, 0.0, true).unwrap();
        for y in [window.min.y, window.max.y] {
            assert!(!outside.contains(&cylinder, Point2::new(0.0, y), 0.003, false));
            assert!(outside.contains(&cylinder, Point2::new(7.0, y), 0.003, false));
        }
    }

    #[test]
    fn selecting_a_face_projects_its_silhouette_at_a_tilt() {
        let chart = plane(30.0_f64.to_radians());
        let selection = Selection {
            target: Target::Faces(vec![FaceId(17)]),
            ..Selection::default()
        };
        let result = derive(&chart, &selection, None, 0.0, true).unwrap();
        let region = result.region.unwrap();
        assert!((region.area() - 80.0).abs() < 1e-8);
        assert!((region.bounds().min - Point2::new(-5.0, -4.0)).length() < 1e-8);
    }

    #[test]
    fn stock_silhouette_defines_a_chart_domain_and_accepts_a_keepout_hole() {
        let chart = plane(0.0);
        let selection = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::StockSilhouette,
                tool: ToolContainment::Center,
                offset: 0.0,
            }],
            avoid: vec![Avoid {
                name: "bolt hole".into(),
                geometry: AvoidGeometry::Boundary {
                    contour: Region2::circle(Point2::ZERO, 2.0).unwrap().components()[0]
                        .outer
                        .clone(),
                    tool: ToolContainment::Outside,
                },
                clearance: 0.25,
            }],
            ..Selection::default()
        };
        let result = derive(&chart, &selection, None, 0.0, true).unwrap();
        assert!(!result.contains(&chart, Point2::new(3.0, 0.0), 0.0, false));
        assert!(result.contains(&chart, Point2::new(3.5, 0.0), 0.0, false));
        let region = result.region.unwrap();
        assert!((region.bounds().max - Point2::new(6.0, 5.0)).length() < 1e-8);
        assert_eq!(region.components()[0].holes.len(), 1);
    }

    #[test]
    fn erosion_to_zero_reports_the_boundary() {
        let chart = plane(0.0);
        let selection = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::Chart(
                    Region2::circle(Point2::ZERO, 1.0).unwrap().components()[0]
                        .outer
                        .clone(),
                ),
                tool: ToolContainment::Inside,
                offset: 0.0,
            }],
            ..Selection::default()
        };
        let result = derive(&chart, &selection, None, 0.0, true);
        assert!(
            matches!(result, Err(error) if error.kind == PlanErrorKind::RegionEmpty && error.message.contains("containment boundary 1"))
        );
    }

    #[test]
    fn filled_containment_must_overlap_stock_or_part() {
        let chart = plane(0.0);
        let selection = |x, tool| {
            let region =
                Region2::rectangle(Point2::new(x, -3.0), Point2::new(x + 4.0, 3.0)).unwrap();
            Selection {
                containment: vec![Boundary {
                    geometry: BoundaryGeometry::Chart(region.components()[0].outer.clone()),
                    tool,
                    offset: 0.0,
                }],
                ..Selection::default()
            }
        };
        for (with_stock, material) in [(false, "the part"), (true, "the incoming stock")] {
            for tool in [ToolContainment::Center, ToolContainment::Inside] {
                let result = derive(&chart, &selection(8.0, tool), None, 0.0, with_stock);
                assert!(matches!(
                    result,
                    Err(error) if error.kind == PlanErrorKind::RegionEmpty
                        && error.message.contains("Containment boundary 1")
                        && error.message.contains(material)
                ));
            }
        }
        let stock_only = selection(5.25, ToolContainment::Center);
        assert!(derive(&chart, &stock_only, None, 0.0, true).is_ok());
        assert!(matches!(
            derive(&chart, &stock_only, None, 0.0, false),
            Err(error) if error.kind == PlanErrorKind::RegionEmpty
        ));
    }

    /// The quick answer to "is this region over stock" says yes only where a
    /// point inside the region has stock on its normal, and otherwise leaves
    /// the question to the silhouette.
    #[test]
    fn a_region_over_stock_is_certified_from_a_point_inside_it() {
        let rectangle = |x: [f64; 2]| {
            Region2::rectangle(Point2::new(x[0], -3.0), Point2::new(x[1], 3.0)).unwrap()
        };
        let tolerance = 0.001;
        for tilt in [0.0, 0.4] {
            let chart = plane(tilt);
            // The blank reaches 6 mm along the chart's first coordinate.
            let corners = [Point2::new(-6.0, -5.0), Point2::new(6.0, 5.0)];
            let lifted = corners
                .into_iter()
                .flat_map(|q| [-1.0, 1.0].map(|depth| chart.lift(q, depth).unwrap().point));
            let stock =
                AnalyticStock::new(StockBlank::Box(Aabb3::from_points(lifted)), 0.1).unwrap();
            let over = |x| stock_under_region(&chart, &stock, &rectangle(x), tolerance);
            // Wholly over the blank, and with only its middle over it.
            assert!(over([-4.0, 4.0]), "tilt {tilt}");
            assert!(over([2.0, 8.0]), "tilt {tilt}");
            if tilt == 0.0 {
                // Beside the blank, where the silhouette also finds nothing.
                assert!(!over([8.0, 12.0]));
                // Over the blank only at its edge: none of the points tried
                // is, so the silhouette decides, and it finds the overlap.
                assert!(!over([5.25, 9.25]));
            }
        }
        // A wrapped chart is always left to the silhouette.
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Z).unwrap();
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: Point3::new(-5.0, 0.0, 0.0),
                end: Point3::new(5.0, 0.0, 0.0),
                radius: 11.0,
            },
            0.1,
        )
        .unwrap();
        assert!(!stock_under_region(
            &chart,
            &stock,
            &rectangle([-4.0, 4.0]),
            tolerance
        ));
    }
}
