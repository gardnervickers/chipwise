//! Snapshot-level witnesses for questions whose complete ray footprint is known.

use super::{DexelStock, State};
use crate::{Grid2, PlaneFrame, Region, StockSnapshot, views::lift};
use chipwise_dexel::stock::planning::RayTileReads;
use chipwise_geom::{Aabb2, Aabb3, Point3, glam::DQuat};
use std::sync::{Arc, Weak};

/// The pages read from a dexel snapshot, and the immutable state they name.
/// A log never keeps a stock alive. If the recorded state was evicted, its
/// caller can verify the original answers on the candidate instead.
///
/// Besides pages, a read can depend on three whole-stock facts, each
/// checked only when one was read: whether any material is left, whether
/// the boundary stays in the stock's box, and whether the boundary is the
/// native contour (see [Self::boundary]).
#[derive(Clone)]
pub struct StockReadTiles {
    state: Weak<State>,
    reads: RayTileReads,
    /// The largest native pitch: how far a boundary cell reaches.
    pitch: f64,
    checks_empty: bool,
    checks_within: bool,
    checks_boundary: bool,
}

impl StockReadTiles {
    pub fn for_snapshot(stock: &dyn StockSnapshot) -> Option<Self> {
        let stock = DexelStock::behind(stock)?;
        Some(Self {
            state: Arc::downgrade(&stock.state),
            reads: RayTileReads::new(&stock.state.sim),
            pitch: stock.spacing().into_iter().fold(0.0, f64::max),
            checks_empty: false,
            checks_within: false,
            checks_boundary: false,
        })
    }

    /// The same snapshot with nothing read yet.
    pub fn unread(&self) -> Self {
        Self {
            state: self.state.clone(),
            reads: self.reads.unread(),
            pitch: self.pitch,
            checks_empty: false,
            checks_within: false,
            checks_boundary: false,
        }
    }

    /// Add what another footprint of the same snapshot read. False for a
    /// footprint of another snapshot.
    pub fn include(&mut self, other: &Self) -> bool {
        if !Weak::ptr_eq(&self.state, &other.state) || !self.reads.include(&other.reads) {
            return false;
        }
        self.checks_empty |= other.checks_empty;
        self.checks_within |= other.checks_within;
        self.checks_boundary |= other.checks_boundary;
        true
    }

    /// An answer that depends only on whether any material is left.
    pub fn emptiness(&mut self) -> bool {
        self.checks_empty = true;
        true
    }

    /// The box of a snapshot with material whose boundary stays inside it:
    /// the box, which [Self::holds] compares, and those two facts.
    pub fn box_within(&mut self) -> bool {
        self.checks_empty = true;
        self.checks_within = true;
        true
    }

