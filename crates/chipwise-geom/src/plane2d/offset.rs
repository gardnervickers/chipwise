// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar.rs at d05c0df. See LICENSE.camlib.md.

use super::Approximation;
use super::contour::norm;
use super::{Contour2, Plane2dError, Region2, Result, Seg2, check_tolerance, envelope, kernel};
use crate::{GeomError, Point2};
use cavalier_contours::polyline::*;
use cavalier_contours::shape_algorithms::{Shape, ShapeOffsetOptions};
use clipper2_rust::{ClipperOffset, EndType, JoinType};
use serde::{Deserialize, Serialize};

/// Construction settings shared by planar offsets and Booleans.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OffsetOptions {
    /// Numerical and cleanup budget in millimetres, from 0.0000001 to 0.01.
    pub tolerance_mm: f64,
}

impl Default for OffsetOptions {
    fn default() -> Self {
        Self { tolerance_mm: 1e-5 }
    }
}

impl OffsetOptions {
    pub(super) fn checked_tolerance(self) -> Result<f64> {
        let tol = self.tolerance_mm;
        if (1e-7..=0.01).contains(&tol) {
            Ok(tol)
        } else {
            Err(GeomError::OutOfRange {
                what: "planar construction tolerance",
                value: tol,
                min: 1e-7,
                max: 0.01,
            }
            .into())
        }
    }
}

/// Side of an open chain, facing in its traversal direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffsetSide {
    /// To the left.
    Left,
    /// To the right.
    Right,
}

/// Canonical result of a filled-region offset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offset2 {
    /// Offset region, possibly empty.
    pub region: Region2,
    /// Accumulated boundary approximation.
    pub approximation: Approximation,
}

/// Probe grid divisions per axis over a hole or component's bounds.
const PROBES: usize = 4;

impl Region2 {
    /// Offsets filled space. A positive delta dilates, a negative delta erodes.
    ///
    /// Circular geometry survives the analytic construction. Numerical failures
    /// and short-edge input use a round integer fallback with reported chord and
    /// grid error. An outer ring that snaps to a line or point can be dilated
    /// along that support when the requested radius is resolvable. An erosion
    /// may split a component or remove it entirely.
    pub fn offset(&self, delta: f64, options: OffsetOptions) -> Result<Offset2> {
        let tol = options.checked_tolerance()?;
        check_delta(delta)?;
        let region = if delta == 0.0 || self.components().is_empty() {
            self.clone()
        } else if let Some((center, r)) = full_circle(self) {
            if r + delta <= 0.0 {
                Self::default()
            } else {
                let mut result = Self::circle(center, r + delta)?;
                result.approximation = self.approximation();
                result
            }
        } else {
            let bounds = self.bounds();
            if delta < 0.0 && -2.0 * delta >= (bounds.max - bounds.min).min_element() {
                return Ok(Offset2 {
                    region: Self::default(),
                    approximation: Approximation::default(),
                });
            }
            let origin = kernel::origin(bounds);
            let epsilon = kernel::epsilon(tol, bounds)?;
            let analytic = kernel::analytic(|| self.analytic_offset(delta, tol, origin, epsilon));
            match analytic {
                Ok(region) if !region.components().is_empty() => region,
                // Clipper supplies an independent check for suspect empty
                // results in topology-changing cuts.
                _ => {
                    let fallback = self.integer_offset(delta, tol, origin)?;
                    if delta > 0.0 && fallback.components().is_empty() {
                        return Err(Plane2dError::Kernel("dilation removed all filled area"));
                    }
                    fallback
                }
            }
        };
        Ok(Offset2 {
            approximation: region.approximation(),
            region,
        })
    }

    /// Erodes the region by cutter radius, stock allowance, source uncertainty,
    /// and one construction tolerance, as in camlib's cutter-region operation.
    pub fn cutter_region(
        &self,
        radius: f64,
        allowance: f64,
        options: OffsetOptions,
    ) -> Result<Offset2> {
        check_tolerance(radius)?;
        check_tolerance(allowance)?;
        self.offset(
            -(radius
                + allowance
                + self.approximation().total_error_mm()
                + options.checked_tolerance()?),
            options,
        )
    }

