use crate::{
    tool_fits_machine_with_holder, validate, validate_holder, validate_machine, Error, Library,
    Machine, Result, Severity, Tool, ToolKind, SCHEMA_VERSION,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const DEFAULT_REACH_MARGIN_MM: f64 = 0.25;
pub const HOLE_DIAMETER_TOLERANCE_MM: f64 = 0.05;
pub const THREAD_PITCH_TOLERANCE_MM: f64 = 0.01;
pub const CHAMFER_ANGLE_TOLERANCE_DEG: f64 = 1.0;
const HOLDER_DIAMETER_CLEARANCE_MM: f64 = 0.1;
const UNVERIFIED_REACH_SCORE_PENALTY: f64 = 3.0;
const EPSILON: f64 = 1e-9;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeatureQuery {
    #[serde(flatten)]
    pub feature: Feature,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_rpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach_margin: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Feature {
    Hole {
        diameter: f64,
        depth: f64,
        through: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<Thread>,
    },
    Pocket {
        min_corner_radius: f64,
        depth: f64,
        floor_width: f64,
    },
    Slot {
        width: f64,
        depth: f64,
    },
    Shoulder {
        depth: f64,
        wall_height: f64,
    },
    Chamfer {
        width: f64,
        angle: f64,
    },
    Freeform {
        min_concave_radius: f64,
        depth: f64,
    },
    Face {
        area: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub size: String,
    pub pitch: f64,
}

impl FeatureQuery {
    pub fn validate(&self) -> Result<()> {
        let fields: &[(&str, f64)] = match &self.feature {
            Feature::Hole {
                diameter,
                depth,
                thread,
                ..
            } => {
                if let Some(thread) = thread {
                    if thread.size.trim().is_empty() {
                        return Err(Error::Invalid("Enter the nominal thread size.".to_owned()));
                    }
                    positive_feature("thread pitch", thread.pitch)?;
                }
                &[("hole diameter", *diameter), ("hole depth", *depth)]
            }
            Feature::Pocket {
                min_corner_radius,
                depth,
                floor_width,
            } => &[
                ("minimum pocket corner radius", *min_corner_radius),
                ("pocket depth", *depth),
                ("pocket floor width", *floor_width),
            ],
            Feature::Slot { width, depth } => &[("slot width", *width), ("slot depth", *depth)],
            Feature::Shoulder { depth, wall_height } => &[
                ("shoulder depth", *depth),
                ("shoulder wall height", *wall_height),
            ],
            Feature::Chamfer { width, angle } => {
                if !angle.is_finite() || *angle <= 0.0 || *angle >= 180.0 {
                    return Err(Error::Invalid(
                        "Enter a chamfer included angle between 0 and 180 degrees.".to_owned(),
                    ));
                }
                &[("chamfer width", *width)]
            }
            Feature::Freeform {
                min_concave_radius,
                depth,
            } => &[
                ("minimum concave radius", *min_concave_radius),
                ("freeform depth", *depth),
            ],
            Feature::Face { area } => &[("face area", *area)],
        };
        for &(field, value) in fields {
            positive_feature(field, value)?;
        }
        if let Some(rpm) = self.min_rpm {
            positive_feature("minimum cutting speed in RPM", rpm)?;
        }
        if self
            .reach_margin
            .is_some_and(|margin| !margin.is_finite() || margin < 0.0)
        {
            return Err(Error::Invalid(
                "Reach margin must be zero or greater.".to_owned(),
            ));
        }
        Ok(())
    }
}

fn positive_feature(field: &str, value: f64) -> Result<()> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "The {field} must be greater than zero."
        )))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QueryReport {
    pub candidates: Vec<Candidate>,
    pub rejections: Vec<Rejection>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub tool_id: String,
    pub score: f64,
    pub reasons: Vec<String>,
    pub limits: CandidateLimits,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CandidateLimits {
    pub diameter: f64,
    pub stickout: Option<f64>,
    pub stickout_is_estimate: bool,
    pub required_depth: f64,
    pub max_reachable_depth: Option<f64>,
    pub reach_warning: Option<String>,
    pub effective_cutting_length: Option<f64>,
    pub min_rpm: Option<f64>,
    pub max_rpm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rejection {
    pub tool_id: String,
    pub reasons: Vec<String>,
}

pub fn candidates(
    library: &Library,
    query: &FeatureQuery,
    machine: Option<&Machine>,
) -> QueryReport {
    let mut report = QueryReport::default();
    let mut global_errors = Vec::new();
    if let Err(error) = query.validate() {
        global_errors.push(error.to_string());
    }
    if library.schema_version != SCHEMA_VERSION {
        global_errors.push(format!(
            "Tool library version {} is unsupported.",
            library.schema_version
        ));
    }
    if let Some(machine) = machine {
        global_errors.extend(
            validate_machine(machine)
                .into_iter()
                .filter(|issue| issue.severity == Severity::Error)
                .map(|issue| issue.message),
        );
    }

    let issues = validate(library);
    let mut errors = HashMap::<&str, Vec<&str>>::new();
    for issue in &issues {
        if let (Severity::Error, Some(id)) = (issue.severity, issue.tool_id.as_deref()) {
            errors.entry(id).or_default().push(&issue.message);
        }
    }
    for tool in &library.tools {
        let mut reasons = global_errors.clone();
        if let Some(tool_errors) = errors.get(tool.id.as_str()) {
            reasons.extend(tool_errors.iter().map(|message| (*message).to_owned()));
        }
        if !reasons.is_empty() {
            report.rejections.push(Rejection {
                tool_id: tool.id.clone(),
                reasons,
            });
            continue;
        }
        match evaluate(library, tool, query, machine) {
            Ok(candidate) => report.candidates.push(candidate),
            Err(reasons) => report.rejections.push(Rejection {
                tool_id: tool.id.clone(),
                reasons,
            }),
        }
    }
    report.candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.tool_id.cmp(&b.tool_id))
    });
    report
}

