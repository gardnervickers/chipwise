//! Section-plane stock for checking a proposed connection against the
//! same cut history and clearance margin as verification.

use crate::section::{Level, MoveKind, PathPoint, Point, bounds};

use super::{
    CELLS_PER_RADIUS, DEPTH_TOL, EPS, Frame, Lattice, Mask, frame::REFERENCE_RADIUS, lerp,
};

const LINK_MARGIN_FRACTION: f64 = 1.0 / 120.0;

#[derive(Clone)]
pub(crate) struct SectionTravelStock {
    frame: Frame,
    depth: f64,
    radius: f64,
    material: Mask,
}

impl SectionTravelStock {
    pub(crate) fn new(level: &Level, path: &[PathPoint]) -> Result<Self, String> {
        Self::with_frame(level, Frame::new(level, path)?)
    }

    pub(crate) fn with_frame(level: &Level, frame: Frame) -> Result<Self, String> {
        let stock = frame.rings(&level.section.stock_polylines);
        let protected = frame.rings(&level.section.protected_polylines);
        let removable = frame.rings(&level.section.removable_polylines);
        let radius = REFERENCE_RADIUS;
        let (low, high) = bounds(&stock)
            .or_else(|| bounds(&protected))
            .unwrap_or(([0.0; 2], [0.0; 2]));
        let lattice = Lattice::new(low, high, radius)?;
        let mut material = Mask::region(lattice, &removable);
        material.intersect(&Mask::region(lattice, &stock));
        material.subtract(&Mask::region(lattice, &protected));
        Ok(Self {
            frame,
            depth: level.depth,
            radius,
            material,
        })
    }

    pub(crate) fn at_plane(&self, z: f64) -> bool {
        (z - self.depth) / self.frame.mm_per_unit <= DEPTH_TOL
    }

    pub(crate) fn clear(&self, from: Point, to: Point) -> bool {
        self.clear_at(from, to, self.radius * (1.0 + LINK_MARGIN_FRACTION))
    }

    /// Check a fed floor chord against the section mask at the tool radius.
    /// A caller must also prove continuous scheduled-stock clearance at
    /// that radius. Cell-centre occupancy alone can miss sub-cell stock.
    pub(crate) fn fed_travel_clear_at_true_radius(&self, from: Point, to: Point) -> bool {
        self.clear_at(from, to, self.radius)
    }

    fn clear_at(&self, from: Point, to: Point, radius: f64) -> bool {
        !self
            .material
            .intersects_capsule(self.frame.local(from), self.frame.local(to), radius)
    }

    pub(crate) fn stamp(&mut self, from: PathPoint, to: PathPoint) {
        if !to.kind.is_cut_pass() && !to.kind.is_entry() {
            return;
        }
        let from = self.frame.local_path_point(from, self.depth);
        let to = self.frame.local_path_point(to, self.depth);
        let plane = DEPTH_TOL;
        let a = from.z_chart_depth;
        let b = to.z_chart_depth;
        let (start, end) = match (a <= plane, b <= plane) {
            (true, true) => (0.0, 1.0),
            (false, false) => return,
            (true, false) => (0.0, (plane - a) / (b - a)),
            (false, true) => ((plane - a) / (b - a), 1.0),
        };
        let planar = (to.x - from.x).hypot(to.y - from.y);
        if planar.hypot(b - a) <= EPS {
            return;
        }
        let lateral = planar * (end - start);
        if to.kind == MoveKind::Plunge || lateral <= EPS {
            self.material
                .stamp(lerp(from.xy(), to.xy(), end), self.radius);
        } else {
            let samples = (lateral / (self.radius / CELLS_PER_RADIUS)).ceil().max(1.0);
            if samples <= 1_000_000.0 {
                let samples = samples as usize;
                for i in 0..=samples {
                    let t = start + (end - start) * (i as f64 / samples as f64);
                    self.material
                        .stamp(lerp(from.xy(), to.xy(), t), self.radius);
                }
            }
        }
    }
}
