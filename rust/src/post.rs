//! A camlib job -> checked LinuxCNC G-code, in-process.
//!
//! camlib plans and simulates each motion against the stock, with its stock-contact checks. Each
//! motion block written is read back with camlib's own decoder and compared with the planned
//! curve. An arc that cannot be written exactly, or that the machine does not accept, becomes
//! line segments within the chord tolerance. A separate whole-program parser checks the
//! restricted LinuxCNC modal commands emitted here against source event intent. camlib's
//! general intent checker (arbitrary controller syntax/macros) remains Python-only.
use camlib::{
    motion::{Coolant, Curve, Event, Motion, MoveKind, Plane, SpindleDirection, Vec3},
    operation::OperationPlan,
    post_decode::{Config, Decoder, Rule, format_words},
    post_rounding::{RadiusTolerance, circular_words},
    stream::{DEFAULT_FRAME_LIMIT, StreamManifest, StreamProducer},
    stream_verification::Binding,
    verification::Status,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;

const GEOMETRY_TOLERANCE: f64 = 1e-5;
const CHORD_TOLERANCE: f64 = 0.0025;
const ARC_SAMPLES: u32 = 16;
const RADIUS_TOLERANCE: RadiusTolerance = RadiusTolerance { absolute_mm: 0.00127, relative: 0.001 };

fn default_tolerance() -> f64 {
    0.01
}
fn default_true() -> bool {
    true
}

/// The machine block of the tool library, as far as this post needs it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Machine {
    #[serde(default = "default_dialect")]
    pub dialect: String,
    pub decimals: usize,
    #[serde(default = "default_units")]
    pub output_units: String,
    pub max_feed_mm_min: f64,
    pub max_spindle_rpm: f64,
    #[serde(default)]
    pub planes: Vec<String>,
    #[serde(default = "default_true")]
    pub arcs: bool,
    #[serde(default = "default_true")]
    pub helices: bool,
    pub max_sweep_rad: Option<f64>,
    pub max_tool_number: Option<u32>,
    pub max_length_register: Option<u32>,
    #[serde(default = "default_tolerance")]
    pub tolerance_mm: f64,
    #[serde(default = "default_true")]
    pub tool_changes: bool,
    #[serde(default = "default_true")]
    pub flood: bool,
    #[serde(default = "default_true")]
    pub mist: bool,
}
fn default_dialect() -> String { "linuxcnc".into() }
fn default_units() -> String {
    "mm".into()
}

impl Machine {
    pub fn validate(&self) -> Result<(), String> {
        if self.dialect != "linuxcnc" { return Err("only the linuxcnc dialect is supported; PathPilot compatibility is not assumed".into()); }
        if self.output_units != "mm" { return Err("only mm output is supported".into()); }
        if self.decimals > 9 { return Err("machine.decimals must be at most 9".into()); }
        for (name,value) in [("max_feed_mm_min",self.max_feed_mm_min),("max_spindle_rpm",self.max_spindle_rpm),("tolerance_mm",self.tolerance_mm)] {
            if !value.is_finite() || value <= 0. { return Err(format!("machine.{name} must be finite and positive")); }
        }
        if self.max_sweep_rad.is_some_and(|v|!v.is_finite() || v <= 0.) { return Err("machine.max_sweep_rad must be finite and positive".into()); }
        if self.planes.iter().any(|p|!["xy","xz","yz"].contains(&p.as_str())) { return Err("machine.planes must contain only xy, xz or yz".into()); }
        Ok(())
    }
}

/// Why a job did not post, and the operation it stopped at if it had started one.
#[derive(Debug)]
pub struct Failure {
    pub operation: Option<String>,
    pub message: String,
    /// A continuous geometry/stock check report, including object and tool-part
    /// witnesses where a definite obstruction was found.
    pub obstruction: Option<serde_json::Value>,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { operation: None, message, obstruction:None }
    }
}

#[derive(Serialize)]
pub struct OperationRange {
    pub id: String,
    pub start: u64,
    pub end: u64,
    pub uncertain: u64,
    pub uncertain_material: u64,
}

