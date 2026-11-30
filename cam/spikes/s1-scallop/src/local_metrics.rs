//! Local field and contour errors. Distance fields are physical or normalized
//! by the requested stepover, depending on the mode.

use crate::{Case, cases::CaseId, levels::LevelSets};
use chipwise_geom::Vec3;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Area {
    mm2: f64,
    first_moment: Vec3,
}

impl Area {
    fn add(&mut self, area: f64, point: Vec3) {
        self.mm2 += area;
        self.first_moment += area * point;
    }

    fn centroid(&self) -> Option<[f64; 3]> {
        (self.mm2 > 0.).then(|| (self.first_moment / self.mm2).to_array())
    }
}

#[derive(Default)]
struct FaceAreas {
    total_mm2: f64,
    overlength_mm2: f64,
    all_seed: Area,
    long_low_variation: Area,
    slow_gradient_mm2: f64,
    zero_field_mm2: f64,
}

fn area_record(area: &FaceAreas) -> Value {
    json!({
        "area_mm2": area.total_mm2,
        "area_face_edge_gt_spacing_mm2": area.overlength_mm2,
        "area_all_seed_vertices_mm2": area.all_seed.mm2,
        "all_seed_centroid_part_mm": area.all_seed.centroid(),
        "area_long_low_variation_mm2": area.long_low_variation.mm2,
        "long_low_variation_centroid_part_mm": area.long_low_variation.centroid(),
        "area_gradient_below_half_target_mm2": area.slow_gradient_mm2,
        "area_numerically_zero_field_mm2": area.zero_field_mm2
    })
}

type WeightedSamples = Vec<(f64, f64)>;

fn quantiles(samples: &mut [(f64, f64)]) -> [Option<f64>; 2] {
    if samples.is_empty() {
        return [None; 2];
    }
    samples.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let area: f64 = samples.iter().map(|(_, weight)| weight).sum();
    let mut out = [None; 2];
    let mut i = 0;
    let mut cumulative = 0.;
    for &(value, weight) in samples.iter() {
        cumulative += weight;
        while i < 2 && cumulative >= area * [0.5, 0.95][i] {
            out[i] = value.is_finite().then_some(value);
            i += 1;
        }
        if i == 2 {
            break;
        }
    }
    out
}

fn gradient(a: Vec3, b: Vec3, da: f64, db: f64) -> Option<Vec3> {
    let normal = a.cross(b);
    let twice_area = normal.length();
    if twice_area == 0. || !twice_area.is_finite() {
        return None;
    }
    let unit = normal / twice_area;
    let grad = (b.cross(unit) * da + unit.cross(a) * db) / twice_area;
    grad.is_finite().then_some(grad)
}

/// P1 gradient against the Eikonal target. Weight by physical triangle area.
/// A long facet is a geometric resolution warning. Its low-variation subset
/// spans less than one quarter of a contour interval in the computed field.
/// All-source triangles have zero representable distance with nodal sources.
pub fn measure(
    case: &Case,
    field: &[f64],
    scale: Option<&[f64]>,
    spacing: f64,
    sets: Option<&LevelSets>,
) -> Value {
    let mesh = &case.mesh;
    if field.len() != mesh.vertices().len()
        || scale.is_some_and(|scale| scale.len() != field.len())
        || !spacing.is_finite()
        || spacing <= 0.
    {
        return Value::Null;
    }

    let mut source = vec![false; field.len()];
    for &index in case
        .seeds
        .vertices
        .iter()
        .chain(case.seeds.edges.iter().flatten())
    {
        if let Some(mark) = source.get_mut(index as usize) {
            *mark = true;
        }
    }
    for (at, &p) in mesh.vertices().iter().enumerate() {
        source[at] |= case
            .seeds
            .points
            .iter()
            .any(|q| p.distance_squared(*q) <= 1e-24);
    }

    let mut relative = WeightedSamples::with_capacity(mesh.triangles().len());
    let mut absolute = WeightedSamples::with_capacity(mesh.triangles().len());
    let mut spacing_absolute = WeightedSamples::with_capacity(mesh.triangles().len());
    let mut unmeasured_area = 0.;
    let mut total = FaceAreas::default();
    let mut face = BTreeMap::<u32, FaceAreas>::new();
    for (ti, &triangle) in mesh.triangles().iter().enumerate() {
        let positions = triangle.map(|i| mesh.vertices()[i as usize]);
        let [a, b, c] = positions;
        let [fa, fb, fc] = triangle.map(|i| field[i as usize]);
        let Some(area) = mesh.triangle_area(ti as u32) else {
            continue;
        };
        if area <= 0. {
            continue;
        }
        let target = scale.map_or(1., |scale| {
            triangle.iter().map(|&i| scale[i as usize]).sum::<f64>() / 3.
        });
        let local_spacing = scale.map_or(spacing, |_| target.recip());
        let interval = scale.map_or(spacing, |_| 1.);
        let longest = (b - a).length().max((c - a).length()).max((c - b).length());
        let overlength = longest > local_spacing;
        let span = fa.max(fb).max(fc) - fa.min(fb).min(fc);
        let all_seed = triangle.iter().all(|&i| source[i as usize]);
        let long_low_variation = overlength && span.is_finite() && span < 0.25 * interval;
        let zero_field = [fa, fb, fc].into_iter().all(|u| u.abs() <= 1e-9 * interval);
        let centroid = (a + b + c) / 3.;
        let mut slow = false;
        if let Some(grad) = gradient(b - a, c - a, fb - fa, fc - fa) {
            let ratio = grad.length() / target;
            if ratio.is_finite() && target > 0. {
                relative.push((ratio - 1., area));
                absolute.push(((ratio - 1.).abs(), area));
                spacing_absolute.push(((ratio.recip() - 1.).abs(), area));
                slow = ratio < 0.5;
            } else {
                unmeasured_area += area;
            }
        } else {
            unmeasured_area += area;
        }
        let face_record =
            (case.id == CaseId::Mold).then(|| face.entry(mesh.face_of()[ti].0).or_default());
        for record in std::iter::once(&mut total).chain(face_record) {
            record.total_mm2 += area;
            if overlength {
                record.overlength_mm2 += area;
            }
            if all_seed {
                record.all_seed.add(area, centroid);
            }
            if long_low_variation {
                record.long_low_variation.add(area, centroid);
            }
            if slow {
                record.slow_gradient_mm2 += area;
            }
            if zero_field {
                record.zero_field_mm2 += area;
            }
        }
    }

    let [signed_p50, signed_p95] = quantiles(&mut relative);
    let [abs_p50, abs_p95] = quantiles(&mut absolute);
    let [spacing_p50, spacing_p95] = quantiles(&mut spacing_absolute);
    let mut resolution = area_record(&total);
    if !face.is_empty() {
        resolution["by_face"] = json!(
            face.iter()
                .map(|(id, area)| (*id, area_record(area)))
                .collect::<BTreeMap<_, _>>()
        );
    }
    json!({
        "gradient": {
            "relative_signed_p50": signed_p50,
            "relative_signed_p95": signed_p95,
            "relative_abs_p50": abs_p50,
            "relative_abs_p95": abs_p95,
            "spacing_abs_p50": spacing_p50,
            "spacing_abs_p95": spacing_p95,
            "unmeasured_area_mm2": unmeasured_area,
            "target": if scale.is_some() { "triangle mean slowness" } else { "one" }
        },
        "resolution": resolution,
        "level_jitter": if scale.is_none() {
            sets.and_then(|sets| contour_jitter(case, sets, spacing))
        } else {
            None
        }
    })
}

