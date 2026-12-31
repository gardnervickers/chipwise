//! Validation and selection from the effective tool library.

use crate::engine::{
    PlanOperation,
    spec::{heights::Heights, params, settings as setting},
};
use crate::spec::OpKind;
use chipwise_ops_surface::rest::ReferenceTool;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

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
pub(crate) fn num(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing number {key}"))
}

/// Largest cutter an automatic trace takes when its target gives no groove
/// width: an engraving-size end mill.
const TRACE_DEFAULT_MAX_DIAMETER_MM: f64 = 3.0;

fn id(t: &Value) -> &str {
    t["id"].as_str().unwrap_or("")
}

pub(crate) const G84_MIGRATION: &str =
    "LinuxCNC G84 uses a floating holder. Change the cycle to G33.1 for rigid tapping.";

pub(crate) fn validate_tap_mode(operation: PlanOperation<'_>) -> Result<(), String> {
    let overrides = operation.overrides();
    let mode = params::TAP_MODE
        .get(overrides)
        .filter(|value| !value.is_null());
    let client = params::TAP_MODE
        .get_client(overrides)
        .filter(|value| !value.is_null());
    if [params::CYCLE.get(overrides), mode, client]
        .into_iter()
        .flatten()
        .any(|value| {
            value
                .as_str()
                .is_some_and(|name| name.trim().eq_ignore_ascii_case("G84"))
        })
    {
        return Err(G84_MIGRATION.into());
    }
    if let (Some(mode), Some(client)) = (mode, client)
        && mode != client
    {
        return Err("Conflicting values for tap_mode.".into());
    }
    match mode.or(client).map(Value::as_str) {
        None | Some(Some("rigid")) => Ok(()),
        Some(Some("floating" | "floating_holder")) => {
            Err("Tapping in a floating holder is not supported. Choose rigid tapping or thread milling.".into())
        }
        Some(Some("manual")) => {
            Err("Manual tapping is not supported. Choose rigid tapping or thread milling.".into())
        }
        _ => Err("Unsupported Tap mode. Choose rigid tapping or add a Thread mill operation.".into()),
    }
}

fn stock_levels(setup: &Value) -> Result<[f64; 2], &'static str> {
    let stock_top = setup["stock"]["max"][2]
        .as_f64()
        .ok_or("missing setup stock top")?;
    let stock_bottom = setup["stock"]["min"][2]
        .as_f64()
        .ok_or("missing setup stock bottom")?;
    Ok([stock_bottom, stock_top])
}

/// The tool library: which tool cuts what.
pub struct Library<'a> {
    tools: Vec<&'a Value>,
    drill_tolerance: f64,
    bore_tolerance: f64,
    breakthrough: f64,
    /// Every tool the automatic choice found fitting since `take_fits`, best first.
    fits: std::cell::RefCell<Vec<String>>,
    /// Whether `preferred` is running for a toolpath's own choice; other
    /// questions about the library (the bulk rougher's size) list nothing.
    choosing: std::cell::Cell<bool>,
    /// The widest shank the machine's spindle holds, in mm. An automatic
    /// choice never takes a wider one, and a picked one is refused.
    max_shank: Option<f64>,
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
            if tool.get("recipe").is_some() {
                cutting::CutRecipe::for_tool(tool).map_err(|e| format!("{name}. {e}"))?;
            }
            let kind = tool["type"].as_str().unwrap_or("");
            let extra: &[&str] = match kind {
                "end_mill" | "ball_mill" | "face_mill" => &["flute_length"],
                "bull_mill" => &["flute_length", "corner_radius"],
                "barrel_mill" => &["flute_length", "barrel"],
                "drill" | "spot_drill" => &["flute_length", "point_angle"],
                "tap" => &["flute_length", "pitch_mm"],
                "reamer" | "boring_bar" | "counterbore" => &["flute_length"],
                // The tooth envelope sits on a narrower neck.
                "slot_mill" => &[
                    "flute_length",
                    "neck_diameter",
                    "neck_length",
                    "shank_diameter",
                ],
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
            if kind == "slot_mill" {
                if num(tool, "neck_diameter")? >= num(tool, "diameter")?
                    || num(tool, "neck_diameter")? > shank
                    || num(tool, "flute_length")? + num(tool, "neck_length")?
                        > num(tool, "stickout")?
                {
                    return Err(format!(
                        "tool {name}: the reduced neck must fit the shank and be fully exposed below the holder"
                    ));
                }
                if ["taper_angle", "tip_angle", "corner_radius"]
                    .iter()
                    .any(|key| tool[*key].as_f64().is_some_and(|v| v != 0.))
                {
                    return Err(format!(
                        "tool {name}: Groove requires a square, untapered slot mill"
                    ));
                }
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
            tools,
            drill_tolerance: data
                .get("drill_tolerance_mm")
                .and_then(Value::as_f64)
                .unwrap_or(0.05),
            bore_tolerance: crate::model::DEFAULT_FINISH_TOLERANCE_MM,
            breakthrough: data["breakthrough_mm"].as_f64().unwrap_or(1.),
            fits: Default::default(),
            choosing: Default::default(),
            max_shank: None,
        })
    }

    /// The library on a machine whose spindle holds shanks up to `limit` mm.
    pub(crate) fn with_max_shank(mut self, limit: Option<f64>) -> Self {
        self.max_shank = limit;
        self
    }

    pub(crate) fn with_bore_tolerance(mut self, finish_tolerance: f64) -> Self {
        self.bore_tolerance = finish_tolerance;
        self
    }

    pub(crate) fn finish_reference(
        &self,
        kind: OpKind,
        tool_id: &str,
        allowance_mm: f64,
    ) -> Option<ReferenceTool> {
        if !matches!(
            kind,
            OpKind::ParallelFinish
                | OpKind::GuidedFinish
                | OpKind::SteepShallowFinish
                | OpKind::ScallopFinish
                | OpKind::WaterlineFinish
                | OpKind::Rest
        ) {
            return None;
        }
        let tool = self.tools.iter().copied().find(|t| id(t) == tool_id)?;
        Some(ReferenceTool {
            diameter_mm: diameter(tool),
            corner_radius_mm: mill_corner_radius(tool)?,
            allowance_mm,
        })
    }

    /// Whether the machine's spindle can hold the tool's shank.
    fn holdable(&self, tool: &Value) -> bool {
        self.max_shank
            .is_none_or(|limit| shank(tool) <= limit + 1e-9)
    }
}

pub(crate) fn mill_corner_radius(tool: &Value) -> Option<f64> {
    match tool["type"].as_str()? {
        "ball_mill" => Some(diameter(tool) / 2.0),
        "bull_mill" => tool["corner_radius"].as_f64(),
        "end_mill" => Some(0.0),
        _ => None,
    }
}

/// A surface specifies contact. Its implicit search floor must
/// also admit the tip below an oblique contact. Authored bottoms and vise
/// stops apply independently to the tip after this geometric default.
fn contact_search_floor(target: &Value, tool: &Value, kind: CutKind) -> Option<f64> {
    // Both a tool-centre level and a raster are positioned by the tip.
    // A selected face specifies contact, independent of traversal.
    if !matches!(kind, CutKind::Parallel | CutKind::Waterline) {
        return target["selected_floor_z"].as_f64();
    }
    crate::operation_targets::surface::tip_floor(target, mill_corner_radius(tool).unwrap_or(0.0))
}

/// A tool's shank diameter: its cutting diameter when none is given.
fn shank(tool: &Value) -> f64 {
    tool["shank_diameter"]
        .as_f64()
        .unwrap_or_else(|| diameter(tool))
}

use crate::{
    JobPreferences, Operation, cutting,
    cutting::CutKind,
    fixtures, job_policy, operation_metadata,
    operation_settings::{self, PlanarPattern, Settings},
    settings,
    spec::{CutModel, CuttingSpec},
};
use chipwise_feeds::{CoolantMode, MachineProfile, surface_finish::FinishSurface};
use chipwise_ops_prismatic::holes::BoreOrbits;
use chipwise_post::PostCoolant;
use serde_json::json;

impl Operation {
    /// The picker follows the authored process. An automatic hole group
    /// keeps both choices even when its last plan displayed a drill cycle.
    pub fn selectable_tool_types(&self) -> &'static [&'static str] {
        let process = crate::operation_targets::requested_hole_process(
            self.kind,
            self.method.as_deref(),
            self.overrides.get("hole_method"),
        );
        // A contradictory process is refused independently during selection.
        CuttingSpec::for_operation(self.kind).selectable_types(process.unwrap_or(None))
    }
}

impl<'a> Library<'a> {
    fn bore_exit(&self, wanted: &Value) -> Result<cutting::BoreExit, String> {
        let heights = Heights::from_overrides(wanted)?.unwrap_or_default();
        Ok(cutting::BoreExit::new(
            heights.drill_tip_through_bottom,
            heights.break_through_depth,
            wanted[setting::BREAKTHROUGH.native]
                .as_f64()
                .unwrap_or(self.breakthrough),
        ))
    }

