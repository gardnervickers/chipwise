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
//! - [stock_findings] reports what the stock sweep found: rapids and
//!   non-cutting contact with stock, and gouges into the part.
//! - [clearance] checks the same motion against the bodies the stock sweep
//!   does not model: fixtures and the machine.
//!
//! Locations are in the replay's own frame, the setup work frame with every
//! rotary at zero.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use chipwise_dexel::{stock::Collision, tool::Component};
use chipwise_finding::{
    At, Body, Bounds, Class, Code, Finding, Frame, Severity, Span, ToolPart, code,
};
use chipwise_gcode::contract::Severity as DecoderSeverity;
use chipwise_sim::{
    motion::{MotionFinding, MotionProgram, MoveSource},
    verdict::{Region, RegionKind, Simulation},
};

pub mod clearance;

pub use chipwise_finding as finding;

/// What a replay's findings are attributed to and judged against.
#[derive(Clone, Copy, Debug)]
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

fn controller_finding(finding: &MotionFinding, context: &Context<'_>) -> Finding {
    let class = match finding.code.as_str() {
        "joint_limit" | "tcp_axis_unreachable" | "tcp_singularity" => Class::Unreachable,
        // The replay could not bound what the controller will do.
        "unbounded_blend" | "tcp_ik_budget" => Class::Inconclusive,
        _ => Class::Unsupported,
    };
    let severity = match finding.severity {
        DecoderSeverity::Error => Severity::Error,
        DecoderSeverity::Warning => Severity::Warning,
    };
    Finding {
        op: context.op(finding.op),
        at: finding.location.and_then(at),
        line: finding.line,
        source: span(finding.source),
        t: Some(finding.t),
        detail: Some(finding.message.clone()),
        ..context.finding(
            Code::scoped(code::CONTROLLER, &finding.code),
            class,
            severity,
        )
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

#[cfg(test)]
mod tests;
