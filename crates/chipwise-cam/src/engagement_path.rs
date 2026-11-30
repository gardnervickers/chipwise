//! Canonical stock and motion input for remaining-stock replay in fixed-axis roughing.
use crate::Planned;
use camlib::motion::{Curve, Event, MoveKind, SpindleDirection, Vec3};
use camlib::tool::{CutterShape, ToolAssembly};
use chipwise_engagement::descriptor::CutterDescriptors;
use chipwise_engagement::geometry::GeometryCatalog;
use chipwise_engagement::{Bounds, Move, Shape, Tool};
use serde_json::Value;
use std::collections::HashMap;

pub(crate) const MAX_CHORDS: usize = 600_000;

#[derive(Clone, Copy)]
pub struct Frame {
    origin: Vec3,
    rows: [Vec3; 3],
}

impl Frame {
    pub fn from_setup(setup: &Value) -> Result<Self, String> {
        Ok(Self {
            origin: serde_json::from_value(setup["origin_model"].clone())
                .map_err(|e| format!("setup origin: {e}"))?,
            rows: serde_json::from_value(setup["rotation"].clone())
                .map_err(|e| format!("setup rotation: {e}"))?,
        })
    }

    pub fn direction(self, direction: Vec3) -> Vec3 {
        self.rows
            .map(|row| (0..3).map(|i| row[i] * direction[i]).sum())
    }

    pub fn work(self, point: Vec3) -> Vec3 {
        self.direction(std::array::from_fn(|i| point[i] - self.origin[i]))
    }

    pub fn model(self, point: Vec3) -> Vec3 {
        std::array::from_fn(|i| {
            self.origin[i] + (0..3).map(|j| self.rows[j][i] * point[j]).sum::<f64>()
        })
    }
}

pub fn display_setup(planned: &Planned) -> Result<&Value, String> {
    planned.plan["setups"]
        .as_array()
        .and_then(|setups| setups.first())
        .ok_or_else(|| "plan has no display setup".into())
}

pub fn display_parts(curve: &Curve) -> usize {
    match curve {
        Curve::Line { .. } => 1,
        Curve::Arc {
            start,
            center,
            plane,
            sweep_rad,
            ..
        }
        | Curve::Helix {
            start,
            center,
            plane,
            sweep_rad,
            ..
        } => {
            let [u, v, _] = plane.axes();
            let radius = (start[u] - center[u]).hypot(start[v] - center[v]);
            let span = 2. * (1. - (0.05 / radius).min(1.)).acos();
            // Bound both visible chord error and the work for exceptionally large arcs.
            (sweep_rad.abs() / span.min(std::f64::consts::FRAC_PI_8))
                .ceil()
                .clamp(1., 4096.) as usize
        }
    }
}

