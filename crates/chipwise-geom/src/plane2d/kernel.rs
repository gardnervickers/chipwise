// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported construction guards and integer conversion from camlib src/planar.rs
// at d05c0df. See LICENSE.camlib.md.

use super::index::BoundsIndex;
use super::{
    Approximation, Boundary, Component, Contour2, Plane2dError, Region2, Result, Seg2, constructed,
};
use crate::{Aabb2, Point2};
use cavalier_contours::core::math::{Vector2, is_left};
use cavalier_contours::polyline::*;
use clipper2_rust::{Paths64, Point64};

pub(super) fn origin(bounds: Aabb2) -> Point2 {
    if bounds.is_empty() {
        Point2::ZERO
    } else {
        0.5 * (bounds.min + bounds.max)
    }
}

pub(super) fn epsilon(tol: f64, bounds: Aabb2) -> Result<f64> {
    let scale = if bounds.is_empty() {
        1.0
    } else {
        bounds
            .min
            .abs()
            .max(bounds.max.abs())
            .max_element()
            .max(1.0)
    };
    let eps = tol / 32.0;
    if eps < 1e-9_f64.max(256.0 * f64::EPSILON * scale) {
        return Err(Plane2dError::Resolution(
            "construction tolerance is below numerical resolution",
        ));
    }
    Ok(eps)
}

pub(super) fn pline(contour: &Contour2, origin: Point2, epsilon: f64) -> Result<Polyline<f64>> {
    let boundary = Boundary {
        vertices: contour.to_bulges(),
    };
    boundary_to_polyline(&boundary, origin, epsilon, contour.is_closed())
}

pub(super) fn boundary_to_polyline(
    boundary: &Boundary,
    origin: Point2,
    epsilon: f64,
    closed: bool,
) -> Result<Polyline<f64>> {
    let mut p = if closed {
        Polyline::new_closed()
    } else {
        Polyline::new()
    };
    for &[x, y, bulge] in &boundary.vertices {
        p.add(x - origin.x, y - origin.y, bulge);
    }
    for (a, b) in p.iter_segments() {
        if (a.x - b.x).hypot(a.y - b.y) < 1e-6_f64.max(8.0 * epsilon) {
            return Err(Plane2dError::Resolution(
                "segment too short for analytic construction",
            ));
        }
        if a.bulge != 0.0 {
            let (r, center) = seg_arc_radius_and_center(a, b);
            if a.bulge_is_zero()
                || !(1e-6..=1e6).contains(&r)
                || !center.x.is_finite()
                || !center.y.is_finite()
            {
                return Err(Plane2dError::Resolution(
                    "arc outside analytic kernel resolution",
                ));
            }
        }
    }
    if closed && p.area().abs() <= 64.0 * epsilon.powi(2) {
        return Err(Plane2dError::Resolution(
            "loop too small for analytic construction",
        ));
    }
    Ok(p)
}

pub(super) fn definition(region: &Region2) -> Vec<Component> {
    let boundary = |c: &Contour2| Boundary {
        vertices: c.to_bulges(),
    };
    region
        .components()
        .iter()
        .map(|c| Component {
            outer: boundary(&c.outer),
            holes: c.holes.iter().map(boundary).collect(),
        })
        .collect()
}

pub(super) fn group_loops(
    mut positives: Vec<Polyline<f64>>,
    mut negatives: Vec<Polyline<f64>>,
    origin: Point2,
) -> Result<Vec<Component>> {
    let boundary = |p: &Polyline<f64>| Boundary {
        vertices: p
            .iter_vertexes()
            .map(|v| [v.x + origin.x, v.y + origin.y, v.bulge])
            .collect(),
    };
    for p in &mut positives {
        if p.area() < 0.0 {
            p.invert_direction_mut();
        }
    }
    for p in &mut negatives {
        if p.area() > 0.0 {
            p.invert_direction_mut();
        }
    }
    let mut components: Vec<_> = positives
        .iter()
        .map(|p| Component {
            outer: boundary(p),
            holes: Vec::new(),
        })
        .collect();
    let parents: Vec<_> = if negatives.is_empty() {
        Vec::new()
    } else {
        positives
            .iter()
            .map(|p| (p.area().abs(), LinearWinding::new(p)))
            .collect()
    };
    for hole in negatives {
        if hole.vertex_count() < 2 {
            return Err(Plane2dError::Kernel("collapsed hole"));
        }
        let point = hole.at(0).pos();
        let parent = positives
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                if let Some(winding) = &parents[*i].1 {
                    winding.at(point) != 0
                } else {
                    p.winding_number(point) != 0
                }
            })
            .min_by(|(a, _), (b, _)| parents[*a].0.total_cmp(&parents[*b].0))
            .map(|(i, _)| i)
            .ok_or(Plane2dError::Kernel("hole has no enclosing outer loop"))?;
        components[parent].holes.push(boundary(&hole));
    }
    Ok(components)
}

