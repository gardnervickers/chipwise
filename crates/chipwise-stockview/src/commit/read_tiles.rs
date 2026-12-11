//! Snapshot-level witnesses for questions whose complete ray footprint is known.

use super::{DexelStock, State};
use crate::{Grid2, PlaneFrame, Region, StockSnapshot, views::lift};
use chipwise_dexel::stock::planning::RayTileReads;
use chipwise_geom::{Aabb2, Aabb3, Point3, glam::DQuat};
use std::sync::{Arc, Weak};

/// The pages read from a dexel snapshot, and the immutable state they name.
/// A log never keeps a stock alive. If the recorded state was evicted, its
/// caller can verify the original answers on the candidate instead.
pub struct StockReadTiles {
    state: Weak<State>,
    reads: RayTileReads,
    checks_empty: bool,
}

impl StockReadTiles {
    pub fn for_snapshot(stock: &dyn StockSnapshot) -> Option<Self> {
        let stock = DexelStock::behind(stock)?;
        Some(Self {
            state: Arc::downgrade(&stock.state),
            reads: RayTileReads::new(&stock.state.sim),
            checks_empty: false,
        })
    }

    /// The witness, its allocated page words, and the weak state allocation.
    /// Other owners can share this state. Its heap fields drop with its last
    /// strong owner and are never retained by the witness.
    pub fn retained_bytes(&self) -> usize {
        size_of::<Self>() + self.reads.bitset_bytes() + 2 * size_of::<usize>() + size_of::<State>()
    }

    /// Point occupancy, including the bounds used for an exterior distance.
    pub fn occupied(&mut self, points: &[Point3]) -> bool {
        points.iter().all(|point| {
            // Invalid coordinates are refused before any material is read.
            !point.is_finite() || self.reads.include_box(point.to_array(), point.to_array())
        })
    }

    /// A closed box probe uses the blank, global empty flag and the native
    /// ray projections of the padded box. Other probes have different reads.
    pub fn probe(&mut self, region: &Region) -> bool {
        let Region::Box(bounds) = *region else {
            return false;
        };
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return false;
        }
        if bounds.is_empty() {
            return true;
        }
        self.checks_empty = true;
        let padded = crate::probe::closed_box_bounds(bounds);
        self.reads
            .include_box(padded.min.to_array(), padded.max.to_array())
    }

    /// The sampled plane rectangle, including all contour edge refinements.
    /// For each supported frame the two transverse coordinates are monotone
    /// signed translations. Other rotations require a rounded footprint.
    pub fn plane(&mut self, frame: &PlaneFrame, domain: Aabb2, column: bool) -> bool {
        let Some((bounds, axis, _)) = plane_bounds(frame, domain) else {
            return false;
        };
        let (mut low, mut high) = (bounds.min, bounds.max);
        if column {
            // has_material_above also reads the global empty flag.
            self.checks_empty = true;
            low[axis] = f64::NEG_INFINITY;
            high[axis] = f64::INFINITY;
        }
        self.reads.include_box(low.to_array(), high.to_array())
    }

    /// Use actual cell centres: a grid window keeps its parent grid's origin
    /// and pitch, so its outermost centre need not round like a fresh grid.
    pub fn heightfield(&mut self, frame: &PlaneFrame, grid: Grid2) -> bool {
        let [cols, rows] = grid.dimensions();
        self.plane(
            frame,
            Aabb2 {
                min: grid.center(0, 0).expect("nonempty grid"),
                max: grid.center(cols - 1, rows - 1).expect("last grid cell"),
            },
            true,
        )
    }

    pub fn holds(&self, candidate: &dyn StockSnapshot) -> bool {
        let Some((recorded, stock)) = self.state.upgrade().zip(DexelStock::behind(candidate))
        else {
            return false;
        };
        recorded.blank == stock.state.blank
            && (!self.checks_empty || recorded.sim.is_empty() == stock.state.sim.is_empty())
            && self
                .reads
                .unchanged_between(&recorded.sim, &stock.state.sim)
    }
}

