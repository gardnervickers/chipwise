//! Stock adapter for part-frame clearance scenes.
mod probe_sweep;
mod reads;
mod sweep;

use std::sync::Arc;

pub use probe_sweep::swept_stock_probe;
pub use reads::{FrozenSourceLog, SourceLog, SourceRead};
use reads::{Question, TriangleDigest, inside_digest, nearest_digest, point_bits, points_digest};
pub use sweep::{
    LocalClearanceStats, LocalStockClearance, StockAbove, SweptSource, SweptStatus,
    swept_stock_above, swept_stock_clear, swept_stock_status,
};

use crate::{
    Result, StockBlank, StockError, StockModel, StockReadTiles,
    section::{circle_segments, corners},
    views::geometry,
};
use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactBackend, ContactError, DistanceSource,
    ObstacleKind,
};
use chipwise_geom::{Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, TriMesh, Unit3};

/// A stock snapshot as a [DistanceSource]: occupancy from the model, and
/// distances from its boundary mesh, which is built the first time a
/// question needs it and shared by every source of the same snapshot.
#[derive(Clone)]
pub struct StockDistance<'a> {
    model: OccupancySource<'a>,
    boundary: Boundary,
    analytic_blank: Option<StockBlank>,
    /// See [Self::round_enclosure].
    round: Option<(Point3, Point3, f64)>,
    log: Option<SourceLog>,
}

/// The boundary mesh of one snapshot, built on first need.
#[derive(Clone)]
struct Boundary {
    /// Where the mesh is kept: the snapshot's cache, or this source's own.
    cell: Arc<crate::ClearanceCache>,
    /// The model's box, holding all its material.
    model_bounds: Aabb3,
    /// The model holds no material, so there is no boundary.
    empty: bool,
    /// The mesh is known, without building it, to stay inside the model's
    /// box, which is then the source's box.
    within: bool,
}

