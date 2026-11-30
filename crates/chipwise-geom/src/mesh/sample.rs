//! Deterministic surface sampling and analytic tessellation measurements.

use super::{SurfaceHint, TriMesh};
use crate::tolerance::{ToleranceStage, ToleranceUse};
use crate::{GeomError, Point3, Unit3, Vec3};
use serde::{Deserialize, Serialize};

/// A sampled surface position with its triangle's winding normal and face ID.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSample {
    /// Sample position in millimetres.
    pub point: Point3,
    /// Winding normal of the sampled triangle.
    pub normal: Unit3,
    /// Analytic face associated with the sampled triangle.
    pub face: super::FaceId,
}

/// Draws one seeded random sample per `spacing_mm²` of mesh area, rounding the
/// total count up. The spacing sets a density, with no minimum separation.
///
/// Each sample occupies a stratum in cumulative triangle area in mesh order.
/// Positions are uniform within the selected triangles. Zero-area triangles
/// contribute no samples. An empty or fully degenerate mesh gives no samples.
/// Results depend only on the mesh, spacing and seed.
pub fn sample_surface(
    mesh: &TriMesh,
    spacing_mm: f64,
    seed: u64,
) -> Result<Vec<SurfaceSample>, GeomError> {
    super::checked_range(
        "mesh sample spacing",
        spacing_mm,
        f64::from_bits(1),
        f64::MAX,
    )?;

    let mut cumulative = Vec::new();
    let mut total = 0.0;
    for index in 0..mesh.triangles().len() as u32 {
        if let (Some(area), Some(normal)) = (mesh.triangle_area(index), mesh.triangle_normal(index))
        {
            let end = total + area;
            if !end.is_finite() {
                return Err(GeomError::NonFinite {
                    what: "mesh sample area",
                });
            }
            if end > total {
                cumulative.push((end, index, normal));
                total = end;
            }
        }
    }
    if cumulative.is_empty() {
        return Ok(Vec::new());
    }

    let count = ((total / spacing_mm) / spacing_mm).ceil().max(1.0);
    let max_count = (isize::MAX as usize / std::mem::size_of::<SurfaceSample>())
        .min(((1_u64 << f64::MANTISSA_DIGITS) - 1) as usize);
    let count_error = || GeomError::OutOfRange {
        what: "mesh sample count",
        value: count,
        min: 1.0,
        max: max_count as f64,
    };
    if count > max_count as f64 {
        return Err(count_error());
    }
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(count as usize)
        .map_err(|_| count_error())?;
    let mut state = seed;
    for stratum in 0..count as usize {
        let area =
            (total * ((stratum as f64 + uniform(&mut state)) / count)).min(total.next_down());
        let (_, index, normal) = cumulative[cumulative.partition_point(|entry| entry.0 <= area)];
        let [a, b, c] = mesh.triangle(index).ok_or(GeomError::OutOfRange {
            what: "sampled triangle index",
            value: f64::from(index),
            min: 0.0,
            max: (mesh.triangles().len() - 1) as f64,
        })?;
        let root = uniform(&mut state).sqrt();
        let weight_c = root * uniform(&mut state);
        let point = a * (1.0 - root) + b * (root - weight_c) + c * weight_c;
        if !point.is_finite() {
            return Err(GeomError::NonFinite {
                what: "mesh surface sample",
            });
        }
        samples.push(SurfaceSample {
            point,
            normal,
            face: mesh.face_of()[index as usize],
        });
    }
    Ok(samples)
}

