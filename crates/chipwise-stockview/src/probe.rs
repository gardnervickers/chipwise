//! One three-valued question: is this region free of stock?

use chipwise_geom::{Aabb3, Point3, Unit3};

/// A closed region of the part frame, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Region {
    Box(Aabb3),
    /// A cylinder between two distinct points on a line parallel to a part
    /// axis.
    Cylinder {
        start: Point3,
        end: Point3,
        radius: f64,
    },
    /// The volume a flat cutter passes through while its tip moves in a
    /// straight line with a fixed axis. The cutter reaches `flute` above the
    /// tip.
    FlatCutterSweep {
        from: Point3,
        to: Point3,
        axis: Unit3,
        radius: f64,
        flute: f64,
    },
}

/// What a stock model can say about a [Region].
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub enum Presence {
    /// Proved: no point of the stock lies deeper inside the region than the
    /// tolerance plus the model's sampling error.
    Clear,
    /// The model found stock it cannot rule out. `witness` is in or beside
    /// the region and `depth_mm` is a lower bound on how far the stock
    /// reaches into it.
    ///
    /// For a swept region `fraction` is where along the sweep, from 0 at its
    /// start to 1 at its end, the tool holds the witness: its closest
    /// approach to it. `None` for a region that is not a sweep, or from a
    /// model that does not say.
    Material {
        witness: Point3,
        depth_mm: f64,
        fraction: Option<f64>,
    },
    /// Neither. Callers treat this as not clear.
    Unknown,
}

impl Presence {
    /// Whether the region was proved free of stock.
    pub fn is_clear(self) -> bool {
        self == Self::Clear
    }
}

/// The native ray predicate certifies open intervals. Expand the closed
/// probe box so faces and degenerate boxes are covered too.
pub(crate) fn closed_box_bounds(bounds: Aabb3) -> Aabb3 {
    let scale = bounds
        .min
        .abs()
        .max(bounds.max.abs())
        .max_element()
        .max(1.0);
    bounds.expanded(scale * (16.0 * f64::EPSILON))
}