    fn preferred(&self, kinds: &[&str], fits: impl Fn(&Value) -> bool) -> Option<&'a Value> {
        let order = |a: &&Value, b: &&Value| {
            diameter(a)
                .total_cmp(&diameter(b))
                .then_with(|| b["number"].as_u64().cmp(&a["number"].as_u64()))
        };
        // A toolpath's automatic tool depends only on its own cut, never on
        // the tools of other toolpaths: changing one never swaps another's.
        let chosen = kinds.iter().find_map(|kind| {
            self.tools
                .iter()
                .copied()
                .filter(|tool| tool["type"] == *kind && self.holdable(tool) && fits(tool))
                .max_by(order)
        });
        // The rule that chose also names the others it would take: the
        // short list a person picks a different tool from.
        if chosen.is_some() && self.choosing.get() {
            let mut listed = self.fits.borrow_mut();
            for kind in kinds {
                let mut same: Vec<_> = self
                    .tools
                    .iter()
                    .copied()
                    .filter(|tool| tool["type"] == *kind && self.holdable(tool) && fits(tool))
                    .collect();
                same.sort_by(|a, b| order(b, a));
                for tool in same {
                    if !listed.iter().any(|other| other == id(tool)) {
                        listed.push(id(tool).to_string());
                    }
                }
            }
        }
        chosen
    }

    /// The widest chamfer any conical cutter in the library spans: half its
    /// diameter less its tip.
    fn chamfer_reach(&self) -> f64 {
        self.tools
            .iter()
            .filter(|tool| cutting::chamfer_slope(tool).is_ok())
            .map(|tool| (diameter(tool) - tool["tip_diameter"].as_f64().unwrap_or(0.)) / 2.)
            .fold(0., f64::max)
    }

    /// The tools the automatic choices since the last call found fitting.
    pub(crate) fn take_fits(&self) -> Vec<String> {
        std::mem::take(&mut self.fits.borrow_mut())
    }

    pub(crate) fn bulk_rougher_diameter(&self, operation: &Operation) -> Option<f64> {
        if let Some(tool) = operation.overrides.get(setting::TOOL.native) {
            return self
                .tools
                .iter()
                .find(|candidate| candidate["id"] == *tool && candidate["type"] == "end_mill")
                .map(|tool| diameter(tool));
        }
        self.preferred(&["end_mill"], |_| true).map(diameter)
    }

    fn floor_finisher(&self, target: &Value, shapes: &[&str]) -> Option<&'a Value> {
        let limit = flat_tool_limit(target).unwrap_or(f64::INFINITY);
        let fits = |tool: &Value| {
            target["max_tool_diameter"]
                .as_f64()
                .is_none_or(|maximum| diameter(tool) <= maximum)
        };
        self.preferred(shapes, |tool| fits(tool) && diameter(tool) <= limit)
            .or_else(|| {
                self.tools
                    .iter()
                    .copied()
                    .filter(|tool| {
                        shapes.iter().any(|shape| tool["type"] == *shape)
                            && self.holdable(tool)
                            && fits(tool)
                    })
                    .min_by(|a, b| diameter(a).total_cmp(&diameter(b)))
            })
    }

    pub(crate) fn floor_finisher_diameter(
        &self,
        operation: &Operation,
        target: &Value,
    ) -> Option<f64> {
        if let Some(tool) = operation.overrides.get(setting::TOOL.native) {
            return self
                .tools
                .iter()
                .find(|candidate| candidate["id"] == *tool)
                .map(|tool| diameter(tool));
        }
        let shapes = CuttingSpec::for_operation(operation.kind).tool_preferences;
        self.floor_finisher(target, shapes).map(diameter)
    }

    fn select(
        &self,
        operation: &Operation,
        target: &Value,
        wanted: &Value,
        setup: &Value,
        material: &str,
        machine: &MachineProfile,
        coolant: CoolantMode,
        roughing_allowance: f64,
        roughing_engagement: f64,
    ) -> Result<(&'a Value, CutKind, CutModel), CutDecline> {
        let [stock_bottom, stock_top] = stock_levels(setup)?;
        let kind = operation.kind;
        let CuttingSpec {
            model,
            tool_preferences: shapes,
        } = CuttingSpec::for_operation(kind);
        if model == CutModel::ThreadMill && target["external"] == true {
            let major = target["major"].as_f64().ok_or("Missing boss diameter.")?;
            if target["minor"]
                .as_f64()
                .is_none_or(|d| !(d > 0. && d < major))
            {
                return Err(CutDecline::CuttingData(format!(
                    "Set an external root diameter greater than zero and smaller than the Ø{major} mm boss."
                )));
            }
            if target["pitch"].as_f64().is_none_or(|p| p <= 0.) {
                return Err(CutDecline::CuttingData(
                    "Set a positive pitch for the single-start external thread.".into(),
                ));
            }
        }
        let thread_pilot = target["thread"]["optional_thread"] != true
            && target["thread"]["start_diameter"]
                .as_f64()
                .is_some_and(|pilot| (pilot - diameter(target)).abs() < 1e-6);
        let drill = |tool: &Value| {
            if target["point_bottom_z"].is_number() {
                return true;
            }
            let gap = diameter(target) - diameter(tool);
            if model == CutModel::Drilling
                && let Some(pilot) = wanted[setting::PILOT_DIAMETER.native].as_f64()
            {
                return gap >= -1e-9 && (pilot - diameter(tool)).abs() <= 1e-6;
            }
            (-1e-9..=self.drill_tolerance).contains(&gap)
                || thread_pilot && gap.abs() <= self.drill_tolerance.min(0.035)
        };
        let bore_diameter = diameter(target) - 2.0 * bore_wall_stock(wanted);
        let bore = |tool: &Value| bore_diameter - diameter(tool) > self.bore_tolerance.max(0.05);
        let flat_floor = target["bottom"] == "flat";
        // A pilot may precede the counterbore. Measure from the part mouth
        // and include any through-stock travel, separately for each hole.
        // The planner still checks actual incoming stock at each hole.
        let bore_depth = if matches!(model, CutModel::Holes | CutModel::Bore) {
            let bore_exit = self.bore_exit(wanted)?;
            let depth = |target: &Value| {
                target["top_z"]
                    .as_f64()
                    .or_else(|| target["bore_top_z"].as_f64())
                    .zip(
                        wanted[setting::FLOOR_Z.native]
                            .as_f64()
                            .or_else(|| target["bottom_z"].as_f64())
                            .or_else(|| target["floor_z"].as_f64()),
                    )
                    .map_or(0., |(top, bottom)| {
                        let through = (target["bottom"] == "through" || target["through"] == true)
                            && target["bottom_z"]
                                .as_f64()
                                .is_none_or(|exit| bottom <= exit);
                        let extra = if through {
                            bore_exit.travel(bottom, target["exit_clear_mm"].as_f64(), stock_bottom)
                        } else {
                            0.
                        };
                        (top - bottom + extra).max(0.)
                    })
            };
            target["regions"].as_array().map_or_else(
                || depth(target),
                |regions| {
                    regions
                        .iter()
                        .filter(|r| !r["refusal"].is_string())
                        .map(depth)
                        .fold(0., f64::max)
                },
            )
        } else {
            0.
        };
        let mill_reaches_bore = |tool: &Value| {
            tool["flute_length"].as_f64().is_some_and(|length| {
                length > bore_depth + 0.001
                    && tool["stickout"].as_f64().is_some_and(|stickout| {
                        stickout + 1e-7 >= bore_depth + (length - bore_depth).max(1.)
                    })
            })
        };
        let flat_bore = |tool: &Value| bore(tool) && mill_reaches_bore(tool);
        let bore_mill = |fallback: &dyn Fn(&Value) -> bool| {
            self.preferred(shapes, |tool| {
                // A cutter above 80% of bore diameter has an orbit diameter
                // at or below 25% of its own diameter. Prefer room to orbit
                // when a smaller cutter still reaches the bottom.
                tool["type"] == "end_mill"
                    && bore(tool)
                    && bore_diameter > 1.25 * diameter(tool) + 1e-9
                    && mill_reaches_bore(tool)
            })
            // Even with a tight orbit, prefer full axial reach to a wider
            // short cutter. If none reaches, keep the strategy's detailed
            // refusal and the user's explicit tool choice.
            .or_else(|| {
                self.preferred(shapes, |tool| {
                    tool["type"] == "end_mill" && mill_reaches_bore(tool) && fallback(tool)
                })
            })
            .or_else(|| self.preferred(shapes, |tool| tool["type"] == "end_mill" && fallback(tool)))
        };
        let slot = |tool: &Value| {
            let leave = wanted[setting::LEAVE_WALLS.native].as_f64().unwrap_or(0.0);
            target["width"]
                .as_f64()
                .is_none_or(|width| diameter(tool) <= width - 2.0 * leave + 1e-7)
        };
        let tap_diameter = |tool: &Value| {
            target["major"]
                .as_f64()
                .is_some_and(|major| (major - diameter(tool)).abs() < 1e-6)
        };
        let tap = |tool: &Value| {
            tap_diameter(tool)
                && (target["pitch"].is_null()
                    || tool["pitch_mm"]
                        .as_f64()
                        .zip(target["pitch"].as_f64())
                        .is_some_and(|(tool, thread)| (tool - thread).abs() <= 1e-6))
        };
        let thread = |tool: &Value| thread_mill_fit(tool, target).is_ok();
        let finish = |tool: &Value| {
            target["max_tool_diameter"]
                .as_f64()
                .is_none_or(|limit| diameter(tool) <= limit)
        };
        let face_mill = |tool: &Value| {
            let limits = &tool["material_overrides"];
            limits.get(material).is_some()
                && limits[material]["surface_speed_m_min"]["maximum"]
                    .as_f64()
                    .is_none_or(|max| {
                        let effect = chipwise_feeds::coolant_effect(
                            material,
                            tool["tool_material"].as_str().unwrap_or("carbide"),
                            coolant,
                        );
                        machine.min_rpm * diameter(tool) * std::f64::consts::PI / 1000.
                            <= max * effect.speed_scale
                    })
        };
        let finish_kind = |default| match wanted[setting::FINISH_STRATEGY.native]
            .as_str()
            .and_then(CutKind::from_wire)
        {
            Some(kind @ (CutKind::Parallel | CutKind::Waterline | CutKind::Scallop)) => kind,
            _ => default,
        };
        let hole_method = crate::operation_targets::requested_hole_process(
            kind,
            operation.method.as_deref(),
            wanted.get("hole_method"),
        )?;
        let drill_only = hole_method == Some(crate::spec::targets::DRILL_METHOD);
        let bore_only = hole_method == Some("bore");
        let types = CuttingSpec::for_operation(kind).selectable_types(hole_method);
        // The same stock band as the spot/drill/ream recipe. A pilot
        // belongs on the pick list, never in the automatic choice for a
        // finished hole. Respect a recipe's pinned diameter and thread fits.
        let offer_pilots = (model == CutModel::Drilling || model == CutModel::Holes && drill_only)
            && !bore_only
            && !thread_pilot
            && wanted.get(setting::PILOT_DIAMETER.native).is_none()
            && self.tools.iter().any(|tool| {
                tool["type"] == "reamer"
                    && self.holdable(tool)
                    && (diameter(target) - diameter(tool)).abs() <= 0.005
            });
        let pilot = |tool: &Value| {
            let hole = diameter(target);
            (hole - 2.0 * crate::authoring::MAX_REAM_STOCK_MM..=hole - 0.05)
                .contains(&diameter(tool))
        };
        let tool_kind = |tool: &Value| {
            let shape = tool["type"].as_str().unwrap_or("");
            if !types.contains(&shape) {
                return None;
            }
            match model {
                CutModel::Fixed(kind) | CutModel::Smallest(kind) => Some(kind),
                CutModel::Facing => Some(CutKind::Facing),
                CutModel::Roughing => Some(CutKind::Roughing),
                CutModel::Slot => Some(CutKind::Slot),
                CutModel::FlatFinish if finish(tool) => Some(CutKind::Flat),
                CutModel::OutsideProfile if crate::engine::contour::has_walls(target) => {
                    Some(CutKind::Contour)
                }
                CutModel::OutsideProfile if finish(tool) => Some(CutKind::Contour),
                CutModel::Surface(default) => Some(finish_kind(default)),
                CutModel::RestFinish => Some(finish_kind(CutKind::Parallel)),
                CutModel::Holes | CutModel::Drilling
                    if shape == "drill" && (drill(tool) || offer_pilots && pilot(tool)) =>
                {
                    Some(CutKind::Drilling)
                }
                CutModel::Reaming if drill(tool) => Some(CutKind::Reaming),
                CutModel::Spot if seat_fit(tool, target).is_ok() => Some(CutKind::Drilling),
                CutModel::Holes | CutModel::Bore if shape == "end_mill" && bore(tool) => {
                    Some(CutKind::Bore)
                }
                CutModel::Chamfer if cutting::chamfer_slope(tool).is_ok() => Some(CutKind::Chamfer),
                CutModel::Trace
                    if shape == "chamfer_mill" && cutting::chamfer_slope(tool).is_ok() =>
                {
                    Some(CutKind::Chamfer)
                }
                CutModel::Trace => Some(CutKind::Contour),
                CutModel::Tapping if tap_diameter(tool) => Some(CutKind::Tapping),
                CutModel::ThreadMill if thread(tool) => Some(CutKind::ThreadMill),
                _ => None,
            }
        };
        let bore_diameter = crate::operation_targets::roughing::min_bore_diameter(target);
        // The tool must also have room to helix into the bore.
        let fits_bore = |tool: &Value| {
            bore_diameter.is_none_or(|bore| {
                diameter(tool)
                    <= crate::spec::adaptive::largest_tool_for_bore(bore, roughing_allowance)
            })
        };
        // For an explicitly assigned tool expose compatible alternatives in
        // library order. No ranking or selection pass runs for a pinned tool.
        let auto = if wanted.get(setting::TOOL.native).is_some() {
            self.fits.borrow_mut().extend(
                self.tools
                    .iter()
                    .copied()
                    .filter(|tool| self.holdable(tool) && tool_kind(tool).is_some())
                    .map(|tool| id(tool).to_owned()),
            );
            None
        } else {
            self.choosing.set(true);
            let auto = (|| -> Result<Option<&'a Value>, String> {
                Ok(match model {
                    CutModel::Facing => self.preferred(shapes, |tool| {
                        tool["type"] != "face_mill" || face_mill(tool)
                    }),
                    CutModel::Roughing if target["generated_rest"] == true => {
                        ["preferred_rest_tool_diameter", "max_tool_diameter"]
                            .into_iter()
                            .filter_map(|key| target[key].as_f64())
                            .find_map(|limit| {
                                self.preferred(shapes, |tool| {
                                    let diameter = diameter(tool);
                                    if diameter > limit + 1e-8 {
                                        return false;
                                    }
                                    let Some(floor) = target["floor_z"].as_f64() else {
                                        return false;
                                    };
                                    let reach = stock_top - floor;
                                    let wider_shank = tool["shank_diameter"]
                                        .as_f64()
                                        .is_some_and(|shank| shank > diameter + 1e-8);
                                    let flute_reaches = tool["flute_length"]
                                        .as_f64()
                                        .is_some_and(|flute| flute >= reach);
                                    (!wider_shank || flute_reaches)
                                        && tool["stickout"].as_f64().is_some_and(|stickout| {
                                            crate::job_policy::minimum_stickout(tool, reach)
                                                <= stickout
                                        })
                                })
                            })
                    }
                    CutModel::Roughing => {
                        let footprint: Option<chipwise_geom::Region2> = target
                            .get("roughing_region")
                            .map(|region| serde_json::from_value(region.clone()))
                            .transpose()
                            .map_err(|error| format!("Invalid roughing footprint: {error}"))?;
                        footprint
                            .and_then(|region| {
                                let fitting = |extra_radius: f64| {
                                    self.preferred(shapes, |tool| {
                                        let clearance = diameter(tool) * (0.5 + extra_radius)
                                            + roughing_allowance
                                            + 0.05;
                                        fits_bore(tool)
                                        && crate::operation_targets::roughing::room_in_every_patch(
                                            &region, clearance,
                                        )
                                    })
                                };
                                // A fitting pocket tool also needs a corridor for
                                // one engagement step between its centre passes.
                                if bore_diameter.is_none() && roughing_engagement > 0.0 {
                                    fitting(roughing_engagement / 2.0).or_else(|| fitting(0.0))
                                } else {
                                    fitting(0.0)
                                }
                            })
                            // A cutter can overhang an open edge. The pattern
                            // checks the actual stock and part before cutting.
                            .or_else(|| self.preferred(shapes, fits_bore))
                            .or_else(|| self.preferred(shapes, |_| true))
                    }
                    CutModel::Smallest(_) | CutModel::RestFinish => {
                        let reference = wanted[setting::REFERENCE_DIAMETER.native].as_f64();
                        self.tools
                            .iter()
                            .copied()
                            .filter(|tool| {
                                shapes.iter().any(|shape| tool["type"] == *shape)
                                    && self.holdable(tool)
                                    && reference.is_none_or(|d| diameter(tool) < d)
                            })
                            .min_by(|a, b| {
                                diameter(a)
                                    .total_cmp(&diameter(b))
                                    .then(a["number"].as_u64().cmp(&b["number"].as_u64()))
                            })
                    }
                    CutModel::Trace => {
                        // A trace engraves or follows an edge; with no groove
                        // width on its target it takes an engraving-size cutter,
                        // not the largest mill.
                        let limit = target["max_tool_diameter"]
                            .as_f64()
                            .unwrap_or(TRACE_DEFAULT_MAX_DIAMETER_MM);
                        self.preferred(shapes, |tool| diameter(tool) <= limit + 1e-8)
                            .or_else(|| self.preferred(shapes, |_| true))
                    }
                    CutModel::Fixed(_) => {
                        let limit = target["max_tool_diameter"].as_f64();
                        self.preferred(shapes, |tool| {
                            limit.is_none_or(|limit| diameter(tool) <= limit + 1e-8)
                        })
                    }
                    CutModel::Slot => {
                        let depth = target["rim_z"]
                            .as_f64()
                            .or_else(|| target["top_z"].as_f64())
                            .zip(
                                wanted[setting::FLOOR_Z.native]
                                    .as_f64()
                                    .or_else(|| target["floor_z"].as_f64()),
                            )
                            .map_or(0.0, |(rim, floor)| rim - floor);
                        let reaches = |tool: &Value| {
                            slot(tool)
                                && tool["flute_length"]
                                    .as_f64()
                                    .is_some_and(|flute| flute >= depth)
                        };
                        let square = target["ends"]
                            .as_array()
                            .is_some_and(|ends| ends.iter().any(|end| end == "square"));
                        let width = target["width"].as_f64().unwrap_or(f64::INFINITY);
                        let leave = wanted[setting::LEAVE_WALLS.native].as_f64().unwrap_or(0.0);
                        let corner = target["ends"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|end| end["filleted"].as_f64())
                            .reduce(f64::min)
                            .unwrap_or(f64::INFINITY);
                        self.preferred(shapes, |tool| {
                            reaches(tool)
                                && (!square || diameter(tool) < width - 0.05)
                                && diameter(tool) <= 2.0 * (corner - leave) + 1e-7
                        })
                        .or_else(|| self.preferred(shapes, reaches))
                    }
                    CutModel::FlatFinish => self.floor_finisher(target, shapes),
                    CutModel::OutsideProfile if crate::engine::contour::has_walls(target) => {
                        let floor = wanted[setting::FLOOR_Z.native]
                            .as_f64()
                            .or_else(|| target["floor_z"].as_f64());
                        let height = target["top_z"]
                            .as_f64()
                            .zip(floor)
                            .map_or(0.0, |(top, floor)| top - floor);
                        let reaches = |tool: &Value| {
                            tool["flute_length"]
                                .as_f64()
                                .is_some_and(|flutes| flutes >= height)
                                && tool["stickout"].as_f64().is_some_and(|stickout| {
                                    floor.is_none_or(|floor| stickout > stock_top - floor)
                                })
                        };
                        self.preferred(shapes, |tool| finish(tool) && reaches(tool))
                            .or_else(|| self.preferred(shapes, finish))
                            .or_else(|| {
                                // The closest gap may admit no cutter at all.
                                // Prefer one that can still turn inside the
                                // enclosing pocket to finish the accessible side.
                                let limit = target["pocket_tool_diameter"].as_f64()?;
                                self.preferred(shapes, |tool| {
                                    reaches(tool) && diameter(tool) <= limit
                                })
                                // A wider cutter never enters the pocket. One
                                // that fits leaves the holder's clearance to
                                // the planner, which names the stickout.
                                .or_else(|| self.preferred(shapes, |tool| diameter(tool) <= limit))
                            })
                            .or_else(|| self.preferred(shapes, reaches))
                            .or_else(|| self.preferred(shapes, |_| true))
                    }
                    CutModel::OutsideProfile => self.preferred(shapes, finish),
                    CutModel::Surface(_) => (target["prefer_corner_radius_tool"] == true)
                        .then(|| self.preferred(shapes, |tool| tool["type"] == "bull_mill"))
                        .flatten()
                        .or_else(|| self.preferred(shapes, |_| true)),
                    CutModel::Holes => {
                        // Asked first so a matching drill is always on the list
                        // of tools that fit, even where a mill is chosen.
                        let drill_pick = (!bore_only)
                            .then(|| {
                                self.preferred(shapes, |tool| {
                                    tool["type"] == "drill" && drill(tool)
                                })
                            })
                            .flatten();
                        let preferred_drill = || drill_pick;
                        let mill = || {
                            if flat_floor {
                                bore_mill(&flat_bore)
                            } else {
                                bore_mill(&bore)
                            }
                        };
                        // A chosen drill cycle takes a drill or nothing: a mill
                        // would make it a bore.
                        if drill_only || thread_pilot && !bore_only {
                            preferred_drill()
                        } else if flat_floor || bore_only {
                            mill().or_else(preferred_drill)
                        } else {
                            preferred_drill().or(mill())
                        }
                    }
                    CutModel::Drilling | CutModel::Reaming => self.preferred(shapes, drill),
                    CutModel::Bore => bore_mill(&bore),
                    CutModel::Spot => {
                        let seat = |tool: &Value| seat_fit(tool, target).is_ok();
                        self.preferred(shapes, |tool| {
                            seat(tool)
                                && crate::engine::drilling_depth(
                                    operation,
                                    target,
                                    tool,
                                    setup,
                                    self.breakthrough,
                                )
                                .is_ok_and(|(tip, _)| {
                                    tool["flute_length"].as_f64().unwrap_or(0.) >= stock_top - tip
                                })
                        })
                        .or_else(|| {
                            // If no spot drill reaches from the original blank,
                            // earlier cuts may still have exposed this mouth.
                            // Prefer the deepest flutes available for that cut.
                            let longest = self
                                .tools
                                .iter()
                                .copied()
                                .filter(|tool| {
                                    tool["type"] == "spot_drill"
                                        && self.holdable(tool)
                                        && seat(tool)
                                })
                                .filter_map(|tool| tool["flute_length"].as_f64())
                                .reduce(f64::max)?;
                            self.preferred(shapes, |tool| {
                                seat(tool) && tool["flute_length"] == longest
                            })
                        })
                    }
                    CutModel::Chamfer => {
                        self.preferred(shapes, |tool| cutting::chamfer_slope(tool).is_ok())
                    }
                    CutModel::Tapping => {
                        let tap = |tool: &Value| {
                            is_tap(tool)
                                && (tool["thread_hand"].is_null() || tool["thread_hand"] == "right")
                                && tap(tool)
                        };
                        self.preferred(shapes, |tool| {
                            let floor = target["bottom_z"].as_f64().unwrap_or(stock_top);
                            tap(tool)
                                && tool["flute_length"].as_f64().unwrap_or(0.) >= stock_top - floor
                        })
                        .or_else(|| self.preferred(shapes, tap))
                    }
                    CutModel::ThreadMill => {
                        let thread = |tool: &Value| tool["type"] == "thread_mill" && thread(tool);
                        self.preferred(shapes, |tool| {
                            let floor = target["bottom_z"].as_f64().unwrap_or(stock_top);
                            let head = tool["tooth_height"].as_f64().unwrap_or(0.);
                            let neck = tool["neck_length"].as_f64().unwrap_or(0.);
                            thread(tool) && head + neck >= stock_top - floor
                        })
                        .or_else(|| self.preferred(shapes, thread))
                    }
                    CutModel::Unsupported => None,
                })
            })();
            if offer_pilots {
                self.preferred(&["drill"], pilot);
            }
            self.choosing.set(false);
            auto?
        };
        let selected = if let Some(wanted) = wanted.get(setting::TOOL.native) {
            let id = wanted.as_str().ok_or("tool must be a library ID")?;
            let tool = self
                .tools
                .iter()
                .copied()
                .find(|tool| tool["id"] == id)
                .ok_or_else(|| {
                    CutDecline::NoTool(format!("Tool {id} is outside the effective catalog"))
                })?;
            if !self.holdable(tool) {
                return Err(CutDecline::CuttingData(format!(
                    "Tool {id} has a {} mm shank and this machine's spindle holds up to {} mm: pick a tool with a narrower shank",
                    crate::plan::r(shank(tool)),
                    crate::plan::r(self.max_shank.unwrap_or_default())
                )));
            }
            Some(tool)
        } else {
            auto
        };
        let tool = selected.ok_or_else(|| {
            if model == CutModel::ThreadMill {
                if target["external"] == true {
                    return CutDecline::NoTool("Choose a single-point thread mill with enough neck clearance and a matching pitch range for the boss.".into());
                }
                if target["start_diameter"].is_null() {
                    return CutDecline::CuttingData("Pick a reachable threaded hole with a pilot diameter.".into());
                }
                return CutDecline::NoTool(format!("No thread mill fits the Ø{} mm pilot and {} mm pitch. Check the cutter and neck diameters and pitch range.",
                    target["start_diameter"],target["pitch"]));
            }
            let message = format!("No compatible tool in the effective catalog for {kind}");
            if model == CutModel::Unsupported {
                CutDecline::CuttingData(message)
            } else {
                CutDecline::NoTool(message)
            }
        })?;
        let cut_kind = tool_kind(tool).ok_or_else(|| {
            if kind == OpKind::Counterbore && tool["type"] == "counterbore" {
                return "A piloted counterbore requires a verified pilot. Select a smaller flat end mill for the seat.".into();
            }
            let actual = tool["type"].as_str().unwrap_or("unknown");
            if !types.is_empty() && !types.contains(&actual) {
                let label = operation.command.zip(operation.method.as_deref())
                    .and_then(|(command, id)| crate::spec::commands::find_method(command, id))
                    .or_else(|| hole_method.and_then(crate::spec::commands::method_for_client).map(|(_, method)| method))
                    .map_or(kind.spec().ui_kinds[0].label, |method| method.label);
                let expected = types.join(" or ").replace('_', " ");
                return format!(
                    "Tool {} is configured as “{}”. {label} requires a cutter of type {expected}.",
                    id(tool), actual.replace('_', " ")
                );
            }
            if model == CutModel::ThreadMill
                && let Err(reason) = thread_mill_fit(tool, target)
            {
                return reason;
            }
            if model == CutModel::Spot
                && let Err(reason) = seat_fit(tool, target)
            {
                return reason;
            }
            format!("Tool {} is unsuitable for {kind}", id(tool))
        })?;
        Ok((tool, cut_kind, model))
    }
}