/// What a question that needs the boundary finds.
enum Mesh<'m> {
    Built(&'m TriMesh),
    Empty,
    /// The boundary could not be built. Every answer that needs it is the
    /// most conservative one: no clearance anywhere.
    Failed(StockError),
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
        self.record(
            || {
                (
                    SourceRead::CylinderSupport {
                        origin: point_bits(origin),
                        direction: point_bits(direction.get()),
                        support: support.map(f64::to_bits),
                    },
                    Question::CylinderSupport(origin, direction),
                )
            },
            // The blank's, which the footprint compares.
            |_| true,
        );
        support
    }

    /// For stock cut from a round blank, the ends of the blank's axis and a
    /// radius: all the stock's material, and its boundary, lie within that
    /// radius of the segment between the ends. Often far tighter than the
    /// corners of [DistanceSource::bounds].
    pub fn round_enclosure(&self) -> Option<(Point3, Point3, f64)> {
        self.record(
            || {
                (
                    SourceRead::RoundEnclosure(self.round.map(reads::round_bits)),
                    Question::RoundEnclosure,
                )
            },
            // The blank's, widened by the sampling error of the grid; the
            // footprint compares both.
            |_| true,
        );
        self.round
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
    fn boundary(&self) -> Result<Option<TriMesh>>;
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

    fn boundary(&self) -> Result<Option<TriMesh>> {
        self.mesh()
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

/// [crate::StockView::material_extent] from the vertices of the built
/// boundary.
pub(crate) fn boundary_extent(
    source: &StockDistance<'_>,
    direction: Unit3,
) -> Result<Option<[f64; 2]>> {
    let Some(bounds) = source.bounds() else {
        return Ok(None);
    };
    let mut extent: Option<[f64; 2]> = None;
    source
        .boundary_candidates(&bounds, &mut |triangle| {
            for vertex in triangle.vertices {
                let at = direction.get().dot(vertex);
                extent = Some(extent.map_or([at, at], |[low, high]| [low.min(at), high.max(at)]));
            }
        })
        .map_err(|err| StockError::Geometry(err.to_string()))?;
    Ok(extent)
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
    let empty = model.is_empty();
    Ok(StockDistance {
        model: occupancy,
        boundary: Boundary {
            cell: model
                .cache()
                .map_or_else(Default::default, |cache| cache.clearance.clone()),
            model_bounds: model.bounds(),
            empty,
            within: !empty
                && model.cache().map_or_else(
                    || model.mesh_within_bounds(),
                    |cache| {
                        *cache
                            .mesh_within_bounds
                            .get_or_init(|| model.mesh_within_bounds())
                    },
                ),
        },
        analytic_blank: model.analytic().map(crate::AnalyticStock::blank),
        round: round_enclosure(model),
        log: None,
    })
}

/// The exact blank's cylinder, or a sampled model's with room for what its
/// rays represent beyond the blank: up to the sampling error along the axis
/// and across it.
fn round_enclosure(model: &impl StockModel) -> Option<(Point3, Point3, f64)> {
    let (blank, slack) = match model.analytic() {
        Some(analytic) => (analytic.blank(), 0.0),
        None => (model.dexel_blank()?, 2.0 * model.sampling_error()),
    };
    let StockBlank::Cylinder { start, end, radius } = blank else {
        return None;
    };
    let radius = radius + slack;
    radius.is_finite().then_some((start, end, radius))
}

impl StockDistance<'_> {
    /// The boundary mesh, built the first time a question needs it.
    fn mesh(&self) -> Mesh<'_> {
        if self.boundary.empty {
            return Mesh::Empty;
        }
        let built = self
            .boundary
            .cell
            .mesh
            .get_or_init(|| self.model.get().boundary().map(|mesh| mesh.map(Arc::new)));
        match built {
            Ok(Some(mesh)) => Mesh::Built(mesh),
            Ok(None) => Mesh::Failed(StockError::Geometry(
                "Stock has material without a voxel-centre boundary".into(),
            )),
            Err(error) => Mesh::Failed(error.clone()),
        }
    }

    /// The box round the model's material and its boundary, or `None` when
    /// it holds no material.
    fn enclosure(&self) -> Option<Aabb3> {
        if self.boundary.empty {
            return None;
        }
        if self.boundary.within {
            return Some(self.boundary.model_bounds);
        }
        Some(match self.mesh() {
            Mesh::Built(mesh) => self.boundary.model_bounds.union(&mesh.bounds()),
            Mesh::Empty | Mesh::Failed(_) => self.boundary.model_bounds,
        })
    }

    /// The nearest point of the boundary. Where the boundary could not be
    /// built, the point itself: no clearance is claimed.
    fn nearest(&self, point: Point3, mesh: &Mesh<'_>) -> Option<BoundaryPoint> {
        match mesh {
            Mesh::Built(mesh) => Bvh::new(mesh)
                .closest_point(point, f64::INFINITY)
                .map(|hit| BoundaryPoint {
                    point: hit.point,
                    face_id: None,
                }),
            Mesh::Empty => None,
            Mesh::Failed(_) => Some(BoundaryPoint {
                point,
                face_id: None,
            }),
        }
    }
}

