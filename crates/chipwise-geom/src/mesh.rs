//! Indexed triangle meshes, analytic face metadata, and topology.

pub mod io;
pub mod opening;
pub mod sample;
pub mod subdivide;

use crate::{Aabb3, Frame, GeomError, Point3, PointIn, Rigid, Unit3, UnitIn, Vec3};
use robust::{Coord, orient2d};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};

/// Stable identifier of a source face. Serializes as a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FaceId(pub u32);

/// Source surface metadata in the coordinate system of the mesh.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceHint {
    /// Plane satisfying `normal · p = offset_mm`.
    Plane {
        /// Unit plane normal.
        normal: Unit3,
        /// Signed offset from the origin in millimetres.
        offset_mm: f64,
    },
    /// Infinite circular cylinder.
    Cylinder {
        /// A point on the cylinder axis.
        axis_point: Point3,
        /// Cylinder axis direction.
        axis: Unit3,
        /// Cylinder radius in millimetres.
        radius_mm: f64,
    },
    /// Circular cone extending from the apex along the axis.
    Cone {
        /// Cone apex.
        apex: Point3,
        /// Axis pointing into the cone.
        axis: Unit3,
        /// Angle from the axis to the surface, in radians.
        half_angle: f64,
    },
    /// Sphere.
    Sphere {
        /// Sphere center.
        center: Point3,
        /// Sphere radius in millimetres.
        radius_mm: f64,
    },
    /// Ring, horn, or spindle torus.
    Torus {
        /// Torus center.
        center: Point3,
        /// Torus axis.
        axis: Unit3,
        /// Radius of the tube centerline in millimetres.
        major_mm: f64,
        /// Radius of the tube in millimetres.
        minor_mm: f64,
    },
    /// Surface without analytic metadata.
    Freeform,
}

impl SurfaceHint {
    pub(super) fn validate(&self) -> Result<(), GeomError> {
        fn finite(point: Point3) -> Result<(), GeomError> {
            if point.is_finite() {
                Ok(())
            } else {
                Err(GeomError::NonFinite {
                    what: "surface hint point",
                })
            }
        }
        let positive = |what, value| checked_range(what, value, f64::from_bits(1), f64::MAX);
        match *self {
            Self::Plane { offset_mm, .. } => {
                checked_range("plane offset", offset_mm, -f64::MAX, f64::MAX)
            }
            Self::Cylinder {
                axis_point,
                radius_mm,
                ..
            } => {
                finite(axis_point)?;
                positive("cylinder radius", radius_mm)
            }
            Self::Cone {
                apex, half_angle, ..
            } => {
                finite(apex)?;
                checked_range(
                    "cone half angle",
                    half_angle,
                    f64::from_bits(1),
                    std::f64::consts::FRAC_PI_2.next_down(),
                )
            }
            Self::Sphere { center, radius_mm } => {
                finite(center)?;
                positive("sphere radius", radius_mm)
            }
            Self::Torus {
                center,
                major_mm,
                minor_mm,
                ..
            } => {
                finite(center)?;
                positive("torus major radius", major_mm)?;
                positive("torus minor radius", minor_mm)
            }
            Self::Freeform => Ok(()),
        }
    }

    fn transformed<F: Frame>(self, transform: &Rigid<F, F>) -> Self {
        let point = |p| transform.apply_point(PointIn::new(p)).into_inner();
        let direction = |u| transform.apply_unit(UnitIn::new(u)).into_inner();
        match self {
            Self::Plane { normal, offset_mm } => {
                let normal = direction(normal);
                let offset_mm = offset_mm + normal.get().dot(point(Point3::ZERO));
                Self::Plane { normal, offset_mm }
            }
            Self::Cylinder {
                axis_point,
                axis,
                radius_mm,
            } => Self::Cylinder {
                axis_point: point(axis_point),
                axis: direction(axis),
                radius_mm,
            },
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => Self::Cone {
                apex: point(apex),
                axis: direction(axis),
                half_angle,
            },
            Self::Sphere { center, radius_mm } => Self::Sphere {
                center: point(center),
                radius_mm,
            },
            Self::Torus {
                center,
                axis,
                major_mm,
                minor_mm,
            } => Self::Torus {
                center: point(center),
                axis: direction(axis),
                major_mm,
                minor_mm,
            },
            Self::Freeform => Self::Freeform,
        }
    }
}

