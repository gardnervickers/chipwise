//! Rotary operations on round bar held on a rotary that carries the part.

use chipwise_tools::RotarySide;
use serde::{Deserialize, Serialize};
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
pub(crate) fn fit_wrapped_tool(kind: crate::spec::OpKind, geometry: &mut Value, part: &Part) {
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
    let Ok(machine) = catalogs::job_rotary_model(job) else {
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
    for index in 0..job.setups.len() {
        let Some(line) = turning_line(job, part, &job.setups[index])? else {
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
    }
    Ok(())
}

/// A setup's rotaryAxis setting: a picked face, a picked edge, or a point
/// and direction in model coordinates. Exactly one form is given.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AxisSetting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<[f64; 3]>,
}

impl AxisSetting {
    /// Read a setting, refusing any shape but one of the three forms.
    pub fn parse(value: &Value) -> Result<Self, String> {
        let refuse = || "rotaryAxis is a picked face, a picked edge, or a point and direction";
        let setting: Self = serde_json::from_value(value.clone()).map_err(|_| refuse())?;
        let line = setting.point.is_some() && setting.direction.is_some();
        let partial = setting.point.is_some() != setting.direction.is_some();
        let forms = usize::from(setting.face.is_some())
            + usize::from(setting.edge.is_some())
            + usize::from(line);
        if forms != 1 || partial {
            return Err(refuse().into());
        }
        Ok(setting)
    }
}

/// The number in a picked ID such as `face-3`, or a bare number.
fn picked(id: &Value, prefix: &str) -> Result<usize, String> {
    match id {
        Value::String(text) => text.strip_prefix(prefix).unwrap_or(text).parse().ok(),
        Value::Number(n) => n.as_u64().map(|n| n as usize),
        _ => None,
    }
    .ok_or_else(|| format!("rotaryAxis picks must be {prefix}N IDs"))
}

/// A setup's rotary line from its setting: a picked cylindrical or conical
/// face's axis, a picked straight edge's line or round edge's axis, or a
/// point and direction in model coordinates.
pub fn rotary_line(part: &Part, value: &Value) -> Result<crate::RotaryLine, String> {
    let setting = AxisSetting::parse(value)?;
    if let Some(face) = &setting.face {
        return face_line(part, picked(face, "face-")?);
    }
    if let Some(edge) = &setting.edge {
        let edge = picked(edge, "edge-")?;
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
    match (setting.point, setting.direction) {
        (Some(point), Some(direction)) => crate::RotaryLine::new(point, direction),
        _ => Err("rotaryAxis needs a point and a direction".into()),
    }
}

/// A round face's axis.
fn face_line(part: &Part, face: usize) -> Result<crate::RotaryLine, String> {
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
    crate::RotaryLine::new(read("origin")?, read("direction")?)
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

/// The line a setup turns the part about: its own rotary line, or bar
/// stock's axis, unless the setup holds the part still.
fn turning_line(
    job: &Job,
    part: &Part,
    setup: &crate::Setup,
) -> Result<Option<crate::RotaryLine>, String> {
    if setup.three_axis {
        return Ok(None);
    }
    let line = match setup.rotary_axis {
        Some(line) => Some(line),
        None => bar_line(job, part)?,
    };
    // Turned end for end, the line runs from the other end.
    Ok(match line {
        Some(line) if setup.rotary_reversed => Some(crate::RotaryLine::new(
            line.point,
            line.direction.map(|v| -v),
        )?),
        line => line,
    })
}

/// The job's stock as it is planned: a grown bar measured round the part
/// ([`crate::Stock::measured`]), and the end the first turning setup's
/// chuck holds sticking out past the part by at least the chuck's grip and
/// stick-out, so its jaws never close on the part.
pub fn held_stock(job: &Job, part: &Part) -> Result<crate::Stock, String> {
    let mut stock = job.stock.measured(part)?;
    let crate::Stock::Round { axis, .. } = stock else {
        return Ok(stock);
    };
    let measured = Job {
        stock: stock.clone(),
        ..Job::default()
    };
    for setup in &job.setups {
        let Some(chuck) = &setup.chuck else {
            continue;
        };
        let Some(line) = turning_line(&measured, part, setup)? else {
            continue;
        };
        // The chuck holds the end the line starts from.
        let end = usize::from(line.direction[axis.index()] < 0.);
        if let crate::Stock::Round { stick_out, .. } = &mut stock {
            stick_out[end] = stick_out[end].max(chuck.grip + chuck.stick_out);
        }
        break;
    }
    Ok(stock)
}

fn bar_line(job: &Job, part: &Part) -> Result<Option<crate::RotaryLine>, String> {
    Ok(match job.stock.bar(part.bbox)? {
        Some(bar) => Some(crate::RotaryLine::new(
            bar.start,
            std::array::from_fn(|i| bar.end[i] - bar.start[i]),
        )?),
        None => None,
    })
}

/// The line a setup's part turns about, for heights measured as radii from
/// it: the line in the model frame, the stock's and the part's extent along
/// it, the stock's outer radius and the part's nearest and farthest
/// vertices. None unless a table rotary carries the setup's part about a
/// set line or a bar's own axis.
pub(crate) fn height_line(
    job: &Job,
    part: &Part,
    setup: &crate::Setup,
) -> Result<Option<Value>, String> {
    let carried = catalogs::job_rotary_model(job)
        .ok()
        .and_then(|machine| machine.rotaries().first().map(|rotary| rotary.side))
        .is_some_and(|side| side == RotarySide::Table);
    if !carried {
        return Ok(None);
    }
    let Some(line) = turning_line(job, part, setup)? else {
        return Ok(None);
    };
    let measure = |point: [f64; 3]| {
        let along: f64 = (0..3)
            .map(|i| (point[i] - line.point[i]) * line.direction[i])
            .sum();
        let on = line.nearest(point);
        let radius = (0..3)
            .map(|i| (point[i] - on[i]).powi(2))
            .sum::<f64>()
            .sqrt();
        (along, radius)
    };
    let stock = job.stock.bounds(part.bbox)?;
    let (mut along, mut outer) = ([f64::INFINITY, f64::NEG_INFINITY], 0.0_f64);
    match job.stock.bar(part.bbox)? {
        Some(bar) => {
            for end in [bar.start, bar.end] {
                let (at, _) = measure(end);
                along = [along[0].min(at), along[1].max(at)];
            }
            outer = bar.radius;
        }
        None => {
            for corner in 0..8 {
                let point = std::array::from_fn(|axis| {
                    if corner >> axis & 1 == 0 {
                        stock.min[axis]
                    } else {
                        stock.max[axis]
                    }
                });
                let (at, radius) = measure(point);
                along = [along[0].min(at), along[1].max(at)];
                outer = outer.max(radius);
            }
        }
    }
    let positions: Vec<f64> =
        serde_json::from_value(part.mesh["positions"].clone()).unwrap_or_default();
    let (mut near, mut far) = (f64::INFINITY, 0.0_f64);
    for vertex in positions.chunks_exact(3) {
        let (_, radius) = measure([vertex[0], vertex[1], vertex[2]]);
        near = near.min(radius);
        far = far.max(radius);
    }
    if !near.is_finite() {
        near = 0.0;
    }
    Ok(Some(json!({
        "point": line.point,
        "direction": line.direction,
        "along": along,
        "stock_radius": outer,
        "model_min_radius": near,
        "model_max_radius": far,
    })))
}

/// The level of a setup document's rotary line along its tool axis, in its
/// chart. None without a line.
pub(crate) fn axis_level(document: &Value) -> Option<f64> {
    let point: [f64; 3] = serde_json::from_value(document["rotary_line"]["point"].clone()).ok()?;
    let origin: [f64; 3] = serde_json::from_value(document["origin_model"].clone()).ok()?;
    let up: [f64; 3] = serde_json::from_value(document["rotation"][2].clone()).ok()?;
    Some((0..3).map(|i| (point[i] - origin[i]) * up[i]).sum())
}

/// Where a suggested rotary line comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SuggestedFrom {
    /// The bar stock's axis.
    Bar,
    /// The axis of the part's largest cylindrical face that is not a bore.
    Cylinder,
    /// The longest side of the part's box, through its centre.
    LongestAxis,
}

/// The rotary line suggested for a part, what it was taken from and, for a
/// cylinder, which face.
pub fn suggested_line(
    job: &Job,
    part: &Part,
) -> Result<(crate::RotaryLine, SuggestedFrom, Option<String>), String> {
    if let Some(line) = bar_line(job, part)? {
        return Ok((line, SuggestedFrom::Bar, None));
    }
    // A bore's wall is not the part's outside: turning about it reaches
    // nothing across it.
    let bores: std::collections::BTreeSet<u64> = part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        .flat_map(|feature| feature["faces"].as_array().into_iter().flatten())
        .filter_map(Value::as_u64)
        .collect();
    let largest = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|face| face["kind"] == "cylinder")
        .filter(|face| face["id"].as_u64().is_none_or(|id| !bores.contains(&id)))
        .max_by(|a, b| {
            let area = |f: &Value| f["area"].as_f64().unwrap_or(0.0);
            area(a).total_cmp(&area(b))
        })
        .and_then(|face| face["id"].as_u64());
    if let Some(face) = largest
        && let Ok(line) = face_line(part, face as usize)
    {
        return Ok((line, SuggestedFrom::Cylinder, Some(format!("face-{face}"))));
    }
    let (min, max) = (part.bbox.min, part.bbox.max);
    let longest = (0..3)
        .max_by(|&a, &b| (max[a] - min[a]).total_cmp(&(max[b] - min[b])))
        .unwrap_or(0);
    let centre = std::array::from_fn(|i| (min[i] + max[i]) / 2.0);
    let direction = std::array::from_fn(|i| f64::from(u8::from(i == longest)));
    Ok((
        crate::RotaryLine::new(centre, direction)?,
        SuggestedFrom::LongestAxis,
        None,
    ))
}

/// A line the part could turn about: along one of the model's axes through
/// the centre of the part's box, the smallest bar that holds the part on it,
/// and the holes some angle about it points the tool down.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisCandidate {
    /// `x`, `y` or `z`.
    pub axis: &'static str,
    pub point: [f64; 3],
    pub direction: [f64; 3],
    /// The circle round the part's box across the axis, in mm.
    pub bar_diameter: f64,
    pub length: f64,
    /// Holes whose axis is square to the line, which an index reaches.
    pub holes_reached: usize,
    pub holes: usize,
}

