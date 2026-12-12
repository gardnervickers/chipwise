//! One released saddle case per process, for stage and resource comparisons.
//! The setup origin, axes, and part coordinates coincide in these trials.
use super::*;
use chipwise_sim::motion::{Feed, JointMove};
use chipwise_toolpath::Span;
use std::collections::BTreeMap;

pub(super) fn run(case: Option<&str>) -> Result<(), Box<dyn Error>> {
    println!("{}", evaluate(case)?);
    Ok(())
}

fn evaluate(case: Option<&str>) -> Result<Value, Box<dyn Error>> {
    let (tool, raster) = match case {
        Some("scallop") => ("bm6", Scallop),
        Some("x") => ("bm3", Directed(Frame::X, false)),
        Some("y") => ("bm3", Directed(Frame::Y, false)),
        Some("uniform") => ("bm3", NormalOffset),
        _ => return Err("choose --probe scallop, x, y, or uniform".into()),
    };
    let part = Part::from_step(STEP)?;
    edited(
        prepare(&part, "pm728vt", tool, raster, Coupon::Saddle, Some(0.010))?,
        &part,
        true,
    )
}

type Segment = ([f64; 3], [f64; 3]);
fn linked(plan: &chipwise::Plan) -> Result<Vec<Segment>, String> {
    let mut segments = Vec::new();
    for span in plan.toolpaths("top").iter().flat_map(|path| &path.spans) {
        match span {
            Span::ConstantAxis { axis, moves } if (axis.get().z - 1.).abs() < 1e-9 => {
                for m in moves.iter().filter(|m| m.kind.is_cutting()) {
                    let points = m.curve.flatten(0.0005);
                    if points.len() < 2 {
                        return Err("unable to sample linked path".into());
                    }
                    segments.extend(
                        points
                            .windows(2)
                            .map(|p| (p[0].to_array(), p[1].to_array())),
                    );
                }
            }
            Span::Reposition { .. } | Span::Event(_) => (),
            _ => return Err("probe requires vertical constant-axis motion".into()),
        }
    }
    if segments.is_empty() {
        return Err("no linked cutting chords".into());
    }
    Ok(segments)
}

// Barycentric interpolation in XY. A vertical face gives no single height.
fn facet([x, y]: [f64; 2], [a, b, c]: [[f64; 3]; 3]) -> Option<f64> {
    let [a, b, c] = [a, b, c].map(Point3::from_array);
    let (u, v, q) = (b - a, c - a, Point3::new(x, y, 0.) - a);
    let det = u.cross(v).z;
    if det == 0. {
        return None;
    }
    let (s, t) = (q.cross(v).z / det, u.cross(q).z / det);
    (s >= -1e-10 && t >= -1e-10 && s + t <= 1. + 1e-10).then_some(a.z + s * u.z + t * v.z)
}

fn timing(moves: &[JointMove], peak: f64) -> Value {
    let mut seconds = BTreeMap::new();
    let mut runs = 0;
    let mut active = false;
    for m in moves {
        let cutting = !m.is_non_cutting() && m.tool.is_some();
        runs += usize::from(cutting && !active);
        active = cutting;
        if matches!(m.feed,Some(Feed::PerMin(f)) if f<peak) {
            let role = m
                .semantic
                .map_or_else(|| "Untagged".into(), |s| format!("{s:?}"));
            *seconds.entry(role).or_insert(0.) += m.t1 - m.t0;
        }
    }
    json!({"slow_s_by_role":seconds,"cutting_runs":runs})
}

