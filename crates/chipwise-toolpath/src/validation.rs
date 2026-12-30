use std::fmt;

use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use serde::{Deserialize, Serialize};

use crate::geometry::{Curve3, Point3, Unit3, Vec3};
use crate::{
    Clearance, CompensationChange, CycleKind, Feed, HoleCycle, MachineEvent, Move, MoveKind,
    MoveTag, Pose, Span, Toolpath, ToolpathDocument,
};

/// Limits for validating part-frame toolpaths, with the finishing budget by default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct ValidateOptions {
    /// Stage limits and total deviation in mm.
    pub budget: ToleranceBudget,
    /// Maximum tip gap in mm at motion boundaries and minimum allowed move length.
    pub continuity: f64,
    /// Maximum tool-axis gap in radians at span boundaries.
    pub axis_continuity: f64,
    /// Lever arm in mm used to turn angular sampling error into linear error.
    /// A zero lever arm skips this check.
    pub axis_lever: f64,
}

impl Default for ValidateOptions {
    fn default() -> Self {
        Self {
            budget: ToleranceBudget::finishing(),
            continuity: 1e-6,
            axis_continuity: 1e-9,
            axis_lever: 0.0,
        }
    }
}

/// Stable, dimensionless identifiers for part-frame validation failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum ValidationCode {
    /// The operation identifier is empty.
    EmptyOpId,
    /// A tool identifier is empty.
    EmptyToolId,
    /// The operation has no spans.
    EmptySpans,
    /// A constant-axis span has no moves.
    EmptyMoves,
    /// A simultaneous span has fewer than two poses.
    TooFewSamples,
    /// A cycle span has no hole targets.
    EmptyHoles,
    /// A numeric field contains NaN or infinity.
    NonFinite,
    /// A validation distance, angle or lever arm is negative.
    InvalidOption,
    /// A part-frame motion curve is geometrically invalid.
    InvalidCurve,
    /// A move other than a valid full-circle arc is at most the continuity distance in mm.
    ZeroLengthMove,
    /// A move does not start at the preceding move's tip.
    MoveDiscontinuity,
    /// A span starts with a tip gap in mm from the previous motion span.
    SpanTipDiscontinuity,
    /// A span starts with an angular gap in radians from the previous motion span.
    SpanAxisDiscontinuity,
    /// A hole's depth along the negative tool axis is not positive.
    InvalidHoleDepth,
    /// A hole's return height along the positive tool axis is negative.
    InvalidHoleRetract,
    /// The cycle kind requires a parameter that was omitted.
    MissingCycleParameter,
    /// The cycle kind does not use a supplied parameter.
    ForbiddenCycleParameter,
    /// A cycle parameter falls outside its range.
    InvalidCycleParameter,
    /// A programmed feed in mm/min or mm/rev is not positive.
    InvalidFeed,
    /// A cutting move uses the machine rapid rate.
    RapidCuttingFeed,
    /// A non-cutting move uses a feed in mm/rev.
    PerRevolutionTraverse,
    /// A cycle uses the machine rapid rate as its cutting feed.
    RapidCycleFeed,
    /// A clearance cylinder or sphere has a non-positive radius in mm.
    InvalidClearanceRadius,
    /// A spindle start has a non-positive speed in rev/min.
    InvalidSpindleRpm,
    /// A dwell duration in seconds is negative.
    InvalidDwell,
    /// A tool change selects a different tool than the operation's tool.
    ToolChangeMismatch,
    /// Part face identifiers are out of order or repeated.
    UnsortedSource,
    /// An invalid controller wear transition or motion during compensation.
    InvalidWearCompensation,
    /// Two consecutive samples have identical tip and tool axis.
    DuplicatePose,
    /// Two consecutive tool axes are opposite, leaving their interpolation ambiguous.
    AntipodalAxes,
    /// Estimated tip chord error exceeds the contact share in mm.
    TipSpacing,
    /// Estimated axis interpolation error exceeds the orientation share in mm.
    AxisSpacing,
    /// A tolerance measurement falls outside the allowed range in mm.
    ToleranceExceeded,
}