/// The three model axes as rotary lines, for choosing one.
pub fn axis_candidates(part: &Part) -> Vec<AxisCandidate> {
    let (min, max) = (part.bbox.min, part.bbox.max);
    let centre: [f64; 3] = std::array::from_fn(|i| (min[i] + max[i]) / 2.0);
    let hole_axes: Vec<[f64; 3]> = part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        .filter_map(|feature| serde_json::from_value(feature["record"]["axis"].clone()).ok())
        .collect();
    ["x", "y", "z"]
        .into_iter()
        .enumerate()
        .map(|(along, name)| {
            let direction: [f64; 3] = std::array::from_fn(|i| f64::from(u8::from(i == along)));
            // The bar a grown round stock would be, measured round the part.
            let axis = [crate::BarAxis::X, crate::BarAxis::Y, crate::BarAxis::Z][along];
            let bar = crate::Stock::Round {
                axis,
                diameter: crate::Size::Grow(0.),
                length: crate::Size::Grow(0.),
                stick_out: [0.; 2],
            }
            .measured(part);
            let across = match bar {
                Ok(crate::Stock::Round {
                    diameter: crate::Size::Fixed(diameter),
                    ..
                }) => diameter,
                _ => (0..3)
                    .filter(|&i| i != along)
                    .map(|i| (max[i] - min[i]).powi(2))
                    .sum::<f64>()
                    .sqrt(),
            };
            let holes_reached = hole_axes
                .iter()
                .filter(|axis| {
                    let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
                    length > 0. && (axis[along] / length).abs() < 1e-6
                })
                .count();
            AxisCandidate {
                axis: name,
                point: centre,
                direction,
                bar_diameter: across,
                length: max[along] - min[along],
                holes_reached,
                holes: hole_axes.len(),
            }
        })
        .collect()
}