    fn analytic_offset(&self, delta: f64, tol: f64, origin: Point2, epsilon: f64) -> Result<Self> {
        let mut approximation = self.approximation();
        let simplified = if delta < 0.0 {
            envelope::erosion_envelope(&kernel::definition(self), tol).and_then(
                |(definition, error)| {
                    kernel::match_components(definition, tol, Approximation::default())
                        .ok()
                        .map(|r| (r, error))
                },
            )
        } else {
            None
        };
        let input = if let Some((region, error)) = &simplified {
            approximation.normalization_error_mm += *error;
            region
        } else {
            self
        };
        let polys = input
            .contours()
            .map(|c| kernel::pline(c, origin, epsilon))
            .collect::<Result<Vec<_>>>()?;
        let shape = Shape::from_plines(polys);
        let output = shape.parallel_offset(
            -delta,
            &ShapeOffsetOptions {
                pos_equal_eps: epsilon,
                offset_dist_eps: 4.0 * epsilon,
                slice_join_eps: 4.0 * epsilon,
            },
        );
        let components = kernel::group_loops(
            output.ccw_plines.into_iter().map(|p| p.polyline).collect(),
            output.cw_plines.into_iter().map(|p| p.polyline).collect(),
            origin,
        )?;
        let mut result = kernel::finish(components, tol, approximation)?;
        self.check_offset(&mut result, delta, tol)?;
        Ok(result)
    }

    fn integer_offset(&self, delta: f64, tol: f64, origin: Point2) -> Result<Self> {
        let grid = (tol / 128.0).max(kernel::INTEGER_GRID_FLOOR_MM);
        // Snapping can collapse an input loop or leave a generated short
        // edge that cannot be contracted safely. Rebuild once from the
        // source on the finest grid, with all the same output checks.
        match self.integer_offset_at_grid(delta, tol, origin, grid) {
            Err(
                Plane2dError::Resolution(kernel::COLLAPSED_OFFSET_BOUNDARY)
                | Plane2dError::Topology(super::constructed::BLOCKED_SHORT_EDGE),
            ) if grid > kernel::INTEGER_GRID_FLOOR_MM => {
                self.integer_offset_at_grid(delta, tol, origin, kernel::INTEGER_GRID_FLOOR_MM)
            }
            result => result,
        }
    }

    fn integer_offset_at_grid(
        &self,
        delta: f64,
        tol: f64,
        origin: Point2,
        grid: f64,
    ) -> Result<Self> {
        let chord = if self.has_arcs() { tol / 8.0 } else { 0.0 };
        let mut carriers = Vec::new();
        let paths = kernel::integer_paths(
            self,
            origin,
            grid,
            chord,
            kernel::IntegerPathUse::Offset {
                delta,
                collapsed_outers: (grid == kernel::INTEGER_GRID_FLOOR_MM).then_some(&mut carriers),
            },
        )?;
        let round_join = tol / 4.0;
        let mut offset = ClipperOffset::new(2.0, round_join / grid, false, false);
        offset.add_paths(&paths, JoinType::Round, EndType::Polygon);
        offset.add_paths(&carriers, JoinType::Round, EndType::Round);
        let mut paths = Vec::new();
        offset.execute(delta / grid, &mut paths);
        if offset.error_code() != 0 {
            return Err(Plane2dError::Kernel("integer offset failed"));
        }
        let mut approximation = self.approximation();
        approximation.chord_error_mm += chord + round_join;
        approximation.quantization_grid_mm += grid;
        let mut result = kernel::integer_result(paths, origin, grid, tol, approximation)?;
        self.check_offset(&mut result, delta, tol)?;
        if !carriers.is_empty() {
            // Boundary probes cannot detect a missing capsule. Require the
            // entire carrier to have the expected interior clearance, less
            // the same error allowed by the boundary guard.
            let local_error =
                result.approximation().total_error_mm() - self.approximation().total_error_mm();
            let minimum = delta - tol - local_error.max(0.0);
            for carrier in carriers {
                let point =
                    |p: clipper2_rust::Point64| origin + grid * Point2::new(p.x as f64, p.y as f64);
                let from = point(carrier[0]);
                let retained = if let Some(&end) = carrier.get(1) {
                    super::edges::clearance_within(
                        &result,
                        Seg2::Line {
                            from,
                            to: point(end),
                        },
                        minimum,
                        f64::INFINITY,
                    )?
                } else {
                    result.signed_clearance(from) >= minimum
                };
                if minimum <= 0.0 || !retained {
                    return Err(Plane2dError::Resolution(kernel::COLLAPSED_OFFSET_BOUNDARY));
                }
            }
        }
        Ok(result)
    }

