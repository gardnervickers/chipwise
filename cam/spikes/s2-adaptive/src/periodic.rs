use crate::eval;
use crate::kernel_raster;
use crate::problem::{ChartProblem, CuttingSense, Domain, Polygon, Region};
use std::fmt::Write;

const PERIOD: f64 = 64.;
const CELLS_PER_RADIUS: usize = 32;
const EXACT_MM: f64 = 1e-8;
const P95_GATE_DEG: f64 = 5.;
const MAE_TOL_DEG: f64 = 5.;
const ANGULAR_ORACLE_ERROR_DEG: f64 = 1.25;
const DISTANCE_TOL_FRACTION: f64 = 0.1;
const ABOVE_GATE_TOL_FRACTION: f64 = 0.02;

pub struct Check {
    name: &'static str,
    shift_mm: f64,
    same_kinds: bool,
    expected_exact: bool,
    max_translation_error_mm: Option<f64>,
    p95_delta_deg: f64,
    p95_tolerance_deg: f64,
    mae_delta_deg: f64,
    reachable_delta_mm2: f64,
    area_tolerance_mm2: f64,
    above_gate_delta: f64,
    cut_delta_fraction: f64,
    passes: bool,
    grazing_diagnostic: bool,
}

fn fixture(band: bool) -> ChartProblem {
    let region = if band {
        Region {
            bands: vec![[0., 20.]],
            polygons: vec![],
        }
    } else {
        Region {
            bands: vec![],
            polygons: vec![Polygon {
                outer: vec![[0., -12.], [28., -12.], [28., 12.], [0., 12.]],
                holes: vec![],
            }],
        }
    };
    ChartProblem {
        name: if band {
            "fixed-phase band"
        } else {
            "fixed-phase patch"
        }
        .into(),
        level: PERIOD / std::f64::consts::TAU,
        stepdown_mm: 2.,
        domain: Domain::Periodic { period: PERIOD },
        initial_material: region.clone(),
        region,
        tool_radius: 4.,
        target_deg: 60.,
        cutting_sense: CuttingSense::Climb,
        min_cut_radius: 2.,
        metric: None,
        open_entry: None,
        entry_anchor: Some([10., 0.]),
        chart_origin: 0.,
        shell_scale: [1., 1.],
    }
}

fn shift_problem(p: &ChartProblem, ds: f64) -> ChartProblem {
    let mut result = p.clone();
    for region in [&mut result.region, &mut result.initial_material] {
        for polygon in &mut region.polygons {
            for boundary in std::iter::once(&mut polygon.outer).chain(&mut polygon.holes) {
                for q in boundary {
                    q[1] += ds;
                }
            }
        }
    }
    if let Some(anchor) = &mut result.entry_anchor {
        anchor[1] += ds;
    }
    result
}