#[derive(Serialize)]
pub struct Program {
    pub nc: String,
    pub operations: Vec<OperationRange>,
    pub motions: u64,
    /// Motions camlib's stock-contact check could not clear.
    pub uncertain: u64,
    pub uncertain_material: u64,
    pub checks: crate::modal::CheckReport,
    pub verification: serde_json::Value,
    /// Bounded examples and counts of opt-in peripheral-to-centerline changes.
    pub motion_feed_adjustments: serde_json::Value,
}

/// Optional provisional display observer on the authoritative serial stock and
/// post loop. A motion has passed its configured continuous checks and block
/// readback when observed; whole-program/modal/material acceptance is still
/// pending. The final task result remains the only export authority.
pub trait PostObserver {
    fn operation_started(&mut self,_id:&str)->Result<(),String>{Ok(())}
    fn motion(&mut self,_motion:&Motion,_status:Option<Status>)->Result<(),String>{Ok(())}
    fn operation_finished(&mut self,_id:&str,_start:u64,_end:u64)->Result<(),String>{Ok(())}
    fn stock_chunk(&mut self,_raw:&[u8],_motion:&Motion,_status:Option<Status>,_check:Option<&[u8]>)->Result<(),String>{Ok(())}
    fn diagnostic(&mut self,_motion:&Motion,_check:&camlib::stream_verification::Check)->Result<(),String>{Ok(())}
    fn material_report(&mut self,_check:&camlib::stream_verification::Check)->Result<(),String>{Ok(())}
}

fn close(a: Vec3, b: Vec3, tolerance: f64) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= tolerance)
}

struct Post {
    machine: Machine,
    decoder: Decoder,
    lines: Vec<String>,
    position: Vec3,
    plane: Plane,
    spindle_on: bool,
    coolant: Coolant,
    expected_modal: Vec<String>,
}

impl Post {
    fn new(machine: Machine, position: Vec3) -> Result<Self, String> {
        machine.validate()?;
        let commands = [
            ("rapid", "G0"), ("linear", "G1"), ("arc_cw", "G2"), ("arc_ccw", "G3"),
            ("plane_xy", "G17"), ("plane_xz", "G18"), ("plane_yz", "G19"),
        ]
        .into_iter()
        .map(|(effect, code)| Rule { effect: effect.into(), code: code.into() })
        .collect();
        let decoder = Decoder::new(Config {
            commands,
            axes: ["X".into(), "Y".into(), "Z".into()],
            centers: ["I".into(), "J".into(), "K".into()],
            feed_word: "F".into(),
            parentheses_comments: true,
            radius_tolerance_mm: RADIUS_TOLERANCE.absolute_mm,
            radius_relative_tolerance: RADIUS_TOLERANCE.relative,
        })?;
        let lines = ["G21", "G90", "G91.1", "G17", "G94", "G97", "G40", "G49", "G80", "G92.1", "G61.1", "M5", "M9"]
            .map(String::from)
            .to_vec();
        Ok(Self { machine, decoder, lines, position, plane: Plane::Xy, spindle_on: false, coolant: Coolant::Off,
            expected_modal: vec!["plane:xy".into(),"length:off".into(),"spindle:off".into(),"coolant:off".into()] })
    }

    fn words(&self, addresses: &str, values: &[f64]) -> Result<Vec<String>, String> {
        format_words(addresses, values, 1., self.machine.decimals)
    }