    fn check_offset(&self, result: &mut Self, delta: f64, tol: f64) -> Result<()> {
        // Compare analytic signed distance to source, so a kink or loop
        // mis-joined at a near tangent cannot bypass topology checks.
        let error = result.approximation().total_error_mm() - self.approximation().total_error_mm();
        let limit = tol + error.max(0.0);
        let mut largest: f64 = 0.0;
        for c in result.contours() {
            for &seg in c.segments() {
                for t in [0.0, 0.5] {
                    let deviation = (self.signed_clearance(seg.point_at(t)) + delta).abs();
                    if !deviation.is_finite() || deviation > limit {
                        return Err(Plane2dError::Kernel(
                            "offset boundary failed the source distance guard",
                        ));
                    }
                    largest = largest.max(deviation);
                }
            }
        }
        // A dropped boundary leaves nothing for the distance guard to
        // measure: a dilation that loses a hole, or an erosion that loses a
        // component. Probe well inside each source hole (or component) and
        // require the result to keep it on the same side.
        let margin = 2.0 * limit;
        let contours: Vec<&Contour2> = if delta > 0.0 {
            self.components().iter().flat_map(|c| &c.holes).collect()
        } else {
            self.components().iter().map(|c| &c.outer).collect()
        };
        for contour in contours {
            let b = contour.bounds();
            let probes = (1..PROBES).flat_map(|i| {
                (1..PROBES).map(move |j| {
                    b.min + (b.max - b.min) * Point2::new(i as f64, j as f64) / PROBES as f64
                })
            });
            for p in probes {
                let source = self.signed_clearance(p);
                let kept = if delta > 0.0 {
                    source < -(delta + margin) && result.signed_clearance(p) >= 0.0
                } else {
                    source > -delta + margin && result.signed_clearance(p) <= 0.0
                };
                if kept {
                    return Err(Plane2dError::Kernel(
                        "offset dropped a hole or component the distance allows",
                    ));
                }
            }
        }
        let bounds = self.bounds().union(&result.bounds());
        let roundoff = 128.0
            * f64::EPSILON
            * bounds
                .min
                .abs()
                .max(bounds.max.abs())
                .max_element()
                .max(delta.abs());
        if largest > error.max(0.0) + roundoff {
            result.approximation.normalization_error_mm += largest - error.max(0.0);
            if !result.approximation.valid() {
                return Err(Plane2dError::Resolution(
                    "offset deviation is not representable",
                ));
            }
        }
        Ok(())
    }
}

impl Contour2 {
    /// Offsets an open curve by a nonnegative distance on the specified side.
    ///
    /// The result can contain several open chains. Uses the default analytic
    /// construction tolerance; unusable or ambiguous slices return a typed error.
    pub fn offset_open(&self, delta: f64, side: OffsetSide) -> Result<Vec<Self>> {
        self.offset_open_with_options(delta, side, OffsetOptions::default())
    }

