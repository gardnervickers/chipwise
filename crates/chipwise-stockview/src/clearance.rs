//! Stock adapter for part-frame clearance scenes.
mod probe_sweep;
mod reads;
mod sweep;

use std::sync::Arc;

pub use probe_sweep::swept_stock_probe;
use reads::{Question, TriangleDigest, inside_digest, nearest_digest, point_bits, points_digest};
pub use reads::{SourceLog, SourceRead};
pub use sweep::{
    LocalClearanceStats, LocalStockClearance, StockAbove, SweptSource, SweptStatus,
    swept_stock_above, swept_stock_clear, swept_stock_status,
};

use crate::{
    Result, StockBlank, StockError, StockModel,
    section::{circle_segments, corners},
    views::geometry,
};
use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactBackend, ContactError, DistanceSource,
    ObstacleKind,
};
use chipwise_geom::{Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, TriMesh, Unit3};

#[derive(Clone)]
pub struct StockDistance<'a> {
    model: OccupancySource<'a>,
    bounds: Option<Aabb3>,
    mesh: Option<Arc<TriMesh>>,
    analytic_blank: Option<StockBlank>,
    log: Option<SourceLog>,
}

#[derive(Clone)]
enum OccupancySource<'a> {
    Borrowed(&'a dyn Occupied),
    Owned(Arc<dyn Occupied>),
}

impl OccupancySource<'_> {
    fn get(&self) -> &dyn Occupied {
        match self {
            Self::Borrowed(model) => *model,
            Self::Owned(model) => model.as_ref(),
        }
    }
}

impl StockDistance<'_> {
    /// Upper projection of an analytic cylinder along an axis through `origin`.
    ///
    /// Uses the closed-form blank, including material between a circular
    /// boundary and its inscribed boundary triangles. Other stock models can
    /// use [DistanceSource::bounds] as their enclosing box.
    pub fn cylinder_support(&self, origin: Point3, direction: Unit3) -> Option<f64> {
        let support = self.analytic_cylinder_support(origin, direction);
        self.record(|| {
            (
                SourceRead::CylinderSupport {
                    origin: point_bits(origin),
                    direction: point_bits(direction.get()),
                    support: support.map(f64::to_bits),
                },
                Question::CylinderSupport(origin, direction),
            )
        });
        support
    }

    fn analytic_cylinder_support(&self, origin: Point3, direction: Unit3) -> Option<f64> {
        let StockBlank::Cylinder { start, end, radius } = self.analytic_blank? else {
            return None;
        };
        let cylinder = end - start;
        let length = cylinder.length();
        let axis = cylinder / length;
        let direction = direction.get();
        let [start, end] = [start - origin, end - origin];
        let axial = start.dot(direction).max(end.dot(direction));
        let radial = radius * axis.cross(direction).length();
        let scale = start.abs().max(end.abs()).max_element() + radius + length;
        let support = axial + radial + 64.0 * f64::EPSILON * scale;
        support.is_finite().then_some(support)
    }
}

// Keep the adapter object safe without exposing the internal model trait.
pub(crate) trait Occupied: Send + Sync {
    fn material(&self, point: Point3) -> bool;
    fn material_batch(&self, points: &[Point3], inside: &mut [bool]);
    fn radius(&self, point: Point3, limit: f64) -> f64;
}

impl<M: StockModel> Occupied for M {
    fn material(&self, point: Point3) -> bool {
        point.is_finite() && self.contains(point)
    }

    fn material_batch(&self, points: &[Point3], inside: &mut [bool]) {
        self.contains_batch(points, inside);
    }

    fn radius(&self, point: Point3, limit: f64) -> f64 {
        self.exterior_radius(point, limit)
    }
}

/// A stock model's material behind a shared handle. See
/// [StockModel::shared].
pub struct SharedStock(Arc<dyn Occupied>);

impl SharedStock {
    pub fn new(model: impl StockModel + 'static) -> Self {
        Self(Arc::new(model))
    }
}

pub(crate) fn source<M: StockModel>(model: &M) -> Result<StockDistance<'_>> {
    source_with(model, OccupancySource::Borrowed(model))
}

