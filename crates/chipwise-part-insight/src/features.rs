use std::collections::{BTreeMap, BTreeSet};

use haecceity::geom::{Surface, add, dot, norm, scale, sub};
use serde::Deserialize;
use serde_json::Value;
use specify_core::part::LoadedPart;

use crate::diff::fingerprint;
use crate::model::*;

mod corners;

#[derive(Deserialize)]
pub(crate) struct Face {
    pub id: usize,
    pub kind: String,
    pub centroid: Point,
    pub area: f64,
    pub direction: Option<Point>,
    pub radius: Option<f64>,
}

#[derive(Deserialize)]
pub(crate) struct Recognized {
    pub family: String,
    pub faces: Vec<usize>,
    pub record: Value,
}

#[derive(Default, Deserialize)]
pub(crate) struct Analysis {
    pub faces: Vec<Face>,
    pub features: Vec<Recognized>,
    #[serde(default)]
    pub existing: Vec<Value>,
}

pub(crate) struct Inventory {
    pub features: Vec<Feature>,
    pub holes: Vec<HoleGroup>,
    pub corners: Corners,
    pub floors: BTreeSet<usize>,
    pub deepest: Option<DeepestPocket>,
    pub sharp_corner_count: usize,
    pub sharp_recesses: BTreeSet<String>,
}

fn numeric(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)?
        .as_f64()
        .filter(|n| n.is_finite())
        .map(rounded)
}

fn point(value: &Value) -> Option<Point> {
    let a = value.as_array()?;
    let p = [
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
    ];
    p.iter().all(|v| v.is_finite()).then_some(p)
}

fn axis_letter(value: &Value) -> Option<usize> {
    ["x", "y", "z"]
        .iter()
        .position(|&letter| value.as_str() == Some(letter))
}

fn axis_vector(value: &Value) -> Option<Point> {
    axis_letter(value)
        .map(|i| {
            let mut vector = [0.0; 3];
            vector[i] = 1.0;
            vector
        })
        .or_else(|| point(value))
}

fn direction(axis: usize, sign: f64) -> Direction {
    Direction::ALL
        .into_iter()
        .find(|dir| dir.axis() == axis && dir.sign() == sign)
        .unwrap()
}

fn feature(
    kind: FeatureKind,
    subtype: &str,
    dimensions: Dimensions,
    directions: Vec<Direction>,
    evidence: Evidence,
) -> Feature {
    let geometry_fingerprint = fingerprint(kind, subtype, &dimensions, None);
    let positioned_fingerprint =
        fingerprint(kind, subtype, &dimensions, Some(evidence.location.xyz_mm));
    Feature {
        id: positioned_fingerprint.clone(),
        kind,
        subtype: subtype.into(),
        geometry_fingerprint,
        positioned_fingerprint,
        dimensions,
        approach_directions: directions,
        evidence,
    }
}

fn face_points(loaded: &LoadedPart, face: usize) -> impl Iterator<Item = Point> + '_ {
    loaded.part.faces[face].loops.iter().flat_map(|l| {
        l.edges
            .iter()
            .flat_map(|&(edge, _)| loaded.part.edges[edge].samples.iter().copied())
    })
}

fn projected_span(loaded: &LoadedPart, face: usize, axis: Point) -> (f64, f64) {
    face_points(loaded, face)
        .map(|p| dot(p, axis))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p), hi.max(p))
        })
}

fn through_directions(dir: Option<Direction>, through: bool) -> Vec<Direction> {
    let mut dirs: Vec<_> = dir.into_iter().collect();
    if through && let Some(dir) = dir {
        dirs.push(dir.opposite());
        dirs.sort();
    }
    dirs
}

fn read_recess(raw: &Recognized) -> Option<Feature> {
    let r = &raw.record;
    let w = axis_letter(&r["width_axis"])?;
    let l = axis_letter(&r["long_axis"])?;
    if w == l {
        return None;
    }
    let axis = 3 - w - l;
    let dlo = numeric(r, "d_lo")?;
    let dhi = numeric(r, "d_hi")?;
    let sign = numeric(r, "open_sign").unwrap_or(1.0).signum();
    let dir = direction(axis, sign);
    let width = numeric(r, "width")?;
    let length = numeric(r, "length").unwrap_or(numeric(r, "hi")? - numeric(r, "lo")?);
    let depth = numeric(r, "depth").unwrap_or(dhi - dlo);
    let end_radius = numeric(r, "end_radius");
    let radius = numeric(r, "corner_radius").or(end_radius);
    let slot = raw.family != "pockets" || (end_radius.is_some() && length >= 2.0 * width);
    let mut opening = [0.0; 3];
    opening[w] = numeric(r, "w_center")?;
    opening[l] = (numeric(r, "lo")? + numeric(r, "hi")?) / 2.0;
    opening[axis] = if sign > 0.0 { dhi } else { dlo };
    Some(feature(
        if slot {
            FeatureKind::Slot
        } else {
            FeatureKind::Pocket
        },
        if r["rectangular_boundary"] == true {
            "square_corners"
        } else if raw.family == "slots" {
            "through_slot"
        } else if slot {
            "floored_slot"
        } else {
            "prismatic"
        },
        Dimensions {
            width_mm: Some(width),
            length_mm: Some(rounded(length)),
            depth_mm: Some(rounded(depth)),
            radius_mm: radius,
            axis: Some(dir.vector()),
            ..Dimensions::default()
        },
        through_directions(Some(dir), raw.family == "slots"),
        Evidence::new(
            opening,
            raw.faces.clone(),
            Confidence::High,
            "Specify-core recess recognition and wall spans.",
        ),
    ))
}

