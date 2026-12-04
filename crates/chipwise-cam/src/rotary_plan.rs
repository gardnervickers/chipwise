//! Rotary operations on round bar held on a rotary that carries the part.

use chipwise_tools::RotarySide;
use serde_json::{Value, json};

use crate::{Job, Part, catalogs, spec::targets};

/// Largest cutter for a wrapped floor, as a fraction of its narrowest span,
/// leaving room for the rows and the wall passes on either side.
const TOOL_FIT: f64 = 0.75;

/// The largest cutter diameter that fits a coaxial cylindrical floor face:
/// within its narrowest span, and no more than its radius, which keeps the
/// cutter's end face on the floor across its width.
pub(crate) fn floor_tool_limit(part: &Part, face: u64) -> Option<f64> {
    let record = part.analysis["faces"]
        .as_array()?
        .iter()
        .find(|record| record["id"].as_u64() == Some(face))?;
    if record["kind"] != "cylinder" {
        return None;
    }
    let radius = record["radius"].as_f64()?;
    // A cylinder cut short around its axis is recognized with its sweep;
    // otherwise it runs all the way around. Its length follows from its area.
    let sweep = part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == "cylindrical_profiles")
        .filter(|feature| {
            feature["faces"]
                .as_array()
                .is_some_and(|faces| faces.iter().any(|id| id.as_u64() == Some(face)))
        })
        .find_map(|feature| feature["record"]["sweep"].as_f64())
        .unwrap_or(std::f64::consts::TAU);
    let length = record["area"].as_f64()? / (sweep * radius);
    Some((TOOL_FIT * length.min(sweep * radius)).min(radius))
}

/// Give a wrapped pocket's target the largest cutter that fits its floor,
/// so the tool chosen for a picked floor can cut it.
pub(crate) fn fit_wrapped_tool(kind: &str, geometry: &mut Value, part: &Part) {
    if kind != targets::WRAPPED_POCKET || !geometry["max_tool_diameter"].is_null() {
        return;
    }
    let face = geometry["floor_face"].as_u64().or_else(|| {
        match geometry["faces"].as_array().map(Vec::as_slice) {
            Some([face]) => face.as_u64(),
            _ => None,
        }
    });
    if let Some(limit) = face.and_then(|face| floor_tool_limit(part, face)) {
        geometry["max_tool_diameter"] = json!(limit);
    }
}

/// Place each setup's work zero on the setup's rotary line, keeping the
/// zero's position along the line. The line must run along the machine's
/// table rotary in the setup's work frame; the zero is placed so that the
/// line passes through the rotary's pivot, where a 4th axis is touched off.
/// A machine without a table rotary leaves the setups unchanged.
pub(crate) fn seat_on_rotary(job: &mut Job, part: &Part) -> Result<(), String> {
    let Ok(machine) = catalogs::rotary_machine_model(&job.machine) else {
        return Ok(());
    };
    let Some(rotary) = machine
        .rotaries()
        .first()
        .filter(|rotary| rotary.side == RotarySide::Table)
    else {
        return Ok(());
    };
    let along = rotary.direction.get().to_array();
    // Bar stock turns about its own axis unless a setup says otherwise.
    let bar = bar_line(job, part)?;
    for index in 0..job.setups.len() {
        let Some(line) = job.setups[index].rotary_axis.or(bar) else {
            continue;
        };
        let mut setup = job.setups[index].clone();
        crate::settings::configure_setup(job, index == 0, &mut setup);
        let coords = crate::plan::setup_coordinates(part.bbox, &job.stock, &setup)?;
        let rows = coords.rotation;
        let work = |v: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|i| (0..3).map(|j| rows[i][j] * v[j]).sum())
        };
        let model = |v: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| (0..3).map(|i| rows[i][j] * v[i]).sum())
        };
        let direction = work(line.direction);
        let parallel: f64 = (0..3).map(|i| direction[i] * along[i]).sum();
        if parallel.abs() < 1.0 - 1e-6 {
            return Err(format!(
                "Setup {}: the rotation axis does not run along the machine's {} axis in this setup. Choose a setup side that lays it along the rotary, or another axis.",
                job.setups[index].id,
                rotary.name.as_str().to_ascii_uppercase(),
            ));
        }
        // The pivot's offset across the rotary, in work coordinates.
        let pivot = rotary.pivot;
        let lengthwise: f64 = (0..3).map(|i| pivot[i] * along[i]).sum();
        let across = model(std::array::from_fn(|i| pivot[i] - lengthwise * along[i]));
        let on = line.nearest(coords.origin_model);
        let zero: [f64; 3] = std::array::from_fn(|i| on[i] - across[i]);
        job.setups[index].origin.custom = Some(zero);
        if index == 0
            && let Some(origin) = job.origin.as_mut()
        {
            origin.custom = Some(zero);
        }
    }
    Ok(())
}

