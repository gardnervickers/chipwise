//! Cam plan + tool library -> camlib jobs: which tool cuts each operation, and how deep.
//! A job is camlib's manifest, plain JSON, one per setup.
mod additional_operations;
#[cfg(test)]
mod floor_tests;

use crate::{
    cutting, job_policy, operation_metadata,
    operation_settings::{self, Settings},
    plan::{PLAN_FORMAT, r, show},
};
use chipwise_feeds::{CoolantMode, MachineProfile, surface_finish::FinishSurface};
use chipwise_post::{Machine, TappingMode, lookup};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Kept between a drill tip and material found beyond a through hole's exit (mm).
const EXIT_MARGIN: f64 = 0.2;
const TOOL_KEYS: [&str; 8] = [
    "id",
    "type",
    "number",
    "diameter",
    "overall_length",
    "stickout",
    "holder_length",
    "holder_diameter",
];
/// Thread milling passes, unless the tool says otherwise: the thread depth in two radial steps,
/// then one spring pass at full depth.
const RADIAL_PASSES: u64 = 2;
const SPRING_PASSES: u64 = 1;
/// camlib proves a thread mill's neck clear of the hole wall beside the groove from its stock
/// grid: a cell up to its diagonal away can still count as wall. The grid is made fine enough for
/// the neck's clearance, with this much in hand...
const NECK_CELL_SAFETY: f64 = 1.25;
/// ...but no finer than a stock grid of this many cells.
const MAX_STOCK_CELLS: f64 = 16_000_000.;

pub(crate) fn num(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing number {key}"))
}
fn id(t: &Value) -> &str {
    t["id"].as_str().unwrap_or("")
}

/// The tool library: which tool cuts what.
pub struct Library<'a> {
    data: &'a Value,
    tools: Vec<&'a Value>,
    drill_tolerance: f64,
    breakthrough: f64,
}

impl<'a> Library<'a> {
    pub fn new(data: &'a Value) -> Result<Self, String> {
        let tools: Vec<&Value> = data
            .get("tools")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        for (n, tool) in tools.iter().enumerate() {
            let name = tool["id"]
                .as_str()
                .map_or_else(|| format!("tools[{n}]"), String::from);
            let kind = tool["type"].as_str().unwrap_or("");
            let extra: &[&str] = match kind {
                "end_mill" | "ball_mill" | "face_mill" => &["flute_length"],
                "bull_mill" => &["flute_length", "corner_radius"],
                "drill" | "spot_drill" => &["flute_length", "point_angle"],
                "tap" => &["flute_length", "pitch_mm"],
                // A single-profile thread mill: `diameter` is the tooth's, on a narrower neck.
                "thread_mill" => &["tooth_height", "neck_diameter", "neck_length"],
                "chamfer_mill" => &["flute_length", "angle", "tip_diameter"],
                other => return Err(format!("tool {name}: unsupported tool type {other:?}")),
            };
            let missing: Vec<&str> = TOOL_KEYS
                .iter()
                .chain(extra)
                .filter(|k| tool.get(**k).is_none())
                .copied()
                .collect();
            if !missing.is_empty() {
                return Err(format!("tool {name}: missing {}", missing.join(", ")));
            }
            if tool
                .get("flutes")
                .is_some_and(|value| value.as_u64().is_none_or(|n| n == 0 || n > u16::MAX as u64))
            {
                return Err(format!(
                    "tool {name}: flute count must be a positive 16-bit integer"
                ));
            }
            if tool
                .get("tool_material")
                .is_some_and(|value| value.as_str().is_none_or(|text| text.trim().is_empty()))
            {
                return Err(format!("tool {name}: tool_material must be nonempty text"));
            }
            let shank = tool
                .get("shank_diameter")
                .and_then(Value::as_f64)
                .unwrap_or(num(tool, "diameter")?);
            if num(tool, "holder_diameter")? < shank {
                return Err(format!(
                    "tool {name}: holder_diameter is smaller than the shank"
                ));
            }
            if kind == "thread_mill" && num(tool, "neck_diameter")? >= num(tool, "diameter")? {
                return Err(format!(
                    "tool {name}: a thread mill's neck must be narrower than its tooth"
                ));
            }
        }
        for (i, t) in tools.iter().enumerate() {
            let number = t["number"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= u32::MAX as u64)
                .ok_or("tool T number must be a positive 32-bit integer")?;
            if tools[..i]
                .iter()
                .any(|old| old["number"].as_u64() == Some(number))
            {
                return Err("tool T numbers must map to one geometry in each library".into());
            }
            if t.get("length_register")
                .is_some_and(|h| h.as_u64().is_none_or(|n| n == 0 || n > u32::MAX as u64))
            {
                return Err("tool H override must be a positive 32-bit integer".into());
            }
        }
        for (i, t) in tools.iter().enumerate() {
            if tools[..i].iter().any(|o| id(o) == id(t)) {
                return Err("tool ids must be unique".into());
            }
        }
        Ok(Self {
            data,
            tools,
            drill_tolerance: data
                .get("drill_tolerance_mm")
                .and_then(Value::as_f64)
                .unwrap_or(0.05),
            breakthrough: data
                .get("breakthrough_mm")
                .and_then(Value::as_f64)
                .unwrap_or(1.),
        })
    }
    fn end_mills(&self) -> Vec<&'a Value> {
        let mut mills: Vec<&Value> = self
            .tools
            .iter()
            .copied()
            .filter(|t| t["type"] == "end_mill")
            .collect();
        mills.sort_by(|a, b| {
            a["diameter"]
                .as_f64()
                .unwrap_or(0.)
                .total_cmp(&b["diameter"].as_f64().unwrap_or(0.))
                .then_with(|| b["number"].as_u64().cmp(&a["number"].as_u64()))
        });
        mills
    }
    fn clearing(&self, name: &str) -> Result<Option<&'a Value>, String> {
        if let Some(wanted) = self
            .data
            .get(format!("{name}_tool"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return self
                .tools
                .iter()
                .copied()
                .find(|t| id(t) == wanted)
                .map(Some)
                .ok_or_else(|| format!("no tool {wanted:?} in the library"));
        }
        if name == "facing" {
            let material = self.data["material"].as_str().unwrap_or("");
            if let Some(tool) = self.tools.iter().copied().find(|tool| {
                tool["type"] == "face_mill"
                    && tool["material_overrides"].get(material).is_some()
                    && tool["material_overrides"][material]["surface_speed_m_min"]["maximum"]
                        .as_f64()
                        .is_none_or(|max| {
                            let rpm = self.data["machine"]["min_spindle_rpm"]
                                .as_f64()
                                .unwrap_or(0.);
                            let mode = serde_json::from_value(self.data["coolant"].clone())
                                .unwrap_or_default();
                            let effect = chipwise_feeds::coolant_effect(
                                material,
                                tool["tool_material"].as_str().unwrap_or("carbide"),
                                mode,
                            );
                            rpm * tool["diameter"].as_f64().unwrap_or(0.) * std::f64::consts::PI
                                / 1000.
                                <= max * effect.speed_scale
                        })
            }) {
                return Ok(Some(tool));
            }
        }
        Ok(self.end_mills().last().copied())
    }

    fn finish_mill(
        &self,
        types: &[&str],
        fits: impl Fn(&Value) -> Result<(), String>,
    ) -> Option<&'a Value> {
        types.iter().find_map(|kind| {
            self.tools
                .iter()
                .copied()
                .filter(|tool| tool["type"] == *kind && fits(tool).is_ok())
                .max_by(|a, b| {
                    a["diameter"]
                        .as_f64()
                        .unwrap_or(0.)
                        .total_cmp(&b["diameter"].as_f64().unwrap_or(0.))
                })
        })
    }
    /// The drill closest to the diameter and never larger, at most `drill_tolerance_mm` under it.
    fn drill(&self, diameter: f64) -> Option<&'a Value> {
        let mut best: Option<&Value> = None;
        for t in self.tools.iter().copied().filter(|t| t["type"] == "drill") {
            let d = t["diameter"].as_f64().unwrap_or(0.);
            let gap = diameter - d;
            if (-1e-9..=self.drill_tolerance).contains(&gap)
                && best.is_none_or(|b| d > b["diameter"].as_f64().unwrap_or(0.))
            {
                best = Some(t);
            }
        }
        best
    }
    /// The largest end mill that fits inside the diameter with room to helix.
    fn bore_mill(&self, diameter: f64) -> Option<&'a Value> {
        self.end_mills()
            .into_iter()
            .rfind(|t| t["diameter"].as_f64().unwrap_or(f64::MAX) < diameter - 0.05)
    }
    /// The largest thread mill that can cut this thread: its pitch range (if it states one) takes
    /// the pitch, it fits the drilled hole, its neck clears the crests and it reaches the thread's
    /// bottom. With none, the reasons the others were refused.
    fn thread_mill(
        &self,
        op: &Value,
        stock_top: f64,
        selected: Option<&str>,
    ) -> Result<(Option<&'a Value>, Vec<String>), String> {
        let (major, start, pitch) = (
            num(op, "major")?,
            num(op, "start_diameter")?,
            num(op, "pitch")?,
        );
        let (mut best, mut why): (Option<&Value>, Vec<String>) = (None, vec![]);
        for t in self
            .tools
            .iter()
            .copied()
            .filter(|t| t["type"] == "thread_mill" && selected.is_none_or(|name| id(t) == name))
        {
            let (diameter, neck) = (num(t, "diameter")?, num(t, "neck_diameter")?);
            let room = start / 2. - (major / 2. - diameter / 2.); // from the axis-side path to the drilled wall
            let reach = num(t, "tooth_height")? + num(t, "neck_length")?;
            let below = stock_top - num(op, "bottom_z")?;
            let lowest = t.get("min_pitch_mm").and_then(Value::as_f64).unwrap_or(0.);
            let highest = t
                .get("max_pitch_mm")
                .and_then(Value::as_f64)
                .unwrap_or(f64::INFINITY);
            if !(lowest <= pitch && pitch <= highest) {
                why.push(format!(
                    "{}: pitch {} outside its range",
                    id(t),
                    show(pitch)
                ));
            } else if diameter >= start - 0.05 {
                why.push(format!(
                    "{}: ⌀{} does not fit the ⌀{} hole",
                    id(t),
                    show(diameter),
                    show(start)
                ));
            } else if neck / 2. >= room - 0.01 {
                why.push(format!(
                    "{}: its ⌀{} neck would rub the thread crests",
                    id(t),
                    show(neck)
                ));
            } else if reach <= below + 0.01 {
                why.push(format!(
                    "{}: reaches {} mm, the thread ends {} mm below the stock top",
                    id(t),
                    show(reach),
                    show(r(below))
                ));
            } else if best.is_none_or(|b| diameter > b["diameter"].as_f64().unwrap_or(0.)) {
                best = Some(t);
            }
        }
        Ok((best, why))
    }
}

/// Resolve a catalog record into the same physical tool assembly used by the planner.
pub fn assembly(spec: &Value) -> Result<Value, String> {
    let name = id(spec);
    let nominal = num(spec, "diameter")?;
    let diameter = if spec["type"] == "tap" {
        additional_operations::tap_minor(spec)?
    } else {
        nominal
    };
    let stickout = num(spec, "stickout")?;
    let gauge = stickout + num(spec, "holder_length")?;
    let radius = num(spec, "holder_diameter")? / 2.;
    let drill = matches!(spec["type"].as_str(), Some("drill" | "spot_drill"));
    if spec["type"] == "thread_mill" {
        return Ok(json!({
            "id": name,
            "cutter": {
                "id": name, "name": name, "shape": {"kind": "flat"}, "diameter_mm": diameter,
                "cutting_length_mm": num(spec, "tooth_height")?, "overall_length_mm": num(spec, "overall_length")?,
                "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(nominal),
                "flutes": spec.get("flutes").and_then(Value::as_u64).unwrap_or(3), "center_cutting": false, "material": spec.get("tool_material").and_then(Value::as_str).unwrap_or("carbide"),
                "neck": {"diameter_mm": num(spec, "neck_diameter")?, "length_mm": num(spec, "neck_length")?},
            },
            "stickout_mm": stickout,
            "gauge_length_mm": gauge,
            "holders": [{"z_min_mm": stickout, "z_max_mm": gauge, "radius_min_mm": radius, "radius_max_mm": radius}],
        }));
    }
    if spec["type"] == "chamfer_mill" {
        return Ok(json!({
            "id": name,
            "cutter": {
                "id": name, "name": name,
                "shape": {"kind": "chamfer", "included_angle_rad": num(spec, "angle")?.to_radians(), "tip_diameter_mm": num(spec, "tip_diameter")?},
                "diameter_mm": diameter, "cutting_length_mm": num(spec, "flute_length")?, "overall_length_mm": num(spec, "overall_length")?,
                "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(nominal),
                "flutes": spec.get("flutes").and_then(Value::as_u64).unwrap_or(3), "center_cutting": true, "material": spec.get("tool_material").and_then(Value::as_str).unwrap_or("carbide"), "neck": null,
            },
            "stickout_mm": stickout,
            "gauge_length_mm": gauge,
            "holders": [{"z_min_mm": stickout, "z_max_mm": gauge, "radius_min_mm": radius, "radius_max_mm": radius}],
        }));
    }
    let shape = if drill {
        json!({"kind": "drill", "point_angle_rad": num(spec, "point_angle")?.to_radians()})
    } else {
        match spec["type"].as_str() {
            Some("ball_mill") => json!({"kind": "ball"}),
            Some("bull_mill") => {
                json!({"kind": "bull", "corner_radius_mm": num(spec, "corner_radius")?})
            }
            _ => json!({"kind": "flat"}),
        }
    };
    Ok(json!({
        "id": name,
        "cutter": {
            "id": name, "name": name, "shape": shape, "diameter_mm": diameter,
            "cutting_length_mm": num(spec, "flute_length")?, "overall_length_mm": num(spec, "overall_length")?,
            "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(nominal),
            "flutes": spec.get("flutes").and_then(Value::as_u64).unwrap_or(if drill { 2 } else { 3 }), "center_cutting": true, "material": spec.get("tool_material").and_then(Value::as_str).unwrap_or("carbide"), "neck": null,
        },
        "stickout_mm": stickout,
        "gauge_length_mm": gauge,
        "holders": [{"z_min_mm": stickout, "z_max_mm": gauge, "radius_min_mm": radius, "radius_max_mm": radius}],
    }))
}