/// Whether a rotary line was set on the setup or suggested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AxisSource {
    Set,
    Suggested,
}

/// The snapshot echo of a setup's rotary line.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisView {
    pub point: [f64; 3],
    pub direction: [f64; 3],
    pub source: AxisSource,
    /// The picks a set line was made from, or a suggested cylinder's face.
    #[serde(flatten)]
    pub picked: AxisSetting,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_from: Option<SuggestedFrom>,
    /// The planner seats the zero on a set line, and on a bar's own axis.
    pub zero_on_axis: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zero_note: Option<&'static str>,
    /// The model axes it could be instead.
    pub candidates: Vec<AxisCandidate>,
}

/// The echo of a setup's rotary line on a machine whose table rotary
/// carries the part: the line, whether it was set or suggested and what it
/// came from, and whether the work zero sits on it. None on other machines.
pub fn axis_view(job: &Job, part: &Part, setting: &Value) -> Option<Value> {
    let machine = catalogs::job_rotary_model(job).ok()?;
    machine
        .rotaries()
        .first()
        .filter(|rotary| rotary.side == RotarySide::Table)?;
    let (line, source, picked, suggested_from) = if setting.is_null() {
        let (line, from, face) = suggested_line(job, part).ok()?;
        let picked = AxisSetting {
            face: face.map(Value::String),
            ..AxisSetting::default()
        };
        (line, AxisSource::Suggested, picked, Some(from))
    } else {
        let line = rotary_line(part, setting).ok()?;
        let parsed = AxisSetting::parse(setting).ok()?;
        let picked = AxisSetting {
            face: parsed.face,
            edge: parsed.edge,
            ..AxisSetting::default()
        };
        (line, AxisSource::Set, picked, None)
    };
    let zero_on_axis = !setting.is_null() || matches!(job.stock.bar(part.bbox), Ok(Some(_)));
    serde_json::to_value(AxisView {
        point: line.point,
        direction: line.direction,
        source,
        picked,
        suggested_from,
        zero_on_axis,
        zero_note: zero_on_axis.then_some(
            "The work zero sits on this axis, where a rotary is touched off. Its position along the axis is yours to choose.",
        ),
        candidates: axis_candidates(part),
    })
    .ok()
}

/// Radius below the bar's at which a coaxial cylinder is a floor to cut, in mm.
const FLOOR_DEPTH_MM: f64 = 0.01;
/// Angle and offset within which a cylinder shares the bar's axis.
const AXIS_TOLERANCE: f64 = 1e-6;
const AXIS_OFFSET_MM: f64 = 1e-3;
/// Cosine of the largest angle between a flat's normal and the direction
/// from the bar's axis to its centroid.
const FLAT_FACING: f64 = 0.5;
/// Holes wider than this are milled rather than drilled, in mm.
const MILLED_ABOVE_MM: f64 = 10.0;
/// Flats on at least this many sides make a bar's outside prismatic.
const PRISMATIC_SIDES: usize = 3;
/// How far the two halves of a hole cut from both ends overlap, in mm.
const HALF_OVERLAP_MM: f64 = 0.5;
/// How far below the part's outermost reach a flat may lie, in mm.
const FLAT_DEPTH_MM: f64 = 1e-3;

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