    fn event(&mut self, event: &Event) -> Result<(), String> {
        match event {
            Event::Motion { motion } => self.motion(motion)?,
            Event::ToolChange { number, length_register, position_after_mm, .. } => {
                if !self.machine.tool_changes { return Err("machine does not support tool changes".into()); }
                if *number == 0 || *length_register == 0 { return Err("tool and length register numbers must be positive".into()); }
                if self.machine.max_tool_number.is_some_and(|m| *number > m) {
                    return Err(format!("tool number {number} is above the machine's limit"));
                }
                if self.machine.max_length_register.is_some_and(|m| *length_register > m) {
                    return Err(format!("length register {length_register} is above the machine's limit"));
                }
                self.lines.push(format!("T{number}"));
                self.lines.push("M6".into());
                self.lines.push(format!("G43 H{length_register}"));
                self.expected_modal.extend([format!("tool:{number}"),format!("length:{length_register}")]);
                self.position = *position_after_mm;
            }
            Event::Spindle { rpm, direction } => {
                if !rpm.is_finite() || *rpm < 0. || *rpm > self.machine.max_spindle_rpm {
                    return Err(format!("spindle speed {rpm} is above the machine's limit"));
                }
                if *rpm == 0. {
                    self.lines.push("M5".into());
                    self.expected_modal.push("spindle:off".into());
                } else {
                    let code = if *direction == SpindleDirection::Cw { "M3" } else { "M4" };
                    self.lines.push(format!("{code} {}", self.words("S", &[*rpm])?.join(" ")));
                    let rounded: f64 = format!("{:.*}",self.machine.decimals,rpm).parse().map_err(|_|"invalid spindle value")?;
                    if (rounded-rpm).abs() > 0.5*10f64.powi(-(self.machine.decimals as i32)) + 1e-9 { return Err("spindle rounding exceeds precision".into()); }
                    self.expected_modal.push(format!("spindle:{}:{rounded}",if *direction == SpindleDirection::Cw {"cw"}else{"ccw"}));
                }
                self.spindle_on = *rpm != 0.;
            }
            Event::Coolant { mode } => {
                if (*mode == Coolant::Flood && !self.machine.flood) || (*mode == Coolant::Mist && !self.machine.mist) { return Err("requested coolant is unsupported by the machine".into()); }
                if *mode == Coolant::Off || (self.coolant != Coolant::Off && self.coolant != *mode) {
                    self.lines.push("M9".into());
                    self.expected_modal.push("coolant:off".into());
                }
                match mode {
                    Coolant::Flood => { self.lines.push("M8".into()); self.expected_modal.push("coolant:flood".into()); },
                    Coolant::Mist => { self.lines.push("M7".into()); self.expected_modal.push("coolant:mist".into()); },
                    Coolant::Off => {}
                }
                self.coolant = *mode;
            }
            Event::WorkOffset { number } => {
                if !(1..=6).contains(number) {
                    return Err(format!("work offset {number} is not G54 to G59"));
                }
                self.lines.push(format!("G{}", 53 + u32::from(*number)));
                self.expected_modal.push(format!("offset:{number}"));
            }
            // The moves stay authoritative; this post writes them, not a canned cycle.
            Event::Cycle { .. } => {}
            other => return Err(format!("event not supported by this post: {other:?}")),
        }
        Ok(())
    }

    fn motion(&mut self, motion: &Motion) -> Result<(), String> {
        if motion.feed_mm_min.is_some_and(|feed| !feed.is_finite() || feed <= 0. || feed > self.machine.max_feed_mm_min) {
            return Err(format!("feed {} is above the machine's limit", motion.feed_mm_min.unwrap_or(0.)));
        }
        match &motion.curve {
            Curve::Line { start, end } => self.line(motion, *start, *end),
            Curve::Arc { plane, sweep_rad, .. } | Curve::Helix { plane, sweep_rad, .. } => {
                let helix = matches!(motion.curve, Curve::Helix { .. });
                let name = match plane {
                    Plane::Xy => "xy",
                    Plane::Xz => "xz",
                    Plane::Yz => "yz",
                };
                let accepted = self.machine.arcs
                    && (!helix || self.machine.helices)
                    && (self.machine.planes.is_empty() || self.machine.planes.iter().any(|p| p == name))
                    && self.machine.max_sweep_rad.is_none_or(|m| sweep_rad.abs() <= m);
                let words = circular_words(&motion.curve, self.position, 1., self.machine.decimals, GEOMETRY_TOLERANCE, self.machine.tolerance_mm, RADIUS_TOLERANCE);
                match (accepted, words) {
                    (true, Ok((end, offsets))) => self.arc(motion, *plane, *sweep_rad, helix, end, offsets),
                    _ => self.lowered(motion),
                }
            }
        }
    }

    /// Writes one motion block, reads it back and returns the words' decoded curve.
    fn write(&mut self, code: &str, addresses: &str, values: &[f64], plane: Option<Plane>) -> Result<Option<Curve>, String> {
        let text = format!("{code} {}", self.words(addresses, values)?.join(" "));
        let decoded = self.decoder.decode(&text, self.position, Some(1.), plane)?;
        self.lines.push(text);
        let Some(decoded) = decoded else { return Ok(None) };
        self.position = decoded.curve.end();
        Ok(Some(decoded.curve))
    }