/// A setup's rotary line from its setting: `{point, direction}` in model
/// coordinates, `{face}` for a picked cylindrical face's axis, or `{edge}`
/// for a picked straight edge's line or a round edge's axis.
pub fn rotary_line(part: &Part, value: &Value) -> Result<crate::RotaryLine, String> {
    let triple = |key: &str| -> Result<[f64; 3], String> {
        serde_json::from_value(value[key].clone())
            .map_err(|_| format!("rotaryAxis {key} must be three numbers"))
    };
    let index = |key: &str, prefix: &str| -> Result<Option<usize>, String> {
        match &value[key] {
            Value::Null => Ok(None),
            Value::String(id) => id
                .strip_prefix(prefix)
                .unwrap_or(id)
                .parse()
                .map(Some)
                .map_err(|_| format!("rotaryAxis {key} must be a {prefix}N ID")),
            Value::Number(n) => Ok(n.as_u64().map(|n| n as usize)),
            _ => Err(format!("rotaryAxis {key} must be a {prefix}N ID")),
        }
    };
    if let Some(face) = index("face", "face-")? {
        let record = part.analysis["faces"]
            .as_array()
            .and_then(|faces| faces.iter().find(|f| f["id"].as_u64() == Some(face as u64)))
            .ok_or_else(|| format!("Face {face} is not in the part"))?;
        if record["kind"] != "cylinder" && record["kind"] != "cone" {
            return Err(format!(
                "Face {face} is not round. Pick a cylindrical face or an edge to turn about."
            ));
        }
        let read = |key: &str| {
            serde_json::from_value::<[f64; 3]>(record[key].clone())
                .map_err(|_| format!("Face {face} has no {key}"))
        };
        return crate::RotaryLine::new(read("origin")?, read("direction")?);
    }
    if let Some(edge) = index("edge", "edge-")? {
        let points: Vec<[f64; 3]> = part.mesh["edges"]
            .get(edge)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Edge {edge} is not in the part"))?
            .chunks_exact(3)
            .map(|p| std::array::from_fn(|i| p[i].as_f64().unwrap_or(f64::NAN)))
            .collect();
        return edge_line(&points).ok_or_else(|| {
            format!("Edge {edge} is neither straight nor round. Pick another edge or a face.")
        });
    }
    crate::RotaryLine::new(triple("point")?, triple("direction")?)
}

/// A straight edge's line, or the axis of a round edge through its centre.
fn edge_line(points: &[[f64; 3]]) -> Option<crate::RotaryLine> {
    let sub = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| a[i] - b[i]) };
    let cross = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| -> f64 { (0..3).map(|i| a[i] * b[i]).sum() };
    let (&first, &last) = (points.first()?, points.last()?);
    if points.iter().any(|p| p.iter().any(|v| !v.is_finite())) || points.len() < 2 {
        return None;
    }
    let chord = sub(last, first);
    let length = dot(chord, chord).sqrt();
    let straight = length > 1e-6
        && points.iter().all(|&p| {
            let offset = cross(sub(p, first), chord);
            dot(offset, offset).sqrt() / length <= EDGE_TOLERANCE_MM
        });
    if straight {
        return crate::RotaryLine::new(first, chord).ok();
    }
    // A round edge: the circle through three spread points, checked against all.
    let n = points.len();
    let (a, b, c) = (points[0], points[n / 3], points[2 * n / 3]);
    let (u, v) = (sub(b, a), sub(c, a));
    let normal = cross(u, v);
    let area = dot(normal, normal);
    if area <= 1e-12 {
        return None;
    }
    // Circumcentre: a + (|u|² (v × n) + |v|² (n × u)) / (2 |n|²).
    let numerator: [f64; 3] = {
        let uu = dot(u, u);
        let vv = dot(v, v);
        let vn = cross(v, normal);
        let nu = cross(normal, u);
        std::array::from_fn(|i| uu * vn[i] + vv * nu[i])
    };
    let centre: [f64; 3] = std::array::from_fn(|i| a[i] + numerator[i] / (2.0 * area));
    let radius = dot(sub(a, centre), sub(a, centre)).sqrt();
    let round = points.iter().all(|&p| {
        let off = sub(p, centre);
        (dot(off, off).sqrt() - radius).abs() <= EDGE_TOLERANCE_MM
            && dot(off, normal).abs() / area.sqrt() <= EDGE_TOLERANCE_MM
    });
    round
        .then(|| crate::RotaryLine::new(centre, normal).ok())
        .flatten()
}

