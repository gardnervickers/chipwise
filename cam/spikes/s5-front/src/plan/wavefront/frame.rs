//! Resolve the signs of the lattice's principal axes from the section geometry.

use crate::section::{Point, Section, segments};

use super::super::geometry::{dot, scale, sub};

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) centre: Point,
    axes: [Point; 2],
    resolution: f64,
}

impl Frame {
    pub(super) fn canonical(
        section: &Section,
        centre: Point,
        axes: [Point; 2],
        radius: f64,
    ) -> Self {
        let [u, v] = axes;
        let signatures = |frame: Self| {
            [
                &section.centre_domain_polylines,
                &section.stock_polylines,
                &section.removable_polylines,
                &section.wall_offset_polylines,
                &section.protected_polylines,
            ]
            .map(|rings| {
                let mut edges = segments(rings)
                    .map(|(a, b)| {
                        let mut ends = [frame.key(a), frame.key(b)];
                        ends.sort_unstable();
                        ends
                    })
                    .collect::<Vec<_>>();
                edges.sort_unstable();
                edges
            })
        };
        let candidate = |axes| Self {
            centre,
            axes,
            resolution: radius * 1e-8,
        };
        let mut best = candidate(axes);
        let mut best_signature = signatures(best);
        for axes in [
            [scale(u, -1.0), v],
            [u, scale(v, -1.0)],
            [scale(u, -1.0), scale(v, -1.0)],
        ] {
            let frame = candidate(axes);
            let signature = signatures(frame);
            // Equal signatures reproduce the same section in either frame.
            if signature > best_signature {
                best = frame;
                best_signature = signature;
            }
        }
        best
    }

    pub(super) fn key(self, p: Point) -> [i64; 2] {
        let offset = sub(p, self.centre);
        self.axes
            .map(|axis| (dot(offset, axis) / self.resolution).round() as i64)
    }

    pub(super) fn primary(self) -> Point {
        self.axes[0]
    }

    pub(super) fn tolerance(self) -> f64 {
        self.resolution
    }

    pub(super) fn point_key(self, points: &[Point]) -> Vec<[i64; 2]> {
        let mut key: Vec<_> = points.iter().map(|&p| self.key(p)).collect();
        key.sort_unstable();
        key
    }
}
