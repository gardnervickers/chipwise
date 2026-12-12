//! Sampled ray projection in native UV. The grid localizes nonlinear solves;
//! its padded cell bounds are estimates, so a miss does not certify clearance.

use chipwise_geom::{Aabb3, Point2, Point3, Vec3};
use haecceity::{
    geom::{self, COORD_FLOOR},
    nurbs::{NurbsSurface, breaks},
};

use super::{FaceError, FreeformFace, SurfaceSample};

const ROOT_GAP_MM: f64 = 1e-10;
const START_EPS_MM: f64 = 1e-12;
const GRAZING_COS: f64 = 1e-3;
const SAME_UV_FRACTION: f64 = 1e-8;
const MAX_GRID_POINTS: usize = 1 << 17;
const CELLS_PER_BLOCK: usize = 32;

#[derive(Debug)]
pub(super) struct SeedGrid {
    cells: Vec<SeedCell>,
    blocks: Vec<Aabb3>,
    usable: bool,
}

#[derive(Debug)]
struct SeedCell {
    bounds: Aabb3,
    uv: Point2,
}

impl SeedGrid {
    fn build(surface: &NurbsSurface) -> Self {
        let refused = Self {
            cells: Vec::new(),
            blocks: Vec::new(),
            usable: false,
        };
        let us = stations(&surface.knots_u, surface.degree_u);
        let vs = stations(&surface.knots_v, surface.degree_v);
        if us.len().saturating_mul(vs.len()) > MAX_GRID_POINTS || us.len() < 3 || vs.len() < 3 {
            return refused;
        }
        let mut points = Vec::with_capacity(us.len() * vs.len());
        for &u in &us {
            for &v in &vs {
                let point = Point3::from_array(surface.value(u, v));
                if !point.is_finite() {
                    return refused;
                }
                points.push(point);
            }
        }
        let at = |i: usize, j: usize| points[i * vs.len() + j];
        let mut cells = Vec::with_capacity((us.len() / 2) * (vs.len() / 2));
        for i in (0..us.len() - 2).step_by(2) {
            for j in (0..vs.len() - 2).step_by(2) {
                let [a, b, c, d] = [at(i, j), at(i + 2, j), at(i + 2, j + 2), at(i, j + 2)];
                let samples = [
                    (at(i + 1, j), a, b),
                    (at(i + 2, j + 1), b, c),
                    (at(i + 1, j + 2), c, d),
                    (at(i, j + 1), d, a),
                    (at(i + 1, j + 1), a, c),
                ];
                // Sample both directions and the cell diagonal. The allowance
                // widens the seeding region where the surface bends off its chords.
                let deviation = samples
                    .iter()
                    .map(|&(p, from, to)| p.distance(from.lerp(to, 0.5)))
                    .fold(0.0, f64::max);
                let bounds =
                    Aabb3::from_points([a, b, c, d]).expanded(2.0 * deviation + COORD_FLOOR);
                if bounds.is_empty() {
                    return refused;
                }
                cells.push(SeedCell {
                    bounds,
                    uv: Point2::new(us[i + 1], vs[j + 1]),
                });
            }
        }
        let blocks = cells
            .chunks(CELLS_PER_BLOCK)
            .map(|chunk| {
                chunk
                    .iter()
                    .fold(Aabb3::empty(), |bounds, cell| bounds.union(&cell.bounds))
            })
            .collect();
        Self {
            cells,
            blocks,
            usable: true,
        }
    }
}

fn stations(knots: &[f64], degree: usize) -> Vec<f64> {
    let breaks = breaks(knots, degree);
    let steps = 2 * (2 * degree).max(6);
    if breaks.len().saturating_mul(steps) > MAX_GRID_POINTS {
        return Vec::new();
    }
    let mut stations = Vec::new();
    for pair in breaks.windows(2) {
        for i in 0..steps {
            stations.push(pair[0] + (pair[1] - pair[0]) * i as f64 / steps as f64);
        }
    }
    stations.extend(breaks.last().copied());
    stations
}

struct Ray {
    origin: Point3,
    direction: Vec3,
    // Reciprocal for each nonzero direction component, reused across cells.
    inverse: Vec3,
    limit: f64,
}