// Preserve Cavalier's own half-open line winding and its boundary tie
// convention. Curved rings use its original arc predicate.
struct LinearWinding {
    edges: Vec<(Vector2<f64>, Vector2<f64>)>,
    index: BoundsIndex,
}

impl LinearWinding {
    fn new(polyline: &Polyline<f64>) -> Option<Self> {
        if polyline.vertex_count() <= 8
            || polyline
                .iter_vertexes()
                .any(|v| v.bulge != 0.0 || !v.x.is_finite() || !v.y.is_finite())
        {
            return None;
        }
        let edges: Vec<_> = polyline
            .iter_segments()
            .map(|(a, b)| (a.pos(), b.pos()))
            .collect();
        let index = BoundsIndex::new(
            edges
                .iter()
                .map(|&(a, b)| Aabb2::from_points([Point2::new(a.x, a.y), Point2::new(b.x, b.y)])),
        );
        Some(Self { edges, index })
    }

    fn at(&self, point: Vector2<f64>) -> i32 {
        let mut winding = 0;
        self.index.visit_band(point.y, |i| {
            let (a, b) = self.edges[i];
            if a.y <= point.y && b.y > point.y && is_left(a, b, point) {
                winding += 1;
            } else if b.y <= point.y && a.y > point.y && !is_left(a, b, point) {
                winding -= 1;
            }
            true
        });
        winding
    }
}

pub(super) fn finish(
    mut components: Vec<Component>,
    tol: f64,
    mut approximation: Approximation,
) -> Result<Region2> {
    let (linear, _) = constructed::normalize(&mut components, tol)?;
    let (curved, _) =
        constructed::normalize_short_curves(&mut components, (tol - linear).max(0.0))?;
    approximation.normalization_error_mm += linear + curved;
    match_components(components, tol, approximation)
}

pub(super) fn match_components(
    components: Vec<Component>,
    tol: f64,
    approximation: Approximation,
) -> Result<Region2> {
    let n = components.len();
    let holes = components.iter().map(|c| c.holes.len()).sum::<usize>();
    let contours = components
        .into_iter()
        .flat_map(|c| std::iter::once(c.outer).chain(c.holes))
        .map(|b| Contour2::from_bulges(&b.vertices, true, tol))
        .collect::<Result<_>>()?;
    let mut region = Region2::from_contours(contours, tol)?;
    if n != region.components().len()
        || holes
            != region
                .components()
                .iter()
                .map(|c| c.holes.len())
                .sum::<usize>()
    {
        return Err(Plane2dError::Topology(
            "construction loop nesting disagrees with fill",
        ));
    }
    region.approximation.normalization_error_mm += approximation.normalization_error_mm;
    region.approximation.chord_error_mm += approximation.chord_error_mm;
    region.approximation.quantization_grid_mm += approximation.quantization_grid_mm;
    if !region.approximation.valid() {
        return Err(Plane2dError::Resolution(
            "accumulated approximation is not representable",
        ));
    }
    Ok(region)
}

pub(super) enum IntegerPathUse<'a> {
    Boolean,
    Offset {
        delta: f64,
        collapsed_outers: Option<&'a mut Paths64>,
    },
}

pub(super) const INTEGER_GRID_FLOOR_MM: f64 = 1e-8;
pub(super) const COLLAPSED_OFFSET_BOUNDARY: &str =
    "offset input boundary collapsed at integer resolution. Widen or remove the thin feature";