    fn line(&mut self, motion: &Motion, start: Vec3, end: Vec3) -> Result<(), String> {
        let code = if matches!(motion.kind, MoveKind::Rapid) && motion.feed_mm_min.is_none() { "G0" } else { "G1" };
        // A straight vertical move keeps the controller's current XY (an arc's representable end
        // may differ by a word); writing the source XY would add a sideways step.
        let vertical = start[0] == end[0] && start[1] == end[1];
        let keep = vertical && (0..2).all(|k| (self.position[k] - end[k]).abs() <= self.machine.tolerance_mm / 2.);
        let target = if keep { [self.position[0], self.position[1], end[2]] } else { end };
        self.write_line(code, target, motion.feed_mm_min, end)
    }

    fn write_line(&mut self, code: &str, target: Vec3, feed: Option<f64>, planned: Vec3) -> Result<(), String> {
        let mut values = target.to_vec();
        let mut addresses = String::from("XYZ");
        if let Some(feed) = feed {
            addresses.push('F');
            values.push(feed);
        }
        let before = self.position;
        let plane = Some(self.plane);
        let curve = self.write(code, &addresses, &values, plane)?;
        // A block that moves nothing at this precision decodes to no move, and is still planned
        // from where the tool is.
        let reached = curve.map_or(before, |c| c.end());
        if !close(reached, planned, self.machine.tolerance_mm) {
            return Err(format!("posted block ends at {reached:?}, planned {planned:?}"));
        }
        Ok(())
    }

    fn arc(&mut self, motion: &Motion, plane: Plane, sweep: f64, helix: bool, end: Vec3, offsets: Vec3) -> Result<(), String> {
        let (name, (u, v, axis)) = match plane {
            Plane::Xy => ("G17", (0, 1, 2)),
            Plane::Xz => ("G18", (2, 0, 1)),
            Plane::Yz => ("G19", (1, 2, 0)),
        };
        self.lines.push(name.into());
        self.expected_modal.push(format!("plane:{}",match plane {Plane::Xy=>"xy",Plane::Xz=>"xz",Plane::Yz=>"yz"}));
        self.plane = plane;
        let code = if sweep > 0. { "G3" } else { "G2" };
        let (mut addresses, mut values) = (String::new(), vec![]);
        for (i, letter) in ['X', 'Y', 'Z'].into_iter().enumerate() {
            if helix || i != axis {
                addresses.push(letter);
                values.push(end[i]);
            }
        }
        for k in [u, v] {
            addresses.push(['I', 'J', 'K'][k]);
            values.push(offsets[k]);
        }
        if let Some(feed) = motion.feed_mm_min {
            addresses.push('F');
            values.push(feed);
        }
        let curve = self.write(code, &addresses, &values, Some(plane))?.ok_or("an arc block decoded to no move")?;
        // Rounding moves a small arc's centre and sweep further than its path, so compare paths.
        let tolerance = self.machine.tolerance_mm;
        let (planned, posted) = (motion.curve.prepare(GEOMETRY_TOLERANCE)?, curve.prepare(tolerance)?);
        for i in 0..=ARC_SAMPLES {
            let fraction = f64::from(i) / f64::from(ARC_SAMPLES);
            if !close(posted.position(fraction)?, planned.position(fraction)?, tolerance) {
                return Err(format!("posted arc strays from the plan on the way to {:?}", motion.curve.end()));
            }
        }
        Ok(())
    }

