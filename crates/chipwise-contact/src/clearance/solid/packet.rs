//! Independent meridian projections. The ordered scan consumes their
//! exact distances and witnesses just as it does scalar samples.

use chipwise_geom::{Point3, glam::DVec2};
use pulp::{Simd, WithSimd, bytemuck::cast_slice};

use super::{EdgeShape, MAX_COORDINATE, Solid, norm2};

pub(super) struct Project<'a, const N: usize> {
    pub solid: &'a Solid,
    pub points: [Point3; N],
}

fn lanes<S: Simd>(v: &S::f64s) -> &[f64] {
    cast_slice(std::slice::from_ref(v))
}

impl<const N: usize> WithSimd for Project<'_, N> {
    type Output = [(f64, Point3); N];

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) -> Self::Output {
        let mut result = [(f64::INFINITY, Point3::ZERO); N];
        let xyz = [
            self.points.map(|p| p.x),
            self.points.map(|p| p.y),
            self.points.map(|p| p.z),
        ];
        for start in (0..N).step_by(S::F64_LANES) {
            let count = (N - start).min(S::F64_LANES);
            let range = start..start + count;
            let [x, y, z] = xyz
                .each_ref()
                .map(|col| simd.partial_load_f64s(&col[range.clone()]));
            let square = |x| simd.mul_f64s(x, x);
            let r2 = simd.add_f64s(square(x), square(y));
            let mut radii = [0.0; N];
            let mut best = [f64::INFINITY; N];
            let mut witnesses = [DVec2::ZERO; N];
            let mut best_index = [usize::MAX; N];
            for (lane, radius) in radii[..count].iter_mut().enumerate() {
                let point = self.points[start + lane];
                let squared = lanes::<S>(&r2)[lane];
                *radius = if squared.is_normal() {
                    squared.sqrt()
                } else {
                    norm2(point.truncate())
                };
            }
            let r = simd.partial_load_f64s(&radii[..count]);
            let pz = &xyz[2][range];
            for (index, &edge) in self.solid.edges.iter().enumerate() {
                let (nr, nz) = match edge.shape {
                    EdgeShape::Line { length: 0.0, .. } => {
                        (simd.splat_f64s(edge.start.x), simd.splat_f64s(edge.start.y))
                    }
                    EdgeShape::Line { unit, length } => {
                        let sr = simd.splat_f64s(edge.start.x);
                        let sz = simd.splat_f64s(edge.start.y);
                        let ur = simd.splat_f64s(unit.x);
                        let uz = simd.splat_f64s(unit.y);
                        let t = simd.add_f64s(
                            simd.mul_f64s(simd.sub_f64s(r, sr), ur),
                            simd.mul_f64s(simd.sub_f64s(z, sz), uz),
                        );
                        let zero = simd.splat_f64s(0.0);
                        let length = simd.splat_f64s(length);
                        // Scalar clamp retains NaN and the sign of zero
                        // when neither strict comparison succeeds.
                        let t = simd.select_f64s_m64s(simd.less_than_f64s(t, zero), zero, t);
                        let t = simd.select_f64s_m64s(simd.greater_than_f64s(t, length), length, t);
                        (
                            simd.add_f64s(sr, simd.mul_f64s(ur, t)),
                            simd.add_f64s(sz, simd.mul_f64s(uz, t)),
                        )
                    }
                    EdgeShape::Arc(_) => continue,
                };
                let dr = simd.sub_f64s(nr, r);
                let dz = simd.sub_f64s(nz, z);
                let squared = simd.add_f64s(square(dr), square(dz));
                for lane in 0..count {
                    let sq = lanes::<S>(&squared)[lane];
                    let distance = if sq.is_normal() {
                        sq.sqrt()
                    } else {
                        chipwise_trig::hypot(lanes::<S>(&dr)[lane], lanes::<S>(&dz)[lane])
                    };
                    if distance < best[lane] {
                        best[lane] = distance;
                        best_index[lane] = index;
                        witnesses[lane] = DVec2::new(lanes::<S>(&nr)[lane], lanes::<S>(&nz)[lane]);
                    }
                }
            }
            for (index, &edge) in self.solid.edges.iter().enumerate() {
                let EdgeShape::Arc(arc) = edge.shape else {
                    continue;
                };
                for lane in 0..count {
                    let query = DVec2::new(radii[lane], pz[lane]);
                    let direction = query - arc.center;
                    let squared = direction.length_squared();
                    let length = if squared.is_normal() {
                        let length = squared.sqrt();
                        let scale = query.abs().max_element();
                        // The full circle bounds both the normalized witness
                        // and the endpoints, after allowing for roundoff and
                        // endpoint radius mismatch. A strict comparison keeps
                        // any tie. Outside the normal squared-norm range, use
                        // the original hypot and always refine.
                        if scale <= MAX_COORDINATE
                            && (length - arc.radius).abs() > best[lane] + self.solid.roundoff(scale)
                        {
                            continue;
                        }
                        length
                    } else {
                        chipwise_trig::hypot(direction.x, direction.y)
                    };
                    let candidate = edge.closest_arc(query, arc, direction, length);
                    let distance = norm2(candidate - query);
                    // The line pass supplied an upper bound. Restore the
                    // original first-edge tie order when an arc matches it.
                    if distance < best[lane]
                        || (distance == best[lane]
                            && distance.is_finite()
                            && index < best_index[lane])
                    {
                        best[lane] = distance;
                        best_index[lane] = index;
                        witnesses[lane] = candidate;
                    }
                }
            }
            for lane in 0..count {
                result[start + lane] = self.solid.finish_distance(
                    self.points[start + lane],
                    radii[lane],
                    best[lane],
                    witnesses[lane],
                );
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::Edge;
    use super::*;
    use crate::{ContactBackend, clearance::test_support::mold::Seed};
    use chipwise_cutter::{
        ComponentKind, Cutter, CutterShape, ProfilePoint, ProfileSegment, SegmentRole,
    };

    fn bits((distance, point): (f64, Point3)) -> (u64, [u64; 3]) {
        (distance.to_bits(), point.to_array().map(f64::to_bits))
    }

    #[test]
    fn axis_hypot_preserves_the_scalar_norm_bits() {
        for zero in [0.0, -0.0] {
            for value in [0.0, -0.0, -f64::from_bits(1), -f64::MAX, f64::NEG_INFINITY] {
                for (x, y) in [(zero, value), (value, zero)] {
                    assert_eq!(
                        super::super::axis_hypot(x, y).to_bits(),
                        chipwise_trig::hypot(x, y).to_bits()
                    );
                }
            }
        }
    }

    #[test]
    fn meridian_packets_preserve_scalar_distances_and_first_witness_bits() {
        let p = ProfilePoint::new;
        let role = SegmentRole::Cutting;
        let line = |start, end| ProfileSegment::Line { start, end, role };
        let mut solids: Vec<_> = [
            CutterShape::Flat { diameter: 2.0 },
            CutterShape::Ball { diameter: 2.0 },
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.25,
            },
            CutterShape::TaperedBall {
                ball_diameter: 1.0,
                half_angle: 0.25,
                length: 2.0,
            },
        ]
        .into_iter()
        .map(|shape| Solid::full_profile(Cutter::new(shape, 2.0).unwrap().profile()).unwrap())
        .collect();
        solids.push(Solid::new(&[line(p(0.25, 0.0), p(1.0, 0.0))], ComponentKind::Cutter).unwrap());
        // Distinct side and cap witnesses tie at (r=1/2, z=1/2).
        // Include an otherwise unreachable zero-length edge in the packet.
        let mut ties = Solid::new(
            &[
                line(p(0.0, 0.0), p(1.0, 0.0)),
                line(p(1.0, 0.0), p(1.0, 1.0)),
            ],
            ComponentKind::Cutter,
        )
        .unwrap();
        ties.edges.push(Edge::line(
            DVec2::new(0.5, 0.0),
            DVec2::new(0.5, 0.0),
            (ComponentKind::Cutter, role),
        ));
        solids.push(ties);
        // The arc and line are both half a unit from the circle center,
        // with distinct witnesses. The arc must win despite the line pass.
        let mut arc_tie =
            Solid::new(&[line(p(0.0, 0.0), p(1.0, 0.0))], ComponentKind::Cutter).unwrap();
        let feature = (ComponentKind::Cutter, role);
        arc_tie.fast = None;
        arc_tie.edges = vec![
            Edge::axial(
                ProfileSegment::Arc {
                    start: p(0.0, 0.0),
                    end: p(0.5, 0.5),
                    center: p(0.5, 0.0),
                    ccw: false,
                    role,
                },
                feature,
            ),
            Edge::line(DVec2::X, DVec2::X, feature),
        ];
        solids.push(arc_tie);
        let mut underflow =
            Solid::new(&[line(p(0.0, 0.0), p(1.0, 0.0))], ComponentKind::Cutter).unwrap();
        underflow.fast = None;
        let line_witness = DVec2::new(0.98, 0.0);
        underflow.edges = vec![
            Edge::axial(
                ProfileSegment::Arc {
                    start: p(0.0, -1.0),
                    end: p(1.0, 0.0),
                    center: p(0.0, 0.0),
                    ccw: true,
                    role,
                },
                feature,
            ),
            Edge::line(line_witness, line_witness, feature),
        ];
        solids.push(underflow);
        let mut seed = Seed(0xe14c_d19e_74f0_be22);
        let arch = ContactBackend::Simd.arch();
        for solid in &solids {
            for fast in [false, true] {
                let compare = |points: [Point3; 4]| {
                    let expected = points.map(|p| bits(solid.distance(p, fast)));
                    assert_eq!(
                        expected,
                        solid.distance_samples(points, fast, arch).map(bits)
                    );
                    let tail = [points[1], points[2], points[3]];
                    assert_eq!(
                        tail.map(|p| bits(solid.distance(p, fast))),
                        solid.distance_samples(tail, fast, arch).map(bits)
                    );
                };
                compare([
                    Point3::ZERO,
                    Point3::new(-0.0, 0.0, -0.0),
                    Point3::new(0.5, 0.0, 0.5),
                    Point3::new(0.5, -0.0, 0.5),
                ]);
                let tiny = 2.0 * f64::from_bits(1);
                compare([
                    Point3::new(tiny, 0.0, -tiny),
                    Point3::new(0.0, -tiny, -tiny),
                    Point3::new(tiny, tiny, tiny),
                    Point3::new(tiny, 0.0, 0.0),
                ]);
                for edge in &solid.edges {
                    compare(
                        [
                            edge.start.y.next_down(),
                            edge.start.y,
                            edge.end.y,
                            edge.end.y.next_up(),
                        ]
                        .map(|z| Point3::new(edge.start.x, -0.0, z)),
                    );
                    if let Some(arc) = edge.arc() {
                        compare([
                            Point3::new(arc.center.x, 0.0, arc.center.y),
                            Point3::new(arc.center.x, -0.0, arc.center.y),
                            Point3::new(arc.center.x.next_up(), 0.0, arc.center.y),
                            Point3::new(arc.center.x, 0.0, arc.center.y.next_down()),
                        ]);
                    }
                }
                for scale in [f64::from_bits(1), 1e-160, 1.0, 10.0, 1e100, 1e200] {
                    for _ in 0..64 {
                        compare(std::array::from_fn(|_| {
                            Point3::from_array(std::array::from_fn(|_| {
                                (2.0 * seed.uniform() - 1.0) * scale
                            }))
                        }));
                    }
                }
            }
        }
    }
}