/// A spot that cuts a whole countersink seat needs a point of the seat's
/// included angle at least as wide as the seat's rim. The angles agree to
/// roundoff only: an 89.9° point leaves a step in a 90° seat.
pub(crate) fn seat_fit(tool: &Value, target: &Value) -> Result<(), String> {
    let Some(angle) = target["included_angle"].as_f64() else {
        return Ok(());
    };
    let seat = diameter(target);
    let point = tool["point_angle"]
        .as_f64()
        .ok_or_else(|| format!("Tool {} has no point angle.", id(tool)))?;
    if (point - angle).abs() > 1e-6 {
        return Err(format!(
            "The {point}° point does not match the {angle}° countersink."
        ));
    }
    if diameter(tool) < seat - 1e-6 {
        return Err(format!(
            "The Ø{} mm point cannot cut the Ø{seat} mm countersink.",
            diameter(tool)
        ));
    }
    Ok(())
}

/// A single-point cutter can follow several pitches. Its neck still has
/// to clear the uncut pilot or outside crest on the entire orbit.
fn thread_mill_fit(tool: &Value, target: &Value) -> Result<(), String> {
    if tool["type"] != "thread_mill" {
        return Err("Select a thread mill for this toolpath.".into());
    }
    let external = target["external"] == true;
    let pilot = if external {
        if tool["thread_form"] == "multi_form"
            || (tool["thread_form"].is_null() && tool["pitch_mm"].is_number())
        {
            return Err("External threads require a single-point thread mill.".into());
        }
        if !matches!((tool["min_pitch_mm"].as_f64(),tool["max_pitch_mm"].as_f64()),
            (Some(low),Some(high)) if low>0. && high>=low)
        {
            return Err("Set the supported pitch range of this single-point thread mill.".into());
        }
        target["minor"]
            .as_f64()
            .ok_or("Set the external root diameter.")?
    } else {
        target["start_diameter"]
            .as_f64()
            .ok_or("Pick a reachable threaded hole with a pilot diameter.")?
    };
    let major = target["major"]
        .as_f64()
        .ok_or("Set the thread major diameter.")?;
    let cutter = diameter(tool);
    if !external && cutter >= pilot - 0.05 {
        return Err(format!(
            "The Ø{cutter} mm cutter needs more than 0.05 mm clearance inside the Ø{pilot} mm pilot."
        ));
    }
    let neck = tool["neck_diameter"]
        .as_f64()
        .ok_or("Set the thread mill's neck diameter.")?;
    let limit = crate::plan::r(pilot - major + cutter - 0.02);
    if neck >= pilot - major + cutter - 0.02 {
        if external {
            return Err(format!(
                "The Ø{neck} mm neck hits the boss at the requested root. Select a neck smaller than {limit} mm."
            ));
        }
        return Err(format!(
            "The Ø{neck} mm neck cannot clear the Ø{pilot} mm pilot at full thread depth. This cutter needs a neck smaller than {limit} mm."
        ));
    }
    let pitch = target["pitch"].as_f64().ok_or("Set the thread pitch.")?;
    if tool["min_pitch_mm"].as_f64().is_some_and(|low| pitch < low)
        || tool["max_pitch_mm"]
            .as_f64()
            .is_some_and(|high| pitch > high)
    {
        return Err(format!(
            "The {pitch} mm thread pitch is outside this cutter’s pitch range."
        ));
    }
    if tool["thread_form"] != "single_point"
        && let Some(fixed) = tool["pitch_mm"].as_f64()
        && (fixed - pitch).abs() > 1e-6
    {
        return Err(format!(
            "The cutter has a fixed {fixed} mm pitch. Select a cutter for {pitch} mm pitch."
        ));
    }
    Ok(())
}

fn is_tap(tool: &Value) -> bool {
    tool["type"] == "tap"
}

fn diameter(tool: &Value) -> f64 {
    tool["diameter"].as_f64().unwrap_or(0.)
}

fn bore_wall_stock(wanted: &Value) -> f64 {
    wanted[setting::LEAVE_WALLS.native]
        .as_f64()
        .or_else(|| wanted[setting::STOCK_TO_LEAVE.native].as_f64())
        .unwrap_or(0.0)
}

fn chamfer_width(target: &Value, wanted: &Value) -> f64 {
    if target["modeled"] == true {
        target["width"].as_f64().unwrap_or(0.25)
    } else {
        wanted[setting::CHAMFER_WIDTH.native]
            .as_f64()
            .unwrap_or(0.25)
    }
}

pub(crate) fn chamfer_tip_offset<'a>(
    wanted: impl crate::spec::params::SettingSource<'a>,
    tool: &Value,
) -> Result<Option<f64>, String> {
    let field = |value: &Value| -> Result<f64, String> {
        value
            .as_f64()
            .filter(|offset| offset.is_finite() && *offset >= 0.)
            .ok_or_else(|| "Chamfer tip offset must be finite and nonnegative.".into())
    };
    if let Some(value) = wanted
        .setting("tip_offset_mm")
        .or_else(|| wanted.setting("tipOffset"))
    {
        field(value).map(Some)
    } else if let Some(value) = wanted.setting("tip_clearance_mm") {
        Ok(Some(field(value)? / cutting::chamfer_slope(tool)?))
    } else {
        Ok(None)
    }
}

fn floor_calculation_target(regions: &[Value]) -> Option<Value> {
    let eligible = regions
        .iter()
        .filter(|region| !region["refusal"].is_string());
    let lowest = crate::ties::first_min(eligible.clone(), |region| {
        flat_level(region).unwrap_or(f64::INFINITY)
    })?;
    let mut combined = lowest.clone();
    if let Some(limit) = eligible
        .clone()
        .filter_map(|region| region["max_tool_diameter"].as_f64())
        .min_by(f64::total_cmp)
    {
        combined["max_tool_diameter"] = json!(limit);
    }
    if let Some(limit) = eligible.filter_map(flat_tool_limit).reduce(f64::min) {
        combined["channel_tool_diameter"] = json!(limit);
    }
    Some(combined)
}

// A helical toolpath posts one tool and feed. Size its orbit for the
// narrowest hole and the assembly for the lowest floor. Cutter selection
// checks each mouth, depth and exit together, as the stock check will.
fn bore_calculation_target(regions: &[Value]) -> Option<Value> {
    let mut combined = profile_calculation_target(regions, |region| {
        region["bottom_z"]
            .as_f64()
            .or_else(|| region["floor_z"].as_f64())
    })?;
    let narrowest = regions
        .iter()
        .filter(|region| !region["refusal"].is_string())
        .filter_map(|region| region["diameter"].as_f64())
        .reduce(f64::min)?;
    combined["diameter"] = json!(narrowest);
    combined["regions"] = Value::Array(regions.to_vec());
    Some(combined)
}

// A grouped profile uses one tool and one feed set. Size it for
// the full depth range and the tightest limit across its selected loops.
fn profile_calculation_target(
    regions: &[Value],
    floor: impl Fn(&Value) -> Option<f64>,
) -> Option<Value> {
    let eligible = regions
        .iter()
        .filter(|region| !region["refusal"].is_string());
    let mut combined = crate::ties::first_min(
        eligible.clone().filter(|region| floor(region).is_some()),
        |region| floor(region).unwrap(),
    )?
    .clone();
    if let Some(top) = eligible
        .clone()
        .filter_map(|region| region["top_z"].as_f64())
        .reduce(f64::max)
    {
        combined["top_z"] = json!(top);
    }
    if let Some(limit) = eligible
        .filter_map(|region| region["max_tool_diameter"].as_f64())
        .reduce(f64::min)
    {
        combined["max_tool_diameter"] = json!(limit);
    }
    Some(combined)
}

pub(crate) fn flat_tool_limit(target: &Value) -> Option<f64> {
    // A projected span is a sizing hint. The strategy still computes the
    // actual reachable region, including open edges and gaps around walls.
    // Separate walled-in floors can share a level, such as two narrow
    // pockets far apart: the cutter must fit at least the widest of them.
    let span = target["flat_levels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|level| {
            if level["enclosed"] == true
                && let Some(widest) = crate::operation_targets::roughing::level_patch_spans(level)
                    .into_iter()
                    .reduce(f64::max)
            {
                return Some(widest);
            }
            let mut min = [f64::INFINITY; 2];
            let mut max = [f64::NEG_INFINITY; 2];
            for point in level["triangles"]
                .as_array()?
                .iter()
                .flat_map(|triangle| triangle.as_array().into_iter().flatten())
            {
                for axis in 0..2 {
                    let value = point[axis].as_f64()?;
                    min[axis] = min[axis].min(value);
                    max[axis] = max[axis].max(value);
                }
            }
            let diameter = (max[0] - min[0]).min(max[1] - min[1]) - 0.06;
            (diameter.is_finite() && diameter > 0.0).then_some(diameter)
        })
        .reduce(f64::min);
    span.into_iter()
        .chain(target["channel_tool_diameter"].as_f64())
        .reduce(f64::min)
}