/// Metadata shared by all triangles from a source face.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FaceInfo {
    /// Source face identifier.
    pub id: FaceId,
    /// Analytic metadata, when available.
    pub hint: SurfaceHint,
}

/// Optional cleanup applied before the mesh is indexed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MeshBuildOptions {
    /// Remove zero-area triangles after welding while retaining face metadata.
    pub drop_degenerate: bool,
    /// Weld to the earliest retained vertex within this Euclidean distance.
    ///
    /// `None` preserves vertex indices. `Some(0.0)` welds exact duplicates.
    /// Welding visits vertices in input order and does not merge transitively.
    pub weld_tolerance_mm: Option<f64>,
}

/// Incidence of a triangle on an undirected indexed edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeUse {
    /// Triangle index.
    pub triangle: u32,
    /// Winding follows the edge from its smaller to its larger vertex index.
    pub forward: bool,
}

/// All incident triangle sides on an edge of the mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeAdjacency {
    /// Edge vertices in ascending index order.
    pub vertices: [u32; 2],
    /// Triangle sides in ascending triangle index order.
    pub uses: Vec<EdgeUse>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TriangleGeometry {
    area: f64,
    normal: Option<Unit3>,
}

/// Validated indexed triangle mesh in millimetres.
///
/// Triangle and face metadata order are preserved. Serialization stores only
/// vertices, triangle indices, face assignments and metadata. Deserialization
/// validates them and rebuilds derived data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MeshData")]
pub struct TriMesh {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    face_of: Vec<FaceId>,
    faces: Vec<FaceInfo>,
    #[serde(skip)]
    bounds: Aabb3,
    #[serde(skip)]
    geometry: Vec<TriangleGeometry>,
    #[serde(skip)]
    face_ranges: BTreeMap<FaceId, Vec<Range<u32>>>,
    #[serde(skip)]
    vertex_use_offsets: Vec<usize>,
    #[serde(skip)]
    vertex_uses: Vec<u32>,
    #[serde(skip)]
    pub(crate) bvh_cache: crate::bvh::BvhCache,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MeshData {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    face_of: Vec<FaceId>,
    faces: Vec<FaceInfo>,
}

impl TryFrom<MeshData> for TriMesh {
    type Error = GeomError;

    fn try_from(data: MeshData) -> Result<Self, Self::Error> {
        Self::new(
            data.vertices,
            data.triangles,
            data.face_of,
            data.faces,
            MeshBuildOptions::default(),
        )
    }
}

impl TriMesh {
    /// Current vector capacity in bytes, including any published spatial
    /// index. Counts shared buffers in full. Excludes map nodes, allocator
    /// overhead and temporary work. Never builds an index or waits for one.
    pub fn buffer_bytes(&self) -> usize {
        self.vertices.capacity() * size_of::<Point3>()
            + self.triangles.capacity() * size_of::<[u32; 3]>()
            + self.face_of.capacity() * size_of::<FaceId>()
            + self.faces.capacity() * size_of::<FaceInfo>()
            + self.geometry.capacity() * size_of::<TriangleGeometry>()
            + self
                .face_ranges
                .values()
                .map(|v| v.capacity() * size_of::<Range<u32>>())
                .sum::<usize>()
            + self.vertex_use_offsets.capacity() * size_of::<usize>()
            + self.vertex_uses.capacity() * size_of::<u32>()
            + self.bvh_cache.buffer_bytes()
    }

