//! Close a drilled opening as it would appear before drilling. A complete
//! cylinder is the fallback for synthetic bores and incomplete topology.

use super::{FaceId, PlanarBore, PlaneFrame, Point2, Point3, PointIn, TriMesh};
use chipwise_geom::{Contour2, Seg2, SurfaceHint, VecIn, plane2d::triangulate_polygon};
use std::collections::BTreeSet;

/// Evidence for closing an opening, in the machining chart.
/// The reserved side is left of the oriented edge closing the standing rim.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Mouth {
    Slope { gradient: Point2, height: f64 },
    Step { low: f64, edge: Seg2 },
    // A full plug is necessary, but it can stand proud of a lower lip.
    Unresolved { top: f64, rim: Vec<Point3> },
}

/// The wall trim runs i→j. Exactly one other triangle must use that
/// same welded edge in the opposite direction.
fn adjacent(mesh: &TriMesh, [i, j]: [u32; 2]) -> Option<u32> {
    let edge = mesh
        .incident_edges(i)
        .into_iter()
        .find(|e| e.vertices == [i.min(j), i.max(j)])?;
    let [a, b] = edge.uses.as_slice() else {
        return None;
    };
    if a.forward == b.forward {
        return None;
    }
    let other = if a.forward == (i < j) { b } else { a };
    Some(other.triangle)
}

impl PlanarBore {
    /// A complete bore between two axial elevations in the operation chart.
    pub fn cylinder(centre: Point2, radius: f64, top: f64, bottom: f64) -> Self {
        Self {
            centre,
            radius,
            top,
            bottom,
            mouth: None,
        }
    }

    pub(super) fn in_reach(&self, depth: f64, flute: f64) -> bool {
        depth < self.top && depth + flute > self.bottom
    }

