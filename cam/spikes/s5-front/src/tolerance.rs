//! Shared wall-boundary allowance in the section's length units.

use crate::section::{Point, Section};

/// One linear output step of the metric LinuxCNC post. The same rounding
/// allowance applies to cut evidence and to travel that reuses it.
pub(crate) const POSTED_TOLERANCE_MM: f64 = 0.0001;

/// Canonical coordinate used by the spike's fixed-axis post readback model.
/// Match the post's decimal formatter, including its half-step behavior.
pub(crate) fn posted_coordinate(value: f64) -> f64 {
    let decimals = (-POSTED_TOLERANCE_MM.log10()).round() as usize;
    let rounded: f64 = format!("{value:.decimals$}").parse().unwrap_or(f64::NAN);
    if rounded == 0.0 { 0.0 } else { rounded }
}

pub(crate) fn band(section: &Section, cutter_radius: f64) -> f64 {
    // Region2 records a conservative chord bound for each region,
    // including any inherited approximation in the offset region.
    let chord = section
        .protected_geometry
        .map_or(0.0, |r| r.approximation.chord_error_mm);
    let offset = section
        .wall_geometry
        .map_or(0.0, |r| r.approximation.chord_error_mm);
    let declared = chord + offset + coordinate_quantum(section);
    if declared > 0.0 && declared.is_finite() {
        declared
    } else {
        cutter_radius / 4096.0
    }
}

pub(crate) fn coordinate_quantum(section: &Section) -> f64 {
    [
        section.protected_geometry,
        section.wall_geometry,
        section.domain_geometry,
    ]
    .into_iter()
    .flatten()
    .map(|region| region.approximation.quantization_grid_mm)
    .fold(0.0, f64::max)
}

/// Both endpoints must lie on the same supplied wall edge, up to chart
/// roundoff. Its convexity then places the entire chord on the dumped wall.
pub(crate) fn on_wall_chord(a: Point, b: Point, c: Point, d: Point, radius: f64) -> bool {
    let roundoff = chart_roundoff(radius);
    let dx = d[0] - c[0];
    let dy = d[1] - c[1];
    let length_sq = dx * dx + dy * dy;
    length_sq > 0.0
        && [a, b].into_iter().all(|p| {
            let t = ((p[0] - c[0]) * dx + (p[1] - c[1]) * dy) / length_sq;
            let t = t.clamp(0.0, 1.0);
            (p[0] - (c[0] + t * dx)).hypot(p[1] - (c[1] + t * dy)) <= roundoff
        })
}

pub(crate) fn chart_roundoff(radius: f64) -> f64 {
    radius * 1e-8
}