pub(super) fn diagnostics(
    part: &Part,
    plan: &chipwise::Plan,
    setup: &chipwise::Simulation,
    trial: &Trial,
    radius: f64,
    peak: f64,
    fine: &Value,
) -> Result<Value, Box<dyn Error>> {
    let spacing = fine["spacing_mm"].as_f64().ok_or("missing spacing")?;
    let top = part.bounds().max[2];
    let mesh = chipwise::mesh::work_frame_mesh(part.inner(), plan.planned(), "top")?;
    let linked = linked(plan)?;
    let lowering = setup
        .replay()
        .lowering
        .as_ref()
        .ok_or("missing verified lowering")?;
    let moves = chipwise_sim::lowered::joint_moves(&lowering.setup().lowering.lowered);
    let lowered = reference::chords(setup, &moves, spacing, top)?;
    let decoded = reference::chords(setup, &setup.motion().moves, spacing, top)?;
    let mut points = Vec::new();
    for grid in fine["grids"].as_array().ok_or("missing grids")? {
        for key in ["low_xy", "high_xy"] {
            let xy: [f64; 2] = serde_json::from_value(grid[key].clone())?;
            let z = trial.coupon.design(xy[0], xy[1]).0;
            let imported = mesh
                .triangles
                .iter()
                .filter_map(|t| facet(xy, t.map(|v| mesh.vertices[v as usize])))
                .max_by(f64::total_cmp);
            let error = |chords: &[Segment]| {
                chords
                    .iter()
                    .fold(top, |h, &(a, b)| h.min(reference::height(xy, a, b, radius)))
                    - z
            };
            points.push(json!({"grid_offset":grid["offset_cells"],"extremum":key,"xy":xy,
               "mesh_mm":imported.map(|h|h-z),"linked_mm":error(&linked),"lowered_mm":error(&lowered),"decoded_mm":error(&decoded)}));
        }
    }
    let across = match trial.raster {
        Directed(Frame::X | Frame::XFromRight, _) | NormalOffset => Some(1),
        Directed(Frame::Y | Frame::YFromLeft, _) => Some(0),
        _ => None,
    };
    let cross = across.zip(trial.target).map(|(axis, target)| {
        relief::measure_axes(
            &decoded,
            radius,
            trial.pitch,
            target,
            |x, y| trial.coupon.design(x, y),
            spacing / 50.,
            axis..axis + 1,
        )
    });
    Ok(
        json!({"signed_error":points,"lowered":timing(&moves,peak),"decoded":timing(&setup.motion().moves,peak),
              "cross_feed":cross,"triangles":mesh.triangles.len(),"deflection_mm":part.inner().mesh["deflection_mm"]}),
    )
}

#[test]
fn facet_interpolates_slopes_in_either_orientation_and_preserves_trims() {
    let [a, b, c] = [[0., 0., 2.], [1., 0., 3.], [0., 1., 4.]];
    for tri in [[a, b, c], [c, b, a]] {
        assert_eq!(facet([0.25, 0.5], tri), Some(3.25));
        assert_eq!(facet([0.75, 0.75], tri), None);
    }
    assert_eq!(facet([0., 0.], [a, b, [0., 0., 3.]]), None);
}

#[test]
fn probe_reconstructs_the_decoded_grid_extrema_and_accounts_for_slow_feed() {
    let result = evaluate(Some("x")).unwrap();
    let diagnostic = &result["probe"];
    let points = diagnostic["signed_error"].as_array().unwrap();
    assert_eq!(points.len(), 4);
    for (i, point) in points.iter().enumerate() {
        let grid = &result["surface"][2]["grids"][i / 2];
        let error = point["decoded_mm"].as_f64().unwrap();
        assert_eq!(point["grid_offset"], grid["offset_cells"]);
        assert!(point["mesh_mm"].is_number());
        assert!(point["lowered_mm"].is_number());
        assert!(point["linked_mm"].is_number());
        let (measured, expected) = if i % 2 == 0 {
            ((-error).max(0.), &grid["max_gouge_mm"])
        } else {
            (error.max(0.), &grid["max_excess_mm"])
        };
        assert!((measured - expected.as_f64().unwrap()).abs() < 1e-10);
    }
    assert!(diagnostic["cross_feed"]["count"].as_u64().unwrap() > 0);
    let total: f64 = diagnostic["decoded"]["slow_s_by_role"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_f64().unwrap())
        .sum();
    assert!((total - result["slow_feed_s"].as_f64().unwrap()).abs() < 1e-8);
}
