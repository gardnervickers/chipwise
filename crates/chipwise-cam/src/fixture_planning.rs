//! Translate physical fixture geometry into constraints for the native planner.
use crate::fixtures;
use camlib::{limits::REGION_CLEARANCE, tool::ToolAssembly};
use serde_json::{Value, json};
use std::collections::HashMap;

fn verification_margin() -> f64 {
    let options = camlib::verification::Options::default();
    options.spatial_resolution_mm + 2. * options.tolerance_mm
}

/// A single conservative footprint per fixture keeps camlib's avoid-area count
/// unchanged. Camlib already offsets the footprint for the cutter radius.
pub(crate) fn avoid_area(fixture: &Value, tool: Option<&ToolAssembly>, floor: f64) -> Value {
    let mut area = fixture["avoid"].clone();
    let margin = verification_margin();
    let top = area["top_z_mm"].as_f64().expect("resolved fixture top") + margin;
    area["top_z_mm"] = json!(top);
    let reach = top - floor + REGION_CLEARANCE;
    let pad = margin + tool.map_or(0., |tool| assembly_pad(tool, reach));
    if pad > 0. {
        let vertices = area["region"]["components"][0]["outer"]["vertices"]
            .as_array_mut()
            .expect("resolved rectangular fixture");
        for (i, vertex) in vertices.iter_mut().enumerate() {
            let x = vertex[0].as_f64().expect("resolved fixture X");
            let y = vertex[1].as_f64().expect("resolved fixture Y");
            vertex[0] = json!(x + if i == 0 || i == 3 { -pad } else { pad });
            vertex[1] = json!(y + if i < 2 { -pad } else { pad });
        }
    }
    area
}

fn assembly_pad(tool: &ToolAssembly, reach: f64) -> f64 {
    let cutter = &tool.cutter;
    let radius = cutter.diameter_mm / 2.;
    let shoulder =
        cutter.cutting_length_mm + cutter.neck.as_ref().map_or(0., |neck| neck.length_mm);
    let mut widest = radius;
    if let Some(neck) = &cutter.neck
        && reach >= cutter.cutting_length_mm
    {
        widest = widest.max(neck.diameter_mm / 2.);
    }
    if reach >= shoulder && shoulder < tool.stickout_mm {
        widest = widest.max(cutter.shank_diameter_mm / 2.);
    }
    for section in tool
        .holders
        .iter()
        .filter(|section| reach >= section.z_min_mm)
    {
        widest = widest.max(section.radius_min_mm).max(section.radius_max_mm);
    }
    widest - radius
}

pub(crate) fn hole_holder_clearance_top(
    setup: &Value,
    operation: &Value,
    tool: &Value,
    stock_top: f64,
) -> f64 {
    let Some(centers) = operation["centers_mm"].as_array() else {
        return stock_top;
    };
    let (Some(diameter), Some(holder_diameter)) =
        (tool["diameter"].as_f64(), tool["holder_diameter"].as_f64())
    else {
        return stock_top;
    };
    let orbit = operation["diameter_mm"]
        .as_f64()
        .map_or(0., |hole| (hole - diameter).max(0.) / 2.);
    let holder_radius = holder_diameter / 2.;
    let id = operation["id"].as_str().expect("built operation id");
    let margin = verification_margin();
    // The holder follows each hole center or its helical orbit. Extend only
    // tools whose holders project over a fixture in the operation's scope.
    fixtures::applicable(setup, id)
        .filter_map(|fixture| {
            let top = fixture["max"][2].as_f64().expect("resolved fixture top") + margin;
            if top <= stock_top {
                return None;
            }
            centers
                .iter()
                .filter_map(|center| Some([center[0].as_f64()?, center[1].as_f64()?]))
                .any(|xy| xy_box_distance(fixture, xy, margin) <= holder_radius + orbit)
                .then_some(top)
        })
        .fold(stock_top, f64::max)
}

