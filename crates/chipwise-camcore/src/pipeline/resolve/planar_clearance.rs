//! Fixed-scene certificates for translated, fixed-axis assembly bands.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};

use chipwise_geom::{Aabb2, Curve3, Point2, Point3, Unit3, Vec2, plane2d::BoundsIndex};
use chipwise_toolpath::PoseSample;

use super::PlanEnv;

const HEIGHT_BIN_MM: f64 = 1e-6;
const MAX_CACHED_LEVELS: usize = 64;
const MAX_COORDINATE_MM: f64 = 1e6;

type LevelKey = ([u64; 3], i64, i64);
type LevelCell = Arc<OnceLock<Option<Arc<Level>>>>;

#[derive(Default)]
pub(super) struct Levels(Mutex<BTreeMap<LevelKey, LevelCell>>);

impl Levels {
    pub(super) fn for_path(&self, env: &PlanEnv<'_>, samples: &[PoseSample]) -> Option<Arc<Level>> {
        let first = samples.first()?;
        let axis = first.axis;
        if samples.len() < 3 {
            return None;
        }
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for sample in samples {
            if sample.axis != axis || sample.tip.abs().max_element() > MAX_COORDINATE_MM {
                return None;
            }
            let height = sample.tip.dot(axis.get());
            low = low.min(height);
            high = high.max(height);
        }
        // Equal-height paths at a tilted orientation can straddle a bin
        // boundary by roundoff. Round near that boundary before caching.
        let lower_bin = (low / HEIGHT_BIN_MM).round() as i64;
        let upper_bin = (high / HEIGHT_BIN_MM).round() as i64;
        let key = (
            axis.get().to_array().map(f64::to_bits),
            lower_bin,
            upper_bin,
        );
        let cell = {
            let mut levels = self.0.lock().ok()?;
            let full = levels.len() >= MAX_CACHED_LEVELS;
            if full && !levels.contains_key(&key) {
                return None;
            }
            levels.entry(key).or_default().clone()
        };
        cell.get_or_init(|| {
            Level::build(
                env,
                axis,
                [lower_bin, upper_bin].map(|bin| bin as f64 * HEIGHT_BIN_MM),
            )
            .map(Arc::new)
        })
        .clone()
    }
}

pub(super) struct Level {
    axis: Unit3,
    axes: [Unit3; 2],
    pub(super) has_open_boundary: bool,
    shadows: Vec<Shadow>,
}

struct Shadow {
    triangles: Vec<Triangle>,
    index: BoundsIndex,
    radius: f64,
}

struct Triangle {
    edges: [ProjectedLine; 3],
}

struct ProjectedLine {
    start: Point2,
    direction: Vec2,
    length_squared: f64,
}

impl Level {
    fn build(env: &PlanEnv<'_>, axis: Unit3, [low_tip, high_tip]: [f64; 2]) -> Option<Self> {
        let (x, y) = axis.any_orthonormal_pair();
        let axes = [x, y];
        let mut shadows = Vec::new();
        let mut has_open_boundary = false;
        let bands = env.assembly.bounding_cylinders();
        for obstacle in env.scene.obstacles() {
            if obstacle.source.bounds().is_none() {
                continue;
            }
            // Mesh geometry permits an exact boundary projection. An open
            // surface also needs continuous exterior classification of the
            // same burial probes used by the 3D checker.
            let mesh = obstacle.source.fingerprint_mesh()?;
            has_open_boundary |= !obstacle.source.signed_distance_is_lipschitz();
            let scale = mesh
                .bounds()
                .min
                .abs()
                .max(mesh.bounds().max.abs())
                .max_element();
            if scale > MAX_COORDINATE_MM {
                return None;
            }
            let points: Vec<_> = mesh
                .vertices()
                .iter()
                .map(|&p| {
                    let xy = project(axes, p);
                    Point3::new(xy.x, xy.y, p.dot(axis.get()))
                })
                .collect();
            let [mut bottom, mut top] = [f64::INFINITY, f64::NEG_INFINITY];
            for point in &points {
                bottom = bottom.min(point.z);
                top = top.max(point.z);
            }
            for band in &bands {
                let margin = obstacle.required_clearance.max(obstacle.allowance).max(0.0);
                // Cover all tips in the cached depth bin, including the
                // permitted height variation within a pass. The guard also
                // covers projection, clipping and distance roundoff.
                let pad = margin + 4.0 * HEIGHT_BIN_MM;
                let low = low_tip + band.z_low - pad;
                let high = high_tip + band.z_high + pad;
                if top < low || bottom > high {
                    continue;
                }
                // The upper boundary of a closed solid covers the projection
                // of every occupied column above low. Projecting beyond high
                // can only enlarge the forbidden set. Chords in that excess
                // fall back to 3D, which can distinguish overhead geometry.
                let triangles = mesh
                    .triangles()
                    .iter()
                    .flat_map(|triangle| clip_above(triangle.map(|i| points[i as usize]), low))
                    .flatten()
                    .map(Triangle::new)
                    .collect::<Vec<_>>();
                let index = BoundsIndex::new(triangles.iter().map(Triangle::bounds));
                shadows.push(Shadow {
                    triangles,
                    index,
                    radius: band.r_max + pad,
                });
            }
        }
        Some(Self {
            axis,
            axes,
            has_open_boundary,
            shadows,
        })
    }

    pub(super) fn segment_clear(&self, from: Point3, to: Point3) -> bool {
        let segment = [from, to].map(|point| project(self.axes, point));
        self.footprint_clear(segment, 0.0)
    }

