use std::collections::BTreeSet;

use crate::features::Face;
use crate::model::*;

pub(crate) fn plan(
    features: &[Feature],
    faces: &[Face],
    bbox: BoundingBox,
    reach: &Reachability,
) -> SetupPlan {
    let covers = |d: Direction| -> Vec<String> {
        features
            .iter()
            .filter(|f| f.approach_directions.contains(&d))
            .map(|f| f.id.clone())
            .collect()
    };
    let important = |f: &&Feature| {
        !matches!(
            f.kind,
            FeatureKind::Corner | FeatureKind::FloorFillet | FeatureKind::Chamfer
        )
    };
    let count = features.iter().filter(important).count().max(1) as f64;
    let mut ranks: Vec<_> = reach
        .directions
        .iter()
        .map(|coverage| {
            let d = coverage.direction;
            let axis = d.axis();
            let opposite_level = if d.sign() > 0.0 {
                bbox.min_mm[axis]
            } else {
                bbox.max_mm[axis]
            };
            let support: Vec<_> = faces
                .iter()
                .filter(|f| {
                    f.kind == "plane"
                        && f.direction.and_then(Direction::aligned) == Some(d.opposite())
                        && (f.centroid[axis] - opposite_level).abs() <= 0.01
                })
                .collect();
            let footprint: f64 = (0..3)
                .filter(|&i| i != axis)
                .map(|i| bbox.size_mm[i])
                .product();
            let flat_support = if footprint > 0.0 {
                (100.0 * support.iter().map(|f| f.area).sum::<f64>() / footprint).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let n = features
                .iter()
                .filter(important)
                .filter(|f| f.approach_directions.contains(&d))
                .count();
            let score =
                0.45 * coverage.reachable_percent + 0.20 * flat_support + 35.0 * n as f64 / count;
            RankedDirection {
                direction: d,
                score: rounded(score),
                reachable_percent: coverage.reachable_percent,
                flat_support_percent: rounded(flat_support),
                feature_count: n,
                support_face_ids: support.iter().map(|f| f.id).collect(),
            }
        })
        .collect();
    ranks.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.direction.cmp(&b.direction))
    });
    let first_rank = &ranks[0];
    let direction = first_rank.direction;
    let first_ids = covers(direction);
    let coverage = |d| reach.directions.iter().find(|s| s.direction == d).unwrap();
    let first_faces = coverage(direction).reachable_face_ids.clone();
    let first = Setup {
        direction,
        covers_feature_ids: first_ids.clone(),
        covers_face_ids: first_faces.clone(),
        reason: format!(
            "Start from {} with {:.1}% of the surface in reach and {:.1}% flat support on the opposite face.",
            direction.label(),
            first_rank.reachable_percent,
            first_rank.flat_support_percent
        ),
    };
    let new_primary = |d: Direction| {
        features
            .iter()
            .filter(important)
            .filter(|f| f.approach_directions.contains(&d) && !first_ids.contains(&f.id))
            .count()
    };
    let second_dir = ranks
        .iter()
        .filter(|r| r.direction != direction)
        .map(|r| (r.direction, new_primary(r.direction)))
        .filter(|(_, n)| *n > 0)
        .max_by_key(|&(dir, n)| (n, dir == direction.opposite(), std::cmp::Reverse(dir)));
    let second = second_dir.map(|(d, n)| {
        let flip = d == direction.opposite();
        Setup {
            direction: d,
            covers_feature_ids: covers(d)
                .into_iter()
                .filter(|id| !first_ids.contains(id))
                .collect(),
            covers_face_ids: coverage(d)
                .reachable_face_ids
                .iter()
                .copied()
                .filter(|id| !first_faces.contains(id))
                .collect(),
            reason: format!(
                "{} to {} to reach {n} more features.",
                if flip { "Flip" } else { "Reorient" },
                d.label()
            ),
        }
    });
    let covered: BTreeSet<_> = first
        .covers_feature_ids
        .iter()
        .chain(second.iter().flat_map(|s| &s.covers_feature_ids))
        .collect();
    let remaining_feature_ids = features
        .iter()
        .filter(important)
        .filter(|f| !covered.contains(&f.id))
        .map(|f| f.id.clone())
        .collect();
    let support_faces = first_rank.support_face_ids.clone();
    SetupPlan {
        flip_needed: second
            .as_ref()
            .is_some_and(|s| s.direction == direction.opposite()),
        first,
        second,
        ranked_directions: ranks,
        remaining_feature_ids,
        evidence: Evidence::new(
            bbox.min_mm,
            support_faces,
            Confidence::Low,
            "Score uses 45% visible surface, 20% flat support footprint, and 35% accessible primary feature count. Reorientation targets remaining features.",
        ),
    }
}