pub(super) fn integer_paths(
    region: &Region2,
    origin: Point2,
    grid: f64,
    chord: f64,
    mut path_use: IntegerPathUse<'_>,
) -> Result<Paths64> {
    let mut quantize = |contour: &Contour2, hole: bool| {
        let (mut path, mut sagitta) = snap_path(contour, origin, grid, chord)?;
        // A crossing can have cancelling signed area. Leave such paths to
        // the clipping kernel's winding rule.
        if has_noncollinear_vertices(&path) {
            return Ok(Some(path));
        }
        // A coarse chord can erase a curved ring that fits on the grid.
        if chord > grid
            && contour
                .segments()
                .iter()
                .any(|s| matches!(s, Seg2::Arc { .. }))
        {
            let (refined, error) = snap_path(contour, origin, grid, grid)?;
            if has_noncollinear_vertices(&refined) {
                return Ok(Some(refined));
            }
            path = refined;
            sagitta = error;
        }
        match &mut path_use {
            IntegerPathUse::Boolean => Ok(None),
            IntegerPathUse::Offset {
                delta,
                collapsed_outers,
            } => {
                // All snapped vertices lie on one line (or point). Chords
                // stay within one grid spacing of it, and arcs add at most
                // their sagitta. No larger disk fits inside this strip, so a
                // contraction beyond its half-width necessarily vanishes.
                let uncertainty = grid + sagitta + contour.roundoff();
                let contraction = if hole { *delta } else { -*delta };
                if contraction > uncertainty {
                    Ok(None)
                } else if !hole
                    && *delta > 2.0 * uncertainty
                    && let Some(carriers) = collapsed_outers
                    && let (Some(min), Some(max)) = (
                        path.iter().min_by_key(|p| (p.x, p.y)),
                        path.iter().max_by_key(|p| (p.x, p.y)),
                    )
                {
                    // The snapped loop traverses its entire collinear span.
                    // Dilation of that span is a capsule (a disk for a point).
                    // Its distance error includes the snap and chord errors.
                    let carrier = if min == max {
                        vec![*min]
                    } else {
                        vec![*min, *max]
                    };
                    carriers.push(carrier);
                    Ok(None)
                } else {
                    Err(Plane2dError::Resolution(COLLAPSED_OFFSET_BOUNDARY))
                }
            }
        }
    };
    let mut paths = Vec::new();
    for component in region.components() {
        let Some(outer) = quantize(&component.outer, false)? else {
            // The component's holes fit in the same collapsed strip.
            continue;
        };
        paths.push(outer);
        for hole in &component.holes {
            if let Some(path) = quantize(hole, true)? {
                paths.push(path);
            }
        }
    }
    Ok(paths)
}

fn snap_path(
    contour: &Contour2,
    origin: Point2,
    grid: f64,
    chord: f64,
) -> Result<(Vec<Point64>, f64)> {
    let (vertices, sagitta) = contour.sample(chord, f64::INFINITY)?;
    let mut path = Vec::with_capacity(vertices.len());
    for p in vertices {
        let point = integer_coordinate(p, origin, grid)?;
        if path.last() != Some(&point) {
            path.push(point);
        }
    }
    if path.len() > 1 && path.first() == path.last() {
        path.pop();
    }
    Ok((path, sagitta))
}

fn integer_cross(a: Point64, b: Point64, c: Point64) -> i128 {
    i128::from(b.x - a.x) * i128::from(c.y - a.y) - i128::from(b.y - a.y) * i128::from(c.x - a.x)
}

fn has_noncollinear_vertices(path: &[Point64]) -> bool {
    let Some((&a, rest)) = path.split_first() else {
        return false;
    };
    let Some(&b) = rest.iter().find(|&&p| p != a) else {
        return false;
    };
    rest.iter().any(|&c| integer_cross(a, b, c) != 0)
}

pub(super) fn integer_coordinate(p: Point2, origin: Point2, grid: f64) -> Result<Point64> {
    let q = (p - origin) / grid;
    if q.abs().max_element() > 1e14 || !q.is_finite() {
        return Err(Plane2dError::Resolution(
            "integer coordinate outside construction range",
        ));
    }
    Ok(Point64::new(q.x.round() as i64, q.y.round() as i64))
}

pub(super) fn integer_result(
    paths: Paths64,
    origin: Point2,
    grid: f64,
    tol: f64,
    approximation: Approximation,
) -> Result<Region2> {
    let (mut positives, mut negatives) = (Vec::new(), Vec::new());
    for path in paths {
        let Some(&origin) = path.first() else {
            continue;
        };
        let area: i128 = path
            .windows(2)
            .map(|edge| integer_cross(origin, edge[0], edge[1]))
            .sum();
        if area == 0 {
            if has_noncollinear_vertices(&path) {
                return Err(Plane2dError::Kernel(
                    "integer result has a self-cancelling boundary",
                ));
            }
            continue;
        }
        let mut p = Polyline::new_closed();
        for v in path {
            p.add(v.x as f64 * grid, v.y as f64 * grid, 0.0);
        }
        if area > 0 {
            positives.push(p);
        } else {
            negatives.push(p);
        }
    }
    finish(
        group_loops(positives, negatives, origin)?,
        tol,
        approximation,
    )
}

