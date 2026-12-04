//! Admit live stock along a supplemental floor's certified open approach.
use serde::Serialize;

use crate::{
    clearance::{ClearedColumns, admit_open_floor_stock},
    eval::TravelDomain,
    section::{EdgeKind, Level, Point},
    tolerance::POSTED_TOLERANCE_MM,
};

#[derive(Debug, Serialize)]
pub(super) struct ExteriorApproach {
    station: Point,
    depth: f64,
    edge: [Point; 2],
}

pub(super) fn admit(level: &mut Level, stock: &ClearedColumns) -> Option<ExteriorApproach> {
    let plane = TravelDomain::new(&level.section, level.tool_radius);
    let radius = level.tool_radius;
    let approach = level
        .section
        .edges
        .iter()
        .filter(|edge| matches!(edge.kind, EdgeKind::Open))
        .flat_map(|edge| edge.points.windows(2))
        .find_map(|edge| {
            let [a, b] = [edge[0], edge[1]];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let length = dx.hypot(dy);
            if length <= POSTED_TOLERANCE_MM {
                return None;
            }
            let probes = (length / radius).ceil() as usize;
            let stand_off = radius + radius / 120.0;
            (0..probes).find_map(|i| {
                // Outer and hole rings both leave removable material to
                // their left. Start on the air side of an open edge.
                let t = (i as f64 + 0.5) / probes as f64;
                let at = [
                    a[0] + t * dx + stand_off * dy / length,
                    a[1] + t * dy - stand_off * dx / length,
                ];
                (plane.legal(at, at) && stock.clear_arrival(at, level.depth)).then_some(
                    ExteriorApproach {
                        station: at,
                        depth: level.depth,
                        edge: [a, b],
                    },
                )
            })
        })?;
    // The exterior band remains live material until normal cuts remove it.
    // The planner is free to choose a different certified approach.
    admit_open_floor_stock(level, stock.model);
    Some(approach)
}
