//! Geometry and arc-length sampling in millimetres and radians.
//! Bare three-dimensional points and vectors are in the right-handed part
//! frame by convention. Use typed frames when crossing coordinate systems.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod array;
pub mod bounds;
pub mod bvh;
pub mod chart;
pub mod curvature;
pub mod curve;
pub mod error;
pub mod frame;
pub mod mesh;
pub mod polyline;
pub mod region;
pub mod removal;
pub mod tolerance;
pub mod vector;

pub use bounds::{Aabb2, Aabb3};
pub use bvh::{Bvh, ClosestHit, RayHit, SectionLoop, TriangleFeature};
pub use chart::{ChartGeometry, ChartPoint, Metric2, StandardChart};
pub use curvature::SurfaceCurvature;
pub use curve::Curve3;
pub use error::{BoundaryBudget, GeomError};
pub use frame::{Chart, Frame, InFrame, Part, PointIn, Rigid, Tool, UnitIn, VecIn, Work};
pub use glam;
pub use mesh::sample::{
    SurfaceSample, record_tessellation, sample_surface, tessellation_deviation,
};
pub use mesh::{EdgeAdjacency, EdgeUse, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
pub use polyline::{Polyline2, Polyline3};
pub use region::{MeshSubset, Silhouette};
pub use removal::RemovalCylinder;
pub use vector::{Point2, Point3, Unit2, Unit3, Vec2, Vec3};

pub mod plane2d;
pub use plane2d::{
    Approximation, Boolean2, BooleanOp, Component2, Containment, Contour2, Flattened2, Offset2,
    OffsetOptions, OffsetSide, Plane2dError, Region2, Seg2,
};