fn flat_level(target: &Value) -> Option<f64> {
    target["flat_levels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|level| level["z"].as_f64())
        .min_by(f64::total_cmp)
        .or_else(|| target["floor_z"].as_f64())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct FacingHandoff {
    pub(crate) facing_allowance_mm: f64,
    pub(crate) finish_skin_mm: Option<f64>,
}

/// Pair a facing cut with later operations that finish its faces in this setup.
/// Reserve stock automatically only when the entire facing target is covered.
pub(crate) fn facing_handoffs<'a>(
    targets: &'a [Value],
    operation_for: impl Fn(&Value) -> &'a Operation,
    supported: impl Fn(&str) -> bool,
) -> Vec<FacingHandoff> {
    let operations: Vec<_> = targets.iter().map(operation_for).collect();
    let mut handoffs = vec![FacingHandoff::default(); targets.len()];
    let eligible = |at: usize| {
        operations[at].enabled
            && supported(operations[at].kind.as_str())
            && !targets[at]["refusal"].is_string()
    };
    for (at, facing) in operations.iter().enumerate() {
        if facing.kind != OpKind::Facing || !eligible(at) {
            continue;
        }
        let Some(face_z) = targets[at]["floor_z"].as_f64() else {
            continue;
        };
        let mut remaining = finish_faces(&targets[at], face_z);
        if remaining.is_empty() {
            continue;
        }
        let mut matches = Vec::new();
        for (next, finish) in operations.iter().enumerate().skip(at + 1) {
            if !eligible(next) || facing.orientation != finish.orientation {
                continue;
            }
            let flat = finish.kind == OpKind::FlatFinish;
            let ra_facing = finish.kind == OpKind::Facing
                && finish
                    .overrides
                    .get("surface_finish_ra")
                    .is_some_and(Value::is_number);
            if !(flat || ra_facing)
                || finish
                    .overrides
                    .get("bottom_allowance_mm")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    != 0.0
            {
                continue;
            }
            let faces = finish_faces(&targets[next], face_z);
            let before = remaining.len();
            remaining.retain(|face| !faces.contains(face));
            if flat && remaining.len() < before {
                matches.push(next);
            }
            if remaining.is_empty() {
                handoffs[at].facing_allowance_mm = cutting::DEFAULT_FLOOR_SKIN_MM;
                break;
            }
        }
        let skin = facing
            .overrides
            .get("bottom_allowance_mm")
            .and_then(Value::as_f64)
            .unwrap_or(handoffs[at].facing_allowance_mm);
        if skin > 0.0 {
            for next in matches {
                let known_skin = &mut handoffs[next].finish_skin_mm;
                *known_skin = Some(known_skin.map_or(skin, |known| known.max(skin)));
            }
        }
    }
    handoffs
}

pub(crate) fn facing_covers_finish(facing: &Value, finish: &Value) -> bool {
    let Some(z) = facing["floor_z"].as_f64() else {
        return false;
    };
    let faces = finish_faces(finish, z);
    !faces.is_empty() && faces.is_subset(&finish_faces(facing, z))
}

fn finish_faces(target: &Value, face_z: f64) -> BTreeSet<u64> {
    let regions = target["regions"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(target), Vec::as_slice);
    regions
        .iter()
        .filter(|region| {
            !region["refusal"].is_string()
                && flat_level(region).is_some_and(|z| (z - face_z).abs() < 0.01)
        })
        .flat_map(|region| {
            region
                .get("target_faces")
                .unwrap_or(&region["faces"])
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
        })
        .collect()
}

/// The widest chamfer some cone in the library spans, or the widest of all
/// when none does: one chamfer too wide for every cutter leaves the others
/// their tool and cutting data.
fn chamfer_calculation_target(regions: &[Value], wanted: &Value, reach: f64) -> Option<Value> {
    let eligible = regions
        .iter()
        .filter(|region| !region["refusal"].is_string());
    let width = |region: &&Value| chamfer_width(region, wanted);
    let widest = crate::ties::last_max(
        eligible
            .clone()
            .filter(|region| width(region) <= reach + 1e-9),
        width,
    )
    .or_else(|| crate::ties::last_max(eligible.clone(), width))?;
    let mut combined = widest.clone();
    if let Some(lowest) = eligible
        .filter_map(|region| region["top_z"].as_f64())
        .reduce(f64::min)
    {
        combined["top_z"] = json!(lowest);
    }
    Some(combined)
}

/// The last actual finish at one fixed orientation. A nominal cutter
/// envelope assumes it could reach to the bottom of the rest operation.
pub(crate) struct FinishedSurface {
    orientation: Option<crate::Orientation>,
    floor: Option<f64>,
    tool: ReferenceTool,
}

impl FinishedSurface {
    fn limit(op: &Operation) -> Option<f64> {
        op.overrides
            .get(setting::FLOOR_Z.native)
            .and_then(Value::as_f64)
    }

    pub(crate) fn new(op: &Operation, tool: ReferenceTool) -> Self {
        Self {
            orientation: op.orientation,
            floor: Self::limit(op),
            tool,
        }
    }

    pub(crate) fn reference(history: &[Self], op: &Operation) -> Option<ReferenceTool> {
        if op.kind != OpKind::Rest {
            return None;
        }
        let last = history
            .iter()
            .rev()
            .find(|s| s.orientation == op.orientation)?;
        // Below an earlier finish's explicit depth limit, use the actual stock.
        last.floor
            .is_none_or(|z| Self::limit(op).is_some_and(|limit| limit >= z))
            .then_some(last.tool)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CutContext<'a> {
    pub calculator: Option<&'a str>,
    pub choose_tools: bool,
    pub tools: &'a Library<'a>,
    pub job_material: &'a str,
    pub machine: &'a MachineProfile,
    /// The machine taps rigidly. Without it a tap thread-mills by default.
    pub rigid_tap: bool,
    pub coolant: PostCoolant,
    pub coolant_details: &'a Value,
    pub setup: &'a Value,
    pub stickout_cap: Option<f64>,
    pub shortest_stickout: bool,
    pub setup_stickouts: Option<&'a HashMap<String, f64>>,
    pub preferences: &'a JobPreferences,
    pub finish_tolerance_mm: f64,
    pub roughing_full_depth: bool,
    pub facing_handoff: FacingHandoff,
    pub previous_finish: Option<ReferenceTool>,
}

/// A missing catalog choice differs from unusable settings on a selected tool.
#[derive(Debug)]
pub(crate) enum CutDecline {
    NoTool(String),
    CuttingData(String),
}

impl CutDecline {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::NoTool(_) => "no_tool",
            Self::CuttingData(_) => "cutting_data",
        }
    }

    pub(crate) fn message(&self) -> &str {
        match self {
            Self::NoTool(message) | Self::CuttingData(message) => message,
        }
    }
}

impl From<String> for CutDecline {
    fn from(message: String) -> Self {
        Self::CuttingData(message)
    }
}

impl From<&str> for CutDecline {
    fn from(message: &str) -> Self {
        Self::CuttingData(message.into())
    }
}

