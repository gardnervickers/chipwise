//! Enclosed recesses in a set of oriented, welded surface triangles.

use std::collections::{BTreeMap, BTreeSet};

use super::{FaceId, TriMesh};
use crate::{Point3, Unit3, Vec3};

/// Simple inner rim, wound for a cap facing out of the solid. The last
/// edge returns to vertex zero. No circularity or tool axis is assumed.
pub struct OpeningRim {
    /// Vertices shared with the surrounding surface, in boundary order.
    pub vertices: Vec<Point3>,
    /// Owner of the selected triangle along each outgoing edge.
    pub owners: Vec<FaceId>,
    /// Area normal of the rim.
    pub normal: Unit3,
    /// True when all supporting triangles lie in the plane of the rim.
    pub planar: bool,
}

#[derive(Clone, Copy)]
struct Side {
    to: u32,
    support: u32,
    opposite: u32,
}

impl TriMesh {
    /// Find closed inner trims in a group of faces. Cancel shared edges
    /// before walking the rims, so a split face and an unsplit face behave
    /// alike. Do not bridge across a missing neighbour, a branching trim,
    /// an exterior cutout or the foot of a raised island.
    pub fn opening_rims(&self, faces: &[FaceId]) -> Vec<OpeningRim> {
        let mut edges = BTreeMap::new();
        for &face in faces {
            for i in self.face_triangle_ranges(face).iter().cloned().flatten() {
                let [a, b, c] = self.triangles()[i as usize];
                // Reverse the surrounding face's winding for the patch.
                for (from, to) in [(b, a), (c, b), (a, c)] {
                    let key = [from.min(to), from.max(to)];
                    if edges.remove(&key).is_none() {
                        edges.insert(key, (from, to, i));
                    }
                }
            }
        }
        let mut next = BTreeMap::new();
        let mut incoming = BTreeSet::new();
        let mut ambiguous = BTreeSet::new();
        for (_, (from, to, support)) in edges {
            let Some(opposite) = self.opposite_vertex(from, to, support) else {
                ambiguous.extend([from, to]);
                continue;
            };
            if next
                .insert(
                    from,
                    Side {
                        to,
                        support,
                        opposite,
                    },
                )
                .is_some()
            {
                ambiguous.insert(from);
            }
            if !incoming.insert(to) {
                ambiguous.insert(to);
            }
        }
        let mut openings = Vec::new();
        while let Some(&start) = next.keys().next() {
            let mut chain = Vec::new();
            let mut current = start;
            while let Some(side) = next.remove(&current) {
                if ambiguous.contains(&current) {
                    break;
                }
                chain.push((current, side));
                current = side.to;
                if current == start {
                    if chain.len() >= 3
                        && let Some(rim) = self.recess(&chain)
                    {
                        openings.push(rim);
                    }
                    break;
                }
            }
        }
        openings
    }

    // The second triangle must actually share the edge with the first.
    // A coincident projection across a slot cannot close a boundary.
    fn opposite_vertex(&self, from: u32, to: u32, support: u32) -> Option<u32> {
        let mut other = None;
        for &id in self.incident_triangles(from)? {
            if id == support {
                continue;
            }
            let t = self.triangles()[id as usize];
            if !t.contains(&to) {
                continue;
            }
            let i = t.iter().position(|&v| v == from)?;
            if other.is_some() || t[(i + 1) % 3] != to {
                return None;
            }
            other = Some(t[(i + 2) % 3]);
        }
        other
    }

    fn recess(&self, chain: &[(u32, Side)]) -> Option<OpeningRim> {
        let point = |i: u32| self.vertices()[i as usize];
        let origin = point(chain[0].0);
        let area = chain
            .iter()
            .map(|&(i, s)| (point(i) - origin).cross(point(s.to) - origin))
            .sum::<Vec3>();
        let normal = Unit3::new(area)?;
        let axis = normal.get();
        let mut planar = true;
        let mut drops = false;
        let mut vertices = Vec::with_capacity(chain.len());
        let mut owners = Vec::with_capacity(chain.len());
        for &(i, s) in chain {
            let p = point(i);
            let n = self.triangle_normal(s.support)?.get();
            // Only inward trims turn around a missing disk on the
            // outward side. A boundary wrapping onto the far side has
            // no single-valued local chart.
            if n.dot(axis) <= 0. {
                return None;
            }
            let wall = point(s.opposite) - p;
            let turn = wall.dot(n);
            let noise = 128. * f64::EPSILON * (p.abs().max_element() + wall.length()).max(1.);
            if turn > noise {
                return None;
            }
            drops |= turn < -noise;
            planar &= (p - origin).dot(axis).abs() <= noise && n.cross(axis).length() < 1e-7;
            vertices.push(p);
            owners.push(self.face_of()[s.support as usize]);
        }
        drops.then_some(OpeningRim {
            vertices,
            owners,
            normal,
            planar,
        })
    }
}

#[cfg(test)]
mod tests;