fn floor_for(loaded: &LoadedPart, analysis: &Analysis, f: &Feature) -> Option<usize> {
    let dir = *f.approach_directions.first()?;
    let level = f.evidence.location.xyz_mm[dir.axis()] - f.dimensions.depth_mm? * dir.sign();
    f.evidence
        .location
        .face_ids
        .iter()
        .flat_map(|&id| loaded.part.neighbours(id))
        .filter_map(|id| analysis.faces.get(id))
        .filter(|face| {
            face.kind == "plane"
                && face.direction.and_then(Direction::aligned) == Some(dir)
                && (face.centroid[dir.axis()] - level).abs() <= 0.025
        })
        .max_by(|a, b| a.area.total_cmp(&b.area))
        .map(|face| face.id)
}

fn inferred_pocket(
    loaded: &LoadedPart,
    analysis: &Analysis,
    face: &Face,
    corner_inputs: &BTreeMap<usize, (f64, Point, Point)>,
) -> Option<(Feature, BTreeSet<usize>)> {
    let dir = Direction::aligned(face.direction?)?;
    let axis = dir.vector();
    let level = dot(face.centroid, axis);
    let outer = loaded.part.outer_loop(face.id)?;
    let wall_rises = |wall: usize| {
        let surface = &analysis.faces[wall];
        if surface.kind == "plane"
            && surface
                .direction
                .is_some_and(|n| dot(n, axis).abs() > 0.9999)
        {
            return false;
        }
        let (lo, hi) = projected_span(loaded, wall, axis);
        lo >= level - 0.025 && hi > level + 0.025
    };
    let mut boundary = BTreeSet::new();
    let mut uncovered = 0;
    let edges = &loaded.part.faces[face.id].loops[outer].edges;
    for &(edge, _) in edges {
        let mut covered = false;
        for &neighbour in &loaded.part.edge_faces()[edge] {
            if neighbour != face.id && wall_rises(neighbour) {
                boundary.insert(neighbour);
                covered = true;
            }
        }
        if !covered {
            uncovered += 1;
        }
    }
    // Restrict the fallback to fully enclosed floors. One-sided shoulders and the
    // outside of a boss have downward-running neighbours and fail this test.
    if uncovered != 0 || boundary.is_empty() {
        return None;
    }
    let initial = boundary.clone();
    for blend in initial {
        if matches!(loaded.part.faces[blend].surface, Surface::Plane { .. })
            || corner_inputs
                .get(&blend)
                .is_some_and(|(_, run, _)| dot(*run, axis).abs() > 0.95)
        {
            continue;
        }
        for neighbour in loaded.part.neighbours(blend) {
            if neighbour != face.id && wall_rises(neighbour) {
                boundary.insert(neighbour);
            }
        }
    }
    let high = boundary
        .iter()
        .map(|&id| projected_span(loaded, id, axis).1)
        .fold(f64::NEG_INFINITY, f64::max);
    let points: Vec<_> = boundary
        .iter()
        .flat_map(|&id| face_points(loaded, id))
        .filter(|&p| (dot(p, axis) - high).abs() < 0.025)
        .collect();
    if points.is_empty() {
        return None;
    }
    let mut min = points[0];
    let mut max = points[0];
    for p in points {
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    let mut widths: Vec<_> = (0..3)
        .filter(|&i| i != dir.axis())
        .map(|i| max[i] - min[i])
        .collect();
    widths.sort_by(f64::total_cmp);
    if widths[0] <= 0.025 {
        return None;
    }
    let radius = boundary
        .iter()
        .filter_map(|&id| match loaded.part.faces[id].surface {
            Surface::Cylinder { frame, radius } if dot(frame.z, axis).abs() > 0.999 => Some(radius),
            Surface::Cone { frame, .. } if dot(frame.z, axis).abs() > 0.999 => {
                face_points(loaded, id)
                    .map(|p| {
                        let v = sub(p, frame.origin);
                        norm(sub(v, scale(frame.z, dot(v, frame.z))))
                    })
                    .filter(|&r| r > 0.0)
                    .min_by(f64::total_cmp)
            }
            _ => None,
        })
        .min_by(f64::total_cmp)
        .map(rounded);
    let drafted = boundary
        .iter()
        .any(|&id| matches!(loaded.part.faces[id].surface, Surface::Cone { .. }));
    let mut opening = scale(add(min, max), 0.5);
    opening[dir.axis()] = high * dir.sign();
    let mut faces: Vec<_> = boundary.iter().copied().collect();
    faces.push(face.id);
    Some((
        feature(
            FeatureKind::Pocket,
            if drafted { "drafted" } else { "enclosed_floor" },
            Dimensions {
                width_mm: Some(rounded(widths[0])),
                length_mm: Some(rounded(widths[1])),
                depth_mm: Some(rounded(high - level)),
                radius_mm: radius,
                axis: Some(axis),
                ..Dimensions::default()
            },
            vec![dir],
            Evidence::new(
                opening,
                faces,
                Confidence::Medium,
                "Rising faces around a planar floor; opening width is the smaller principal rim span.",
            ),
        ),
        boundary,
    ))
}

#[derive(Clone)]
struct Bore {
    feature: Feature,
    thread: Option<ThreadGuess>,
    hint: Option<String>,
    circular_pocket: bool,
}

fn hole_mouth(raw: &Value, kind: MouthKind) -> Option<HoleMouth> {
    Some(HoleMouth {
        kind,
        diameter_mm: numeric(
            raw,
            if kind == MouthKind::Countersink {
                "major_diameter"
            } else {
                "diameter"
            },
        )?,
        depth_mm: numeric(raw, "depth")?,
        included_angle_deg: numeric(raw, "included_angle"),
    })
}

fn read_hole(loaded: &LoadedPart, analysis: &Analysis, raw: &Recognized) -> Option<Bore> {
    let r = &raw.record;
    let axis = point(&r["axis"])?;
    let opening = point(&r["location"])?;
    let diameter = numeric(r, "diameter")?;
    let depth = numeric(r, "depth")?;
    let end = match r["bottom"].as_str() {
        Some("through") => HoleEnd::Through,
        Some("flat" | "drill_point") => HoleEnd::Blind,
        _ => HoleEnd::Unknown,
    };
    let mut mouths = Vec::new();
    let mut ids = raw.faces.clone();
    if let Some(steps) = r["outer_steps"].as_array() {
        mouths.extend(
            steps
                .iter()
                .filter_map(|step| hole_mouth(step, MouthKind::Counterbore)),
        );
    }
    for (key, kind) in [
        ("cbore", MouthKind::Counterbore),
        ("spotface", MouthKind::Spotface),
        ("csink", MouthKind::Countersink),
    ] {
        mouths.extend(hole_mouth(&r[key], kind));
    }
    if !mouths.iter().any(|m| m.kind == MouthKind::Countersink) {
        for countersink in analysis
            .features
            .iter()
            .filter(|s| s.family == "countersinks")
        {
            let s = &countersink.record;
            let Some(seat) = hole_mouth(s, MouthKind::Countersink) else {
                continue;
            };
            let (Some(at), Some(dir)) = (point(&s["location"]), point(&s["axis"])) else {
                continue;
            };
            let inset: f64 = mouths.iter().map(|m| m.depth_mm).sum();
            let base = add(at, scale(dir, seat.depth_mm));
            let seats_at_entry = norm(sub(base, add(opening, scale(axis, inset)))) < 0.1;
            let seats_at_exit = end == HoleEnd::Through
                && norm(sub(base, add(opening, scale(axis, depth + inset)))) < 0.1;
            if (seats_at_entry || seats_at_exit)
                && numeric(s, "drill_diameter").is_some_and(|v| (diameter - v).abs() < 0.05)
            {
                mouths.push(seat);
                ids.extend(&countersink.faces);
            }
        }
    }
    // A small coaxial opening cone can be too small to classify as a screw seat.
    if !mouths.iter().any(|m| m.kind == MouthKind::Countersink) {
        let candidates: BTreeSet<_> = raw
            .faces
            .iter()
            .flat_map(|&f| loaded.part.neighbours(f))
            .collect();
        for id in candidates {
            let Surface::Cone {
                frame, semi_angle, ..
            } = loaded.part.faces[id].surface
            else {
                continue;
            };
            let from_axis = sub(frame.origin, opening);
            if dot(frame.z, axis).abs() < 0.999
                || norm(sub(from_axis, scale(axis, dot(from_axis, axis)))) > 0.025
            {
                continue;
            }
            let (lo, hi) = projected_span(loaded, id, axis);
            let entry = dot(opening, axis);
            let expected_mouth = diameter + 2.0 * (hi - lo) * semi_angle.abs().tan();
            if hi - lo > 0.01
                && expected_mouth <= diameter * 1.5
                && ((hi - entry).abs() < 0.025 || (lo - entry).abs() < 0.025)
            {
                let max_dia = face_points(loaded, id)
                    .map(|p| {
                        let v = sub(p, opening);
                        2.0 * norm(sub(v, scale(axis, dot(v, axis))))
                    })
                    .fold(0.0, f64::max);
                if (max_dia - expected_mouth).abs() < 0.05 && max_dia > diameter + 0.02 {
                    mouths.push(HoleMouth {
                        kind: MouthKind::Chamfer,
                        diameter_mm: rounded(max_dia),
                        depth_mm: rounded(hi - lo),
                        included_angle_deg: Some(rounded(2.0 * semi_angle.to_degrees().abs())),
                    });
                    ids.push(id);
                }
            }
        }
    }
    mouths.sort_by(|a, b| {
        b.diameter_mm
            .total_cmp(&a.diameter_mm)
            .then(a.depth_mm.total_cmp(&b.depth_mm))
    });
    mouths.dedup();
    let dir = Direction::aligned(axis.map(|v| -v));
    let authored = analysis.existing.iter().any(|pmi| {
        pmi["type"] == "internal thread"
            && pmi["faces"].as_array().is_some_and(|faces| {
                faces
                    .iter()
                    .any(|face| face.as_u64().is_some_and(|i| ids.contains(&(i as usize))))
            })
    });
    let circular_pocket = r["bottom"] == "flat"
        && diameter >= 12.0
        && depth / diameter <= 0.5
        && mouths.is_empty()
        && !authored;
    let thread = if circular_pocket {
        None
    } else {
        thread_guess(diameter, authored)
    };
    let hint = (!circular_pocket && near_nominal(diameter).is_some()).then(||
        "Near a nominal metric size. Check the drawing for reaming, a pin fit, or an interference fit.".into());
    let mut dirs = through_directions(dir, end == HoleEnd::Through && mouths.is_empty());
    // A counterbore or seat has a preferred entry side.
    if dirs.len() > 1 && dir != dirs.first().copied() {
        dirs.swap(0, 1);
    }
    let mut dimensions = Dimensions {
        depth_mm: Some(depth),
        diameter_mm: Some(diameter),
        axis: Some(axis.map(rounded)),
        hole_end: Some(end),
        hole_mouth: mouths,
        ..Dimensions::default()
    };
    if circular_pocket {
        dimensions.width_mm = Some(diameter);
        dimensions.length_mm = Some(diameter);
        dimensions.radius_mm = Some(rounded(diameter / 2.0));
    }
    Some(Bore {
        feature: feature(
            if circular_pocket {
                FeatureKind::Pocket
            } else {
                FeatureKind::Hole
            },
            if circular_pocket {
                "circular"
            } else {
                r["bottom"].as_str().unwrap_or("unknown")
            },
            dimensions,
            dirs,
            Evidence::new(
                opening,
                ids,
                if circular_pocket {
                    Confidence::Medium
                } else {
                    Confidence::High
                },
                if circular_pocket {
                    "Specify-core flat-bottom bore; shallow and wide, so presented as a circular pocket."
                } else {
                    "Specify-core coaxial bore stack; depth describes the narrow bore below any mouth features."
                },
            ),
        ),
        thread,
        hint,
        circular_pocket,
    })
}

const METRIC_COARSE: &[(f64, f64, &str)] = &[
    (2.0, 1.6, "M2×0.4"),
    (2.5, 2.05, "M2.5×0.45"),
    (3.0, 2.5, "M3×0.5"),
    (4.0, 3.3, "M4×0.7"),
    (5.0, 4.2, "M5×0.8"),
    (6.0, 5.0, "M6×1"),
    (8.0, 6.8, "M8×1.25"),
    (10.0, 8.5, "M10×1.5"),
    (12.0, 10.2, "M12×1.75"),
    (14.0, 12.0, "M14×2"),
    (16.0, 14.0, "M16×2"),
    (20.0, 17.5, "M20×2.5"),
];

fn near_nominal(diameter: f64) -> Option<&'static str> {
    METRIC_COARSE
        .iter()
        .find(|(major, _, _)| (diameter - major).abs() <= 0.035)
        .map(|&(_, _, text)| text)
}

