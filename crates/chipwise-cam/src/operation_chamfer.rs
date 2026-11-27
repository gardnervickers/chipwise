//! Tool-center compensation for selected open and closed bevel runs.

use camlib::{
    Point,
    trace::{TracePath, TraceSegment},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod allowance;
pub(crate) use allowance::{Allowance, allowance};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ChamferPath {
    pub edge_id: String,
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub arc: Option<([f64; 2], f64)>,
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
        return Err("no reachable chamfer path matched the selected edge IDs".into());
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
pub(crate) fn lower(built: &mut Value, geometry: &Value, tool: &Value) -> Result<bool, String> {
    if geometry.get("chamfer_paths").is_none() {
        return Ok(false);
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
    let shank_radius = number(tool, "diameter")? / 2.;
    if geometry["max_tool_diameter"]
        .as_f64()
        .is_some_and(|max| 2. * shank_radius > max)
    {
        return Err("selected chamfer mill is too wide for the recessed edge".into());
    }
    if !(0. ..std::f64::consts::FRAC_PI_2).contains(&half_angle)
        || width <= 0.
        || tip_radius < 0.
        || tip_clearance <= 0.
        || tip_radius + tip_clearance + width >= shank_radius
    {
        return Err("selected cutter cannot form the requested chamfer width and angle".into());
    }
    if geometry["modeled"] == true && (width - number(geometry, "width")?).abs() > 0.001 {
        return Err("a modeled bevel requires the model's chamfer width".into());
    }
    let mut traces = Vec::new();
    for mut path in paths {
        // The 0.005 mm reserve stays outside both CAD and authored chamfer surfaces.
        let distance = tip_radius + tip_clearance + 0.005;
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
    }
    let depth = (width + tip_clearance) / half_angle.tan();
    if depth > number(tool, "flute_length")? - 0.005 {
        return Err("selected chamfer cutter is too short for the requested bevel".into());
    }
    let (traces, restricted) =
        crate::operation_patterns::clip_fixture_paths(traces, built, top - depth, shank_radius)?;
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
    Ok(restricted)
}