    /// Builds a mesh, validating index ranges, face references and geometry.
    ///
    /// Faces may have no triangles. Triangle indices retain their original
    /// order, with removed triangles omitted if cleanup was requested.
    pub fn new(
        mut vertices: Vec<Point3>,
        mut triangles: Vec<[u32; 3]>,
        mut face_of: Vec<FaceId>,
        faces: Vec<FaceInfo>,
        options: MeshBuildOptions,
    ) -> Result<Self, GeomError> {
        for (what, value) in [
            ("mesh vertex count", vertices.len()),
            ("mesh triangle count", triangles.len()),
        ] {
            checked_range(what, value as f64, 0.0, u32::MAX as f64)?;
        }
        checked_range(
            "mesh face assignment count",
            face_of.len() as f64,
            triangles.len() as f64,
            triangles.len() as f64,
        )?;
        if vertices.iter().any(|p| !p.is_finite()) {
            return Err(GeomError::NonFinite {
                what: "mesh vertex",
            });
        }
        if let Some(index) = triangles
            .iter()
            .flatten()
            .find(|&&i| i as usize >= vertices.len())
        {
            return Err(GeomError::OutOfRange {
                what: "mesh vertex index",
                value: *index as f64,
                min: 0.0,
                max: vertices.len() as f64 - 1.0,
            });
        }
        let mut face_ranges = BTreeMap::new();
        for face in &faces {
            face.hint.validate()?;
            if face_ranges.insert(face.id, Vec::new()).is_some() {
                return Err(GeomError::Degenerate {
                    what: "duplicate mesh face identifier",
                    value_mm: face.id.0 as f64,
                });
            }
        }
        if face_of.iter().any(|id| !face_ranges.contains_key(id)) {
            return Err(GeomError::Degenerate {
                what: "unknown mesh face identifier",
                value_mm: 0.0,
            });
        }
        if let Some(tol) = options.weld_tolerance_mm {
            checked_range("mesh weld tolerance", tol, 0.0, f64::MAX)?;
            let (welded, remap) = weld(vertices, tol);
            vertices = welded;
            for index in triangles.iter_mut().flatten() {
                *index = remap[*index as usize];
            }
        }
        let bounds = Aabb3::from_points(&vertices);
        if !bounds.extent().is_finite() {
            return Err(GeomError::NonFinite {
                what: "mesh bounds extent",
            });
        }

        let mut geometry = Vec::with_capacity(triangles.len());
        let mut kept = 0;
        for i in 0..triangles.len() {
            let triangle = triangles[i];
            let [a, b, c] = triangle.map(|index| vertices[index as usize]);
            let (cross, scale) = oriented_area_vector([a, b, c]);
            let area = (norm(cross) * 0.5 * scale) * scale;
            if !area.is_finite() {
                return Err(GeomError::NonFinite {
                    what: "mesh triangle area",
                });
            }
            let normal = normalized(cross);
            if options.drop_degenerate && normal.is_none() {
                continue;
            }
            triangles[kept] = triangle;
            face_of[kept] = face_of[i];
            geometry.push(TriangleGeometry { area, normal });
            kept += 1;
        }
        triangles.truncate(kept);
        face_of.truncate(kept);

        let mut runs = face_of.iter().enumerate().peekable();
        while let Some((index, id)) = runs.next() {
            let mut end = index + 1;
            while runs.next_if(|(_, next)| *next == id).is_some() {
                end += 1;
            }
            face_ranges
                .entry(*id)
                .or_default()
                .push(index as u32..end as u32);
        }

        let (vertex_use_offsets, vertex_uses) = vertex_incidence(vertices.len(), &triangles);
        Ok(Self {
            vertices,
            triangles,
            face_of,
            faces,
            bounds,
            geometry,
            face_ranges,
            vertex_use_offsets,
            vertex_uses,
            bvh_cache: Default::default(),
        })
    }

    /// Vertex positions in index order.
    pub fn vertices(&self) -> &[Point3] {
        &self.vertices
    }

    /// Indexed triangles in winding order.
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Source face identifier for each triangle.
    pub fn face_of(&self) -> &[FaceId] {
        &self.face_of
    }

    /// Face metadata in input order, including unused faces.
    pub fn faces(&self) -> &[FaceInfo] {
        &self.faces
    }

    /// Triangle positions in winding order, or `None` for an invalid index.
    pub fn triangle(&self, index: u32) -> Option<[Point3; 3]> {
        Some(
            self.triangles
                .get(index as usize)?
                .map(|vertex| self.vertices[vertex as usize]),
        )
    }

    /// Unit normal from triangle winding. Degenerate triangles have no normal.
    pub fn triangle_normal(&self, index: u32) -> Option<Unit3> {
        self.geometry.get(index as usize)?.normal
    }

    /// Triangle area in square millimetres, or `None` for an invalid index.
    pub fn triangle_area(&self, index: u32) -> Option<f64> {
        Some(self.geometry.get(index as usize)?.area)
    }

    /// Tight bounds of all stored vertices, including unreferenced vertices.
    pub fn bounds(&self) -> Aabb3 {
        self.bounds
    }

    /// Contiguous triangle index runs for a source face, in ascending order.
    pub fn face_triangle_ranges(&self, face: FaceId) -> &[Range<u32>] {
        self.face_ranges.get(&face).map_or(&[], Vec::as_slice)
    }