/// How far a picked edge may stray from a line or circle, in millimetres.
const EDGE_TOLERANCE_MM: f64 = 0.01;

fn bar_line(job: &Job, part: &Part) -> Result<Option<crate::RotaryLine>, String> {
    Ok(match job.stock.bar(part.bbox)? {
        Some(bar) => Some(crate::RotaryLine::new(
            bar.start,
            std::array::from_fn(|i| bar.end[i] - bar.start[i]),
        )?),
        None => None,
    })
}

/// The rotary line suggested for a part, and what it was taken from: the
/// bar stock's axis, the axis of the largest cylindrical face, or the
/// longest side of the part's box through its centre.
pub fn suggested_line(job: &Job, part: &Part) -> Result<(crate::RotaryLine, Value), String> {
    if let Some(line) = bar_line(job, part)? {
        return Ok((line, json!({"from":"bar"})));
    }
    let largest = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|face| face["kind"] == "cylinder")
        .max_by(|a, b| {
            let area = |f: &Value| f["area"].as_f64().unwrap_or(0.0);
            area(a).total_cmp(&area(b))
        });
    if let Some(face) = largest
        && let Ok(line) = rotary_line(part, &json!({"face":face["id"]}))
    {
        return Ok((
            line,
            json!({"from":"cylinder", "face":format!("face-{}", face["id"])}),
        ));
    }
    let (min, max) = (part.bbox.min, part.bbox.max);
    let longest = (0..3)
        .max_by(|&a, &b| (max[a] - min[a]).total_cmp(&(max[b] - min[b])))
        .unwrap_or(0);
    let centre = std::array::from_fn(|i| (min[i] + max[i]) / 2.0);
    let direction = std::array::from_fn(|i| f64::from(u8::from(i == longest)));
    Ok((
        crate::RotaryLine::new(centre, direction)?,
        json!({"from":"longestAxis"}),
    ))
}

/// The snapshot echo of a setup's rotary line on a machine whose table
/// rotary carries the part: the line, whether it was set or suggested and
/// what it came from, and whether the work zero sits on it. None on other
/// machines.
pub fn axis_view(job: &Job, part: &Part, setting: &Value) -> Option<Value> {
    let machine = catalogs::rotary_machine_model(&job.machine).ok()?;
    machine
        .rotaries()
        .first()
        .filter(|rotary| rotary.side == RotarySide::Table)?;
    let (line, mut view) = if setting.is_null() {
        let (line, from) = suggested_line(job, part).ok()?;
        let mut view = json!({"source":"suggested", "suggestedFrom":from["from"]});
        if let Some(face) = from.get("face") {
            view["face"] = face.clone();
        }
        (line, view)
    } else {
        let line = rotary_line(part, setting).ok()?;
        let mut view = json!({"source":"set"});
        for key in ["face", "edge"] {
            if !setting[key].is_null() {
                view[key] = setting[key].clone();
            }
        }
        (line, view)
    };
    view["point"] = json!(line.point);
    view["direction"] = json!(line.direction);
    // The planner seats the zero on a set line, and on a bar's own axis.
    let on_axis = !setting.is_null() || matches!(job.stock.bar(part.bbox), Ok(Some(_)));
    view["zeroOnAxis"] = json!(on_axis);
    if on_axis {
        view["zeroNote"] = json!(
            "The work zero sits on this axis, where a rotary is touched off. Its position along the axis is yours to choose."
        );
    }
    Some(view)
}

/// Radius below the bar's at which a coaxial cylinder is a floor to cut, in mm.
const FLOOR_DEPTH_MM: f64 = 0.01;
/// Angle and offset within which a cylinder shares the bar's axis.
const AXIS_TOLERANCE: f64 = 1e-6;
const AXIS_OFFSET_MM: f64 = 1e-3;
/// How closely a flat must face straight out from the bar's axis.
const FLAT_TOLERANCE: f64 = 1e-3;