    /// An arc as line segments within the chord tolerance.
    fn lowered(&mut self, motion: &Motion) -> Result<(), String> {
        let prepared = motion.curve.prepare(GEOMETRY_TOLERANCE)?;
        let (center, sweep, plane) = match &motion.curve {
            Curve::Arc { center, sweep_rad, plane, .. } | Curve::Helix { center, sweep_rad, plane, .. } => (*center, *sweep_rad, *plane),
            Curve::Line { .. } => return Err("not an arc".into()),
        };
        let (u, v) = match plane {
            Plane::Xy => (0, 1),
            Plane::Xz => (2, 0),
            Plane::Yz => (1, 2),
        };
        let start = motion.curve.start();
        let radius = (start[u] - center[u]).hypot(start[v] - center[v]);
        let step = 2. * (1. - (CHORD_TOLERANCE / radius).min(1.)).acos();
        let count = (sweep.abs() / step.max(1e-3)).ceil().max(1.) as usize;
        for i in 1..=count {
            let planned = prepared.position(i as f64 / count as f64)?;
            self.write_line("G1", planned, motion.feed_mm_min, planned)?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(String,crate::modal::CheckReport),String> {
        if self.spindle_on {
            self.lines.push("M5".into());
            self.expected_modal.push("spindle:off".into());
        }
        if self.coolant != Coolant::Off {
            self.lines.push("M9".into());
            self.expected_modal.push("coolant:off".into());
        }
        self.lines.push("G49".into());
        self.expected_modal.push("length:off".into());
        self.lines.push("M2".into());
        let nc = self.lines.join("\n") + "\n";
        let checks = crate::modal::check_against_intent(&nc,&self.machine,&self.expected_modal)?;
        Ok((nc,checks))
    }
}

type Modal = (u8, (String, u32, u32), (u64, SpindleDirection), Coolant);

/// A stop of spindle and coolant: held back in case the next operation carries straight on.
fn is_stop(events: &[Event]) -> bool {
    events.len() == 2
        && events.iter().any(|e| matches!(e, Event::Spindle { rpm, .. } if *rpm == 0.))
        && events.iter().any(|e| matches!(e, Event::Coolant { mode: Coolant::Off }))
}

fn begin_modal(events: &[Event]) -> Option<(Modal, Vec3)> {
    if events.len() != 4 {
        return None;
    }
    let (mut offset, mut tool, mut spindle, mut coolant) = (None, None, None, None);
    for e in events {
        match e {
            Event::WorkOffset { number } => offset = Some(*number),
            Event::ToolChange { tool: t, number, length_register, position_after_mm } => {
                tool = Some(((t.clone(), *number, *length_register), *position_after_mm));
            }
            Event::Spindle { rpm, direction } if *rpm != 0. => spindle = Some((rpm.to_bits(), *direction)),
            Event::Coolant { mode } => coolant = Some(*mode),
            _ => return None,
        }
    }
    let (assignment, pose) = tool?;
    Some(((offset?, assignment, spindle?, coolant?), pose))
}

fn material_policy(check:&camlib::stream_verification::Check)->Result<bool,String> {
    use camlib::{stream_verification::Check,material::Assessment};
    let Check::Material{report,..}=check else{return Err("expected a material verification report".into());};
    match report.gouge.assessment {
        Assessment::DefiniteExcess=>Err(format!("material verification found definite target gouging in {}",report.target_id)),
        Assessment::PossibleExcess|Assessment::Incomplete=>Ok(true),
        Assessment::WithinTolerance=>Ok(!report.complete),
    }
}

/// Plans, simulates, checks and posts one job. A definite stock-contact violation refuses the
/// program; motions the check could not clear are counted.
pub fn post(manifest_json: &str, machine: Machine) -> Result<Program, Failure> {
    post_observed(manifest_json,machine,None)
}

pub fn post_observed(manifest_json:&str,machine:Machine,observer:Option<&mut dyn PostObserver>)->Result<Program,Failure> {
    post_observed_with_cutting(manifest_json,machine,&serde_json::Value::Null,observer)
}

pub fn post_observed_with_cutting(manifest_json:&str,machine:Machine,cutting_data:&serde_json::Value,mut observer:Option<&mut dyn PostObserver>)->Result<Program,Failure> {
    let manifest: StreamManifest = serde_json::from_str(manifest_json).map_err(|e| e.to_string())?;
    let feed_policies=crate::motion_feed::policies(cutting_data)?;
    for id in feed_policies.keys() {
        if !manifest.operations.iter().any(|operation|operation.id()==id && matches!(operation,camlib::pocket::Operation::Bore(_))) {
            return Err(format!("motion feed policy has no matching bore operation {id}").into());
        }
    }
    let binding = Binding::new(&manifest)?;
    let mut producer = StreamProducer::new(manifest.clone())?;
    let cancel = AtomicBool::new(false);
    let mut post = Post::new(machine, manifest.initial_position_mm)?;
    let mut operations = vec![];
    let mut uncertain = 0;
    let mut held: Option<Vec<Event>> = None;
    let mut modal: Option<Modal> = None;
    let mut active_tool: Option<(String, u32, u32)> = None;
    let mut position = manifest.initial_position_mm;
    let mut active: Option<&str> = None;
    let mut clear_checks=0u64;
    let mut uncertain_reports=vec![];
    let mut material_reports=vec![];
    let mut uncertain_material=0u64;
    let mut feed_adjustments=serde_json::Map::<String,serde_json::Value>::new();

    for operation in &manifest.operations {
        let mut obstruction=None;
        let mut one = || -> Result<(), String> {
            let uncertain_before = uncertain;
            let uncertain_material_before=uncertain_material;
            if active != Some(operation.tool()) {
                producer.change_tool(operation.tool())?;
                active = Some(operation.tool());
            }
            let tool = manifest.tools.iter().find(|t| t.id == operation.tool()).ok_or("operation tool missing")?;
            let feed_policy=feed_policies.get(operation.id());
            let actual_diameter=if feed_policy.is_some(){tool.prepare()?.cutter().definition().diameter_mm}else{0.};
            let mut plan = OperationPlan::prepare_with_stock(
                operation.clone(),
                tool,
                producer.stock()?,
                producer.position(),
                producer.completed().checked_add(1).ok_or("motion ID overflow")?,
                &cancel,
            )?;
            let start = producer.completed();
            if let Some(observer)=observer.as_deref_mut(){observer.operation_started(operation.id())?;}

            // An operation continuing with the same tool, spindle, coolant and offset drops the
            // previous stop and its own restart; otherwise every stop and start stays. A tool
            // assignment that repeats the current one without moving the tool is dropped.
            let begin = plan.prefix_events();
            let parsed = begin_modal(&begin);
            let previous = held.take();
            let continues = match (&previous, &parsed) {
                (Some(_), Some((m, pose))) => modal.as_ref() == Some(m) && active_tool.as_ref() == Some(&m.1) && *pose == position,
                _ => false,
            };
            if !continues {
                modal = parsed.map(|(m, _)| m);
                for event in previous.iter().flatten().chain(begin.iter()) {
                    if let Event::ToolChange { tool, number, length_register, position_after_mm } = event {
                        let assignment = (tool.clone(), *number, *length_register);
                        let repeat = active_tool.as_ref() == Some(&assignment) && *position_after_mm == position;
                        active_tool = Some(assignment);
                        position = *position_after_mm;
                        if repeat {
                            continue;
                        }
                    }
                    post.event(event)?;
                }
            }
            for event in plan.take_events() {
                post.event(&event)?;
            }
            let guard = camlib::limits::LinkGuard::new(operation.limits(), tool, manifest.sweep.tolerance_mm)?;
            while let Some(motion) = plan.next_motion_with_stock(producer.stock()?, &cancel)? {
                let mut motion = manifest.retract_policy(motion, producer.stock()?, operation.declares_retract_feed());
                if let Some(policy)=feed_policy {
                    if let Some(change)=crate::motion_feed::apply(policy,&mut motion,actual_diameter,post.machine.max_feed_mm_min)? {
                        let row=feed_adjustments.entry(operation.id().to_string()).or_insert_with(||serde_json::json!({"operationId":operation.id(),"owner":"chipwise-post","inputReference":"peripheral_contour_xy","outputReference":"tool_center_3d","convertedMotions":0,"examples":[]}));
                        row["convertedMotions"]=serde_json::json!(row["convertedMotions"].as_u64().unwrap_or(0)+1);
                        let examples=row["examples"].as_array_mut().ok_or("bad feed adjustment report")?;
                        if examples.len()<8 {examples.push(change);}
                    }
                }
                if let Some(g) = &guard {
                    g.check(&motion)?;
                }
                let (chunk, check) = producer.push_checked_motion(motion.clone(), DEFAULT_FRAME_LIMIT, &cancel)?;
                let mut checked_status=None;
                if let Some(raw) = &check {
                    let record=binding.decode(raw, producer.completed(), Some(&motion))?;
                    checked_status=record.check.motion_status();
                    if matches!(checked_status,Some(Status::Violation|Status::Uncertain)) {if let Some(observer)=observer.as_deref_mut(){observer.diagnostic(&motion,&record.check)?;}}
                    match checked_status {
                        Some(Status::Violation) => {
                            obstruction=Some(serde_json::to_value(&record.check).map_err(|e|e.to_string())?);
                            return Err(format!("camlib's continuous geometry/stock check found a violation in {} at motion {}", operation.id(), motion.id));
                        }
                        Some(Status::Uncertain) => {uncertain += 1;if uncertain_reports.len()<128 {uncertain_reports.push(serde_json::to_value(&record.check).map_err(|e|e.to_string())?);}},
                        Some(Status::Clear) => clear_checks+=1,
                        _=>{}
                    }
                }
                position = motion.curve.end();
                post.motion(&motion)?;
                if let Some(observer)=observer.as_deref_mut(){observer.stock_chunk(&chunk,&motion,checked_status,check.as_deref())?;observer.motion(&motion,checked_status)?;}
                for event in plan.take_events() {
                    post.event(&event)?;
                }
            }
            plan.finish_report(&cancel)?;
            if let Some(started)=producer.start_material_verification(Some(operation.id()))? {
                binding.decode(&started,producer.completed(),None)?;
                let raw=producer.finish_material_verification(&cancel)?;
                let check=binding.decode(&raw,producer.completed(),None)?.check;
                if let Some(observer)=observer.as_deref_mut(){observer.material_report(&check)?;}
                let encoded=serde_json::to_value(&check).map_err(|e|e.to_string())?;
                match material_policy(&check) {Ok(true)=>uncertain_material+=1,Ok(false)=>{},Err(error)=>{obstruction=Some(encoded);return Err(error);}}
                material_reports.push(encoded);
            }
            operations.push(OperationRange { id: operation.id().to_string(), start, end: producer.completed(), uncertain:uncertain-uncertain_before, uncertain_material:uncertain_material-uncertain_material_before });
            let end = plan.suffix_events();
            if is_stop(&end) {
                held = Some(end);
            } else {
                for event in &end {
                    post.event(event)?;
                }
            }
            if let Some(observer)=observer.as_deref_mut(){observer.operation_finished(operation.id(),start,producer.completed())?;}
            Ok(())
        };
        one().map_err(|message| Failure { operation: Some(operation.id().to_string()), message, obstruction })?;
    }
    for event in held.iter().flatten() {
        post.event(event).map_err(Failure::from)?;
    }
    if let Some(started)=producer.start_material_verification(None)? {
        binding.decode(&started,producer.completed(),None)?;
        let raw=producer.finish_material_verification(&cancel)?;
        let check=binding.decode(&raw,producer.completed(),None)?.check;
        if let Some(observer)=observer.as_deref_mut(){observer.material_report(&check).map_err(Failure::from)?;}
        let encoded=serde_json::to_value(&check).map_err(|e|e.to_string())?;
        match material_policy(&check) {
            Ok(true)=>uncertain_material+=1,Ok(false)=>{},
            Err(message)=>return Err(Failure{operation:None,message,obstruction:Some(encoded)}),
        }
        material_reports.push(encoded);
    }
    producer.finish(DEFAULT_FRAME_LIMIT)?;
    let (nc,checks) = post.finish()?;
    let fixture_bodies=manifest.verification.as_ref().and_then(|v|v.scene.as_ref()).map_or(0,|scene|scene.scene.bodies.len());
    let verification=serde_json::json!({"fixtureBodies":fixture_bodies,"clearMotions":clear_checks,"uncertainMotions":uncertain,"uncertainReports":uncertain_reports,
        "uncertainReportsTruncated":uncertain>128,"uncertainMaterialReports":uncertain_material,"materialReports":material_reports,"remainingMaterial":if manifest.verification.as_ref().is_some_and(|v|!v.material.is_empty()){"configured_reports"}else{"not_configured"},
        "scope":"continuous declared prism/full tool assembly and evolving stock; controller tool-change trajectory and physical setup are not verified"});
    Ok(Program { motions: producer.completed(), nc, operations, uncertain, uncertain_material, checks, verification, motion_feed_adjustments:serde_json::Value::Array(feed_adjustments.into_values().collect()) })
}