impl CutContext<'_> {
    fn use_calculator(&self, op: &Operation) -> bool {
        self.calculator == Some(op.id.as_str()) || self.choose_tools
    }

    pub fn update_operation(
        &self,
        operation: &mut Operation,
        target: &Value,
    ) -> Option<CutDecline> {
        let mut first_decline = None;
        // Fits other planning noted belong to no toolpath here.
        self.tools.take_fits();
        let wanted = Value::Object(operation.overrides.clone());
        let mut notes = Vec::new();
        let mut region_fits = None;
        let mut calculate = |target: &Value| {
            if !operation.enabled || target["refusal"].is_string() {
                return Value::Null;
            }
            match self.calculate(operation, target, &wanted) {
                Ok(mut values) => {
                    // Authored DOC/WOC constrain the cutting calculation itself. Reset one
                    // dimension at a time so its placeholder retains all other settings.
                    for key in ["stepdown_mm", "stepover_mm"] {
                        if self.use_calculator(operation)
                            && wanted[key].is_number()
                            && values["params"][key].is_object()
                        {
                            let mut reset = operation.overrides.clone();
                            reset.remove(key);
                            let automatic = self
                                .calculate(operation, target, &Value::Object(reset))
                                .ok();
                            values["params"][key]["calc"] = automatic
                                .and_then(|cut| cut["params"][key]["value"].as_f64())
                                .into();
                        }
                    }
                    values
                }
                Err(decline) => {
                    let message = decline.message().to_owned();
                    first_decline.get_or_insert(decline);
                    if !notes.contains(&message) {
                        notes.push(message.clone());
                    }
                    json!({"notes":[message]})
                }
            }
        };
        let values = if let Some(regions) = target["regions"].as_array() {
            // These strategies post one tool and feed set across every target.
            let combined = match CuttingSpec::for_operation(operation.kind).model {
                CutModel::Chamfer => {
                    chamfer_calculation_target(regions, &wanted, self.tools.chamfer_reach())
                }
                CutModel::Bore => bore_calculation_target(regions),
                CutModel::Holes
                    if crate::operation_targets::requested_hole_process(
                        operation.kind,
                        operation.method.as_deref(),
                        wanted.get("hole_method"),
                    ) == Ok(Some("bore")) =>
                {
                    bore_calculation_target(regions)
                }
                CutModel::FlatFinish => floor_calculation_target(regions),
                CutModel::OutsideProfile => profile_calculation_target(regions, |region| {
                    region["selected_floor_z"]
                        .as_f64()
                        .or_else(|| region["floor_z"].as_f64())
                })
                .map(|mut combined| {
                    // Cutting data uses the deepest loop. Vise clearance
                    // must be established for every selected boundary.
                    combined["regions"] = target["regions"].clone();
                    combined
                }),
                _ => None,
            };
            let (results, values) = if let Some(combined) = combined {
                let values = calculate(&combined);
                let results = regions
                    .iter()
                    .map(|region| {
                        if region["refusal"].is_string() {
                            Value::Null
                        } else {
                            values.clone()
                        }
                    })
                    .collect::<Vec<_>>();
                (results, values)
            } else {
                // A picked spot drill cuts every hole of the toolpath, so it
                // is offered only where it fits each one: a plain hole's
                // spot is not offered for a countersink seat beside it.
                let spot = CuttingSpec::for_operation(operation.kind).model == CutModel::Spot;
                let mut common: Option<Vec<String>> = None;
                let results = regions
                    .iter()
                    .map(|region| {
                        let values = calculate(region);
                        if spot && !values.is_null() {
                            let fits = self.tools.take_fits();
                            common = Some(match common.take() {
                                Some(common) => {
                                    common.into_iter().filter(|id| fits.contains(id)).collect()
                                }
                                None => fits,
                            });
                        }
                        values
                    })
                    .collect::<Vec<_>>();
                region_fits = common;
                let mut values =
                    operation_metadata::common_calculation(&results).unwrap_or_default();
                if values["tool"].is_string()
                    && let Some(minimum) = results
                        .iter()
                        .filter_map(|cut| cut["minimum_stickout_mm"].as_f64())
                        .reduce(f64::max)
                {
                    values["minimum_stickout_mm"] = json!(minimum);
                }
                (results, values)
            };
            operation.regions = regions
                .iter()
                .zip(&results)
                .enumerate()
                .map(|(index, (region, values))| {
                    operation_metadata::region(
                        format!("{}-{index}", operation.id),
                        operation.kind.as_str(),
                        region,
                        values,
                        "",
                        None,
                    )
                })
                .collect();
            values
        } else {
            let values = calculate(target);
            operation.regions.clear();
            values
        };
        operation.params = settings::parameters(&values, &operation.overrides);
        if let Some(tags) = values["params"].as_object() {
            operation
                .params
                .as_object_mut()
                .expect("parameter object")
                .extend(tags.clone());
        }
        operation.readouts = values["readouts"].clone();
        let fits = region_fits.unwrap_or_else(|| self.tools.take_fits());
        if !fits.is_empty()
            && (operation.readouts.is_object()
                || matches!(
                    operation.kind,
                    OpKind::Drilling | OpKind::Holes | OpKind::Spot
                ))
        {
            operation.readouts["toolFits"] = json!(fits);
        }
        if !notes.is_empty() {
            operation.readouts["calculationNote"] = json!(notes.join(". "));
        }
        let selected = values["tool"].is_string()
            || operation.regions.iter().any(|region| region.tool.is_some());
        operation.calculated = (!values.is_null()).then_some(values);
        // A partially selected group still goes through the region planner.
        if selected { None } else { first_decline }
    }

    fn calculate(
        &self,
        operation: &Operation,
        target: &Value,
        wanted: &Value,
    ) -> Result<Value, CutDecline> {
        use CutKind::*;

        let depth_mode = matches!(
            operation.kind,
            OpKind::OutsideProfile | OpKind::Trace | OpKind::WrappedTrace
        ) && target["wall_stock_preparation"] != true;
        let single_depth = depth_mode
            && !crate::engine::spec::params::multiple_depths(
                wanted.get(setting::MULTIPLE_DEPTHS.native),
            )?;
        let mut dormant = Vec::new();
        if single_depth {
            dormant.push(&setting::STEPDOWN);
        }
        if operation.kind == OpKind::OutsideProfile {
            let roughing = params::roughing_passes(wanted)?;
            let exterior = roughing
                && !crate::engine::contour::has_walls(target)
                && crate::engine::contour::supports_radial_roughing(
                    target,
                    &wanted[setting::SIDE.native],
                    self.finish_tolerance_mm,
                );
            if exterior {
                if single_depth {
                    dormant.push(&setting::ROUGHING_STEPDOWN);
                }
            } else {
                dormant.extend([
                    &setting::ROUGHING_STEPDOWN,
                    &setting::ROUGHING_STEPOVER,
                    &setting::ROUGHING_FEED,
                ]);
            }
            if !params::finish_passes(wanted)? {
                dormant.extend([&setting::FINISH_PASSES, &setting::FINISH_STEPOVER]);
            }
        }
        if operation.kind == OpKind::Facing && !params::face_skim(wanted)? {
            dormant.extend([&setting::FACE_SKIM, &setting::FACE_SKIM_FEED]);
        }
        let mut effective_inputs;
        let wanted = if dormant
            .iter()
            .any(|field| wanted.get(field.native).is_some() || wanted.get(field.client).is_some())
        {
            effective_inputs = wanted.clone();
            let effective = effective_inputs
                .as_object_mut()
                .expect("operation settings");
            for field in dormant {
                effective.remove(field.native);
                effective.remove(field.client);
            }
            &effective_inputs
        } else {
            wanted
        };
        let coolant = match self.coolant {
            PostCoolant::Flood => CoolantMode::Flood,
            PostCoolant::Mist => CoolantMode::Mist,
            PostCoolant::Air => CoolantMode::Air,
            PostCoolant::Off => CoolantMode::Off,
        };
        let [stock_bottom, stock_top] = stock_levels(self.setup)?;
        if CuttingSpec::for_operation(operation.kind).model == CutModel::Tapping {
            validate_tap_mode(PlanOperation::unrecorded(operation))?;
            if !self.rigid_tap {
                return Err("This machine doesn't tap rigidly.".into());
            }
        }
        if !self.choose_tools && wanted.get(setting::TOOL.native).is_none() {
            return Err(CutDecline::NoTool(
                "Choose a tool for this operation.".into(),
            ));
        }
        let (tool, kind, model) = self.tools.select(
            operation,
            target,
            wanted,
            self.setup,
            self.job_material,
            self.machine,
            coolant,
            wanted[setting::LEAVE_WALLS.native]
                .as_f64()
                .unwrap_or_else(|| self.preferences.finish_allowance.values().0)
                .max(0.0),
            wanted[setting::ENGAGEMENT.native]
                .as_f64()
                .or(self.preferences.max_engagement_pct)
                .unwrap_or(crate::operation_settings::DEFAULT_ROUGHING_ENGAGEMENT_PCT)
                / 100.0,
        )?;
        if kind == Bore
            && wanted
                .get(setting::STEPOVER.native)
                .is_some_and(|v| !v.is_null())
        {
            return Err("Bore stepover is unsupported. Remove the stepover override.".into());
        }
        let fractional_stepover = if kind == Facing
            && wanted.get(setting::STEPOVER.native).is_none()
            && let Some(fraction) = wanted.get("stepover_fraction")
        {
            let fraction = fraction
                .as_f64()
                .filter(|fraction| fraction.is_finite() && *fraction > 0.0 && *fraction <= 1.0)
                .ok_or("Facing stepover fraction must be greater than zero and at most one.")?;
            let mut normalized = wanted.clone();
            normalized["stepover_mm"] = json!(diameter(tool) * fraction);
            Some(normalized)
        } else {
            None
        };
        let wanted = fractional_stepover.as_ref().unwrap_or(wanted);
        let breakthrough = wanted[setting::BREAKTHROUGH.native]
            .as_f64()
            .unwrap_or(self.tools.breakthrough);
        let top = target["top_z"].as_f64().unwrap_or(stock_top);
        let floor = if kind == Flat {
            // Generated floor_z has a legacy negative offset. Use the actual
            // floor for display and reach, including for a grouped operation.
            flat_level(target)
        } else {
            None
        };
        let floor = floor.or_else(|| {
            contact_search_floor(target, tool, kind)
                .or_else(|| {
                    if kind == Roughing && !self.roughing_full_depth {
                        target["feature_floor_z"].as_f64()
                    } else {
                        None
                    }
                })
                .or_else(|| target["floor_z"].as_f64())
                .or_else(|| target["bottom_z"].as_f64())
                .or_else(|| target["flat_levels"][0]["z"].as_f64())
        });
        let width = if kind == Chamfer {
            chamfer_width(target, wanted)
        } else {
            wanted[setting::CHAMFER_WIDTH.native]
                .as_f64()
                .or_else(|| target["width"].as_f64())
                .unwrap_or(0.25)
        };
        let (depth, reference) = if kind == Drilling {
            let (z, reference) =
                crate::engine::drilling_depth(operation, target, tool, self.setup, breakthrough)?;
            (Some(z), reference)
        } else if matches!(kind, Reaming | BoringCycle | Tapping) {
            (floor, "tip")
        } else if kind == Chamfer {
            let slope = cutting::chamfer_slope(tool)?;
            let offset = chamfer_tip_offset(wanted, tool)?.unwrap_or(0.05);
            (Some(top - width / slope - offset), "tip")
        } else {
            (None, "tip")
        };
        let diameter_mm = target["major"]
            .as_f64()
            .or_else(|| target["diameter"].as_f64());
        let wall_stock_preparation = target["wall_stock_preparation"] == true;
        let wall_bands =
            model == CutModel::OutsideProfile && crate::engine::contour::has_walls(target);
        let outside_profile = model == CutModel::OutsideProfile && !wall_bands;
        let full_depth_finish = single_depth && model == CutModel::OutsideProfile;
        // Size tabbed profiles to the same default plane as Heights,
        // irrespective of how the guide was selected. Explicit bottoms
        // still go through the normal reach and fixture checks below.
        let floor = if outside_profile
            && let Some(plane) = params::tab_plane(&wanted[setting::TABS.native])?
        {
            Some(plane.level(stock_bottom, stock_top))
        } else {
            floor
        };
        // Fixture limits and tool reach still read the cut's JSON spelling.
        let peck_drill = operation.method.as_deref() == Some("peck");
        let requested_peck = wanted[setting::CYCLE.native].as_str().is_some_and(|mode| {
            matches!(
                mode.to_ascii_lowercase().as_str(),
                "g83" | "g73" | "peck" | "chip_break"
            )
        });
        let mut cut = json!({
            "kind":kind.as_str(),
            "peck_drill":peck_drill || requested_peck,
            "top_z_mm":top,
            "floor_z_mm":floor,
            "depth_z_mm":depth,
            "depth_reference":reference,
            "diameter_mm":diameter_mm,
            "bottom_z_mm":floor,
            "width_mm":width,
            "pitch_mm":target["pitch"].as_f64().or_else(|| tool["pitch_mm"].as_f64()),
            "tap_drill_mm":target["start_diameter"],
            "selected_finish_flat":target["selected_finish_flat"],
            "authored_stepdown_mm":wanted[setting::STEPDOWN.native],
            // Slotting feeds model the full-width rest entry. The rest ring
            // stepover is applied by its strategy and displayed separately.
            "authored_stepover_mm":if model == CutModel::Smallest(Roughing) { &Value::Null } else { &wanted[setting::STEPOVER.native] },
            "full_depth_finish":full_depth_finish,
        });
        if kind == ThreadMill && target["external"] == true {
            cut["internal"] = json!(false);
        }
        let floor_key = if kind == Waterline {
            "bottom_z_mm"
        } else {
            "floor_z_mm"
        };
        let interior_profile = outside_profile
            && crate::engine::contour::interior_targets(
                target,
                &wanted[setting::SIDE.native],
                self.finish_tolerance_mm,
                &self.setup["stock"],
            );
        let mut vise_limited =
            !interior_profile && fixtures::limit_side_depth(self.setup, target, &mut cut).is_some();
        let default_floor = cut[floor_key].clone();
        let mut settings = Settings::default();
        if model == CutModel::OutsideProfile {
            settings.resolve(
                "bottom_allowance_mm",
                wanted,
                &Value::Null,
                json!(crate::engine::contour::bands::DEFAULT_FLOOR_CLEARANCE_MM),
            );
        }
        if wall_bands {
            let walls = self.preferences.finish_allowance.values().0;
            cut["engagement_woc_mm"] = json!(walls.max(0.01));
            settings.resolve(
                setting::STARTING_STOCK.native,
                wanted,
                &json!(walls),
                Value::Null,
            );
            settings.resolve("spring_passes", wanted, &Value::Null, json!(0));
        }
        if kind == Drilling {
            // Pass the explicitly chosen undersize drill through the same
            // pilot-diameter check as a scripted reaming process.
            if model != CutModel::Spot
                && wanted.get(setting::TOOL.native).is_some()
                && wanted.get(setting::PILOT_DIAMETER.native).is_none()
                && diameter(target) - diameter(tool) > self.tools.drill_tolerance
            {
                settings.set(
                    setting::PILOT_DIAMETER.native,
                    json!(diameter(tool)),
                    "calc",
                );
            }
            settings.resolve(
                "breakthrough_mm",
                wanted,
                &Value::Null,
                json!(self.tools.breakthrough),
            );
        }
        if let Some(requested) = wanted[setting::FLOOR_Z.native].as_f64() {
            cut["floor_z_mm"] = json!(requested);
            cut["bottom_z_mm"] = json!(requested);
            vise_limited = !interior_profile
                && fixtures::limit_side_depth(self.setup, target, &mut cut).is_some();
            if outside_profile && vise_limited {
                let limit = cut["floor_z_mm"].as_f64().expect("resolved vise limit");
                let leave = wanted[setting::LEAVE_FLOORS.native]
                    .as_f64()
                    .unwrap_or_default();
                if requested + leave < limit {
                    return Err(format!(
                        "Contour bottom Z{:.3} mm is below the vise side limit Z{limit:.3} mm. Use a separate operation for closed interior contours or change workholding.",
                        requested + leave
                    ).into());
                }
                cut["floor_z_mm"] = json!(requested);
                vise_limited = false;
            }
        }
        if cut[floor_key].is_number() {
            if vise_limited {
                settings.set("floor_z_mm", cut[floor_key].clone(), "auto");
            } else if wanted[setting::FLOOR_Z.native].is_number() {
                settings.resolve("floor_z_mm", wanted, &Value::Null, default_floor);
            } else {
                settings.set("floor_z_mm", default_floor, "calc");
            }
        }
        if outside_profile && self.preferences.plastic_finish() {
            settings.resolve("spring_passes", wanted, &json!(0), Value::Null);
        }
        if wall_stock_preparation {
            // The incoming exterior stock can still span the cutter at a
            // corner. Size this cleanup as a shallow cut with full engagement.
            cut["engagement_woc_mm"] = json!(diameter(tool));
            cut["axial_step_limit_mm"] = json!(diameter(tool) / 10.0);
            let radial = self.preferences.finish_allowance.values().0;
            settings.resolve(
                "radial_allowance_mm",
                wanted,
                &Value::Null,
                json!(radial.min(self.finish_tolerance_mm / 4.0)),
            );
        }
        if outside_profile {
            let floor = cut["floor_z_mm"]
                .as_f64()
                .ok_or("A contour requires a resolved bottom height")?;
            let finish_floor = job_policy::contour_floor(
                floor,
                stock_bottom,
                wanted[setting::BREAKTHROUGH.native].as_f64().unwrap_or(0.0),
                wanted[setting::LEAVE_FLOORS.native].as_f64().unwrap_or(0.0),
            );
            // Feeds model the wall material below the part top. The contour's
            // geometric level spans the stock top through the finish floor.
            cut["floor_z_mm"] = json!(finish_floor);
        }
        if kind == Facing {
            let face_z = floor.ok_or("Facing requires a target face level.")?;
            let requested_floor = cut["floor_z_mm"].as_f64().unwrap_or(face_z);
            let default_allowance = self.facing_handoff.facing_allowance_mm;
            let allowance = match wanted.get(setting::LEAVE_FLOORS.native) {
                Some(value) => value
                    .as_f64()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .ok_or("Facing bottom_allowance_mm must be finite and nonnegative.")?,
                None => default_allowance,
            };
            settings.resolve(
                "bottom_allowance_mm",
                wanted,
                &Value::Null,
                json!(default_allowance),
            );
            // Facing stops at the first limit reached from the stock top.
            let allowable_floor = if allowance > 0.0 {
                requested_floor.max(face_z + allowance)
            } else {
                requested_floor
            };
            let automatic_depth = json!((stock_top - allowable_floor).max(0.0));
            let effective_floor = match wanted.get(setting::TOTAL_DEPTH.native) {
                Some(value) => {
                    let depth = value
                        .as_f64()
                        .filter(|value| value.is_finite() && *value > 0.0)
                        .ok_or("Facing total_depth_mm must be finite and positive.")?;
                    settings.resolve("total_depth_mm", wanted, &Value::Null, automatic_depth);
                    allowable_floor.max(stock_top - depth)
                }
                None => {
                    settings.set("total_depth_mm", automatic_depth, "calc");
                    allowable_floor
                }
            };
            if effective_floor != requested_floor {
                let effective = json!(effective_floor);
                cut["floor_z_mm"] = effective.clone();
                cut["bottom_z_mm"] = effective.clone();
                settings.set("floor_z_mm", effective, "calc");
            }
        }
        if crate::operation_targets::rest_kind(operation.kind.as_str()) {
            operation_settings::resolve_rest(
                &mut settings,
                wanted,
                operation.kind,
                self.previous_finish,
            );
        }
        if matches!(kind, Facing | Flat) {
            let authored = PlanarPattern::resolve(
                wanted.get(setting::PATTERN.native),
                wanted.get(setting::LINKING.native),
                kind == Flat,
            )?;
            let pattern = authored.unwrap_or(PlanarPattern::JOB_DEFAULT);
            settings.set(
                setting::PATTERN.native,
                json!(pattern.native()),
                if authored.is_some() {
                    "override"
                } else {
                    "auto"
                },
            );
            // Floors without a requested angle run along their length; the
            // floor engine picks the direction per floor.
            let floor_angle = kind == Flat
                && pattern
                    .floor_angle(wanted.get(setting::PASS_ANGLE.native))?
                    .is_some();
            if kind == Facing || floor_angle {
                settings.resolve("pass_angle_deg", wanted, &Value::Null, json!(0.));
            }
        }
        if matches!(kind, Flat | Slot) {
            for field in ["radial_allowance_mm", "bottom_allowance_mm"] {
                settings.resolve(
                    field,
                    wanted,
                    &Value::Null,
                    json!(crate::operation_settings::NO_STOCK_ALLOWANCE_MM),
                );
            }
        }
        if operation.kind == OpKind::Groove {
            settings.resolve("roof_allowance_mm", wanted, &Value::Null, json!(0.));
        } else if kind == Slot {
            settings.resolve("chip_clearance", wanted, &Value::Null, json!(true));
        }
        if kind == Flat {
            if let Some(skin) = self.facing_handoff.finish_skin_mm {
                // Use the programmed skin for feeds, up to the finish's own DOC limit.
                let max_depth = wanted[setting::STEPDOWN.native]
                    .as_f64()
                    .unwrap_or(cutting::DEFAULT_FLOOR_SKIN_MM);
                cut["engagement_doc_mm"] = json!(skin.min(max_depth));
            }
            settings.resolve("boundary_cleanup", wanted, &Value::Null, json!(false));
            // A width on its own is an explicit request to filter bridges.
            // An authored mode always wins, even with a dormant width.
            let default_mode = if wanted[setting::CUT_OVER_HOLES.native].is_null() {
                "overhang"
            } else {
                "over"
            };
            settings.resolve("opening_mode", wanted, &Value::Null, json!(default_mode));
            settings.resolve(
                "cut_over_holes_mm",
                wanted,
                &Value::Null,
                json!(diameter(tool)),
            );
        }
        if !matches!(kind, Drilling | ThreadMill | Tapping | Bore | Slot) {
            settings.resolve(
                "cut_direction",
                wanted,
                &json!(self.preferences.cut_direction),
                json!("climb"),
            );
        }
        if model == CutModel::Tapping {
            settings.set("tap_mode", json!("rigid"), "auto");
        }
        if kind == ThreadMill {
            let hand = match crate::plan::thread_hand(target) {
                Some(crate::thread_recognition::ThreadHand::Left) => "left",
                None if tool["thread_hand"] == "left" => "left",
                _ => "right",
            };
            settings.resolve("thread_hand", wanted, &Value::Null, json!(hand));
            let direction =
                if (settings.values["thread_hand"] == "left") != (target["external"] == true) {
                    "top_down"
                } else {
                    "bottom_up"
                };
            settings.resolve("thread_direction", wanted, &Value::Null, json!(direction));
            settings.resolve("spring_passes", wanted, &Value::Null, json!(0));
        }
        if kind == Bore {
            if let cutting::BoreExit::Through(extra) = self.tools.bore_exit(wanted)? {
                settings.resolve(
                    setting::BREAKTHROUGH.native,
                    wanted,
                    &Value::Null,
                    json!(self.tools.breakthrough),
                );
                // Size the mount for the intact blank until the incoming
                // stock is known. Keep the modeled reference in settings.
                if let Some(exit) = floor {
                    let travel = cutting::BoreExit::Through(extra).travel(
                        exit,
                        target["exit_clear_mm"].as_f64(),
                        stock_bottom,
                    );
                    cut["floor_z_mm"] = json!(exit - travel);
                    cut["bottom_z_mm"] = cut["floor_z_mm"].clone();
                }
            }
            let radial_stock = bore_wall_stock(wanted);
            let diameter_gap =
                diameter_mm.unwrap_or_default() - 2.0 * radial_stock - diameter(tool);
            let default_allowance = BoreOrbits::default_finish_allowance(diameter_gap / 2.0);
            settings.resolve(
                "bore_finish_allowance_mm",
                wanted,
                &Value::Null,
                json!(default_allowance),
            );
            cut["bore_finish_allowance_mm"] = settings.values["bore_finish_allowance_mm"].clone();
            cut["radial_allowance_mm"] = json!(radial_stock);
        }
        if kind == Roughing {
            // Adaptive Roughing holds the radial engagement, so the solver
            // picks the stepdown up to the roughing profile's depth: deep
            // cuts with thin steps, as deep as the tool's deflection and
            // reach allow (#310). Overrides still win.
            cut["adaptive_rest"] = target["generated_rest"].clone();
            let (mut walls, mut floors) = self.preferences.finish_allowance.values();
            if target["tight_wall_stock"] == true {
                // A rest cut prepares a closed wall and its floor together.
                // Keep only a small local radial skin around the corners.
                // Allow for tessellation before the wall tip's axial check.
                let budget = chipwise_geom::tolerance::ToleranceBudget::roughing()
                    .scaled_to(self.finish_tolerance_mm)
                    .map_err(|error| error.to_string())?;
                let tessellation =
                    budget.share(chipwise_geom::tolerance::ToleranceStage::Tessellation);
                walls = walls.min(self.finish_tolerance_mm / 4.0);
                let wall_top = target["wall_top_z"].as_f64().unwrap_or(stock_top);
                // Roughing still leaves a local skin for the wall finish.
                const WALL_PREP_FLOOR_SKIN_MM: f64 = 0.05;
                let wall_skin =
                    floors.min(WALL_PREP_FLOOR_SKIN_MM + self.finish_tolerance_mm - tessellation);
                floors = if cut["floor_z_mm"].as_f64().is_some_and(|depth| {
                    wall_top - depth - wall_skin > num(tool, "flute_length").unwrap_or(0.0)
                }) {
                    // At long reach, stay just above the bulk skin. The
                    // floor finish removes it, and the rest cutter only
                    // needs to clear taller stock left near the wall.
                    floors + self.finish_tolerance_mm / 5.0
                } else {
                    // Size the cap from the adjoining modeled wall. The
                    // stock linker separately verifies the full assembly
                    // through the material remaining above that wall.
                    wall_skin
                };
            }
            for (field, allowance) in [
                ("radial_allowance_mm", &mut walls),
                ("bottom_allowance_mm", &mut floors),
            ] {
                if let Some(picked) = target["preceding_roughing_allowance"][field]
                    .as_f64()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                {
                    *allowance = allowance.min(picked);
                }
            }
            settings.resolve("radial_allowance_mm", wanted, &json!(walls), Value::Null);
            if target.get("roughing_pockets").is_none()
                && target["roughing_bores"]
                    .as_array()
                    .is_some_and(|bores| bores.iter().all(|bore| bore["through"] == true))
            {
                settings.set("bottom_allowance_mm", json!(0.0), "auto");
            } else {
                let inherited = crate::operation_settings::inherited_roughing_floor_stock(
                    operation.kind,
                    floors,
                );
                settings.resolve(
                    setting::LEAVE_FLOORS.native,
                    wanted,
                    &json!(inherited),
                    json!(crate::operation_settings::NO_STOCK_ALLOWANCE_MM),
                );
            }
        }
        let calculated_kind = if kind == Roughing { Adaptive } else { kind };
        cut["kind"] = json!(calculated_kind.as_str());
        let requested = job_policy::stickout_override(wanted, tool, self.stickout_cap)?;
        let reach = job_policy::required_reach(&cut, tool, stock_top).max(
            target["reach_floor_z"].as_f64().map_or(0.0, |floor| {
                // A trace cuts its depth below the edge it follows.
                let below = match model {
                    CutModel::Trace => wanted[setting::TRACE_DEPTH.native].as_f64().unwrap_or(0.0),
                    _ => 0.0,
                };
                stock_top - floor + below
            }),
        );
        // Points picked on the part that the tool must reach (#83): the
        // stickout's own, and a trace's depth picked as a point.
        let mut reach = reach;
        for key in ["reach_point", "trace_depth_to"] {
            if let Some(point) = crate::engine::spec::part_point(&wanted[key]) {
                let to_setup = crate::plan::setup_transform(self.setup)?;
                reach = reach.max(stock_top - to_setup(point)[2]);
            }
        }
        let resolve_stickout = |requested| {
            let mut selection = job_policy::ReachSelection::default();
            selection.record(tool, reach, requested);
            selection.resolve(self.shortest_stickout, self.stickout_cap)
        };
        let selected = resolve_stickout(requested)?;
        let choice = selected
            .get(id(tool))
            .ok_or("no tool assembly for cutting calculation")?;
        if requested.is_some() {
            let automatic = resolve_stickout(None).ok();
            let default = automatic.as_ref().and_then(|choices| choices.get(id(tool)));
            settings.resolve(
                "stickout_mm",
                wanted,
                &Value::Null,
                json!(default.map(|c| &c.tool["stickout"])),
            );
        }
        let stickout = choice.tool["stickout"].as_f64().expect("resolved stickout");
        let shared = self
            .setup_stickouts
            .and_then(|tools| tools.get(id(tool)))
            .copied()
            .filter(|shared| *shared != stickout);
        let mounted_tool = shared.map(|shared| {
            let mut tool = choice.tool.clone();
            tool["stickout"] = json!(shared);
            tool
        });
        let tool = mounted_tool.as_ref().unwrap_or(&choice.tool);
        if let Some(intent) = self.preferences.cut_intent() {
            cut["cut_intent"] = json!(intent);
        }
        let recipe = if self.use_calculator(operation) {
            None
        } else {
            Some(match operation.recipe {
                Some(recipe) => recipe,
                None => cutting::CutRecipe::for_tool(tool)?,
            })
        };
        let mut limited_by_climb = false;
        if kind == Roughing {
            // A slot or profile can borrow roughing cutting data without
            // using the adaptive planner's pass geometry.
            let width = if model == CutModel::Roughing {
                wanted[setting::STEPOVER.native]
                    .as_f64()
                    .or_else(|| recipe.map(|r| r.stepover))
            } else {
                None
            };
            let cap = settings.roughing_engagement(
                wanted,
                self.preferences.max_engagement_pct,
                diameter(tool),
                width,
            )?;
            let cap = if model == CutModel::Roughing {
                let width = chipwise_adaptive::continuous_width(diameter(tool) * 0.5, cap);
                limited_by_climb = width < cap;
                width
            } else {
                cap
            };
            cut["engagement_cap_mm"] = json!(cap);
            // The optional calculator should model the same straight cut
            // that the planner can request. Keep the operator's edit intact.
            if model == CutModel::Roughing
                && cut["authored_stepover_mm"]
                    .as_f64()
                    .is_some_and(|w| w > cap)
            {
                cut["authored_stepover_mm"] = json!(cap);
            }
        }
        let data = if let Some(recipe) = recipe {
            std::sync::Arc::new(recipe.resolve(
                calculated_kind,
                tool,
                &cut,
                wanted,
                self.machine,
            )?)
        } else {
            cutting::calculate_for_job(
                self.job_material,
                self.machine.clone(),
                tool,
                calculated_kind,
                &cut,
                coolant,
            )?
        };
        let mut values = data.values.clone();
        if kind == Drilling && peck_drill {
            settings.resolve("cycle", wanted, &Value::Null, json!("G83"));
        }
        if let Some(skin) = self.facing_handoff.finish_skin_mm {
            values["floor_skin_mm"] = json!(skin);
        }
        if outside_profile && full_depth_finish {
            values["full_depth_finish"] = json!(true);
        }
        // A suggested rotary finish says whether it goes all the way round.
        let extent = crate::engine::spec::params::ROTARY_EXTENT.key();
        if let Some(chosen) = target.get(extent) {
            values[extent] = chosen.clone();
        }
        values["operation_kind"] = cut["kind"].clone();
        values["tool"] = tool["id"].clone();
        values["tool_type"] = tool["type"].clone();
        values["material"] = json!(self.job_material);
        values["coolant"] = json!(self.coolant);
        values["sources"]["coolant"] = self.coolant_details["source"].clone();
        values["sources"]["material"] = json!("job");
        if let Some(reason) = self.coolant_details.get("reason") {
            values["coolant_reason"] = reason.clone();
        }
        values["work_offset"] = self.setup["work_offset"].clone();
        values["stickout_mm"] = tool["stickout"].clone();
        values["minimum_stickout_mm"] = json!(job_policy::minimum_stickout(tool, reach));
        values["sources"]["stickout_mm"] = json!(if shared.is_some() {
            "setup"
        } else {
            choice.source
        });
        values["reach"] = if shared.is_none() {
            json!(choice.plan)
        } else {
            Value::Null
        };
        if matches!(
            kind,
            Flat | Facing | Contour | Parallel | Scallop | Waterline
        ) {
            let surface = match kind {
                Parallel | Scallop | Waterline => FinishSurface::Freeform,
                Contour => FinishSurface::Wall,
                _ => FinishSurface::Floor,
            };
            operation_settings::apply_ra(&mut settings, wanted, tool, surface, &mut values)?;
        }
        for key in [
            "stepdown_mm",
            "stepover_mm",
            "spindle_rpm",
            "feed_mm_min",
            "plunge_mm_min",
            "radial_passes",
        ] {
            if let Some(value) = wanted.get(key).or_else(|| values.get(key)) {
                cut[key] = value.clone();
            }
        }
        if full_depth_finish && let Some(floor) = cut["floor_z_mm"].as_f64() {
            let cut_top = if outside_profile { stock_top } else { top };
            cut[setting::STEPDOWN.native] = json!(cut_top - floor);
        }
        let (readouts, over_limit, measured) = if self.use_calculator(operation) {
            data.readouts(&cut, wanted, self.machine)
        } else {
            // Unit conversions of actual inputs, independent of load estimation.
            let rpm = num(&cut, "spindle_rpm")?;
            let feed = num(&cut, "feed_mm_min")?;
            let flutes = tool["flutes"].as_f64().filter(|flutes| *flutes > 0.);
            let mut readouts = json!({
                "recipe": values["recipe"],
                "surfaceSpeed": rpm * std::f64::consts::PI * diameter(tool) / 1000.,
                "chipLoad": flutes.filter(|_| rpm > 0.).map(|z| feed / (rpm * z)),
            });
            if let Some(note) = values["readouts"].get("calculationNote") {
                readouts["calculationNote"] = note.clone();
            }
            (readouts, false, None)
        };
        if let Some(causes) = measured {
            values["causes"] = json!(causes);
        }
        let notes = values["notes"].as_array_mut().expect("cutting data notes");
        let spring_passes = if outside_profile {
            wanted
                .get("spring_passes")
                .or_else(|| wanted.get("springPasses"))
                .unwrap_or(&settings.values["spring_passes"])
        } else {
            &settings.values["spring_passes"]
        };
        if chipwise_feeds::is_plastics(self.job_material)
            && spring_passes.as_f64().is_some_and(|count| count > 0.0)
        {
            notes.push(json!(cutting::PLASTIC_SPRING_PASS_NOTE));
        }
        values["readouts"] = readouts;
        if over_limit {
            values["readouts"]["calculationNote"] =
                json!("The selected engagement or feed exceeds the modeled cutting limits.");
        }
        // Roughing resolves the actual exterior limit after applying picks.
        if vise_limited {
            values["readouts"]["viseLimited"] = json!(true);
            values["readouts"]["fixtureNote"] = json!("Depth limited by vise.");
        }
        let effective = operation_metadata::effective_cut(&cut);
        values["effective"] = effective;
        values["effective"]["tool"] = tool["id"].clone();
        values["params"] = settings.report(&values, wanted);
        if model == CutModel::Roughing
            && let Some(cap) = cut["engagement_cap_mm"].as_f64()
            && values["params"][setting::STEPOVER.native]["value"]
                .as_f64()
                .is_some_and(|step| step > cap + 1e-9)
        {
            let step = &mut values["params"][setting::STEPOVER.native];
            step["limitedToMm"] = json!(cap);
            if limited_by_climb {
                step["limitedBy"] = json!("oneSidedClimb");
            }
        }
        Ok(values)
    }
}

