//! Cam plan + tool library -> camlib jobs: which tool cuts each operation, and how deep.
//! A job is camlib's manifest, plain JSON, one per setup.
use crate::{
    cutting,
    plan::{PLAN_FORMAT, r, show},
};
use chipwise_post::Machine;
use serde_json::{Value, json};
use std::collections::HashMap;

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
/// How far out along a chamfer mill's cone the chamfer's lower edge is cut (mm), so the flank cuts.
const TIP_CLEARANCE: f64 = 0.5;

fn num(v: &Value, key: &str) -> Result<f64, String> {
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
                tool["type"] == "face_mill" && tool["material_overrides"].get(material).is_some()
            }) {
                return Ok(Some(tool));
            }
        }
        Ok(self.end_mills().last().copied())
    }

    fn finish_mill(&self, depth: f64) -> Option<&'a Value> {
        self.tools
            .iter()
            .copied()
            .filter(|t| {
                t["type"] == "ball_mill"
                    && t["stickout"].as_f64().is_some_and(|reach| reach > depth)
            })
            .max_by(|a, b| {
                a["diameter"]
                    .as_f64()
                    .unwrap_or(0.)
                    .total_cmp(&b["diameter"].as_f64().unwrap_or(0.))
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
    /// A 90° chamfer mill wide enough for the width, with the tip clear of the edge.
    fn chamfer_mill(&self, width: f64) -> Option<&'a Value> {
        self.tools.iter().copied().find(|t| {
            t["type"] == "chamfer_mill"
                && t["angle"].as_f64() == Some(90.)
                && t["diameter"].as_f64().unwrap_or(0.) / 2.
                    >= t["tip_diameter"].as_f64().unwrap_or(f64::MAX) / 2. + TIP_CLEARANCE + width
        })
    }
    /// The largest thread mill that can cut this thread: its pitch range (if it states one) takes
    /// the pitch, it fits the drilled hole, its neck clears the crests and it reaches the thread's
    /// bottom. With none, the reasons the others were refused.
    fn thread_mill(
        &self,
        op: &Value,
        stock_top: f64,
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
            .filter(|t| t["type"] == "thread_mill")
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

fn assembly(spec: &Value) -> Result<Value, String> {
    let name = id(spec);
    let (diameter, stickout) = (num(spec, "diameter")?, num(spec, "stickout")?);
    let gauge = stickout + num(spec, "holder_length")?;
    let radius = num(spec, "holder_diameter")? / 2.;
    let drill = matches!(spec["type"].as_str(), Some("drill" | "spot_drill"));
    if spec["type"] == "thread_mill" {
        return Ok(json!({
            "id": name,
            "cutter": {
                "id": name, "name": name, "shape": {"kind": "flat"}, "diameter_mm": diameter,
                "cutting_length_mm": num(spec, "tooth_height")?, "overall_length_mm": num(spec, "overall_length")?,
                "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(diameter),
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
                "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(diameter),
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
            "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(diameter),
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

fn drill_tip_length(spec: &Value) -> Result<f64, String> {
    Ok(num(spec, "diameter")? / 2. / (num(spec, "point_angle")?.to_radians() / 2.).tan())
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
    let tip = drill_tip_length(drill)?;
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
        // quiddity's depth ends where the cone starts: full diameter there.
        notes.push(format!("{op_id}: ⌀{} drill-point holes: full diameter at the model's depth; the point ends {} mm deeper, at the {}° drill's angle (the model's cone angle is not read)", show(d), show(r(tip)), drill["point_angle"]));
        return Ok((bottom_z, "full_diameter", 0.));
    }
    if kind == "flat" {
        notes.push(format!("{op_id}: ⌀{} flat-bottomed holes: the drill's tip stops at the bottom, so full diameter ends {} mm short of it and a point is left", show(d), show(r(tip))));
    } else {
        notes.push(format!(
            "{op_id}: ⌀{} holes with an unknown bottom: the drill's tip stops at the model's depth",
            show(d)
        ));
    }
    Ok((bottom_z, "tip", 0.))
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

fn point2(v: &Value) -> Result<[f64; 2], String> {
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

pub struct Job {
    pub setup: String,
    /// camlib's manifest.
    pub manifest: Value,
    pub notes: Vec<String>,
    pub machine: Machine,
}

/// One camlib job for each setup of a plan that has something it can cut.
pub fn jobs(
    plan: &Value,
    library_data: &Value,
) -> Result<(Vec<Job>, Vec<String>, HashMap<String, Value>), String> {
    if plan["format"] != PLAN_FORMAT {
        return Err("not a step2cam plan".into());
    }
    let empty = json!({});
    let overrides = library_data.get("overrides").unwrap_or(&empty);
    let material = library_data["material"]
        .as_str()
        .ok_or("job material is missing")?;
    let machine_id = library_data["machine_id"]
        .as_str()
        .ok_or("job machine is missing")?;
    let mut calculated = HashMap::new();
    let (mut jobs, mut log) = (vec![], vec![]);
    for setup in plan["setups"].as_array().ok_or("plan has no setups")? {
        let setup_id = setup["id"].as_str().unwrap_or("");
        let selected = library_data;
        let library = Library::new(selected)?;
        let native_machine: Machine = serde_json::from_value(selected["machine"].clone())
            .map_err(|error| format!("selected machine profile: {error}"))?;
        native_machine.validate()?;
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
        for op in setup["operations"]
            .as_array()
            .ok_or("setup has no operations")?
        {
            let kind = op["kind"].as_str().unwrap_or("");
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
            let wanted = overrides.get(&op_id).unwrap_or(&empty);
            let mut opened_holes = Vec::new();
            let mut requested_cell: Option<f64> = None;
            let result = (|| -> Result<Option<(Value, &Value)>, String> {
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
                let spec: &Value;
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
                            notes.push(format!(
                                "{op_id}: no end mill to {} with",
                                if kind == "facing" { "face" } else { "rough" }
                            ));
                            return Ok(None);
                        };
                        spec = s;
                        let stepover = num(s, "diameter")? / 2.;
                        if kind == "facing" {
                            let mut out = json!({
                                "kind": "facing", "id": op_id, "tool": id(s), "floor_z_mm": num(op, "floor_z")?,
                                "stepdown_mm": num(s, "flute_length")?, "stepover_mm": stepover, "clearance_z_mm": clearance,
                                "axis": "x", "mode": "zigzag", "reverse": false, "entry_air_gap_mm": 1.0, "edge_overlap_mm": null,
                            });
                            cutting(&mut out, s, true)?;
                            out
                        } else {
                            let error = num(op, "surface_error_mm")?;
                            let radial = selected
                                .get("radial_allowance_mm")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.3)
                                .max(2. * error);
                            let bottom = selected
                                .get("bottom_allowance_mm")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.2)
                                .max(2. * error);
                            let mut out = json!({
                                "kind": "roughing", "omit_empty_cuts": true, "id": op_id, "tool": id(s), "target": surface(op)?,
                                "clearing": {"kind": "raster", "stepover_mm": stepover, "routing": "economical"},
                                "top_z_mm": num(op, "top_z")?, "floor_z_mm": num(op, "floor_z")?,
                                "stepdown_mm": num(s, "flute_length")?, "clearance_z_mm": clearance,
                                "radial_allowance_mm": radial, "bottom_allowance_mm": bottom, "clockwise": true,
                                "entry": {"kind": "stock_edge_or_helix", "angle_rad": 3f64.to_radians()},
                            });
                            cutting(&mut out, s, true)?;
                            notes.push(format!("{op_id}: clears {} mm from the walls and leaves a {} mm web around the part; it cuts the margin where vise jaws on the stock would be, so hold the stock from below or by the web", show(radial), show(num(op, "web_mm")?)));
                            out
                        }
                    }
                    "parallel_finish" => {
                        let floor = num(op, "floor_z")?;
                        let Some(mill) =
                            chosen(&library, wanted, &op_id, &["ball_mill"], any, &mut notes)?
                                .or(library.finish_mill(top - floor))
                        else {
                            return Err("no ball end mill reaches the finishing floor".into());
                        };
                        spec = mill;
                        let mut out = json!({
                            "kind": "parallel", "id": op_id, "tool": id(mill), "surface": surface(op)?,
                            "floor_z_mm": floor, "stepover_mm": num(mill, "diameter")? / 4.,
                            "stock_to_leave_mm": 0., "path_error_mm": 0.03, "safety_margin_mm": 0.01,
                            "entry_air_gap_mm": 1., "clearance_z_mm": clearance,
                            "retract_z_mm": retract, "feed_z_mm": retract,
                            "rest_threshold_mm": 0.1,
                        });
                        cutting(&mut out, mill, true)?;
                        out
                    }
                    "holes" => {
                        let d = num(op, "diameter")?;
                        let mine = chosen(
                            &library,
                            wanted,
                            &op_id,
                            &["drill", "end_mill"],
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
                        let (drill_pick, mill_pick) = match mine {
                            Some(t) if t["type"] == "drill" => (Some(t), None),
                            Some(t) => (None, Some(t)),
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
                            let open_z = if reference == "full_diameter" {
                                depth
                            } else {
                                depth + drill_tip_length(drill)?
                            };
                            opened_holes.extend(features_of(op).into_iter().map(|f| (f, open_z)));
                            let mut out = json!({
                                "kind": "drilling", "id": op_id, "tool": id(drill), "centers_mm": op["centers"], "depth_z_mm": depth,
                                "depth_reference": reference, "peck_mm": drill.get("peck_mm").filter(|p| truthy_number(p)), "peck_mode": "full_retract",
                                "retract_z_mm": retract, "chip_break_lift_mm": 1.0, "reentry_clearance_mm": 0.5,
                                "allow_breakthrough_mm": allow, "clearance_z_mm": clearance,
                                "retract_feed_mm_min": null,
                            });
                            cutting(&mut out, drill, false)?;
                            out
                        } else if let Some(mill) = mill_pick {
                            spec = mill;
                            let floor = bore_floor(op, &library, stock_bottom, &op_id, &mut notes)?;
                            opened_holes.extend(features_of(op).into_iter().map(|f| (f, floor)));
                            bore(&op_id, mill, &op["centers"], d, floor, clearance, retract)?
                        } else {
                            let features: Vec<&str> = op["features"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .collect();
                            notes.push(format!("{op_id}: no drill of ⌀{} and no end mill small enough to bore it ({})", show(d), features.join(", ")));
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
                        let (mill, why) = library.thread_mill(op, top)?;
                        let Some(mill) = mill else {
                            let reasons = if why.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", why.join("; "))
                            };
                            notes.push(format!(
                                "{op_id}: {thread}: no thread mill can cut it{reasons}"
                            ));
                            return Ok(None);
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
                            notes.push(format!("{op_id}: {thread}: {}'s neck passes {} mm from the hole wall; proving that needs a {} mm stock grid, too fine for this part (use a thread mill with a narrower neck)", id(mill), show(r(neck_room)), show(r(cell))));
                            return Ok(None);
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
                            "top_z_mm": num(op, "top_z")?, "floor_z_mm": floor,
                            "stepdown_mm": num(mill, "flute_length")?, "stepover_mm": num(mill, "diameter")? / 2.,
                            "clearance_z_mm": clearance, "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0,
                            "entry": {"kind": "helix", "angle_rad": 3f64.to_radians()},
                            "retract_z_mm": retract, "feed_z_mm": retract,
                        });
                        cutting(&mut out, mill, true)?;
                        out
                    }
                    "wall_finish" => {
                        // Only for a chamfer: other walls keep the roughing allowance, as ever.
                        let width_needed = setup["operations"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|o| o["kind"] == "edge_chamfer")
                            .map_or(Ok(0.), |o| num(o, "width"))?;
                        if library.chamfer_mill(width_needed).is_none() {
                            notes.push(format!("{op_id}: no chamfer mill for the edges, so the wall keeps its roughing allowance"));
                            return Ok(None);
                        }
                        let Some(mill) =
                            chosen(&library, wanted, &op_id, &["end_mill"], any, &mut notes)?
                                .or(library.clearing("roughing")?)
                        else {
                            notes.push(format!("{op_id}: no end mill to finish the wall with"));
                            return Ok(None);
                        };
                        spec = mill;
                        let mut out = json!({
                            "kind": "contour", "id": op_id, "tool": id(mill), "region": region(&op_id, &op["outer"], &json!([])),
                            "boundaries": "outer", "floor_z_mm": num(op, "floor_z")?, "stepdown_mm": num(mill, "flute_length")?,
                            "clearance_z_mm": clearance, "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0,
                            "boundary_tolerance_mm": 0.01, "reverse": false, "lead_in_mm": 0.0, "lead_out_mm": 0.0,
                            "retract_z_mm": retract, "feed_z_mm": retract,
                        });
                        cutting(&mut out, mill, true)?;
                        out
                    }
                    "edge_chamfer" => {
                        let width = num(op, "width")?;
                        let Some(mill) = library.chamfer_mill(width) else {
                            notes.push(format!("{op_id}: no 90° chamfer mill wide enough for the r{} edges, so they stay sharp", show(num(op, "radius")?)));
                            return Ok(None);
                        };
                        spec = mill;
                        let mut out = json!({
                            "kind": "chamfer", "id": op_id, "tool": id(mill), "region": region(&op_id, &op["outer"], &op["holes"]),
                            "boundaries": op["boundaries"], "top_z_mm": num(op, "top_z")?, "width_mm": width,
                            "clearance_z_mm": clearance, "tip_clearance_mm": TIP_CLEARANCE, "width_step_mm": null,
                            "boundary_tolerance_mm": 0.01, "reverse": false, "lead_in_mm": 0.0, "lead_out_mm": 0.0,
                            "retract_z_mm": retract, "feed_z_mm": retract,
                        });
                        cutting(&mut out, mill, true)?;
                        notes.push(format!("{op_id}: the model's r{} top edges are cut as {} mm 45° chamfers meeting the round at its middle, not as the round; the bottom edges are not cut", show(num(op, "radius")?), show(width)));
                        out
                    }
                    other => {
                        notes.push(format!("{op_id}: unknown operation kind {other:?}"));
                        return Ok(None);
                    }
                };
                if matches!(kind, "thread" | "edge_chamfer") && wanted.get("tool").is_some() {
                    return Err(format!(
                        "{op_id}: choosing the tool for a {} is not supported; remove the explicit tool override",
                        kind.replace('_', " ")
                    ));
                }
                built["work_offset"] = json!(work_offset);
                built["coolant"] = selected["coolant"].clone();
                let vise_floor = crate::fixtures::limit_side_depth(setup, op, &mut built);
                if let Some(floor) = vise_floor {
                    notes.push(format!(
                        "{op_id}: depth limited by vise to Z {}; finish in setup 2",
                        show(r(floor))
                    ));
                }
                let mut engagement = built.clone();
                if engagement["top_z_mm"].is_null() {
                    engagement["top_z_mm"] = op.get("top_z").cloned().unwrap_or(json!(top));
                }
                if kind == "parallel_finish" {
                    engagement["engagement_doc_mm"] = json!(0.3);
                }
                let mut values = cutting::calculate(material, machine_id, spec, &engagement)?;
                apply_calculated(&mut built, &values);
                values["tool"] = json!(id(spec));
                values["operation_kind"] = built["kind"].clone();
                for key in ["radial_allowance_mm", "bottom_allowance_mm"] {
                    if let Some(value) = built.get(key) {
                        values[key] = value.clone();
                    }
                }
                calculated.insert(op_id.clone(), values.clone());
                apply_changes(&mut built, wanted, &op_id)?;
                let limited =
                    crate::fixtures::limit_side_depth(setup, op, &mut built).or(vise_floor);
                if limited.is_some() && vise_floor.is_none() {
                    notes.push(format!("{op_id}: depth limited by vise; finish in setup 2"));
                }
                built["clearance_z_mm"] = json!(num(&built, "clearance_z_mm")?.max(clearance));
                let scoped: Vec<_> = crate::fixtures::applicable(setup, &op_id).collect();
                let sweep_tool = if !scoped.is_empty() && matches!(kind, "roughing" | "facing") {
                    Some(serde_json::from_value(assembly(spec)?).map_err(|err| err.to_string())?)
                } else {
                    None
                };
                let floor = built["floor_z_mm"].as_f64().unwrap_or(top);
                let areas: Vec<_> = avoid
                    .into_iter()
                    .flatten()
                    .cloned()
                    .chain(scoped.iter().map(|fixture| {
                        crate::fixture_planning::avoid_area(fixture, sweep_tool.as_ref(), floor)
                    }))
                    .collect();
                if !areas.is_empty() {
                    built["limits"] = json!({"avoid": areas});
                }
                let drill_tip = if built["kind"] == "drilling" {
                    drill_tip_length(spec)?
                } else {
                    0.
                };
                let skipped = crate::fixture_planning::filter_holes(
                    setup,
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
                    values["skippedFeatures"] = skipped_features;
                    if built["centers_mm"].as_array().is_some_and(Vec::is_empty) {
                        values["status"] = json!("skipped");
                        calculated.insert(op_id.clone(), values);
                        return Ok(None);
                    }
                }
                if kind == "thread" {
                    let omitted = values["skippedFeatures"].as_array().into_iter().flatten();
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
                values["fixtureParams"] = crate::fixtures::operation_params(
                    &built,
                    wanted,
                    fixture_clearance,
                    limited.is_some(),
                );
                if kind == "facing"
                    && let Some(safe) = setup["part_bounds"]["max"][2].as_f64()
                {
                    let floor = num(&built, "floor_z_mm")?;
                    values["floor_z_mm"] = json!(r(safe));
                    if floor < safe - 0.001 {
                        values["verificationProblem"] =
                            crate::problems::facing_gouge(&op_id, top, floor, safe);
                    }
                }
                calculated.insert(op_id.clone(), values);
                for key in [
                    "feed_mm_min",
                    "plunge_mm_min",
                    "entry_feed_mm_min",
                    "retract_feed_mm_min",
                ] {
                    if built[key]
                        .as_f64()
                        .is_some_and(|feed| feed > native_machine.max_feed_mm_min)
                    {
                        return Err(format!("{key} exceeds the machine's maximum feed"));
                    }
                }
                let rpm = num(&built, "spindle_rpm")?;
                if rpm > native_machine.max_spindle_rpm || rpm < native_machine.min_spindle_rpm {
                    return Err("spindle_rpm is outside the machine's running range".into());
                }
                Ok(Some((built, spec)))
            })();
            match result {
                Ok(Some((built, spec))) => {
                    if op["user_authored"] == true {
                        if let Err(error) =
                            serde_json::from_value::<camlib::pocket::Operation>(built.clone())
                        {
                            notes.push(format!("{op_id}: invalid operation geometry: {error}"));
                            continue;
                        }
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
                Ok(None) => {}
                Err(error) => notes.push(format!("{op_id}: {error}")),
            }
        }
        if operations.is_empty() {
            log.extend(notes);
            log.push(format!("setup {setup_id}: nothing to post"));
            continue;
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
        jobs.push(Job {
            setup: setup_id.to_string(),
            manifest,
            notes,
            machine: native_machine,
        });
    }
    Ok((jobs, log, calculated))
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
            "stepover_mm" if operation.get("radial_stepover_mm").is_some() => {
                "/radial_stepover_mm".into()
            }
            "stepover_mm" if operation["clearing"].get("stepover_mm").is_some() => {
                "/clearing/stepover_mm".into()
            }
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

fn truthy_number(v: &Value) -> bool {
    v.as_f64().is_some_and(|x| x != 0.)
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
    crate::strategy::apply(out, wanted, op_id)?;
    for (key, value) in changes {
        if key == "tool" || key == "strategy" {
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
        if key == "spindle_rpm" && number.round() < 1. {
            return Err(format!("{op_id}: spindle_rpm rounds below one RPM"));
        }
        if key.ends_with("_passes") && number.fract() != 0. {
            return Err(format!("{op_id}: {key} must be an integer"));
        }
        let target = match key.as_str() {
            "stepover_mm" if out.get("radial_stepover_mm").is_some() => {
                "/radial_stepover_mm".to_string()
            }
            "stepover_mm" if out["clearing"].get("stepover_mm").is_some() => {
                "/clearing/stepover_mm".to_string()
            }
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
            | "stepover_mm"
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
        *slot = if key.ends_with("_passes") || key == "spindle_rpm" {
            json!(number.round() as u64)
        } else {
            json!(number)
        };
    }
    Ok(())
}
