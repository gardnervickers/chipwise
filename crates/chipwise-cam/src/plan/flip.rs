//! Opposite-side work inferred from the default primary setup geometry.

use super::{FlipDetection, Frame, LEVEL_EPS, Tri, bounds, box_corners, opposite_of, r};
use crate::Bounds;
use crate::spec::targets as strategy_targets;
use chipwise_part_insight::{Direction, DirectionCoverage, sampled_face_access};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize)]
pub(crate) struct FlipCandidate {
    pub(super) primary_setup: String,
    pub(super) side: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) lower_profile: Option<LowerProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) bottom: Option<BottomStock>,
    pub(super) underside_faces: Vec<usize>,
    underside_features: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct LowerProfile {
    pub(super) face_ids: Vec<usize>,
    /// Z interval in the primary setup, from part bottom to the side-cut limit.
    pub(super) primary_z_mm: [f64; 2],
}

#[derive(Deserialize, Serialize)]
pub(super) struct BottomStock {
    pub(super) face_ids: Vec<usize>,
    pub(super) allowance_mm: f64,
    /// Thickness below the exterior cut, including any bottom allowance.
    pub(super) holding_web_mm: f64,
}

impl FlipCandidate {
    pub(crate) fn readiness_note(&self) -> Value {
        let mut work = Vec::new();
        if self.lower_profile.is_some() {
            work.push("the lower outside profile");
        }
        if let Some(bottom) = &self.bottom {
            if bottom.allowance_mm > 0. {
                work.push("the bottom stock allowance");
            }
            if bottom.holding_web_mm > 0. {
                work.push("the holding web");
            }
        }
        if !self.underside_faces.is_empty() {
            work.push("underside geometry");
        }
        json!({
            "kind":"flip_needed", "severity":"note",
            "text":format!("The default plan may leave {}. Review a {} setup to finish this work.", work.join(", "), self.side),
            "target":{"setup":self.primary_setup, "oppositeSide":self.side},
        })
    }
}

pub(super) fn detect(
    primary: &Value,
    frame: &Frame,
    part: Bounds,
    mesh: &Value,
    triangles: &[Tri],
    features: &[Value],
    options: FlipDetection,
) -> Option<FlipCandidate> {
    let primary_side = primary["side"].as_str()?;
    let opposite = opposite_of(primary_side);
    let ranges = mesh["faces"].as_array()?;
    let faces = ranges
        .iter()
        .map(|range| {
            let start = range[0].as_u64()? as usize;
            let len = range[1].as_u64()? as usize;
            triangles.get(start..start.checked_add(len)?)
        })
        .collect::<Option<Vec<_>>>()?;
    // The standard offsets on a rectangular blank describe stock preparation.
    // Every part face is already on the blank's envelope, so the nominal vise
    // limit alone isn't evidence for a second machining setup.
    if faces.iter().flat_map(|face| face.iter()).all(|triangle| {
        (0..3).any(|axis| {
            [part.min[axis], part.max[axis]].into_iter().any(|bound| {
                triangle
                    .iter()
                    .all(|p| (p[axis] - bound).abs() <= LEVEL_EPS)
            })
        })
    }) {
        return None;
    }
    let [primary_access, opposite_access] = sampled_face_access(
        &faces,
        [direction(primary_side)?, direction(opposite)?],
        mesh["deflection_mm"].as_f64().unwrap_or(0.04),
    );
    let primary_visible = visible_faces(&primary_access);
    let opposite_visible = visible_faces(&opposite_access);
    let (part_lo, part_hi) = bounds(&box_corners(part.min, part.max).map(|p| frame.point(p)));
    let stock_bottom = frame.stock.0[2];
    let part_bottom = part_lo[2];
    let tolerance = options.tolerance_mm.max(LEVEL_EPS);
    let vise_limit = options.vise_side_height_mm.map(|h| stock_bottom + h);
    let (bottom_faces, underside_faces): (Vec<_>, Vec<_>) = opposite_visible
        .difference(&primary_visible)
        .copied()
        .partition(|&id| {
            faces[id]
                .iter()
                .flatten()
                .all(|&p| (frame.point(p)[2] - part_bottom).abs() <= LEVEL_EPS)
        });

    let operations = primary["operations"].as_array()?;
    let profile = operations.iter().find(|op| {
        op["kind"] == strategy_targets::OUTSIDE_PROFILE
            || op["kind"] == strategy_targets::WALL_FINISH && op["needs_roughing"] == true
    });
    let lower_profile = profile.and_then(|profile| {
        let floor = profile["floor_z"].as_f64()?;
        let limit = vise_limit.map_or(floor, |limit| floor.max(limit));
        if limit - part_bottom <= tolerance {
            return None;
        }
        let face_ids = profile
            .get("faces")
            .or_else(|| profile.get("target_faces"))?
            .as_array()?
            .iter()
            .filter_map(|id| Some(id.as_u64()? as usize))
            .filter(|id| opposite_visible.contains(id))
            .filter(|&id| {
                let low = faces[id]
                    .iter()
                    .flatten()
                    .map(|&p| frame.point(p)[2])
                    .fold(f64::INFINITY, f64::min);
                low < limit - tolerance
            })
            .collect::<Vec<_>>();
        (!face_ids.is_empty()).then_some(LowerProfile {
            face_ids,
            primary_z_mm: [r(part_bottom), r(limit)],
        })
    });

    let side_stock = (0..2).any(|axis| {
        part_lo[axis] - frame.stock.0[axis] > tolerance
            || frame.stock.1[axis] - part_hi[axis] > tolerance
    });
    let exterior = profile.or_else(|| {
        side_stock
            .then(|| {
                operations
                    .iter()
                    .find(|op| op["kind"] == strategy_targets::ROUGHING)
            })
            .flatten()
    });
    let exterior_floor = exterior.and_then(|op| op["floor_z"].as_f64());
    let web = exterior_floor.map_or(0., |z| {
        vise_limit.map_or(z, |limit| z.max(limit)) - stock_bottom
    });
    let allowance = part_bottom - stock_bottom;
    let bottom = (!bottom_faces.is_empty() && (allowance > tolerance || web > tolerance))
        .then_some(BottomStock {
            face_ids: bottom_faces,
            allowance_mm: if allowance > tolerance {
                r(allowance)
            } else {
                0.
            },
            holding_web_mm: if web > tolerance { r(web) } else { 0. },
        });
    if lower_profile.is_none() && bottom.is_none() && underside_faces.is_empty() {
        return None;
    }
    let underside_features = features
        .iter()
        .filter(|feature| {
            feature["faces"].as_array().is_some_and(|ids| {
                ids.iter()
                    .filter_map(Value::as_u64)
                    .any(|id| underside_faces.binary_search(&(id as usize)).is_ok())
            })
        })
        .filter_map(|feature| feature["id"].as_str().map(str::to_owned))
        .collect();
    Some(FlipCandidate {
        primary_setup: primary["id"].as_str()?.to_owned(),
        side: opposite.into(),
        lower_profile,
        bottom,
        underside_faces,
        underside_features,
    })
}

fn visible_faces(coverage: &DirectionCoverage) -> BTreeSet<usize> {
    coverage
        .reachable_face_ids
        .iter()
        .chain(&coverage.partially_reachable_face_ids)
        .copied()
        .collect()
}

fn direction(side: &str) -> Option<Direction> {
    Some(match side {
        "top" => Direction::Top,
        "bottom" => Direction::Bottom,
        "right" => Direction::Right,
        "left" => Direction::Left,
        "back" => Direction::Back,
        "front" => Direction::Front,
        _ => return None,
    })
}
