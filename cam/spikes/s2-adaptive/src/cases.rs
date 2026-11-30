//! Benchmarks in chart coordinates. The mold uses `src/roughing.rs` from
//! MIT-licensed camlib, pin d05c0df8d74d6b766e1460da4c70010005e676f8.

use crate::problem::{ChartProblem, CuttingSense, Domain, Point, Polygon, Region};
use camlib::planar::{Boolean, Boundary, Component, ConstructionOptions, PlanarRegion};
use camlib::roughing::PreparedRoughingTarget;
use camlib::surface::SurfaceMesh;
use serde::Deserialize;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub const CASES: &[&str] = &[
    "pocket-coupon",
    "pocket-coupon-tilted",
    "mold-levels",
    "cylinder-band",
    "cylinder-lobe",
];

pub fn build(case: &str, target_override: Option<f64>) -> Result<Vec<ChartProblem>, String> {
    let mut problems = match case {
        "pocket-coupon" | "pocket-coupon-tilted" => vec![pocket_coupon(case)],
        "mold-levels" => mold_levels()?,
        "cylinder-band" => radial_levels(case, square_section),
        "cylinder-lobe" => radial_levels(case, lobe_section),
        _ => return Err(format!("unknown case {case}")),
    };
    if let Some(target) = target_override {
        for problem in &mut problems {
            problem.target_deg = target;
        }
    }
    Ok(problems)
}

fn rectangle(min: Point, max: Point) -> Polygon {
    Polygon {
        outer: vec![min, [max[0], min[1]], max, [min[0], max[1]]],
        holes: vec![],
    }
}

fn rounded_rectangle(min: Point, max: Point, radius: f64) -> Polygon {
    let corners = [
        [max[0] - radius, min[1] + radius],
        [max[0] - radius, max[1] - radius],
        [min[0] + radius, max[1] - radius],
        [min[0] + radius, min[1] + radius],
    ];
    let mut outer = Vec::with_capacity(52);
    for (i, center) in corners.into_iter().enumerate() {
        for j in 0..=12 {
            let angle = (i as f64 - 1. + j as f64 / 12.) * FRAC_PI_2;
            outer.push([
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]);
        }
    }
    Polygon {
        outer,
        holes: vec![],
    }
}

fn circle(center: Point, radius: f64, clockwise: bool) -> Vec<Point> {
    let sign = if clockwise { -1. } else { 1. };
    (0..96)
        .map(|i| {
            let angle = sign * TAU * i as f64 / 96.;
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        })
        .collect()
}

fn pocket_coupon(name: &str) -> ChartProblem {
    // 100 × 70 stock face. Only the three pockets are subtractive target material.
    let mut box_pocket = rounded_rectangle([2., 2.], [62., 42.], 3.);
    box_pocket.holes.push(circle([32., 22.], 8., true));
    let round_pocket = Polygon {
        outer: circle([81., 21.], 18., false),
        holes: vec![],
    };
    let region = Region {
        polygons: vec![
            box_pocket.clone(),
            round_pocket.clone(),
            rectangle([35., 45.], [65., 84.]),
        ],
        bands: vec![],
    };
    let initial_material = Region {
        polygons: vec![box_pocket, round_pocket, rectangle([35., 45.], [65., 70.])],
        bands: vec![],
    };
    ChartProblem {
        name: name.into(),
        level: 0.,
        stepdown_mm: 4.,
        domain: Domain::Plane,
        region,
        initial_material,
        tool_radius: 4.,
        target_deg: 70.,
        cutting_sense: CuttingSense::Climb,
        min_cut_radius: 2.,
        metric: None,
        open_entry: Some([50., 77.]),
        entry_anchor: None,
        chart_origin: 0.,
        shell_scale: [1., 1.],
    }
}

fn tilted_basis() -> [[f64; 3]; 3] {
    let (sin_x, cos_x) = 30f64.to_radians().sin_cos();
    let (sin_z, cos_z) = 20f64.to_radians().sin_cos();
    // Apply X first, then Z, both about fixed part axes.
    [
        [cos_z, sin_z, 0.],
        [-sin_z * cos_x, cos_z * cos_x, sin_x],
        [sin_z * sin_x, -cos_z * sin_x, cos_x],
    ]
}

pub fn tilted_to_part(q: Point) -> ([f64; 3], [f64; 3]) {
    let [u, v, axis] = tilted_basis();
    (std::array::from_fn(|i| u[i] * q[0] + v[i] * q[1]), axis)
}