// A guide should follow an analytic isodistance on unweighted coupons.
// Measure the level's signed radial offset separately from the variation
// around that level. Use chord length as the integration weight so a
// soup of tiny slivers cannot dominate the estimate by sample count.
fn contour_jitter(case: &Case, sets: &LevelSets, spacing: f64) -> Option<Value> {
    case.truth(*case.mesh.vertices().first()?)?;
    let mut levels = BTreeMap::<usize, WeightedSamples>::new();
    for curve in &sets.curves {
        let level = curve.level as f64 * spacing;
        for segment in curve.points.windows(2) {
            let chord = segment[0].distance(segment[1]);
            if chord > 0.
                && let Some(truth) = case.truth(0.5 * (segment[0] + segment[1]))
                && truth.is_finite()
            {
                levels
                    .entry(curve.level)
                    .or_default()
                    .push((truth - level, chord));
            }
        }
    }
    if levels.is_empty() {
        return None;
    }

    let mut within = Vec::new();
    let mut signed_offsets = Vec::new();
    let mut absolute_offsets = Vec::new();
    let mut worst: Option<(usize, f64)> = None;
    for (id, mut values) in levels {
        let [Some(median), _] = quantiles(&mut values) else {
            continue;
        };
        let length = values.iter().map(|&(_, weight)| weight).sum();
        signed_offsets.push((median, length));
        absolute_offsets.push((median.abs(), length));
        if worst.is_none_or(|(_, offset)| median.abs() > offset.abs()) {
            worst = Some((id, median));
        }
        within.extend(
            values
                .into_iter()
                .map(|(v, weight)| ((v - median).abs(), weight)),
        );
    }
    let [signed_p50, signed_p95] = quantiles(&mut signed_offsets);
    let [abs_p50, abs_p95] = quantiles(&mut absolute_offsets);
    let [within_p50, within_p95] = quantiles(&mut within);
    Some(json!({
        "levels": signed_offsets.len(),
        "evaluated_guide_chords": within.len(),
        "signed_level_offset_p50_mm": signed_p50,
        "signed_level_offset_p95_mm": signed_p95,
        "abs_level_offset_p50_mm": abs_p50,
        "abs_level_offset_p95_mm": abs_p95,
        "within_level_abs_p50_mm": within_p50,
        "within_level_abs_p95_mm": within_p95,
        "within_level_abs_p95_spacing": within_p95.map(|error| error / spacing),
        "worst_level_median": worst.map(|(level, mm)| json!({"level": level, "signed_offset_mm": mm}))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_gradient_survives_a_sliver() {
        let a = Vec3::new(2., 0., 0.);
        let b = Vec3::new(1., 1e-6, 0.);
        let truth = Vec3::new(0.6, 0.8, 0.);
        let fit = gradient(a, b, a.dot(truth), b.dot(truth)).unwrap();
        assert!(fit.distance(truth) < 1e-9);
    }

    #[test]
    fn quantiles_can_report_a_censored_spacing_tail() {
        let mut samples = [(0.1, 1.), (0.3, 5.), (f64::INFINITY, 0.9)];
        assert_eq!(quantiles(&mut samples), [Some(0.3), None]);
    }

    #[test]
    fn raw_mold_floor_has_no_free_field_vertices() {
        use crate::cases::{CaseId, Tessellation, prepare};

        let case = prepare(CaseId::Mold, Tessellation::Cad, false, 1, 0.005).unwrap();
        let field = vec![0.; case.mesh.vertices().len()];
        let result = measure(&case, &field, None, 0.4898979485566356, None);
        let floor = &result["resolution"]["by_face"]["8"];
        let area = floor["area_mm2"].as_f64().unwrap();
        assert!((area - 211.52574928).abs() < 1e-6);
        assert_eq!(floor["area_all_seed_vertices_mm2"], floor["area_mm2"]);
    }
}