// SplitMix64, mapped to [0, 1) using the high 53 bits.
fn uniform(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut mixed = *state;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((mixed ^ (mixed >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

/// Returns the largest sampled distance to the analytic surface in millimetres.
/// Tests the vertices, three edge midpoints and centroid of every triangle.
/// This is a sampled deviation. A maximum elsewhere on a triangle may be larger.
/// Returns zero for an empty iterator or a freeform hint.
pub fn tessellation_deviation(
    hint: &SurfaceHint,
    triangles: impl IntoIterator<Item = [Point3; 3]>,
) -> Result<f64, GeomError> {
    hint.validate()?;
    if matches!(hint, SurfaceHint::Freeform) {
        return Ok(0.0);
    }
    let mut maximum = 0.0_f64;
    for [a, b, c] in triangles {
        for point in [
            a,
            b,
            c,
            a * 0.5 + b * 0.5,
            b * 0.5 + c * 0.5,
            c * 0.5 + a * 0.5,
            a / 3.0 + b / 3.0 + c / 3.0,
        ] {
            let deviation = analytic_distance(hint, point);
            if !point.is_finite() || !deviation.is_finite() {
                return Err(GeomError::NonFinite {
                    what: "sampled tessellation deviation",
                });
            }
            maximum = maximum.max(deviation);
        }
    }
    Ok(maximum)
}

/// Records the maximum sampled analytic deviation across all faces at
/// [`ToleranceStage::Tessellation`]. Freeform faces contribute zero.
/// Updates the usage only after every face has been measured successfully.
pub fn record_tessellation(mesh: &TriMesh, usage: &mut ToleranceUse) -> Result<(), GeomError> {
    let mut maximum = 0.0_f64;
    for face in mesh.faces() {
        let triangles = mesh
            .face_triangle_ranges(face.id)
            .iter()
            .cloned()
            .flatten()
            .filter_map(|index| mesh.triangle(index));
        maximum = maximum.max(tessellation_deviation(&face.hint, triangles)?);
    }
    usage
        .record(ToleranceStage::Tessellation, maximum)
        .map_err(|_| GeomError::NonFinite {
            what: "sampled tessellation deviation",
        })
}

fn analytic_distance(hint: &SurfaceHint, point: Point3) -> f64 {
    match *hint {
        SurfaceHint::Plane { normal, offset_mm } => {
            let normal = normal.get();
            (normal.dot(point) - offset_mm).abs() / normal.length()
        }
        SurfaceHint::Cylinder {
            axis_point,
            axis,
            radius_mm,
        } => (radial_and_axial(point - axis_point, axis).0 - radius_mm).abs(),
        SurfaceHint::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let (radial, axial) = radial_and_axial(point - apex, axis);
            let (sin, cos) = half_angle.sin_cos();
            if radial * sin + axial * cos < 0.0 {
                radial.hypot(axial)
            } else {
                (radial * cos - axial * sin).abs()
            }
        }
        SurfaceHint::Sphere { center, radius_mm } => (length(point - center) - radius_mm).abs(),
        SurfaceHint::Torus {
            center,
            axis,
            major_mm,
            minor_mm,
        } => {
            let (radial, axial) = radial_and_axial(point - center, axis);
            let circle_distance = |signed_radius: f64| {
                let distance = (signed_radius - major_mm).hypot(axial);
                if distance.is_finite() {
                    (distance - minor_mm).abs()
                } else {
                    // The distance to the center can overflow even when the
                    // distance to the generating circle is representable.
                    let quarter = (signed_radius * 0.25 - major_mm * 0.25).hypot(axial * 0.25);
                    (quarter - minor_mm * 0.25).abs() * 4.0
                }
            };
            let outer = circle_distance(radial);
            if minor_mm > major_mm {
                // Revolving the generating circle folds its negative-radius
                // arc across the axis. In the meridian plane, consider both
                // the query and its reflection against the full circle.
                outer.min(circle_distance(-radial))
            } else {
                outer
            }
        }
        SurfaceHint::Freeform => 0.0,
    }
}

fn radial_and_axial(offset: Vec3, axis: Unit3) -> (f64, f64) {
    let direction = axis.get().normalize();
    (length(offset.cross(direction)), offset.dot(direction))
}

fn length(vector: Vec3) -> f64 {
    vector.x.hypot(vector.y).hypot(vector.z)
}
