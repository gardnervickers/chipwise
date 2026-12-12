use crate::Error;

pub use chipwise_geom::array::{
    IDENTITY, Point, Transform, add, cross, dot, norm, normalize, rotate, rotate_with, scale, sub,
};

/// A validated rigid transform from part to work coordinates.
/// Planning and posting use the same operation order at decimal boundaries.
#[derive(Clone, Copy, Debug)]
pub struct Frame(Transform);

impl Frame {
    /// Coincident work and part frames.
    pub const fn identity() -> Self {
        Self(IDENTITY)
    }

    /// Reject non-finite or non-rigid setup transforms.
    pub fn new(m: Transform) -> Result<Self, Error> {
        let x = [m[0], m[1], m[2]];
        let y = [m[4], m[5], m[6]];
        let z = [m[8], m[9], m[10]];
        let valid = m.iter().all(|v| v.is_finite())
            && m[12..16] == [0.0, 0.0, 0.0, 1.0]
            && (dot(x, x) - 1.0).abs() < 1e-8
            && (dot(y, y) - 1.0).abs() < 1e-8
            && norm(sub(cross(x, y), z)) < 1e-8
            && (dot(z, z) - 1.0).abs() < 1e-8;
        valid.then_some(Self(m)).ok_or(Error::InvalidFrame)
    }

    /// The row-major work-from-part matrix.
    pub fn matrix(self) -> Transform {
        self.0
    }

    /// Rotate a part direction into work coordinates.
    pub fn work_vector(self, p: Point) -> Point {
        let m = self.0;
        [
            dot([m[0], m[1], m[2]], p),
            dot([m[4], m[5], m[6]], p),
            dot([m[8], m[9], m[10]], p),
        ]
    }

    /// Transform a part point into work coordinates.
    pub fn work_point(self, p: Point) -> Point {
        add(self.work_vector(p), self.translation())
    }

    /// Rotate a work direction into part coordinates.
    pub fn part_vector(self, p: Point) -> Point {
        let m = self.0;
        [
            dot([m[0], m[4], m[8]], p),
            dot([m[1], m[5], m[9]], p),
            dot([m[2], m[6], m[10]], p),
        ]
    }

    /// Transform a work point into part coordinates.
    pub fn part_point(self, p: Point) -> Point {
        self.part_vector(sub(p, self.translation()))
    }

    fn translation(self) -> Point {
        [self.0[3], self.0[7], self.0[11]]
    }
}
