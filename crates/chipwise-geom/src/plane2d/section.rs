//! Extract planar material regions from triangle-mesh sections.

use serde::{Deserialize, Serialize};

use super::contour::contour_order;
use super::fit::fit_arcs;
use super::{Component2, Contour2, Plane2dError, Region2, Result, Seg2, check_tolerance};
use crate::{
    Bvh, Chart, GeomError, Part, Point3, PointIn, Polyline2, Rigid, SectionLoop, Unit3, UnitIn,
    VecIn,
};

/// Tolerances for converting a triangle-mesh section to a chart region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionOptions {
    /// Plane snapping and endpoint weld tolerance passed to [Bvh::section_plane],
    /// in millimetres. Also sets the permitted off-plane distance for input paths.
    pub weld_tolerance_mm: f64,
    /// Maximum two-way fitting deviation from the projected mesh traces, in
    /// millimetres. Zero preserves the projected lines.
    pub fit_tolerance_mm: f64,
    /// Effective width below which a filled component or empty hole is
    /// discarded. Width is twice the area divided by the total perimeter.
    /// Holes that enclose retained components are preserved. Zero disables filtering.
    pub min_feature_mm: f64,
}

/// Sections a mesh and returns its filled region in the given right-handed chart.
///
/// The chart origin is the section-plane origin and chart +Z is the plane
/// normal. [Bvh::section_plane]'s negative-side convention applies where
/// facets are coplanar. The caller should choose the weld tolerance to cover
/// tessellation seams.
pub fn section_region(
    bvh: &Bvh<'_>,
    chart_to_part: &Rigid<Chart, Part>,
    options: SectionOptions,
) -> Result<Region2> {
    let origin = chart_to_part
        .apply_point(PointIn::new(Point3::ZERO))
        .into_inner();
    let normal = chart_to_part.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
    let sections = bvh.section_plane(origin, normal, options.weld_tolerance_mm)?;
    region_from_section(&sections, chart_to_part, options)
}

/// Projects section paths into the chart and groups closed loops by nesting parity.
///
/// Open or off-plane paths are errors. The returned region records projection
/// and fitting displacement relative to the supplied paths. Seam welding,
/// source-mesh tessellation and removal of features are separate from that
/// displacement estimate. If a fit would change component or hole ownership,
/// the corresponding region is returned with its projected linear boundaries.
pub fn region_from_section(
    sections: &[SectionLoop],
    chart_to_part: &Rigid<Chart, Part>,
    options: SectionOptions,
) -> Result<Region2> {
    for tol in [
        options.weld_tolerance_mm,
        options.fit_tolerance_mm,
        options.min_feature_mm,
    ] {
        check_tolerance(tol)?;
    }

    let origin = chart_to_part
        .apply_point(PointIn::new(Point3::ZERO))
        .into_inner();
    let part_to_chart = chart_to_part.inverse();
    let mut contours = Vec::with_capacity(sections.len());
    for path in sections {
        if !path.closed || path.polyline.points().first() != path.polyline.points().last() {
            return Err(Plane2dError::Topology("section path is open"));
        }
        let mut points = Vec::with_capacity(path.polyline.points().len());
        let mut height: f64 = 0.0;
        for &point in path.polyline.points() {
            let chart_point = part_to_chart
                .apply_vec(VecIn::new(point - origin))
                .into_inner();
            if !chart_point.is_finite() {
                return Err(GeomError::NonFinite {
                    what: "section chart point",
                }
                .into());
            }
            // Subtraction of the chart origin and the rotation both incur
            // roundoff before we measure orthogonal distance to the plane.
            let roundoff = 64.0 * f64::EPSILON * point.abs().max(origin.abs()).max_element();
            let residual = chart_point.z.abs();
            if residual > options.weld_tolerance_mm + roundoff {
                return Err(GeomError::OutOfRange {
                    what: "section distance from chart plane",
                    value: residual,
                    min: 0.0,
                    max: options.weld_tolerance_mm,
                }
                .into());
            }
            height = height.max(residual);
            points.push(chart_point.truncate());
        }
        points.dedup();
        let segments = points
            .windows(2)
            .map(|pair| Seg2::Line {
                from: pair[0],
                to: pair[1],
            })
            .collect();
        let mut contour = Contour2::new(segments, true, 0.0)?;
        contour.approximation.normalization_error_mm = height;
        contours.push(contour);
    }

    let linear = Region2::from_contours(contours, 0.0)?;
    let linear = remove_slivers(linear, options.min_feature_mm)?;
    if options.fit_tolerance_mm == 0.0 {
        return Ok(linear);
    }

    let mut fitted: Vec<_> = linear
        .components()
        .iter()
        .map(|component| {
            let outer = fit_boundary(&component.outer, options.fit_tolerance_mm);
            let mut holes: Vec<_> = component
                .holes
                .iter()
                .map(|hole| fit_boundary(hole, options.fit_tolerance_mm))
                .collect();
            holes.sort_by(contour_order);
            Component2 { outer, holes }
        })
        .collect();
    fitted.sort_by(|a, b| contour_order(&a.outer, &b.outer));
    if let Ok(region) = Region2::from_contours(
        fitted
            .iter()
            .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
            .cloned()
            .collect(),
        0.0,
    ) && region.components() == fitted
    {
        return Ok(region);
    }
    Ok(linear)
}

fn fit_boundary(source: &Contour2, tol: f64) -> Contour2 {
    let attempt = || {
        let segments = source.segments();
        let points = segments
            .iter()
            .map(|segment| segment.from())
            .chain(std::iter::once(segments[0].from()))
            .collect();
        let polyline = Polyline2::new(points)?;
        // Cuts across a triangulated facet can add a collinear subdivision
        // point. Remove such points at roundoff scale so they do not interrupt
        // a fit across the underlying facets of a curved wall.
        let cleanup_budget = source.roundoff().min(tol);
        let simplified = polyline.simplify(0.5 * cleanup_budget)?;
        let cleanup_error = if simplified.points().len() == polyline.points().len() {
            0.0
        } else {
            cleanup_budget
        };
        let mut fit = fit_arcs(simplified.points(), true, tol - cleanup_error)?;
        if fit.signed_area().signum() != source.signed_area().signum() {
            return Err(Plane2dError::Topology(
                "section fit changed loop orientation",
            ));
        }
        fit.canonicalize(source.is_ccw());
        let mut approximation = source.approximation();
        approximation.normalization_error_mm += cleanup_error;
        fit.with_source_approximation(approximation)
    };
    attempt().unwrap_or_else(|_| source.clone())
}

fn remove_slivers(region: Region2, min_width: f64) -> Result<Region2> {
    if min_width == 0.0 {
        return Ok(region);
    }

    let components: Vec<_> = region
        .components()
        .iter()
        .filter(|component| {
            let loops = std::iter::once(&component.outer).chain(&component.holes);
            let area: f64 = loops.clone().map(Contour2::signed_area).sum();
            let perimeter: f64 = loops.map(Contour2::length).sum();
            2.0 * area >= min_width * perimeter
        })
        .collect();
    let mut contours = Vec::new();
    for component in &components {
        contours.push(&component.outer);
        for hole in &component.holes {
            let contains_retained_island = || {
                components
                    .iter()
                    .any(|other| hole.winding_number(other.outer.segments()[0].from()) != 0)
            };
            if 2.0 * hole.signed_area().abs() >= min_width * hole.length()
                || contains_retained_island()
            {
                contours.push(hole);
            }
        }
    }
    if contours.len() == region.contours().count() {
        return Ok(region);
    }
    Region2::from_contours(contours.into_iter().cloned().collect(), 0.0)
}