#[cfg(test)]
mod calculation_target_ties {
    use serde_json::json;

    use super::*;

    /// Floors and walls pick the first of near-equal lowest regions, and a
    /// chamfer the last of near-equal widest, as min_by and max_by do on
    /// exact ties; a last-bit difference no longer changes the pick.
    #[test]
    fn near_ties_pick_by_region_order() {
        let floors = [
            json!({"id":"a","floor_z":-5.0}),
            json!({"id":"b","floor_z":-5.0 - 1e-12}),
            json!({"id":"c","floor_z":-4.0}),
        ];
        assert_eq!(floor_calculation_target(&floors).unwrap()["id"], "a");
        let profile =
            profile_calculation_target(&floors, |region| region["floor_z"].as_f64()).unwrap();
        assert_eq!(profile["id"], "a");
        let exact = [
            json!({"id":"a","floor_z":-5.0}),
            json!({"id":"b","floor_z":-5.0}),
        ];
        assert_eq!(floor_calculation_target(&exact).unwrap()["id"], "a");
        let chamfers = [
            json!({"id":"a","modeled":true,"width":0.5}),
            json!({"id":"b","modeled":true,"width":0.5 - 1e-12}),
            json!({"id":"c","modeled":true,"width":0.2}),
        ];
        assert_eq!(
            chamfer_calculation_target(&chamfers, &json!({}), 5.0).unwrap()["id"],
            "b"
        );
    }

    #[test]
    fn grouped_profile_calculation_uses_the_tightest_cutter_limit_and_full_depth() {
        let regions = [
            json!({"floor_z":-5., "top_z":0., "max_tool_diameter":10.}),
            json!({"floor_z":-2., "top_z":1., "max_tool_diameter":3.}),
            json!({"floor_z":-7., "top_z":2., "max_tool_diameter":1., "refusal":"Unreachable"}),
        ];
        let sizing =
            profile_calculation_target(&regions, |region| region["floor_z"].as_f64()).unwrap();
        assert_eq!(
            sizing,
            json!({"floor_z":-5., "top_z":1., "max_tool_diameter":3.})
        );
    }

    /// An 8 mm modeled chamfer wider than every cone leaves the 0.5 mm
    /// deburr its tool; with nothing in reach the widest still sizes it.
    #[test]
    fn a_chamfer_wider_than_every_cone_does_not_size_the_tool() {
        let chamfers = [
            json!({"id":"wide","modeled":true,"width":8.0}),
            json!({"id":"narrow","modeled":false}),
        ];
        let wanted = json!({"width_mm":0.5});
        assert_eq!(
            chamfer_calculation_target(&chamfers, &wanted, 5.0).unwrap()["id"],
            "narrow"
        );
        assert_eq!(
            chamfer_calculation_target(&chamfers, &wanted, 0.1).unwrap()["id"],
            "wide"
        );
    }

