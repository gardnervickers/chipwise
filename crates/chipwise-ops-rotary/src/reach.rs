//! Where a tool held radial to the rotary axis can reach the part.
//!
//! The reach map drops the whole tool assembly (cutter, shank and holder)
//! straight in toward the axis along fixed lines, one per angle and axial
//! position, and records where it first touches the part and on which
//! face. A drop line keeps the tool still, which is the cheapest motion to
//! locate, so the map takes milliseconds where locating a turning tool
//! takes seconds. It decides what a rotary finish attempts; the pipeline's
//! clearance check still decides what is safe.

use std::collections::BTreeSet;

use chipwise_contact::{ContactFeature, LocateQuery, Locator};
use chipwise_cutter::{BandSurface, SegmentRole};
use chipwise_geom::{FaceId, Point3, TriMesh, Unit3};

/// Cosine of the widest angle between the tool and the surface at an edge
/// or corner contact for that contact to count as on the face.
const FACING_COS: f64 = 0.866;

/// Most drop lines one map may hold.
const MAX_CELLS: usize = 4_000_000;

/// Where a drop line first touched the part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    /// Distance of the tool tip from the axis, in millimetres.
    pub radius: f64,
    /// The face touched, or `None` where the tool met nothing above the
    /// axis.
    pub face: Option<u32>,
    /// Whether the cutter touched the face inside one of its triangles, or
    /// at an edge or corner whose surface faces the tool, not on a sharp
    /// edge it shares with a neighbouring face.
    pub inside: bool,
    /// Whether the touch was by the cutting part of the tool. A touch by the
    /// shank or holder means the cutter cannot get down here.
    pub cutting: bool,
    /// How far the surface at the touch leans around the axis away from
    /// square to the tool, in radians: zero on a round about the axis,
    /// growing toward the edges of a flat.
    pub tilt: f64,
}

/// The reach of one tool about the rotary axis: rows along the axis by
/// columns around it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachMap {
    /// First and last position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Drop lines along the axis, including both ends.
    pub rows: usize,
    /// Drop lines around the axis, evenly spaced over a whole turn from
    /// the seam.
    pub columns: usize,
    /// Row by row, column fastest.
    pub cells: Vec<Reach>,
    pub(crate) flat_contact_faces: BTreeSet<u32>,
}

/// The rotary axis and the direction of arc zero about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// A point on the axis, where axial position zero is.
    pub origin: Point3,
    /// The axis direction. Angles increase turning about it.
    pub direction: Unit3,
    /// The direction from the axis at angle zero, square to the axis.
    pub seam: Unit3,
}

impl Axis {
    /// The direction from the axis at an angle, in radians.
    pub fn radial(&self, angle: f64) -> Unit3 {
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        let side = self.direction.get().cross(self.seam.get());
        Unit3::new(cos * self.seam.get() + sin * side).unwrap_or(self.seam)
    }
}

/// How finely a reach map is laid out and how far out it starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachOptions {
    /// First and last position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Largest distance between neighbouring drop lines, along the axis and
    /// around it at `outside`, in millimetres.
    pub spacing: f64,
    /// A distance from the axis outside the part, where every drop starts.
    pub outside: f64,
    /// Sideways distance of each drop line from the axis, in millimetres,
    /// positive the way angles turn: the contact offset.
    pub offset: f64,
}

struct FaceEdge {
    face: FaceId,
    ends: [Point3; 2],
    normals: [Unit3; 2],
}

impl FaceEdge {
    fn touches_disc(&self, tip: Point3, axis: Unit3, z: f64, inner: f64, outer: f64) -> bool {
        let axis = axis.get();
        if self.normals.iter().any(|n| n.get().dot(axis) < FACING_COS) {
            return false;
        }
        let scale = tip
            .abs()
            .max(self.ends[0].abs())
            .max(self.ends[1].abs())
            .max_element();
        let pad = 64.0 * f64::EPSILON * scale.max(z.abs()).max(outer);
        let [a, b] = self.ends.map(|point| point - tip);
        let [za, zb] = [a.dot(axis), b.dot(axis)];
        if (za - z).abs() > pad || (zb - z).abs() > pad {
            return false;
        }
        let a = a - za * axis;
        let b = b - zb * axis;
        let step = b - a;
        let t = (-a.dot(step) / step.length_squared()).clamp(0.0, 1.0);
        (a + t * step).length() < outer - pad
            && (inner == 0.0 || a.length().max(b.length()) > inner + pad)
    }
}