impl Ray {
    fn intersects(&self, bounds: Aabb3) -> bool {
        let (mut start, mut end): (f64, f64) = (0.0, self.limit + COORD_FLOOR);
        for axis in 0..3 {
            let low = bounds.min[axis] - self.origin[axis];
            let high = bounds.max[axis] - self.origin[axis];
            if self.direction[axis] == 0.0 {
                if low > 0.0 || high < 0.0 {
                    return false;
                }
            } else {
                let at_low = low * self.inverse[axis];
                let at_high = high * self.inverse[axis];
                start = start.max(at_low.min(at_high));
                end = end.min(at_low.max(at_high));
                if start > end {
                    return false;
                }
            }
        }
        true
    }

    fn across(&self, offset: Vec3) -> Vec3 {
        offset - offset.dot(self.direction) * self.direction
    }

    fn candidate(&self, surface: &NurbsSurface, mut uv: Point2) -> Option<Point2> {
        let (u0, u1, v0, v1) = surface.domain();
        let lower = Point2::new(u0, v0);
        let upper = Point2::new(u1, v1);
        let span = upper - lower;
        let gap = |s: Point3| self.across(s - self.origin);
        for _ in 0..40 {
            let (point, du, dv) = surface.value_and_partials(uv.x, uv.y);
            let residual = gap(Point3::from_array(point));
            if residual.length() <= ROOT_GAP_MM {
                break;
            }
            // Use unit-square parameter steps so damping does not depend on
            // whether the STEP parameters happen to be radians or millimetres.
            let u = self.across(Vec3::from_array(du) * span.x);
            let v = self.across(Vec3::from_array(dv) * span.y);
            let (uu, vv, mixed) = (u.length_squared(), v.length_squared(), u.dot(v));
            let damping = 32.0 * f64::EPSILON * (uu + vv);
            let ru = residual.dot(u);
            let rv = residual.dot(v);
            let det = u.cross(v).length_squared() + damping * (uu + vv + damping);
            if !det.is_finite() || det <= 0.0 {
                break;
            }
            let mut step = span
                * Point2::new(
                    (mixed * rv - (vv + damping) * ru) / det,
                    (mixed * ru - (uu + damping) * rv) / det,
                );
            // Solve in the remaining direction when clamped against a domain edge.
            if (uv.x == u0 && step.x < 0.0) || (uv.x == u1 && step.x > 0.0) {
                step = Point2::new(0.0, -span.y * rv / (vv + damping));
            } else if (uv.y == v0 && step.y < 0.0) || (uv.y == v1 && step.y > 0.0) {
                step = Point2::new(-span.x * ru / (uu + damping), 0.0);
            }
            if !step.is_finite() {
                break;
            }
            let next = (0..12).find_map(|power| {
                let next = (uv + step * 0.5_f64.powi(power)).clamp(lower, upper);
                let residual_next = gap(Point3::from_array(surface.value(next.x, next.y)));
                (residual_next.length_squared() < residual.length_squared()).then_some(next)
            });
            let Some(next) = next else { break };
            uv = next;
        }
        let offset = Point3::from_array(surface.value(uv.x, uv.y)) - self.origin;
        let distance = offset.dot(self.direction);
        let end_roundoff = 8.0 * f64::EPSILON * self.limit.max(1.0);
        (distance > START_EPS_MM
            && distance <= self.limit + end_roundoff
            && self.across(offset).length() <= COORD_FLOOR)
            .then_some(uv)
    }
}

fn same_root(
    first: &SurfaceSample,
    second: &SurfaceSample,
    span: [f64; 2],
    periods: [Option<f64>; 2],
) -> bool {
    // The seam's two parameter representatives name one crossing. Using
    // spatial distance alone would also merge distinct folds of the patch.
    Point3::from_array(first.point).distance(Point3::from_array(second.point)) <= COORD_FLOOR
        && (0..2).all(|i| {
            let raw = (first.uv[i] - second.uv[i]).abs();
            let delta = periods[i].map_or(raw, |period| raw.min((raw - period).abs()));
            delta <= SAME_UV_FRACTION * span[i]
        })
}