/// A rotary rough and a rotary finish template for the faces of a bar that
/// wrap around the rotary off its centreline, such as a cam lobe: cylinders
/// along the rotary that enclose it without sharing its axis. An axial hole
/// does not enclose the axis, and coaxial floors are wrapped pockets.
pub(crate) fn turned_surfaces(job: &Job, part: &Part) -> Result<Vec<Value>, String> {
    let Some(bar) = bar_line(job, part)? else {
        return Ok(Vec::new());
    };
    if !carries_bar(job, part)? {
        return Ok(Vec::new());
    }
    let vector = |value: &Value| serde_json::from_value::<[f64; 3]>(value.clone()).ok();
    let faces: Vec<u64> = part.analysis["faces"]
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
            (parallel.abs() >= 1.0 - AXIS_TOLERANCE
                && offset > AXIS_OFFSET_MM
                && offset < face["radius"].as_f64()?)
            .then_some(id)
        })
        .collect();
    if faces.is_empty() {
        return Ok(Vec::new());
    }
    Ok([targets::ROTARY_ROUGH, targets::ROTARY_FINISH]
        .into_iter()
        .map(|kind| {
            json!({
                "kind": kind,
                "faces": faces,
                "target_faces": faces,
                "target_key": "rotary-surface",
                // Turned surfaces go all the way round.
                "rotary_extent": "full_turn",
            })
        })
        .collect())
}

/// Whether the job is bar stock on a machine whose table rotary carries it,
/// and its first setup turns it.
/// Such a job is machined by turning the bar: wrapped and indexed cuts in
/// one setup, rather than three-axis passes and a second setup.
pub(crate) fn carries_bar(job: &Job, part: &Part) -> Result<bool, String> {
    // A job whose first setup holds the bar still is planned in three axes.
    let turned = job.setups.first().is_none_or(|setup| !setup.three_axis);
    Ok(turned
        && job.stock.bar(part.bbox)?.is_some()
        && catalogs::job_rotary_model(job)
            .ok()
            .and_then(|machine| machine.rotaries().first().map(|rotary| rotary.side))
            .is_some_and(|side| side == RotarySide::Table))
}

/// A roughing template for each flat face of a bar that faces across the
/// rotary rather than up, cut at the index that turns it toward the
/// spindle. Its floor finish waits on #59.
pub(crate) fn indexed_flats(job: &Job, part: &Part, up: [f64; 3]) -> Result<Vec<Value>, String> {
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    Ok(outer_flats(job, part)?
        .into_iter()
        .filter(|(_, normal)| dot(*normal, up) < 1.0 - AXIS_TOLERANCE)
        .map(|(id, normal)| {
            json!({
                "kind": targets::ROUGHING,
                "orientation": {"kind":"tool_axis", "axis": normal},
                "picked_faces": [id],
                "target_key": format!("indexed-flat-{id}"),
            })
        })
        .collect())
}