pub fn run_checks() -> Result<Vec<Check>, String> {
    let mut checks = Vec::new();
    for band in [true, false] {
        let origin = fixture(band);
        let first = kernel_raster::run(&origin, CELLS_PER_RADIUS)?;
        let reference = eval::evaluate(&origin, &first, false).metrics;
        if reference.cut_mm == 0. {
            return Err(format!("{} produced no baseline cutting", origin.name));
        }
        let grid_pitch = origin.tool_radius / CELLS_PER_RADIUS as f64;
        let perimeter = if band { 2. * PERIOD } else { 2. * (28. + 24.) };
        let area_tolerance_mm2 = 2. * grid_pitch * perimeter;
        for (name, shift_in_cells, expected_exact) in if band {
            [
                ("Band, integer", 19., true),
                ("Band, fractional", 19.37, false),
            ]
            .as_slice()
        } else {
            [
                ("Patch across seam, integer", 19., true),
                ("Patch out of seam, integer", 160., true),
                ("Patch across seam, fractional", 19.37, false),
                ("Patch out of seam, fractional", 160.37, false),
            ]
            .as_slice()
        } {
            let shift = grid_pitch * *shift_in_cells;
            let problem = shift_problem(&origin, shift);
            let second = kernel_raster::run(&problem, CELLS_PER_RADIUS)?;
            let replay = eval::evaluate(&problem, &second, false).metrics;
            let same_kinds = first.moves.len() == second.moves.len()
                && first
                    .moves
                    .iter()
                    .zip(&second.moves)
                    .all(|(a, b)| a.kind == b.kind);
            let max_translation_error_mm = same_kinds.then(|| {
                first
                    .start
                    .into_iter()
                    .zip(second.start)
                    .chain(
                        first
                            .moves
                            .iter()
                            .zip(&second.moves)
                            .map(|(a, b)| (a.to, b.to)),
                    )
                    .map(|(a, b)| {
                        let [dx, dy] = problem.domain.delta([a[0], a[1] + shift], b);
                        dx.hypot(dy)
                    })
                    .fold(0., f64::max)
            });
            let angle_delta = |a: Option<f64>, b: Option<f64>| {
                a.zip(b).map_or(f64::INFINITY, |(a, b)| (a - b).abs())
            };
            // Leading contact near tangency changes by acos(1 - delta/r)
            // for a phase disturbance of delta in the normal direction.
            let residual_phase = (shift - grid_pitch * (*shift_in_cells as f64).round()).abs();
            let p95_tolerance_deg = if *expected_exact {
                0.
            } else {
                (1. - residual_phase / origin.tool_radius)
                    .acos()
                    .to_degrees()
                    + ANGULAR_ORACLE_ERROR_DEG
            };
            let p95_delta_deg =
                angle_delta(reference.engagement_p95_deg, replay.engagement_p95_deg);
            let mae_delta_deg =
                angle_delta(reference.engagement_mae_deg, replay.engagement_mae_deg);
            let above_gate_delta =
                angle_delta(reference.over_target_fraction, replay.over_target_fraction);
            let reachable_delta_mm2 =
                (reference.reachable_leftover_mm2 - replay.reachable_leftover_mm2).abs();
            let cut_delta_fraction = (reference.cut_mm - replay.cut_mm).abs() / reference.cut_mm;
            let passes = if *expected_exact {
                max_translation_error_mm.is_some_and(|v| v <= EXACT_MM)
                    && p95_delta_deg == 0.
                    && mae_delta_deg < EXACT_MM
                    && reachable_delta_mm2 < EXACT_MM
                    && cut_delta_fraction < EXACT_MM
            } else {
                p95_delta_deg <= P95_GATE_DEG
                    && mae_delta_deg <= MAE_TOL_DEG
                    && reachable_delta_mm2 <= area_tolerance_mm2
                    && cut_delta_fraction <= DISTANCE_TOL_FRACTION
                    && above_gate_delta <= ABOVE_GATE_TOL_FRACTION
            };
            checks.push(Check {
                name,
                shift_mm: shift,
                same_kinds,
                expected_exact: *expected_exact,
                max_translation_error_mm,
                p95_delta_deg,
                p95_tolerance_deg,
                mae_delta_deg,
                reachable_delta_mm2,
                area_tolerance_mm2,
                above_gate_delta,
                cut_delta_fraction,
                passes,
                grazing_diagnostic: p95_delta_deg <= p95_tolerance_deg,
            });
        }
    }
    Ok(checks)
}

pub fn table(checks: &[Check]) -> String {
    let mut table = format!(
        "The chart origin stays at zero. The full band has an external entry anchor to break rotational symmetry, while its material section is invariant under phase shifts. The test translates the anchor and patch geometry, leaving the lattice fixed. Integer shifts require matching move kinds, translated coordinates within {EXACT_MM:e} mm, and identical p95. The fractional P95 gate is {P95_GATE_DEG:.0}°. The previous round's patch spread of 9.25° failed that gate. The grazing diagnostic reports acos(1 − δ/r) + {ANGULAR_ORACLE_ERROR_DEG}° for a depth perturbation δ equal to the residual phase within one cell. It does not override the gate. MAE spread allows {MAE_TOL_DEG:.0}° (one steering bin plus the replay oracle error), a two-planner-cell boundary strip in reachable area, {:.0}% cutting-distance spread for reordering short steps, and {:.0} percentage points in above-cap length.\n\n",
        100. * DISTANCE_TOL_FRACTION,
        100. * ABOVE_GATE_TOL_FRACTION,
    );
    table.push_str("| Case | Shift mm | Exact expected | Same move kinds | Max translation error mm | P95 spread / grazing bound ° | MAE spread ° | Reachable spread / tolerance mm² | Cut spread | Over-cap spread | Gate | Grazing diagnostic |\n|---|---:|---|---|---:|---:|---:|---:|---:|---:|---|---|\n");
    for check in checks {
        writeln!(
            table, "| {} | {:.5} | {} | {} | {} | {:.2} / {:.2} | {:.2} | {:.3} / {:.1} | {:.2}% | {:.2} pp | {} | {} |",
            check.name, check.shift_mm, check.expected_exact, check.same_kinds,
            check.max_translation_error_mm.map_or_else(|| "—".into(), |n| format!("{n:.2e}")),
            check.p95_delta_deg, check.p95_tolerance_deg, check.mae_delta_deg, check.reachable_delta_mm2,
            check.area_tolerance_mm2, 100. * check.cut_delta_fraction, 100. * check.above_gate_delta,
            if check.passes { "PASS" } else { "FAIL" },
            if check.grazing_diagnostic { "within bound" } else { "outside bound" },
        ).unwrap();
    }
    table
}

#[test]
fn whole_cell_shifts_preserve_fixed_chart_paths() {
    let result = run_checks().unwrap();
    assert!(
        result
            .iter()
            .filter(|check| check.expected_exact)
            .all(|check| check.passes),
        "\n{}",
        table(&result)
    );
}
