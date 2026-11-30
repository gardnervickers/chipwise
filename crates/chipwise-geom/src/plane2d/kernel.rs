// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported construction guards and integer conversion from camlib src/planar.rs
// at d05c0df. See LICENSE.camlib.md.

use super::{
    Approximation, Boundary, Component, Contour2, Plane2dError, Region2, Result, constructed,
};
use crate::{Aabb2, Point2};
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
    for hole in negatives {
        if hole.vertex_count() < 2 {
            return Err(Plane2dError::Kernel("collapsed hole"));
        }
        let point = hole.at(0).pos();
        let parent = positives
            .iter()
            .enumerate()
            .filter(|(_, p)| p.winding_number(point) != 0)
            .min_by(|(_, a), (_, b)| a.area().abs().total_cmp(&b.area().abs()))
            .map(|(i, _)| i)
            .ok_or(Plane2dError::Kernel("hole has no enclosing outer loop"))?;
        components[parent].holes.push(boundary(&hole));
    }
    Ok(components)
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

pub(super) fn integer_paths(
    region: &Region2,
    origin: Point2,
    grid: f64,
    chord: f64,
) -> Result<Paths64> {
    region
        .contours()
        .map(|c| {
            let (vertices, _) = c.sample(chord, f64::INFINITY)?;
            let mut path = Vec::with_capacity(vertices.len());
            for p in vertices {
                let q = (p - origin) / grid;
                if q.abs().max_element() > 1e14 || !q.is_finite() {
                    return Err(Plane2dError::Resolution(
                        "integer coordinate outside construction range",
                    ));
                }
                let point = Point64::new(q.x.round() as i64, q.y.round() as i64);
                if path.last() != Some(&point) {
                    path.push(point);
                }
            }
            if path.len() > 1 && path.first() == path.last() {
                path.pop();
            }
            if path.len() < 3 {
                return Err(Plane2dError::Resolution(
                    "quantization collapsed an input boundary",
                ));
            }
            Ok(path)
        })
        .collect()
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
        let mut p = Polyline::new_closed();
        for v in path {
            p.add(v.x as f64 * grid, v.y as f64 * grid, 0.0);
        }
        if p.vertex_count() < 3 || p.area() == 0.0 {
            return Err(Plane2dError::Kernel(
                "integer result has a collapsed boundary",
            ));
        }
        if p.area() > 0.0 {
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
pub(super) fn analytic<T>(f: impl FnOnce() -> Result<T> + std::panic::UnwindSafe) -> Result<T> {
    std::panic::catch_unwind(f)
        .map_err(|_| Plane2dError::Kernel("analytic construction rejected a slice"))?
}