/// The cutting data every operation carries.
fn cutting(op: &mut Value, spec: &Value, plunge: bool) -> Result<(), String> {
    let number = spec["number"].clone();
    op["feed_mm_min"] = Value::Null;
    op["tolerance_mm"] = json!(1e-5);
    op["spindle_rpm"] = Value::Null;
    op["work_offset"] = json!(1);
    op["tool_number"] = number.clone();
    op["length_register"] = spec.get("length_register").cloned().unwrap_or(number);
    op["coolant"] = json!("off");
    if plunge {
        op["plunge_mm_min"] = Value::Null;
    }
    Ok(())
}

/// (depth_z, depth_reference, allow_breakthrough) for drilling one hole group.
fn drill_depth(
    op: &Value,
    drill: &Value,
    library: &Library,
    stock_bottom: f64,
    op_id: &str,
    notes: &mut Vec<String>,
) -> Result<(f64, &'static str, f64), String> {
    let (d, bottom_z) = (num(op, "diameter")?, num(op, "bottom_z")?);
    let tip = cutting::drill_tip_length(drill)?;
    let kind = op["bottom"].as_str().unwrap_or("unknown");
    if kind == "through" {
        let want = library.breakthrough;
        let (depth, reference, tip_z);
        match op.get("exit_clear_mm").and_then(Value::as_f64) {
            None => {
                (depth, reference, tip_z) =
                    (bottom_z - want, "full_diameter", bottom_z - want - tip)
            }
            Some(clear) => {
                let room = clear - EXIT_MARGIN; // how far the tip may go past the exit
                if room >= tip {
                    let through = want.min(room - tip);
                    (depth, reference, tip_z) = (
                        bottom_z - through,
                        "full_diameter",
                        bottom_z - through - tip,
                    );
                    if through < want {
                        notes.push(format!("{op_id}: part material {} mm beyond the exit: drilled only {} mm past it at full diameter", show(clear), show(r(through))));
                    }
                } else {
                    let z = bottom_z - room.max(0.);
                    (depth, reference, tip_z) = (z, "tip", z);
                    notes.push(format!("{op_id}: part material {} mm beyond the exit: the ⌀{} drill cannot reach full diameter at the exit without cutting it; finish it another way", show(clear), show(d)));
                }
            }
        }
        let mut allow = 0.;
        if tip_z < stock_bottom - 1e-9 {
            notes.push(format!("{op_id}: the drill tip goes {} mm below the stock bottom: support the part clear of the holes (spoilboard, parallels)", show(r(stock_bottom - tip_z))));
            allow = stock_bottom - tip_z + 0.01;
        }
        return Ok((depth, reference, allow));
    }
    if kind == "drill_point" {
        // The recognized cylinder ends at the cone's rim. The drill may use the
        // cone's depth only when the part geometry establishes where its apex is.
        let Some(model_tip) = op["tip_limit_z"].as_f64() else {
            notes.push(format!("{op_id}: ⌀{} drill-point holes: no modeled apex was verified, so the drill tip stops at the cone rim", show(d)));
            return Ok((bottom_z.max(stock_bottom), "tip", 0.));
        };
        let limit = model_tip.max(stock_bottom);
        if bottom_z - tip >= limit {
            return Ok((bottom_z, "full_diameter", 0.));
        }
        notes.push(format!(
            "{op_id}: ⌀{} drill-point holes: limited the drill tip to Z{} at the blind bottom",
            show(d),
            show(r(limit))
        ));
        return Ok((limit, "tip", 0.));
    }
    if kind == "flat" {
        notes.push(format!("{op_id}: ⌀{} flat-bottomed holes: the drill's tip stops at the bottom, so full diameter ends {} mm short of it and a point is left", show(d), show(r(tip))));
    } else {
        notes.push(format!(
            "{op_id}: ⌀{} holes with an unknown bottom: the drill's tip stops at the model's depth",
            show(d)
        ));
    }
    Ok((bottom_z.max(stock_bottom), "tip", 0.))
}

/// The Bore floor for a hole group: through holes go past the exit as far as the stock (camlib
/// bores no lower) and any part material beyond allow.
fn bore_floor(
    op: &Value,
    library: &Library,
    stock_bottom: f64,
    op_id: &str,
    notes: &mut Vec<String>,
) -> Result<f64, String> {
    let bottom_z = num(op, "bottom_z")?;
    if op["bottom"] != "through" {
        return Ok(bottom_z);
    }
    let mut past = library.breakthrough;
    if let Some(clear) = op.get("exit_clear_mm").and_then(Value::as_f64) {
        past = past.min((clear - EXIT_MARGIN).max(0.));
    }
    let floor = stock_bottom.max(bottom_z - past);
    if floor > bottom_z - 0.05 {
        notes.push(format!("{op_id}: ⌀{} through holes are bored to the exit and no further (the stock or the part ends there): expect a skin or burr to clean up", show(num(op, "diameter")?)));
    }
    Ok(floor)
}

fn bore(
    op_id: &str,
    spec: &Value,
    centers: &Value,
    diameter: f64,
    floor: f64,
    clearance: f64,
    retract: f64,
) -> Result<Value, String> {
    let mut out = json!({
        "kind": "bore", "id": op_id, "tool": id(spec), "centers_mm": centers, "diameter_mm": diameter,
        "floor_z_mm": floor, "stepdown_mm": num(spec, "flute_length")?,
        "radial_stepover_mm": num(spec, "diameter")? / 2.,
        "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0, "boundary_tolerance_mm": 0.01, "clockwise": true,
        "entry_feed_mm_min": 0., "clearance_z_mm": clearance,
        "retract_feed_mm_min": Value::Null,
        "retract_z_mm": retract, "feed_z_mm": retract,
    });
    cutting(&mut out, spec, false)?;
    Ok(out)
}

/// A slot's outline, counter-clockwise: its two straight sides and its round ends.
fn obround(a: [f64; 2], b: [f64; 2], radius: f64) -> Value {
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    let (ux, uy) = ((b[0] - a[0]) / length, (b[1] - a[1]) / length);
    let (nx, ny) = (-uy * radius, ux * radius);
    json!([
        [a[0] - nx, a[1] - ny, 0.0],
        [b[0] - nx, b[1] - ny, 1.0],
        [b[0] + nx, b[1] + ny, 0.0],
        [a[0] + nx, a[1] + ny, 1.0],
    ])
}

fn region(name: &str, outer: &Value, holes: &Value) -> Value {
    let holes: Vec<Value> = holes
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| json!({"vertices": h}))
        .collect();
    json!({
        "version": 1, "units": "mm", "name": name, "boundary_error_mm": 0.0,
        "components": [{"outer": {"vertices": outer}, "holes": holes}],
        "source": {"plan": PLAN_FORMAT},
    })
}

pub(crate) fn point2(v: &Value) -> Result<[f64; 2], String> {
    Ok([
        v[0].as_f64().ok_or("bad point")?,
        v[1].as_f64().ok_or("bad point")?,
    ])
}

/// camlib's surface mesh: triangles as they are up to 1024, then points shared by exact value.
pub(crate) fn surface(op: &Value) -> Result<Value, String> {
    let p: Vec<f64> = op["positions"]
        .as_array()
        .ok_or("roughing has no positions")?
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    let idx: Vec<usize> = op["indices"]
        .as_array()
        .ok_or("roughing has no indices")?
        .iter()
        .filter_map(|v| v.as_u64().map(|x| x as usize))
        .collect();
    let mut out = json!({
        "version": 1, "units": "mm", "surface_error_mm": num(op, "surface_error_mm")?,
        "source": {"plan": PLAN_FORMAT},
    });
    if p.len() % 3 != 0 || idx.len() % 3 != 0 || idx.iter().any(|i| *i >= p.len() / 3) {
        return Err("surface mesh has invalid vertex/triangle indices".into());
    }
    let point = |i: usize| [p[3 * i], p[3 * i + 1], p[3 * i + 2]];
    let triangles = idx
        .chunks_exact(3)
        .map(|t| [point(t[0]), point(t[1]), point(t[2])])
        .filter(|[a, b, c]| {
            let u = std::array::from_fn::<_, 3, _>(|i| b[i] - a[i]);
            let v = std::array::from_fn::<_, 3, _>(|i| c[i] - a[i]);
            let normal = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            // At surface poles a rounded mesh can repeat a vertex. Camlib
            // refuses sub-resolution facets, which add no resolved surface.
            normal.iter().map(|x| x * x).sum::<f64>() > 1e-20
        });
    if idx.len() / 3 < 1024 {
        out["triangles"] = json!(triangles.collect::<Vec<_>>());
    } else {
        let mut lookup = std::collections::HashMap::new();
        let (mut vertices, mut indices) = (vec![], vec![]);
        for triangle in triangles {
            let row = triangle.map(|q| {
                *lookup.entry(q.map(f64::to_bits)).or_insert_with(|| {
                    vertices.push(q);
                    vertices.len() - 1
                })
            });
            indices.push(row);
        }
        out["vertices"] = json!(vertices);
        out["indices"] = json!(indices);
    }
    Ok(out)
}

#[derive(Clone)]
pub struct Job {
    pub setup: String,
    /// camlib's manifest.
    pub manifest: Value,
    pub notes: Vec<String>,
    pub machine: Machine,
    pub tool_comments: BTreeMap<u32, String>,
    pub program_notes: Vec<String>,
    pub parents: HashMap<String, String>,
    pub refusals: HashMap<String, String>,
    pub(crate) chamfer_allowances: HashMap<String, crate::operation_chamfer::Allowance>,
}

impl Job {
    pub fn operation_id<'a>(&'a self, native_id: &'a str) -> &'a str {
        self.parents
            .get(native_id)
            .map_or(native_id, String::as_str)
    }
}

/// Assign only recognized features that the roughing operation does not claim.
/// Use the finalized native order and kinds after tool selection and refusals.
fn assign_bore_owners(operations: &mut [Value], designs: &[Value]) {
    let uses_template_scope =
        |design: &Value| design["user_authored"] != true || design["template"].is_string();
    let by_id: HashMap<_, _> = designs
        .iter()
        .filter_map(|d| Some((d["id"].as_str()?, d)))
        .collect();
    for index in 0..operations.len() {
        let (before, after) = operations.split_at_mut(index + 1);
        let rough = &mut before[index];
        if rough["kind"] != "roughing" {
            continue;
        }
        let Some(design) = rough["id"].as_str().and_then(|id| by_id.get(id)) else {
            continue;
        };
        let Some(claimed) = design["target_features"].as_array() else {
            continue;
        };
        if !uses_template_scope(design) || claimed.is_empty() {
            continue;
        }
        let owners: Vec<_> = after
            .iter()
            .filter_map(|native| {
                let id = native["id"].as_str()?;
                let owner = by_id.get(id)?;
                let features = owner["features"].as_array()?;
                (native["kind"] == "bore"
                    && matches!(owner["kind"].as_str(), Some("holes" | "counterbore"))
                    && uses_template_scope(owner)
                    && !features.is_empty()
                    && features
                        .iter()
                        .all(|f| f.is_string() && !claimed.contains(f)))
                .then_some(id)
            })
            .collect();
        if !owners.is_empty() {
            rough["defer_to_bores"] = json!(owners);
        }
    }
}

/// One camlib job for each setup of a plan that has something it can cut.
pub fn jobs(
    plan: &Value,
    library_data: &Value,
) -> Result<(Vec<Job>, Vec<String>, HashMap<String, Value>), String> {
    let shortest = library_data["shortest_stickout"] == true;
    let cap = library_data["max_stickout_mm"].as_f64();
    let has_override = library_data["overrides"].as_object().is_some_and(|changes| {
        changes.values().any(|wanted| wanted.get("stickout_mm").is_some())
    });
    let reach = if shortest || cap.is_some() || has_override {
        let mut probe = job_policy::ReachSelection::default();
        build_jobs(plan, library_data, &HashMap::new(), Some(&mut probe))?;
        probe.resolve(shortest, cap)?
    } else {
        HashMap::new()
    };
    build_jobs(plan, library_data, &reach, None)
}

pub(crate) fn split_floor_regions(plan: &mut Value, data: &Value) -> Result<(), String> {
    let library = Library::new(data)?;
    for setup in plan["setups"].as_array_mut().into_iter().flatten() {
        let top = setup["stock"]["max"][2]
            .as_f64()
            .ok_or("stock has no top")?;
        let vise_floor = crate::fixtures::lowest_side_depth(setup);
        for op in setup["operations"].as_array_mut().into_iter().flatten() {
            if op["kind"] != "flat_finish"
                || op["top_face"] == true
                || op["selected_flat_faces"] == true
                || op["regions"].is_array()
                || op["enabled"] == false
            {
                continue;
            }
            let Some(channel) = op["channel_tool_diameter"].as_f64() else {
                continue;
            };
            let (Ok(floor), Some(level)) =
                (num(op, "floor_z"), op["flat_levels"][0]["z"].as_f64())
            else {
                continue;
            };
            if vise_floor.is_some_and(|limit| level < limit) {
                continue;
            }
            let wanted = &data["overrides"][id(op)];
            let Ok(main) = additional_operations::end_mill(
                &library, top, op, wanted, floor, &mut Vec::new(),
            ) else {
                continue;
            };
            if main["type"] != "end_mill" || num(main, "diameter")? <= channel {
                continue;
            }
            let rest = library.end_mills().into_iter().rev().find_map(|tool| {
                if num(tool, "diameter").ok()? > channel
                    || num(tool, "flute_length").ok()? <= top - floor + 0.001
                {
                    return None;
                }
                crate::operation_patterns::floor_rest_region(op, main, tool)
                    .ok()
                    .flatten()
                    .map(|region| (tool, region))
            });
            if let Some((tool, region)) = rest {
                let mut cleanup = op.clone();
                cleanup["floor_rest_tool"] = json!(id(tool));
                cleanup["floor_rest_region"] = json!(region);
                op["regions"] = json!([op.clone(), cleanup]);
            }
        }
    }
    Ok(())
}