pub(crate) fn thread_guess(diameter: f64, authored: bool) -> Option<ThreadGuess> {
    let drill = METRIC_COARSE
        .iter()
        .find(|(_, drill, _)| (diameter - drill).abs() <= 0.035);
    let major = near_nominal(diameter);
    let (designation, basis, confidence, note) = if authored {
        (
            major
                .or(drill.map(|(_, _, d)| *d))
                .unwrap_or("Unspecified internal thread"),
            ThreadBasis::AuthoredThread,
            Confidence::Medium,
            "STEP PMI identifies an internal thread; any size and pitch shown are inferred from the diameter.",
        )
    } else if let Some(&(_, _, designation)) = drill {
        (
            designation,
            ThreadBasis::TapDrillDiameter,
            Confidence::Medium,
            "Matches a common metric coarse tap drill. Check the drawing for thread and usable depth.",
        )
    } else {
        (
            major?,
            ThreadBasis::NominalMajorDiameter,
            Confidence::Low,
            "Matches a nominal major diameter. It may be a plain bore or represent a modelled or cosmetic thread.",
        )
    };
    Some(ThreadGuess {
        designation: designation.into(),
        basis,
        confidence,
        note: note.into(),
    })
}

fn hole_groups(holes: &[Bore]) -> Vec<HoleGroup> {
    let mut groups = BTreeMap::<String, HoleGroup>::new();
    for hole in holes {
        let f = &hole.feature;
        let d = &f.dimensions;
        let key = serde_json::to_string(&(d, &hole.thread)).expect("serializable hole key");
        let group = groups.entry(key).or_insert_with(|| HoleGroup {
            count: 0,
            diameter_mm: d.diameter_mm.unwrap(),
            depth_mm: d.depth_mm.unwrap(),
            axis_into_part: d.axis.unwrap(),
            end: d.hole_end.unwrap(),
            mouth: d.hole_mouth.clone(),
            positions: Vec::new(),
            thread_guess: hole.thread.clone(),
            fit_hint: hole.hint.clone(),
            circular_pocket: hole.circular_pocket,
        });
        group.count += 1;
        group.positions.push(HolePosition {
            feature_id: f.id.clone(),
            evidence: f.evidence.clone(),
        });
    }
    let mut result: Vec<_> = groups.into_values().collect();
    for group in &mut result {
        group.positions.sort_by(|a, b| {
            a.evidence
                .location
                .xyz_mm
                .partial_cmp(&b.evidence.location.xyz_mm)
                .unwrap()
        });
    }
    result.sort_by(|a, b| {
        a.diameter_mm
            .total_cmp(&b.diameter_mm)
            .then(a.depth_mm.total_cmp(&b.depth_mm))
            .then(a.axis_into_part.partial_cmp(&b.axis_into_part).unwrap())
    });
    result
}