impl DistanceSource for StockDistance<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        let bounds = self.enclosure();
        self.record(
            || {
                (
                    SourceRead::Bounds(bounds.map(reads::box_bits)),
                    Question::Bounds,
                )
            },
            // Otherwise the box of the whole boundary.
            |tiles| {
                if self.boundary.empty {
                    tiles.emptiness()
                } else {
                    self.boundary.within && tiles.box_within()
                }
            },
        );
        bounds
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        let mesh = self.mesh();
        let nearest = self.nearest(point, &mesh);
        self.record(
            || {
                (
                    SourceRead::NearestBoundary {
                        point: point_bits(point),
                        nearest: nearest.as_ref().map(|hit| point_bits(hit.point)),
                    },
                    Question::NearestBoundary(point),
                )
            },
            |tiles| {
                boundary_footprint(&mesh, tiles, |tiles| {
                    nearest.is_some_and(|hit| tiles.nearest(point, hit.point))
                })
            },
        );
        nearest
    }

    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        let mesh = self.mesh();
        let nearest = match &mesh {
            Mesh::Empty => vec![None; points.len()],
            Mesh::Failed(_) => points
                .iter()
                .map(|&point| self.nearest(point, &mesh))
                .collect(),
            Mesh::Built(mesh) => {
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
        self.record_batch(
            points,
            || {
                (
                    SourceRead::NearestBoundaryBatch {
                        points: points_digest(points),
                        nearest: nearest_digest(&nearest),
                    },
                    Question::NearestBoundaryBatch(points.into()),
                )
            },
            |tiles| {
                boundary_footprint(&mesh, tiles, |tiles| {
                    points
                        .iter()
                        .zip(&nearest)
                        .all(|(&point, hit)| hit.is_some_and(|hit| tiles.nearest(point, hit.point)))
                })
            },
        );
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
        self.record(
            || {
                (
                    SourceRead::BoundaryCandidates {
                        bounds: reads::box_bits(*bounds),
                        triangles,
                    },
                    Question::BoundaryCandidates(*bounds),
                )
            },
            |tiles| boundary_footprint(&self.mesh(), tiles, |tiles| tiles.boundary(*bounds)),
        );
        result
    }

    fn contains(&self, point: Point3) -> bool {
        let inside = self.model.get().material(point);
        self.record(
            || {
                (
                    SourceRead::Contains {
                        point: point_bits(point),
                        inside,
                    },
                    Question::Contains(point),
                )
            },
            |tiles| tiles.occupied(&[point]),
        );
        inside
    }

    fn contains_batch(&self, points: &[Point3]) -> Vec<bool> {
        let mut inside = vec![false; points.len()];
        self.model.get().material_batch(points, &mut inside);
        self.record_batch(
            points,
            || {
                (
                    SourceRead::ContainsBatch {
                        points: points_digest(points),
                        inside: inside_digest(&inside),
                    },
                    Question::ContainsBatch(points.into()),
                )
            },
            |tiles| tiles.occupied(points),
        );
        inside
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        let asked = point.is_finite() && distance.is_finite() && distance > 0.0;
        let radius = if self.boundary.empty || !asked {
            0.0
        } else {
            self.model.get().radius(point, distance).min(distance)
        };
        self.record(
            || {
                (
                    SourceRead::OutsideRadius {
                        point: point_bits(point),
                        distance: distance.to_bits(),
                        radius: radius.to_bits(),
                    },
                    Question::OutsideRadius(point, distance),
                )
            },
            |tiles| match (self.boundary.empty, asked) {
                (true, _) => tiles.emptiness(),
                (false, true) => tiles.exterior(point, distance),
                (false, false) => true,
            },
        );
        radius
    }
}

/// Where a boundary answer was read: `read` on a built boundary, which
/// [StockReadTiles::boundary] requires to be the native contour, and only
/// that no material is left on an empty one. An answer from a boundary that
/// could not be built has no footprint.
fn boundary_footprint(
    mesh: &Mesh<'_>,
    tiles: &mut StockReadTiles,
    read: impl FnOnce(&mut StockReadTiles) -> bool,
) -> bool {
    match mesh {
        Mesh::Built(_) => read(tiles),
        Mesh::Empty => tiles.emptiness(),
        Mesh::Failed(_) => false,
    }
}