    /// Copies the mesh through a rigid transform, including analytic hints.
    pub fn transformed<F: Frame>(&self, transform: &Rigid<F, F>) -> Result<Self, GeomError> {
        Self::new(
            self.vertices
                .iter()
                .map(|&p| transform.apply_point(PointIn::new(p)).into_inner())
                .collect(),
            self.triangles.clone(),
            self.face_of.clone(),
            self.faces
                .iter()
                .map(|face| FaceInfo {
                    id: face.id,
                    hint: face.hint.transformed(transform),
                })
                .collect(),
            MeshBuildOptions::default(),
        )
    }

    /// Builds edge adjacency in ascending edge and triangle index order.
    pub fn edge_adjacency(&self) -> Vec<EdgeAdjacency> {
        self.collect_edges(0..self.triangles.len(), None)
    }

    /// The subset of [Self::edge_adjacency] touching one vertex. Visits only
    /// its incident triangles. An unknown or unused vertex has no edges.
    pub fn incident_edges(&self, vertex: u32) -> Vec<EdgeAdjacency> {
        let uses = self.incident_triangles(vertex).unwrap_or_default();
        // A retained degenerate triangle can mention a vertex more than once.
        let triangles = uses.chunk_by(|a, b| a == b).map(|run| run[0] as usize);
        self.collect_edges(triangles, Some(vertex))
    }

    fn collect_edges(
        &self,
        triangles: impl Iterator<Item = usize>,
        incident: Option<u32>,
    ) -> Vec<EdgeAdjacency> {
        let mut edges: BTreeMap<[u32; 2], Vec<EdgeUse>> = BTreeMap::new();
        for triangle in triangles {
            let [a, b, c] = self.triangles[triangle];
            for (from, to) in [(a, b), (b, c), (c, a)] {
                if incident.is_some_and(|vertex| from != vertex && to != vertex) {
                    continue;
                }
                let vertices = [from.min(to), from.max(to)];
                edges.entry(vertices).or_default().push(EdgeUse {
                    triangle: triangle as u32,
                    forward: from < to,
                });
            }
        }
        edges
            .into_iter()
            .map(|(vertices, uses)| EdgeAdjacency { vertices, uses })
            .collect()
    }

    /// Returns indexed edges used by exactly one triangle side, sorted.
    pub fn boundary_edges(&self) -> Vec<[u32; 2]> {
        self.edge_adjacency()
            .into_iter()
            .filter(|edge| edge.uses.len() == 1)
            .map(|edge| edge.vertices)
            .collect()
    }

    /// Tests for a nonempty coherently oriented closed mesh.
    ///
    /// Each edge must have two different incident triangles with opposite
    /// winding. This is a topological test and does not test self-intersection.
    pub fn is_closed(&self) -> bool {
        !self.triangles.is_empty()
            && self.geometry.iter().all(|triangle| triangle.normal.is_some())
            && self.edge_adjacency().iter().all(|edge| {
                matches!(edge.uses.as_slice(), [a, b] if a.triangle != b.triangle && a.forward != b.forward)
            })
    }

    /// Returns the angle-weighted pseudonormal at an indexed vertex.
    ///
    /// Returns `None` for an invalid or unused vertex, or if incident normals
    /// do not determine a direction. Winding sets the direction of the result.
    pub fn vertex_pseudo_normal(&self, vertex: u32) -> Option<Unit3> {
        let center = *self.vertices.get(vertex as usize)?;
        let mut weighted = Vec3::ZERO;
        for &i in self.incident_triangles(vertex)? {
            if let Some(normal) = self.triangle_normal(i) {
                let vertices = self.triangles[i as usize];
                let local = vertices.iter().position(|&v| v == vertex)?;
                let a = normalized(self.vertices[vertices[(local + 1) % 3] as usize] - center)?;
                let b = normalized(self.vertices[vertices[(local + 2) % 3] as usize] - center)?;
                weighted += normal.get() * a.angle_to(&b);
            }
        }
        normalized(weighted)
    }

    /// Returns the normalized sum of the incident unit normals on an edge.
    ///
    /// Degenerate triangles do not contribute. Invalid edges and cancelling
    /// sums have no direction.
    pub fn edge_pseudo_normal(&self, [a, b]: [u32; 2]) -> Option<Unit3> {
        if a == b {
            return None;
        }
        let mut sum = Vec3::ZERO;
        for &i in self.incident_triangles(a)? {
            if self.triangles[i as usize].contains(&b)
                && let Some(normal) = self.triangle_normal(i)
            {
                sum += normal.get();
            }
        }
        normalized(sum)
    }

