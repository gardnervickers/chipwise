//! The posted-program replay as the one validator.
//!
//! The replay decodes a posted program the way the controller reads it and
//! sweeps the tool assembly through the stock. This crate turns what the
//! replay saw into [Finding]s, in one place, so every host (the workbench
//! server, the command line, the gate) reports the same condition with the
//! same code, class and severity.
//!
//! - [motion_findings] reports what the controller decoder found: limits,
//!   unsupported blocks, motion the replay cannot bound.
//! - [continuous] verifies incoming stock from ordered, tool-bound motion.
//! - [stock_findings] reports what the sampled stock sweep found: rapids and
//!   non-cutting contact with stock, and gouges into the part.
//! - [axis_findings] reports cutting moves the program holds off their
//!   planned tool axis.
//! - [clearance] checks the same motion against the bodies the stock sweep
//!   does not model: fixtures and the machine.
//! - [mark_consequences] names what follows from a toolpath the replay had
//!   to leave out.
//!
//! Locations are in the replay's own frame, the setup work frame with every
//! rotary at zero.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use chipwise_dexel::{stock::Collision, tool::Component};
use chipwise_finding::{
    At, Body, Bounds, Class, Code, Finding, FindingEvidence, Frame, Severity, Span, ToolPart, code,
};
use chipwise_gcode::contract::Severity as DecoderSeverity;
use chipwise_sim::{
    motion::{MotionFinding, MotionProgram, MoveSource, OperationLines},
    verdict::{Region, RegionKind, Simulation},
};

mod axis;
pub mod clearance;
pub mod continuous;
pub mod threads;

pub use axis::{PlannedAxis, axis_findings};
pub use threads::{ThreadedHole, threads_not_cut};

pub use chipwise_finding as finding;

/// What a replay's findings are attributed to and judged against.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Context<'a> {
    /// Setup the replayed program belongs to.
    pub setup: Option<&'a str>,
    /// Operation ids in the order of the replay's operation indexes.
    pub ops: &'a [String],
    /// Gouge tolerance in millimetres: the limit a gouge was judged against.
    pub tolerance: f64,
    /// Chordal deflection of the part mesh in millimetres. A gouge that
    /// clears the tolerance by no more than this is not established.
    pub mesh_deflection: f64,
    /// Also report stock left when the program ends.
    pub excess: bool,
}

impl Context<'_> {
    fn finding(&self, code: Code, class: Class, severity: Severity) -> Finding {
        Finding {
            setup: self.setup.map(str::to_owned),
            ..Finding::new(code, class, severity)
        }
    }

    fn op(&self, index: Option<usize>) -> Option<String> {
        self.ops.get(index?).cloned()
    }
}

/// Whether a finding depends on the stock earlier toolpaths leave: contact
/// with stock still standing, and stock left at the end. A gouge into the
/// part, or contact with a fixture or the machine, is the motion's own doing
/// whatever was cut before it.
pub fn reads_stock(finding: &Finding) -> bool {
    finding.body == Some(Body::Stock)
        && (matches!(finding.class, Class::Collision | Class::Excess)
            || finding.code == code::STOCK_UNCERTAIN)
}

/// Mark the findings that follow from toolpaths a replay went on without.
///
/// A replay that cannot run one toolpath of a setup leaves it out and
/// replays the rest, so the setup can still be looked at. The stock that
/// toolpath would have removed is then still standing: a later toolpath can
/// meet it, and it counts as left at the end. Those findings are true of
/// the motion replayed and may not be of the whole program.
///
/// `order` is the setup's operations in program order. `left_out` holds
/// each operation left out with the id of the finding that says why. Every
/// finding that [reads the stock](reads_stock) gets, as its cause, the first
/// left-out operation before its own; stock left at the end, the first one
/// of all. A finding on an operation `order` does not name is left alone.
pub fn mark_consequences(order: &[&str], left_out: &[(String, String)], findings: &mut [Finding]) {
    let position = |op: &str| order.iter().position(|known| *known == op);
    let mut causes: Vec<(usize, &str)> = left_out
        .iter()
        .filter_map(|(op, cause)| Some((position(op)?, cause.as_str())))
        .collect();
    causes.sort_unstable();
    for finding in findings.iter_mut().filter(|finding| reads_stock(finding)) {
        let before = match finding.class {
            Class::Excess => Some(usize::MAX),
            _ => finding.op.as_deref().and_then(position),
        };
        let cause = before.and_then(|own| causes.iter().find(|(index, _)| *index < own));
        if let Some((_, cause)) = cause {
            finding.caused_by = Some((*cause).to_owned());
        }
    }
}