fn evaluate(
    library: &Library,
    tool: &Tool,
    query: &FeatureQuery,
    machine: Option<&Machine>,
) -> std::result::Result<Candidate, Vec<String>> {
    let missing = |message: &str| vec![message.to_owned()];
    let diameter = tool
        .geometry
        .diameter
        .ok_or_else(|| missing("The cutter diameter is unknown."))?;
    let engagement = engagement(tool, &query.feature, diameter).map_err(|message| vec![message])?;
    let stickout = tool.stickout;
    let holder = library.holder_for(tool);
    let mut errors = Vec::new();
    let mut notes = Vec::new();
    if let Some(holder) = holder {
        errors.extend(
            validate_holder(holder, Some(&tool.id), "holder")
                .into_iter()
                .filter(|issue| issue.severity == Severity::Error)
                .map(|issue| issue.message),
        );
    }

    let margin = if engagement.depth > 0.0 {
        query.reach_margin.unwrap_or(DEFAULT_REACH_MARGIN_MM)
    } else {
        0.0
    };
    let required_depth = engagement.depth + margin;
    let holder_opening = engagement
        .opening
        .map(|width| width - HOLDER_DIAMETER_CLEARANCE_MM);
    let reach = tool.max_reachable_depth(holder, holder_opening);
    let mut reach_warnings = Vec::new();
    match (stickout, reach) {
        (None, _) => {
            let check = if required_depth > 0.0 {
                format!(
                    "Check that it reaches at least {required_depth:.3} mm including clearance."
                )
            } else {
                "Measure it on the installed tool.".to_owned()
            };
            reach_warnings.push(format!("The installed stickout is unknown. {check}"));
        }
        (Some(_), _) if tool.stickout_is_estimate => {
            reach_warnings.push("Stickout is a catalog estimate. Measure the installed tool before relying on this reach.".to_owned());
        }
        (_, Some(reach)) if reach + EPSILON < required_depth => {
            errors.push(format!(
                "The tool reaches {reach:.3} mm before the holder needs more clearance. The feature needs {required_depth:.3} mm including clearance."
            ));
        }
        _ => {}
    }

    let measured = tool.measured_stickout();
    if measured.is_none() && holder_opening.is_none() {
        if let Some(length) = tool
            .geometry
            .overall_length
            .filter(|length| length + EPSILON < required_depth)
        {
            errors.push(format!(
                "The entire cutter is {length:.3} mm long. The feature needs {required_depth:.3} mm below the holder including clearance."
            ));
        }
    }
    let cutting_length = tool.effective_cutting_length();
    if let Some(needed) = engagement.cutting_length {
        let known_limit = [tool.geometry.flute_length, measured]
            .into_iter()
            .flatten()
            .reduce(f64::min);
        if let Some(length) = known_limit.filter(|length| length + EPSILON < needed) {
            errors.push(format!(
                "At most {length:.3} mm of cutting edge can be exposed. This feature needs {needed:.3} mm."
            ));
        } else if tool.geometry.flute_length.is_none() {
            reach_warnings.push(format!(
                "Flute length is unknown. Check for at least {needed:.3} mm of exposed cutting edge."
            ));
        }
    }
    if let Some(opening) = engagement.body_opening {
        check_body(
            tool,
            engagement.depth,
            opening,
            &mut errors,
            &mut reach_warnings,
        );
    }
    if let Some(warning) = engagement.reach_warning {
        reach_warnings.push(warning.to_owned());
    }

    if let Some(machine) = machine {
        for issue in tool_fits_machine_with_holder(tool, holder, machine) {
            match issue.severity {
                Severity::Error => errors.push(issue.message),
                Severity::Warning => notes.push(issue.message),
            }
        }
    }
    let max_rpm = match (machine, tool.max_rpm) {
        (Some(machine), Some(tool_max)) => Some(machine.max_rpm.min(tool_max)),
        (Some(machine), None) => Some(machine.max_rpm),
        (None, tool_max) => tool_max,
    };
    let min_rpm = match (machine, query.min_rpm) {
        (Some(machine), Some(requested)) => Some(machine.min_rpm.max(requested)),
        (Some(machine), None) => Some(machine.min_rpm),
        (None, requested) => requested,
    };
    if let (Some(requested), Some(maximum)) = (query.min_rpm, max_rpm) {
        if requested > maximum {
            errors.push(format!("The feature needs at least {requested} rpm. The available maximum is {maximum} rpm."));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let reach_warning = (!reach_warnings.is_empty())
        .then(|| format!("Reach not verified: {}", reach_warnings.join(" ")));
    let description = format!("{diameter} mm {}", tool.kind.label());
    let mut reasons = if let Some(warning) = &reach_warning {
        vec![description, warning.clone()]
    } else if let Some(stickout) = stickout {
        vec![format!(
            "{description} reaches {:.3} mm with {stickout} mm stickout.",
            engagement.depth
        )]
    } else {
        vec![description]
    };
    if let (Some(reach), Some(stickout)) = (reach, stickout) {
        if reach > stickout {
            reasons.push(format!(
                "Modeled holder entry is {:.3} mm.",
                reach - stickout
            ));
        }
    }
    if holder.is_none_or(|holder| holder.segments.is_empty()) {
        reasons.push(
            "Holder geometry is unknown. The model keeps the holder above the feature opening."
                .to_owned(),
        );
    }
    if let Some(note) = engagement.note {
        reasons.push(note.to_owned());
    }
    reasons.extend(notes);
    // The logarithm of the diameter-to-the-fourth over stickout-cubed stiffness proxy.
    // This keeps even extreme positive dimensions sortable without overflow.
    let scoring_length = stickout.unwrap_or_else(|| required_depth.max(diameter));
    let mut score = 4.0 * diameter.ln() - 3.0 * scoring_length.ln();
    if reach_warning.is_some() {
        score -= UNVERIFIED_REACH_SCORE_PENALTY;
    }
    Ok(Candidate {
        tool_id: tool.id.clone(),
        score,
        reasons,
        limits: CandidateLimits {
            diameter,
            stickout,
            stickout_is_estimate: tool.stickout_is_estimate,
            required_depth,
            max_reachable_depth: reach,
            reach_warning,
            effective_cutting_length: cutting_length,
            min_rpm,
            max_rpm,
        },
    })
}

#[derive(Default)]
struct Engagement {
    depth: f64,
    cutting_length: Option<f64>,
    opening: Option<f64>,
    body_opening: Option<f64>,
    note: Option<&'static str>,
    reach_warning: Option<&'static str>,
}

fn engagement(
    tool: &Tool,
    feature: &Feature,
    diameter: f64,
) -> std::result::Result<Engagement, String> {
    let kind = tool.kind;
    match feature {
        Feature::Hole {
            diameter: bore,
            depth,
            through,
            thread,
        } => hole_engagement(tool, diameter, *bore, *depth, *through, thread.as_ref()),
        Feature::Pocket {
            min_corner_radius,
            depth,
            floor_width,
        } if endmill(kind) => {
            fits_width(
                diameter,
                (2.0 * min_corner_radius).min(*floor_width),
                "the pocket floor and corner radius",
            )?;
            Ok(milling_depth(tool, *depth, *floor_width))
        }
        Feature::Slot { width, depth } if endmill(kind) => {
            fits_width(diameter, *width, "the slot")?;
            Ok(milling_depth(tool, *depth, *width))
        }
        Feature::Shoulder { depth, wall_height } if endmill(kind) => Ok(Engagement {
            depth: depth.max(*wall_height),
            cutting_length: Some(*wall_height),
            ..Engagement::default()
        }),
        Feature::Chamfer { width, angle }
            if matches!(
                kind,
                ToolKind::ChamferMill | ToolKind::Countersink | ToolKind::Engraver
            ) =>
        {
            let geometry = &tool.geometry;
            let tip_angle = geometry
                .tip_angle
                .or_else(|| geometry.taper_angle.map(|angle| 2.0 * angle))
                .ok_or("The chamfer cutter's included angle is unknown.")?;
            if (tip_angle - angle).abs() > CHAMFER_ANGLE_TOLERANCE_DEG + EPSILON {
                return Err(format!("The cutter's {tip_angle} degree included angle does not match the {angle} degree chamfer."));
            }
            let tip_diameter = geometry
                .tip_diameter
                .ok_or("The chamfer cutter's tip diameter is unknown.")?;
            let available_width = (diameter - tip_diameter) / 2.0;
            if *width > available_width + EPSILON {
                return Err(format!("The cutter can chamfer {available_width} mm radially and the feature needs {width} mm."));
            }
            let depth = width / (tip_angle.to_radians() / 2.0).tan();
            Ok(full_depth(depth))
        }
        Feature::Freeform {
            min_concave_radius,
            depth,
        } if matches!(kind, ToolKind::BallEndmill | ToolKind::BullnoseEndmill) => {
            // The nominal ball radius follows from the ball diameter. Mismatches
            // are separately reported by validation.
            let radius = if kind == ToolKind::BallEndmill {
                diameter / 2.0
            } else {
                tool.geometry
                    .corner_radius
                    .filter(|radius| *radius > 0.0)
                    .ok_or("The bullnose cutter has no positive corner radius.")?
            };
            if radius > min_concave_radius + EPSILON {
                return Err(format!("The {radius} mm cutter radius is larger than the {min_concave_radius} mm concave radius."));
            }
            Ok(Engagement {
                depth: *depth,
                ..Engagement::default()
            })
        }
        Feature::Face { .. }
            if matches!(
                kind,
                ToolKind::FaceMill
                    | ToolKind::FlatEndmill
                    | ToolKind::BullnoseEndmill
                    | ToolKind::SingleFluteEndmill
            ) =>
        {
            Ok(Engagement {
                note: Some("The face area alone gives no opening width or depth limit."),
                ..Engagement::default()
            })
        }
        _ => Err(format!(
            "A {} is unsuitable for this feature.",
            kind.label()
        )),
    }
}

fn endmill(kind: ToolKind) -> bool {
    matches!(
        kind,
        ToolKind::FlatEndmill
            | ToolKind::SingleFluteEndmill
            | ToolKind::BallEndmill
            | ToolKind::BullnoseEndmill
    )
}

fn full_depth(depth: f64) -> Engagement {
    Engagement {
        depth,
        cutting_length: Some(depth),
        ..Engagement::default()
    }
}

fn milling_depth(tool: &Tool, depth: f64, opening: f64) -> Engagement {
    let cutting_length = tool
        .geometry
        .flute_length
        .map_or(depth, |flutes| flutes.min(depth));
    Engagement {
        depth,
        cutting_length: Some(cutting_length),
        opening: Some(opening),
        body_opening: Some(opening),
        note: (cutting_length < depth)
            .then_some("Use axial stepdowns and check the body clearance along the cutting path."),
        ..Engagement::default()
    }
}

fn fits_width(diameter: f64, width: f64, feature: &str) -> std::result::Result<(), String> {
    if diameter > width + EPSILON {
        Err(format!(
            "The {diameter} mm cutter is too wide for {feature}, which allows {width} mm."
        ))
    } else {
        Ok(())
    }
}

fn hole_engagement(
    tool: &Tool,
    diameter: f64,
    bore: f64,
    depth: f64,
    through: bool,
    thread: Option<&Thread>,
) -> std::result::Result<Engagement, String> {
    let geometry = &tool.geometry;
    if let Some(thread) = thread {
        if !matches!(tool.kind, ToolKind::Tap | ToolKind::ThreadMill) {
            return Err("This cutter cannot cut the requested thread.".to_owned());
        }
        if tool.kind == ToolKind::ThreadMill
            && geometry
                .thread_size
                .as_deref()
                .is_none_or(|size| size.trim().is_empty())
            && geometry.min_pitch.is_none()
        {
            return Err(
                "The thread mill needs a nominal thread size or a supported pitch range."
                    .to_owned(),
            );
        }
        if let Some(size) = geometry
            .thread_size
            .as_deref()
            .filter(|size| !size.trim().is_empty())
        {
            if !size.trim().eq_ignore_ascii_case(thread.size.trim()) {
                return Err(format!(
                    "The cutter is for thread size {size} and the feature needs {}.",
                    thread.size
                ));
            }
        }
        if tool.kind == ToolKind::Tap {
            check_hole_diameter(diameter, bore)?;
        }
        let pitch_matches = geometry.pitch.is_some_and(|pitch| {
            (pitch - thread.pitch).abs() <= THREAD_PITCH_TOLERANCE_MM + EPSILON
        });
        let range_matches = matches!((geometry.min_pitch, geometry.max_pitch), (Some(min), Some(max))
            if (min - EPSILON..=max + EPSILON).contains(&thread.pitch));
        if !pitch_matches && (tool.kind != ToolKind::ThreadMill || !range_matches) {
            return Err(format!(
                "The cutter's recorded pitch does not support the requested {} mm thread pitch.",
                thread.pitch
            ));
        }
        if tool.kind == ToolKind::ThreadMill {
            if diameter >= bore {
                return Err(format!(
                    "The {diameter} mm thread mill needs a larger pilot opening."
                ));
            }
            let cutting_length = geometry
                .flute_length
                .ok_or("The thread mill cutting length is unknown.")?;
            return Ok(Engagement {
                depth,
                cutting_length: Some(cutting_length.min(depth)),
                body_opening: Some(diameter),
                note: Some("Confirm the thread form, pilot opening and thread milling path."),
                ..Engagement::default()
            });
        }
        return Ok(full_depth(depth));
    }

    if tool.kind != ToolKind::Drill {
        return Err("This hole requires a drill of the specified diameter.".to_owned());
    }
    check_hole_diameter(diameter, bore)?;
    if !through {
        return Ok(full_depth(depth));
    }
    if let Some(angle) = geometry.tip_angle {
        let point = diameter / 2.0 / (angle.to_radians() / 2.0).tan();
        Ok(full_depth(depth + point))
    } else {
        Ok(Engagement {
            reach_warning: Some("The drill point angle is unknown. Add the point projection when checking through-hole reach."),
            ..full_depth(depth)
        })
    }
}

fn check_hole_diameter(diameter: f64, bore: f64) -> std::result::Result<(), String> {
    if (diameter - bore).abs() > HOLE_DIAMETER_TOLERANCE_MM + EPSILON {
        Err(format!("The {diameter} mm cutter does not match the requested {bore} mm diameter within {HOLE_DIAMETER_TOLERANCE_MM} mm."))
    } else {
        Ok(())
    }
}

fn check_body(
    tool: &Tool,
    depth: f64,
    opening: f64,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let geometry = &tool.geometry;
    if let Some(flute) = geometry.flute_length {
        if depth <= flute + EPSILON {
            return;
        }
        if let (Some(neck_length), Some(neck_diameter)) =
            (geometry.neck_length, geometry.neck_diameter)
        {
            if neck_diameter > opening + EPSILON {
                errors.push(format!(
                    "The {neck_diameter} mm neck is wider than the {opening} mm clearance."
                ));
            }
            if depth <= flute + neck_length + EPSILON {
                return;
            }
        }
        match geometry.shank_diameter {
            Some(shank) if shank > opening + EPSILON => {
                errors.push(format!(
                    "The {shank} mm shank is wider than the {opening} mm clearance."
                ));
            }
            None => warnings.push(
                "The shank diameter is unknown. Check clearance beyond the flutes.".to_owned(),
            ),
            _ => {}
        }
    }
}