pub(crate) fn owned_source(
    model: &impl StockModel,
    shared: SharedStock,
) -> Result<StockDistance<'static>> {
    source_with(model, OccupancySource::Owned(shared.0))
}

fn source_with<'a>(
    model: &impl StockModel,
    occupancy: OccupancySource<'a>,
) -> Result<StockDistance<'a>> {
    let build = || model.mesh().map(|mesh| mesh.map(Arc::new));
    let mesh = match model.cache() {
        Some(cache) => cache.clearance.mesh.get_or_init(build).clone()?,
        None => build()?,
    };
    if mesh.is_none() && !model.is_empty() {
        return Err(StockError::Geometry(
            "Stock has material without a voxel-centre boundary".into(),
        ));
    }
    Ok(StockDistance {
        model: occupancy,
        bounds: mesh
            .as_ref()
            .map(|mesh| model.bounds().union(&mesh.bounds())),
        mesh: mesh.clone(),
        analytic_blank: model.analytic().map(crate::AnalyticStock::blank),
        log: None,
    })
}

impl DistanceSource for StockDistance<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.record(|| {
            (
                SourceRead::Bounds(self.bounds.map(reads::box_bits)),
                Question::Bounds,
            )
        });
        self.bounds
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        let nearest = self.mesh.as_deref().and_then(|mesh| {
            Bvh::new(mesh)
                .closest_point(point, f64::INFINITY)
                .map(|hit| BoundaryPoint {
                    point: hit.point,
                    face_id: None,
                })
        });
        self.record(|| {
            (
                SourceRead::NearestBoundary {
                    point: point_bits(point),
                    nearest: nearest.as_ref().map(|hit| point_bits(hit.point)),
                },
                Question::NearestBoundary(point),
            )
        });
        nearest
    }

    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        let nearest = match self.mesh.as_deref() {
            None => vec![None; points.len()],
            Some(mesh) => {
                let queries: Vec<_> = points.iter().map(|&point| (point, f64::INFINITY)).collect();
                Bvh::new(mesh)
                    .closest_point_batch(&queries)
                    .into_iter()
                    .map(|hit| {
                        hit.map(|hit| BoundaryPoint {
                            point: hit.point,
                            face_id: None,
                        })
                    })
                    .collect()
            }
        };
        self.record(|| {
            (
                SourceRead::NearestBoundaryBatch {
                    points: points_digest(points),
                    nearest: nearest_digest(&nearest),
                },
                Question::NearestBoundaryBatch(points.into()),
            )
        });
        nearest
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> std::result::Result<(), ContactError> {
        if self.log.is_none() {
            return self.visit_candidates(bounds, visit);
        }
        let mut digest = TriangleDigest::default();
        let result = self.visit_candidates(bounds, &mut |triangle| {
            digest.visit(&triangle);
            visit(triangle);
        });
        let triangles = digest.finish(&result);
        self.record(|| {
            (
                SourceRead::BoundaryCandidates {
                    bounds: reads::box_bits(*bounds),
                    triangles,
                },
                Question::BoundaryCandidates(*bounds),
            )
        });
        result
    }

    fn contains(&self, point: Point3) -> bool {
        let inside = self.model.get().material(point);
        self.record(|| {
            (
                SourceRead::Contains {
                    point: point_bits(point),
                    inside,
                },
                Question::Contains(point),
            )
        });
        inside
    }

    fn contains_batch(&self, points: &[Point3]) -> Vec<bool> {
        let mut inside = vec![false; points.len()];
        self.model.get().material_batch(points, &mut inside);
        self.record(|| {
            (
                SourceRead::ContainsBatch {
                    points: points_digest(points),
                    inside: inside_digest(&inside),
                },
                Question::ContainsBatch(points.into()),
            )
        });
        inside
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        let radius = if self.bounds.is_none()
            || !point.is_finite()
            || !distance.is_finite()
            || distance <= 0.0
        {
            0.0
        } else {
            self.model.get().radius(point, distance).min(distance)
        };
        self.record(|| {
            (
                SourceRead::OutsideRadius {
                    point: point_bits(point),
                    distance: distance.to_bits(),
                    radius: radius.to_bits(),
                },
                Question::OutsideRadius(point, distance),
            )
        });
        radius
    }
}