    /// Open offset with caller-selected construction tolerance.
    pub fn offset_open_with_options(
        &self,
        delta: f64,
        side: OffsetSide,
        options: OffsetOptions,
    ) -> Result<Vec<Self>> {
        let tol = options.checked_tolerance()?;
        check_tolerance(delta)?;
        check_delta(delta)?;
        if self.is_closed() {
            return Err(Plane2dError::Topology(
                "open offset requires an open contour",
            ));
        }
        if delta == 0.0 {
            return Ok(vec![self.clone()]);
        }
        let bounds = self.bounds();
        let epsilon = kernel::epsilon(tol, bounds)?;
        let origin = kernel::origin(bounds);
        let pline = kernel::pline(self, origin, epsilon)?;
        let delta = if side == OffsetSide::Left {
            delta
        } else {
            -delta
        };
        kernel::analytic(|| {
            let outputs = pline.parallel_offset_opt(
                delta,
                &PlineOffsetOptions {
                    handle_self_intersects: true,
                    pos_equal_eps: epsilon,
                    offset_dist_eps: 4.0 * epsilon,
                    ..Default::default()
                },
            );
            let mut result = Vec::new();
            for p in outputs {
                if p.is_closed() {
                    return Err(Plane2dError::Kernel("open offset returned a closed slice"));
                }
                let mut vertices = Vec::new();
                for v in p.iter_vertexes() {
                    let vertex = [v.x + origin.x, v.y + origin.y, v.bulge];
                    // Duplicate zero-length generated lines are identities.
                    if vertices.last().is_some_and(|prev: &[f64; 3]| {
                        prev[0] == vertex[0] && prev[1] == vertex[1] && prev[2] == 0.0
                    }) {
                        vertices.pop();
                    }
                    vertices.push(vertex);
                }
                let mut contour = Self::from_bulges(&vertices, false, tol)?;
                for seg in contour.segments() {
                    for t in [0.0, 0.5, 1.0] {
                        let p = seg.point_at(t);
                        if (norm(self.closest_point(p) - p) - delta.abs()).abs() > tol {
                            return Err(Plane2dError::Kernel(
                                "open offset failed the source distance guard",
                            ));
                        }
                    }
                }
                let mut approximation = self.approximation();
                approximation.normalization_error_mm +=
                    contour.approximation().normalization_error_mm;
                contour.approximation = approximation;
                result.push(contour);
            }
            result.sort_by(super::contour::contour_order);
            Ok(result)
        })
    }
}

fn full_circle(region: &Region2) -> Option<(Point2, f64)> {
    let [component] = region.components() else {
        return None;
    };
    let [
        Seg2::Arc {
            from, to, center, ..
        },
    ] = component.outer.segments()
    else {
        return None;
    };
    (component.holes.is_empty() && from == to).then(|| (*center, norm(from - center)))
}