fn at(xyz: [f64; 3]) -> Option<At> {
    Some(At {
        frame: Frame::Setup,
        xyz,
    })
}

fn span(source: Option<MoveSource>) -> Option<Span> {
    source.map(|source| Span {
        span: source.span,
        index: source.index,
    })
}

/// Sweeps record line zero for motion with no posted line.
fn line(line: usize) -> Option<usize> {
    (line != 0).then_some(line)
}

/// What the controller decoder found in the program, in program order.
pub fn motion_findings(motion: &MotionProgram, context: &Context<'_>) -> Vec<Finding> {
    motion
        .findings
        .iter()
        .map(|finding| controller_finding(finding, context))
        .collect()
}

/// Decoder conditions the replay stops at: what the controller does from
/// there on is not bounded, so the rest of the setup's program is neither
/// timed nor swept. They are doubts, not faults, so they do not block
/// (Gardner, 2026-12-09); a host must not carry the stock such a replay
/// leaves into the next setup.
pub const STOPS_DECODING: [&str; 2] = ["controller.unbounded_blend", "controller.tcp_ik_budget"];

/// Whether the replay stopped at this finding, so the stock it leaves is not
/// the program's ([STOPS_DECODING]).
pub fn stops_decoding(finding: &Finding) -> bool {
    STOPS_DECODING.contains(&finding.code.as_str())
}

fn controller_finding(finding: &MotionFinding, context: &Context<'_>) -> Finding {
    let class = match finding.code.as_str() {
        "joint_limit" | "tcp_axis_unreachable" | "tcp_singularity" => Class::Unreachable,
        // The replay could not bound what the controller will do.
        "unbounded_blend" | "tcp_ik_budget" => Class::Inconclusive,
        _ => Class::Unsupported,
    };
    // Something the replay could not settle is a doubt, not a fault: it is
    // listed and does not block. Anything the decoder found wrong keeps its
    // weight.
    let severity = match finding.severity {
        _ if class == Class::Inconclusive => Severity::Warning,
        DecoderSeverity::Error => Severity::Error,
        DecoderSeverity::Warning => Severity::Warning,
    };
    let code = Code::scoped(code::CONTROLLER, &finding.code);
    let mut detail = finding.message.clone();
    if STOPS_DECODING.contains(&code.as_str()) {
        detail.push_str(" The rest of this setup's program was not checked.");
    }
    Finding {
        op: context.op(finding.op),
        at: finding.location.and_then(at),
        line: finding.line,
        source: span(finding.source),
        t: Some(finding.t),
        detail: Some(detail),
        ..context.finding(code, class, severity)
    }
}

/// What the stock sweep found: contact first, then gouges, then (when
/// [Context::excess] asks) stock left at the end, each in the sweep's order.
pub fn stock_findings(stock: &Simulation, context: &Context<'_>) -> Vec<Finding> {
    let resolution = stock.resolution_mm();
    let contact = stock
        .collisions
        .iter()
        .map(|collision| contact_finding(collision, context));
    let regions = |kind| stock.regions.iter().filter(move |r| r.kind == kind);
    let gouges =
        regions(RegionKind::Gouge).map(|region| gouge_finding(region, resolution, context));
    let excess = regions(RegionKind::Leftover)
        .filter(|_| context.excess)
        .map(|region| excess_finding(region, resolution, context));
    contact.chain(gouges).chain(excess).collect()
}

fn contact_finding(collision: &Collision, context: &Context<'_>) -> Finding {
    let code = match collision.component {
        Component::Cutter if collision.noncutting_feed => code::NONCUTTING_FEED_INTO_STOCK,
        Component::Cutter if collision.rotary => code::ROTARY_RAPID_INTO_STOCK,
        Component::Cutter => code::RAPID_INTO_STOCK,
        Component::Shank | Component::Holder => code::TOOL_CONTACT,
    };
    Finding {
        op: context.op(collision.op),
        at: at(collision.location),
        line: line(collision.line),
        source: span(collision.source),
        t: Some(collision.t),
        volume_mm3: Some(collision.volume_mm3),
        tool_part: Some(tool_part(collision.component)),
        body: Some(Body::Stock),
        ..context.finding(code, Class::Collision, Severity::Error)
    }
}