impl StockDistance<'_> {
    fn visit_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> std::result::Result<(), ContactError> {
        let Some(mesh) = self.mesh.as_deref() else {
            return Ok(());
        };
        let boundary = mesh.bounds();
        let mut visit_triangle = |vertices| {
            visit(BoundaryTriangle {
                vertices,
                face_id: None,
            });
        };
        // Facing queries the entire mesh for its projected extent. Visit the
        // same triangles in source order without building a spatial index.
        if bounds.min.is_finite()
            && bounds.max.is_finite()
            && bounds.min.cmple(boundary.min).all()
            && bounds.max.cmpge(boundary.max).all()
        {
            let vertices = mesh.vertices();
            for triangle in mesh.triangles() {
                visit_triangle(triangle.map(|index| vertices[index as usize]));
            }
            return Ok(());
        }
        let mut indices = Vec::new();
        Bvh::new(mesh)
            .triangles_in_aabb(bounds, &mut indices)
            .map_err(|error| ContactError::Clearance {
                location: bounds.center(),
                message: error.to_string(),
            })?;
        for index in indices {
            if let Some(vertices) = mesh.triangle(index) {
                visit_triangle(vertices);
            }
        }
        Ok(())
    }
}

/// Remaining stock prepared for whole-tool and non-cutting-body clearance.
pub struct StockScenes<'a> {
    /// The unchanged occupancy and boundary used by both scenes.
    pub source: StockDistance<'a>,
    /// The whole assembly must stay clear of remaining stock.
    pub solid: ClearanceScene<'a>,
    /// Only non-cutting components must stay clear of remaining stock.
    pub cuttable: ClearanceScene<'a>,
}

impl<'a> StockScenes<'a> {
    pub(crate) fn new(source: StockDistance<'a>, backend: ContactBackend) -> Result<Self> {
        let scene = |kind| {
            let mut scene = ClearanceScene::with_backend(backend);
            scene
                .add_source("remaining stock", kind, source.clone(), 0.0, 0.0)
                .map_err(|error| StockError::Geometry(error.to_string()))?;
            Ok(scene)
        };
        Ok(Self {
            solid: scene(ObstacleKind::Fixture)?,
            cuttable: scene(ObstacleKind::Stock)?,
            source,
        })
    }
}

pub(crate) fn blank_mesh(blank: StockBlank, tolerance: f64) -> Result<TriMesh> {
    match blank {
        StockBlank::Box(bounds) => mesh(
            corners(bounds).to_vec(),
            vec![
                [0, 2, 1],
                [1, 2, 3],
                [4, 5, 6],
                [5, 7, 6],
                [0, 1, 4],
                [1, 5, 4],
                [2, 6, 3],
                [3, 6, 7],
                [0, 4, 2],
                [2, 4, 6],
                [1, 3, 5],
                [3, 7, 5],
            ],
        ),
        StockBlank::Cylinder { start, end, radius } => {
            let axis =
                Unit3::new(end - start).ok_or(StockError::InvalidInput("Invalid cylinder"))?;
            let (u, v) = axis.any_orthonormal_pair();
            let count = circle_segments(radius, tolerance, false)? as u32;
            let mut vertices = vec![start, end];
            for i in 0..count {
                let (sin, cos) =
                    (std::f64::consts::TAU * f64::from(i) / f64::from(count)).sin_cos();
                let radial = radius * (u.get() * cos + v.get() * sin);
                vertices.extend([start + radial, end + radial]);
            }
            let mut faces = Vec::new();
            for i in 0..count {
                let a = 2 + 2 * i;
                let b = 2 + 2 * ((i + 1) % count);
                faces.extend([
                    [0, b, a],
                    [1, a + 1, b + 1],
                    [a, b, a + 1],
                    [b, b + 1, a + 1],
                ]);
            }
            mesh(vertices, faces)
        }
    }
}

pub(crate) fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> Result<TriMesh> {
    let faces = vec![FaceId(0); triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        faces,
        vec![FaceInfo {
            id: FaceId(0),
            hint: chipwise_geom::SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .map_err(geometry)
}