    /// Recover the upper trim of this particular diameter from the oriented
    /// wall facets. A hole through a step can have several entry elevations.
    /// Only a shared, supported trim justifies removing part of the plug.
    pub fn with_wall(
        mut self,
        mesh: &TriMesh,
        frame: PlaneFrame,
        faces: &[FaceId],
        surface: impl Fn(FaceId) -> Option<SurfaceHint>,
    ) -> Self {
        self.mouth = None;
        let inverse = frame.inverse();
        let local = |i: u32| {
            inverse
                .apply_point(PointIn::new(mesh.vertices()[i as usize]))
                .into_inner()
        };
        let eps = 1e-6_f64.max(self.radius * 1e-7);
        let on_wall = |p: Point3| {
            p.z >= self.bottom - eps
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
        let radial = |i| local(i).truncate() - self.centre;
        let mut rim: Vec<_> = edges
            .iter()
            .map(|&(i, j)| [i, j])
            .filter(|&[a, b]| radial(a).perp_dot(radial(b)) > eps * self.radius)
            .collect();
        if !rim.iter().flatten().any(|&i| local(i).z < self.top - eps) {
            return self;
        }
        rim.sort_by(|a, b| radial(a[0]).to_angle().total_cmp(&radial(b[0]).to_angle()));
        // Do not infer a lowered mouth from a missing face, broken wall,
        // crossing port or a second turn of the rim.
        let closed = rim.iter().zip(rim.iter().cycle().skip(1)).all(|(a, b)| {
            a[1] == b[0]
                || (radial(a[1]).distance(radial(b[0])) <= eps && edges.contains(&(a[1], b[0])))
        });
        let turn: f64 = rim
            .iter()
            .map(|&[a, b]| radial(a).angle_to(radial(b)))
            .sum();
        if closed && (turn - std::f64::consts::TAU).abs() < 1e-6 {
            // A nominal feature depth can be rounded below the welded
            // lip. Keep that evidence for the cleanup height, but never
            // infer a lower support surface from an out-of-range rim.
            let highest = rim
                .iter()
                .flatten()
                .map(|&i| local(i).z)
                .fold(self.top, f64::max);
            if highest <= self.top + eps {
                self.mouth = self.support(mesh, frame, &rim, surface, eps);
            }
            if self.mouth.is_none() {
                // A side breakout into air is not a second, lower lip.
                // Require actual upward material sharing the welded edge.
                let mut lips = BTreeSet::new();
                for edge in rim {
                    let Some(other) = adjacent(mesh, edge) else {
                        continue;
                    };
                    let [a, b, c] = mesh.triangles()[other as usize].map(local);
                    if (b - a).cross(c - a).z > 0. {
                        lips.extend(edge);
                    }
                }
                if !lips.is_empty() {
                    self.mouth = Some(Mouth::Unresolved {
                        top: highest,
                        rim: lips.into_iter().map(local).collect(),
                    });
                }
            }
        }
        self
    }

    /// Cleanup height before floor leave, and lower lips where the full
    /// plug stands above retained material at this level. A proved
    /// continuation already follows the surface. A flat deck cannot
    /// straddle the cut.
    pub fn exposed_rim(&self, depth: f64) -> Option<(f64, impl Iterator<Item = Point2>)> {
        let Mouth::Unresolved { top, rim } = self.mouth.as_ref()? else {
            return None;
        };
        if depth >= self.top || !rim.iter().any(|p| p.z > depth) {
            return None;
        }
        Some((
            *top,
            rim.iter()
                .filter(move |p| p.z < depth)
                .map(|p| p.truncate()),
        ))
    }

    fn support(
        &self,
        mesh: &TriMesh,
        frame: PlaneFrame,
        rim: &[[u32; 2]],
        surface: impl Fn(FaceId) -> Option<SurfaceHint>,
        eps: f64,
    ) -> Option<Mouth> {
        let inverse = frame.inverse();
        let local = |i: u32| {
            inverse
                .apply_point(PointIn::new(mesh.vertices()[i as usize]))
                .into_inner()
        };
        let neighbor = |[i, j]: [u32; 2]| {
            let id = mesh.face_of()[adjacent(mesh, [i, j])? as usize];
            let hint = surface(id)?;
            if let SurfaceHint::Plane { normal, offset_mm } = hint
                && [i, j].into_iter().any(|index| {
                    (normal.get().dot(mesh.vertices()[index as usize]) - offset_mm).abs() > eps
                })
            {
                return None;
            }
            Some(hint)
        };
        let jumps: Vec<_> = rim
            .iter()
            .zip(rim.iter().cycle().skip(1))
            .filter_map(|(a, b)| (a[1] != b[0]).then_some([a[1], b[0]]))
            .collect();
        let axis = |v| inverse.apply_vec(VecIn::new(v)).into_inner();
        if jumps.is_empty() {
            // A common plane supports a sloping trim. Samples of the trim
            // alone cannot distinguish a plane from a curved roof.
            let first = neighbor(*rim.first()?)?;
            let SurfaceHint::Plane { normal, .. } = first else {
                return None;
            };
            let n = axis(normal.get());
            if n.z <= 1e-8 || n.truncate().length() <= 1e-8 {
                return None;
            }
            let p = local(rim[0][0]);
            for &edge in rim {
                let SurfaceHint::Plane { normal, .. } = neighbor(edge)? else {
                    return None;
                };
                if axis(normal.get()).distance(n) > 1e-8 || (local(edge[0]) - p).dot(n).abs() > eps
                {
                    return None;
                }
            }
            let gradient = -n.truncate() / n.z;
            return Some(Mouth::Slope {
                gradient,
                height: p.z + gradient.dot(self.centre - p.truncate()),
            });
        }
        let [a, b] = jumps.as_slice() else {
            return None;
        };
        let (down, up) = if local(a[0]).z > local(a[1]).z {
            (*a, *b)
        } else {
            (*b, *a)
        };
        let low = local(down[1]).z;
        if (local(down[0]).z - self.top).abs() > eps
            || (local(up[1]).z - self.top).abs() > eps
            || (local(up[0]).z - low).abs() > eps
            || low >= self.top - eps
            || rim.iter().any(|&[i, j]| {
                let a = local(i).z;
                let b = local(j).z;
                let Some(SurfaceHint::Plane { normal, .. }) = neighbor([i, j]) else {
                    return true;
                };
                (a - b).abs() > eps
                    || (a - low).abs().min((a - self.top).abs()) > eps
                    || axis(normal.get()).distance(Point3::Z) >= 1e-8
            })
        {
            return None;
        }
        let from = local(down[0]).truncate();
        let to = local(up[1]).truncate();
        let edge = match (neighbor(down)?, neighbor(up)?) {
            (SurfaceHint::Plane { normal: a, .. }, SurfaceHint::Plane { normal: b, .. }) => {
                let n = axis(a.get());
                if n.truncate().perp_dot(to - from) <= 0.
                    || n.z.abs() > 1e-8
                    || a.get().distance(b.get()) > 1e-8
                    || n.truncate().dot(to - from).abs() > eps
                {
                    return None;
                }
                Seg2::Line { from, to }
            }
            (
                SurfaceHint::Cylinder {
                    axis_point,
                    axis: dir,
                    radius_mm,
                },
                SurfaceHint::Cylinder {
                    axis_point: q,
                    axis: v,
                    radius_mm: r,
                },
            ) => {
                let centre = |point| {
                    inverse
                        .apply_point(PointIn::new(point))
                        .into_inner()
                        .truncate()
                };
                let center = centre(axis_point);
                if axis(dir.get()).truncate().length() > 1e-8
                    || axis(v.get()).truncate().length() > 1e-8
                    || center.distance(centre(q)) > eps
                    || (radius_mm - r).abs() > eps
                    || [from, to]
                        .iter()
                        .any(|p| (p.distance(center) - r).abs() > eps)
                {
                    return None;
                }
                // Circular boss and circular cutout bend opposite ways.
                // Only the arc lying inside this bore replaces missing wall.
                let mut choices = [true, false]
                    .into_iter()
                    .map(|ccw| Seg2::Arc {
                        from,
                        to,
                        center,
                        ccw,
                    })
                    .filter(|arc| arc.point_at(0.5).distance(self.centre) < self.radius - eps);
                let inside = choices.next()?;
                if choices.next().is_some() {
                    return None;
                }
                inside
            }
            _ => return None,
        };
        Some(Mouth::Step { low, edge })
    }

    pub(super) fn close_exposed_rim(
        &self,
        depth: f64,
        tolerance: f64,
        caps: &mut Vec<[Point2; 3]>,
    ) -> bool {
        let edge = match self.mouth {
            Some(Mouth::Step { low, edge }) if depth >= low => edge,
            Some(Mouth::Slope { gradient, height }) => {
                let normal = -gradient.normalize();
                let offset = (height - depth) / gradient.length();
                if offset >= self.radius {
                    return false;
                }
                if offset <= -self.radius {
                    return true;
                }
                let middle = self.centre + offset * normal;
                let half = (self.radius * self.radius - offset * offset).sqrt() * normal.perp();
                Seg2::Line {
                    from: middle - half,
                    to: middle + half,
                }
            }
            _ => return false,
        };
        let arc = Seg2::Arc {
            from: edge.to(),
            to: edge.from(),
            center: self.centre,
            ccw: true,
        };
        let Ok(poly) =
            Contour2::new(vec![edge, arc], true, tolerance).and_then(|c| c.flatten(tolerance))
        else {
            return false;
        };
        let points = &poly.points()[..poly.points().len() - 1];
        let Ok(indices) = triangulate_polygon(points) else {
            return false;
        };
        caps.extend(indices.iter().map(|tri| tri.map(|i| points[i as usize])));
        true
    }
}