fn curved_feature(loaded: &LoadedPart, face: &Face, coverage: &Reachability) -> Option<Feature> {
    let surface = &loaded.part.faces[face.id].surface;
    let (subtype, radius, angle) = match surface {
        Surface::Sphere { radius, .. } => ("spherical", Some(*radius), None),
        Surface::Torus { minor, .. } => ("toroidal", Some(*minor), None),
        Surface::Cone { semi_angle, .. } => ("drafted", None, Some(semi_angle.to_degrees().abs())),
        Surface::Freeform { .. } => ("freeform", None, None),
        _ => return None,
    };
    let directions: Vec<_> = coverage
        .directions
        .iter()
        .filter(|d| d.reachable_face_ids.contains(&face.id))
        .map(|d| d.direction)
        .collect();
    let preferred = directions.first().copied().unwrap_or(Direction::Top);
    let (low, high) = projected_span(loaded, face.id, preferred.vector());
    let spans: Vec<_> = Direction::ALL
        .into_iter()
        .filter(|d| d.sign() > 0.0)
        .map(|d| {
            let (lo, hi) = projected_span(loaded, face.id, d.vector());
            hi - lo
        })
        .filter(|n| n.is_finite())
        .collect();
    let radius = radius.map(rounded);
    Some(feature(
        FeatureKind::Region3d,
        subtype,
        Dimensions {
            width_mm: spans
                .into_iter()
                .filter(|&n| n > 0.01)
                .min_by(f64::total_cmp)
                .map(rounded),
            depth_mm: (high - low).is_finite().then(|| rounded(high - low)),
            radius_mm: radius,
            angle_deg: angle.map(rounded),
            surface_area_mm2: Some(rounded(face.area)),
            ..Dimensions::default()
        },
        directions,
        Evidence::new(
            face.centroid,
            vec![face.id],
            Confidence::Medium,
            "Analytic surface or spline face; depth is its axial span, with no neighbouring holder-clearance check.",
        ),
    ))
}