fn gouge_finding(region: &Region, resolution: f64, context: &Context<'_>) -> Finding {
    // Deeper than the tolerance by no more than the mesh's own error: the
    // replay cannot tell this gouge from the faceting of the part it was
    // measured against.
    let established = region.max_mm - context.tolerance > context.mesh_deflection;
    let (code, class, severity) = if established {
        (code::GOUGE, Class::Gouge, Severity::Error)
    } else {
        (
            code::GOUGE_WITHIN_MESH,
            Class::Inconclusive,
            Severity::Warning,
        )
    };
    Finding {
        t: Some(region.t),
        limit: Some(context.tolerance),
        tool_part: Some(ToolPart::Cutter),
        body: Some(Body::Part),
        ..region_finding(
            region,
            resolution,
            context.finding(code, class, severity),
            context,
        )
    }
}

/// Stock left is a fact about the end of the program, so it has no time.
fn excess_finding(region: &Region, resolution: f64, context: &Context<'_>) -> Finding {
    Finding {
        body: Some(Body::Stock),
        ..region_finding(
            region,
            resolution,
            context.finding(code::EXCESS, Class::Excess, Severity::Warning),
            context,
        )
    }
}

fn region_finding(
    region: &Region,
    resolution: f64,
    finding: Finding,
    context: &Context<'_>,
) -> Finding {
    Finding {
        op: context.op(region.op),
        at: at(region.location),
        bounds: Some(Bounds {
            min: region.min,
            max: region.max,
        }),
        line: line(region.line),
        source: span(region.source),
        observed: Some(region.max_mm),
        resolution: Some(resolution),
        volume_mm3: Some(region.volume_mm3),
        fingerprint: Some(region.fingerprint.clone()),
        ..finding
    }
}

/// The shared fields of a replay problem. Hosts supply the display text and
/// may transform the display coordinates and time. The nested evidence keeps
/// the producer's coordinates, time and measurements.
pub fn problem_fields(finding: &Finding) -> serde_json::Value {
    use serde_json::json;

    let evidence = FindingEvidence::from(finding);
    let mut problem = json!({
        "kind":kind(finding), "severity":finding.severity,
        "code":finding.code, "class":finding.class,
        "finding":evidence.id, "findingEvidence":evidence,
        "line":finding.line, "op":finding.op, "t":finding.t,
    });
    if let Some(source) = finding.source {
        problem["source"] = json!(source);
    }
    if let Some(volume) = finding.volume_mm3 {
        problem["volumeMm3"] = json!(volume);
    }
    if let Some(observed) = finding.observed {
        problem["depth"] = json!(observed);
    }
    problem
}

/// The category the hosts' problem lists group a replay finding under:
/// `gouge`, `collision`, `rapid_into_stock`, `left` or `limit`.
pub fn kind(finding: &Finding) -> &'static str {
    let rapid = [code::RAPID_INTO_STOCK, code::ROTARY_RAPID_INTO_STOCK].contains(&finding.code);
    match finding.class {
        Class::Gouge => "gouge",
        _ if finding.code == code::GOUGE_WITHIN_MESH => "gouge",
        Class::Collision if rapid => "rapid_into_stock",
        Class::Collision => "collision",
        Class::Excess => "left",
        // A thread that was not cut is material left in the hole.
        _ if finding.code == code::THREAD_NOT_CUT => "left",
        _ => "limit",
    }
}

fn tool_part(component: Component) -> ToolPart {
    match component {
        Component::Cutter => ToolPart::Cutter,
        Component::Shank => ToolPart::Shank,
        Component::Holder => ToolPart::Holder,
    }
}

/// The operation each rotary positioning line belongs to, as decoder line
/// ranges to add to `lines`: the operation of the first range after it.
///
/// A post turns the rotaries to a tool's first move after its tool change
/// (`Posted::rotary_position_lines`). That line is in no planned move's
/// range, so without this the decoded turn has no operation and a finding
/// on it is listed against the setup instead of on the toolpath it turns
/// the part for. A line after every range belongs to none.
pub fn positioning_lines(lines: &[OperationLines], positioning: &[usize]) -> Vec<OperationLines> {
    positioning
        .iter()
        .filter_map(|&line| {
            let next = lines
                .iter()
                .filter(|range| range.first > line)
                .min_by_key(|range| range.first)?;
            Some(OperationLines {
                first: line,
                last: line,
                op: next.op,
                planned_feed: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod positioning;
#[cfg(test)]
mod tests;
