//! Stock adapter for part-frame clearance scenes.
mod probe_sweep;
mod reads;
mod sweep;

use std::{
    ops::ControlFlow,
    sync::{Arc, atomic::AtomicBool},
};

pub use probe_sweep::swept_stock_probe;
pub use reads::{FrozenSourceLog, SourceLog, SourceRead};
use reads::{Question, TriangleDigest, inside_digest, nearest_digest, point_bits, points_digest};
pub use sweep::{
    BandObservation, CuttingBand, LocalClearanceStats, LocalStockClearance, OwnedSweptQuery,
    StockAbove, SweptAnswer, SweptQuery, SweptSource, SweptStatus, swept_stock_above,
    swept_stock_clear, swept_stock_status, swept_stock_status_until,
};

use crate::{
    Result, StockBlank, StockError, StockModel, StockReadTiles, analytic::Prism, section::corners,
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
///
/// An exact cylinder's boundary is the prism circumscribing it, and its
/// occupancy is that prism too, so the two agree: every answer is the
/// cylinder's, conservative by at most the tessellation tolerance.
#[derive(Clone)]
pub struct StockDistance<'a> {
    model: OccupancySource<'a>,
    boundary: Boundary,
    prism: Option<Prism>,
    /// See [Self::round_enclosure].
    round: Option<(Point3, Point3, f64)>,
    log: Option<SourceLog>,
}

/// The boundary mesh of one snapshot, built on first need.
#[derive(Clone)]
struct Boundary {
    /// Where the mesh is kept: the snapshot's cache, or this source's own.
    cell: Arc<crate::BoundaryMesh>,
    native: Option<crate::commit::NativeSections>,
    program: Option<crate::commit::ProgramBoundary>,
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

impl crate::BoundaryMesh {
    /// Share cold builds between interruptible readers. Only publication
    /// uses the common cell. Neither interruption nor a panic poisons it.
    fn interruptible(
        &self,
        stopped: impl Fn() -> bool,
        build: impl FnOnce() -> Option<Result<Option<Arc<TriMesh>>>>,
    ) -> Option<&Result<Option<Arc<TriMesh>>>> {
        use std::sync::TryLockError;
        let _guard = loop {
            if stopped() {
                return None;
            }
            if let Some(ready) = self.get() {
                return Some(ready);
            }
            match self.building.try_lock() {
                Ok(guard) => break Some(guard),
                Err(TryLockError::Poisoned(error)) => break Some(error.into_inner()),
                // A Rayon worker may be inside the owner's parallel contour.
                // Waiting for its parent would prevent the parent finishing.
                Err(TryLockError::WouldBlock) if rayon::current_thread_index().is_some() => {
                    break None;
                }
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(1))
                }
            }
        };
        if let Some(ready) = self.get() {
            return Some(ready);
        }
        let candidate = build()?;
        if stopped() {
            return None;
        }
        Some(self.ready.get_or_init(|| candidate))
    }
}

impl StockDistance<'_> {
    /// Upper projection of an analytic cylinder along an axis through `origin`.
    ///
    /// Covers the cylinder and the circumscribed boundary that stands for it.
    /// Other stock models can use [DistanceSource::bounds] as their
    /// enclosing box.
    pub fn cylinder_support(&self, origin: Point3, direction: Unit3) -> Option<f64> {
        let support = self
            .prism
            .and_then(|prism| prism.support(origin, direction));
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
}

// Keep the adapter object safe without exposing the internal model trait.
pub(crate) trait Occupied: Send + Sync {
    fn material(&self, point: Point3) -> bool;
    fn material_batch(&self, points: &[Point3], inside: &mut [bool]);
    fn radius(&self, point: Point3, limit: f64) -> f64;
    fn boundary(&self, canceled: Option<&AtomicBool>) -> ControlFlow<(), Result<Option<TriMesh>>>;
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

