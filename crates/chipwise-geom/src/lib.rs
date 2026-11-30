//! Geometry and arc-length sampling in millimetres and radians.
//! Bare three-dimensional points and vectors are in the right-handed part
//! frame by convention. Use typed frames when crossing coordinate systems.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod bounds;
pub mod curve;
pub mod error;
pub mod frame;
pub mod polyline;
pub mod tolerance;
pub mod vector;
pub mod bvh;
pub mod mesh;
pub mod region;

pub use bounds::{Aabb2, Aabb3};
pub use curve::Curve3;
pub use error::GeomError;
pub use frame::{Chart, Frame, InFrame, Part, PointIn, Rigid, Tool, UnitIn, VecIn, Work};
pub use glam;
pub use polyline::{Polyline2, Polyline3};
pub use vector::{Point2, Point3, Unit2, Unit3, Vec2, Vec3};
pub use bvh::{Bvh, ClosestHit, RayHit, SectionLoop, TriangleFeature};
pub use mesh::{EdgeAdjacency, EdgeUse, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
pub use mesh::sample::{
    SurfaceSample, record_tessellation, sample_surface, tessellation_deviation,
};
pub use region::{MeshSubset, Silhouette};

pub mod plane2d;
pub use plane2d::{
    Approximation, Boolean2, BooleanOp, Component2, Containment, Contour2, Flattened2, Offset2,
    OffsetOptions, OffsetSide, Plane2dError, Region2, Seg2,
};