pub(super) fn project(
    face: &FreeformFace<'_>,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
) -> Result<SurfaceSample, FaceError> {
    let origin = Point3::from_array(origin);
    if !origin.is_finite() || !max_distance.is_finite() || max_distance <= 0.0 {
        return Err(FaceError::InvalidInput);
    }
    let direction = Vec3::from_array(geom::unit(direction).ok_or(FaceError::InvalidInput)?);
    let ray = Ray {
        origin,
        direction,
        inverse: direction.recip(),
        limit: max_distance,
    };
    let grid = face
        .projection
        .get_or_init(|| SeedGrid::build(face.surface));
    if !grid.usable {
        return Err(FaceError::Ambiguous);
    }
    let (u0, u1, v0, v1) = face.surface.domain();
    let span = [u1 - u0, v1 - v0];
    let mut answer = None;
    for (bounds, cells) in grid.blocks.iter().zip(grid.cells.chunks(CELLS_PER_BLOCK)) {
        if !ray.intersects(*bounds) {
            continue;
        }
        for cell in cells {
            if !ray.intersects(cell.bounds) {
                continue;
            }
            let Some(uv) = ray.candidate(face.surface, cell.uv) else {
                continue;
            };
            let sample = match face.evaluate(uv.to_array()) {
                Err(FaceError::OutsideTrim) => continue,
                result => result?,
            };
            let offset = Point3::from_array(sample.point) - origin;
            let incidence = Vec3::from_array(sample.normal).dot(direction).abs();
            if incidence < GRAZING_COS || ray.across(offset).length() > ROOT_GAP_MM {
                return Err(FaceError::Ambiguous);
            }
            if let Some(first) = &answer {
                if !same_root(first, &sample, span, face.trim.periods) {
                    return Err(FaceError::Ambiguous);
                }
            } else {
                answer = Some(sample);
            }
        }
    }
    answer.ok_or(FaceError::Miss)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::freeform::tests::face;
    use haecceity::uv::UvLoop;

    fn strip(lo: f64, hi: f64) -> UvLoop {
        UvLoop {
            points: vec![(lo, 0.), (hi, 0.), (hi, 1.), (lo, 1.), (lo, 0.)],
            anchors: vec![],
            sources: vec![],
            winds_u: false,
            winds_v: false,
        }
    }

    fn sweep(rows: [[f64; 2]; 4]) -> NurbsSurface {
        let controls = rows
            .iter()
            .map(|&[x, z]| vec![[x, 0., z], [x, 1., z]])
            .collect();
        NurbsSurface::new(
            3,
            1,
            controls,
            vec![vec![1.; 2]; 4],
            vec![0., 0., 0., 0., 1., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap()
    }

    #[test]
    fn coincident_crossings_keep_both_parameters_until_after_trimming() {
        // q=2u−1. S(u,v)=(q², v, q(q²−1/4)). The ray crosses both
        // q=±1/2 at the same point and meets each branch transversely.
        let patch = sweep([
            [1., -0.75],
            [-1. / 3., 13. / 12.],
            [-1. / 3., -13. / 12.],
            [1., 0.75],
        ]);
        let origin = [0.25, 0.4, -1.0];
        let direction = [0., 0., 2.];
        let entire = face(&patch, &[strip(0., 1.)]);
        assert_eq!(
            project(&entire, origin, direction, 2.0),
            Err(FaceError::Ambiguous)
        );
        for (clip, expected_u) in [(strip(0.1, 0.4), 0.25), (strip(0.6, 0.9), 0.75)] {
            let clipped = face(&patch, &[clip]);
            let sample = project(&clipped, origin, direction, 2.0).unwrap();
            assert!((sample.uv[0] - expected_u).abs() < 1e-9);
            assert!((sample.uv[1] - 0.4).abs() < 1e-9);
            assert!(Point3::from_array(sample.point).distance(Point3::new(0.25, 0.4, 0.0)) < 1e-9);
        }
    }

    #[test]
    fn a_tangent_outside_the_trim_does_not_hide_a_retained_crossing() {
        // S(u,v)=((u−1/4)²(u−3/4), v, u). One tangent and one crossing
        // are on the same ray, with UV and distance known independently.
        let patch = sweep([
            [-3. / 64., 0.],
            [19. / 192., 1. / 3.],
            [-11. / 64., 2. / 3.],
            [9. / 64., 1.],
        ]);
        let origin = [0.0, 0.4, -0.25];
        let direction = [0., 0., 1.];
        let both = face(&patch, &[strip(0., 1.)]);
        assert_eq!(
            project(&both, origin, direction, 2.0),
            Err(FaceError::Ambiguous)
        );
        let tangent = face(&patch, &[strip(0.1, 0.4)]);
        assert_eq!(
            project(&tangent, origin, direction, 2.0),
            Err(FaceError::Ambiguous)
        );
        let crossing = face(&patch, &[strip(0.6, 0.9)]);
        let sample = project(&crossing, origin, direction, 2.0).unwrap();
        assert!((sample.uv[0] - 0.75).abs() < 1e-9);
        assert!((sample.point[2] - 0.75).abs() < 1e-9);
        assert_eq!(
            project(&crossing, origin, direction, 0.9),
            Err(FaceError::Miss)
        );
    }
}