/// The tessellation shared by playback, candidate previews, and stock replay.
/// All points are in the curve's own work frame.
pub fn display_chords(curve: &Curve, mut visit: impl FnMut(Vec3, Vec3)) -> Result<(), String> {
    let parts = display_parts(curve);
    let mut start = curve.start();
    if parts == 1 {
        visit(start, curve.end());
        return Ok(());
    }
    let prepared = curve.prepare(0.09)?;
    for i in 1..=parts {
        let end = prepared.position(i as f64 / parts as f64)?;
        visit(start, end);
        start = end;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Cutter {
    pub tool: Tool,
    pub flutes: usize,
    pub end_mill: bool,
}

pub fn cutter(
    spec: &serde_json::Value,
    descriptors: &CutterDescriptors,
    geometries: &mut GeometryCatalog,
) -> Result<Cutter, String> {
    let custom = spec
        .get("engagementGeometry")
        .filter(|v| !v.is_null())
        .or_else(|| spec.get("engagement_geometry").filter(|v| !v.is_null()));
    if let Some(custom) = custom {
        let mut description = custom
            .as_object()
            .ok_or("invalid custom cutter descriptor")?
            .clone();
        if let Some(diameter) = spec["diameter"].as_f64() {
            description
                .entry("radius")
                .or_insert_with(|| serde_json::json!(diameter / 2.));
        }
        if let Some(length) = spec["flute_length"].as_f64() {
            description
                .entry("fluteLength")
                .or_insert_with(|| serde_json::json!(length));
        }
        let tool = descriptors.resolve(&description.into(), geometries)?;
        if spec["diameter"]
            .as_f64()
            .is_some_and(|d| tool.radius != d / 2.)
            || spec["flute_length"]
                .as_f64()
                .is_some_and(|h| tool.flute_length != h)
        {
            return Err(
                "custom cutting envelope dimensions disagree with the catalog cutter".into(),
            );
        }
        return Ok(Cutter {
            tool,
            flutes: spec["flutes"].as_u64().unwrap_or(0) as usize,
            end_mill: spec["type"] == "end_mill" && tool.shape == Shape::Flat,
        });
    }
    let assembly: ToolAssembly = serde_json::from_value(crate::job::assembly(spec)?)
        .map_err(|e| format!("roughing cutter assembly: {e}"))?;
    let c = assembly.cutter;
    let radius = c.diameter_mm / 2.;
    // CAM's envelope for a synchronized tap or thread insert is only a collision proxy.
    let supported = matches!(
        spec["type"].as_str(),
        Some(
            "end_mill"
                | "face_mill"
                | "bull_mill"
                | "ball_mill"
                | "drill"
                | "spot_drill"
                | "chamfer_mill"
        )
    );
    let shape = if !supported {
        Shape::Unsupported
    } else {
        match c.shape {
            CutterShape::Ball => Shape::Ball,
            CutterShape::Flat => match spec["corner_radius"].as_f64() {
                Some(r) if r == radius => Shape::Ball,
                Some(r) if r > 0. => Shape::Bull { corner_radius: r },
                _ => Shape::Flat,
            },
            CutterShape::Bull { corner_radius_mm } => Shape::Bull {
                corner_radius: corner_radius_mm,
            },
            CutterShape::Drill { point_angle_rad } => Shape::Cone {
                slope: 1. / (point_angle_rad * 0.5).tan(),
                tip_radius: 0.,
            },
            CutterShape::Chamfer {
                included_angle_rad,
                tip_diameter_mm,
            } => Shape::Cone {
                slope: 1. / (included_angle_rad * 0.5).tan(),
                tip_radius: tip_diameter_mm * 0.5,
            },
            // These cutters require a different cutting surface. A probe has
            // no cutting edge; an insert body or undercut cannot be modeled
            // as a solid, tip-to-flute swept disk.
            CutterShape::Beam
            | CutterShape::Probe
            | CutterShape::Lollipop
            | CutterShape::Dovetail { .. }
            | CutterShape::Indexable { .. } => Shape::Unsupported,
        }
    };
    Ok(Cutter {
        tool: Tool {
            shape,
            radius,
            flute_length: c.cutting_length_mm,
        },
        flutes: usize::from(c.flutes),
        end_mill: spec["type"] == "end_mill" && shape == Shape::Flat,
    })
}

#[derive(Clone, Copy)]
pub struct Chord {
    pub index: usize,
    pub native_id: u64,
    pub kind: MoveKind,
    pub feed: f64,
    pub rpm: f64,
    pub spindle_direction: SpindleDirection,
    pub native_fraction_start: f64,
    pub native_fraction_end: f64,
    pub start: f64,
    pub duration: f64,
}

pub struct Path {
    pub stock: Bounds,
    pub geometries: GeometryCatalog,
    pub moves: Vec<Move>,
    pub selected: Vec<Chord>,
    pub seconds: f64,
    pub length: f64,
    pub cutter: Cutter,
    pub tool_id: String,
}

pub fn path(planned: &Planned, op_id: &str) -> Result<Path, String> {
    path_from_programs(planned, op_id, &planned.programs)
}

pub(crate) fn path_from_programs(
    planned: &Planned,
    op_id: &str,
    programs: &[crate::SetupProgram],
) -> Result<Path, String> {
    let display_setup = display_setup(planned)?;
    let display = Frame::from_setup(display_setup)?;
    let blank: crate::Bounds = serde_json::from_value(display_setup["stock"].clone())
        .map_err(|e| format!("roughing stock bounds: {e}"))?;
    let stock = Bounds {
        min: blank.min,
        max: blank.max,
    };
    let library = crate::effective_tool_library(&planned.job)?;
    let specs = library["tools"]
        .as_array()
        .ok_or("tool library has no tools")?;
    let descriptors = CutterDescriptors::default();
    let mut geometries = GeometryCatalog::default();
    let mut used: HashMap<&str, Cutter> = HashMap::new();
    let rapid_rate = crate::cutting::machine(&planned.job.machine)?["rapid_mm_min"]
        .as_f64()
        .filter(|r| *r > 0.)
        .ok_or("machine rapid rate unavailable")?;
    let mut moves = Vec::new();
    let mut selected = Vec::new();
    let mut duration = 0.;
    let mut length = 0.;
    let mut selected_tool = None;
    let mut selected_id: Option<&str> = None;
    for setup in programs {
        let target = setup.operations.iter().find(|r| r.id == op_id);
        let raw_frame = planned.plan["setups"]
            .as_array()
            .and_then(|s| s.iter().find(|f| f["id"] == setup.setup))
            .ok_or("missing work frame")?;
        let work = Frame::from_setup(raw_frame)?;
        let origin = display.work(work.model([0.; 3]));
        let tip_axis = display.work(work.model([0., 0., 1.]));
        let dot = tip_axis[2] - origin[2];
        if (dot.abs() - 1.).abs() > 1e-8 {
            return Err(format!(
                "Setup {} has a cross-axis stock history; comparison needs parallel setup axes",
                setup.setup
            ));
        }
        let dir = if dot > 0. { 1 } else { -1 };
        let mut rpm = 0.;
        let mut spindle_direction = SpindleDirection::Cw;
        let mut motion_no = 0;
        for event in &setup.program.events {
            let m = match event {
                Event::Spindle {
                    rpm: next,
                    direction,
                } => {
                    spindle_direction = *direction;
                    rpm = *next;
                    continue;
                }
                Event::SpindleOrient { .. }
                | Event::SurfaceSpeed { .. }
                | Event::ToolChange { .. } => {
                    rpm = 0.;
                    continue;
                }
                Event::Motion { motion } => motion,
                _ => continue,
            };
            let active = target.is_some_and(|r| (r.start..r.end).contains(&motion_no));
            motion_no += 1;
            let cutter = if let Some(&cached) = used.get(m.tool.as_str()) {
                cached
            } else {
                let spec = specs
                    .iter()
                    .find(|s| s["id"] == m.tool)
                    .ok_or_else(|| format!("Missing cutter {}", m.tool))?;
                let tool = cutter(spec, &descriptors, &mut geometries)
                    .map_err(|why| format!("Cutter {}: {why}", m.tool))?;
                used.insert(&m.tool, tool);
                tool
            };
            if !m.kind.is_rapid() && cutter.tool.shape == Shape::Unsupported {
                return Err(format!(
                    "Cannot establish remaining stock after {} with cutter {}",
                    m.operation, m.tool
                ));
            }
            let feed = m.feed_mm_min.unwrap_or(rapid_rate);
            if active {
                if matches!(m.kind, MoveKind::Tap | MoveKind::Thread | MoveKind::Shift) {
                    return Err("Oriented or spindle-synchronized moves cannot be scored as rotary roughing".into());
                }
                if !cutter.end_mill || !(1..=32).contains(&cutter.flutes) {
                    return Err(
                        "Roughing comparison requires a flat end mill with 1–32 flutes".into(),
                    );
                }
                if !m.kind.is_rapid() && (rpm <= 0. || m.feed_mm_min.is_none()) {
                    return Err(format!(
                        "Motion {} lacks running spindle or cutting feed",
                        m.id
                    ));
                }
                if selected_id.is_some_and(|id| id != m.tool)
                    || selected_tool
                        .is_some_and(|t: Cutter| t.flutes != cutter.flutes || t.tool != cutter.tool)
                {
                    return Err("Tool changes inside roughing comparison are unsupported".into());
                }
                selected_tool = Some(cutter);
                selected_id = Some(&m.tool);
            }
            let parts = display_parts(&m.curve);
            if moves.len().saturating_add(parts) > MAX_CHORDS {
                return Err("Roughing stock history exceeds chord budget".into());
            }
            let native_length = m
                .curve
                .prepare(setup.program.machine.tolerance_mm)?
                .length_mm();
            let dt = native_length / parts as f64 / feed * 60.;
            let mut chord_no = 0;
            display_chords(&m.curve, |a, b| {
                let index = moves.len();
                moves.push(Move {
                    from: display.work(work.model(a)),
                    to: display.work(work.model(b)),
                    tool: Some(cutter.tool),
                    dir,
                    rapid: m.kind.is_rapid(),
                });
                if active {
                    selected.push(Chord {
                        index,
                        native_id: m.id,
                        kind: m.kind,
                        feed,
                        rpm,
                        spindle_direction,
                        native_fraction_start: chord_no as f64 / parts as f64,
                        native_fraction_end: (chord_no + 1) as f64 / parts as f64,
                        start: duration,
                        duration: dt,
                    });
                    duration += dt;
                    chord_no += 1;
                }
            })?;
            if active {
                length += native_length;
            }
            if target.is_some_and(|r| motion_no == r.end) {
                break;
            }
        }
        if target.is_some() {
            break;
        }
    }
    Ok(Path {
        stock,
        geometries,
        moves,
        selected,
        seconds: duration,
        length,
        tool_id: selected_id.ok_or("No executable roughing tool")?.into(),
        cutter: selected_tool.ok_or("No executable roughing motions")?,
    })
}