/// One violation of the canonical part-frame toolpath contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub struct ValidationError {
    /// Stable error identifier.
    pub code: ValidationCode,
    /// Zero-based index of the span, when applicable.
    pub span: Option<usize>,
    /// Zero-based index of the move, sample or hole within the span.
    pub item: Option<usize>,
    /// Approximate part-frame location in mm, when available.
    pub location: Option<Point3>,
    /// Machinist-readable description with units for numeric values.
    pub message: String,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(span) = self.span {
            write!(f, "Span {}", span.saturating_add(1))?;
            if let Some(item) = self.item {
                write!(f, ", item {}", item.saturating_add(1))?;
            }
            write!(f, ": ")?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for ValidationError {}

impl ToolpathDocument {
    /// Validates each part-frame operation in document order with the given limits.
    ///
    /// The document reader handles the format and version checks.
    pub fn validate(&self, opts: &ValidateOptions) -> Result<(), Vec<ValidationError>> {
        let mut problems = Vec::new();
        for (index, path) in self.toolpaths.iter().enumerate() {
            if let Err(errors) = path.validate(opts) {
                problems.extend(errors.into_iter().map(|mut error| {
                    error.message =
                        format!("Operation {} ({}): {}", index + 1, path.op.0, error.message);
                    error
                }));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}

impl Toolpath {
    /// Reports every detected problem in deterministic span and item order.
    ///
    /// For each interior simultaneous sample, the tip estimate is the distance
    /// in mm to the chord of its neighbours divided by four. The analogous
    /// axis estimate uses the angle to the neighbours' shortest-arc midpoint,
    /// divided by four and multiplied by the lever arm in mm. For antipodal
    /// neighbours it uses the nearest possible midpoint on their equator.
    /// These are second-order estimates for smooth, nearly evenly spaced samples.
    /// They cannot certify the underlying unsampled path, or bound error at a
    /// corner or between widely uneven samples.
    pub fn validate(&self, opts: &ValidateOptions) -> Result<(), Vec<ValidationError>> {
        let mut v = Validator {
            opts: *opts,
            site: Site::default(),
            errors: Vec::new(),
        };
        v.validate_options();
        if self.op.0.is_empty() {
            v.error(
                ValidationCode::EmptyOpId,
                "The operation identifier is empty.",
            );
        }
        if self.tool.0.is_empty() {
            v.error(ValidationCode::EmptyToolId, "The tool identifier is empty.");
        }
        if self.spans.is_empty() {
            v.error(ValidationCode::EmptySpans, "The operation has no spans.");
        }

        let mut previous = None;
        for (index, span) in self.spans.iter().enumerate() {
            let start = span.start_pose();
            v.site = Site {
                span: Some(index),
                location: start.map(|pose| pose.tip),
                item: None,
            };
            if let (Some(previous), Some(start)) = (previous, start) {
                v.span_boundary(previous, start);
            }
            v.span(span, self);
            previous = span.end_pose().or(previous);
        }

        v.site = Site::default();
        for stage in ToleranceStage::ALL {
            let used = self.tolerance.used(stage);
            let allowed = v.opts.budget.share(stage);
            if v.finite("stage tolerance use", used) && used < 0.0 {
                v.error(
                    ValidationCode::ToleranceExceeded,
                    format!("{stage:?} tolerance use is negative ({used} mm)."),
                );
            }
            if used.is_finite() && used > allowed {
                v.error(
                    ValidationCode::ToleranceExceeded,
                    format!("{stage:?} tolerance uses {used} mm and allows {allowed} mm."),
                );
            }
        }
        let total = self.tolerance.total();
        let limit = v.opts.budget.total();
        if self.tolerance.check(&v.opts.budget).is_err() && total > limit {
            v.error(
                ValidationCode::ToleranceExceeded,
                format!("Total tolerance uses {total} mm and allows {limit} mm."),
            );
        }

        if v.errors.is_empty() {
            Ok(())
        } else {
            Err(v.errors)
        }
    }
}

#[derive(Default)]
struct Site {
    span: Option<usize>,
    item: Option<usize>,
    location: Option<Point3>,
}

struct Validator {
    opts: ValidateOptions,
    site: Site,
    errors: Vec<ValidationError>,
}

impl Validator {
    fn error(&mut self, code: ValidationCode, message: impl Into<String>) {
        self.errors.push(ValidationError {
            code,
            span: self.site.span,
            item: self.site.item,
            location: self.site.location.filter(|point| point.is_finite()),
            message: message.into(),
        });
    }

    fn item(&mut self, index: usize, location: Point3) {
        self.site.item = Some(index);
        self.site.location = Some(location);
    }

    fn finite(&mut self, name: &str, value: f64) -> bool {
        if value.is_finite() {
            return true;
        }
        self.error(ValidationCode::NonFinite, format!("{name} must be finite."));
        false
    }

    fn point(&mut self, name: &str, point: Point3) -> bool {
        if point.is_finite() {
            return true;
        }
        self.error(
            ValidationCode::NonFinite,
            format!("{name} must have finite part-frame coordinates."),
        );
        false
    }

    fn validate_options(&mut self) {
        let defaults = ValidateOptions::default();
        self.opts.continuity = self.option(
            "tip continuity distance",
            self.opts.continuity,
            defaults.continuity,
        );
        self.opts.axis_continuity = self.option(
            "axis continuity angle",
            self.opts.axis_continuity,
            defaults.axis_continuity,
        );
        self.opts.axis_lever =
            self.option("axis lever arm", self.opts.axis_lever, defaults.axis_lever);
    }

    fn option(&mut self, name: &str, value: f64, default: f64) -> f64 {
        if !self.finite(name, value) {
            return default;
        }
        if value < 0.0 {
            self.error(
                ValidationCode::InvalidOption,
                format!("{name} must be non-negative."),
            );
            return default;
        }
        value
    }

    fn span_boundary(&mut self, previous: Pose, start: Pose) {
        if previous.tip.is_finite() && start.tip.is_finite() {
            let gap = norm(start.tip - previous.tip);
            if gap > self.opts.continuity {
                self.error(
                    ValidationCode::SpanTipDiscontinuity,
                    format!(
                        "The tip starts {gap} mm from the preceding span (limit {} mm).",
                        self.opts.continuity
                    ),
                );
            }
        }
        let angle = angle_between(previous.axis.get(), start.axis.get());
        if angle > self.opts.axis_continuity {
            self.error(
                ValidationCode::SpanAxisDiscontinuity,
                format!(
                    "The tool axis jumps {angle} rad at this span boundary (limit {} rad).",
                    self.opts.axis_continuity
                ),
            );
        }
    }

    fn wear_motion(&mut self, motion: &Move, axis: Unit3, active: &mut bool) {
        if let Some(change) = motion.tag.wear {
            let is_off = change == CompensationChange::Off;
            let lateral = match motion.curve {
                Curve3::Line { from, to } => norm((to - from).cross(axis.get())),
                _ => 0.0,
            };
            if motion.kind != MoveKind::Lead || lateral <= self.opts.continuity {
                self.error(
                    ValidationCode::InvalidWearCompensation,
                    "Start and cancel wear compensation on linear leads with lateral travel.",
                );
            }
            if is_off != *active {
                self.error(
                    ValidationCode::InvalidWearCompensation,
                    "Wear compensation needs one start and one cancellation per interval.",
                );
            }
            *active = !is_off;
        } else if *active && !matches!(motion.kind, MoveKind::Lead | MoveKind::Cut | MoveKind::Ramp)
        {
            self.error(
                ValidationCode::InvalidWearCompensation,
                "Cancel wear compensation before leaving the cutting pass.",
            );
        }
    }

    fn span(&mut self, span: &Span, path: &Toolpath) {
        // All axes and normals are Unit3 and share its construction and serde checks.
        match span {
            Span::ConstantAxis { axis, moves } => {
                if moves.is_empty() {
                    self.error(
                        ValidationCode::EmptyMoves,
                        "The constant-axis span has no moves.",
                    );
                }
                let mut previous = None;
                let mut wear = false;
                for (i, motion) in moves.iter().enumerate() {
                    let start = motion.curve.start();
                    self.item(i, start);
                    if let Some(end) = previous
                        && start.is_finite()
                        && norm(start - end) > self.opts.continuity
                    {
                        self.error(
                            ValidationCode::MoveDiscontinuity,
                            "The move does not start at the previous move's end.",
                        );
                    }
                    self.curve(&motion.curve);
                    self.feed(motion.feed, Some(motion.kind));
                    self.tag(&motion.tag);
                    if let Some(rise) = motion.tag.axial_rise.as_ref()
                        && (wear || rise.distance(motion, *axis).is_none())
                    {
                        self.error(
                            ValidationCode::InvalidCurve,
                            "Invalid fixed-axis withdrawal or inconsistent join.",
                        );
                    }
                    if let Some(rise) = &motion.tag.axial_rise {
                        let stage = ToleranceStage::Orientation;
                        let bound = rise.join_bound_mm();
                        if bound > self.opts.continuity
                            || (path.tolerance.used(stage) + bound).next_up()
                                > self.opts.budget.share(stage)
                        {
                            self.error(
                                ValidationCode::ToleranceExceeded,
                                "Axial join exceeds the available positional allowance.",
                            );
                        }
                    }
                    self.wear_motion(motion, *axis, &mut wear);
                    let end = motion.curve.end();
                    previous = end.is_finite().then_some(end);
                }
                if wear {
                    self.error(
                        ValidationCode::InvalidWearCompensation,
                        "Cancel wear compensation on a linear exit lead before the fixed-axis span ends.",
                    );
                }
            }
            Span::Spline {
                curve,
                kind,
                feed,
                tag,
                ..
            } => {
                self.item(0, curve.start());
                if curve.start().distance(curve.end()) <= self.opts.continuity {
                    self.error(
                        ValidationCode::ZeroLengthMove,
                        "Spline endpoints are within the continuity distance.",
                    );
                }
                self.feed(*feed, Some(*kind));
                self.tag(tag);
                if tag.axial_rise.is_some() {
                    self.error(
                        ValidationCode::InvalidCurve,
                        "A spindle rise requires a fixed-axis line.",
                    );
                }
                if tag.wear.is_some() {
                    self.error(
                        ValidationCode::InvalidWearCompensation,
                        "Start and cancel wear compensation on linear leads.",
                    );
                }
            }
            Span::Simultaneous { samples, .. } => {
                if samples.len() < 2 {
                    self.error(
                        ValidationCode::TooFewSamples,
                        "Supply at least two simultaneous samples.",
                    );
                }
                for (i, sample) in samples.iter().enumerate() {
                    self.item(i, sample.tip);
                    self.point("sample tip", sample.tip);
                    self.feed(sample.feed, Some(sample.kind));
                    self.tag(&sample.tag);
                    if sample.tag.axial_rise.is_some() {
                        self.error(
                            ValidationCode::InvalidCurve,
                            "A spindle rise requires a fixed-axis line.",
                        );
                    }
                    if sample.tag.wear.is_some() {
                        self.error(
                            ValidationCode::InvalidWearCompensation,
                            "Wear compensation requires a fixed tool axis.",
                        );
                    }
                    if let Some(contact) = &sample.contact {
                        self.point("contact point", contact.point);
                    }
                    if i > 0 {
                        let previous = &samples[i - 1];
                        let axis = sample.axis.get();
                        let previous_axis = previous.axis.get();
                        let parallel = axis.cross(previous_axis) == Vec3::ZERO;
                        let aligned = axis.dot(previous_axis) > 0.0;
                        if sample.tip == previous.tip && parallel && aligned {
                            self.error(
                                ValidationCode::DuplicatePose,
                                "The sample repeats the previous tip and axis.",
                            );
                        }
                        if parallel && !aligned {
                            self.error(
                                ValidationCode::AntipodalAxes,
                                "Insert an intermediate direction between opposite tool axes.",
                            );
                        }
                        if let Some(next) = samples.get(i + 1) {
                            self.tip_spacing(previous.tip, sample.tip, next.tip);
                            self.axis_spacing(previous.axis, sample.axis, next.axis);
                        }
                    }
                }
            }
            Span::Cycle { axis, cycle, holes } => {
                self.feed(cycle.feed, None);
                self.cycle_parameters(cycle);
                let shift = cycle.fine_bore_shift(*axis);
                if holes.is_empty() {
                    self.error(ValidationCode::EmptyHoles, "The cycle has no hole targets.");
                }
                for (i, hole) in holes.iter().enumerate() {
                    self.item(i, hole.top);
                    let finite_top = self.point("hole top", hole.top);
                    if finite_top && let Some(shift) = shift {
                        self.point("shifted hole top", hole.top + shift);
                    }
                    if self.finite("hole depth", hole.depth) {
                        if hole.depth <= 0.0 {
                            self.error(
                                ValidationCode::InvalidHoleDepth,
                                "Hole depth must be positive along the negative tool axis.",
                            );
                        } else if finite_top {
                            let bottom = hole.top - axis.get() * hole.depth;
                            if self.point("hole bottom", bottom)
                                && let Some(shift) = shift
                            {
                                self.point("shifted hole bottom", bottom + shift);
                            }
                        }
                    }
                    if self.finite("hole retract", hole.retract) {
                        if hole.retract < 0.0 {
                            self.error(
                                ValidationCode::InvalidHoleRetract,
                                "Hole retract must be non-negative along the tool axis.",
                            );
                        } else if finite_top {
                            self.point("hole return", hole.return_pose(*axis).tip);
                        }
                    }
                }
            }
            Span::Reposition { from, to, via, .. } => {
                self.point("reposition start", from.tip);
                self.point("reposition destination", to.tip);
                let radius = match via {
                    Clearance::Plane { point, .. } => {
                        self.point("clearance plane point", *point);
                        None
                    }
                    Clearance::Cylinder { point, radius, .. } => {
                        self.point("clearance cylinder point", *point);
                        Some(*radius)
                    }
                    Clearance::Sphere { center, radius } => {
                        self.point("clearance sphere centre", *center);
                        Some(*radius)
                    }
                };
                if let Some(radius) = radius
                    && self.finite("clearance radius", radius)
                    && radius <= 0.0
                {
                    self.error(
                        ValidationCode::InvalidClearanceRadius,
                        "Clearance radius must be positive in mm.",
                    );
                }
            }
            Span::Event(event) => self.event(event, path),
        }
    }

    fn curve(&mut self, curve: &Curve3) {
        let start_finite = self.point("curve start", curve.start());
        let end_finite = self.point("curve end", curve.end());
        let center_finite = match *curve {
            Curve3::Line { .. } => true,
            Curve3::Arc { center, .. } | Curve3::Helix { center, .. } => {
                self.point("curve centre", center)
            }
        };
        if !(start_finite && end_finite && center_finite) {
            return;
        }
        // The dedicated length diagnostic is more specific for a short line,
        // including identical endpoints. An arc's coincident ends can be valid.
        if matches!(curve, Curve3::Line { .. })
            && norm(curve.end() - curve.start()) <= self.opts.continuity
        {
            self.error(
                ValidationCode::ZeroLengthMove,
                "The line is no longer than the continuity limit.",
            );
            return;
        }
        if let Err(error) = curve.validate(self.opts.continuity) {
            self.error(
                ValidationCode::InvalidCurve,
                format!("Invalid motion curve: {error}"),
            );
        } else {
            let length = curve.length();
            let full_circle = matches!(curve, Curve3::Arc { from, to, .. } if from == to);
            if self.finite("move length", length) && !full_circle && length <= self.opts.continuity
            {
                self.error(
                    ValidationCode::ZeroLengthMove,
                    "The move is no longer than the continuity limit.",
                );
            }
        }
    }

    fn feed(&mut self, feed: Feed, kind: Option<MoveKind>) {
        match (feed, kind) {
            (Feed::Rapid, None) => self.error(
                ValidationCode::RapidCycleFeed,
                "Program a cutting feed for the hole cycle.",
            ),
            (Feed::Rapid, Some(kind)) if kind.is_cutting() => self.error(
                ValidationCode::RapidCuttingFeed,
                "A cutting move needs a programmed feed instead of the machine rapid rate.",
            ),
            (Feed::Rapid, _) => {}
            (Feed::PerMinute(value) | Feed::PerRevolution(value), _) => {
                if self.finite("programmed feed", value) && value <= 0.0 {
                    self.error(
                        ValidationCode::InvalidFeed,
                        "Programmed feed must be positive.",
                    );
                }
                if matches!(feed, Feed::PerRevolution(_))
                    && kind.is_some_and(|motion| !motion.is_cutting())
                {
                    self.error(
                        ValidationCode::PerRevolutionTraverse,
                        "Feed per revolution is only allowed on cutting motions.",
                    );
                }
            }
        }
    }

    fn tag(&mut self, tag: &MoveTag) {
        if tag.source.windows(2).any(|pair| pair[0] >= pair[1]) {
            self.error(
                ValidationCode::UnsortedSource,
                "List source face IDs once each in increasing order.",
            );
        }
    }

    fn cycle_parameters(&mut self, cycle: &HoleCycle) {
        use CycleKind::*;
        let required_dwell = matches!(cycle.kind, Dwell | BoreDwell);
        let optional_dwell = cycle.kind == FineBore;
        for (name, value, required, optional, signed) in [
            (
                "dwell time",
                cycle.dwell_s,
                required_dwell,
                optional_dwell,
                false,
            ),
            (
                "peck depth",
                cycle.peck,
                matches!(cycle.kind, Peck | ChipBreak),
                false,
                false,
            ),
            (
                "re-entry clearance",
                cycle.reentry,
                cycle.kind == Peck,
                false,
                false,
            ),
            (
                "chip-break lift",
                cycle.lift,
                cycle.kind == ChipBreak,
                false,
                false,
            ),
            (
                "fine-bore shift",
                cycle.shift,
                cycle.kind == FineBore,
                false,
                false,
            ),
            (
                "fine-bore edge angle",
                cycle.shift_angle,
                cycle.kind == FineBore,
                false,
                true,
            ),
            (
                "tap pitch",
                cycle.pitch,
                cycle.kind == RigidTap,
                false,
                false,
            ),
        ] {
            if let Some(value) = value {
                let finite = self.finite(name, value);
                if !(required || optional) {
                    self.error(
                        ValidationCode::ForbiddenCycleParameter,
                        format!("{:?} does not use {name}.", cycle.kind),
                    );
                } else if finite && !signed && value <= 0.0 {
                    self.error(
                        ValidationCode::InvalidCycleParameter,
                        format!("{:?} needs a positive {name}.", cycle.kind),
                    );
                }
            } else if required {
                self.error(
                    ValidationCode::MissingCycleParameter,
                    format!("{:?} needs {name}.", cycle.kind),
                );
            }
        }
    }

    fn event(&mut self, event: &MachineEvent, path: &Toolpath) {
        match event {
            MachineEvent::ToolChange { tool, .. } => {
                if tool.0.is_empty() {
                    self.error(
                        ValidationCode::EmptyToolId,
                        "The tool change has an empty tool identifier.",
                    );
                }
                if *tool != path.tool {
                    self.error(
                        ValidationCode::ToolChangeMismatch,
                        format!(
                            "The tool change selects {}, but the operation uses {}.",
                            tool.0, path.tool.0
                        ),
                    );
                }
            }
            MachineEvent::Spindle { rpm, .. } => {
                if self.finite("spindle speed", *rpm) && *rpm <= 0.0 {
                    self.error(
                        ValidationCode::InvalidSpindleRpm,
                        "Spindle start speed must be positive in rev/min.",
                    );
                }
            }
            MachineEvent::Dwell { seconds } => {
                if self.finite("dwell time", *seconds) && *seconds < 0.0 {
                    self.error(
                        ValidationCode::InvalidDwell,
                        "Dwell time must be non-negative in seconds.",
                    );
                }
            }
            MachineEvent::SpindleStop
            | MachineEvent::Coolant(_)
            | MachineEvent::Stop { .. }
            | MachineEvent::Comment(_) => {}
        }
    }

    fn tip_spacing(&mut self, before: Point3, at: Point3, after: Point3) {
        if !(before.is_finite() && at.is_finite() && after.is_finite()) {
            return;
        }
        let error = chord_distance(before, at, after) / 4.0;
        let share = self.opts.budget.share(ToleranceStage::Contact);
        if error > share {
            self.error(
                ValidationCode::TipSpacing,
                format!("Estimated tip chord error is {error} mm (contact share {share} mm)."),
            );
        }
    }

    fn axis_spacing(&mut self, before: Unit3, at: Unit3, after: Unit3) {
        if self.opts.axis_lever == 0.0 {
            return;
        }
        let before = before.get().normalize();
        let at = at.get();
        let midpoint = before + after.get().normalize();
        let angle = if midpoint == Vec3::ZERO {
            // Antipodal neighbours admit every direction in the equator.
            before.dot(at).abs().atan2(norm(before.cross(at)))
        } else {
            angle_between(midpoint / norm(midpoint), at)
        };
        let error = angle / 4.0 * self.opts.axis_lever;
        let share = self.opts.budget.share(ToleranceStage::Orientation);
        if error > share {
            self.error(ValidationCode::AxisSpacing, format!("Estimated axis interpolation error is {error} mm (orientation share {share} mm)."));
        }
    }
}

fn norm(v: Vec3) -> f64 {
    v.x.hypot(v.y).hypot(v.z)
}

fn angle_between(a: Vec3, b: Vec3) -> f64 {
    norm(a.cross(b)).atan2(a.dot(b))
}

fn chord_distance(before: Point3, at: Point3, after: Point3) -> f64 {
    let offset = at - before;
    let chord = after - before;
    let scale = offset.abs().max(chord.abs()).max_element();
    if scale == 0.0 {
        return 0.0;
    }
    if !scale.is_finite() {
        let scale = at.abs().max(before.abs()).max(after.abs()).max_element();
        return chord_distance(before / scale, at / scale, after / scale) * scale;
    }
    let offset = offset / scale;
    let chord = chord / scale;
    let length = norm(chord);
    if length == 0.0 {
        return norm(offset) * scale;
    }
    let direction = chord / length;
    let along = offset.dot(direction).clamp(0.0, length);
    norm(offset - along * direction) * scale
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::*;
    use crate::{InterpRule, Move, OpId, PoseSample, ToolId};

    fn samples(tips: [Point3; 3], axes: [Unit3; 3]) -> Toolpath {
        let samples = tips
            .into_iter()
            .zip(axes)
            .map(|(tip, axis)| PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.0),
                contact: None,
                tag: MoveTag::default(),
            })
            .collect();
        Toolpath {
            op: OpId("circle".into()),
            tool: ToolId("tool-1".into()),
            spans: vec![Span::Simultaneous {
                samples,
                rule: InterpRule::TipLinearAxisSlerp,
            }],
            tolerance: Default::default(),
        }
    }

    #[test]
    fn circular_sample_spacing_matches_the_sagitta_estimate() {
        let opts = ValidateOptions::default();
        let allowance = opts.budget.share(ToleranceStage::Contact);
        for step in [0.1_f64, 0.2] {
            let tips = [-step, 0.0, step].map(|angle| Point3::new(angle.cos(), angle.sin(), 0.0));
            let path = samples(tips, [Unit3::Z; 3]);
            let exact_estimate = (1.0 - step.cos()) / 4.0;
            let actual = chord_distance(tips[0], tips[1], tips[2]) / 4.0;
            assert!((actual - exact_estimate).abs() < 1e-15);
            let result = path.validate(&opts);
            if exact_estimate <= allowance {
                assert_eq!(result, Ok(()));
            } else {
                let errors = result.unwrap_err();
                assert_eq!(errors.len(), 1);
                assert_eq!(errors[0].code, ValidationCode::TipSpacing);
                assert_eq!(errors[0].item, Some(1));
            }
        }
    }

    #[test]
    fn angular_sample_spacing_matches_the_spherical_midpoint_estimate() {
        let tips = [Point3::ZERO, Point3::X, 2.0 * Point3::X];
        let axes = [0.0_f64, 0.25, 0.6]
            .map(|angle| Unit3::new(Vec3::new(0.0, angle.sin(), angle.cos())).unwrap());
        let path = samples(tips, axes);
        let mut opts = ValidateOptions::default();
        assert_eq!(path.validate(&opts), Ok(()));
        let share = opts.budget.share(ToleranceStage::Orientation);
        let angular_estimate = (0.6_f64 / 2.0 - 0.25).abs() / 4.0;
        opts.axis_lever = 0.99 * share / angular_estimate;
        assert_eq!(path.validate(&opts), Ok(()));
        opts.axis_lever = 1.01 * share / angular_estimate;
        let errors = path.validate(&opts).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code, ValidationCode::AxisSpacing);
        assert_eq!(errors[0].item, Some(1));

        // The middle sample disambiguates a half turn between its neighbours.
        let path = samples(tips, [Unit3::Z, Unit3::Y, Unit3::NEG_Z]);
        assert_eq!(path.validate(&opts), Ok(()));
    }

    #[test]
    fn full_circle_with_coincident_endpoints_is_not_a_zero_length_move() {
        let endpoint = 1e-8 * Point3::X;
        let path = Toolpath {
            op: OpId("full-circle".into()),
            tool: ToolId("tool-1".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::Arc {
                        from: endpoint,
                        to: endpoint,
                        center: Point3::ZERO,
                        normal: Unit3::Z,
                    },
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(100.0),
                    tag: MoveTag::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        assert_eq!(path.validate(&ValidateOptions::default()), Ok(()));
    }

    #[test]
    fn budget_serde_uses_named_stages_and_requires_all_shares() {
        let opts = ValidateOptions::default();
        let mut wire = serde_json::to_value(opts).unwrap();
        let shares = &mut wire["budget"]["shares"];
        assert_eq!(shares["orientation"], 0.002);
        shares.as_object_mut().unwrap().remove("orientation");
        assert!(serde_json::from_value::<ValidateOptions>(wire).is_err());
        let compact = serde_json::to_string(&opts).unwrap();
        assert!(compact.contains(
            r#""shares":{"tessellation":0.003,"contact":0.003,"orientation":0.002,"fitting":0.001,"post":0.001}"#
        ));
        assert_eq!(
            serde_json::from_str::<ValidateOptions>(&compact).unwrap(),
            opts
        );
    }

    #[test]
    fn accepts_all_and_only_the_programmed_feed_semantics() {
        for kind in [
            MoveKind::Rapid,
            MoveKind::Lead,
            MoveKind::Plunge,
            MoveKind::Ramp,
            MoveKind::Cut,
            MoveKind::Link,
            MoveKind::Retract,
        ] {
            for (feed, expected) in [
                (Feed::PerMinute(100.0), None),
                (
                    Feed::Rapid,
                    kind.is_cutting()
                        .then_some(ValidationCode::RapidCuttingFeed),
                ),
                (
                    Feed::PerRevolution(0.2),
                    (!kind.is_cutting()).then_some(ValidationCode::PerRevolutionTraverse),
                ),
                (Feed::PerMinute(0.0), Some(ValidationCode::InvalidFeed)),
                (Feed::PerMinute(-1.0), Some(ValidationCode::InvalidFeed)),
                (Feed::PerMinute(f64::NAN), Some(ValidationCode::NonFinite)),
            ] {
                let mut validator = Validator {
                    opts: ValidateOptions::default(),
                    site: Site::default(),
                    errors: Vec::new(),
                };
                validator.feed(feed, Some(kind));
                let actual: Vec<_> = validator.errors.iter().map(|error| error.code).collect();
                assert_eq!(
                    actual,
                    expected.into_iter().collect::<Vec<_>>(),
                    "{kind:?}, {feed:?}"
                );
            }
        }
    }

    #[test]
    fn wear_transitions_require_linear_leads_and_enclose_only_cutting_moves() {
        let points = [Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::Y];
        let mut moves: Vec<_> = points
            .windows(2)
            .zip([
                (MoveKind::Lead, Some(CompensationChange::Left)),
                (MoveKind::Cut, None),
                (MoveKind::Lead, Some(CompensationChange::Off)),
            ])
            .map(|(pair, (kind, wear))| Move {
                curve: Curve3::Line {
                    from: pair[0],
                    to: pair[1],
                },
                kind,
                feed: Feed::PerMinute(100.0),
                tag: MoveTag {
                    wear,
                    ..MoveTag::default()
                },
            })
            .collect();
        let validate = |moves: &[Move]| {
            Toolpath {
                op: OpId("wear".into()),
                tool: ToolId("tool-1".into()),
                spans: vec![Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves: moves.to_vec(),
                }],
                tolerance: Default::default(),
            }
            .validate(&ValidateOptions::default())
        };
        assert!(validate(&moves).is_ok());
        let assert_refused = |moves: &[Move], item| {
            let errors = validate(moves).unwrap_err();
            assert!(
                errors.iter().any(|error| {
                    error.code == ValidationCode::InvalidWearCompensation
                        && error.span == Some(0)
                        && error.item == Some(item)
                }),
                "{errors:?}"
            );
        };
        moves[1].kind = MoveKind::Link;
        assert_refused(&moves, 1);
        moves[1].kind = MoveKind::Cut;
        for index in [0, 2] {
            let mut invalid = moves.clone();
            let from = invalid[index].curve.start();
            let to = invalid[index].curve.end();
            invalid[index].curve = Curve3::Arc {
                from,
                to,
                center: (from + to) * 0.5,
                normal: Unit3::Z,
            };
            assert_refused(&invalid, index);
        }
        moves[2].tag.wear = None;
        assert_refused(&moves, 2);
    }

    #[test]
    fn hostile_numbers_in_decodable_fixtures_never_panic() {
        for group in ["valid", "invalid"] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(group);
            for file in fs::read_dir(dir).unwrap() {
                let file = file.unwrap().path();
                if file.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let text = fs::read_to_string(file).unwrap();
                if let Ok(decoded) = ToolpathDocument::from_json_str(&text) {
                    exercise_hostile_numbers(decoded);
                }
            }
        }

        // The fixtures cover cylindrical clearance. Exercise the remaining
        // clearance shapes with valid, stationary reposition requests.
        let pose = Pose {
            tip: Point3::ZERO,
            axis: Unit3::Z,
        };
        let spans = [
            Clearance::Plane {
                point: Point3::Z,
                normal: Unit3::Z,
            },
            Clearance::Sphere {
                center: Point3::ZERO,
                radius: 1.0,
            },
        ]
        .into_iter()
        .map(|via| Span::Reposition {
            from: pose,
            to: pose,
            via,
            reason: crate::RepositionReason::Start,
        })
        .collect();
        exercise_hostile_numbers(ToolpathDocument::new(vec![Toolpath {
            op: OpId("clearances".into()),
            tool: ToolId("tool-1".into()),
            spans,
            tolerance: Default::default(),
        }]));
    }

    fn exercise_hostile_numbers(mut document: ToolpathDocument) {
        let opts = ValidateOptions {
            axis_lever: 1.0,
            ..ValidateOptions::default()
        };
        let slot_counts = numeric_slots(&mut document);
        let floats = slot_counts.floats.len();
        let integers = slot_counts.integers.len();
        let directions = slot_counts.directions.len();
        let mut whole = document.clone();

        for value in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            -f64::MAX,
            1e300,
            0.0,
            -1.0,
            f64::MIN_POSITIVE,
        ] {
            // Stress interactions too, including differences of coordinates
            // with opposite signs that can overflow.
            for (index, slot) in numeric_slots(&mut whole).floats.into_iter().enumerate() {
                *slot = if index.is_multiple_of(2) {
                    value
                } else {
                    -value
                };
            }
            let _ = whole.validate(&opts);
            let _ = whole.validate(&ValidateOptions {
                continuity: value,
                axis_continuity: value,
                axis_lever: value,
                ..opts
            });

            // Restore the original field before advancing so an invalid
            // coordinate cannot hide a later field behind an early return.
            for index in 0..floats {
                let original = std::mem::replace(numeric_slots(&mut document).floats[index], value);
                let _ = document.validate(&opts);
                *numeric_slots(&mut document).floats[index] = original;
            }
            for index in 0..directions {
                for component in 0..3 {
                    let mut slots = numeric_slots(&mut document);
                    let slot = &mut *slots.directions[index];
                    let original = *slot;
                    let mut vector = original.get();
                    vector[component] = value;
                    // Directions rejected by Unit3 cannot reach validation.
                    if let Some(direction) = Unit3::from_unit(vector) {
                        *slot = direction;
                        let _ = document.validate(&opts);
                        *numeric_slots(&mut document).directions[index] = original;
                    }
                }
            }

            for settings in [
                ValidateOptions {
                    continuity: value,
                    ..opts
                },
                ValidateOptions {
                    axis_continuity: value,
                    ..opts
                },
                ValidateOptions {
                    axis_lever: value,
                    ..opts
                },
            ] {
                let _ = document.validate(&settings);
            }
        }

        for value in [0, u32::MAX] {
            for index in 0..integers {
                let original =
                    std::mem::replace(numeric_slots(&mut document).integers[index], value);
                let _ = document.validate(&opts);
                *numeric_slots(&mut document).integers[index] = original;
            }
        }
    }

    #[derive(Default)]
    struct NumericSlots<'a> {
        floats: Vec<&'a mut f64>,
        integers: Vec<&'a mut u32>,
        directions: Vec<&'a mut Unit3>,
    }

    impl<'a> NumericSlots<'a> {
        fn point(&mut self, point: &'a mut Point3) {
            self.floats
                .extend([&mut point.x, &mut point.y, &mut point.z]);
        }

        fn feed(&mut self, feed: &'a mut Feed) {
            if let Feed::PerMinute(rate) | Feed::PerRevolution(rate) = feed {
                self.floats.push(rate);
            }
        }

        fn tag(&mut self, tag: &'a mut MoveTag) {
            self.integers.extend(tag.pass.iter_mut());
            self.integers.extend(&mut tag.source);
        }

        fn curve(&mut self, curve: &'a mut Curve3) {
            let (from, to, center) = match curve {
                Curve3::Line { from, to } => (from, to, None),
                Curve3::Arc {
                    from,
                    to,
                    center,
                    normal,
                } => {
                    self.directions.push(normal);
                    (from, to, Some(center))
                }
                Curve3::Helix {
                    from,
                    to,
                    center,
                    normal,
                    turns,
                } => {
                    self.directions.push(normal);
                    self.integers.push(turns);
                    (from, to, Some(center))
                }
            };
            self.point(from);
            self.point(to);
            if let Some(center) = center {
                self.point(center);
            }
        }
    }

    fn numeric_slots(document: &mut ToolpathDocument) -> NumericSlots<'_> {
        let mut slots = NumericSlots::default();
        for path in &mut document.toolpaths {
            for span in &mut path.spans {
                match span {
                    Span::ConstantAxis { axis, moves } => {
                        slots.directions.push(axis);
                        for motion in moves {
                            slots.curve(&mut motion.curve);
                            slots.feed(&mut motion.feed);
                            slots.tag(&mut motion.tag);
                        }
                    }
                    Span::Spline {
                        axis, feed, tag, ..
                    } => {
                        slots.directions.push(axis);
                        slots.feed(feed);
                        slots.tag(tag);
                    }
                    Span::Simultaneous { samples, .. } => {
                        for sample in samples {
                            slots.point(&mut sample.tip);
                            slots.directions.push(&mut sample.axis);
                            slots.feed(&mut sample.feed);
                            slots.tag(&mut sample.tag);
                            if let Some(contact) = &mut sample.contact {
                                slots.point(&mut contact.point);
                                slots.directions.push(&mut contact.normal);
                            }
                        }
                    }
                    Span::Cycle { axis, cycle, holes } => {
                        slots.directions.push(axis);
                        slots.feed(&mut cycle.feed);
                        slots.floats.extend(
                            [
                                &mut cycle.dwell_s,
                                &mut cycle.peck,
                                &mut cycle.reentry,
                                &mut cycle.lift,
                                &mut cycle.shift,
                                &mut cycle.shift_angle,
                                &mut cycle.pitch,
                            ]
                            .into_iter()
                            .flatten(),
                        );
                        for hole in holes {
                            slots.point(&mut hole.top);
                            slots.floats.extend([&mut hole.depth, &mut hole.retract]);
                        }
                    }
                    Span::Reposition { from, to, via, .. } => {
                        slots.point(&mut from.tip);
                        slots.point(&mut to.tip);
                        slots.directions.extend([&mut from.axis, &mut to.axis]);
                        match via {
                            Clearance::Plane { point, normal } => {
                                slots.point(point);
                                slots.directions.push(normal);
                            }
                            Clearance::Cylinder {
                                point,
                                axis,
                                radius,
                            } => {
                                slots.point(point);
                                slots.directions.push(axis);
                                slots.floats.push(radius);
                            }
                            Clearance::Sphere { center, radius } => {
                                slots.point(center);
                                slots.floats.push(radius);
                            }
                        }
                    }
                    Span::Event(event) => match event {
                        MachineEvent::ToolChange {
                            number,
                            length_register,
                            ..
                        } => {
                            slots.integers.extend([number, length_register]);
                        }
                        MachineEvent::Spindle { rpm, .. } => slots.floats.push(rpm),
                        MachineEvent::Dwell { seconds } => slots.floats.push(seconds),
                        MachineEvent::SpindleStop
                        | MachineEvent::Coolant(_)
                        | MachineEvent::Stop { .. }
                        | MachineEvent::Comment(_) => {}
                    },
                }
            }
        }
        slots
    }
}