pub fn tilted_to_chart(tip: [f64; 3]) -> Point {
    let [u, v, _] = tilted_basis();
    [u, v].map(|basis| (0..3).map(|i| basis[i] * tip[i]).sum())
}

fn full_band() -> Region {
    Region {
        polygons: vec![],
        bands: vec![[0., 50.]],
    }
}

fn patch(center_s: f64, half_width_s: f64) -> Polygon {
    rectangle(
        [0., center_s - half_width_s],
        [50., center_s + half_width_s],
    )
}

// Preserve the requested full-band topology at R=17. A 0.3 mm physical 3D
// offset of the bar before taking the section closes the gap at its corners.
// These rotary chart coupons charge 0.3 mm in arc length at an established
// part boundary after intersecting with the *nominal* radial level.
const CHART_ALLOWANCE: f64 = 0.3;

fn square_section(radius: f64) -> Region {
    const HALF_FLATS: f64 = 12.;
    if radius >= HALF_FLATS * 2f64.sqrt() {
        return full_band();
    }
    let half_width_s = radius * (HALF_FLATS / radius).acos() - CHART_ALLOWANCE;
    Region {
        polygons: (0..4)
            .map(|i| patch(radius * i as f64 * FRAC_PI_2, half_width_s))
            .collect(),
        bands: vec![],
    }
}

fn lobe_section(radius: f64) -> Region {
    if radius >= 17. {
        // The R=17 tip is a single tangency, so it has zero area in the section.
        return full_band();
    }
    // The nose is at pi, with a 6 mm lift over a true 11 mm base-circle arc.
    // The 120 degree flanks use the quintic smoothstep, C2 at both joins.
    let mut lo = 0.;
    let mut hi = 1.;
    for _ in 0..48 {
        let t: f64 = (lo + hi) / 2.;
        let rise = 11. + 6. * t.powi(3) * (10. - 15. * t + 6. * t * t);
        if rise < radius {
            lo = t;
        } else {
            hi = t;
        }
    }
    let half_width_s = radius * (PI / 3. + (lo + hi) * PI / 3.) - CHART_ALLOWANCE;
    Region {
        polygons: vec![patch(0., half_width_s)],
        bands: vec![],
    }
}

fn radial_levels(name: &str, section: fn(f64) -> Region) -> Vec<ChartProblem> {
    [19., 17., 15., 13.]
        .into_iter()
        .zip([20., 19., 17., 15.])
        .map(|(radius, shell_top)| {
            let region = section(radius);
            ChartProblem {
                name: name.into(),
                level: radius,
                stepdown_mm: shell_top - radius,
                domain: Domain::Periodic {
                    period: TAU * radius,
                },
                initial_material: region.clone(),
                region,
                tool_radius: 4.,
                target_deg: 60.,
                cutting_sense: CuttingSense::Climb,
                min_cut_radius: 2.,
                metric: None,
                open_entry: None,
                entry_anchor: None,
                chart_origin: 0.,
                shell_scale: [1., shell_top / radius],
            }
        })
        .collect()
}