fn check_delta(delta: f64) -> Result<()> {
    if delta.is_finite() && delta.abs() <= 1e6 {
        Ok(())
    } else {
        Err(GeomError::OutOfRange {
            what: "planar offset",
            value: delta,
            min: -1e6,
            max: 1e6,
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(min: f64, max: f64, ccw: bool) -> Contour2 {
        let mut corners = vec![
            [min, min, 0.0],
            [max, min, 0.0],
            [max, max, 0.0],
            [min, max, 0.0],
        ];
        if !ccw {
            corners.reverse();
        }
        Contour2::from_bulges(&corners, true, 1e-9).unwrap()
    }

    fn sliver(start: f64, length: f64) -> Contour2 {
        let end = start + length;
        Contour2::from_bulges(
            &[
                [start, start, 0.0],
                [end, end, 0.0],
                [start, start + 1e-11, 0.0],
            ],
            true,
            0.0,
        )
        .unwrap()
    }

    #[test]
    fn blocked_short_edge_rebuilds_the_offset_from_source() {
        // A square hole with a faceted bevel. Use binary grid units so
        // the coarse result touches its own edge exactly: the run through
        // (192227,192659), (192239,192671), (192239,192670) doubles back
        // onto its first segment at (192229,192661).
        let grid = 1.0 / 32768.;
        let tol = 128. * grid;
        let delta = 98584. * grid;
        let bevel = [
            [-393216., -393216.],
            [-393216., 393216.],
            [131072., 393232.],
            [261936., 262368.],
            [262144., 262144.],
            [262512., 261792.],
            [264432., 259840.],
            [393216., 126000.],
            [393216., -393216.],
        ];
        let hole =
            Contour2::from_bulges(&bevel.map(|[x, y]| [x * grid, y * grid, 0.]), true, 0.).unwrap();
        let source = Region2::from_contours(vec![square(-16., 16., true), hole], 0.).unwrap();
        assert!(matches!(
            source.integer_offset_at_grid(delta, tol, Point2::ZERO, grid),
            Err(Plane2dError::Topology(
                super::super::constructed::BLOCKED_SHORT_EDGE
            ))
        ));
        let grown = source.integer_offset(delta, tol, Point2::ZERO).unwrap();
        assert_eq!(grown.components().len(), 1);
        assert_eq!(grown.components()[0].holes.len(), 1);
        assert_eq!(
            grown.approximation().quantization_grid_mm,
            kernel::INTEGER_GRID_FLOOR_MM
        );
        assert!(grown.signed_clearance(Point2::ZERO) < 0.);
        assert!(grown.signed_clearance(Point2::splat(6.)) > 0.);
        assert!(grown.signed_clearance(Point2::splat(5.)) < 0.);
    }

    #[test]
    fn offset_collapsed_pinhole_is_filled_only_by_dilation() {
        let ring = Region2::from_contours(
            vec![
                square(0., 10., true),
                sliver(2., 2e-11),
                square(4., 7., false),
            ],
            0.,
        )
        .unwrap();
        let offset = |delta| ring.integer_offset(delta, 0.001, Point2::splat(5.));
        let grown = offset(0.25).unwrap();
        assert_eq!(grown.components().len(), 1);
        assert_eq!(grown.components()[0].holes.len(), 1);
        assert!(grown.signed_clearance(Point2::splat(2.)) > 0.);
        assert!(grown.signed_clearance(Point2::splat(5.)) < 0.);
        assert!(matches!(
            offset(-0.25),
            Err(Plane2dError::Resolution(kernel::COLLAPSED_OFFSET_BOUNDARY))
        ));
    }

    #[test]
    fn offset_collapsed_diagonal_island_grows_along_its_whole_span() {
        // Both coordinate spans are larger than the offset. Only the
        // transverse thickness vanishes when the vertices land on a line.
        let islands =
            Region2::from_contours(vec![square(-6., -1., true), sliver(2., 4.)], 0.).unwrap();
        let offset = |delta| islands.integer_offset(delta, 0.001, Point2::ZERO);
        let cut = offset(-0.25).unwrap();
        assert_eq!(cut.components().len(), 1);
        assert!((cut.area() - 4.5 * 4.5).abs() < 1e-6);
        let grown = offset(0.25).unwrap();
        assert_eq!(grown.components().len(), 2);
        let normal = Point2::new(-1.0, 1.0).normalize();
        let end = Point2::ONE.normalize();
        for point in [
            Point2::splat(4.0) + 0.24 * normal,
            Point2::splat(6.0) + 0.24 * end,
            Point2::splat(2.0) - 0.24 * end,
        ] {
            assert!(grown.signed_clearance(point) > 0.0, "{point:?}");
        }
        assert!(grown.signed_clearance(Point2::splat(4.0) + 0.26 * normal) < 0.0);
        assert!(grown.signed_clearance(Point2::new(2.0, 6.0)) < 0.0);
        // A sub-grid contraction alone is insufficient evidence.
        assert!(matches!(
            offset(-1e-12),
            Err(Plane2dError::Resolution(kernel::COLLAPSED_OFFSET_BOUNDARY))
        ));
        assert!(matches!(
            offset(1e-12),
            Err(Plane2dError::Resolution(kernel::COLLAPSED_OFFSET_BOUNDARY))
        ));
    }

    #[test]
    fn a_collapsed_island_inside_a_hole_dilates_to_a_disk() {
        let region = Region2::from_contours(
            vec![
                square(0.0, 10.0, true),
                square(1.0, 9.0, false),
                sliver(5.0, 2e-11),
            ],
            0.0,
        )
        .unwrap();
        let grown = region
            .offset(0.25, OffsetOptions::default())
            .unwrap()
            .region;
        assert_eq!(grown.components().len(), 2);
        assert!(grown.signed_clearance(Point2::new(5.24, 5.0)) > 0.0);
        assert!(grown.signed_clearance(Point2::new(5.26, 5.0)) < 0.0);
    }

    /// A dilation that loses a hole wider than twice the distance leaves no
    /// boundary for the distance guard to measure; the hole probe refuses it.
    #[test]
    fn a_dilation_that_drops_a_hole_is_refused() {
        let tol = 1e-5;
        let ring =
            Region2::from_contours(vec![square(0.0, 10.0, true), square(3.0, 7.0, false)], tol)
                .unwrap();
        let mut whole = Region2::from_contours(vec![square(-0.5, 10.5, true)], tol).unwrap();
        assert!(ring.check_offset(&mut whole, 0.5, tol).is_err());
        let mut kept = ring
            .offset(0.5, OffsetOptions { tolerance_mm: tol })
            .unwrap()
            .region;
        assert_eq!(kept.components()[0].holes.len(), 1);
        assert!(ring.check_offset(&mut kept, 0.5, tol).is_ok());
        // An erosion that loses a component the distance allows is refused.
        let mut empty = Region2::default();
        assert!(ring.check_offset(&mut empty, -0.5, tol).is_err());
    }
}