    fn boundary(&self, canceled: Option<&AtomicBool>) -> ControlFlow<(), Result<Option<TriMesh>>> {
        match canceled {
            Some(flag) => self.mesh_until(flag),
            None => ControlFlow::Continue(self.mesh()),
        }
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
        .map_err(|err| match err {
            ContactError::BoundaryBudget { budget, .. } => StockError::BoundaryBudget(budget),
            other => StockError::Geometry(other.to_string()),
        })?;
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
    // A cylinder too fine to tessellate has no boundary, and its source
    // claims no clearance; its occupancy is then the exact blank.
    let prism = model.analytic().and_then(|analytic| analytic.prism()?.ok());
    Ok(StockDistance {
        model: occupancy,
        boundary: Boundary {
            cell: model
                .cache()
                .map_or_else(Default::default, |cache| match &cache.borrowed_mesh {
                    None => cache.clearance.mesh.clone(),
                    Some(prior) => prior
                        .mesh
                        .upgrade()
                        .filter(|cell| cell.get().is_some())
                        .unwrap_or_default(),
                }),
            native: model.cache().and_then(|cache| cache.sections.clone()),
            program: model.cache().and_then(|cache| cache.borrowed_mesh.clone()),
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
        round: round_enclosure(model, prism.as_ref()),
        prism,
        log: None,
    })
}

/// The exact blank's circumscribed boundary, or a sampled model's cylinder
/// with room for what its rays represent beyond the blank: up to the
/// sampling error along the axis and across it.
fn round_enclosure(
    model: &impl StockModel,
    prism: Option<&Prism>,
) -> Option<(Point3, Point3, f64)> {
    if let Some(prism) = prism {
        return Some(prism.enclosure());
    }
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
        self.mesh_until(None).expect("no cancellation")
    }

    fn mesh_until(&self, canceled: Option<&AtomicBool>) -> Option<Mesh<'_>> {
        if self.boundary.empty {
            return Some(Mesh::Empty);
        }
        let cell = &self.boundary.cell;
        let build = || {
            let build = || self.model.get().boundary(canceled);
            match &self.boundary.native {
                Some(native) => native.boundary(build),
                None => build().map_continue(|result| result.map(|mesh| mesh.map(Arc::new))),
            }
        };
        let built = if let Some(ready) = cell.get() {
            ready
        } else if canceled.is_some() || rayon::current_thread_index().is_some() {
            // Never wait on the ordinary initializer inside its own pool.
            // A stolen second query may be running on the first query's stack.
            cell.interruptible(
                || canceled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)),
                || build().continue_value(),
            )?
        } else {
            // Serialize ordinary OS callers separately. A token-aware reader
            // can still publish without waiting on a long ordinary build.
            cell.ordinary.get_or_init(|| {
                if cell.get().is_none() {
                    let candidate = build().continue_value().expect("no cancellation");
                    let _ = cell.ready.set(candidate);
                }
            });
            cell.get().expect("completed ordinary build")
        };
        Some(match built {
            Ok(Some(mesh)) => Mesh::Built(mesh),
            Ok(None) => Mesh::Failed(StockError::Geometry(
                "Stock has material without a voxel-centre boundary".into(),
            )),
            Err(error) => Mesh::Failed(error.clone()),
        })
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
        if let Some(bounds) = self.boundary.program.as_ref().and_then(|p| p.bounds()) {
            return Some(bounds);
        }
        Some(match self.mesh() {
            Mesh::Built(mesh) => {
                let bounds = self.boundary.model_bounds.union(&mesh.bounds());
                if let Some(program) = &self.boundary.program {
                    program.remember(bounds);
                }
                bounds
            }
            Mesh::Empty | Mesh::Failed(_) => self.boundary.model_bounds,
        })
    }

    /// The nearest point of the boundary. Where the boundary could not be
    /// built, the point itself: no clearance is claimed.
    fn nearest_recorded(
        &self,
        point: Point3,
        canceled: Option<&std::sync::atomic::AtomicBool>,
    ) -> std::result::Result<Option<BoundaryPoint>, ContactError> {
        let stop = || {
            if let Some(log) = &self.log {
                log.invalidate();
            }
            ContactError::Stopped { location: point }
        };
        let stopped =
            || canceled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed));
        if stopped() {
            return Err(stop());
        }
        let mesh = self.mesh_until(canceled).ok_or_else(stop)?;
        let nearest = match &mesh {
            Mesh::Built(mesh) => {
                // The completed mesh belongs to the snapshot. A stopped
                // index build publishes nothing and may be retried.
                let index = match canceled {
                    Some(_) => Bvh::new_until(mesh, stopped).ok_or_else(stop)?,
                    None => Bvh::new(mesh),
                };
                index
                    .closest_point(point, f64::INFINITY)
                    .map(|hit| BoundaryPoint {
                        point: hit.point,
                        face_id: None,
                    })
            }
            Mesh::Empty => None,
            Mesh::Failed(_) => Some(BoundaryPoint {
                point,
                face_id: None,
            }),
        };
        if stopped() {
            return Err(stop());
        }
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
        Ok(nearest)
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
        self.nearest_recorded(point, None)
            .expect("no cancellation flag")
    }

    fn nearest_boundary_until(
        &self,
        point: Point3,
        canceled: &std::sync::atomic::AtomicBool,
    ) -> std::result::Result<Option<BoundaryPoint>, ContactError> {
        self.nearest_recorded(point, Some(canceled))
    }

    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        let mesh = self.mesh();
        let nearest = match &mesh {
            Mesh::Empty => vec![None; points.len()],
            Mesh::Failed(_) => points
                .iter()
                .map(|&point| {
                    Some(BoundaryPoint {
                        point,
                        face_id: None,
                    })
                })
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
        let inside = match &self.prism {
            Some(prism) => prism.signed_distance(point) <= 0.0,
            None => self.model.get().material(point),
        };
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
        match &self.prism {
            Some(prism) => {
                for (&point, inside) in points.iter().zip(&mut inside) {
                    *inside = prism.signed_distance(point) <= 0.0;
                }
            }
            None => self.model.get().material_batch(points, &mut inside),
        }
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
        } else if let Some(prism) = &self.prism {
            prism.signed_distance(point).clamp(0.0, distance)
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

pub(crate) fn box_mesh(bounds: Aabb3) -> Result<TriMesh> {
    mesh(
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
    )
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
    fn waiting_reader_can_stop_and_nested_rayon_reader_can_complete() {
        let cell = crate::BoundaryMesh::default();
        let owner = cell.building.lock().unwrap();
        let polls = std::cell::Cell::new(0);
        let stopped = || {
            polls.set(polls.get() + 1);
            polls.get() > 1
        };
        assert!(
            cell.interruptible(stopped, || panic!("waiter built a surface"))
                .is_none()
        );
        assert!(cell.get().is_none());
        // Simulate an owner that needs this worker in order to finish.
        rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap()
            .install(|| {
                let result = cell.interruptible(|| false, || Some(Ok(None)));
                assert!(matches!(result, Some(Ok(None))));
            });
        drop(owner);
        assert!(matches!(cell.get(), Some(Ok(None))));
    }

    struct Provider<F> {
        empty: bool,
        build: F,
    }

    impl<F: Fn() -> Result<Option<TriMesh>> + Send + Sync> StockModel for Provider<F> {
        fn bounds(&self) -> Aabb3 {
            Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(2., 2., 2.),
            }
        }
        fn is_empty(&self) -> bool {
            self.empty
        }
        fn pitch(&self) -> f64 {
            1.
        }
        fn contains(&self, _: Point3) -> bool {
            unreachable!()
        }
        fn height(&self, _: Point3, _: Unit3) -> Result<Option<f64>> {
            unreachable!()
        }
        fn mesh(&self) -> Result<Option<TriMesh>> {
            (self.build)()
        }
    }

    #[test]
    fn default_provider_separates_empty_failure_and_late_interruption() {
        use std::sync::atomic::Ordering;
        let flag = AtomicBool::new(false);
        let point = Point3::new(1., 1., 0.25);
        let empty = Provider {
            empty: true,
            build: || panic!("empty provider needs no mesh"),
        };
        let reader = source(&empty).unwrap();
        assert!(
            reader
                .nearest_boundary_until(point, &flag)
                .unwrap()
                .is_none()
        );
        flag.store(true, Ordering::Relaxed);
        assert!(matches!(
            reader.nearest_boundary_until(point, &flag),
            Err(ContactError::Stopped { .. })
        ));
        assert!(empty.mesh_until(&flag).is_break());
        flag.store(false, Ordering::Relaxed);
        let interrupt = AtomicBool::new(true);
        let provider = Provider {
            empty: false,
            build: || {
                if interrupt.swap(false, Ordering::Relaxed) {
                    flag.store(true, Ordering::Relaxed);
                }
                Err(StockError::Geometry("unsupported surface".into()))
            },
        };
        let log = SourceLog::default();
        let reader = source(&provider).unwrap();
        assert!(matches!(
            reader
                .clone()
                .logged(log.clone())
                .nearest_boundary_until(point, &flag),
            Err(ContactError::Stopped { .. })
        ));
        assert!(log.freeze().is_none());
        assert!(reader.boundary.cell.get().is_none());
        let retry = AtomicBool::new(false);
        assert_eq!(
            reader
                .nearest_boundary_until(point, &retry)
                .unwrap()
                .unwrap()
                .point,
            point
        );
        assert!(matches!(
            reader.boundary.cell.get(),
            Some(Err(StockError::Geometry(_)))
        ));
    }

    #[test]
    fn stopped_builder_cannot_displace_a_racing_readers_surface() {
        use std::sync::{Barrier, atomic::Ordering};
        let gate = Barrier::new(2);
        let first = AtomicBool::new(true);
        let canceled = AtomicBool::new(false);
        let cube = || {
            box_mesh(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(2., 2., 2.),
            })
            .map(Some)
        };
        let provider = Provider {
            empty: false,
            build: || {
                if first.swap(false, Ordering::Relaxed) {
                    gate.wait();
                    gate.wait();
                }
                cube()
            },
        };
        let point = Point3::new(1., 1., 0.25);
        let source = source(&provider).unwrap();
        let log = SourceLog::default();
        let reader = source.clone().logged(log.clone());
        std::thread::scope(|scope| {
            let task = scope.spawn(|| reader.nearest_boundary_until(point, &canceled));
            gate.wait();
            canceled.store(true, Ordering::Relaxed);
            let answer = source.nearest_boundary(point);
            let published = source.boundary.cell.get().cloned();
            gate.wait();
            assert!(matches!(
                task.join().unwrap(),
                Err(ContactError::Stopped { .. })
            ));
            assert!(log.freeze().is_none());
            assert_eq!(answer.unwrap().point, Point3::new(1., 1., 0.));
            let before = published.unwrap().unwrap().unwrap();
            let after = source
                .boundary
                .cell
                .get()
                .unwrap()
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap();
            assert!(Arc::ptr_eq(&before, after));
            let retry = source
                .nearest_boundary_until(point, &AtomicBool::new(false))
                .unwrap()
                .unwrap();
            let fresh = super::source(&provider)
                .unwrap()
                .nearest_boundary(point)
                .unwrap();
            assert_eq!(retry.point, fresh.point);
        });
    }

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
        cache
            .ready
            .set(Err(StockError::BoundaryBudget(budget)))
            .unwrap();
        let point = Point3::new(4.0, 3.0, 2.0);

        assert_eq!(source.bounds(), Some(blank));
        assert!(source.contains(point));
        assert_eq!(source.nearest_boundary(point).unwrap().point, point);
        for source in [source.clone(), source.logged(SourceLog::default())] {
            assert_eq!(
                boundary_extent(&source, Unit3::Z),
                Err(StockError::BoundaryBudget(budget))
            );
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
    fn cancellation_discards_only_the_interrupted_recording() {
        use std::sync::atomic::AtomicBool;
        let stock = DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(8., 6., 4.),
            }),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let point = Point3::new(4., 3., 3.9);
        let interrupted = SourceLog::default();
        let reader = source(&stock).unwrap().logged(interrupted.clone());
        let ordinary = source(&stock).unwrap();
        assert!(reader.contains(point));
        assert!(interrupted.freeze().is_some());
        let delegated = &reader as &dyn DistanceSource;
        assert!(matches!(
            DistanceSource::nearest_boundary_until(&delegated, point, &AtomicBool::new(true)),
            Err(ContactError::Stopped { location }) if location == point
        ));
        assert!(stock.cache().unwrap().clearance.mesh.get().is_none());
        assert!(interrupted.freeze().is_none());
        let log = SourceLog::default();
        let retry = source(&stock).unwrap().logged(log.clone());
        let answer = retry
            .nearest_boundary_until(point, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert_eq!(
            answer.point,
            ordinary.nearest_boundary(point).unwrap().point
        );
        assert!(log.freeze().unwrap().holds(&ordinary));
        assert!(interrupted.freeze().is_none());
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

    #[test]
    fn cached_scenes_release_an_unused_analytic_boundary() {
        use crate::{AnalyticStock, StockView};
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(3., 2., 1.),
            }),
            0.01,
        )
        .unwrap();
        let cache = Arc::downgrade(&stock.cache().unwrap().clearance);
        stock.clearance_scenes(ContactBackend::Scalar).unwrap();
        assert!(stock.cache().unwrap().clearance.mesh.get().is_none());
        drop(stock);
        assert!(cache.upgrade().is_none());
    }

    #[test]
    fn repeated_program_bounds_survive_eviction_without_remeshing() {
        use crate::StockView;
        // The final f32 vertex rounds past this box, so its actual mesh
        // is needed to establish the distance source's enclosure.
        let stock = DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::splat(4.1_f32 as f64 - 1e-8),
            }),
            DexelSettings {
                spacing: Some(0.2),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let published = stock.borrowed_boundary_view();
        let bounds = published.distance_source().unwrap().bounds().unwrap();
        assert!(bounds.max.x > stock.bounds().max.x);
        drop(stock);
        let fresh = published.distance_source().unwrap();
        assert_eq!(fresh.bounds(), Some(bounds));
        assert!(fresh.boundary.cell.get().is_none());
    }

    #[test]
    fn published_stock_borrows_geometry_only_while_queried() {
        use crate::StockView;
        let stock = DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::splat(4.),
            }),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let published = stock.borrowed_boundary_view();
        let point = Point3::new(1., 2., 3.9);
        assert_eq!(stock.boundary_buffer_bytes(), 0);
        let source = stock.distance_source().unwrap();
        let _ = source.mesh();
        let before = stock.boundary_buffer_bytes();
        assert!(before > 0);
        let hit = source.nearest_boundary(point).unwrap().point;
        assert!(stock.boundary_buffer_bytes() > before);
        drop(source);
        let weak = Arc::downgrade(&stock.cache().unwrap().clearance.mesh);
        let held = published.distance_source().unwrap();
        assert!(Arc::ptr_eq(&held.boundary.cell, &weak.upgrade().unwrap()));
        drop(stock);
        assert_eq!(held.nearest_boundary(point).unwrap().point, hit);
        drop(held);
        assert!(weak.upgrade().is_none());
        let rebuilt = published.distance_source().unwrap();
        for _ in 0..3 {
            assert_eq!(rebuilt.nearest_boundary(point).unwrap().point, hit);
        }
        assert_eq!(published.boundary_buffer_bytes(), 0);
    }

    #[test]
    fn cached_scenes_release_the_mesh_after_the_last_shared_view() {
        use crate::StockView;
        let stock = DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(8., 6., 4.),
            }),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let view = stock.with_clearance_cache_from(&stock).unwrap();
        let point = Point3::new(4., 3., 3.9);
        let hit = |stock: &DexelStock, backend| {
            stock
                .clearance_scenes(backend)
                .unwrap()
                .source
                .nearest_boundary(point)
                .unwrap()
                .point
        };
        let expected = hit(&stock, ContactBackend::Scalar);
        let cache = &stock.cache().unwrap().clearance;
        let mesh = Arc::downgrade(
            cache
                .mesh
                .get()
                .unwrap()
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap(),
        );
        let cache = Arc::downgrade(cache);
        assert!(Arc::ptr_eq(
            &stock.clearance_scenes(ContactBackend::Scalar).unwrap(),
            &view.clearance_scenes(ContactBackend::Scalar).unwrap()
        ));
        drop(stock);
        assert_eq!(hit(&view, ContactBackend::Simd), expected);
        assert!(mesh.upgrade().is_some());
        drop(view);
        assert!(cache.upgrade().is_none());
        assert!(mesh.upgrade().is_none());
    }
}