fn build_jobs(
    plan: &Value,
    library_data: &Value,
    reach: &HashMap<String, job_policy::ReachChoice>,
    mut probe: Option<&mut job_policy::ReachSelection>,
) -> Result<(Vec<Job>, Vec<String>, HashMap<String, Value>), String> {
    if plan["format"] != PLAN_FORMAT {
        return Err("not a step2cam plan".into());
    }
    let empty = json!({});
    let overrides = library_data.get("overrides").unwrap_or(&empty);
    let material = library_data["material"]
        .as_str()
        .ok_or("job material is missing")?;
    let machine_profile: MachineProfile =
        if let Some(profile) = library_data.get("calculator_machine") {
            serde_json::from_value(profile.clone())
                .map_err(|error| format!("selected machine profile: {error}"))?
        } else {
            cutting::machine_profile(
                library_data["machine_id"]
                    .as_str()
                    .ok_or("job machine is missing")?,
            )?
        };
    let coolant: CoolantMode =
        serde_json::from_value(library_data["coolant"].clone()).unwrap_or_default();
    let legacy_coolant = json!({"value":coolant,"source":"job"});
    let coolant_setting = library_data
        .get("coolant_setting")
        .unwrap_or(&legacy_coolant);
    let restricted = library_data["tools_restricted"] == true;
    let plastic_finish = library_data["plastic_finish"] == true;
    let no_dwell = library_data["no_dwell_drill"] == true;
    let mut calculated = HashMap::new();
    let (mut jobs, mut log) = (vec![], vec![]);
    for setup in plan["setups"].as_array().ok_or("plan has no setups")? {
        let setup_id = setup["id"].as_str().unwrap_or("");
        let selected = library_data;
        let prefs = &selected["prefs"];
        let library = Library::new(selected)?;
        let native_machine: Machine = serde_json::from_value(selected["machine"].clone())
            .map_err(|error| format!("selected machine profile: {error}"))?;
        native_machine.validate()?;
        let post_id = selected["postprocessor"].as_str().unwrap_or("linuxcnc");
        let tapping_mode = lookup(post_id).and_then(|post| post.tapping_mode(&native_machine));
        let retract_above = selected["retract_mm"].as_f64().unwrap_or(2.);
        let work_offset = setup["work_offset_number"].as_u64().unwrap_or(1);
        let avoid = setup["avoid"].as_array().filter(|areas| !areas.is_empty());
        let (lo, hi) = (&setup["stock"]["min"], &setup["stock"]["max"]);
        let bound = |v: &Value, i: usize| v[i].as_f64().ok_or("bad stock");
        let top = bound(hi, 2)?;
        let stock_bottom = bound(lo, 2)?;
        let fixture_clearance = setup["fixtures"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["max"][2].as_f64())
            .chain(
                avoid
                    .into_iter()
                    .flatten()
                    .filter_map(|area| area["top_z_mm"].as_f64()),
            )
            .reduce(f64::max)
            .map_or(f64::MIN, |z| z + 5.);
        let retract = (top + retract_above).max(fixture_clearance);
        let clearance = (top + 10.)
            .max(retract)
            .max(selected["safe_z_mm"].as_f64().unwrap_or(f64::MIN));

        let (mut operations, mut used, mut notes): (Vec<Value>, Vec<&Value>, Vec<String>) =
            (vec![], vec![], vec![]);
        let mut faced_top = top;
        let mut roughing_allowance = None;
        // How deep each hole is open at its full diameter, once cut: a thread must not go lower.
        let mut full_diameter_z: HashMap<String, f64> = HashMap::new();
        let mut deferred_pilots = HashMap::new();
        // The coarsest stock grid the operations can be checked on, if one needs a finer one.
        let mut needs_cell: Option<f64> = None;
        let features_of = |op: &Value| -> Vec<String> {
            op["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        };
        let mut native_tools = additional_operations::SetupTools {
            library: &library,
            top,
            stock_bottom,
            part_bottom: setup["part_bounds"]["min"][2]
                .as_f64()
                .map(r)
                .unwrap_or(stock_bottom),
            side_stock_mm: (0..2).fold(0_f64, |margin, axis| {
                let min = setup["part_bounds"]["min"][axis].as_f64().unwrap_or(0.);
                let max = setup["part_bounds"]["max"][axis].as_f64().unwrap_or(0.);
                margin
                    .max(min - lo[axis].as_f64().unwrap_or(min))
                    .max(hi[axis].as_f64().unwrap_or(max) - max)
            }),
            clearance,
            retract,
            vise_floor: crate::fixtures::lowest_side_depth(setup),
        };
        let mut program_notes = Vec::new();
        let mut parents = HashMap::new();
        let mut refusals = HashMap::new();
        let mut chamfer_allowances = HashMap::new();
        let mut setup_ops = Vec::new();
        for op in setup["operations"]
            .as_array()
            .ok_or("setup has no operations")?
        {
            if let Some(regions) = op["regions"].as_array() {
                let parent = id(op);
                for (index, region) in regions.iter().enumerate() {
                    let native_id = format!("{parent}-{index}");
                    parents.insert(native_id.clone(), parent.to_owned());
                    let mut region = region.clone();
                    region["id"] = json!(native_id);
                    region["kind"] = op["kind"].clone();
                    region["enabled"] = op["enabled"].clone();
                    if op["user_authored"] == true {
                        region["user_authored"] = json!(true);
                    }
                    setup_ops.push(region);
                }
            } else {
                setup_ops.push(op.clone());
            }
        }
        for (index, op) in setup_ops.iter().enumerate() {
            let requested_kind = op["kind"].as_str().unwrap_or("");
            let op_id = op["id"]
                .as_str()
                .ok_or("planned operation has no ID")?
                .to_owned();
            if op["enabled"] == false {
                continue;
            }
            if let Some(reason) = op["refusal"].as_str() {
                notes.push(format!("{op_id}: {reason}"));
                continue;
            }
            let parent = parents.get(&op_id).unwrap_or(&op_id);
            let scoped: Vec<_> = crate::fixtures::applicable(setup, parent).collect();
            // Reach is measured from the highest stock left by preceding work.
            // Clearance and work zero remain in the original setup coordinates.
            native_tools.top = faced_top;
            let rest_overrides;
            let wanted = overrides.get(parent).unwrap_or(&empty);
            let wanted = if op["floor_rest_tool"].is_string() {
                let mut overrides = wanted.as_object().cloned().unwrap_or_default();
                for key in [
                    "tool",
                    "spindle_rpm",
                    "feed_mm_min",
                    "plunge_mm_min",
                    "stepover_mm",
                    "stickout_mm",
                ] {
                    overrides.remove(key);
                }
                rest_overrides = Value::Object(overrides);
                &rest_overrides
            } else {
                wanted
            };
            let mut settings = Settings::default();
            let thread_mill_instead = requested_kind == "tap" && wanted["tap_mode"] == "threadMill";
            let kind = if thread_mill_instead { "thread" } else { requested_kind };
            if thread_mill_instead {
                settings.set("tap_mode", json!("threadMill"), "override");
            }
            if matches!(
                kind,
                "facing"
                    | "flat_finish"
                    | "roughing"
                    | "slot"
                    | "wall_finish"
                    | "outside_profile"
                    | "parallel_finish"
                    | "waterline_finish"
                    | "scallop_finish"
                    | "edge_chamfer"
            ) {
                settings.resolve(
                    "cut_direction",
                    wanted,
                    &prefs["cutDirection"],
                    json!("climb"),
                );
            }
            if matches!(kind, "facing" | "flat_finish") {
                let default_pattern = if kind == "flat_finish" {
                    "parallel"
                } else {
                    "zigzag"
                };
                settings.resolve("pattern", wanted, &Value::Null, json!(default_pattern));
                settings.resolve("pass_angle_deg", wanted, &Value::Null, json!(0.));
                let default_link = if settings.values["pattern"] == "zigzag" {
                    "zigzag"
                } else {
                    "one-way"
                };
                settings.resolve("linking", wanted, &Value::Null, json!(default_link));
            }
            if kind == "tap" {
                if let (Some(mill), _) = library.thread_mill(op, faced_top, None)? {
                    let alternative = format!("Thread mill this feature with {} instead", id(mill));
                    settings.set("thread_mill_alternative", json!({
                        "kind":"thread", "tool":id(mill), "features":op["features"], "label":alternative,
                    }), "auto");
                    if probe.is_none() {
                        notes.push(format!("{parent}: {alternative}"));
                    }
                }
                let requested_mode = wanted["tap_mode"].as_str();
                let mode = match tapping_mode.filter(|_| requested_mode != Some("manual")) {
                    Some(TappingMode::Rigid) => "rigid",
                    Some(TappingMode::FloatingHolder) => "floating_holder",
                    None => {
                        let reason = if requested_mode == Some("manual") {
                            "Manual tapping was selected for this operation".into()
                        } else {
                            format!(
                                "Post {post_id} has no compatible tapping cycle for this machine (rigidTap={}, floating tapping={})",
                                native_machine.rigid_tapping, native_machine.floating_tapping
                            )
                        };
                        let size = op["spec"].as_str().unwrap_or("specified thread");
                        notes.push(format!("{parent}: {reason}"));
                        program_notes.push(format!("Tap {size} separately. {reason}"));
                        for center in op["centers"].as_array().into_iter().flatten() {
                            program_notes.push(format!(
                                "Tap {size} X{} Y{} from Z{} to Z{}",
                                center[0], center[1], op["top_z"], op["bottom_z"]
                            ));
                        }
                        settings.set("tap_mode", json!("manual"), if requested_mode.is_some() { "override" } else { "job" });
                        settings.set("pitch_mm", op["pitch"].clone(), "calc");
                        settings.set("depth_z_mm", op["bottom_z"].clone(), "calc");
                        calculated.insert(
                            op_id.clone(),
                            json!({
                                "manual":true, "status":"manual", "reason":reason,
                                "params":settings.report(&Value::Null, wanted),
                            }),
                        );
                        continue;
                    }
                };
                if let Some(requested) = requested_mode {
                    if requested != mode && !(requested == "floating" && mode == "floating_holder") {
                        record_refusal(&mut calculated, &mut refusals, &op_id, format!(
                            "Requested tap_mode {requested} is unavailable with the machine's selected tapping mode {mode}. Change the machine's rigid tapping setting or select thread milling."
                        ));
                        continue;
                    }
                }
                settings.set("tap_mode", json!(mode), if requested_mode.is_some() { "override" } else { "job" });
            }
            let after = &setup_ops[index + 1..];
            let later_finish = |kinds: &[&str]| {
                after.iter().any(|next| {
                    next["enabled"] != false
                        && next.get("refusal").is_none()
                        && next["kind"]
                            .as_str()
                            .is_some_and(|kind| kinds.contains(&kind))
                })
            };
            let mut opened_holes = Vec::new();
            let mut requested_cell: Option<f64> = None;
            let mut details = json!({});
            let mut missing_tool = false;
            let result = (|| -> Result<Option<(Value, &Value)>, String> {
                if kind == "flat_finish"
                    && let Some(limit) = native_tools.vise_floor
                    && op["flat_levels"][0]["z"]
                        .as_f64()
                        .is_some_and(|z| z < limit)
                {
                    details["status"] = json!("skipped");
                    notes.push(format!(
                        "{op_id}: depth limited by vise to Z {}; finish in setup 2",
                        show(r(limit))
                    ));
                    return Ok(None);
                }
                if restricted
                    && let Some(name) = wanted["tool"].as_str()
                    && !library.tools.iter().any(|tool| id(tool) == name)
                {
                    missing_tool = true;
                    return Err(format!(
                        "selected tool {name} is excluded by the job's tool library"
                    ));
                }
                if let Some(direction) = settings.values.get("cut_direction") {
                    operation_settings::enum_value(
                        direction,
                        "cut direction",
                        &["climb", "conventional"],
                    )?;
                }
                if matches!(kind, "facing" | "flat_finish")
                    && settings.values["pattern"] == "offset"
                {
                    for key in ["pass_angle_deg", "linking"] {
                        if wanted.get(key).is_some() {
                            return Err(format!(
                                "{key} applies to straight passes. Select a parallel or zigzag pattern to use it."
                            ));
                        }
                    }
                }
                let any = |_: &Value| Ok(());
                let narrower = |d: f64| {
                    move |t: &Value| {
                        if num(t, "diameter")? < d - 0.05 {
                            Ok(())
                        } else {
                            Err(format!(
                                "⌀{} is too wide for ⌀{}",
                                show(num(t, "diameter")?),
                                show(d)
                            ))
                        }
                    }
                };
                let mut spec: &Value;
                let mut built = match kind {
                    "facing" | "roughing" => {
                        let types: &[&str] = if kind == "facing" {
                            &["end_mill", "face_mill"]
                        } else {
                            &["end_mill"]
                        };
                        let Some(s) = chosen(&library, wanted, &op_id, types, any, &mut notes)?
                            .or(library.clearing(kind)?)
                        else {
                            missing_tool = true;
                            notes.push(format!(
                                "{op_id}: no end mill to {} with",
                                if kind == "facing" { "face" } else { "rough" }
                            ));
                            return Ok(None);
                        };
                        spec = s;
                        let stepover = num(s, "diameter")? / 2.;
                        if kind == "facing" {
                            let nominal = num(op, "floor_z")?;
                            let allowance = if after.iter().any(|finish| {
                                finish["kind"] == "flat_finish"
                                    && finish["enabled"] != false
                                    && finish["flat_levels"][0]["z"].as_f64() == Some(nominal)
                            }) {
                                selected["finish_allowance_floors"]
                                    .as_f64()
                                    .unwrap_or(0.2)
                                    .min((top - nominal - 0.01).max(0.))
                            } else {
                                0.
                            };
                            settings.set("bottom_allowance_mm", json!(allowance), "job");
                            settings.resolve(
                                "floor_z_mm",
                                wanted,
                                &Value::Null,
                                json!(nominal + allowance),
                            );
                            let floor = num(&settings.values, "floor_z_mm")?;
                            let mut out = json!({
                                "kind": "facing", "id": op_id, "tool": id(s), "floor_z_mm": floor,
                                "stepdown_mm": num(s, "flute_length")?, "stepover_mm": stepover, "clearance_z_mm": clearance,
                                "axis": "x", "mode": "zigzag", "reverse": false, "entry_air_gap_mm": 1.0, "edge_overlap_mm": null,
                            });
                            cutting(&mut out, s, true)?;
                            out
                        } else {
                            let error = num(op, "surface_error_mm")?;
                            let (walls, floors) = (
                                later_finish(&[
                                    "wall_finish",
                                    "outside_profile",
                                    "parallel_finish",
                                    "waterline_finish",
                                    "scallop_finish",
                                ]),
                                later_finish(&[
                                    "flat_finish",
                                    "parallel_finish",
                                    "waterline_finish",
                                    "scallop_finish",
                                ]),
                            );
                            let allowance = |has_finish, key: &str, legacy: &str, default| {
                                if has_finish {
                                    selected[key]
                                        .as_f64()
                                        .or_else(|| selected[legacy].as_f64())
                                        .unwrap_or(default)
                                } else {
                                    0.
                                }
                            };
                            let radial = allowance(
                                walls,
                                "finish_allowance_walls",
                                "radial_allowance_mm",
                                0.3,
                            )
                            .max(2. * error);
                            let bottom = allowance(
                                floors,
                                "finish_allowance_floors",
                                "bottom_allowance_mm",
                                0.2,
                            )
                            .max(2. * error);
                            settings.resolve(
                                "radial_allowance_mm",
                                wanted,
                                &json!(radial),
                                Value::Null,
                            );
                            settings.resolve(
                                "bottom_allowance_mm",
                                wanted,
                                &json!(bottom),
                                Value::Null,
                            );
                            let nominal = num(op, "floor_z")?;
                            let feature_floor = op["feature_floor_z"].as_f64();
                            // Exterior wall finishing relies on this pass to clear to its floor.
                            // A separate outside profile can remove the lower exterior stock.
                            let default_floor = if later_finish(&["wall_finish"])
                                && !later_finish(&["outside_profile"])
                            {
                                nominal
                            } else {
                                feature_floor.unwrap_or(nominal)
                            };
                            let requested = job_policy::floor_override(
                                wanted,
                                default_floor,
                                stock_bottom,
                                top,
                            )?;
                            let reach_floor = job_policy::milling_floor(s, faced_top)?;
                            let floor = requested.max(reach_floor);
                            if reach_floor
                                > requested.max(native_tools.vise_floor.unwrap_or(stock_bottom))
                            {
                                details["reachLimit"] = json!({"requested":requested,"floor":floor,
                                    "top":floor + num(&settings.values, "bottom_allowance_mm")? + 0.1});
                                notes.push(format!("{op_id}: cutter reach limits roughing to Z {}; add a deeper roughing operation with a longer tool", show(r(floor))));
                            }
                            settings.set(
                                "floor_z_mm",
                                json!(floor),
                                if floor > requested {
                                    "auto"
                                } else if wanted.get("floor_z_mm").is_some() {
                                    "override"
                                } else {
                                    "calc"
                                },
                            );
                            let mut out = json!({
                                "kind": "roughing", "omit_empty_cuts": true, "peel_open_stock": true, "id": op_id, "tool": id(s), "target": surface(op)?,
                                "clearing": {"kind": "raster", "stepover_mm": stepover, "routing": "economical"},
                                "top_z_mm": num(op, "top_z")?.min(faced_top), "floor_z_mm": floor,
                                "stepdown_mm": num(s, "flute_length")?, "clearance_z_mm": clearance,
                                "radial_allowance_mm": radial, "bottom_allowance_mm": bottom, "clockwise": true,
                                "entry": {"kind": "stock_edge_or_helix", "angle_rad": 3f64.to_radians()},
                            });
                            out["target"]["source"]["offset_kernel"] = json!("bounded_integer");
                            cutting(&mut out, s, true)?;
                            notes.push(format!("{op_id}: roughing leaves {} mm on walls and {} mm on floors for finishing", show(radial), show(bottom)));
                            out
                        }
                    }
                    "holes" => {
                        let d = num(op, "diameter")?;
                        let bore_only = wanted["hole_method"] == "bore";
                        let mine = chosen(
                            &library,
                            wanted,
                            &op_id,
                            if bore_only {
                                &["end_mill"]
                            } else {
                                &["drill", "end_mill"]
                            },
                            |t| {
                                if t["type"] == "drill" {
                                    if (num(t, "diameter")? - d).abs() <= library.drill_tolerance {
                                        Ok(())
                                    } else {
                                        Err("selected drill does not match the requested hole diameter".into())
                                    }
                                } else {
                                    narrower(d)(t)
                                }
                            },
                            &mut notes,
                        )?;
                        let flat_floor = op["bottom"] == "flat";
                        let floor = num(op, "bottom_z")?;
                        let floor_mill = flat_floor
                            .then(|| {
                                library.end_mills().into_iter().rfind(|mill| {
                                    num(mill, "diameter").is_ok_and(|size| size < d - 0.05)
                                        && num(mill, "flute_length")
                                            .is_ok_and(|length| length > faced_top - floor + 0.001)
                                        && job_policy::reaches(mill, faced_top - floor)
                                })
                            })
                            .flatten();
                        let (drill_pick, mill_pick) = match mine {
                            Some(t) if t["type"] == "drill" => (Some(t), None),
                            Some(t) => (None, Some(t)),
                            None if floor_mill.is_some() => (None, floor_mill),
                            None if bore_only => (None, (!flat_floor).then(|| library.bore_mill(d)).flatten()),
                            None => (library.drill(d), library.bore_mill(d)),
                        };
                        if let Some(drill) = drill_pick {
                            if (num(drill, "diameter")? - d).abs() > library.drill_tolerance {
                                notes.push(format!(
                                    "{op_id}: your ⌀{} drill makes ⌀{} holes, not ⌀{}",
                                    show(num(drill, "diameter")?),
                                    show(num(drill, "diameter")?),
                                    show(d)
                                ));
                            }
                            spec = drill;
                            let (depth, reference, allow) =
                                drill_depth(op, drill, &library, stock_bottom, &op_id, &mut notes)?;
                            let tip_length = cutting::drill_tip_length(drill)?;
                            let (open_z, tip_z) = if reference == "full_diameter" {
                                (depth, depth - tip_length)
                            } else {
                                (depth + tip_length, depth)
                            };
                            let entry_z = num(op, "top_z")?;
                            let bore_entry_z = op["bore_top_z"].as_f64().unwrap_or(entry_z);
                            let model_bore_end_z = num(op, "bottom_z")?;
                            settings.set("hole_entry_z_mm", json!(entry_z), "auto");
                            settings.set("bore_entry_z_mm", json!(bore_entry_z), "auto");
                            settings.set("model_bore_end_z_mm", json!(model_bore_end_z), "auto");
                            settings.set(
                                "model_bore_depth_mm",
                                json!(bore_entry_z - model_bore_end_z),
                                "auto",
                            );
                            if let Some(limit) = op.get("tip_limit_z") {
                                settings.set("model_tip_limit_z_mm", limit.clone(), "auto");
                            }
                            settings.set("depth_reference", json!(reference), "auto");
                            settings.set(
                                "drill_point_angle_deg",
                                drill["point_angle"].clone(),
                                "auto",
                            );
                            settings.set("drill_tip_length_mm", json!(tip_length), "calc");
                            settings.set("drill_tip_z_mm", json!(tip_z), "auto");
                            settings.set("drill_depth_mm", json!(entry_z - tip_z), "auto");
                            settings.set(
                                "full_diameter_depth_mm",
                                json!((entry_z - open_z).max(0.)),
                                "auto",
                            );
                            // Preserve a suggested follow-up even when the selected drill would
                            // normally be replaced by a compatible flat end mill.
                            if flat_floor && (mine.is_some() || floor_mill.is_none()) {
                                details["flatBottomCleanup"] = json!({
                                    "tipZ":tip_z, "openZ":open_z, "tool":floor_mill.map(id),
                                });
                                if let Some(mill) = floor_mill {
                                    notes.push(format!(
                                        "{op_id}: follow the drill with a helical floor cleanup using {}",
                                        id(mill)
                                    ));
                                }
                            }
                            opened_holes.extend(features_of(op).into_iter().map(|f| (f, open_z)));
                            let mut out = json!({
                                "kind": "drilling", "id": op_id, "tool": id(drill), "centers_mm": op["centers"], "depth_z_mm": depth,
                                "depth_reference": reference, "peck_mm": null, "peck_mode": "full_retract",
                                "retract_z_mm": retract, "chip_break_lift_mm": 1.0, "reentry_clearance_mm": 0.5,
                                "allow_breakthrough_mm": allow, "clearance_z_mm": clearance,
                                "canned_cycle": true, "retract_feed_mm_min": null,
                            });
                            cutting(&mut out, drill, false)?;
                            out
                        } else if let Some(mill) = mill_pick {
                            if flat_floor && mine.is_none() && floor_mill.is_some() {
                                notes.push(format!("{op_id}: helical bore cuts the modeled flat bottom at Z {floor:.2} mm"));
                            } else {
                                notes.push(format!(
                                    "{op_id}: no matching drill selected, using a helical bore with {}", id(mill)
                                ));
                            }
                            spec = mill;
                            let floor = bore_floor(op, &library, stock_bottom, &op_id, &mut notes)?;
                            opened_holes.extend(features_of(op).into_iter().map(|f| (f, floor)));
                            bore(&op_id, mill, &op["centers"], d, floor, clearance, retract)?
                        } else {
                            missing_tool = true;
                            let width = d - 0.05;
                            let depth = (faced_top - floor).max(0.);
                            let reason = if bore_only {
                                format!("Helical boring needs a flat end mill smaller than Ø{width:.2} mm with at least {depth:.2} mm of cutting reach and holder clearance")
                            } else {
                                format!("Use a Ø{} mm drill or bore with a flat end mill smaller than Ø{width:.2} mm with at least {depth:.2} mm of cutting reach and holder clearance", show(d))
                            };
                            notes.push(format!("{op_id}: {reason}"));
                            details["reason"] = json!(reason);
                            return Ok(None);
                        }
                    }
                    "counterbore" => {
                        let d = num(op, "diameter")?;
                        let Some(mill) = chosen(
                            &library,
                            wanted,
                            &op_id,
                            &["end_mill"],
                            narrower(d),
                            &mut notes,
                        )?
                        .or(library.bore_mill(d)) else {
                            missing_tool = true;
                            notes.push(format!(
                                "{op_id}: no end mill small enough for the ⌀{} counterbore",
                                show(d)
                            ));
                            return Ok(None);
                        };
                        spec = mill;
                        bore(
                            &op_id,
                            mill,
                            &op["centers"],
                            d,
                            num(op, "floor_z")?,
                            clearance,
                            retract,
                        )?
                    }
                    "thread" => {
                        let thread = format!(
                            "{} ({})",
                            op["spec"].as_str().unwrap_or(""),
                            features_of(op).join(", ")
                        );
                        let bottom_z = num(op, "bottom_z")?;
                        let selected = wanted.get("tool").map(|value| value.as_str().ok_or("tool must be a nonempty library id")).transpose()?;
                        let (mill, why) = library.thread_mill(op, faced_top, selected)?;
                        let Some(mill) = mill else {
                            missing_tool = true;
                            let reasons = if why.is_empty() {
                                selected.map_or_else(|| "no thread mill is available in the selected tool library".into(),
                                    |name| format!("selected tool {name} is missing or is not a thread mill"))
                            } else {
                                why.join(", ")
                            };
                            return Err(format!("{thread}: {reasons}"));
                        };
                        let (major, start, pitch) = (
                            num(op, "major")?,
                            num(op, "start_diameter")?,
                            num(op, "pitch")?,
                        );
                        // The neck's clearance from the drilled wall, on the thread's final path circle.
                        let neck_room = start / 2.
                            - (major / 2. - num(mill, "diameter")? / 2.)
                            - num(mill, "neck_diameter")? / 2.;
                        let cell = neck_room / (2f64.sqrt() * NECK_CELL_SAFETY);
                        let cells = (bound(hi, 0)? - bound(lo, 0)?) / cell
                            * (bound(hi, 1)? - bound(lo, 1)?)
                            / cell;
                        if cells > MAX_STOCK_CELLS {
                            return Err(format!("{thread}: {}'s neck passes {} mm from the hole wall. Verification would need a {} mm stock grid. Choose a thread mill with a narrower neck.", id(mill), show(r(neck_room)), show(r(cell))));
                        }
                        requested_cell = Some(cell);
                        spec = mill;
                        let mut out = json!({
                            "kind": "thread_mill", "id": op_id, "tool": id(mill), "centers_mm": op["centers"], "internal": true,
                            "diameter_mm": major, "start_diameter_mm": start, "pitch_mm": pitch, "right_hand": true, "climb": true,
                            "top_z_mm": num(op, "top_z")?, "bottom_z_mm": bottom_z,
                            "radial_passes": mill.get("radial_passes").and_then(Value::as_u64).unwrap_or(RADIAL_PASSES),
                            "spring_passes": mill.get("spring_passes").and_then(Value::as_u64).unwrap_or(SPRING_PASSES),
                            "clearance_z_mm": clearance, "retract_z_mm": retract, "feed_z_mm": retract,
                        });
                        cutting(&mut out, mill, true)?;
                        notes.push(format!("{op_id}: {thread}: thread milled to the ⌀{} major diameter (pitch {}, right hand) with {}; check the fit with a gauge or screw before taking the part off", show(major), show(pitch), id(mill)));
                        out
                    }
                    "slot" => {
                        let width = num(op, "width")?;
                        let Some(mill) = chosen(
                            &library,
                            wanted,
                            &op_id,
                            &["end_mill"],
                            narrower(width),
                            &mut notes,
                        )?
                        .or(library.bore_mill(width)) else {
                            missing_tool = true;
                            notes.push(format!(
                                "{op_id}: no end mill small enough for the {} mm slot ({})",
                                show(width),
                                features_of(op).join(", ")
                            ));
                            return Ok(None);
                        };
                        spec = mill;
                        let mut floor = num(op, "floor_z")?;
                        if op["bottom"] == "through" {
                            let exit = floor;
                            floor = stock_bottom.max(exit - library.breakthrough);
                            if floor > exit - 0.05 {
                                notes.push(format!("{op_id}: the {} mm slot is cut to the exit and no further (the stock ends there): expect a skin or burr to clean up", show(width)));
                            }
                        }
                        let mut out = json!({
                            "kind": "pocket", "id": op_id, "tool": id(mill),
                            "region": {
                                "version": 1, "units": "mm", "name": op_id, "boundary_error_mm": 0.0,
                                "components": [{"outer": {"vertices": obround(point2(&op["a"])?, point2(&op["b"])?, width / 2.)}, "holes": []}],
                                "source": {"plan": PLAN_FORMAT},
                            },
                            "top_z_mm": top, "floor_z_mm": floor,
                            "stepdown_mm": num(mill, "flute_length")?, "stepover_mm": num(mill, "diameter")? / 2.,
                            "clearance_z_mm": clearance, "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0,
                            "entry": {"kind": "helix", "angle_rad": 3f64.to_radians()},
                            "retract_z_mm": retract, "feed_z_mm": retract,
                        });
                        cutting(&mut out, mill, true)?;
                        out
                    }
                    _ => {
                        let (operation, tool) = native_tools.build(
                            op,
                            wanted,
                            &mut settings,
                            &full_diameter_z,
                            &deferred_pilots,
                            &scoped,
                            &mut notes,
                            &mut details,
                        )?;
                        spec = tool;
                        operation
                    }
                };
                if kind == "thread" && wanted.get("tool").is_some() {
                    return Err(format!(
                        "{op_id}: explicit thread-mill tool selection is unavailable"
                    ));
                }
                if op["cross_finish"] == true {
                    let selected_diameter = num(spec, "diameter")?;
                    let inaccessible: Vec<_> = op["blend_transitions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|corner| {
                            let radius = corner["radius"].as_f64()?;
                            if selected_diameter <= 2. * radius + 1e-6 {
                                return None;
                            }
                            let mut corner = corner.clone();
                            corner["repair"] = additional_operations::blend_repair(
                                &library, op, &corner, faced_top, stock_bottom,
                                native_tools.vise_floor,
                            );
                            Some(corner)
                        })
                        .collect();
                    details["unreachableBlendTransitions"] = json!(inaccessible);
                }
                if kind == "edge_chamfer"
                    && crate::fixtures::lowest_side_depth(setup).is_some_and(|limit| {
                        top - job_policy::required_reach(&built, spec, top) < limit
                    })
                {
                    details["status"] = json!("skipped");
                    notes.push(format!(
                        "{op_id}: depth limited by vise; chamfer after refixturing"
                    ));
                    return Ok(None);
                }
                let mut engagement_cap = if matches!(kind, "roughing" | "slot") {
                    operation_settings::roughing(
                        &mut built,
                        kind,
                        spec,
                        &mut settings,
                        wanted,
                        prefs,
                    )?
                } else {
                    None
                };
                built["work_offset"] = json!(work_offset);
                let vise_floor = crate::fixtures::limit_side_depth(setup, op, &mut built);
                if let Some(floor) = vise_floor {
                    if settings.values.get("floor_z_mm").is_some() {
                        settings.set("floor_z_mm", json!(floor), "auto");
                    }
                    notes.push(format!(
                        "{op_id}: depth limited by vise to Z {}; finish in setup 2",
                        show(r(floor))
                    ));
                }
                for key in wanted.as_object().into_iter().flatten().map(|(key, _)| key) {
                    if operation_settings::specialized(key)
                        && settings.values.get(key).is_none()
                        && key != "surface_finish_ra"
                    {
                        return Err(format!("this operation does not support {key}"));
                    }
                }
                if kind == "wall_finish" && op["needs_roughing"] == true {
                    if let Some((rough_floor, _)) = roughing_allowance {
                        let floor = num(&built, "floor_z_mm")?;
                        if rough_floor > floor {
                            if wanted.get("floor_z_mm").is_some() {
                                return Err(format!(
                                    "floor_z_mm requests Z {floor:.2}, below the preceding roughing cut at Z {rough_floor:.2}. Rough to the requested depth before finishing."
                                ));
                            }
                            built["floor_z_mm"] = json!(rough_floor);
                            settings.set("floor_z_mm", json!(rough_floor), "auto");
                        }
                    } else {
                        return Err("outside wall finish needs preceding roughing".into());
                    }
                }
                let reach_top = crate::fixture_planning::hole_holder_clearance_top(
                    &scoped, &built, spec, faced_top,
                );
                if faced_top < top {
                    details["precedingFacingTop"] = json!(faced_top);
                }
                let required_reach = job_policy::required_reach(&built, spec, reach_top);
                let requested = job_policy::stickout_override(
                    wanted, spec, library_data["max_stickout_mm"].as_f64(),
                )?;
                let choice = reach.get(id(spec));
                if let Some(choice) = choice {
                    spec = &choice.tool;
                }
                if let Some(mm) = requested {
                    let mut requested_tool = spec.clone();
                    requested_tool["stickout"] = json!(mm);
                    if !job_policy::reaches(&requested_tool, required_reach) {
                        return Err(format!("{} cannot reach the cut and clear the holder at {mm} mm stickout", id(spec)));
                    }
                    if choice.is_some() && num(spec, "stickout")? != mm {
                        return Err(format!("{} shares one physical holder length across operations. Set the same stickout for each use, or select a different tool number.", id(spec)));
                    }
                }
                if let Some(probe) = probe.as_deref_mut() {
                    probe.record(spec, required_reach, requested);
                    return Ok(Some((built, spec)));
                }
                details["stickout_mm"] = spec["stickout"].clone();
                if choice.is_some() && !job_policy::reaches(spec, required_reach) {
                    job_policy::limit(&mut details, Some("stickout"),
                        "Increase the stickout limit or select a tool that can reach", Value::Null);
                    return Err(format!(
                        "{} at {} mm stickout cannot reach {} mm with the required holder clearance",
                        id(spec),
                        show(num(spec, "stickout")?),
                        show(r(required_reach))
                    ));
                }
                job_policy::configured_values(
                    &mut details,
                    &mut built,
                    material,
                    coolant_setting,
                    &setup["work_offset"],
                    setup["work_offset_source"] == "job",
                );
                let mut engagement = built.clone();
                let adaptive =
                    built["clearing"]["kind"] == "adaptive" || built["kind"] == "adaptive_pocket";
                if let Some(wall) = op["thin_wall_mm"].as_f64()
                    && matches!(kind, "roughing" | "wall_finish" | "slot")
                {
                    settings.set("thin_wall_mm", json!(wall), "auto");
                    if adaptive {
                        // Keep the deeper adaptive cut on a light radial bite near thin walls.
                        engagement_cap = engagement_cap.map(|cap| cap.min(wall * 0.75));
                    } else if kind == "roughing" {
                        engagement["axial_step_limit_mm"] = json!(wall * 0.75);
                    }
                }
                if let Some(cap) = engagement_cap {
                    engagement["engagement_cap_mm"] = json!(cap);
                    if engagement["clearing"]["kind"] == "adaptive" {
                        engagement["clearing"]["max_radial_engagement_mm"] = json!(cap);
                    }
                    if built["clearing"]["kind"] == "adaptive"
                        && let Some(request) = wanted.get("stepover_mm")
                    {
                        engagement["engagement_woc_mm"] = request.clone();
                    }
                }
                if kind == "tap" {
                    engagement["tap_drill_mm"] = op["start_diameter"].clone();
                }
                if engagement["top_z_mm"].is_null() {
                    engagement["top_z_mm"] = op.get("top_z").cloned().unwrap_or(json!(faced_top));
                }
                let finish_surface = match kind {
                    "facing" if wanted.get("surface_finish_ra").is_some() => {
                        Some(FinishSurface::Floor)
                    }
                    "flat_finish" => Some(FinishSurface::Floor),
                    "wall_finish" | "outside_profile" => Some(FinishSurface::Wall),
                    "parallel_finish"
                        if built["kind"] == "parallel" && op["selected_finish_flat"] == true
                            && spec["type"] != "ball_mill" =>
                    {
                        engagement["selected_finish_flat"] = json!(true);
                        Some(FinishSurface::Floor)
                    }
                    "parallel_finish" | "waterline_finish" | "scallop_finish" => {
                        Some(FinishSurface::Freeform)
                    }
                    _ => None,
                };
                if let Some(surface) = finish_surface.filter(|_| kind != "facing") {
                    let key = if surface == FinishSurface::Wall {
                        "finish_allowance_walls"
                    } else {
                        "finish_allowance_floors"
                    };
                    let allowance = selected[key].as_f64().unwrap_or(0.2).max(0.01);
                    if surface == FinishSurface::Wall {
                        engagement["engagement_woc_mm"] = json!(allowance);
                    } else {
                        engagement["engagement_doc_mm"] = json!(allowance);
                    }
                }
                if built["kind"] == "flat" || engagement["selected_finish_flat"] == true {
                    engagement["authored_stepover_mm"] = wanted["stepover_mm"].clone();
                }
                if matches!(kind, "wall_finish" | "outside_profile") {
                    let depth = faced_top - num(&built, "floor_z_mm")?;
                    let limit = if kind == "outside_profile" && !plastic_finish {
                        (0.5 * num(spec, "diameter")?).min(depth / 2.)
                    } else {
                        depth
                    };
                    engagement["engagement_doc_mm"] = json!(limit);
                    if op["needs_roughing"] == true
                        && let Some((_, width)) = roughing_allowance
                    {
                        engagement["engagement_woc_mm"] = json!(width);
                    }
                    if kind == "outside_profile"
                        && roughing_allowance.is_none_or(|(floor, _)| {
                            floor > built["floor_z_mm"].as_f64().unwrap_or(floor) + 1e-6
                        })
                    {
                        let width = native_tools.side_stock_mm.max(0.2).min(num(spec, "diameter")?);
                        engagement["engagement_woc_mm"] = json!(width);
                    }
                    engagement["full_depth_finish"] = json!(plastic_finish);
                }
                if kind == "wall_finish" {
                    for key in ["radial_allowance_mm", "bottom_allowance_mm"] {
                        settings.resolve(key, wanted, &Value::Null, built[key].clone());
                    }
                    let leave = settings.values["radial_allowance_mm"].as_f64().unwrap_or(0.);
                    let incoming = num(&engagement, "engagement_woc_mm")?;
                    engagement["engagement_woc_mm"] = json!((incoming - leave).max(0.01));
                }
                let mut result = cutting::calculate_for_job(
                    material,
                    machine_profile.clone(),
                    spec,
                    &engagement,
                    coolant,
                )
                .map_err(|error| {
                    job_policy::limit(
                        &mut details,
                        None,
                        "Choose a compatible tool or machine, or reduce engagement",
                        Value::Null,
                    );
                    error
                })?;
                let mut values = result.values.clone();
                values
                    .as_object_mut()
                    .unwrap()
                    .append(details.as_object_mut().unwrap());
                details = values;
                details["tool"] = json!(id(spec));
                details["tool_kind"] = spec["type"].clone();
                details["operation_kind"] = built["kind"].clone();
                details["stickout_mm"] = spec["stickout"].clone();
                details["sources"]["stickout_mm"] = json!(if requested.is_some() {
                    "override"
                } else {
                    choice.map_or("auto", |reach| reach.source)
                });
                if let Some(plan) = choice.and_then(|reach| reach.plan.as_ref()).filter(|plan| plan.blocker.is_none()) {
                    details["explanations"]
                        .as_array_mut()
                        .unwrap()
                        .extend(plan.explanations.iter().map(|hint| json!(hint)));
                }
                if let Some(cap) = engagement_cap
                    && let Some(stepover) = details["stepover_mm"].as_f64()
                {
                    details["stepover_mm"] = json!(stepover.min(cap));
                }
                if !adaptive
                    && let Some(wall) = op["thin_wall_mm"].as_f64()
                    && let Some(depth) = details["stepdown_mm"].as_f64()
                    && matches!(kind, "wall_finish" | "slot")
                {
                    let limit = wall * if kind == "wall_finish" { 0.5 } else { 0.75 };
                    details["stepdown_mm"] = json!(depth.min(limit));
                }
                if let Some(surface) = finish_surface {
                    operation_settings::apply_ra(
                        &mut settings,
                        wanted,
                        spec,
                        surface,
                        &mut details,
                    )?;
                } else if wanted.get("surface_finish_ra").is_some() {
                    return Err("surface_finish_ra requires a finishing operation".into());
                }
                if built["kind"] == "waterline" {
                    details["stepdown_mm"] = details["stepover_mm"].clone();
                }
                if kind == "spot" {
                    details["peck_mm"] = Value::Null;
                }
                apply_calculated(&mut built, &details);
                if kind == "roughing" || kind == "slot" {
                    details["strategy"] = settings.values["strategy"].clone();
                    details["effective_strategy"] = built["clearing"]["kind"].clone();
                    if built["clearing"]["kind"] == "adaptive" {
                        details["path_strategy"] = built["clearing"]
                            .get("path_strategy")
                            .cloned()
                            .unwrap_or_else(|| {
                                json!(camlib::adaptive::AdaptivePathStrategy::default())
                            });
                    }
                }
                for key in [
                    "radial_allowance_mm",
                    "bottom_allowance_mm",
                    "spring_passes",
                ] {
                    if let Some(value) = built.get(key) {
                        details[key] = value.clone();
                    }
                }
                if kind == "facing" || kind == "wall_finish" {
                    details["total_depth_mm"] = json!(r(faced_top - num(&built, "floor_z_mm")?));
                }
                if built["kind"] == "thread_mill" {
                    built["radial_passes"] = json!(
                        built["radial_passes"]
                            .as_u64()
                            .unwrap_or(1)
                            .max(details["radial_passes"].as_u64().unwrap_or(1))
                    );
                }
                job_policy::apply_preset(
                    &mut built,
                    &mut details,
                    spec,
                    faced_top,
                    no_dwell,
                    plastic_finish,
                );
                apply_changes(&mut built, wanted, &op_id)?;
                if built["kind"] != "waterline"
                    && let Some(step) = built["stepdown_mm"].as_f64()
                    && let Some(length) = spec["flute_length"].as_f64()
                    && step > length
                {
                    let suggested = details["stepdown_mm"].clone();
                    job_policy::limit(
                        &mut details,
                        Some("stepdown"),
                        "Use calculated stepdown",
                        suggested,
                    );
                    return Err(format!(
                        "stepdown_mm {step} exceeds the cutting length {length}"
                    ));
                }
                if adaptive {
                    let diameter = num(spec, "diameter")?;
                    if let Some(width) = wanted["stepover_mm"].as_f64()
                        && engagement_cap.is_some_and(|cap| width > cap + 1e-9)
                    {
                        return Err("stepover_mm exceeds max engagement".into());
                    }
                    let increases_load = ["stepdown_mm", "stepover_mm"].iter().any(|key| {
                        wanted[*key].as_f64().is_some_and(|requested| {
                            result.values[*key].as_f64().is_none_or(|baseline| requested > baseline)
                        })
                    });
                    if increases_load {
                        engagement["authored_stepdown_mm"] = wanted["stepdown_mm"].clone();
                        engagement["authored_stepover_mm"] = wanted["stepover_mm"].clone();
                        result = cutting::calculate_for_job(
                            material,
                            machine_profile.clone(),
                            spec,
                            &engagement,
                            coolant,
                        )
                        .map_err(|error| format!("stepdown_mm or stepover_mm: {error}"))?;
                        let mut rates = result.values.clone();
                        details["notes"] = rates["notes"].clone();
                        for explanation in rates["explanations"].as_array().into_iter().flatten() {
                            if explanation["field"] == "power_kw"
                                && !details["explanations"].as_array().unwrap().contains(explanation)
                            {
                                details["explanations"].as_array_mut().unwrap().push(explanation.clone());
                            }
                        }
                        for key in [
                            "spindle_rpm",
                            "feed_mm_min",
                            "plunge_mm_min",
                            "stepdown_mm",
                            "stepover_mm",
                        ] {
                            if wanted.get(key).is_some() {
                                rates.as_object_mut().unwrap().remove(key);
                            } else {
                                details[key] = rates[key].clone();
                            }
                        }
                        apply_calculated(&mut built, &rates);
                    }
                    let width = wanted["stepover_mm"]
                        .as_f64()
                        .unwrap_or(num(&details, "stepover_mm")?);
                    if built["kind"] == "roughing" {
                        built["clearing"]["max_radial_engagement_mm"] = json!(width);
                    } else {
                        built["max_engagement_deg"] =
                            json!(operation_settings::adaptive_angle(width, diameter));
                    }
                }
                if built["kind"] == "drilling" && built["peck_mm"].as_f64() == Some(0.) {
                    built["peck_mm"] = Value::Null;
                }
                if built["kind"] == "drilling" {
                    // Match LinuxCNC's default re-entry. The post only packs a
                    // G83 when its expansion agrees with these checked moves.
                    if let Some(peck) = built["peck_mm"].as_f64() {
                        built["reentry_clearance_mm"] =
                            json!((peck / 2.).min(chipwise_gcode::linuxcnc::PECK_BACKOFF_MM));
                    } else if kind == "holes" && details["peck_mm"].is_null() {
                        details["peck_mm"] = json!(0.);
                    }
                    if built["canned_cycle"] == true {
                        details["cycle"] = json!(if built["peck_mm"].is_null() {
                            "G81"
                        } else {
                            "G83"
                        });
                    }
                }
                let limited =
                    crate::fixtures::limit_side_depth(setup, op, &mut built).or(vise_floor);
                if let (Some(limit), Some(requested)) = (limited, wanted["floor_z_mm"].as_f64())
                    && limit > requested + 1e-6
                {
                    job_policy::limit(
                        &mut details,
                        Some("floorZ"),
                        "Use a shallower depth or finish below the jaws in another setup",
                        json!(limit),
                    );
                    return Err(format!(
                        "floor_z_mm requests Z {requested:.2}, below the vise clearance at Z {limit:.2}."
                    ));
                }
                if limited.is_some() && !built["tabs"].is_null() {
                    return Err("Holding tabs require a profile through the blank. Set vise grip to 0 or choose different workholding.".into());
                }
                if limited.is_some() && vise_floor.is_none() {
                    notes.push(format!("{op_id}: depth limited by vise; finish in setup 2"));
                }
                let requested_clearance = num(&built, "clearance_z_mm")?;
                if wanted.get("clearance_z_mm").is_some() && requested_clearance < clearance {
                    job_policy::limit(
                        &mut details,
                        Some("clearance"),
                        "Use the setup's calculated clearance Z",
                        json!(clearance),
                    );
                    return Err(format!(
                        "clearance_z_mm must be at least Z {clearance:.2} to clear stock and workholding."
                    ));
                }
                built["clearance_z_mm"] = json!(requested_clearance.max(clearance));
                let sweep_tool = if !scoped.is_empty()
                    && matches!(
                        kind,
                        "roughing"
                            | "facing"
                            | "flat_finish"
                            | "wall_finish"
                            | "outside_profile"
                            | "edge_chamfer"
                    ) {
                    Some(serde_json::from_value(assembly(spec)?).map_err(|err| err.to_string())?)
                } else {
                    None
                };
                let floor = if matches!(kind, "edge_chamfer") || built["kind"] == "waterline" {
                    top - job_policy::required_reach(&built, spec, top)
                } else {
                    built["floor_z_mm"].as_f64().unwrap_or(top)
                };
                let areas: Vec<_> = avoid
                    .into_iter()
                    .flatten()
                    .cloned()
                    .chain(
                        scoped
                            .iter()
                            .filter(|fixture| {
                                // Jaw clearance is enforced by the cut floor and the solid sweep.
                                // Keep the XY restriction where lower moves can still reach a jaw.
                                fixture["kind"] != "vise"
                                    || crate::fixtures::lowest_side_depth(setup)
                                        .is_none_or(|limit| floor < limit - 1e-9)
                            })
                            .map(|fixture| {
                                crate::fixture_planning::avoid_area(
                                    fixture,
                                    sweep_tool.as_ref(),
                                    floor,
                                )
                            }),
                    )
                    .collect();
                if !areas.is_empty() {
                    built["limits"]["avoid"] = json!(areas);
                }
                let drill_tip = if built["kind"] == "drilling" {
                    cutting::drill_tip_length(spec)?
                } else {
                    0.
                };
                let skipped = crate::fixture_planning::filter_holes(
                    &scoped,
                    op,
                    &mut built,
                    num(spec, "diameter")?,
                    drill_tip,
                    &deferred_pilots,
                )?;
                if !skipped.is_empty() {
                    let skipped_features = crate::fixture_planning::skipped_json(&skipped);
                    for skip in skipped {
                        let feature = skip.feature.as_deref().unwrap_or("authored hole");
                        notes.push(format!("{op_id}: skipped {feature}. {}", skip.reason));
                        if kind == "holes"
                            && let Some(feature) = skip.feature
                        {
                            opened_holes.retain(|(id, _)| *id != feature);
                            deferred_pilots.insert(feature, skip.reason);
                        }
                    }
                    details["skippedFeatures"] = skipped_features;
                    if built["centers_mm"].as_array().is_some_and(Vec::is_empty) {
                        details["status"] = json!("skipped");
                        return Ok(None);
                    }
                }
                if (built["kind"] == "drilling" && built["canned_cycle"] == true)
                    || built["kind"] == "tapping"
                {
                    let entry = op["top_z"].as_f64().unwrap_or(top).min(top);
                    let clearance = num(&built, "clearance_z_mm")?;
                    let rise = retract_above.max(0.02);
                    // A selected hole can be posted with recess machining
                    // disabled. In that case start above the faced material.
                    let approach = if roughing_allowance.is_some() {
                        entry
                    } else {
                        entry.max(faced_top)
                    };
                    let plane = (approach + rise).min(clearance);
                    let link_z = if plane >= top + 0.02 {
                        plane
                    } else {
                        (top + rise).min(clearance)
                    };
                    let tool = serde_json::from_value(assembly(spec)?)
                        .map_err(|error| error.to_string())?;
                    let links = crate::fixture_planning::hole_traverse_heights(
                        &built,
                        &tool,
                        &scoped,
                        avoid.map_or(&[], Vec::as_slice),
                        link_z,
                        clearance,
                    )?;
                    built["between_holes_z_mm"] = json!(links);
                    built["entry_z_mm"] = json!(entry);
                    if built["kind"] == "tapping" {
                        built["retract_z_mm"] = json!(link_z);
                        built["feed_z_mm"] = json!(plane);
                    } else {
                        built["retract_z_mm"] = json!(plane);
                    }
                    settings.set(
                        "r_plane_z_mm",
                        json!(plane),
                        if selected["retract_mm"].is_number() { "job" } else { "auto" },
                    );
                }
                if kind == "thread" {
                    let omitted = details["skippedFeatures"].as_array().into_iter().flatten();
                    let available = features_of(op)
                        .into_iter()
                        .filter(|feature| !omitted.clone().any(|skip| skip["feature"] == *feature));
                    for feature in available {
                        let open_z = full_diameter_z
                            .get(&feature)
                            .ok_or_else(|| format!("{feature}: the pilot hole was not cut"))?;
                        let bottom_z = num(&built, "bottom_z_mm")?;
                        if bottom_z < open_z - 1e-6 {
                            return Err(format!(
                                "{feature}: thread ends {} mm below the full-diameter pilot",
                                show(r(open_z - bottom_z))
                            ));
                        }
                    }
                }
                details["fixtureParams"] = crate::fixtures::operation_params(
                    &built,
                    wanted,
                    fixture_clearance,
                    limited.is_some(),
                );
                if built["kind"] == "waterline" {
                    details["fixtureParams"]["floor_z_mm"] = json!({
                        "value":settings.values["floor_z_mm"],"unit":"mm",
                        "source":if wanted.get("floor_z_mm") == settings.values.get("floor_z_mm") { "override" } else { "auto" }
                    });
                }
                if kind == "facing"
                    && let Some(safe) = setup["part_bounds"]["max"][2].as_f64()
                {
                    let floor = num(&built, "floor_z_mm")?;
                    details["floor_z_mm"] = json!(r(safe));
                    if floor < safe - 0.001 {
                        details["verificationProblem"] =
                            crate::problems::facing_gouge(&op_id, top, floor, safe);
                    }
                }
                if kind == "flat_finish"
                    && let (Some(level), Some(top)) = (
                        op["flat_levels"][0]["z"].as_f64(),
                        setup["part_bounds"]["max"][2].as_f64(),
                    )
                    && (level - top).abs() < 1e-6
                {
                    details["finishes_stock_top"] = json!(true);
                }
                if kind == "wall_finish" {
                    let passes = ((faced_top - num(&built, "floor_z_mm")?) / num(&built, "stepdown_mm")?)
                        .ceil() as u64;
                    details["passes"] = json!(passes);
                    if plastic_finish && passes > 1 {
                        details["finish_stepdown_mode"] = json!("value");
                        details["finish_passes"] = json!(passes);
                        details["finish_stepdown"] = built["stepdown_mm"].clone();
                        for field in [
                            "finish_stepdown_mode",
                            "finish_passes",
                            "finish_stepdown",
                            "passes",
                        ] {
                            details["sources"][field] = json!("override");
                        }
                    }
                }
                let effective = operation_metadata::effective_cut(&built);
                if kind == "tap" {
                    let major = num(spec, "diameter")?;
                    details["tap_major_diameter_mm"] = json!(major);
                    details["tap_designation"] = json!(operation_metadata::tap_designation(
                        major,
                        num(spec, "pitch_mm")?,
                    ));
                    // Synchronized feed is derived from the final spindle speed.
                    for key in ["feed_mm_min", "plunge_mm_min"] {
                        details[key] = effective[key].clone();
                    }
                    if effective["feed_mm_min"]
                        .as_f64()
                        .is_some_and(|feed| feed > native_machine.max_feed_mm_min)
                    {
                        return Err("feed_mm_min exceeds the machine's maximum feed".into());
                    }
                }
                job_policy::machine_limits(&built, &mut details, &machine_profile)?;
                let (readouts, exceeds_load) = result.readouts(&built, wanted, &machine_profile);
                for (metric, field) in [
                    ("powerKw", "power_kw"),
                    ("mrr", "mrr_cm3_min"),
                    ("chipLoad", "chipload_mm"),
                    ("surfaceSpeed", "surface_speed_m_min"),
                ] {
                    if let Some(value) = readouts.get(metric) {
                        details[field] = value.clone();
                    }
                }
                details["readouts"] = readouts;
                if exceeds_load {
                    if kind == "tap" {
                        let suggested = details["spindle_rpm"].clone();
                        job_policy::limit(
                            &mut details,
                            Some("rpm"),
                            "Use a compatible tapping speed, tap or machine",
                            suggested,
                        );
                        let readouts = &details["readouts"];
                        if let Some(limits) = readouts["tappingLimits"].as_array() {
                            if limits.iter().any(|limit| limit == "torque_max") {
                                return Err(format!(
                                    "The tap needs {:.2} N·m at this speed and the spindle provides {:.2} N·m.",
                                    readouts["torqueNm"].as_f64().unwrap_or(0.),
                                    readouts["availableTorqueNm"].as_f64().unwrap_or(0.),
                                ));
                            }
                            if limits.iter().any(|limit| limit == "surface_speed_max") {
                                return Err("spindle_rpm exceeds the material's tapping speed range".into());
                            }
                            if limits.iter().any(|limit| limit == "power_max") {
                                return Err("The tap exceeds the spindle power budget. Reduce RPM while keeping the feed synchronized to the pitch, or select a stronger spindle.".into());
                            }
                        }
                        return Err("spindle_rpm exceeds a tapping speed, feed or spindle torque limit".into());
                    }
                    let suggested = details["feed_mm_min"].clone();
                    job_policy::limit(
                        &mut details,
                        Some("feed"),
                        "Reset cutting overrides or choose a stronger spindle",
                        suggested,
                    );
                    return Err(
                        "modeled cutting load exceeds the machine's power, torque or thrust limit"
                            .into(),
                    );
                }
                if let Some(cap) = engagement_cap
                    && crate::strategy::stepover(&built).is_some_and(|step| step > cap + 1e-9)
                {
                    return Err(format!("stepover exceeds max engagement ({cap} mm)"));
                }
                details["effective"] = effective;
                if matches!(kind, "facing" | "flat_finish")
                    && crate::operation_patterns::lower(
                        &mut built,
                        op,
                        setup,
                        spec,
                        &mut settings,
                        ["pattern", "linking", "pass_angle_deg", "cut_direction"]
                            .iter()
                            .all(|key| wanted.get(key).is_none()),
                    )?
                {
                    notes.push(format!("{parent}: workholding clearance leaves part of this finish for another setup"));
                }
                if kind == "edge_chamfer" {
                    let restricted = crate::operation_chamfer::lower(&mut built, op, spec)?;
                    if !restricted.is_empty() {
                        details["restrictedChamferEdges"] = json!(restricted);
                        notes.push(format!("{parent}: Workholding blocks part or all of chamfer edges {}. Deburr those areas after refixturing.", restricted.join(", ")));
                    }
                    if built["kind"] == "trace" {
                        built["checked_recess"] = json!(true);
                    }
                    if let Some(allowance) =
                        crate::operation_chamfer::allowance(op, &settings.values)?
                    {
                        chamfer_allowances.insert(op_id.clone(), allowance);
                    }
                }
                Ok(Some((built, spec)))
            })();
            match result {
                Ok(Some((built, spec))) => {
                    if probe.is_none()
                        && let Err(error) =
                            serde_json::from_value::<camlib::pocket::Operation>(built.clone())
                    {
                        let reason = format!("invalid operation geometry: {error}");
                        notes.push(format!("{parent}: {reason}"));
                        record_refusal(&mut calculated, &mut refusals, &op_id, reason);
                        continue;
                    }
                    if let Some(edges) = op["edge_stop_limits"].as_array() {
                        let selected = op["selected_edge_ids"].as_array();
                        let ids = edges
                            .iter()
                            .filter(|id| selected.is_none_or(|selected| selected.contains(id)))
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ");
                        if !ids.is_empty() {
                            let note = format!(
                                "Chamfer edges {ids} stop short of raised shoulders. Deburr the remaining ends separately."
                            );
                            program_notes.push(note.clone());
                            notes.push(format!("{parent}: {note}"));
                        }
                    }
                    // A restricted facing pass can leave stock at its previous height.
                    // Apply the same conservative rule during stickout probing.
                    if kind == "facing"
                        && avoid.is_none()
                        && scoped.iter().all(|fixture| fixture["kind"] == "vise")
                        && built.pointer("/limits/avoid").is_none()
                        && crate::fixtures::lowest_side_depth(setup).is_none_or(|limit| {
                            built["floor_z_mm"].as_f64()
                                .or(built["depth_z_mm"].as_f64())
                                .is_some_and(|floor| floor >= limit)
                        })
                    {
                        let depth_key = if built["kind"] == "trace" {
                            "depth_z_mm"
                        } else {
                            "floor_z_mm"
                        };
                        faced_top = faced_top.min(num(&built, depth_key)?);
                    } else if kind == "roughing" {
                        roughing_allowance = Some((
                            num(&built, "floor_z_mm")?,
                            num(&built, "radial_allowance_mm")?,
                        ));
                    }
                    operations.push(built);
                    full_diameter_z.extend(opened_holes);
                    if let Some(cell) = requested_cell {
                        needs_cell = Some(needs_cell.map_or(cell, |c| c.min(cell)));
                    }
                    if !used.iter().any(|u| id(u) == id(spec)) {
                        used.push(spec);
                    }
                }
                Ok(None) => {
                    if parent != &op_id && details["status"] != "skipped" {
                        record_refusal(
                            &mut calculated,
                            &mut refusals,
                            &op_id,
                            "one selected region has no supported toolpath".into(),
                        );
                    }
                }
                Err(error)
                    if op["floor_rest_tool"].is_string()
                        && error == "fixture clearance covers all selected finish paths" =>
                {
                    let reason = "Fixture clearance leaves this floor rest region for another setup";
                    details["status"] = json!("skipped");
                    details["reason"] = json!(reason);
                    notes.push(format!("{parent}: {reason}"));
                }
                Err(error)
                    if op["ball_rest"] == true
                        && error == additional_operations::NO_BALL_REST_TOOL =>
                {
                    details["status"] = json!("skipped");
                    details["reason"] = json!(error);
                    notes.push(format!("{parent}: {error}"));
                }
                Err(error)
                    if !scoped.is_empty()
                        && kind == "spot"
                        && op["user_authored"] != true
                        && wanted.get("tool").is_none()
                        && error == "no spot drill reaches the targeted entry" =>
                {
                    details["issue"] = json!("note");
                    notes.push(format!(
                        "{parent}: no spot drill reaches the targeted entry with this workholding"
                    ));
                }
                Err(error) => {
                    notes.push(format!("{parent}: {error}"));
                    record_refusal(&mut calculated, &mut refusals, &op_id, error);
                }
            }
            if missing_tool {
                details["issue"] = json!("noTool");
                details["fix"] = json!({"label":"Allow a compatible tool, change strategy, or disable the operation"});
                details["field"] = json!("tool");
            }
            if probe.is_none() {
                if let Some(outcome) = calculated.remove(&op_id) {
                    details
                        .as_object_mut()
                        .expect("calculated fields")
                        .extend(outcome.as_object().expect("operation outcome").clone());
                }
                let fields = settings.report(&details, wanted);
                details["params"] = fields;
                if !details.as_object().expect("calculated fields").is_empty() {
                    calculated.insert(op_id, details);
                }
            }
        }
        if probe.is_some() {
            continue;
        }
        assign_bore_owners(&mut operations, &setup_ops);
        if operations.is_empty() {
            log.extend(notes);
            log.push(format!("setup {setup_id}: nothing to post"));
            continue;
        }
        if library_data["prefs"]["keepOperationOrder"] != true {
            crate::operation_order::group_tools(setup, &mut operations, &parents);
        }
        let (x0, y0) = (bound(lo, 0)?, bound(lo, 1)?);
        let (x1, y1) = (bound(hi, 0)?, bound(hi, 1)?);
        let cell = match selected
            .get("cell_size_mm")
            .and_then(Value::as_f64)
            .filter(|c| *c != 0.)
        {
            Some(c) => c,
            None => format!("{:.2}", (x1 - x0).max(y1 - y0) / 400.)
                .parse::<f64>()
                .unwrap_or(0.1)
                .max(0.1),
        };
        let cell = match needs_cell {
            Some(needed) if needed < cell => {
                // Rounded down to a whole micrometre, so the grid is never coarser than needed.
                let fine = (needed * 1000.).floor() / 1000.;
                notes.push(format!("setup {setup_id}: stock grid {} mm, fine enough to prove the thread mill's neck clear of the hole wall", show(fine)));
                fine
            }
            _ => cell,
        };
        // Where the machine leaves each new tool: the spindle's gauge line at `gauge_z` over X Y.
        let gauges = used
            .iter()
            .map(|t| Ok(num(t, "stickout")? + num(t, "holder_length")?))
            .collect::<Result<Vec<f64>, String>>()?;
        let clearance = operations
            .iter()
            .filter_map(|op| op["clearance_z_mm"].as_f64())
            .fold(clearance, f64::max);
        let lowest = clearance + gauges.iter().copied().fold(f64::MIN, f64::max);
        let gauge_z = match selected
            .get("tool_change_gauge_z_mm")
            .and_then(Value::as_f64)
        {
            None => {
                if selected.get("tool_change_gauge_z_mm").is_some() {
                    return Err(
                        "post-change gauge Z must be finite numeric setup coordinates".into(),
                    );
                }
                lowest
            }
            Some(z) if !z.is_finite() => return Err("post-change gauge Z must be finite".into()),
            Some(z) if z < lowest => {
                return Err(format!(
                    "tool_change_gauge_z_mm {} puts a tool tip below the clearance height in setup {setup_id}: it must be at least {}",
                    show(z),
                    show(r(lowest))
                ));
            }
            Some(z) => z,
        };
        let change_xy = match selected.get("tool_change_xy_mm").and_then(Value::as_array) {
            Some(xy) if xy.len() == 2 => [
                xy[0]
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or("invalid post-change X")?,
                xy[1]
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or("invalid post-change Y")?,
            ],
            None => [x0, y0],
            _ => {
                return Err(
                    "post-change XY must contain two finite setup-frame coordinates".into(),
                );
            }
        };
        let first = operations[0]["tool"].as_str().unwrap_or("");
        let first_gauge = used
            .iter()
            .zip(&gauges)
            .find(|(t, _)| id(t) == first)
            .map_or(0., |(_, g)| *g);
        let manifest = json!({
            "version": 1,
            "run": {"id": format!("step2cam-{setup_id}"), "revision": "1"},
            "stock": {"version": 1, "units": "mm", "min_mm": lo, "max_mm": hi, "cell_size_mm": cell, "max_cells": u32::MAX},
            "tools": used.iter().map(|t| assembly(t)).collect::<Result<Vec<_>, _>>()?,
            "initial_position_mm": [change_xy[0], change_xy[1], gauge_z - first_gauge],
            "sweep": {"tolerance_mm": 1e-5, "chord_error_mm": 0.002, "max_tip_step_mm": 0.1, "max_segments": 100000,
                      "max_scratch_cells": u32::MAX, "max_changed_cells": u32::MAX, "max_cell_visits": 100000000},
            "operations": operations,
            "verification": {"scene": setup.get("scene"), "material": [], "stock_contact": {
                "tolerance_mm": 1e-5, "spatial_resolution_mm": 0.001, "max_nodes": 200000, "max_cell_reads": 2000000, "max_findings": 128}},
            "tool_change": {"gauge_z_mm": gauge_z, "xy_mm": change_xy},
            "rapid_retracts": true,
        });
        let tool_comments = used
            .iter()
            .filter_map(|tool| {
                let number = tool["number"].as_u64()? as u32;
                let diameter = tool["diameter"].as_f64()?;
                if tool["type"] == "tap" {
                    let pitch = tool["pitch_mm"].as_f64()?;
                    let designation = operation_metadata::tap_designation(diameter, pitch);
                    return Some((number, format!("T{number} D={diameter} mm - {designation} tap")));
                }
                let name = tool["name"].as_str().unwrap_or("");
                let name = if tool["type"] == "chamfer_mill" {
                    format!("{} deg chamfer mill", tool["angle"].as_f64()?)
                } else {
                    name.to_owned()
                };
                Some((number, format!("T{number} D={diameter} - {name}")))
            })
            .collect();
        jobs.push(Job {
            setup: setup_id.to_string(),
            manifest,
            notes,
            machine: native_machine,
            tool_comments,
            program_notes,
            parents,
            refusals,
            chamfer_allowances,
        });
    }
    Ok((jobs, log, calculated))
}

#[cfg(test)]
mod drill_tests {
    use super::*;

    #[test]
    fn blind_drill_uses_at_most_the_modeled_cone_and_never_extends_past_stock() {
        let data = cutting::default_library();
        let library = Library::new(&data).unwrap();
        let drill = library.drill(4.2).unwrap();
        let mut hole = json!({"diameter": 4.2, "bottom": "drill_point", "bottom_z": -12.0});
        let mut notes = Vec::new();
        let depth = |hole: &Value, stock_bottom, notes: &mut Vec<String>| {
            drill_depth(hole, drill, &library, stock_bottom, "hole", notes).unwrap()
        };

        assert_eq!(depth(&hole, -20., &mut notes), (-12., "tip", 0.));
        hole["tip_limit_z"] = json!(-12.5);
        assert_eq!(depth(&hole, -20., &mut notes), (-12.5, "tip", 0.));
        assert_eq!(depth(&hole, -12.25, &mut notes), (-12.25, "tip", 0.));
        hole["tip_limit_z"] = json!(-14.0);
        assert_eq!(depth(&hole, -20., &mut notes), (-12., "full_diameter", 0.));
    }

    #[test]
    fn an_explicit_zero_peck_is_lowered_as_unpecked_drilling() {
        let mut drill = json!({"peck_mm": 4.2});
        apply_changes(&mut drill, &json!({"peck_mm": 0.0}), "hole").unwrap();
        assert_eq!(drill["peck_mm"], Value::Null);
    }
}

#[cfg(test)]
mod roughing_width_tests {
    use super::*;

    #[test]
    fn completed_front_reports_contact_bounds_and_remaining_stock_on_cached_replans() {
        let part =
            crate::analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        let mut planner = crate::Planner::default();
        let baseline = planner.plan_preview(&part, crate::Job::default()).unwrap();
        let index = baseline
            .job
            .operations
            .iter()
            .position(|op| op.kind == "roughing")
            .unwrap();
        let mut job = baseline.job;
        // Leave the enclosed features to roughing so this fixture exercises
        // the front's true unentered areas and its confined entry strokes.
        for op in &mut job.operations {
            if matches!(op.kind.as_str(), "holes" | "counterbore") {
                op.enabled = false;
            }
        }
        job.operations[index]
            .overrides
            .insert("strategy".into(), json!("adaptive"));
        job.operations[index]
            .overrides
            .insert("stepover_mm".into(), json!(6.));
        let front = planner.plan_preview(&part, job).unwrap();
        let op = &front.job.operations[index];
        assert_eq!(op.status.as_deref(), Some("generated"), "{:?}", op.reason);
        let calculated = op.calculated.as_ref().unwrap();
        assert_eq!(calculated["path_strategy"], "engagement_front");
        let evidence = calculated["adaptiveCoverage"].clone();
        let layers = evidence["layers"].as_array().unwrap();
        assert!(layers.len() > 1);
        for layer in layers {
            assert_eq!(layer["radialWidthMm"].as_f64(), Some(6.));
            let bound = layer["ordinaryMaxDeg"].as_f64().unwrap();
            let target = layer["ordinaryLimitDeg"].as_f64().unwrap();
            assert!(bound > 0. && bound <= target + 1e-8);
        }
        assert!(layers.iter().any(|level| {
            level["reachableResidualMm2"].as_f64().unwrap() > 1.
                && !level["unenteredAreas"].as_array().unwrap().is_empty()
        }));
        assert!(layers.iter().any(|level| {
            level["confinedStrokes"].as_u64().unwrap() > 0
                && level["confinedLengthMm"].as_f64().unwrap() > 0.
                && level["confinedMaxDeg"].as_f64() > level["ordinaryLimitDeg"].as_f64()
        }));

        // Changing a later operation replays the checked prefix. Derived evidence
        // must come from that prefix, even if an old saved job claims otherwise.
        let mut edit = front.job;
        let setup = edit.operations[index].setup.clone();
        let downstream = edit.operations[index + 1..]
            .iter_mut()
            .rev()
            .find(|other| other.setup == setup && other.status.as_deref() == Some("generated"))
            .unwrap();
        let feed = downstream.calculated.as_ref().unwrap()["feed_mm_min"]
            .as_f64()
            .unwrap();
        downstream
            .overrides
            .insert("feed_mm_min".into(), json!(feed * 0.95));
        edit.operations[index].calculated.as_mut().unwrap()["adaptiveCoverage"] = json!("stale");
        let replay = planner.plan_preview(&part, edit).unwrap();
        assert!(replay.simulations.iter().any(|setup| setup.replayed > 1));
        assert_eq!(
            replay.job.operations[index].calculated.as_ref().unwrap()["adaptiveCoverage"],
            evidence
        );
        let mut raster = replay.job;
        raster.operations[index]
            .overrides
            .insert("strategy".into(), json!("raster"));
        let raster = planner.plan_preview(&part, raster).unwrap();
        let calculated = raster.job.operations[index].calculated.as_ref().unwrap();
        assert_eq!(calculated["effective_strategy"], "raster");
        assert!(calculated.get("adaptiveCoverage").is_none());
    }

    #[test]
    fn general_stock_roughing_resolves_requested_strategy_before_sizing_the_cut() {
        for (prefs, wanted, requested, effective) in [
            (json!({}), json!({}), "automatic", "offset"),
            (
                json!({"pocketRoughing":"adaptive"}),
                json!({}),
                "adaptive",
                "adaptive",
            ),
            (
                json!({"pocketRoughing":"adaptive"}),
                json!({"strategy":"automatic"}),
                "automatic",
                "offset",
            ),
            (
                json!({"pocketRoughing":"adaptive"}),
                json!({"strategy":"raster"}),
                "raster",
                "raster",
            ),
            (json!({}), json!({"strategy":"zigzag"}), "zigzag", "raster"),
        ] {
            let mut native =
                json!({"kind":"roughing","omit_empty_cuts":true,"peel_open_stock":true});
            let mut settings = Settings::default();
            settings.set("cut_direction", json!("conventional"), "override");
            operation_settings::roughing(
                &mut native,
                "roughing",
                &json!({"diameter":12.}),
                &mut settings,
                &wanted,
                &prefs,
            )
            .unwrap();
            assert_eq!(settings.values["strategy"], requested);
            assert_eq!(native["contour_tolerance_mm"].as_f64(), Some(0.));
            assert_eq!(native["clearing"]["kind"], effective);
            let _: camlib::roughing::RoughingClearing =
                serde_json::from_value(native["clearing"].clone()).unwrap();
            if effective == "adaptive" {
                assert_eq!(native["clearing"]["path_strategy"], "engagement_front");
                assert_eq!(native["clearing"]["cutting_sense"], "conventional");
                assert!(native.get("omit_empty_cuts").is_none());
                assert!(native.get("peel_open_stock").is_none());
            } else {
                assert_eq!(native["omit_empty_cuts"], true);
                assert_eq!(native["peel_open_stock"], true);
            }
        }
    }

    #[test]
    fn editor_stepover_reaches_native_clearing_in_every_strategy() {
        for (strategy, field) in [
            ("adaptive", "max_radial_engagement_mm"),
            ("raster", "stepover_mm"),
            ("offset", "stepover_mm"),
        ] {
            let mut native = json!({"kind":"roughing","spindle_rpm":0,"feed_mm_min":0,
                "plunge_mm_min":0, "stepdown_mm":0});
            let wanted = json!({"strategy":strategy,"stepover_mm":6.,"stepdown_mm":8.,
                "feed_mm_min":2548.9048855269593,"plunge_mm_min":382.3357328290439,
                "spindle_rpm":8091.810336806737});
            let mut settings = Settings::default();
            let cap = operation_settings::roughing(
                &mut native,
                "roughing",
                &json!({"diameter":12.}),
                &mut settings,
                &wanted,
                &json!({"maxEngagementPct":80.}),
            )
            .unwrap();
            assert_eq!(cap, Some(6.));
            apply_calculated(&mut native, &json!({"stepover_mm":1.25}));
            assert_eq!(native["clearing"][field], 1.25);
            apply_changes(&mut native, &wanted, "rough").unwrap();
            assert_eq!(native["clearing"][field], 6.);
            assert_eq!(crate::strategy::stepover(&native), Some(6.));
            assert_eq!(native["stepdown_mm"], 8.);
            assert!(native.get("stepover_mm").is_none());
            assert!(apply_changes(&mut native, &json!({"stepover_mm":0.}), "rough").is_err());
            for (width, pct, limit) in [(6.25, 80., 6.), (3.01, 25., 3.)] {
                let rejected = operation_settings::roughing(
                    &mut native,
                    "roughing",
                    &json!({"diameter":12.}),
                    &mut settings,
                    &json!({"strategy":strategy, "stepover_mm":width}),
                    &json!({"maxEngagementPct":pct}),
                )
                .unwrap_err();
                assert_eq!(
                    rejected,
                    format!("stepover exceeds max engagement ({limit} mm)")
                );
            }
        }
    }
}

fn record_refusal(
    calculated: &mut HashMap<String, Value>,
    refusals: &mut HashMap<String, String>,
    id: &str,
    reason: String,
) {
    let values = calculated.entry(id.into()).or_default();
    values["status"] = json!("refused");
    values["reason"] = json!(reason);
    refusals.insert(id.into(), reason);
}

fn apply_calculated(operation: &mut Value, values: &Value) {
    for key in [
        "spindle_rpm",
        "feed_mm_min",
        "plunge_mm_min",
        "stepdown_mm",
        "stepover_mm",
        "peck_mm",
    ] {
        let Some(value) = values.get(key) else {
            continue;
        };
        let target = match key {
            "stepover_mm" => crate::strategy::stepover_pointer(operation).into(),
            "plunge_mm_min" if operation.get("entry_feed_mm_min").is_some() => {
                "/entry_feed_mm_min".into()
            }
            key => format!("/{key}"),
        };
        if let Some(slot) = operation.pointer_mut(&target) {
            *slot = value.clone();
        }
    }
    if let Some(feed) = operation.get_mut("retract_feed_mm_min") {
        if feed.is_null() {
            *feed = values["feed_mm_min"].clone();
        }
    }
}

/// An explicit choice either succeeds or refuses; it never becomes an automatic pick.
fn chosen<'a>(
    library: &Library<'a>,
    wanted: &Value,
    op_id: &str,
    types: &[&str],
    fits: impl Fn(&Value) -> Result<(), String>,
    _notes: &mut Vec<String>,
) -> Result<Option<&'a Value>, String> {
    let Some(raw) = wanted.get("tool") else {
        return Ok(None);
    };
    let name = raw
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("{op_id}: tool must be a nonempty library id"))?;
    let tool = library
        .tools
        .iter()
        .copied()
        .find(|tool| id(tool) == name)
        .ok_or_else(|| format!("{op_id}: selected tool {name} is not in the tool library"))?;
    let kind = tool["type"].as_str().unwrap_or("");
    if !types.contains(&kind) {
        return Err(format!(
            "{op_id}: selected {} tool {name} cannot cut this operation",
            kind.replace('_', " ")
        ));
    }
    fits(tool).map_err(|why| format!("{op_id}: selected tool {name}: {why}"))?;
    Ok(Some(tool))
}

