use std::collections::BTreeSet;

use haecceity::geom::{norm, sub};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::*;

pub(crate) fn fingerprint(
    kind: FeatureKind,
    subtype: &str,
    dimensions: &Dimensions,
    position: Option<Point>,
) -> String {
    let bytes = serde_json::to_vec(&(1, kind, subtype, dimensions, position))
        .expect("serializable feature");
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    pub before: Feature,
    pub after: Feature,
    pub fields: Vec<String>,
    pub match_method: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diff {
    pub schema_version: u32,
    pub before: String,
    pub after: String,
    pub added: Vec<Feature>,
    pub removed: Vec<Feature>,
    pub changed: Vec<Change>,
    pub unchanged: Vec<Feature>,
    pub bbox_delta: BoundingBox,
    pub volume_delta_mm3: Option<f64>,
    pub method: String,
}

fn changes(a: &Feature, b: &Feature) -> Vec<String> {
    let x = &a.dimensions;
    let y = &b.dimensions;
    let comparisons = [
        (
            "position",
            a.evidence.location.xyz_mm != b.evidence.location.xyz_mm,
        ),
        ("diameter", x.diameter_mm != y.diameter_mm),
        ("depth", x.depth_mm != y.depth_mm),
        ("radius", x.radius_mm != y.radius_mm),
        ("width", x.width_mm != y.width_mm),
        ("length", x.length_mm != y.length_mm),
        ("angle", x.angle_deg != y.angle_deg),
        ("surface_area", x.surface_area_mm2 != y.surface_area_mm2),
        ("axis", x.axis != y.axis),
        ("end", x.hole_end != y.hole_end),
        ("mouth", x.hole_mouth != y.hole_mouth),
        ("subtype", a.subtype != b.subtype),
    ];
    comparisons
        .into_iter()
        .filter(|(_, different)| *different)
        .map(|(field, _)| field.into())
        .collect()
}

fn separation(a: &Feature, b: &Feature) -> f64 {
    norm(sub(a.evidence.location.xyz_mm, b.evidence.location.xyz_mm))
}

fn span(f: &Feature) -> f64 {
    let d = &f.dimensions;
    [
        d.diameter_mm,
        d.width_mm,
        d.radius_mm.map(|r| 2.0 * r),
        d.depth_mm,
        d.length_mm,
    ]
    .into_iter()
    .flatten()
    .fold(0.0, f64::max)
}

fn unique_best(
    f: &Feature,
    choices: &BTreeSet<usize>,
    other: &[Feature],
    cost: impl Fn(&Feature, &Feature) -> Option<f64>,
) -> Option<usize> {
    let mut best = None;
    let mut best_cost = f64::INFINITY;
    for &i in choices {
        if let Some(score) = cost(f, &other[i]) {
            if score + 0.001 < best_cost {
                best = Some(i);
                best_cost = score;
            } else if (score - best_cost).abs() <= 0.001 {
                best = None;
            }
        }
    }
    best
}

fn exact_matches(
    a: &[Feature],
    b: &[Feature],
    old: &mut BTreeSet<usize>,
    new: &mut BTreeSet<usize>,
) -> Vec<Feature> {
    let mut matched = Vec::new();
    let mut keyed: std::collections::BTreeMap<&str, Vec<usize>> = std::collections::BTreeMap::new();
    for &i in new.iter().rev() {
        keyed
            .entry(&b[i].positioned_fingerprint)
            .or_default()
            .push(i);
    }
    old.retain(|&i| {
        if let Some(j) = keyed
            .get_mut(a[i].positioned_fingerprint.as_str())
            .and_then(Vec::pop)
        {
            matched.push(b[j].clone());
            new.remove(&j);
            false
        } else {
            true
        }
    });
    matched
}

/// Compare two import reports in the same part coordinate frame.
pub fn diff(before: &Report, after: &Report) -> Diff {
    let a = &before.features;
    let b = &after.features;
    let mut old: BTreeSet<_> = (0..a.len()).collect();
    let mut new: BTreeSet<_> = (0..b.len()).collect();
    let unchanged = exact_matches(a, b, &mut old, &mut new);
    let mut changed = Vec::new();
    let compatible = |x: &Feature, y: &Feature| x.kind == y.kind && x.subtype == y.subtype;
    for (stage, method) in [
        (0, "same_location"),
        (1, "same_rounded_geometry"),
        (2, "nearby_similar_geometry"),
    ] {
        let cost = |x: &Feature, y: &Feature| {
            if x.kind != y.kind {
                return None;
            }
            let dist = separation(x, y);
            let scale = span(x).max(span(y));
            match stage {
                0 if dist <= 0.05 => Some(dist),
                1 if x.geometry_fingerprint == y.geometry_fingerprint => Some(dist),
                2 if compatible(x, y)
                    && scale > 0.0
                    && dist <= (0.25 * scale).clamp(0.2, 8.0)
                    && (span(x) - span(y)).abs() <= 0.35 * scale =>
                {
                    Some(dist)
                }
                _ => None,
            }
        };
        let matches: Vec<_> = old
            .iter()
            .filter_map(|&i| {
                let j = unique_best(&a[i], &new, b, cost)?;
                (unique_best(&b[j], &old, a, cost) == Some(i)).then_some((i, j))
            })
            .collect();
        for (i, j) in matches {
            old.remove(&i);
            new.remove(&j);
            changed.push(Change {
                before: a[i].clone(),
                after: b[j].clone(),
                fields: changes(&a[i], &b[j]),
                match_method: method.into(),
            });
        }
    }
    let a_box = before.health.bbox;
    let b_box = after.health.bbox;
    Diff {
        schema_version: 1,
        before: before.source.clone(),
        after: after.source.clone(),
        added: new.into_iter().map(|i| b[i].clone()).collect(),
        removed: old.into_iter().map(|i| a[i].clone()).collect(),
        changed,
        unchanged,
        bbox_delta: BoundingBox {
            min_mm: sub(b_box.min_mm, a_box.min_mm).map(rounded),
            max_mm: sub(b_box.max_mm, a_box.max_mm).map(rounded),
            size_mm: sub(b_box.size_mm, a_box.size_mm).map(rounded),
        },
        volume_delta_mm3: after.health.volume_mm3.zip(before.health.volume_mm3).map(|(b, a)| rounded(b - a)),
        method: "Exact positioned geometry, then mutually nearest same-place, same-geometry or nearby similar features. Equally plausible pairs remain additions and removals.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(at: Point, faces: Vec<usize>) -> Feature {
        let dimensions = Dimensions {
            diameter_mm: Some(4.2),
            depth_mm: Some(12.0),
            ..Dimensions::default()
        };
        let kind = FeatureKind::Hole;
        let subtype = "flat";
        let evidence = Evidence::new(at, faces, Confidence::High, "test");
        let positioned_fingerprint =
            fingerprint(kind, subtype, &dimensions, Some(evidence.location.xyz_mm));
        Feature {
            kind,
            subtype: subtype.into(),
            id: positioned_fingerprint.clone(),
            positioned_fingerprint,
            geometry_fingerprint: fingerprint(kind, subtype, &dimensions, None),
            dimensions,
            approach_directions: vec![Direction::Top],
            evidence,
        }
    }

    #[test]
    fn fingerprint_ignores_face_renumbering() {
        let a = feature([0.0; 3], vec![3, 9, 10]);
        let b = feature([0.0; 3], vec![9, 11, 50]);
        let moved = feature([3.0, 1.0, 0.0], vec![3, 9, 10]);
        assert_ne!(a.evidence.location.face_ids, b.evidence.location.face_ids);
        assert_eq!(a.geometry_fingerprint, b.geometry_fingerprint);
        assert_eq!(a.positioned_fingerprint, b.positioned_fingerprint);
        assert_eq!(b.geometry_fingerprint, moved.geometry_fingerprint);
        assert_ne!(b.positioned_fingerprint, moved.positioned_fingerprint);
    }

    #[test]
    fn exact_match_consumes_duplicate_geometry_as_a_multiset() {
        let a = [feature([0.0; 3], vec![3]), feature([0.0; 3], vec![2])];
        let b = [feature([0.0; 3], vec![8])];
        let mut old = [0, 1].into_iter().collect();
        let mut new = [0].into_iter().collect();
        assert_eq!(exact_matches(&a, &b, &mut old, &mut new).len(), 1);
        assert_eq!(old.into_iter().collect::<Vec<_>>(), [1]);
        assert!(new.is_empty());
    }
}
