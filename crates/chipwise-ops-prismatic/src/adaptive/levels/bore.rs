//! Close a drilled opening as it would appear before drilling. A complete
//! cylinder is the fallback for synthetic bores and incomplete topology.

use super::{FaceId, PlanarBore, PlaneFrame, Point2, Point3, PointIn, TriMesh};
use std::collections::BTreeSet;

impl PlanarBore {
    /// A complete bore between two axial elevations in the operation chart.
    pub fn cylinder(centre: Point2, radius: f64, top: f64, bottom: f64) -> Self {
        Self {
            centre,
            radius,
            top,
            bottom,
            rim: Vec::new(),
        }
    }

    pub(super) fn in_reach(&self, depth: f64, flute: f64) -> bool {
        depth < self.top && depth + flute > self.bottom
    }

    /// Recover the upper trim of this particular diameter from the oriented
    /// wall facets. A hole through a step can have several entry elevations.
    pub fn with_wall(mut self, mesh: &TriMesh, frame: PlaneFrame, faces: &[FaceId]) -> Self {
        let inverse = frame.inverse();
        let local = |i: u32| {
            inverse
                .apply_point(PointIn::new(mesh.vertices()[i as usize]))
                .into_inner()
        };
        let eps = 1e-6_f64.max(self.radius * 1e-7);
        let on_wall = |p: Point3| {
            p.z >= self.bottom - eps
                && p.z <= self.top + eps
                && (p.truncate().distance(self.centre) - self.radius).abs() <= eps
        };
        let mut edges = BTreeSet::new();
        for face in faces {
            for range in mesh.face_triangle_ranges(*face) {
                for index in range.clone() {
                    let [a, b, c] = mesh.triangles()[index as usize];
                    if ![a, b, c].into_iter().all(|i| on_wall(local(i))) {
                        continue;
                    }
                    for (i, j) in [(a, b), (b, c), (c, a)] {
                        if !edges.remove(&(j, i)) {
                            edges.insert((i, j));
                        }
                    }
                }
            }
        }
        // On an inward-facing wall the top travels counterclockwise. The
        // bottom travels clockwise and a vertical seam spans no angle.
        let radial = |p: Point3| p.truncate() - self.centre;
        let mut rim: Vec<_> = edges
            .into_iter()
            .map(|(i, j)| [local(i), local(j)])
            .filter(|&[a, b]| radial(a).perp_dot(radial(b)) > eps * self.radius)
            .collect();
        if !rim.iter().flatten().any(|p| p.z < self.top - eps) {
            return self;
        }
        rim.sort_by(|a, b| radial(a[0]).to_angle().total_cmp(&radial(b[0]).to_angle()));
        // Do not infer a lowered mouth from a missing face, broken wall,
        // crossing port or a second turn of the rim.
        let closed = rim
            .iter()
            .zip(rim.iter().cycle().skip(1))
            .all(|(a, b)| a[1].truncate().distance(b[0].truncate()) <= eps);
        let turn: f64 = rim
            .iter()
            .map(|&[a, b]| radial(a).angle_to(radial(b)))
            .sum();
        if closed && (turn - std::f64::consts::TAU).abs() < 1e-6 {
            self.rim = rim;
        }
        self
    }

    /// At a split rim the surviving arcs are already in convex order.
    /// Joining consecutive ends bridges each interruption with a chord.
    /// Below every lip keep the exact circular plug instead.
    pub(super) fn close_exposed_rim(&self, depth: f64, caps: &mut Vec<[Point2; 3]>) -> bool {
        if self.rim.iter().flatten().all(|p| p.z > depth) {
            return false;
        }
        let mut points = Vec::new();
        for &[a, b] in &self.rim {
            if a.z > depth {
                points.push(a.truncate());
            }
            if (a.z > depth) != (b.z > depth) {
                let (lo, hi) = if a.z > b.z { (b, a) } else { (a, b) };
                points.push(
                    lo.truncate()
                        .lerp(hi.truncate(), (depth - lo.z) / (hi.z - lo.z)),
                );
            }
            if b.z > depth {
                points.push(b.truncate());
            }
        }
        points.dedup();
        if let [first, rest @ ..] = points.as_slice() {
            caps.extend(rest.windows(2).map(|w| [*first, w[0], w[1]]));
        }
        true
    }
}
