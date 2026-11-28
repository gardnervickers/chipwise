//! Tool-center compensation for selected open and closed bevel runs.

use camlib::{
    Point,
    trace::{TracePath, TraceSegment},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod allowance;
pub(crate) use allowance::{Allowance, allowance};

/// Distance out from the tip where the flank cuts the bottom of the bevel.
pub(crate) const TIP_CLEARANCE: f64 = 0.5;
const TIP_RESERVE_MM: f64 = 0.005;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ChamferPath {
    pub edge_id: String,
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub arc: Option<([f64; 2], f64)>,
}

pub(crate) fn edge_ids(geometry: &Value) -> String {
    geometry
        .get("selected_edge_ids")
        .unwrap_or(&geometry["edge_ids"])
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn tool_fits(
    geometry: &Value,
    tool: &Value,
    stock_top: f64,
    top_z: f64,
    depth: f64,
    width: f64,
    angle: f64,
) -> Result<(), String> {
    use crate::job::num;

    let diameter = num(tool, "diameter")?;
    let envelope = diameter.max(tool["shank_diameter"].as_f64().unwrap_or(diameter));
    let offset = num(tool, "tip_diameter")? / 2. + TIP_CLEARANCE + TIP_RESERVE_MM;
    let needed_diameter = 2. * (offset + width);
    let reach = (stock_top - top_z + depth).max(0.);
    if (num(tool, "angle")? / 2. - angle).abs() > 0.01 {
        return Err(format!("use a {}° included-angle chamfer mill", 2. * angle));
    }
    if diameter <= needed_diameter {
        return Err(format!(
            "the cone is too narrow for this bevel. Use a chamfer mill larger than Ø{needed_diameter:.2} mm with this tip size"
        ));
    }
    if let Some(hole) = geometry["hole_diameter"].as_f64()
        && hole / 2. - offset < 0.05
    {
        let max_tip = hole - 2. * (TIP_CLEARANCE + TIP_RESERVE_MM + 0.05);
        return if max_tip > 0. {
            Err(format!(
                "the tip does not fit the bore. Use a chamfer mill with a tip Ø{max_tip:.2} mm or smaller"
            ))
        } else {
            Err("the bore is too small for the planned chamfer path. Deburr it separately".into())
        };
    }
    if let Some(clearance) = geometry["opening_radial_clearance"].as_f64() {
        if width + TIP_RESERVE_MM >= clearance {
            return Err(format!(
                "the requested bevel reaches the counterbore wall. Reduce the chamfer width below {clearance:.2} mm"
            ));
        }
        let maximum_diameter = 2. * (clearance + offset - 0.01);
        if envelope > maximum_diameter {
            return Err(format!(
                "the shank does not fit the counterbore opening. Use Ø{maximum_diameter:.2} mm or smaller with this tip size"
            ));
        }
    }
    if let Some(maximum_diameter) = geometry["max_tool_diameter"].as_f64()
        && envelope > maximum_diameter
    {
        return Err(format!(
            "the shank cannot clear the shoulder. Use Ø{maximum_diameter:.2} mm or smaller"
        ));
    }
    if num(tool, "flute_length")? < depth + 0.005 {
        return Err(format!(
            "the cone cannot cut deep enough. Use at least {:.2} mm of flute length",
            depth + 0.005
        ));
    }
    if !crate::job_policy::reaches(tool, reach) {
        let stickout = crate::job_policy::required_stickout(tool, reach);
        return Err(format!(
            "the holder cannot clear the stock at the cut depth. Use at least {stickout:.2} mm of stickout or change the setup"
        ));
    }
    Ok(())
}

fn selected_paths(geometry: &Value) -> Result<Vec<ChamferPath>, String> {
    select(geometry, "chamfer_paths")
}

fn select(geometry: &Value, source: &str) -> Result<Vec<ChamferPath>, String> {
    let paths: Vec<ChamferPath> = serde_json::from_value(geometry[source].clone())
        .map_err(|error| format!("invalid chamfer edge geometry: {error}"))?;
    let selected = geometry["selected_edge_ids"].as_array();
    let paths = paths
        .into_iter()
        .filter(|path| {
            selected
                .is_none_or(|selected| selected.iter().any(|id| id.as_str() == Some(&path.edge_id)))
        })
        .collect::<Vec<_>>();
    if paths.is_empty() {
        let ids = edge_ids(geometry);
        return Err(format!(
            "Chamfer edge IDs {ids} are too close to a raised shoulder in this setup. Choose another setup or chamfer other edges."
        ));
    }
    Ok(paths)
}

impl ChamferPath {
    /// Geometry is oriented with the retained part on the left.
    pub(crate) fn reverse(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
        if let Some((_, sweep)) = &mut self.arc {
            *sweep = -*sweep;
        }
    }

    pub(crate) fn tangent_midpoint(&self) -> ([f64; 2], [f64; 2]) {
        self.point_tangent(0.5)
    }

    pub(crate) fn length(&self) -> f64 {
        if let Some((center, sweep)) = self.arc {
            (self.start[0] - center[0]).hypot(self.start[1] - center[1]) * sweep.abs()
        } else {
            (self.end[0] - self.start[0]).hypot(self.end[1] - self.start[1])
        }
    }

    pub(crate) fn portion(&self, from: f64, to: f64) -> Self {
        let mut section = self.clone();
        section.start = self.point_tangent(from).0;
        section.end = self.point_tangent(to).0;
        section.arc = self
            .arc
            .map(|(center, sweep)| (center, sweep * (to - from)));
        section
    }

    pub(crate) fn point_tangent(&self, fraction: f64) -> ([f64; 2], [f64; 2]) {
        if let Some((center, sweep)) = self.arc {
            let radial = [self.start[0] - center[0], self.start[1] - center[1]];
            let (sin, cos) = (sweep * fraction).sin_cos();
            let [x, y] = [
                cos * radial[0] - sin * radial[1],
                sin * radial[0] + cos * radial[1],
            ];
            let sign = sweep.signum() / x.hypot(y);
            ([center[0] + x, center[1] + y], [-sign * y, sign * x])
        } else {
            let dx = self.end[0] - self.start[0];
            let dy = self.end[1] - self.start[1];
            let len = dx.hypot(dy);
            (
                [self.start[0] + dx * fraction, self.start[1] + dy * fraction],
                [dx / len, dy / len],
            )
        }
    }

    fn offset(&self, distance: f64) -> Result<(Point, TraceSegment), String> {
        if let Some((center, sweep)) = self.arc {
            let [x, y] = [self.start[0] - center[0], self.start[1] - center[1]];
            let radius = x.hypot(y);
            let offset_radius = radius + distance * sweep.signum();
            if offset_radius < 0.05 {
                return Err(format!(
                    "tool tip does not fit selected edge {}",
                    self.edge_id
                ));
            }
            let scale = offset_radius / radius;
            Ok((
                [center[0] + x * scale, center[1] + y * scale],
                TraceSegment::Arc {
                    center_mm: center,
                    sweep_rad: sweep,
                },
            ))
        } else {
            let (_, [tx, ty]) = self.tangent_midpoint();
            let shift = |p: Point| [p[0] + ty * distance, p[1] - tx * distance];
            Ok((
                shift(self.start),
                TraceSegment::Line {
                    end_mm: shift(self.end),
                },
            ))
        }
    }
}

/// Lower the calculated chamfer to trace paths. The axial depth follows the
/// selected cutter's included angle, and its flat tip stays alongside the wall.
pub(crate) fn lower(
    built: &mut Value,
    geometry: &Value,
    tool: &Value,
) -> Result<Vec<String>, String> {
    if geometry.get("chamfer_paths").is_none() {
        return Ok(Vec::new());
    }
    let paths = if geometry.get("machining_paths").is_some() {
        select(geometry, "machining_paths")?
    } else {
        selected_paths(geometry)?
    };
    let number = |value: &Value, key: &str| {
        value[key]
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("chamfer requires a finite {key}"))
    };
    let top = number(built, "top_z_mm")?;
    let width = number(built, "width_mm")?;
    let half_angle = number(tool, "angle")?.to_radians() / 2.;
    let tip_radius = number(tool, "tip_diameter")? / 2.;
    let tip_clearance = number(built, "tip_clearance_mm")?;
    let radius = number(tool, "diameter")? / 2.;
    let shank_radius = tool["shank_diameter"].as_f64().map_or(radius, |d| d / 2.);
    let envelope_radius = radius.max(shank_radius);
    if geometry["max_tool_diameter"]
        .as_f64()
        .is_some_and(|max| 2. * envelope_radius > max)
    {
        return Err("selected chamfer mill is too wide for the recessed edge".into());
    }
    if !(0. ..std::f64::consts::FRAC_PI_2).contains(&half_angle)
        || width <= 0.
        || tip_radius < 0.
        || tip_clearance <= 0.
        || tip_radius + tip_clearance + width >= radius
    {
        return Err("selected cutter cannot form the requested chamfer width and angle".into());
    }
    if geometry["modeled"] == true && (width - number(geometry, "width")?).abs() > 0.001 {
        return Err("a modeled bevel requires the model's chamfer width".into());
    }
    let mut traces = Vec::new();
    let mut edge_ids = Vec::new();
    for mut path in paths {
        // The 0.005 mm reserve stays outside both CAD and authored chamfer surfaces.
        let distance = tip_radius + tip_clearance + TIP_RESERVE_MM;
        let (start, segment) = if built["reverse"] == true {
            path.reverse();
            path.offset(-distance)?
        } else {
            path.offset(distance)?
        };
        traces.push(TracePath {
            start_mm: start,
            segments: vec![segment],
        });
        edge_ids.push(path.edge_id);
    }
    let depth = (width + tip_clearance) / half_angle.tan();
    if depth > number(tool, "flute_length")? - 0.005 {
        return Err("selected chamfer cutter is too short for the requested bevel".into());
    }
    let (traces, restricted) = crate::operation_patterns::clip_fixture_paths_with_indices(
        traces,
        built,
        top - depth,
        envelope_radius,
    )
    .map_err(|reason| format!("Chamfer edge IDs {}: {reason}", edge_ids.join(", ")))?;
    let mut trace = json!({
        "kind":"trace", "paths":traces, "top_z_mm":top, "depth_z_mm":top - depth, "stepdown_mm":depth,
    });
    for key in [
        "id",
        "tool",
        "clearance_z_mm",
        "feed_mm_min",
        "plunge_mm_min",
        "tolerance_mm",
        "spindle_rpm",
        "work_offset",
        "tool_number",
        "length_register",
        "coolant",
        "retract_z_mm",
        "feed_z_mm",
        "limits",
    ] {
        if let Some(value) = built.get(key) {
            trace[key] = value.clone();
        }
    }
    *built = trace;
    let mut restricted: Vec<_> = restricted
        .into_iter()
        .map(|index| edge_ids[index].clone())
        .collect();
    restricted.sort_unstable();
    restricted.dedup();
    Ok(restricted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recessed_hole_chamfer_distinguishes_shank_fit_flutes_and_holder_clearance() {
        let geometry = json!({"hole_diameter":5., "opening_radial_clearance":2.});
        let mut tool = json!({
            "diameter":6., "angle":90., "tip_diameter":0.5, "flute_length":2., "stickout":23.,
        });
        let fit = |tool: &Value| tool_fits(&geometry, tool, 0., -11., 1., 0.5, 45.);
        let reason = fit(&tool).unwrap_err();
        assert!(reason.contains("shank does not fit the counterbore opening"));
        assert!(reason.contains("Ø5.49 mm or smaller"));
        tool["diameter"] = json!(4.);
        assert!(fit(&tool).is_ok());
        tool["stickout"] = json!(12.);
        let reason = fit(&tool).unwrap_err();
        assert!(reason.contains("holder cannot clear the stock"));
        assert!(reason.contains("13.00 mm of stickout"));
        tool["flute_length"] = json!(0.8);
        assert!(fit(&tool).unwrap_err().contains("flute length"));
    }
}