/// A rotary finish around the outside of a bar machined to a prismatic
/// shape: its outermost flats on at least three sides, with the rounded
/// corners between them, finished in one continuous pass as the bar turns
/// rather than flat by flat at its indexes. None for other bars.
pub(crate) fn outer_finish(job: &Job, part: &Part) -> Result<Vec<Value>, String> {
    let Some(bar) = bar_line(job, part)? else {
        return Ok(Vec::new());
    };
    let flats = outer_flats(job, part)?;
    if flats.len() < PRISMATIC_SIDES {
        return Ok(Vec::new());
    }
    let vector = |value: &Value| serde_json::from_value::<[f64; 3]>(value.clone()).ok();
    let distance = |point: [f64; 3]| {
        let on = bar.nearest(point);
        (0..3)
            .map(|i| (point[i] - on[i]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    // A corner rounds off the outside when it runs along the bar and its
    // surface lies farther from the bar's axis than its own axis does.
    let corners = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|face| face["kind"] == "cylinder")
        .filter_map(|face| {
            let id = face["id"].as_u64()?;
            let direction = vector(&face["direction"])?;
            let parallel: f64 = (0..3).map(|i| direction[i] * bar.direction[i]).sum();
            let origin = vector(&face["origin"])?;
            let centroid = vector(&face["centroid"])?;
            (parallel.abs() >= 1.0 - AXIS_TOLERANCE
                && distance(origin) > AXIS_OFFSET_MM
                && distance(centroid) > distance(origin))
            .then_some(id)
        });
    let faces: Vec<u64> = flats.iter().map(|(id, _)| *id).chain(corners).collect();
    Ok(vec![json!({
        "kind": targets::ROTARY_FINISH,
        "faces": faces,
        "target_faces": faces,
        "target_key": "rotary-outside",
        // One continuous pass all the way round the bar.
        "rotary_extent": "full_turn",
    })])
}

fn outer_flats(job: &Job, part: &Part) -> Result<Vec<(u64, [f64; 3])>, String> {
    let Some(bar) = bar_line(job, part)? else {
        return Ok(Vec::new());
    };
    if !carries_bar(job, part)? {
        return Ok(Vec::new());
    }
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    let positions: Vec<f64> =
        serde_json::from_value(part.mesh["positions"].clone()).unwrap_or_default();
    let indices: Vec<usize> =
        serde_json::from_value(part.mesh["indices"].clone()).unwrap_or_default();
    let vertex = |i: usize| -> [f64; 3] {
        std::array::from_fn(|k| positions.get(3 * i + k).copied().unwrap_or(0.0) - bar.point[k])
    };
    // How far the part reaches from the axis along a face's normal over
    // the face's own footprint: a seat or step sunk into a flat has the
    // flat standing above it there.
    let reach = |id: u64, normal: [f64; 3]| -> Option<f64> {
        let range = part.mesh["faces"].get(usize::try_from(id).ok()?)?;
        let (start, count) = (range[0].as_u64()? as usize, range[1].as_u64()? as usize);
        let across: [f64; 3] = std::array::from_fn(|i| {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            normal[j] * bar.direction[k] - normal[k] * bar.direction[j]
        });
        let plane = |p: [f64; 3]| (dot(p, bar.direction), dot(p, across));
        let mut bounds = [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for &i in indices.get(3 * start..3 * (start + count))? {
            let (u, v) = plane(vertex(i));
            bounds = [
                bounds[0].min(u),
                bounds[1].max(u),
                bounds[2].min(v),
                bounds[3].max(v),
            ];
        }
        let inside = |p: [f64; 3]| {
            let (u, v) = plane(p);
            u > bounds[0] + FLAT_DEPTH_MM
                && u < bounds[1] - FLAT_DEPTH_MM
                && v > bounds[2] + FLAT_DEPTH_MM
                && v < bounds[3] - FLAT_DEPTH_MM
        };
        Some(
            (0..positions.len() / 3)
                .map(vertex)
                .filter(|&p| inside(p))
                .map(|p| dot(p, normal))
                .fold(f64::NEG_INFINITY, f64::max),
        )
    };
    Ok(part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|face| face["kind"] == "plane")
        .filter_map(|face| {
            let id = face["id"].as_u64()?;
            let normal: [f64; 3] = serde_json::from_value(face["direction"].clone()).ok()?;
            let centroid: [f64; 3] = serde_json::from_value(face["centroid"].clone()).ok()?;
            // A flat faces away from the axis, roughly through its middle;
            // a pocket's radial wall faces around it instead. Holes and
            // seats in the flat move its centroid off its middle.
            let on = bar.nearest(centroid);
            let outward = crate::RotaryLine::new(on, std::array::from_fn(|i| centroid[i] - on[i]))
                .ok()?
                .direction;
            // Across the rotary, facing out from it, and the outermost face
            // that way rather than a seat or step sunk into it.
            let out = dot(std::array::from_fn(|i| centroid[i] - bar.point[i]), normal);
            (dot(normal, bar.direction).abs() <= AXIS_TOLERANCE
                && dot(normal, outward) >= FLAT_FACING
                && reach(id, normal).is_none_or(|reach| out >= reach - FLAT_DEPTH_MM))
            .then_some((id, normal))
        })
        .collect())
}

/// A drilling template for each hole of a bar whose axis crosses the rotary
/// and whose mouth does not face the spindle, drilled at the index that
/// turns its mouth to the spindle. Its geometry is placed in that index's chart when the
/// index is known (see [hole_in_chart]).
pub(crate) fn indexed_holes(job: &Job, part: &Part, up: [f64; 3]) -> Result<Vec<Value>, String> {
    let Some(bar) = bar_line(job, part)? else {
        return Ok(Vec::new());
    };
    if !carries_bar(job, part)? {
        return Ok(Vec::new());
    }
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    Ok(part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        .filter_map(|feature| {
            let record = &feature["record"];
            let axis: [f64; 3] = serde_json::from_value(record["axis"].clone()).ok()?;
            let id = feature["id"].as_str()?;
            // The record's axis runs from the mouth into the part.
            if dot(axis, bar.direction).abs() > AXIS_TOLERANCE {
                return None;
            }
            let template = |kind: crate::spec::OpKind, key: &str, record: &Value, axis: [f64; 3]| {
                json!({
                    "kind": kind,
                    "orientation": {"kind":"tool_axis", "axis": axis.map(|v| -v)},
                    "hole": record,
                    "features": [id],
                    "target_key": format!("indexed-{key}-{id}"),
                })
            };
            let plain = record["cbore"].is_null()
                && record["csink"].is_null()
                && record["spotface"].is_null();
            let depth = record["depth"].as_f64()?;
            // A plain hole through the bar too big to drill is milled
            // halfway from each end, turning the bar between, so neither
            // half needs the reach of the whole. The halves overlap a
            // little in the middle.
            if plain
                && record["bottom"] == "through"
                && record["diameter"].as_f64()? > MILLED_ABOVE_MM
            {
                let location: [f64; 3] = serde_json::from_value(record["location"].clone()).ok()?;
                let half = 0.5 * depth + HALF_OVERLAP_MM;
                let exit: [f64; 3] = std::array::from_fn(|i| location[i] + axis[i] * depth);
                // Each half is a blind flat-bottomed hole to just past the
                // middle.
                let mut near = record.clone();
                near["depth"] = json!(half);
                near["bottom"] = json!("flat");
                let mut far = near.clone();
                far["location"] = json!(exit);
                far["axis"] = json!(axis.map(|v| -v));
                return Some(vec![
                    template(crate::spec::targets::HOLES, "hole", &near, axis),
                    template(
                        crate::spec::targets::HOLES,
                        "hole-far",
                        &far,
                        axis.map(|v| -v),
                    ),
                ]);
            }
            // A hole whose mouth faces the spindle is drilled without
            // turning. A seat at the mouth is cut first; the drill then
            // passes through it from the mouth.
            (dot(axis, up) > -(1.0 - AXIS_TOLERANCE)).then(|| {
                let mut cuts = Vec::new();
                if record["cbore"].is_object() {
                    cuts.push(template(
                        crate::spec::targets::COUNTERBORE_KIND,
                        "cbore",
                        record,
                        axis,
                    ));
                }
                cuts.push(template(crate::spec::targets::HOLES, "hole", record, axis));
                cuts
            })
        })
        .flatten()
        .collect())
}

/// A drilling template for each hole the setup cannot drill from above,
/// at the index that turns its mouth to the spindle, on a part that is not
/// a bar: a 3+2 hole on a trunnion or a tilting table. Its geometry is
/// placed in that index's chart when the index is known (see
/// [hole_in_chart]).
pub(crate) fn tilted_holes(part: &Part, up: [f64; 3]) -> Vec<Value> {
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        .filter_map(|feature| {
            let record = &feature["record"];
            let axis: [f64; 3] = serde_json::from_value(record["axis"].clone()).ok()?;
            let id = feature["id"].as_str()?;
            // The record's axis runs from the mouth into the part. A hole
            // square to the setup is drilled from one of its sides.
            (dot(axis, up).abs() < 1.0 - AXIS_TOLERANCE).then(|| {
                json!({
                    "kind": crate::spec::targets::HOLES,
                    "orientation": {"kind":"tool_axis", "axis": axis.map(|v| -v)},
                    "hole": record,
                    "features": [id],
                    "target_key": format!("indexed-hole-{id}"),
                })
            })
        })
        .collect()
}

/// A hole template's geometry in an index chart given by a setup
/// document's rotation and origin, marked as authored in that chart: for
/// drilling, the hole from its mouth down through any seat there, with its
/// position, depth and diameter; for a counterbore, the seat itself.
pub(crate) fn hole_in_chart(template: &Value, setup: &Value) -> Result<Value, String> {
    let record = &template["hole"];
    let read = |key: &str| {
        serde_json::from_value::<[f64; 3]>(record[key].clone())
            .map_err(|_| format!("hole {key} is missing"))
    };
    let location = read("location")?;
    let rows: [[f64; 3]; 3] = serde_json::from_value(setup["rotation"].clone())
        .map_err(|error| format!("index rotation: {error}"))?;
    let origin: [f64; 3] = serde_json::from_value(setup["origin_model"].clone())
        .map_err(|error| format!("index origin: {error}"))?;
    let chart: [f64; 3] =
        std::array::from_fn(|i| (0..3).map(|j| rows[i][j] * (location[j] - origin[j])).sum());
    let number = |key: &str| {
        record[key]
            .as_f64()
            .ok_or_else(|| format!("hole {key} is missing"))
    };
    let mouth = chart[2];
    let seat = &record["cbore"];
    if template["kind"] == crate::spec::targets::COUNTERBORE_KIND {
        let size = |key: &str| {
            seat[key]
                .as_f64()
                .ok_or_else(|| format!("hole counterbore {key} is missing"))
        };
        return Ok(json!({
            "kind": crate::spec::targets::COUNTERBORE_KIND,
            "diameter": size("diameter")?,
            "top_z": mouth,
            "floor_z": mouth - size("depth")?,
            "centers": [[chart[0], chart[1]]],
            "features": template["features"],
            "target_key": template["target_key"],
            "index_chart": true,
        }));
    }
    // The drill enters at the mouth and runs on below any seat there.
    let seat_depth = seat["depth"].as_f64().unwrap_or(0.0);
    let mut geometry = json!({
        "kind": crate::spec::targets::HOLES,
        "diameter": number("diameter")?,
        "top_z": mouth,
        "bore_top_z": mouth,
        "bottom_z": mouth - seat_depth - number("depth")?,
        "bottom": record["bottom"],
        "centers": [[chart[0], chart[1]]],
        "features": template["features"],
        "target_key": template["target_key"],
        "index_chart": true,
    });
    if record["bottom"] == "through" {
        geometry["exit_clear_mm"] = Value::Null;
    }
    Ok(geometry)
}

/// The hole features the first setup drills at an index.
pub(crate) fn indexed_hole_features(
    job: &Job,
    part: &Part,
) -> Result<std::collections::HashSet<String>, String> {
    let Some(first) = job.setups.first() else {
        return Ok(std::collections::HashSet::new());
    };
    let mut first = first.clone();
    crate::settings::configure_setup(job, true, &mut first);
    let up = crate::plan::setup_coordinates(part.bbox, &job.stock, &first)?.rotation[2];
    Ok(indexed_holes(job, part, up)?
        .iter()
        .flat_map(|template| template["features"].as_array().cloned().unwrap_or_default())
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect())
}

#[cfg(test)]
mod three_axis_tests {
    use crate::{
        BarAxis, Job, Planner, Setup, Size, Stock, Workholding, analyse_step, engine::NextRegistry,
    };

    /// Round stock on a machine with a rotary turns about the bar unless the
    /// setup holds it still: then its zero stays where its origin puts it
    /// and no turning line is planned (#205).
    #[test]
    fn a_three_axis_setup_holds_round_stock_still() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let job = |three_axis: bool| Job {
            machine: "pm728vt".into(),
            workholding: Some(Workholding::None),
            stock: Stock::Round {
                axis: BarAxis::X,
                diameter: Size::Grow(1.),
                length: Size::Grow(1.),
                stick_out: [0.; 2],
            },
            setups: vec![Setup {
                three_axis,
                ..Setup::default()
            }],
            ..Job::default()
        };
        let outline = |three_axis| {
            Planner::default()
                .outline(&part, job(three_axis), &NextRegistry::default())
                .unwrap()
        };
        let turned = outline(false);
        assert!(turned.plan["setups"][0]["rotary_line"].is_object());
        let still = outline(true);
        assert!(still.plan["setups"][0]["rotary_line"].is_null());
        assert!(still.job.setups[0].three_axis);
        assert!(still.job.setups[0].origin.custom.is_none());
    }

    /// A chuck and tailstock hold a setup turning on the rotary: the chuck's
    /// body behind the stock's chuck end, its jaws beside the bar over its
    /// grip, the tailstock beyond the other end, none overlapping the stock. A setup held
    /// still has no rotary line for them (#205).
    #[test]
    fn a_chuck_and_tailstock_hold_a_turning_setup() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let chuck: crate::fixtures::Chuck =
            serde_json::from_value(serde_json::json!({"tailstock":true})).unwrap();
        let job = |three_axis: bool| Job {
            machine: "pm728vt".into(),
            workholding: Some(Workholding::None),
            stock: Stock::Round {
                axis: BarAxis::X,
                diameter: Size::Grow(1.),
                length: Size::Grow(1.),
                stick_out: [0.; 2],
            },
            setups: vec![Setup {
                three_axis,
                chuck: Some(chuck.clone()),
                ..Setup::default()
            }],
            ..Job::default()
        };
        let planned = Planner::default()
            .outline(&part, job(false), &NextRegistry::default())
            .unwrap();
        let fixtures = planned.plan["setups"][0]["fixtures"].as_array().unwrap();
        let size = |id: &str| -> [f64; 3] {
            let item = fixtures.iter().find(|item| item["id"] == id).unwrap();
            std::array::from_fn(|i| {
                item["max"][i].as_f64().unwrap() - item["min"][i].as_f64().unwrap()
            })
        };
        // The bar runs along the setup's X: the body 60 behind the stock, and
        // four jaws beside the bar over its 10 of grip; the drawn cylinder
        // spans both.
        let chuck_size = size("chuck");
        assert!((chuck_size[0] - 60.).abs() < 1e-9, "{chuck_size:?}");
        assert!((chuck_size[1] - 125.).abs() < 1e-9 && (chuck_size[2] - 125.).abs() < 1e-9);
        let chuck_item = fixtures.iter().find(|item| item["id"] == "chuck").unwrap();
        assert_eq!(chuck_item["cylinder"]["radius"], 62.5);
        let drawn = &chuck_item["cylinder"];
        let span = (drawn["end"][0].as_f64().unwrap() - drawn["start"][0].as_f64().unwrap()).abs();
        assert!((span - 70.).abs() < 1e-9, "{span}");
        let jaws: Vec<_> = fixtures.iter().filter(|item| item["partOf"] == "chuck").collect();
        assert_eq!(jaws.len(), 4);
        // Workholding, not keep-outs that transfers rise over.
        assert!(fixtures.iter().all(|item| !crate::engine::environment::is_keep_out(item, "op")));
        // Nothing that holds the bar overlaps it (the plan rounds the stock
        // to 0.1 µm).
        let stock = &planned.plan["setups"][0]["stock"];
        let at = |value: &serde_json::Value, i: usize| value[i].as_f64().unwrap();
        for item in fixtures {
            let id = &item["id"];
            if *id != "tailstock" && *id != "chuck" {
                assert!((size(id.as_str().unwrap())[0] - 10.).abs() < 1e-9, "{item}");
            }
            let overlaps = (0..3).all(|i| {
                at(&item["min"], i) < at(&stock["max"], i) - 1e-3
                    && at(&item["max"], i) > at(&stock["min"], i) + 1e-3
            });
            assert!(!overlaps, "{item} overlaps the stock {stock}");
        }
        let tail = size("tailstock");
        assert!(
            (tail[0] - 80.).abs() < 1e-9 && (tail[1] - 40.).abs() < 1e-9,
            "{tail:?}"
        );
        // The chuck holds the stock's -X end; turned end for end, its +X end.
        let chuck_x = |planned: &crate::Planned| {
            let setup = &planned.plan["setups"][0];
            let chuck = setup["fixtures"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == "chuck")
                .unwrap()
                .clone();
            let at = |value: &serde_json::Value| value.as_f64().unwrap();
            (
                at(&chuck["min"][0]) < at(&setup["part_bounds"]["min"][0]),
                at(&chuck["max"][0]) > at(&setup["part_bounds"]["max"][0]),
            )
        };
        assert_eq!(chuck_x(&planned), (true, false));
        // The held end sticks out its grip and 10 mm more, so the jaws stop
        // 10 mm short of the part; the bar's other end grows by 1.
        let bounds = &planned.plan["setups"][0]["part_bounds"];
        let reach = jaws
            .iter()
            .map(|jaw| at(&jaw["max"], 0))
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((at(&bounds["min"], 0) - reach - 11.).abs() < 1e-3, "{reach} {bounds}");
        assert!((at(&stock["max"], 0) - at(&bounds["max"], 0) - 1.).abs() < 1e-3);
        let mut reversed = job(false);
        reversed.setups[0].rotary_reversed = true;
        let planned = Planner::default()
            .outline(&part, reversed, &NextRegistry::default())
            .unwrap();
        assert_eq!(chuck_x(&planned), (false, true));
        let refused = Planner::default()
            .outline(&part, job(true), &NextRegistry::default())
            .err()
            .unwrap();
        assert!(refused.contains("rotary axis"), "{refused}");
    }

    /// A grown bar is the circle round the part, not round its bounds: a
    /// Ø24 round part in a bar grown by nothing is Ø24, where the circle
    /// round its 24 mm square bounds would be Ø33.9.
    #[test]
    fn a_grown_bar_is_measured_round_the_part() {
        let ring: Vec<f64> = (0..32)
            .flat_map(|step| {
                let (sin, cos) = chipwise_trig::sin_cos(f64::from(step) * std::f64::consts::TAU / 32.);
                [0., 12. * cos, 12. * sin, 40., 12. * cos, 12. * sin]
            })
            .collect();
        let part = crate::Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: crate::Bounds {
                min: [0., -12., -12.],
                max: [40., 12., 12.],
            },
            analysis: serde_json::json!({}),
            mesh: serde_json::json!({ "positions": ring }),
        };
        let grown = |grow: f64| Stock::Round {
            axis: BarAxis::X,
            diameter: Size::Grow(grow),
            length: Size::Grow(0.),
            stick_out: [0.; 2],
        };
        let radius = |stock: Stock| stock.measured(&part).unwrap().bar(part.bbox).unwrap().unwrap().radius;
        assert!((radius(grown(0.)) - 12.).abs() < 1e-9);
        assert!((radius(grown(1.5)) - 13.5).abs() < 1e-9);
        // Unmeasured, the bounds' circle stands.
        assert!((grown(0.).bar(part.bbox).unwrap().unwrap().radius - 288f64.sqrt()).abs() < 1e-9);
    }

    /// The machine profile's rotary sign is reported unverified; a job that
    /// states the sign reverses the rotary in its kinematics (#205).
    #[test]
    fn a_job_states_which_way_the_rotary_turns() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let job = |sign: Option<f64>| {
            let mut job = Job {
                machine: "pm728vt".into(),
                workholding: Some(Workholding::None),
                setups: vec![Setup::default()],
                ..Job::default()
            };
            job.machine_overrides.rotary_sign = sign;
            job
        };
        let outline = |sign| {
            Planner::default()
                .outline(&part, job(sign), &NextRegistry::default())
                .unwrap()
        };
        let profile = outline(None);
        assert_eq!(
            profile.plan["job_settings"]["rotarySign"],
            serde_json::json!({"value":1.0,"source":"machine","verified":false})
        );
        let stated = outline(Some(-1.));
        assert_eq!(
            stated.plan["job_settings"]["rotarySign"],
            serde_json::json!({"value":-1.0,"source":"job","verified":true})
        );
        let turns = |sign| {
            crate::catalogs::job_rotary_model(&job(sign))
                .unwrap()
                .rotaries()[0]
                .sign
        };
        assert_eq!((turns(None), turns(Some(-1.))), (1., -1.));
        assert!(crate::catalogs::job_rotary_model(&job(Some(0.5))).is_err());
    }

    /// A block's bores are not its outside: the suggested rotary line is
    /// the block's longest side, and each model axis is offered with the bar
    /// it needs and the holes an index about it reaches.
    #[test]
    fn a_rotary_line_is_not_suggested_along_a_bore() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let job = Job {
            machine: "pm728vt".into(),
            ..Job::default()
        };
        let (line, from, _) = super::suggested_line(&job, &part).unwrap();
        assert_eq!(from, super::SuggestedFrom::LongestAxis);
        assert_eq!(line.direction, [1., 0., 0.]);
        let candidates = super::axis_candidates(&part);
        let reached: Vec<_> = candidates
            .iter()
            .map(|c| (c.axis, c.holes_reached, c.holes))
            .collect();
        assert_eq!(reached, [("x", 1, 1), ("y", 1, 1), ("z", 0, 1)]);
        // The circle round the 30 x 12 section.
        assert!((candidates[0].bar_diameter - (30f64.powi(2) + 12f64.powi(2)).sqrt()).abs() < 1e-9);
    }
}
