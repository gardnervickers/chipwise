//! Axis-aligned bounding boxes in millimetres.

use crate::{Point2, Point3, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;

macro_rules! aabb {
    ($name:ident, $point:ident, $vec:ident, $docs:literal) => {
        #[doc = $docs]
        #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            /// The componentwise minimum corner.
            pub min: $point,
            /// The componentwise maximum corner.
            pub max: $point,
        }

        impl $name {
            /// Returns an empty box with finite, inverted limits.
            pub const fn empty() -> Self {
                Self {
                    min: $point::splat(f64::MAX),
                    max: $point::splat(-f64::MAX),
                }
            }

            /// Returns the tight box of all finite input points.
            pub fn from_points<P: Borrow<$point>>(points: impl IntoIterator<Item = P>) -> Self {
                let mut bounds = Self::empty();
                for point in points {
                    bounds.include_point(*point.borrow());
                }
                bounds
            }

            /// Includes a finite point. Non-finite points leave the box unchanged.
            pub fn include_point(&mut self, point: $point) {
                if !point.is_finite() {
                    return;
                }
                if self.is_empty() {
                    self.min = point;
                    self.max = point;
                } else {
                    self.min = self.min.min(point);
                    self.max = self.max.max(point);
                }
            }

            /// Returns the tight box containing both nonempty inputs.
            pub fn union(&self, other: &Self) -> Self {
                if self.is_empty() {
                    return *other;
                }
                if other.is_empty() {
                    return *self;
                }
                Self {
                    min: self.min.min(other.min),
                    max: self.max.max(other.max),
                }
            }

            /// Tests for overlap, including shared boundaries.
            pub fn intersects(&self, other: &Self) -> bool {
                !self.is_empty()
                    && !other.is_empty()
                    && self.min.cmple(other.max).all()
                    && other.min.cmple(self.max).all()
            }

            /// Tests for membership, including the boundary.
            pub fn contains_point(&self, point: $point) -> bool {
                !self.is_empty() && self.min.cmple(point).all() && point.cmple(self.max).all()
            }

            /// Moves each face out by `margin` millimetres, saturating at finite limits.
            ///
            /// A negative margin shrinks the box. An inverted result, an empty input,
            /// or a non-finite margin yields the empty box.
            pub fn expanded(&self, margin: f64) -> Self {
                if self.is_empty() || !margin.is_finite() {
                    return Self::empty();
                }
                let limit = $point::splat(f64::MAX);
                let offset = $point::splat(margin);
                let expanded = Self {
                    min: (self.min - offset).clamp(-limit, limit),
                    max: (self.max + offset).clamp(-limit, limit),
                };
                if expanded.is_empty() {
                    Self::empty()
                } else {
                    expanded
                }
            }

            /// Tests for inverted or non-finite limits on any axis.
            pub fn is_empty(&self) -> bool {
                !self.min.is_finite() || !self.max.is_finite() || !self.min.cmple(self.max).all()
            }

            /// Returns the midpoint, or the origin for an empty box.
            pub fn center(&self) -> $point {
                if self.is_empty() {
                    return $point::ZERO;
                }
                let min = self.min.to_array();
                let max = self.max.to_array();
                $point::from_array(std::array::from_fn(|i| min[i].midpoint(max[i])))
            }

            /// Returns the side lengths, or the zero vector for an empty box.
            pub fn extent(&self) -> $vec {
                if self.is_empty() {
                    $vec::ZERO
                } else {
                    self.max - self.min
                }
            }
        }
    };
}

aabb!(
    Aabb3,
    Point3,
    Vec3,
    "A three-dimensional axis-aligned bounding box."
);
aabb!(
    Aabb2,
    Point2,
    Vec2,
    "A two-dimensional axis-aligned bounding box."
);
