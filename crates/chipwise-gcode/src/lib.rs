//! Decode posted LinuxCNC programs and verify them against machine limits and CAM intent.

pub mod check;
pub mod compare;
pub mod contract;
mod geometry;
pub mod linuxcnc;

use contract::{InterpretedProgram, Limits, MachineConfig, PlannedProgram, Report, Tolerances};

/// Interpret posted G-code once, then check limits and optionally compare the CAM plan.
///
/// A machine safe-Z limit also applies to the comparison. When both inputs
/// specify a safe-Z floor, the higher floor applies to the comparison.
pub fn verify(
    source: &str,
    machine: &MachineConfig,
    limits: &Limits,
    planned: Option<&PlannedProgram>,
    tolerances: &Tolerances,
) -> Report {
    verify_program(
        linuxcnc::interpret(source, machine),
        limits,
        planned,
        tolerances,
    )
}

/// Apply the verifier to a program decoded with controller-specific frames.
pub fn verify_program(
    program: InterpretedProgram,
    limits: &Limits,
    planned: Option<&PlannedProgram>,
    tolerances: &Tolerances,
) -> Report {
    let mut report = Report::new(program);
    report.findings = Some(check::check(&report.program, limits));
    report.comparison = planned.map(|planned| {
        let mut tolerances = tolerances.clone();
        if let Some(floor) = limits.safe_z_mm.filter(|floor| floor.is_finite()) {
            tolerances.safe_z_mm = match tolerances.safe_z_mm {
                Some(other) if other.is_finite() => Some(other.max(floor)),
                None => Some(floor),
                invalid => invalid,
            };
        }
        compare::compare(&report.program, planned, &tolerances)
    });
    report
}
