use std::collections::BTreeSet;

use chipwise_camcore::select::{Selection, Target};
use chipwise_contact::clearance::AccessPoint;
use chipwise_geom::{FaceId, Point3, SurfaceHint, TriMesh, Unit3};

use super::AutoIndexError;

const ANGLE_ROUNDOFF: f64 = 1e-10;
pub(super) const MAX_SURFACE_SAMPLES: usize = 8192;

pub(super) struct WeightedPoint {
    pub access: AccessPoint,
    pub face: FaceId,
    pub area: f64,
}

pub(super) struct SelectedSurface {
    pub samples: Vec<WeightedPoint>,
    pub planar_normals: Vec<(Unit3, Point3)>,
    pub area: f64,
}

pub(super) fn sample_selected(
    part: &TriMesh,
    selection: &Selection,
    spacing: f64,
) -> Result<SelectedSurface, AutoIndexError> {
    if !selection.containment.is_empty()
        || !selection.avoid.is_empty()
        || selection.slope.is_some()
        || selection.height.is_some()
    {
        return Err(AutoIndexError::UnsupportedSelection);
    }
    let selected: BTreeSet<_> = match &selection.target {
        Target::WholePart => part.faces().iter().map(|face| face.id).collect(),
        Target::Faces(ids) => ids.iter().copied().collect(),
    };
    let mut surface = SelectedSurface {
        samples: Vec::new(),
        planar_normals: Vec::new(),
        area: 0.0,
    };
    let faces: std::collections::BTreeMap<_, _> = part
        .faces()
        .iter()
        .map(|face| (face.id, face.hint))
        .collect();
    for face in selected {
        let Some(hint) = faces.get(&face) else {
            return Err(AutoIndexError::UnknownFace(face));
        };
        let mut cumulative = Vec::new();
        let mut face_area = 0.0;
        for triangle in part.face_triangle_ranges(face).iter().cloned().flatten() {
            let Some((area, normal)) = part
                .triangle_area(triangle)
                .zip(part.triangle_normal(triangle))
            else {
                continue;
            };
            let end = face_area + area;
            if end > face_area {
                cumulative.push((end, triangle, normal));
                face_area = end;
            }
        }
        let Some(&(_, first, first_normal)) = cumulative.first() else {
            continue;
        };
        let location = part
            .triangle(first)
            .map_or(Point3::ZERO, |points| points[0]);
        let error = || AutoIndexError::Sampling { face, location };
        let count = ((face_area / spacing) / spacing).ceil().max(1.0);
        if count > (MAX_SURFACE_SAMPLES - surface.samples.len()) as f64 {
            return Err(AutoIndexError::SampleLimit { face, location });
        }
        let count = count as usize;
        surface.samples.try_reserve(count).map_err(|_| error())?;
        surface.area += face_area;
        if !surface.area.is_finite() {
            return Err(error());
        }
        let planar = match hint {
            SurfaceHint::Plane { normal, .. } => {
                Some(if normal.get().dot(first_normal.get()) < 0.0 {
                    -*normal
                } else {
                    *normal
                })
            }
            SurfaceHint::Freeform
                if cumulative
                    .iter()
                    .all(|&(_, _, normal)| normal.angle_to(&first_normal) <= ANGLE_ROUNDOFF) =>
            {
                Some(first_normal)
            }
            _ => None,
        };
        if let Some(normal) = planar {
            surface.planar_normals.push((normal, location));
        }

        let weight = face_area / count as f64;
        let mut state = u64::from(face.0);
        for index in 0..count {
            let stratum = (index as f64 + uniform(&mut state)) / count as f64;
            let area = (face_area * stratum).min(face_area.next_down());
            let slot = cumulative.partition_point(|&(end, _, _)| end <= area);
            let &(_, triangle, normal) = cumulative.get(slot).ok_or_else(error)?;
            let [a, b, c] = part.triangle(triangle).ok_or_else(error)?;
            let root = uniform(&mut state).sqrt();
            let weight_c = root * uniform(&mut state);
            let point = a * (1.0 - root) + b * (root - weight_c) + c * weight_c;
            if !point.is_finite() {
                return Err(error());
            }
            surface.samples.push(WeightedPoint {
                access: AccessPoint {
                    point,
                    normal: planar.unwrap_or(normal),
                    tip_offset: None,
                },
                face,
                area: weight,
            });
        }
    }
    if surface.samples.is_empty() {
        return Err(AutoIndexError::NoSelectedArea);
    }
    Ok(surface)
}

// The same fixed SplitMix64 sequence used for geometry mesh surface samples.
fn uniform(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut mixed = *state;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((mixed ^ (mixed >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}