pub(crate) fn inventory(
    loaded: &LoadedPart,
    analysis: &Analysis,
    coverage: &Reachability,
) -> Inventory {
    let mut features = Vec::new();
    let mut floors = BTreeSet::new();
    let mut floor_blends = BTreeSet::new();
    let mut corner_inputs = BTreeMap::new();
    let mut claimed = BTreeSet::new();
    let mut bounding_pockets = Vec::new();

    for raw in &analysis.features {
        let record = &raw.record;
        match raw.family.as_str() {
            "slots" | "pockets" | "channels" => {
                if let Some(mut f) = read_recess(raw) {
                    if let Some(floor) = floor_for(loaded, analysis, &f) {
                        floors.insert(floor);
                        f.evidence.location.face_ids.push(floor);
                        f.evidence.location.face_ids.sort_unstable();
                        f.evidence.location.face_ids.dedup();
                        bounding_pockets.push((
                            floor,
                            f.approach_directions[0],
                            f.dimensions.depth_mm.unwrap(),
                        ));
                    }
                    features.push(f);
                }
            }
            "fillets" | "blends" if record["side"] == "concave" => {
                if let (Some(&id), Some(radius), Some(run)) = (
                    raw.faces.first(),
                    numeric(record, "radius"),
                    axis_vector(&record["axis"]).or_else(|| point(&record["path"]["direction"])),
                ) {
                    let at = point(&record["at"]).unwrap_or(analysis.faces[id].centroid);
                    corner_inputs.insert(id, (radius, run, at));
                    // Used for spanning a rounded floor into the adjacent tapered walls.
                    floor_blends.insert(id);
                }
            }
            "chamfers" => {
                let Some(&id) = raw.faces.first() else {
                    continue;
                };
                let Some(at) = point(&record["at"]) else {
                    continue;
                };
                claimed.insert(id);
                let dirs = coverage
                    .directions
                    .iter()
                    .filter(|d| d.reachable_face_ids.contains(&id))
                    .map(|d| d.direction)
                    .collect();
                let axis = axis_vector(&record["axis"]);
                let length = axis.and_then(|a| {
                    let (lo, hi) = projected_span(loaded, id, a);
                    (hi - lo).is_finite().then(|| rounded(hi - lo))
                });
                features.push(feature(
                    FeatureKind::Chamfer,
                    "edge",
                    Dimensions {
                        width_mm: numeric(record, "leg1"),
                        depth_mm: numeric(record, "leg2"),
                        length_mm: length,
                        angle_deg: numeric(record, "angle"),
                        axis,
                        ..Dimensions::default()
                    },
                    dirs,
                    Evidence::new(
                        at,
                        raw.faces.clone(),
                        Confidence::High,
                        "Specify-core chamfer legs and angle.",
                    ),
                ));
            }
            _ => {}
        }
    }

    let mut bores: Vec<_> = analysis
        .features
        .iter()
        .filter(|r| r.family == "holes")
        .filter_map(|raw| read_hole(loaded, analysis, raw))
        .collect();
    let hole_faces: BTreeSet<_> = bores
        .iter()
        .flat_map(|h| h.feature.evidence.location.face_ids.iter().copied())
        .collect();
    features.retain(|f| {
        !f.evidence
            .location
            .face_ids
            .iter()
            .all(|id| hole_faces.contains(id))
    });
    claimed.extend(&hole_faces);
    for bore in &mut bores {
        let f = &mut bore.feature;
        if f.dimensions.hole_end == Some(HoleEnd::Blind)
            && let Some(floor) = floor_for(loaded, analysis, f)
        {
            floors.insert(floor);
            f.evidence.location.face_ids.push(floor);
            f.evidence.location.face_ids.sort_unstable();
            f.evidence.location.face_ids.dedup();
        }
    }
    features.extend(bores.iter().map(|b| b.feature.clone()));

    for face in &analysis.faces {
        if face.kind != "plane" || floors.contains(&face.id) {
            continue;
        }
        if let Some((f, boundary)) = inferred_pocket(loaded, analysis, face, &corner_inputs) {
            if !boundary.is_disjoint(&hole_faces) {
                continue;
            }
            floors.insert(face.id);
            bounding_pockets.push((
                face.id,
                f.approach_directions[0],
                f.dimensions.depth_mm.unwrap(),
            ));
            if f.subtype == "drafted" {
                // A separate finish region conveys the tool envelope for the drafted walls.
                let mut drafted = f.dimensions.clone();
                drafted.angle_deg =
                    boundary
                        .iter()
                        .find_map(|&i| match loaded.part.faces[i].surface {
                            Surface::Cone { semi_angle, .. } => {
                                Some(rounded(semi_angle.to_degrees().abs()))
                            }
                            _ => None,
                        });
                let mut evidence = f.evidence.clone();
                evidence.method =
                    "Connected tapered wall and blend ring rising from the pocket floor.".into();
                features.push(feature(
                    FeatureKind::Region3d,
                    "drafted_pocket",
                    drafted,
                    f.approach_directions.clone(),
                    evidence,
                ));
                claimed.extend(&boundary);
            }
            features.push(f);
        }
    }

    // Find bore-adjacent fillets upstream and cylindrical quarter/half rounds belonging to
    // recognised recesses. The latter includes segmented slot ends.
    for f in &features {
        if !matches!(f.kind, FeatureKind::Pocket | FeatureKind::Slot) || f.subtype == "circular" {
            continue;
        }
        let (Some(radius), Some(dir)) = (
            f.dimensions.radius_mm,
            f.approach_directions.first().copied(),
        ) else {
            continue;
        };
        for &id in &f.evidence.location.face_ids {
            let face = &analysis.faces[id];
            if face.kind == "cylinder"
                && face.radius.is_some_and(|r| (r - radius).abs() < 0.001)
                && let Some(run) = face.direction
                && dot(run, dir.vector()).abs() > 0.999
            {
                corner_inputs
                    .entry(id)
                    .or_insert((radius, run, face.centroid));
            }
        }
    }

    let (sharp, sharp_recesses) =
        corners::sharp_recess_corners(&loaded.part, &mut features, &floors);
    let sharp_corner_count = sharp.len();
    let mut corners = Corners {
        vertical: sharp,
        floor: Vec::new(),
    };
    for (id, (radius, run, at)) in corner_inputs {
        claimed.insert(id);
        let belonging = bounding_pockets.iter().find(|(floor, _, _)| {
            let adjacent = loaded.part.neighbours(*floor);
            adjacent.contains(&id)
                || (floor_blends.contains(&id)
                    && adjacent
                        .iter()
                        .any(|&neighbour| loaded.part.neighbours(neighbour).contains(&id)))
        });
        let belongs_to_recess = features.iter().find(|f| {
            matches!(f.kind, FeatureKind::Pocket | FeatureKind::Slot)
                && f.evidence.location.face_ids.contains(&id)
        });
        let dir = belonging
            .map(|(_, dir, _)| *dir)
            .or_else(|| belongs_to_recess.and_then(|f| f.approach_directions.first().copied()))
            .or_else(|| {
                coverage
                    .directions
                    .iter()
                    .find(|cov| cov.reachable_face_ids.contains(&id))
                    .map(|cov| cov.direction)
            });
        let vertical = dir.is_some_and(|dir| dot(run, dir.vector()).abs() > 0.95);
        let depth = belonging
            .map(|(_, _, depth)| *depth)
            .or_else(|| belongs_to_recess.and_then(|f| f.dimensions.depth_mm));
        let evidence = Evidence::new(
            at,
            vec![id],
            Confidence::High,
            "Recognised concave blend or cylindrical round on a measured recess. Orientation is relative to its opening.",
        );
        let corner = Corner {
            radius_mm: radius,
            max_tool_diameter_mm: rounded(2.0 * radius),
            direction: dir,
            note: None,
            evidence: evidence.clone(),
        };
        if vertical {
            corners.vertical.push(corner);
        } else {
            corners.floor.push(corner);
        }
        features.push(feature(
            if vertical {
                FeatureKind::Corner
            } else {
                FeatureKind::FloorFillet
            },
            "concave",
            Dimensions {
                radius_mm: Some(radius),
                depth_mm: depth,
                axis: dir.map(Direction::vector),
                ..Dimensions::default()
            },
            dir.into_iter().collect(),
            evidence,
        ));
    }
    for face in &analysis.faces {
        if !claimed.contains(&face.id)
            && let Some((corner, feature)) = corners::boss_floor_blend(&loaded.part, face.id)
        {
            corners.floor.push(corner);
            features.push(feature);
        }
    }
    for list in [&mut corners.vertical, &mut corners.floor] {
        list.sort_by(|a, b| {
            a.radius_mm.total_cmp(&b.radius_mm).then(
                a.evidence
                    .location
                    .xyz_mm
                    .partial_cmp(&b.evidence.location.xyz_mm)
                    .unwrap(),
            )
        });
        list.truncate(5);
    }
    for face in &analysis.faces {
        if !claimed.contains(&face.id)
            && let Some(f) = curved_feature(loaded, face, coverage)
        {
            features.push(f);
        }
    }

    features.sort_by(|a, b| {
        (a.kind, &a.subtype)
            .cmp(&(b.kind, &b.subtype))
            .then(
                a.evidence
                    .location
                    .xyz_mm
                    .partial_cmp(&b.evidence.location.xyz_mm)
                    .unwrap(),
            )
            .then(a.positioned_fingerprint.cmp(&b.positioned_fingerprint))
            .then(
                a.evidence
                    .location
                    .face_ids
                    .cmp(&b.evidence.location.face_ids),
            )
    });
    let mut counts = BTreeMap::new();
    for f in &mut features {
        let count = counts.entry(&f.positioned_fingerprint).or_insert(0);
        *count += 1;
        if *count > 1 {
            f.id = format!("{}-{}", f.positioned_fingerprint, count);
        }
    }
    for bore in &mut bores {
        if let Some(f) = features.iter().find(|f| {
            f.positioned_fingerprint == bore.feature.positioned_fingerprint
                && f.evidence.location.face_ids == bore.feature.evidence.location.face_ids
        }) {
            bore.feature.id.clone_from(&f.id);
        }
    }
    let deepest = features
        .iter()
        .filter(|f| {
            matches!(f.kind, FeatureKind::Pocket | FeatureKind::Slot)
                && f.subtype != "through_slot"
                && f.dimensions.width_mm.is_some_and(|w| w > 0.0)
        })
        .filter_map(|f| {
            Some((
                f,
                f.dimensions.depth_mm?,
                f.dimensions.width_mm?,
                *f.approach_directions.first()?,
            ))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(f, depth, width, dir)| DeepestPocket {
            feature_id: f.id.clone(),
            depth_mm: depth,
            opening_width_mm: width,
            depth_to_width: rounded(depth / width),
            direction: dir,
            evidence: f.evidence.clone(),
        });
    Inventory {
        features,
        holes: hole_groups(&bores),
        corners,
        floors,
        deepest,
        sharp_corner_count,
        sharp_recesses,
    }
}

pub(crate) fn finishing_summary(loaded: &LoadedPart, features: &[Feature]) -> Option<String> {
    let regions: Vec<_> = features
        .iter()
        .filter(|f| f.kind == FeatureKind::Region3d)
        .collect();
    if regions.is_empty() {
        return None;
    }
    let part = &loaded.part;
    let mut shapes = Vec::new();
    if features
        .iter()
        .filter(|f| f.kind == FeatureKind::FloorFillet && f.subtype == "boss_base")
        .flat_map(|f| &f.evidence.location.face_ids)
        .filter(|&&id| !matches!(part.faces[id].surface, Surface::Plane { .. }))
        .any(|&id| {
            part.neighbours(id)
                .iter()
                .any(|&id| matches!(part.faces[id].surface, Surface::Torus { .. }))
        })
    {
        shapes.push("a filleted dome".to_owned());
    }
    if let Some(region) = regions.iter().find(|f| f.subtype == "spherical") {
        let id = region.evidence.location.face_ids[0];
        let concave = (|| {
            let Surface::Sphere { frame, .. } = part.faces[id].surface else {
                return None;
            };
            let (u0, u1, v0, v1) = part.uv_bounds(id)?;
            let (u, v) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
            let point = part.faces[id].surface.value(u, v);
            Some(dot(part.face_normal(id, u, v)?, sub(point, frame.origin)) < 0.0)
        })()
        .unwrap_or(false);
        shapes.push(
            if concave {
                "a spherical recess"
            } else {
                "a spherical surface"
            }
            .into(),
        );
    }
    if let Some(angle) = regions
        .iter()
        .filter(|f| f.subtype == "drafted_pocket")
        .find_map(|f| f.dimensions.angle_deg)
    {
        shapes.push(format!("a pocket with {angle}° draft"));
    }
    let description = match shapes.split_last() {
        Some((last, [])) => Some(last.clone()),
        Some((last, [first])) => Some(format!("{first} and {last}")),
        Some((last, earlier)) => Some(format!("{}, and {last}", earlier.join(", "))),
        None => None,
    };
    let mut message = description.map_or_else(
        || "The part has 3D surfaces that need 3D finishing with ball or bull cutters.".to_owned(),
        |shapes| {
            format!("The 3D surfaces include {shapes}. Use ball or bull cutters for 3D finishing.")
        },
    );
    if let Some(limit) = features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Region3d | FeatureKind::FloorFillet))
        .filter_map(crate::tools::max_cutter)
        .min_by(f64::total_cmp)
    {
        message += &format!(
            " Use a Ø{} mm ball or smaller at the tightest 3D feature.",
            rounded(limit)
        );
    }
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_drill_matches_and_major_diameter_is_tentative() {
        for (diameter, name) in [
            (4.2, "M5"),
            (6.8, "M8"),
            (3.3, "M4"),
            (5.0, "M6"),
            (8.5, "M10"),
        ] {
            let guess = thread_guess(diameter, false).unwrap();
            assert_eq!(guess.basis, ThreadBasis::TapDrillDiameter);
            assert_eq!(guess.designation.split('×').next(), Some(name));
        }
        assert_eq!(
            thread_guess(8.0, false).unwrap().confidence,
            Confidence::Low
        );
        assert_eq!(
            thread_guess(8.0, true).unwrap().basis,
            ThreadBasis::AuthoredThread
        );
        assert!(thread_guess(7.1, false).is_none());
    }
}