    pub(crate) fn incident_triangles(&self, vertex: u32) -> Option<&[u32]> {
        let offsets = self.vertex_use_offsets.get(vertex as usize..)?.get(..2)?;
        Some(&self.vertex_uses[offsets[0]..offsets[1]])
    }
}

fn oriented_area_vector(mut points: [Point3; 3]) -> (Vec3, f64) {
    let [a, b, c] = points;
    let span = (b - a).abs().max((c - a).abs()).max_element();
    if span == 0.0 {
        return (Vec3::ZERO, 1.0);
    }
    let scale = if (1e-145..=1e145).contains(&span) {
        1.0
    } else {
        // Power-of-two scaling keeps the products in range without rounding
        // ordinary significands. Translate first to remove any large origin.
        let exponent = (span.log2().floor() as i32).clamp(-1022, 1023);
        let scale = 2.0_f64.powi(exponent);
        points = points.map(|p| (p - a) / scale);
        scale
    };
    let component = |x, y| {
        let [a, b, c] = points.map(|p| Coord { x: p[x], y: p[y] });
        orient2d(a, b, c)
    };
    (
        Vec3::new(component(1, 2), component(2, 0), component(0, 1)),
        scale,
    )
}

fn vertex_incidence(count: usize, triangles: &[[u32; 3]]) -> (Vec<usize>, Vec<u32>) {
    let mut offsets = vec![0; count + 1];
    for &vertex in triangles.iter().flatten() {
        offsets[vertex as usize + 1] += 1;
    }
    for i in 1..offsets.len() {
        offsets[i] += offsets[i - 1];
    }
    let mut next = offsets[..count].to_vec();
    let mut uses = vec![0; offsets[count]];
    for (i, triangle) in triangles.iter().enumerate() {
        for &vertex in triangle {
            let start = &mut next[vertex as usize];
            uses[*start] = i as u32;
            *start += 1;
        }
    }
    (offsets, uses)
}

fn weld(vertices: Vec<Point3>, tol: f64) -> (Vec<Point3>, Vec<u32>) {
    let mut kept = Vec::new();
    let mut remap = Vec::with_capacity(vertices.len());
    if tol == 0.0 {
        let mut exact = BTreeMap::new();
        for vertex in vertices {
            let key = vertex
                .to_array()
                .map(|x| if x == 0.0 { 0 } else { x.to_bits() });
            remap.push(*exact.entry(key).or_insert_with(|| {
                let index = kept.len() as u32;
                kept.push(vertex);
                index
            }));
        }
        return (kept, remap);
    }

    let mut grid: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
    // The cell width leaves headroom for rounding near cell boundaries. The
    // saturating conversion coalesces faraway cells without excluding matches.
    for vertex in vertices {
        let cell = vertex.to_array().map(|x| (x / (2.0 * tol)).floor() as i64);
        let mut earliest = None;
        for x in cell[0].saturating_sub(1)..=cell[0].saturating_add(1) {
            for y in cell[1].saturating_sub(1)..=cell[1].saturating_add(1) {
                for z in cell[2].saturating_sub(1)..=cell[2].saturating_add(1) {
                    if let Some(indices) = grid.get(&[x, y, z]) {
                        for &i in indices {
                            if earliest.is_none_or(|prior| i < prior)
                                && norm(vertex - kept[i as usize]) <= tol
                            {
                                earliest = Some(i);
                                break;
                            }
                        }
                    }
                }
            }
        }
        let index = earliest.unwrap_or_else(|| {
            let index = kept.len() as u32;
            kept.push(vertex);
            grid.entry(cell).or_default().push(index);
            index
        });
        remap.push(index);
    }
    (kept, remap)
}

pub(crate) fn checked_range(
    what: &'static str,
    value: f64,
    min: f64,
    max: f64,
) -> Result<(), GeomError> {
    if !value.is_finite() {
        Err(GeomError::NonFinite { what })
    } else if value < min || value > max {
        Err(GeomError::OutOfRange {
            what,
            value,
            min,
            max,
        })
    } else {
        Ok(())
    }
}

pub(crate) fn normalized(vector: Vec3) -> Option<Unit3> {
    let scale = vector.abs().max_element();
    (scale > 0.0 && scale.is_finite())
        .then(|| Unit3::new(vector / scale))
        .flatten()
}

pub(crate) fn norm(vector: Vec3) -> f64 {
    let scale = vector.abs().max_element();
    if scale > 0.0 && scale.is_finite() {
        (vector / scale).length() * scale
    } else {
        scale
    }
}