fn xy_box_distance(fixture: &Value, xy: [f64; 2], margin: f64) -> f64 {
    let [dx, dy] = std::array::from_fn(|axis| {
        let lo = fixture["min"][axis]
            .as_f64()
            .expect("resolved fixture minimum");
        let hi = fixture["max"][axis]
            .as_f64()
            .expect("resolved fixture maximum");
        (lo - margin - xy[axis]).max(xy[axis] - hi - margin).max(0.)
    });
    dx.hypot(dy)
}

pub(crate) struct SkippedHole {
    pub feature: Option<String>,
    center: [f64; 2],
    pub reason: String,
}

impl SkippedHole {
    fn json(&self) -> Value {
        json!({"feature":self.feature,"center":self.center.map(crate::plan::r),"reason":self.reason,"source":"job","status":"skipped"})
    }
}

pub(crate) fn skipped_json(skipped: &[SkippedHole]) -> Value {
    Value::Array(skipped.iter().map(SkippedHole::json).collect())
}

/// Cut footprints are the same disks checked by camlib. Account for the full
/// drill tip on a full-diameter depth. A deferred pilot also defers its thread.
pub(crate) fn filter_holes(
    setup: &Value,
    geometry: &Value,
    operation: &mut Value,
    cutter_diameter: f64,
    drill_tip: f64,
    deferred_pilots: &HashMap<String, String>,
) -> Result<Vec<SkippedHole>, String> {
    let (diameter, floor) = match operation["kind"].as_str() {
        Some("drilling") => {
            let tip = if operation["depth_reference"] == "full_diameter" {
                drill_tip
            } else {
                0.
            };
            (
                Some(cutter_diameter),
                operation["depth_z_mm"].as_f64().map(|z| z - tip),
            )
        }
        Some("bore") => (
            operation["diameter_mm"].as_f64(),
            operation["floor_z_mm"].as_f64(),
        ),
        Some("thread_mill") => (
            operation["diameter_mm"].as_f64(),
            operation["bottom_z_mm"].as_f64(),
        ),
        _ => return Ok(Vec::new()),
    };
    let id = operation["id"].as_str().expect("built operation id");
    let keepouts: Vec<_> = fixtures::applicable(setup, id)
        .filter(|item| item["kind"] == "keepout")
        .collect();
    if keepouts.is_empty() && (operation["kind"] != "thread_mill" || deferred_pilots.is_empty()) {
        return Ok(Vec::new());
    }
    let radius = diameter.ok_or("hole diameter is missing")? / 2.;
    let floor = floor.ok_or("hole depth is missing")?;
    let tolerance = operation["tolerance_mm"].as_f64().unwrap_or(1e-5);
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    for (i, center) in operation["centers_mm"]
        .as_array()
        .ok_or("hole centers must be an array")?
        .iter()
        .enumerate()
    {
        let xy: [f64; 2] = serde_json::from_value(center.clone())
            .map_err(|err| format!("invalid hole center: {err}"))?;
        let feature = geometry["features"][i].as_str();
        let reason = if operation["kind"] == "thread_mill" {
            feature
                .and_then(|f| deferred_pilots.get(f))
                .map(|reason| format!("Pilot deferred. {reason}"))
        } else {
            None
        }
        .or_else(|| {
            keepouts.iter().find_map(|fixture| {
                let margin = verification_margin();
                let top = fixture["max"][2].as_f64().expect("resolved fixture top") + margin;
                if floor > top + tolerance {
                    return None;
                }
                let label = fixture["label"].as_str().expect("resolved fixture label");
                (xy_box_distance(fixture, xy, margin) <= radius + 2. * tolerance)
                    .then(|| format!("Hole footprint intersects keep-out {label}"))
            })
        });
        if let Some(reason) = reason {
            skipped.push(SkippedHole {
                feature: feature.map(str::to_owned),
                center: xy,
                reason,
            });
        } else {
            keep.push(center.clone());
        }
    }
    if !skipped.is_empty() {
        operation["centers_mm"] = json!(keep);
    }
    Ok(skipped)
}