    /// Every boundary triangle whose closed box meets `bounds`, in mesh
    /// order. On the native contour that is a function of the cells meeting
    /// `bounds`, which their corner samples a pitch beyond fix, and those
    /// the rays through them (`PlanningStock::native_boundary_triangles`).
    /// Vertices are rounded to f32 from the cell edges they lie on, so the
    /// footprint adds half a pitch and that rounding on top. [Self::holds]
    /// then requires both stocks' boundaries to be native contours.
    pub fn boundary(&mut self, bounds: Aabb3) -> bool {
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return false;
        }
        let scale = bounds.min.abs().max(bounds.max.abs()).max_element() + 2.0 * self.pitch + 1.0;
        let pad = Point3::splat(1.5 * self.pitch + scale * f64::from(f32::EPSILON));
        self.checks_boundary = true;
        self.reads
            .include_box((bounds.min - pad).to_array(), (bounds.max + pad).to_array())
    }

    /// The nearest boundary point to `point` was `nearest`. Any triangle
    /// that could be as near, or nearer, meets the closed cube around
    /// `point` reaching that far, rounded out; ties among them go to the
    /// earliest in mesh order. The rest of the boundary is farther away.
    pub fn nearest(&mut self, point: Point3, nearest: Point3) -> bool {
        let distance = (point - nearest).length();
        let reach = distance + 1e-9 * (1.0 + distance + point.abs().max_element());
        reach.is_finite()
            && self.boundary(Aabb3 {
                min: point - Point3::splat(reach),
                max: point + Point3::splat(reach),
            })
    }

    /// [crate::StockModel::exterior_radius] with the default proof: the
    /// gap to the stock's box, which [Self::holds] compares, and closed box
    /// probes no larger than the cube of `distance` plus its padding.
    pub fn exterior(&mut self, point: Point3, distance: f64) -> bool {
        let pad = (point.abs().max_element() + distance) * 16.0 * f64::EPSILON;
        let reach = Point3::splat(distance + pad);
        self.checks_empty = true;
        let cube = crate::probe::closed_box_bounds(Aabb3 {
            min: point - reach,
            max: point + reach,
        });
        self.reads
            .include_box(cube.min.to_array(), cube.max.to_array())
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

    /// The whole-stock facts are checked after the pages, since a boundary
    /// read contours whatever slabs either stock has not kept.
    pub fn holds(&self, candidate: &dyn StockSnapshot) -> bool {
        let Some((recorded, stock)) = self.state.upgrade().zip(DexelStock::behind(candidate))
        else {
            return false;
        };
        let box_bits =
            |bounds: Aabb3| [bounds.min, bounds.max].map(|p| p.to_array().map(f64::to_bits));
        recorded.blank == stock.state.blank
            && recorded.mesh_blank == stock.state.mesh_blank
            && box_bits(recorded.bounds) == box_bits(stock.state.bounds)
            && (!self.checks_empty || recorded.sim.is_empty() == stock.state.sim.is_empty())
            && self
                .reads
                .unchanged_between(&recorded.sim, &stock.state.sim)
            && (!self.checks_within || stock.state.sim.boundary_within_grid())
            && (!self.checks_boundary
                || (recorded.sim.native_boundary_triangles().is_some()
                    && stock.state.sim.native_boundary_triangles().is_some()))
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

    /// Distance questions hold by the pages near them, on box and round
    /// blanks alike, wherever else the boundary changed and however its
    /// triangles were renumbered, including a nearest point tied between
    /// two walls. Every verdict is checked against the candidate's own
    /// answers, and no footprint holds where they differ.
    #[test]
    fn distance_reads_hold_by_nearby_pages_only_on_the_native_contour() {
        use crate::{FrozenSourceLog, SourceLog, StockDistance, StockError, StockModel};
        use chipwise_contact::DistanceSource;
        use chipwise_geom::{BoundaryBudget, Bvh};

        let tools = table(&[("flat", flat(0.875, 14.0))]);
        let cut = |stock: &DexelStock, x: f64, y: f64| {
            let slot = path(
                "through slot",
                "flat",
                vec![lines(Unit3::Z, &[p(x, y, -1.0), p(x, y + 3.0, -1.0)])],
            );
            commit(stock, &slot, &tools)
        };
        let ask = |source: &StockDistance<'_>, at: Point3| {
            source.bounds();
            source.round_enclosure();
            source.cylinder_support(at, Unit3::Z);
            source.contains(at);
            source.contains_batch(&[at, at + p(0.0, 0.0, 3.0)]);
            source.outside_radius(at, 2.0);
            source.nearest_boundary(at);
            source.nearest_boundary_batch(&[at, at + p(0.0, 1.0, 2.0)]);
            let reach = Point3::splat(1.5);
            let near = Aabb3 {
                min: at - reach,
                max: at + reach,
            };
            source.boundary_candidates(&near, &mut |_| {}).unwrap();
        };
        let record = |stock: &DexelStock, at: Point3| {
            let log = SourceLog::default().with_tiles(StockReadTiles::for_snapshot(stock).unwrap());
            ask(&stock.logged_distance_source(log.clone()).unwrap(), at);
            log.freeze().unwrap()
        };
        // The candidate's own answers to the recorded questions.
        let answers = |log: &FrozenSourceLog, stock: &DexelStock| {
            log.holds(&stock.distance_source().unwrap())
        };
        let triangles = |stock: &DexelStock| stock.mesh().unwrap().unwrap().triangles().len();

        // Blank, slot X, far X, and a height inside the slot. Every Y ray
        // crosses both slots' Y, so the two are apart in X by ray pages.
        let cases = [
            (
                StockBlank::Box(bounds(Point3::ZERO, p(36.0, 96.0, 10.0))),
                8.0,
                28.0,
                5.0,
            ),
            (
                StockBlank::Cylinder {
                    start: p(18.0, 0.0, 6.0),
                    end: p(18.0, 96.0, 6.0),
                    radius: 6.0,
                },
                15.0,
                21.0,
                6.0,
            ),
        ];
        for (shape, x, far, z) in cases {
            let blank = DexelStock::new(shape, settings(0.5)).unwrap();
            let recorded = cut(&blank, x, 80.0);
            let at = p(x, 81.5, z);
            // Both slot walls are nearest: the boundary's order breaks the tie.
            let mesh = recorded.mesh().unwrap().unwrap();
            let bvh = Bvh::new(&mesh);
            let hits: Vec<_> = (0..mesh.triangles().len() as u32)
                .filter_map(|t| bvh.closest_point_on_triangle(at, t))
                .collect();
            let nearest = hits
                .iter()
                .map(|hit| hit.distance)
                .fold(f64::INFINITY, f64::min);
            let tied: std::collections::BTreeSet<_> = hits
                .iter()
                .filter(|hit| hit.distance == nearest)
                .map(|hit| hit.point.to_array().map(f64::to_bits))
                .collect();
            assert!(tied.len() >= 2, "{tied:?}");

            let log = record(&recorded, at);
            let tiles = log.tiles().expect("every answer has a footprint");
            // Earlier in each layer's scan, so every triangle near the
            // questions is renumbered.
            let far_cut = cut(&recorded, far, 10.0);
            assert!(triangles(&far_cut) > triangles(&recorded));
            let branch = cut(&cut(&blank, far, 10.0), x, 80.0);
            let wider = cut(&recorded, x + 1.0, 80.0);
            for (candidate, held) in [
                (&recorded, true),
                (&far_cut, true),
                (&branch, true),
                (&wider, false),
            ] {
                assert_eq!(answers(&log, candidate), held);
                assert_eq!(tiles.holds(candidate), held);
            }

            // Between the slots an uncut box blank has the same pages, but
            // its boundary is the faced box, not the native contour, and
            // the triangles of its top face near the questions differ.
            if matches!(shape, StockBlank::Box(_)) {
                let top = record(&recorded, p(18.0, 40.0, 11.0));
                let top_tiles = top.tiles().unwrap();
                assert!(top_tiles.holds(&far_cut) && answers(&top, &far_cut));
                assert!(!answers(&top, &blank));
                assert!(!top_tiles.holds(&blank));
            }

            // A boundary that could not be built gives no footprint.
            let failed = cut(&blank, x, 80.0);
            let budget = BoundaryBudget::Triangles { limit: 7 };
            failed
                .cache()
                .unwrap()
                .clearance
                .mesh
                .ready
                .set(Err(StockError::BoundaryBudget(budget)))
                .unwrap();
            let log =
                SourceLog::default().with_tiles(StockReadTiles::for_snapshot(&failed).unwrap());
            failed
                .logged_distance_source(log.clone())
                .unwrap()
                .nearest_boundary(at);
            assert!(log.freeze().unwrap().tiles().is_none());
        }
    }
}