    /// Two 8 mm wide pocket floors 45 mm apart share one level (#350): the
    /// floor cutter fits the widest separate floor, not the span across
    /// them. A wide shelf on the same level still takes a wide cutter.
    #[test]
    fn a_flat_finisher_fits_the_widest_separate_floor_on_a_level() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            [
                json!([[x0, y0, -5.], [x1, y0, -5.], [x1, y1, -5.]]),
                json!([[x0, y0, -5.], [x1, y1, -5.], [x0, y1, -5.]]),
            ]
        };
        let level = |patches: &[[Value; 2]]| json!({"flat_levels": [{"z": -5., "triangles": patches.concat(), "enclosed": true}]});
        let data = cutting::default_library();
        let tools = Library::new(&data).unwrap();
        let shapes = CuttingSpec::for_operation(crate::spec::OpKind::FlatFinish).tool_preferences;
        let chosen = |target: &Value| diameter(tools.floor_finisher(target, shapes).unwrap());

        let pockets = [rect(-15., -30.5, 15., -22.5), rect(-15., 22.5, 15., 30.5)];
        let limit = flat_tool_limit(&level(&pockets)).unwrap();
        assert!((limit - 7.94).abs() < 0.01, "{limit}");
        let narrow = chosen(&level(&pockets));
        assert!(narrow <= 7.94, "{narrow} mm cutter in an 8 mm floor");
        // Open steps let the cutter overhang their edges: the span across
        // the level stays the hint.
        let mut open = level(&pockets);
        open["flat_levels"][0]["enclosed"] = json!(false);
        let limit = flat_tool_limit(&open).unwrap();
        assert!((limit - 29.94).abs() < 0.01, "{limit}");

        let mut shelf = pockets.to_vec();
        shelf.push(rect(20., -10., 60., 10.));
        let limit = flat_tool_limit(&level(&shelf)).unwrap();
        assert!((limit - 19.94).abs() < 0.01, "{limit}");
        assert!(chosen(&level(&shelf)) > narrow);
    }
}

#[cfg(test)]
fn blank(bottom: f64) -> Value {
    json!({"stock":{"min":[0.,0.,bottom],"max":[0.,0.,0.]}})
}

#[cfg(test)]
mod bore_tools {
    use super::*;

    #[test]
    fn explicit_hole_processes_constrain_selected_and_automatic_tools() {
        let mut data = cutting::default_library();
        let tools = data["tools"].as_array_mut().unwrap();
        let mut counterbore = tools
            .iter()
            .find(|tool| tool["id"] == "em4")
            .unwrap()
            .clone();
        counterbore["id"] = json!("cb4");
        counterbore["number"] = json!(501);
        counterbore["type"] = json!("counterbore");
        tools.push(counterbore);
        let library = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let select = |operation, diameter, wanted| {
            library.select(
                &operation,
                &json!({"diameter": diameter, "top_z": 0., "bottom_z": -2.}),
                &wanted,
                &blank(-2.),
                cutting::DEFAULT_MATERIAL,
                &machine,
                CoolantMode::Flood,
                0.,
                0.,
            )
        };
        let holes = || Operation::new(OpKind::Holes);
        let native_bore = || Operation::new(OpKind::Bore);
        let native_seat = || Operation::new(OpKind::Counterbore);
        let drill = select(holes(), 4.0, json!({"hole_method":"drill","tool":"em4"}))
            .err()
            .unwrap();
        assert_eq!(
            drill.message(),
            "Tool em4 is configured as “end mill”. Drill requires a cutter of type drill."
        );
        let bore = select(
            holes(),
            3.8,
            json!({"hole_method":"bore","tool":"drill3.8"}),
        )
        .err()
        .unwrap();
        assert_eq!(
            bore.message(),
            "Tool drill3.8 is configured as “drill”. Helical bore requires a cutter of type end mill."
        );
        assert!(select(native_bore(), 4.0, json!({"tool":"em4"})).is_err());
        assert!(select(native_bore(), 4.06, json!({"tool":"em4"})).is_err());
        assert_ne!(
            select(native_bore(), 4.06, json!({})).unwrap().0["id"],
            "em4"
        );
        assert!(select(native_seat(), 4.0, json!({"tool":"em4"})).is_err());
        assert!(select(native_seat(), 4.0, json!({"tool":"cb4"})).is_err());
        assert_eq!(
            select(native_seat(), 4.0, json!({})).unwrap().0["type"],
            "end_mill"
        );
        assert_eq!(
            select(native_bore(), 6.0, json!({"tool":"em4"})).unwrap().1,
            CutKind::Bore
        );
    }

    #[test]
    fn missing_tool_in_one_region_does_not_refuse_a_whole_group() {
        let data = cutting::default_library();
        let tools = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let job = crate::Job::default();
        let context = CutContext {
            calculator: None,
            choose_tools: true,
            tools: &tools,
            job_material: cutting::DEFAULT_MATERIAL,
            machine: &machine,
            rigid_tap: true,
            coolant: PostCoolant::Flood,
            coolant_details: &Value::Null,
            setup: &json!({"stock":{"min":[0.,0.,-10.],"max":[10.,10.,0.]}}),
            stickout_cap: None,
            shortest_stickout: false,
            setup_stickouts: None,
            preferences: &job.prefs,
            finish_tolerance_mm: job.finish_tolerance_mm,
            roughing_full_depth: false,
            facing_handoff: FacingHandoff::default(),
            previous_finish: None,
        };
        let mut op = Operation::new(OpKind::Drilling);
        op.enabled = true;
        let hole = |diameter: f64| json!({"diameter":diameter,"top_z":0.,"bottom_z":-3.});
        let missing = json!({"regions":[hole(0.01),hole(0.02)]});
        assert!(matches!(
            context.update_operation(&mut op, &missing),
            Some(CutDecline::NoTool(_))
        ));
        let mixed = json!({"regions":[hole(0.01),hole(3.8)]});
        let decline = context.update_operation(&mut op, &mixed);
        assert!(decline.is_none(), "{decline:?}");
        assert!(op.regions[0].tool.is_none());
        assert_eq!(op.regions[1].tool.as_deref(), Some("drill3.8"));
    }

    #[test]
    fn a_reaming_pilot_is_a_manual_drill_choice_only() {
        let data = cutting::default_library();
        let library = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let select = |target: Value, wanted: Value| {
            library
                .select(
                    &Operation::new(OpKind::Holes),
                    &target,
                    &wanted,
                    &blank(0.),
                    cutting::DEFAULT_MATERIAL,
                    &machine,
                    CoolantMode::Flood,
                    0.,
                    0.,
                )
                .map(|(tool, _, _)| id(tool))
        };
        let hole = json!({"diameter":4.0});
        let pilot = json!({"hole_method":"drill", "tool":"drill3.8"});
        let auto = select(hole.clone(), json!({"hole_method":"drill"}));
        assert!(matches!(auto, Err(CutDecline::NoTool(_))));
        assert_eq!(library.take_fits(), ["drill3.8"]);
        assert!(matches!(
            select(hole.clone(), json!({"tool":"absent"})),
            Err(CutDecline::NoTool(_))
        ));
        assert_eq!(select(hole.clone(), pilot.clone()).unwrap(), "drill3.8");
        assert!(
            select(
                hole.clone(),
                json!({"hole_method":"drill", "tool":"drill3.3"})
            )
            .is_err()
        );
        assert!(select(hole, json!({"hole_method":"bore", "tool":"drill3.8"})).is_err());
        assert!(
            select(
                json!({"diameter":4., "thread":{"start_diameter":4.}}),
                pilot
            )
            .is_err()
        );
    }

    #[test]
    fn recessed_pilots_include_the_seat_and_stock_below_the_exit() {
        let data = cutting::default_library();
        let library = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let pick = |kind, target: Value, wanted: Value| {
            library
                .select(
                    &Operation::new(kind),
                    &target,
                    &wanted,
                    &blank(-66.),
                    cutting::DEFAULT_MATERIAL,
                    &machine,
                    CoolantMode::Flood,
                    0.,
                    0.,
                )
                .map(|(tool, _, _)| id(tool))
                .unwrap()
        };
        // A 12 mm plate with a 6.5 mm seat and 5 mm of stock below.
        // The Ø4 cutter has 12 mm of flute, the Ø6 has 22 mm.
        let pilot = json!({"diameter":6.6, "top_z":-49., "bore_top_z":-55.5, "bottom_z":-61., "bottom":"through"});
        assert_eq!(pick(OpKind::Holes, pilot.clone(), json!({})), "em6");
        assert_eq!(pick(OpKind::Holes, pilot, json!({"tool":"em4"})), "em4");
        // A Ø2 spot with a 90° tool uses only the first millimetre of
        // its point. A 9 mm flute reaches from stock top to that tip.
        let small = json!({"diameter":2., "top_z":-7.8});
        assert_eq!(pick(OpKind::Spot, small, json!({})), "spot1");
        let spot = json!({"diameter":6.6,"top_z":-55.5});
        assert_eq!(pick(OpKind::Spot, spot.clone(), json!({})), "spot-long");
        assert_eq!(pick(OpKind::Spot, spot, json!({"tool":"spot1"})), "spot1");
        // For an unstepped 8 mm through hole, stock below the exit
        // alone takes the required reach past the Ø4 cutter's 12 mm.
        let mut hole = json!({"diameter":6.6,"top_z":-53., "bottom_z":-61., "bottom":"through"});
        assert_eq!(pick(OpKind::Holes, hole.clone(), json!({})), "em6");
        hole["exit_clear_mm"] = json!(2.);
        assert_eq!(pick(OpKind::Holes, hole, json!({})), "em4");
    }

    /// The default library with Ø10 spot drills of 89.9°, 90° and 120°
    /// points. The 89.9° one comes first among equals.
    fn seat_spots() -> Value {
        let mut data = cutting::default_library();
        let tools = data["tools"].as_array_mut().unwrap();
        let spot = tools
            .iter()
            .find(|tool| tool["id"] == "spot1")
            .unwrap()
            .clone();
        for (name, number, angle) in [
            ("s10x89.9", 500, 89.9),
            ("s10x90", 501, 90.),
            ("s10x120", 502, 120.),
        ] {
            let mut tool = spot.clone();
            tool["id"] = json!(name);
            tool["number"] = json!(number);
            tool["diameter"] = json!(10.);
            tool["point_angle"] = json!(angle);
            tools.push(tool);
        }
        data
    }