/// Footprint of a translated chart on a Cartesian plane whose in-plane
/// coordinates are signed translations. This uses the sampling lift itself
/// at the two extrema, including its rounding. For any other rotation the
/// caller can evaluate the original sampled query.
pub(crate) fn plane_bounds(frame: &PlaneFrame, domain: Aabb2) -> Option<(Aabb3, usize, f64)> {
    let origin = frame.to_matrix().w_axis.truncate();
    let (_, sign) = [
        (DQuat::IDENTITY, 1.0),
        (DQuat::from_xyzw(1.0, 0.0, 0.0, 0.0), -1.0),
        (DQuat::from_xyzw(0.0, 1.0, 0.0, 0.0), -1.0),
        (DQuat::from_xyzw(0.0, 0.0, 1.0, 0.0), 1.0),
    ]
    .into_iter()
    .find(|(q, _)| PlaneFrame::from_rotation_translation(*q, origin).is_ok_and(|f| f == *frame))?;
    let a = lift(frame, domain.min);
    let b = lift(frame, domain.max);
    (a.is_finite() && b.is_finite()).then(|| {
        (
            Aabb3 {
                min: a.min(b),
                max: a.max(b),
            },
            2,
            sign,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StockBlank, StockCache, StockView, fixtures::*, measure};
    use chipwise_geom::Unit3;

    #[test]
    fn signed_chart_witnesses_and_tiles_follow_through_cuts_on_siblings() {
        let blank = DexelStock::new(
            StockBlank::Box(bounds(Point3::ZERO, p(36.0, 96.0, 10.0))),
            settings(0.5),
        )
        .unwrap();
        let tools = table(&[("flat", flat(0.875, 14.0))]);
        let cut = |stock: &DexelStock, x: f64, y: f64| {
            let slot = path(
                "through slot",
                "flat",
                vec![lines(Unit3::Z, &[p(x, y, -1.0), p(x, y + 3.0, -1.0)])],
            );
            commit(stock, &slot, &tools)
        };
        // A cut predecessor exercises sampled sections on all three branches.
        let parent = cut(&blank, 26.0, 48.0);
        let domain = rect(q(-2.125, -2.125), q(2.125, 2.125));
        let rotations = [
            DQuat::from_xyzw(1.0, 0.0, 0.0, 0.0),
            DQuat::from_xyzw(0.0, 1.0, 0.0, 0.0),
            DQuat::from_xyzw(0.0, 0.0, 1.0, 0.0),
        ];
        let frames = rotations
            .map(|q| PlaneFrame::from_rotation_translation(q, p(5.125, 5.375, 6.125)).unwrap());
        let answers = |stock: &DexelStock, f: &PlaneFrame| {
            let bitmap = measure::section_raster(stock, f, domain, 0.0625).unwrap();
            let plane = stock.section(f, Some(domain), 0.0625).unwrap();
            let above = stock.section_above(f, Some(domain), 0.0625).unwrap();
            [
                serde_json::to_vec(&*bitmap).unwrap(),
                serde_json::to_vec(&*plane).unwrap(),
                serde_json::to_vec(&*above).unwrap(),
            ]
        };
        let original = frames.each_ref().map(|f| answers(&parent, f));
        let far = cut(&parent, 22.0, 80.0);
        let hit = cut(&parent, 5.0, 4.0);
        for (frame, before) in frames.iter().zip(original) {
            for column in [false, true] {
                let mut read = StockReadTiles::for_snapshot(&parent).unwrap();
                assert!(read.plane(frame, domain, column));
                assert!(read.holds(&far));
                assert!(!read.holds(&hit));
            }
            for (stock, changed) in [(&far, false), (&hit, true)] {
                let rebuilt = DexelStock {
                    cache: Arc::new(StockCache::default()),
                    ..stock.clone()
                };
                let expected = answers(&rebuilt, frame);
                for (old, new) in before.iter().zip(&expected) {
                    assert_eq!(old != new, changed);
                }
                assert_eq!(answers(stock, frame), expected);
            }
        }
    }
}