fn interior_face_edges(mesh: &TriMesh) -> Vec<Vec<FaceEdge>> {
    let mut edges: Vec<Vec<FaceEdge>> = (0..mesh.vertices().len()).map(|_| Vec::new()).collect();
    for edge in mesh.edge_adjacency() {
        let [a, b] = edge.uses.as_slice() else {
            continue;
        };
        let face = mesh.face_of()[a.triangle as usize];
        if a.forward == b.forward || mesh.face_of()[b.triangle as usize] != face {
            continue;
        }
        let (Some(na), Some(nb)) = (
            mesh.triangle_normal(a.triangle),
            mesh.triangle_normal(b.triangle),
        ) else {
            continue;
        };
        let ends = edge.vertices.map(|v| mesh.vertices()[v as usize]);
        for vertex in edge.vertices {
            edges[vertex as usize].push(FaceEdge {
                face,
                ends,
                normals: [na, nb],
            });
        }
    }
    edges
}

impl ReachMap {
    /// Drop the located tool in toward the axis over a whole turn.
    pub fn build(
        locator: &Locator<'_>,
        mesh: &TriMesh,
        axis: &Axis,
        options: &ReachOptions,
    ) -> Result<Self, String> {
        let ReachOptions {
            axial: [first, last],
            spacing,
            outside,
            offset,
        } = *options;
        if !(first.is_finite() && last.is_finite() && first <= last) {
            return Err("Give the axial range as two increasing positions.".into());
        }
        if !(spacing.is_finite() && spacing > 0.0 && outside.is_finite() && outside > 0.0) {
            return Err("The reach spacing and outside radius must be positive.".into());
        }
        let rows = ((last - first) / spacing).ceil().max(1.0) as usize + 1;
        let columns = (std::f64::consts::TAU * outside / spacing).ceil().max(8.0) as usize;
        if rows.saturating_mul(columns) > MAX_CELLS {
            return Err("The reach map would be too fine for the part.".into());
        }
        let along = |row: usize| first + (last - first) * row as f64 / (rows - 1).max(1) as f64;
        let queries: Vec<LocateQuery> = (0..rows)
            .flat_map(|row| {
                let guide = axis.origin + axis.direction.get() * along(row);
                (0..columns).map(move |column| {
                    let angle = std::f64::consts::TAU * column as f64 / columns as f64;
                    let radial = axis.radial(angle);
                    let side = axis.direction.get().cross(radial.get());
                    LocateQuery::axial(guide + side * offset, radial, 0.0, outside)
                })
            })
            .collect();
        let faces = mesh.face_of();
        let discs: Vec<_> = locator
            .offset_profile()
            .bands()
            .into_iter()
            .filter_map(|band| match band.surface {
                BandSurface::Disc {
                    z,
                    r_inner,
                    r_outer,
                } if band.role == SegmentRole::Cutting => Some((z, r_inner, r_outer)),
                _ => None,
            })
            .collect();
        let face_edges = (!discs.is_empty()).then(|| interior_face_edges(mesh));
        let mut flat_contact_faces = BTreeSet::new();
        let cells = locator
            .locate_batch(&queries)
            .into_iter()
            .zip(&queries)
            .map(|(contact, query)| {
                let contact = contact.map_err(|error| error.to_string())?;
                // A flat bottom meets a facet of a round at a corner of it;
                // a corner whose surface faces the tool is on the face, one
                // on a sharp edge such as a slot's rim is not.
                let facing = contact
                    .cc_normal
                    .is_some_and(|normal| normal.get().dot(query.axis.get()) >= FACING_COS);
                // A flat cutting face can touch an entire edge at first contact.
                // Record that evidence independently of which triangle owns
                // the representative vertex witness.
                let cutting = contact.role == SegmentRole::Cutting;
                if cutting
                    && let (Some(edges), ContactFeature::Vertex(vertex)) =
                        (&face_edges, contact.feature)
                    && let Some(edges) = edges.get(vertex as usize)
                {
                    for edge in edges {
                        if discs.iter().any(|&(z, inner, outer)| {
                            edge.touches_disc(contact.tip, query.axis, z, inner, outer)
                        }) {
                            flat_contact_faces.insert(edge.face.0);
                        }
                    }
                }
                Ok(Reach {
                    radius: contact.t,
                    face: contact
                        .triangle
                        .and_then(|triangle| faces.get(triangle as usize))
                        .map(|face| face.0),
                    inside: contact.feature == ContactFeature::Facet || facing,
                    cutting,
                    // Only a touch inside a facet says how the surface leans;
                    // an edge's normal is an average across a corner.
                    tilt: contact
                        .cc_normal
                        .filter(|_| contact.touched && contact.feature == ContactFeature::Facet)
                        .map_or(0.0, |normal| {
                            let around = axis.direction.get().cross(query.axis.get());
                            chipwise_trig::atan2(
                                normal.get().dot(around).abs(),
                                normal.get().dot(query.axis.get()).abs(),
                            )
                        }),
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            axial: [first, last],
            rows,
            columns,
            cells,
            flat_contact_faces,
        })
    }

    /// The cell at a row and column.
    pub fn at(&self, row: usize, column: usize) -> Reach {
        self.cells[row * self.columns + column % self.columns]
    }

    /// Faces reached by a cutting witness, by increasing ID. This
    /// includes co-contact along an interior edge of a tessellated face.
    pub fn reached_faces(&self) -> Vec<u32> {
        let mut faces: Vec<u32> = self
            .cells
            .iter()
            .filter(|cell| cell.inside && cell.cutting)
            .filter_map(|cell| cell.face)
            .chain(self.flat_contact_faces.iter().copied())
            .collect();
        faces.sort_unstable();
        faces.dedup();
        faces
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{
        Bvh, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, Vec3, tolerance::ToleranceBudget,
    };

    use super::*;

    #[test]
    fn flat_contact_requires_overlap_on_an_interior_face_edge() {
        let mesh = |second| {
            TriMesh::new(
                vec![Point3::ZERO, Point3::X, Point3::ONE.with_z(0.0), Point3::Y],
                vec![[0, 1, 2], [0, 2, 3]],
                vec![FaceId(0), second],
                [FaceId(0), FaceId(1)]
                    .map(|id| FaceInfo {
                        id,
                        hint: SurfaceHint::Freeform,
                    })
                    .to_vec(),
                MeshBuildOptions::default(),
            )
            .unwrap()
        };
        let joined = interior_face_edges(&mesh(FaceId(0)));
        let edge = &joined[0][0];
        let tip = Point3::new(0.5, 0.5, 0.0);
        // Both vertices are beyond the disc, but the diagonal crosses it.
        assert!(edge.touches_disc(tip, Unit3::Z, 0.0, 0.0, 0.2));
        assert!(!edge.touches_disc(tip + 0.001 * Point3::Z, Unit3::Z, 0.0, 0.0, 0.2));
        assert!(!edge.touches_disc(Point3::new(-0.25, 0.0, 0.0), Unit3::Z, 0.0, 0.0, 0.25));
        assert!(interior_face_edges(&mesh(FaceId(1)))[0].is_empty());
    }

    /// A round 6 in radius along X from -5 to 5, its side face 0 and its
    /// ends face 1, with a flat 1 deep on its +Z side as face 2.
    fn round_with_flat() -> TriMesh {
        let n = 96;
        let flat = 5.0;
        let mut vertices = Vec::new();
        for x in [-5.0, 5.0] {
            for i in 0..n {
                let angle = TAU * f64::from(i) / f64::from(n);
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                // Clip the round to the flat at z = 5.
                let (y, z) = (6.0 * cos, (6.0 * sin).min(flat));
                vertices.push(Vec3::new(x, y, z));
            }
        }
        let mut triangles = Vec::new();
        let mut face_of = Vec::new();
        for i in 0..n {
            let j = (i + 1) % n;
            let on_flat = vertices[i as usize].z >= flat && vertices[j as usize].z >= flat;
            triangles.extend([[i, j, n + j], [i, n + j, n + i]]);
            face_of.extend([FaceId(if on_flat { 2 } else { 0 }); 2]);
        }
        for i in 1..n - 1 {
            triangles.extend([[0, i + 1, i], [n, n + i, n + i + 1]]);
            face_of.extend([FaceId(1); 2]);
        }
        let faces = (0..3)
            .map(|id| FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Freeform,
            })
            .collect();
        TriMesh::new(
            vertices,
            triangles,
            face_of,
            faces,
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn the_map_finds_the_round_and_the_flat_from_around_the_axis() {
        let mesh = round_with_flat();
        let bvh = Bvh::new(&mesh);
        let cutter = Cutter::new(CutterShape::Ball { diameter: 3.0 }, 8.0).unwrap();
        let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
        let axis = Axis {
            origin: Point3::ZERO,
            direction: Unit3::X,
            seam: Unit3::Y,
        };
        // Angles turn from the seam toward +Z.
        assert!((axis.radial(TAU / 4.0).get() - Vec3::Z).length() < 1e-12);
        let map = ReachMap::build(
            &locator,
            &mesh,
            &axis,
            &ReachOptions {
                axial: [-3.0, 3.0],
                spacing: 0.5,
                outside: 8.0,
                offset: 0.0,
            },
        )
        .unwrap();
        assert_eq!(map.rows, 13);
        assert_eq!(map.columns, (TAU * 8.0 / 0.5).ceil() as usize);
        // The round is 6 from the axis; the middle of the flat is 5.
        let quarter = map.columns / 4;
        let ([round, flat], row) = ([map.at(6, 0), map.at(6, quarter)], 6);
        assert!((round.radius - 6.0).abs() < 0.01, "{round:?}");
        assert_eq!((round.face, round.cutting), (Some(0), true));
        assert!((flat.radius - 5.0).abs() < 0.01, "{flat:?}");
        assert_eq!(flat.face, Some(2));
        assert!(map.at(row, quarter).inside);
        // The ends across the axis are never touched from around it.
        assert_eq!(map.reached_faces(), [0, 2]);
    }
}