#[derive(Deserialize)]
struct MoldMesh {
    bbox: [[f64; 3]; 2],
    indices: Vec<usize>,
    positions: Vec<f64>,
    deflection_mm: f64,
    binding: serde_json::Value,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn facet_has_area(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> bool {
    let u = sub(b, a);
    let v = sub(c, a);
    (0..3)
        .map(|i| {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            (u[j] * v[k] - u[k] * v[j]).powi(2)
        })
        .sum::<f64>()
        > 1e-20
}

fn mold_levels() -> Result<Vec<ChartProblem>, String> {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/mold-mesh.json");
    let bytes = std::fs::read(fixture).map_err(|err| format!("{fixture}: {err}"))?;
    let mesh: MoldMesh =
        serde_json::from_slice(&bytes).map_err(|err| format!("mold tessellation: {err}"))?;
    if mesh.positions.len() % 3 != 0 || mesh.indices.len() % 3 != 0 {
        return Err("mold tessellation has incomplete vertex or index triples".into());
    }
    let points: Vec<[f64; 3]> = mesh
        .positions
        .chunks_exact(3)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    let triangles = mesh
        .indices
        .chunks_exact(3)
        .map(|v| {
            let point = |i| points.get(i).copied().ok_or("bad mold facet index");
            Ok::<_, &str>([point(v[0])?, point(v[1])?, point(v[2])?])
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|&[a, b, c]| facet_has_area(a, b, c))
        .collect::<Vec<_>>();
    let options = ConstructionOptions::default();
    let cancel = || false;
    // The mesher writes coordinates rounded to 0.0001 mm. Include that reserve.
    let surface_error = mesh.deflection_mm + 0.0001;
    let target = PreparedRoughingTarget::prepare(
        SurfaceMesh {
            version: 1,
            units: "mm".into(),
            triangles: triangles.into(),
            surface_error_mm: surface_error,
            source: serde_json::json!({"file":"cam/samples/mold.step", "binding":mesh.binding}),
        },
        options.tolerance_mm,
        &cancel,
    )?;
    let [lo, hi] = mesh.bbox;
    let outer = rectangle([lo[0], lo[1]], [hi[0], hi[1]]).outer;
    let stock = PlanarRegion {
        version: 1,
        units: "mm".into(),
        name: "mold-stock".into(),
        boundary_error_mm: 0.,
        components: vec![Component {
            outer: Boundary {
                vertices: outer.into_iter().map(|p| [p[0], p[1], 0.]).collect(),
            },
            holes: vec![],
        }],
        source: serde_json::Value::Null,
    }
    .prepare(options)?;
    // The drafted cavity floor is at 23 mm. Start at stock top minus one
    // stepdown and end 0.3 mm above the feature floor, leaving a short last step.
    let levels = [hi[2] - 4., hi[2] - 8., 23.3];
    let mut work = 0;
    levels
        .into_iter()
        .map(|level| {
            let mut shadow = target.shadow(level, 0., &mut work, &cancel)?.region;
            // Select camlib's bounded integer offset for tessellated boundaries.
            shadow.source["adapter"] = serde_json::json!("mesh_roughing_stock_domain");
            // This expands the keep-out, so also reserve the bounded offset's
            // 0.002 mm rounding error and its built-in 0.002 mm inward shift.
            let retained = shadow
                .prepare(options)?
                .offset_prepared(-(0.3 + surface_error + 0.0041))?;
            let removable = stock.boolean_prepared(retained.region(), Boolean::Difference)?;
            let planar = removable.region().definition();
            let mut polygons = Vec::with_capacity(planar.components.len());
            for component in &planar.components {
                let convert = |boundary: &Boundary| -> Result<Vec<Point>, String> {
                    if boundary.vertices.iter().any(|p| p[2] != 0.) {
                        return Err(
                            "expected linear mold boundary after bounded integer construction"
                                .into(),
                        );
                    }
                    Ok(boundary.vertices.iter().map(|p| [p[0], p[1]]).collect())
                };
                polygons.push(Polygon {
                    outer: convert(&component.outer)?,
                    holes: component
                        .holes
                        .iter()
                        .map(convert)
                        .collect::<Result<Vec<_>, _>>()?,
                });
            }
            let region = Region {
                polygons,
                bands: vec![],
            };
            Ok(ChartProblem {
                name: "mold-levels".into(),
                level,
                stepdown_mm: if level == 23.3 {
                    hi[2] - 8. - level
                } else {
                    4.
                },
                domain: Domain::Plane,
                initial_material: region.clone(),
                region,
                tool_radius: 5.,
                target_deg: 60.,
                cutting_sense: CuttingSense::Climb,
                min_cut_radius: 2.5,
                metric: None,
                open_entry: None,
                entry_anchor: None,
                chart_origin: 0.,
                shell_scale: [1., 1.],
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_stock_transitions_from_bands_to_four_patches() {
        let levels = build("cylinder-band", None).unwrap();
        for band in &levels[..2] {
            assert_eq!(band.region.bands, [[0., 50.]]);
            assert!(band.region.polygons.is_empty());
        }
        for level in &levels[2..] {
            assert!(level.region.bands.is_empty());
            assert_eq!(level.region.polygons.len(), 4);
            let Domain::Periodic { period } = level.domain else {
                panic!("radial level must be periodic");
            };
            assert!(level.region.contains(level.domain, [25., 0.1]));
            assert!(level.region.contains(level.domain, [25., period - 0.1]));
            assert!(!level.region.contains(level.domain, [25., period / 8.]));
        }
    }

    #[test]
    fn mold_fixture_builds_nonempty_remaining_material_at_each_level() {
        let levels = build("mold-levels", None).unwrap();
        assert_eq!(
            levels.iter().map(|p| p.level).collect::<Vec<_>>(),
            [31., 27., 23.3]
        );
        for level in levels {
            assert!(!level.region.polygons.is_empty());
        }
    }
}
