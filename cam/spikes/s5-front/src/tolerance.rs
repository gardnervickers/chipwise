/// One linear output step of the metric LinuxCNC post. The same rounding
/// allowance applies to cut evidence and to travel that reuses it.
pub const POSTED_TOLERANCE_MM: f64 = 0.0001;

/// Canonical coordinate used by the spike's fixed-axis post readback model.
/// Match the post's decimal formatter, including its half-step behavior.
pub(crate) fn posted_coordinate(value: f64) -> f64 {
    let decimals = (-POSTED_TOLERANCE_MM.log10()).round() as usize;
    let rounded: f64 = format!("{value:.decimals$}").parse().unwrap_or(f64::NAN);
    if rounded == 0.0 { 0.0 } else { rounded }
}