/// Every explicit setting must apply; a rejected request remains a refusal.
fn apply_changes(out: &mut Value, wanted: &Value, op_id: &str) -> Result<(), String> {
    let changes = wanted
        .as_object()
        .ok_or_else(|| format!("{op_id}: overrides must be an object"))?;
    for (key, value) in changes {
        if key == "hole_method" {
            if value != "bore" || out["kind"] != "bore" {
                return Err(format!("{op_id}: hole_method must select a helical bore for this operation"));
            }
            continue;
        }
        if matches!(key.as_str(), "tool" | "stickout_mm") || operation_settings::specialized(key) {
            continue;
        }
        let signed = matches!(key.as_str(), "floor_z_mm" | "clearance_z_mm");
        let zero = matches!(
            key.as_str(),
            "radial_allowance_mm" | "bottom_allowance_mm" | "peck_mm" | "spring_passes"
        );
        let number = value
            .as_f64()
            .filter(|n| {
                n.is_finite()
                    && if signed {
                        n.abs() <= 1e6
                    } else if zero {
                        *n >= 0.
                    } else {
                        *n > 0.
                    }
            })
            .ok_or_else(|| {
                format!(
                    "{op_id}: {key} must be a finite {} number",
                    if signed {
                        "setup Z"
                    } else if zero {
                        "nonnegative"
                    } else {
                        "positive"
                    }
                )
            })?;
        let integer = key.ends_with("_passes") || (key == "spindle_rpm" && out["kind"] != "roughing");
        if integer && number.fract() != 0. {
            return Err(format!("{op_id}: {key} must be an integer"));
        }
        let target = match key.as_str() {
            "stepover_mm" => crate::strategy::stepover_pointer(out).to_string(),
            "plunge_mm_min"
                if out.get("plunge_mm_min").is_none() && out.get("entry_feed_mm_min").is_some() =>
            {
                "/entry_feed_mm_min".to_string()
            }
            "floor_z_mm" if out["kind"] == "facing" => "/floor_z_mm".into(),
            "clearance_z_mm" => "/clearance_z_mm".into(),
            "radial_passes"
            | "spring_passes"
            | "spindle_rpm"
            | "stepdown_mm"
            | "feed_mm_min"
            | "plunge_mm_min"
            | "peck_mm"
            | "radial_allowance_mm"
            | "bottom_allowance_mm" => format!("/{key}"),
            _ => return Err(format!("{op_id}: unknown requested setting {key}")),
        };
        let slot = out
            .pointer_mut(&target)
            .ok_or_else(|| format!("{op_id}: this operation does not support {key}"))?;
        *slot = if key == "peck_mm" && number == 0. {
            Value::Null
        } else if integer {
            json!(number.round() as u64)
        } else {
            json!(number)
        };
    }
    Ok(())
}