    /// Bound a short coaxial analytic segment by the capsule around its
    /// chord, widened by a two-way deviation allowance. The returned ball
    /// also covers the translation of open-mesh burial probes.
    pub(super) fn curve_clear(&self, curve: Curve3) -> Option<(Point3, f64)> {
        let from = curve.start();
        let to = curve.end();
        let deviation = match curve {
            Curve3::Line { .. } => 0.0,
            Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. } => {
                if normal != self.axis && normal != -self.axis {
                    return None;
                }
                let sweep = curve.sweep()?;
                if !sweep.is_finite() || sweep > std::f64::consts::PI {
                    return None;
                }
                let center = project(self.axes, center);
                let [a, b] = [from, to].map(|p| project(self.axes, p).distance(center));
                a.max(b) * sweep * sweep / 8.0 + (a - b).abs() + HEIGHT_BIN_MM
            }
        };
        let segment = [from, to].map(|point| project(self.axes, point));
        self.footprint_clear(segment, deviation)
            .then(|| (from.midpoint(to), from.distance(to) * 0.5 + deviation))
    }

    pub(super) fn orbit_clear(&self, curve: Curve3) -> bool {
        let (center, normal) = match curve {
            Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. } => {
                (center, normal)
            }
            Curve3::Line { .. } => return false,
        };
        if normal != self.axis && normal != -self.axis {
            return false;
        }
        let centre = project(self.axes, center);
        // Include both the analytic circle and the stored endpoints. A
        // coaxial helix stays between the endpoint heights used to build
        // this level range.
        let radius = [curve.start(), curve.end()]
            .into_iter()
            .map(|point| project(self.axes, point).distance(centre))
            .fold(0.0, f64::max);
        self.footprint_clear([centre; 2], radius)
    }

    fn footprint_clear(&self, segment: [Point2; 2], extra_radius: f64) -> bool {
        let bounds = Aabb2::from_points(segment);
        let line = ProjectedLine::new(segment);
        self.shadows.iter().all(|shadow| {
            let radius = shadow.radius + extra_radius;
            let radius_squared = radius * radius;
            shadow
                .index
                .visit_overlaps(bounds.expanded(radius), |index| {
                    shadow.triangles[index].clear(segment, &line, bounds, radius_squared)
                })
        })
    }
}

fn project([x, y]: [Unit3; 2], point: Point3) -> Point2 {
    Point2::new(point.dot(x.get()), point.dot(y.get()))
}

fn clip_above(points: [Point3; 3], low: f64) -> [Option<[Point2; 3]>; 2] {
    let mut clipped = [Point2::ZERO; 4];
    let mut len = 0;
    for i in 0..3 {
        let a = points[i];
        let b = points[(i + 1) % 3];
        if a.z >= low {
            clipped[len] = a.truncate();
            len += 1;
        }
        if (a.z >= low) != (b.z >= low) {
            let (a, b) = if a.z < b.z { (a, b) } else { (b, a) };
            clipped[len] = a.truncate().lerp(b.truncate(), (low - a.z) / (b.z - a.z));
            len += 1;
        }
    }
    [
        (len >= 3).then(|| [clipped[0], clipped[1], clipped[2]]),
        (len == 4).then(|| [clipped[0], clipped[2], clipped[3]]),
    ]
}

impl Triangle {
    fn new(points: [Point2; 3]) -> Self {
        Self {
            edges: std::array::from_fn(|i| ProjectedLine::new([points[i], points[(i + 1) % 3]])),
        }
    }

    fn bounds(&self) -> Aabb2 {
        Aabb2::from_points(self.edges.iter().map(|edge| edge.start))
    }

    fn clear(
        &self,
        segment: [Point2; 2],
        line: &ProjectedLine,
        bounds: Aabb2,
        radius_squared: f64,
    ) -> bool {
        // A segment can start inside the triangle without crossing its edges.
        let sides = self.edges.each_ref().map(|edge| edge.side(segment[0]));
        if sides.iter().all(|&side| side >= 0) || sides.iter().all(|&side| side <= 0) {
            return false;
        }
        let vertex_sides = self.edges.each_ref().map(|edge| line.side(edge.start));
        self.edges.iter().enumerate().all(|(i, edge)| {
            let next = (i + 1) % 3;
            let endpoints = [edge.start, self.edges[next].start];
            // Ambiguous orientations near roundoff take the fallback when the
            // projected boxes touch. Otherwise endpoints bound the closest pair.
            (vertex_sides[i] * vertex_sides[next] > 0
                || sides[i] * edge.side(segment[1]) > 0
                || !bounds.intersects(&Aabb2::from_points(endpoints)))
                && segment.iter().all(|&p| edge.distance2(p) > radius_squared)
                && endpoints
                    .iter()
                    .all(|&p| line.distance2(p) > radius_squared)
        })
    }
}

impl ProjectedLine {
    fn new([start, end]: [Point2; 2]) -> Self {
        let direction = end - start;
        Self {
            start,
            direction,
            length_squared: direction.length_squared(),
        }
    }

    fn side(&self, point: Point2) -> i8 {
        let delta = point - self.start;
        let area = self.direction.perp_dot(delta);
        let error = 32.0
            * f64::EPSILON
            * (self.direction.x.abs() * delta.y.abs() + self.direction.y.abs() * delta.x.abs());
        i8::from(area > error) - i8::from(area < -error)
    }

    fn distance2(&self, point: Point2) -> f64 {
        if self.length_squared == 0.0 {
            return point.distance_squared(self.start);
        }
        let delta = point - self.start;
        let t = (delta.dot(self.direction) / self.length_squared).clamp(0.0, 1.0);
        (delta - self.direction * t).length_squared()
    }
}