    #[test]
    fn a_countersink_spot_takes_only_a_point_of_its_angle_and_width() {
        let data = seat_spots();
        let default = cutting::default_library();
        let narrow = Library::new(&default).unwrap();
        let wide = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let pick = |library: &Library<'_>, target: &Value, wanted: Value| {
            library
                .select(
                    &Operation::new(OpKind::Spot),
                    target,
                    &wanted,
                    &blank(-10.),
                    cutting::DEFAULT_MATERIAL,
                    &machine,
                    CoolantMode::Flood,
                    0.,
                    0.,
                )
                .map(|(tool, _, _)| id(tool).to_string())
        };
        let seat = |diameter: f64, angle: f64| json!({"diameter": diameter, "top_z": 0., "included_angle": angle});
        // A Ø7.5 90° seat: the Ø6 spot drills cannot cut its rim, so
        // nothing is chosen, nothing fits and a pinned one is refused.
        let wide_seat = seat(7.5, 90.);
        let auto = pick(&narrow, &wide_seat, json!({}));
        assert!(matches!(auto, Err(CutDecline::NoTool(_))), "{auto:?}");
        assert!(narrow.take_fits().is_empty());
        let pinned = pick(&narrow, &wide_seat, json!({"tool": "spot1"}));
        assert!(
            matches!(&pinned, Err(CutDecline::CuttingData(m)) if m.contains("Ø7.5")),
            "{pinned:?}"
        );
        // With wider points, only the one of the seat's angle fits: an
        // 89.9° point is another angle, a roundoff difference is not.
        assert_eq!(pick(&wide, &wide_seat, json!({})).unwrap(), "s10x90");
        assert_eq!(wide.take_fits(), ["s10x90"]);
        let pinned = pick(&wide, &wide_seat, json!({"tool": "s10x89.9"}));
        assert!(
            matches!(&pinned, Err(CutDecline::CuttingData(m)) if m.contains("89.9")),
            "{pinned:?}"
        );
        let rounded = json!({"diameter": 10., "point_angle": 90. + 1e-9});
        assert!(seat_fit(&rounded, &wide_seat).is_ok());
        // Below every point's reach, the fallback is the longest point that
        // fits the seat, not the longer Ø6 one.
        wide.take_fits();
        let deep = json!({"diameter": 7.5, "top_z": -8., "included_angle": 90.});
        assert_eq!(pick(&wide, &deep, json!({})).unwrap(), "s10x90");
        assert_eq!(wide.take_fits(), ["s10x90"]);
        assert!(matches!(
            pick(&narrow, &deep, json!({})),
            Err(CutDecline::NoTool(_))
        ));
        let pinned = pick(&wide, &wide_seat, json!({"tool": "s10x120"}));
        assert!(
            matches!(&pinned, Err(CutDecline::CuttingData(m)) if m.contains("120")),
            "{pinned:?}"
        );
        assert_eq!(pick(&wide, &seat(7.5, 120.), json!({})).unwrap(), "s10x120");
        // A seat exactly as wide as the Ø6 points takes them too.
        pick(&narrow, &seat(6., 90.), json!({})).unwrap();
        assert_eq!(narrow.take_fits(), ["spot1", "spot-long"]);
        assert!(pick(&narrow, &seat(6.01, 90.), json!({})).is_err());
        // A plain spot is unchanged: any spot drill, angle aside.
        let plain = json!({"diameter": 7.5, "top_z": 0.});
        assert_eq!(
            pick(&wide, &plain, json!({"tool": "s10x120"})).unwrap(),
            "s10x120"
        );
    }

    #[test]
    fn a_spot_toolpath_offers_only_points_that_fit_every_seat() {
        let data = seat_spots();
        let tools = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let job = crate::Job::default();
        let context = CutContext {
            calculator: None,
            choose_tools: true,
            tools: &tools,
            job_material: cutting::DEFAULT_MATERIAL,
            machine: &machine,
            rigid_tap: true,
            coolant: PostCoolant::Flood,
            coolant_details: &Value::Null,
            setup: &json!({"stock":{"min":[0.,0.,-10.],"max":[10.,10.,0.]}}),
            stickout_cap: None,
            shortest_stickout: false,
            setup_stickouts: None,
            preferences: &job.prefs,
            finish_tolerance_mm: job.finish_tolerance_mm,
            roughing_full_depth: false,
            facing_handoff: FacingHandoff::default(),
            previous_finish: None,
        };
        let seat = json!({"diameter": 7.5, "top_z": 0., "included_angle": 90.});
        let mixed = json!({"regions": [{"diameter": 3.5, "top_z": 0.}, seat.clone()]});
        let mut op = Operation::new(OpKind::Spot);
        op.enabled = true;
        // Each hole takes its own spot, but only the 90° Ø10 point cuts
        // both, so it is the only one offered for the whole toolpath.
        assert!(context.update_operation(&mut op, &mixed).is_none());
        assert_eq!(op.regions[1].tool.as_deref(), Some("s10x90"));
        assert_eq!(op.readouts["toolFits"], json!(["s10x90"]));
        // A picked Ø6 point with typed feeds spots the plain hole only.
        op.overrides
            .insert(setting::TOOL.native.into(), json!("spot1"));
        op.overrides
            .insert(setting::SPINDLE_RPM.native.into(), json!(3000.));
        op.overrides
            .insert(setting::FEED.native.into(), json!(300.));
        assert!(context.update_operation(&mut op, &mixed).is_none());
        assert_eq!(op.regions[0].tool.as_deref(), Some("spot1"));
        assert!(op.regions[1].tool.is_none());
        assert_eq!(op.readouts["toolFits"], json!(["s10x90"]));
        // On the seat alone the pick is refused; the fitting point is offered.
        let decline = context.update_operation(&mut op, &seat);
        assert!(
            matches!(&decline, Some(CutDecline::CuttingData(m)) if m.contains("Ø7.5")),
            "{decline:?}"
        );
        assert_eq!(op.readouts["toolFits"], json!(["s10x90"]));
    }

    #[test]
    fn grouped_bores_size_one_orbit_and_check_each_local_reach() {
        let data = cutting::default_library();
        let tools = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let job = crate::Job::default();
        let context = CutContext {
            calculator: None,
            choose_tools: true,
            tools: &tools,
            job_material: cutting::DEFAULT_MATERIAL,
            machine: &machine,
            rigid_tap: true,
            coolant: PostCoolant::Flood,
            coolant_details: &Value::Null,
            setup: &json!({"stock":{"min":[0.,0.,-16.],"max":[10.,10.,0.]}}),
            stickout_cap: None,
            shortest_stickout: false,
            setup_stickouts: None,
            preferences: &job.prefs,
            finish_tolerance_mm: job.finish_tolerance_mm,
            roughing_full_depth: false,
            facing_handoff: FacingHandoff::default(),
            previous_finish: None,
        };
        // The narrower hole limits the orbit. The wider one requires 11.9
        // mm of flute from its recessed mouth, or 12.1 with breakthrough.
        let holes = json!({"regions":[
            {"diameter":6.6,"top_z":0.,"bottom_z":-4.,"bottom":"through","exit_clear_mm":2.},
            {"diameter":10.,"top_z":-4.1,"bottom_z":-16.,"bottom":"through"}
        ]});
        for (heights, expected) in [
            (json!({}), "em4"),
            (
                json!({"drillTipThroughBottom":true,"breakThroughDepth":0.2}),
                "em6",
            ),
        ] {
            let mut operation = Operation::new(OpKind::Holes);
            operation.enabled = true;
            operation.method = Some("bore".into());
            operation.overrides.insert("heights".into(), heights);
            assert!(context.update_operation(&mut operation, &holes).is_none());
            assert_eq!(operation.calculated.as_ref().unwrap()["tool"], expected);
            assert!(
                operation
                    .regions
                    .iter()
                    .all(|r| r.tool.as_deref() == Some(expected))
            );
        }
    }

    #[test]
    fn a_deep_bore_prefers_a_smaller_mill_with_axial_reach() {
        let mut data = cutting::default_library();
        let tools = data["tools"].as_array_mut().unwrap();
        tools.retain(|tool| tool["id"] == "em6");
        tools[0]["flute_length"] = json!(18.);
        let mut long = tools[0].clone();
        long["id"] = json!("long");
        long["number"] = json!(501);
        long["diameter"] = json!(5.5);
        long["flute_length"] = json!(25.);
        long["stickout"] = json!(30.);
        tools.push(long);
        let library = Library::new(&data).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let choose = |depth: f64, wanted: Value| {
            let (tool, _, _) = library
                .select(
                    &Operation::new(OpKind::Holes),
                    &json!({"diameter":6.6, "top_z":0., "bottom_z":-depth, "bottom":"through"}),
                    &wanted,
                    &blank(-depth),
                    cutting::DEFAULT_MATERIAL,
                    &machine,
                    CoolantMode::Flood,
                    0.,
                    0.,
                )
                .unwrap();
            id(tool)
        };
        assert_eq!(choose(22.5, json!({})), "long");
        assert_eq!(choose(22.5, json!({"tool":"em6"})), "em6");
        // The preferred cutter reaches the exit, but not the requested plane.
        assert_eq!(choose(17.9, json!({})), "em6");
        assert_eq!(
            choose(
                17.9,
                json!({"heights":{"drillTipThroughBottom":true,
            "breakThroughDepth":0.2}})
            ),
            "long"
        );
    }

    #[test]
    fn automatic_bore_tool_leaves_orbit_room_when_a_smaller_mill_reaches() {
        let library = cutting::default_library();
        let library = Library::new(&library).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let tool = |operation_kind: &str, diameter: f64, depth: f64, wanted: Value| {
            let operation = Operation::new(operation_kind.parse().unwrap());
            let geometry = json!({
                "diameter": diameter,
                "top_z": 0.0,
                "bottom_z": -depth,
                "bottom": "flat"
            });
            let (selected, kind, _) = library
                .select(
                    &operation,
                    &geometry,
                    &wanted,
                    &blank(0.),
                    cutting::DEFAULT_MATERIAL,
                    &machine,
                    CoolantMode::Flood,
                    0.0,
                    0.0,
                )
                .unwrap();
            assert_eq!(kind, CutKind::Bore);
            id(selected)
        };

        assert_eq!(tool("counterbore", 15.0, 8.0, json!({})), "em10");
        assert_eq!(tool("holes", 20.0, 8.0, json!({})), "em12");
        assert_eq!(tool("holes", 5.0, 11.0, json!({})), "em4");
        assert_eq!(
            tool("counterbore", 15.0, 8.0, json!({"tool":"em12"})),
            "em12"
        );
    }

    /// A boss 1.5 mm from the wall of a 17 mm deep pocket with R2.5
    /// corners (#350): no cutter fits the gap, and none that fits the
    /// pocket has the stickout to reach the floor from the stock top. The
    /// widest cutter that fits the pocket is chosen, never a longer one
    /// that cannot enter it. A shallow pocket and an open wall keep theirs.
    #[test]
    fn an_island_finish_takes_a_cutter_that_fits_its_pocket_over_one_that_reaches() {
        let library = cutting::default_library();
        let library = Library::new(&library).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let tool = |mut geometry: Value| {
            geometry["wall_bands"] = json!([{"faces":[1]}]);
            let (selected, _, _) = library
                .select(
                    &Operation::new(OpKind::OutsideProfile),
                    &geometry,
                    &json!({}),
                    &blank(-20.),
                    cutting::DEFAULT_MATERIAL,
                    &machine,
                    CoolantMode::Flood,
                    0.0,
                    0.0,
                )
                .unwrap();
            id(selected).to_string()
        };
        let island = |top: f64, floor: f64| {
            json!({"top_z": top, "floor_z": floor, "max_tool_diameter": 1.44,
                "pocket_tool_diameter": 4.94})
        };
        assert_eq!(tool(island(-12., -18.)), "em4");
        assert_eq!(tool(island(0., -4.)), "em4");
        assert_eq!(tool(json!({"top_z": -12., "floor_z": -18.})), "em12");
    }
}

#[cfg(test)]
mod trace_tools {
    use super::*;
    use crate::spec::OpKind;

    fn trace_tool(kind: OpKind, geometry: Value) -> (String, Vec<String>) {
        let library = cutting::default_library();
        let library = Library::new(&library).unwrap();
        let machine = cutting::machine_profile(cutting::DEFAULT_MACHINE).unwrap();
        let operation = Operation::new(kind);
        let (selected, _, _) = library
            .select(
                &operation,
                &geometry,
                &json!({}),
                &blank(0.),
                cutting::DEFAULT_MATERIAL,
                &machine,
                CoolantMode::Flood,
                0.0,
                0.0,
            )
            .unwrap();
        (id(selected).to_string(), library.take_fits())
    }

    #[test]
    fn trace_fits_exclude_ball_mills_even_when_they_fit_the_width() {
        let library = cutting::default_library();
        let tools = library["tools"].as_array().unwrap();
        assert!(
            tools.iter().any(|tool| tool["type"] == "ball_mill"
                && diameter(tool) <= TRACE_DEFAULT_MAX_DIAMETER_MM)
        );
        for kind in [OpKind::Trace, OpKind::WrappedTrace] {
            let (selected, fits) = trace_tool(kind, json!({}));
            assert!(fits.contains(&selected));
            for tool in tools.iter().filter(|t| fits.iter().any(|fit| fit == id(t))) {
                assert_ne!(tool["type"], "ball_mill", "{kind}: {tool}");
            }
        }
    }

    #[test]
    fn an_automatic_trace_takes_an_engraving_size_cutter() {
        let library = cutting::default_library();
        let width = |tool_id: &str| {
            library["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["id"] == tool_id)
                .map(diameter)
                .unwrap()
        };
        let (default, _) = trace_tool(OpKind::Trace, json!({}));
        assert!(
            width(&default) <= TRACE_DEFAULT_MAX_DIAMETER_MM,
            "{default}"
        );
        let (groove, _) = trace_tool(OpKind::Trace, json!({"max_tool_diameter": 6.0}));
        assert!(width(&groove) <= 6.0, "{groove}");
        assert!(width(&groove) >= width(&default), "{groove} {default}");
    }
}

#[cfg(test)]
#[path = "../tests/support/plastic_finish.rs"]
mod plastic_finish;

#[cfg(test)]
#[path = "../tests/support/slow_spindle.rs"]
mod slow_spindle;

#[cfg(test)]
mod shank_tests {
    use crate::{Job, Planner, analyse_step, engine::NextRegistry};

    #[test]
    fn missing_tool_selection_reaches_the_planning_finding() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let job = Job {
            setups: vec![crate::Setup {
                fixture_program: true,
                ..Default::default()
            }],
            ..Job::default()
        };
        let outline = Planner::default()
            .outline(&part, job, &NextRegistry::default())
            .unwrap();
        let facing = outline
            .job
            .operations
            .iter()
            .find(|op| op.kind == crate::spec::OpKind::Facing)
            .unwrap();
        for explicit in [false, true] {
            let mut job = outline.job.clone();
            job.operations.retain(|op| op.id == facing.id);
            if explicit {
                job.operations[0]
                    .overrides
                    .insert("tool".into(), serde_json::json!("absent"));
            } else {
                job.tools.restrict = true;
                job.tools.allowed = vec!["drill3.8".into()];
            }
            let plan = Planner::default()
                .outline(&part, job, NextRegistry::production())
                .unwrap();
            let row = plan
                .operation_outcomes
                .iter()
                .find(|row| row["id"] == facing.id)
                .unwrap();
            assert_eq!(row["status"], "refused", "{row:?}");
            assert_eq!(row["diagnostic"]["code"], "no_tool", "{row:?}");
            assert_eq!(row["diagnostic"]["stage"], "Selection");
            assert_eq!(
                row.planning_finding.as_ref().unwrap().code.as_str(),
                "plan.no_tool"
            );
        }
    }

    /// On the ER11 router, whose collet holds shanks up to 7 mm, the cube's
    /// automatic tools all have shanks it holds, and a picked 12 mm end mill
    /// is refused with the limit (#216).
    #[test]
    fn tools_are_chosen_and_refused_by_the_spindle_shank_limit() {
        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let job = Job {
            machine: "compact-er11-router".into(),
            setups: vec![crate::Setup {
                fixture_program: true,
                ..Default::default()
            }],
            ..Job::default()
        };
        let library = crate::effective_tool_library(&job).unwrap();
        let shank = |id: &str| {
            let tool = library["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["id"] == id)
                .unwrap();
            tool["shank_diameter"]
                .as_f64()
                .unwrap_or_else(|| tool["diameter"].as_f64().unwrap())
        };
        let outline = Planner::default()
            .outline(&part, job, &NextRegistry::default())
            .unwrap();
        let tools: Vec<String> = outline
            .job
            .operations
            .iter()
            .filter_map(|op| op.calculated.as_ref()?["tool"].as_str().map(str::to_owned))
            .collect();
        assert!(!tools.is_empty());
        assert!(tools.iter().all(|id| shank(id) <= 7.), "{tools:?}");
        // A wide shank picked on purpose is refused, naming the limit.
        let wide = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["type"] == "end_mill" && tool["diameter"].as_f64() == Some(12.))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut job = outline.job.clone();
        let op = &mut job.operations[0];
        op.overrides.insert("tool".into(), serde_json::json!(wide));
        let id = op.id.clone();
        let picked = Planner::default()
            .outline(&part, job, NextRegistry::production())
            .unwrap();
        // Its cutting data says why, for the toolpath's refusal.
        let reason = picked
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .and_then(|op| op.calculated.as_ref())
            .map(|calculated| calculated["notes"].to_string())
            .unwrap_or_default();
        assert!(reason.contains("holds up to 7 mm"), "{reason}");
        // The toolpath is refused with that reason, not with the first
        // value its planner would find missing (#231).
        let outcome = picked
            .operation_outcomes
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        let said = format!("{} {}", outcome["status"], outcome["reason"]);
        assert_eq!(outcome["status"], "refused", "{said}");
        assert!(said.contains("holds up to 7 mm"), "{said}");
        assert_eq!(outcome["diagnostic"]["code"], "cutting_data", "{said}");

        // So is any other declined calculation, such as a stickout the tool
        // does not have. A Trace used to answer this one with "Trace
        // requires a finite feed_mm_min".
        let mut job = outline.job.clone();
        job.operations[0]
            .overrides
            .insert("stickout_mm".into(), serde_json::json!(500.0));
        let long = Planner::default()
            .outline(&part, job, NextRegistry::production())
            .unwrap();
        let outcome = long
            .operation_outcomes
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        let said = format!("{} {}", outcome["status"], outcome["reason"]);
        assert_eq!(outcome["status"], "refused", "{said}");
        assert!(
            said.contains("stickout must be positive and at most"),
            "{said}"
        );
    }
}

#[test]
fn single_form_thread_mill_explains_clearance_and_pitch_failures() {
    let mut tool = json!({"type":"thread_mill","thread_form":"single_point","diameter":3.0,"neck_diameter":2.0,"min_pitch_mm":0.5,"max_pitch_mm":1.0});
    let mut target = json!({"start_diameter":4.2,"major":5.0,"pitch":0.8});
    thread_mill_fit(&tool, &target).unwrap();
    target["pitch"] = json!(1.25);
    assert!(
        thread_mill_fit(&tool, &target)
            .unwrap_err()
            .contains("pitch range")
    );
    tool["neck_diameter"] = json!(2.2);
    assert!(
        thread_mill_fit(&tool, &target)
            .unwrap_err()
            .contains("neck")
    );
    tool["diameter"] = json!(4.2);
    assert!(
        thread_mill_fit(&tool, &target)
            .unwrap_err()
            .contains("cutter")
    );
}