impl StockDistance<'_> {
    fn visit_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> std::result::Result<(), ContactError> {
        let mesh = match self.mesh() {
            Mesh::Built(mesh) => mesh,
            Mesh::Empty => return Ok(()),
            Mesh::Failed(StockError::BoundaryBudget(budget)) => {
                let location = bounds.center();
                return Err(ContactError::BoundaryBudget {
                    location: location.is_finite().then_some(location),
                    budget,
                });
            }
            Mesh::Failed(error) => {
                return Err(ContactError::Clearance {
                    location: bounds.center(),
                    message: error.to_string(),
                });
            }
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

#[cfg(test)]
mod lazy_tests {
    use super::*;
    use crate::{DexelSettings, DexelStock, StockModel};

    #[test]
    fn frozen_source_budget_covers_batches_and_preserves_the_replay_prefix() {
        let stock = |width| {
            DexelStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::ZERO,
                    max: Point3::new(width, 4.0, 4.0),
                }),
                DexelSettings {
                    spacing: Some(0.5),
                    finish_tolerance: 0.01,
                },
            )
            .unwrap()
        };
        let (original, smaller) = (stock(8.0), stock(4.0));
        let log = SourceLog::default();
        let source = super::source(&original).unwrap().logged(log.clone());
        let candidate = super::source(&smaller).unwrap();
        let common = Point3::new(2.0, 2.0, 2.0);
        assert!(source.contains(common));
        let prefix = log.freeze().unwrap();
        let points = [Point3::new(6.0, 2.0, 2.0); 64];
        assert!(source.contains_batch(&points).into_iter().all(|v| v));
        let full = log.freeze().unwrap();
        assert!(prefix.holds(&candidate));
        assert!(!full.holds(&candidate));
        assert!(full.holds(&source));
        assert_eq!(log.reads().len(), 2, "replay must not extend the recorder");
        assert!(full.retained_bytes() - prefix.retained_bytes() >= std::mem::size_of_val(&points));

        for budget in [full.retained_bytes() - 1, full.retained_bytes()] {
            let bounded = SourceLog::bounded(budget);
            let source = source.clone().logged(bounded.clone());
            assert!(source.contains(common));
            assert!(bounded.freeze().is_some());
            source.contains_batch(&points);
            assert_eq!(bounded.freeze().is_some(), budget == full.retained_bytes());
            source.contains(common);
            assert!(bounded.freeze().is_none());
            assert!(bounded.reads().is_empty());
            assert!(!bounded.holds(&source));
        }
    }

    #[test]
    fn lazy_boundary_candidates_preserve_stock_budget_error() {
        use chipwise_geom::BoundaryBudget;

        let blank = Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(8.0, 6.0, 4.0),
        };
        let stock = DexelStock::new(
            StockBlank::Box(blank),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let source = source(&stock).unwrap();
        let cache = &stock.cache().unwrap().clearance.mesh;
        assert!(cache.get().is_none());
        let budget = BoundaryBudget::Triangles { limit: 7 };
        cache.set(Err(StockError::BoundaryBudget(budget))).unwrap();
        let point = Point3::new(4.0, 3.0, 2.0);

        assert_eq!(source.bounds(), Some(blank));
        assert!(source.contains(point));
        assert_eq!(source.nearest_boundary(point).unwrap().point, point);
        for source in [source.clone(), source.logged(SourceLog::default())] {
            let result =
                source.boundary_candidates(&blank, &mut |_| panic!("uncertified triangle"));
            assert_eq!(
                result,
                Err(ContactError::BoundaryBudget {
                    location: Some(point),
                    budget,
                })
            );
        }
    }

    #[test]
    fn a_stock_source_builds_its_boundary_only_when_a_question_needs_it() {
        let blank = Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(8.0, 6.0, 4.0),
        };
        let stock = DexelStock::new(
            StockBlank::Box(blank),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let source = source(&stock).unwrap();
        let built = || stock.cache().unwrap().clearance.mesh.get().is_some();
        assert!(!built(), "making the source builds nothing");
        // Occupancy and, for a boundary inside the blank's box, the box
        // need no boundary.
        assert!(source.contains(Point3::new(1.0, 1.0, 1.0)));
        if stock.mesh_within_bounds() {
            assert_eq!(source.bounds(), Some(stock.bounds()));
            assert!(!built());
        }
        // A distance to the boundary builds it, once, for every source of
        // the snapshot, and the answers are those of the built mesh.
        let hit = source.nearest_boundary(Point3::new(4.0, 3.0, 3.9)).unwrap();
        assert!(built());
        assert!((hit.point.z - 4.0).abs() < 0.2, "{hit:?}");
        let mesh = stock.mesh().unwrap().unwrap();
        assert_eq!(source.bounds(), Some(stock.bounds().union(&mesh.bounds())));
        let again = super::source(&stock).unwrap();
        assert_eq!(
            again
                .nearest_boundary(Point3::new(4.0, 3.0, 3.9))
                .map(|hit| hit.point),
            Some(hit.point)
        );
    }
}
