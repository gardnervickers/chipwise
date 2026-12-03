//! Section-plane stock for checking a proposed connection against the
//! same cut history and clearance margin as verification.

use crate::section::{Level, MoveKind, PathPoint, Point, bounds};

use super::{
    Frame, Lattice, Mask,
    grid::CELLS_PER_RADIUS,
    motion::{DEPTH_TOL, EPS, Motion},
    sample_count,
    verify::LINK_MARGIN_FRACTION,
};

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
        let (local, _) = frame.inputs(level, &[])?;
        let section = &local.section;
        let radius = local.tool_radius;
        let (low, high) = bounds(&section.stock_polylines)
            .or_else(|| bounds(&section.protected_polylines))
            .unwrap_or(([0.0; 2], [0.0; 2]));
        let lattice = Lattice::new(low, high, radius)?;
        let mut material = Mask::region(lattice, &section.removable_polylines);
        material.intersect(&Mask::region(lattice, &section.stock_polylines));
        material.subtract(&Mask::region(lattice, &section.protected_polylines));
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

    pub(crate) fn remaining_cells(&self) -> usize {
        self.material.count()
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

    pub(crate) fn remaining_area_mm2(&self) -> f64 {
        let pitch = self.radius * self.frame.mm_per_unit / CELLS_PER_RADIUS;
        self.material.count() as f64 * pitch * pitch
    }

    pub(crate) fn stamp(&mut self, from: PathPoint, to: PathPoint) {
        if !to.kind.is_cut_pass() && !to.kind.is_entry() {
            return;
        }
        let from = self.frame.local_path_point(from, self.depth);
        let to = self.frame.local_path_point(to, self.depth);
        let Some(motion) = Motion::new(0, &from, &to, self.frame.mm_per_unit.recip()) else {
            return;
        };
        let Some((start, end)) = motion.active_interval(0.0) else {
            return;
        };
        let lateral = motion.planar * (end - start);
        if to.kind == MoveKind::Plunge || lateral <= EPS {
            self.material.stamp(motion.point(end), self.radius);
        } else if let Ok(samples) = sample_count(lateral, self.radius / CELLS_PER_RADIUS) {
            for i in 0..=samples {
                let t = start + (end - start) * (i as f64 / samples as f64);
                self.material.stamp(motion.point(t), self.radius);
            }
        }
    }
}