// The analytic backend uses assertions when an internal slice invariant fails.
// Treat such a failure like a rejected construction so the caller can fall back.
// This requires panic = "unwind". The workspace profiles currently use unwind;
// a consumer built with panic = "abort" would terminate on a backend assertion.
pub(super) fn analytic<T>(f: impl FnOnce() -> Result<T> + std::panic::UnwindSafe) -> Result<T> {
    std::panic::catch_unwind(f)
        .map_err(|_| Plane2dError::Kernel("analytic construction rejected a slice"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane2d::{BooleanOp, Containment, OffsetOptions};

    #[test]
    fn boolean_keeps_resolved_area_when_input_boundaries_collapse_on_grid() {
        let point = Point2::new;
        let options = OffsetOptions {
            tolerance_mm: 0.001,
        };
        let tiny = options.tolerance_mm / 1024.0;
        let rectangles = [
            (point(1.0, 1.0), point(3.0, 3.0)),
            (point(0.5, 0.5), point(0.5 + tiny, 0.5 + tiny)),
            (point(1.5, 1.5), point(1.5 + tiny, 1.5 + tiny)),
            (point(1.25, 2.0), point(2.5, 2.0 + tiny)),
            (point(2.5, 2.5), point(2.75, 2.75)),
        ];
        let retained = Region2::from_contours(
            rectangles
                .into_iter()
                .map(|(min, max)| {
                    Region2::rectangle(min, max).unwrap().components()[0]
                        .outer
                        .clone()
                })
                .collect(),
            0.0,
        )
        .unwrap();
        let stock = Region2::rectangle(point(0.0, 0.0), point(4.0, 4.0)).unwrap();
        let result = stock
            .boolean(&retained, BooleanOp::Difference, options)
            .unwrap();

        assert_eq!(result.region.components().len(), 2);
        assert_eq!(
            result.region.contains(point(0.5, 0.5), 0.0),
            Containment::Inside
        );
        assert_eq!(
            result
                .region
                .contains(point(1.5 + tiny / 2.0, 1.5 + tiny / 2.0), 0.0),
            Containment::Outside
        );
        assert_eq!(
            result.region.contains(point(2.0, 2.0 + tiny / 2.0), 0.0),
            Containment::Outside
        );
        assert_eq!(
            result.region.contains(point(2.6, 2.6), 0.0),
            Containment::Inside
        );
        assert_eq!(
            result.approximation.quantization_grid_mm,
            options.tolerance_mm / 128.0
        );
    }

    #[test]
    fn integer_result_keeps_nonzero_grid_area() {
        let point = Point64::new;
        let far = 80_000_000_000_000;
        let side = 400;
        let grid = 1e-8;
        let paths = vec![
            vec![point(0, 0), point(10, 0), point(20, 0)],
            vec![
                point(far, far),
                point(far + side, far),
                point(far, far + side),
            ],
        ];
        let result =
            integer_result(paths, Point2::ZERO, grid, 0.0, Approximation::default()).unwrap();
        assert_eq!(result.components().len(), 1);
        assert!((result.area() - 0.5 * (side as f64 * grid).powi(2)).abs() < 1e-15);
    }

    #[test]
    fn dilation_refines_the_grid_to_preserve_a_small_island() {
        let point = Point2::new;
        let island = point(1.5, 1.5);
        let contours = [
            (Point2::ZERO, point(2.0, 1.0)),
            (island, island + Point2::splat(1e-6)),
        ]
        .into_iter()
        .map(|(min, max)| {
            Region2::rectangle(min, max).unwrap().components()[0]
                .outer
                .clone()
        })
        .collect();
        let region = Region2::from_contours(contours, 0.0).unwrap();
        let offset = region
            .offset(
                0.1,
                OffsetOptions {
                    tolerance_mm: 0.001,
                },
            )
            .unwrap();
        assert_eq!(offset.region.components().len(), 2);
        assert_eq!(offset.region.contains(island, 0.0), Containment::Inside);
        assert_eq!(
            offset.approximation.quantization_grid_mm,
            INTEGER_GRID_FLOOR_MM
        );
    }

    #[test]
    fn indexed_kernel_winding_preserves_cavalier_boundary_ties() {
        let mut polyline = Polyline::new_closed();
        for i in 0..64 {
            let angle = f64::from(i) * std::f64::consts::TAU / 64.0;
            polyline.add(angle.cos(), angle.sin(), 0.0);
        }
        for _ in 0..2 {
            let indexed = LinearWinding::new(&polyline).unwrap();
            for (a, b) in polyline.iter_segments() {
                let mid = (a.pos() + b.pos()).scale(0.5);
                for point in [
                    a.pos(),
                    mid,
                    Vector2::new(-2.0, mid.y),
                    Vector2::new(0.0, mid.y),
                ] {
                    assert_eq!(
                        indexed.at(point),
                        polyline.winding_number(point),
                        "{point:?}"
                    );
                }
            }
            polyline.invert_direction_mut();
        }
    }
}