/// One wrapped pocket template per coaxial cylindrical floor below the bar's
/// surface, such as a groove, a turned step or a pocket with radial walls.
/// None unless the job is bar stock on a machine whose table rotary carries it.
pub(crate) fn wrapped_floors(job: &Job, part: &Part) -> Result<Vec<Value>, String> {
    let Some(bar) = bar_line(job, part)? else {
        return Ok(Vec::new());
    };
    let Some(radius) = job.stock.bar(part.bbox)?.map(|bar| bar.radius) else {
        return Ok(Vec::new());
    };
    if !carries_bar(job, part)? {
        return Ok(Vec::new());
    }
    let vector = |value: &Value| serde_json::from_value::<[f64; 3]>(value.clone()).ok();
    Ok(part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|face| face["kind"] == "cylinder")
        .filter_map(|face| {
            let id = face["id"].as_u64()?;
            let direction = crate::RotaryLine::new([0.0; 3], vector(&face["direction"])?)
                .ok()?
                .direction;
            let origin = vector(&face["origin"])?;
            let parallel: f64 = (0..3).map(|i| direction[i] * bar.direction[i]).sum();
            let on = bar.nearest(origin);
            let offset = (0..3)
                .map(|i| (origin[i] - on[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            let coaxial = parallel.abs() >= 1.0 - AXIS_TOLERANCE && offset <= AXIS_OFFSET_MM;
            (coaxial && face["radius"].as_f64()? < radius - FLOOR_DEPTH_MM).then(|| {
                let mut template = json!({
                    "kind": targets::WRAPPED_POCKET,
                    "floor_face": id,
                    "target_faces": [id],
                    "target_key": format!("wrapped-{id}"),
                });
                if let Some(limit) = floor_tool_limit(part, id) {
                    template["max_tool_diameter"] = json!(limit);
                }
                template
            })
        })
        .collect())
}

/// Whether the job is bar stock on a machine whose table rotary carries it.
/// Such a job is machined by turning the bar: wrapped and indexed cuts in
/// one setup, rather than three-axis passes and a second setup.
pub(crate) fn carries_bar(job: &Job, part: &Part) -> Result<bool, String> {
    Ok(job.stock.bar(part.bbox)?.is_some()
        && catalogs::rotary_machine_model(&job.machine)
            .ok()
            .and_then(|machine| machine.rotaries().first().map(|rotary| rotary.side))
            .is_some_and(|side| side == RotarySide::Table))
}

/// A roughing template for each flat face of a bar that faces across the
/// rotary rather than up, cut at the index that turns it toward the
/// spindle. Its floor finish waits on #58: on a bar blank the finishing
/// depth check cannot yet certify the stock the roughing leaves.
pub(crate) fn indexed_flats(job: &Job, part: &Part, up: [f64; 3]) -> Result<Vec<Value>, String> {
    let Some(bar) = bar_line(job, part)? else {
        return Ok(Vec::new());
    };
    if !carries_bar(job, part)? {
        return Ok(Vec::new());
    }
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    Ok(part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|face| face["kind"] == "plane")
        .filter_map(|face| {
            let id = face["id"].as_u64()?;
            let normal: [f64; 3] = serde_json::from_value(face["direction"].clone()).ok()?;
            let centroid: [f64; 3] = serde_json::from_value(face["centroid"].clone()).ok()?;
            // A flat faces away from the axis through its middle; a pocket's
            // radial wall faces around it instead.
            let on = bar.nearest(centroid);
            let outward = crate::RotaryLine::new(on, std::array::from_fn(|i| centroid[i] - on[i]))
                .ok()?
                .direction;
            // Across the rotary, facing out from it, and not already facing
            // the spindle.
            (dot(normal, bar.direction).abs() <= AXIS_TOLERANCE
                && dot(normal, outward) >= 1.0 - FLAT_TOLERANCE
                && dot(normal, up) < 1.0 - AXIS_TOLERANCE)
                .then(|| {
                    json!({
                        "kind": targets::ROUGHING,
                        "orientation": {"kind":"tool_axis", "axis": normal},
                        "picked_faces": [id],
                        "target_key": format!("indexed-flat-{id}"),
                    })
                })
        })
        .collect())
}
