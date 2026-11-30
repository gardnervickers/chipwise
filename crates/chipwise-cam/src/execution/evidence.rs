//! Setup header comments backed by checked operations and their selected tools.
use camlib::{
    contour::Boundaries,
    motion::{Motion, MoveKind},
    pocket::Operation,
    stream::StreamManifest,
    tool::CutterShape,
};
use chipwise_post::PostCoolant;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(crate) struct Evidence<'a> {
    pub material: &'a str,
    pub coolant: PostCoolant,
    pub stock_result: Option<&'a str>,
    pub calculated: &'a HashMap<String, Value>,
    pub finish_tolerance_mm: f64,
}

pub(super) struct Header<'a> {
    evidence: Evidence<'a>,
    manifest: &'a StreamManifest,
    tools: HashSet<u64>,
    lines: Vec<String>,
    faced: bool,
    faced_allowance: bool,
    rough_floor: Option<f64>,
    profiled: bool,
}

impl<'a> Header<'a> {
    pub(super) fn new(evidence: Evidence<'a>, manifest: &'a StreamManifest) -> Self {
        Self {
            evidence,
            manifest,
            tools: HashSet::new(),
            lines: Vec::new(),
            faced: false,
            faced_allowance: false,
            rough_floor: None,
            profiled: false,
        }
    }

    pub(super) fn checked_cut(
        &mut self,
        operation: &Operation,
        source: &Value,
        motions: &[Motion],
        suggested: bool,
    ) {
        if !motions.iter().any(|motion| !motion.kind.is_rapid()) {
            return;
        }
        let at_depth = |z: f64| {
            motions.iter().any(|motion| {
                motion.kind == MoveKind::Cut && (motion.curve.end()[2] - z).abs() < 1e-6
            })
        };
        let id = operation.id();
        let values = self.evidence.calculated.get(id).unwrap_or(&Value::Null);
        if suggested
            && source.pointer("/limits/avoid").is_none()
            && values.pointer("/fixtureParams/floor_z_mm/note").is_none()
        {
            match operation {
                Operation::Facing(op) if at_depth(op.floor_z_mm) => {
                    if let Some(target) = values["floor_z_mm"].as_f64() {
                        self.faced |= (target - op.floor_z_mm).abs() < 1e-6;
                        self.faced_allowance |= op.floor_z_mm > target + 1e-6;
                    }
                }
                Operation::Trace(op)
                    if self.faced_allowance
                        && values["finishes_stock_top"] == true
                        && at_depth(op.depth_z_mm) =>
                {
                    self.faced = true;
                }
                Operation::Roughing(op) => self.rough_floor = Some(op.floor_z_mm),
                Operation::Contour(op)
                    if op.boundaries == Boundaries::Outer
                        && op.tabs.is_none()
                        && at_depth(op.floor_z_mm + op.bottom_allowance_mm)
                        && (op.allow_breakthrough_mm > op.bottom_allowance_mm
                            || self
                                .rough_floor
                                .is_some_and(|floor| floor <= op.floor_z_mm + 1e-6)) =>
                {
                    self.profiled = true;
                }
                _ => {}
            }
        }

        let (Some(number), Some(rpm), Some(feed), Some(tool)) = (
            source["tool_number"].as_u64(),
            source["spindle_rpm"].as_f64(),
            source["feed_mm_min"]
                .as_f64()
                .or_else(|| values["effective"]["feed_mm_min"].as_f64()),
            self.manifest
                .tools
                .iter()
                .find(|tool| tool.id == operation.tool()),
        ) else {
            return;
        };
        if self.tools.insert(number) {
            let cutter = &tool.cutter;
            let kind = match values["tool_kind"].as_str() {
                Some("end_mill") => "flat end mill",
                Some("ball_mill") => "ball end mill",
                Some("bull_mill") => "bull nose end mill",
                Some("face_mill") => "face mill",
                Some("spot_drill") => "spot drill",
                Some("drill") => "drill",
                Some("tap") => "tap",
                Some("thread_mill") => "thread mill",
                Some("chamfer_mill") => "chamfer mill",
                _ => "cutter",
            };
            let angle = match cutter.shape {
                CutterShape::Drill { point_angle_rad } => {
                    format!(" {:.1} deg", point_angle_rad.to_degrees())
                }
                CutterShape::Chamfer {
                    included_angle_rad, ..
                } => {
                    format!(" {:.1} deg", included_angle_rad.to_degrees())
                }
                _ => String::new(),
            };
            let description = if let (Some(tap), Some(major)) = (
                values["tap_designation"].as_str(),
                values["tap_major_diameter_mm"].as_f64(),
            ) {
                format!("D{major} mm {tap} tap")
            } else {
                format!("D{} mm {}-flute {kind}{angle}", cutter.diameter_mm, cutter.flutes)
            };
            self.lines.push(format!(
                "T{number} {description} - stickout {} mm",
                tool.stickout_mm,
            ));
        }
        self.lines.push(format!(
            "Cut {id} - T{number} {rpm:.4} rpm - feed {feed:.4} mm/min"
        ));
        if let Some(chip) = values["readouts"]["chipLoad"].as_f64() {
            let unit = if matches!(
                operation,
                Operation::Drilling(_) | Operation::Tapping(_) | Operation::Reaming(_)
            ) {
                "mm/rev"
            } else {
                "mm/tooth"
            };
            self.lines.push(format!(
                "Cut {id} - T{number} modeled chipload {chip:.5} {unit}"
            ));
        }
        if values["cycle"] == "G81" && values["dwell"].as_f64() == Some(0.) {
            self.lines.push(format!("Cut {id} - no-dwell drill cycle"));
        }
        if values["finish_stepdown_mode"] == "full"
            && values["passes"].as_u64() == Some(1)
            && values["spring_passes"].as_u64() == Some(0)
        {
            self.lines.push(format!(
                "Cut {id} - single full-depth finish pass - 0 spring passes"
            ));
        }
    }

    pub(super) fn comments(self) -> Vec<String> {
        let coolant = match self.evidence.coolant {
            PostCoolant::Flood => "flood",
            PostCoolant::Mist => "mist",
            PostCoolant::Air => "air",
            PostCoolant::Off => "off",
        };
        let mut header = vec![
            format!("Material - {}", self.evidence.material),
            format!("Planned coolant - {coolant}"),
        ];
        if let Some(stock) = self
            .evidence
            .stock_result
            .filter(|_| self.faced && self.profiled)
        {
            header.push(
                "Stock allowance scheduled in checked facing, roughing and outside contour".into(),
            );
            header.push(stock.into());
        }
        header.extend(self.lines);
        header
    }
}
