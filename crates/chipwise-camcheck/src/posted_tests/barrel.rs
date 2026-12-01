use std::{collections::BTreeMap, time::Instant};

use chipwise_toolpath::{MoveKind, Span};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    Case, L4Options, Tier,
    coupon::blade::{BARREL_CASE_ID, barrel_case, prepared_ball_case},
    gate::standard_gates,
    posted::post_case,
};

const FINISH: &str = "blade-finish";
const BASELINE: &str =
    include_str!("../../../../cam/acceptance/metrics/barrel/blade.posted.fast.baseline.json");

#[derive(Debug, Serialize, Deserialize)]
struct BladeFinish {
    passes: usize,
    stepover_mm: f64,
    cutting_length_mm: f64,
    point_count: usize,
    sweep_move_count: usize,
    cycle_time_s: f64,
    program_time_s: f64,
    cusp_height_mm: f64,
    coverage: f64,
    gouge_max_mm: f64,
    gouge_volume_mm3: f64,
    collisions: usize,
    failed_gates: Vec<String>,
}

fn check_baseline(label: &str, row: &BladeFinish, expected: &BladeFinish) {
    assert_eq!(row.passes, expected.passes, "{label} passes");
    assert_eq!(row.point_count, expected.point_count, "{label} points");
    assert_eq!(
        row.sweep_move_count, expected.sweep_move_count,
        "{label} replay moves"
    );
    assert_eq!(row.collisions, expected.collisions, "{label} collisions");
    assert_eq!(
        row.failed_gates, expected.failed_gates,
        "{label} failed gates"
    );
    let distance_band = 0.000_1 * Tier::Fast.spacing_mm();
    for (field, actual, baseline, band) in [
        (
            "stepover_mm",
            row.stepover_mm,
            expected.stepover_mm,
            distance_band,
        ),
        (
            "cutting_length_mm",
            row.cutting_length_mm,
            expected.cutting_length_mm,
            distance_band,
        ),
        (
            "cycle_time_s",
            row.cycle_time_s,
            expected.cycle_time_s,
            0.000_01 * expected.cycle_time_s,
        ),
        (
            "program_time_s",
            row.program_time_s,
            expected.program_time_s,
            0.000_01 * expected.program_time_s,
        ),
        (
            "cusp_height_mm",
            row.cusp_height_mm,
            expected.cusp_height_mm,
            distance_band,
        ),
        ("coverage", row.coverage, expected.coverage, 0.000_002),
        (
            "gouge_max_mm",
            row.gouge_max_mm,
            expected.gouge_max_mm,
            distance_band,
        ),
        (
            "gouge_volume_mm3",
            row.gouge_volume_mm3,
            expected.gouge_volume_mm3,
            0.000_002,
        ),
    ] {
        assert!(
            (actual - baseline).abs() <= band,
            "{label} {field}: measured {actual}, baseline {baseline}"
        );
    }
}

fn cut_geometry(case: &Case) -> (usize, f64, f64, usize) {
    let mut stations = Vec::new();
    let mut length = 0.0;
    let mut points = 0;
    let finish = case
        .operations
        .iter()
        .find(|op| op.path.op.0 == FINISH)
        .unwrap();
    for span in &finish.path.spans {
        let Span::Simultaneous { samples, .. } = span else {
            continue;
        };
        if !samples.iter().all(|p| p.kind == MoveKind::Cut) || samples.is_empty() {
            continue;
        }
        stations.push(samples[0].contact.unwrap().point.z);
        points += samples.len();
        length += samples
            .windows(2)
            .map(|pair| pair[0].tip.distance(pair[1].tip))
            .sum::<f64>();
    }
    let stepover = stations
        .windows(2)
        .map(|pair| (pair[0] - pair[1]).abs())
        .fold(0.0, f64::max);
    (stations.len(), stepover, length, points)
}

fn posted_finish(
    case: &Case,
    options: L4Options<'_>,
    geometry: (usize, f64, f64, usize),
) -> (String, BladeFinish) {
    let label = format!("{}/{}/{}", case.id, options.machine, options.dialect);
    let (passes, stepover_mm, cutting_length_mm, point_count) = geometry;
    let pitch = Tier::Fast.spacing_mm();
    let posted = post_case(case, options).unwrap_or_else(|error| panic!("{label}: {error}"));
    if case.id == BARREL_CASE_ID {
        assert!(posted.program.text.contains("conical barrel"), "{label}");
    }
    let replay = posted
        .replay(case, pitch)
        .unwrap_or_else(|error| panic!("{label}: {error}"));
    let mut metrics = replay.measure(case, pitch).unwrap();
    let program_time_s = metrics.cycle_time_s;
    super::assert_timing_agrees(&posted, program_time_s, &label);
    // Apply the existing finishing limit to the finish window after
    // the common stock-preparation operation in both programs.
    metrics.cycle_time_s = metrics.per_operation[FINISH].motion_window_s;
    assert_eq!(metrics.joint_velocity_warnings, Some(0), "{label}");
    assert!(
        replay.fidelity_gates.iter().all(|gate| gate.pass),
        "{label}"
    );
    let failed_gates = standard_gates(case, &metrics)
        .into_iter()
        .filter(|gate| !gate.pass)
        .map(|gate| {
            eprintln!("{label} gate failure {gate:?}");
            gate.name
        })
        .collect();
    let row = BladeFinish {
        passes,
        stepover_mm,
        cutting_length_mm,
        point_count,
        sweep_move_count: replay
            .sweep
            .motion
            .origins
            .iter()
            .filter(|origin| origin.op_id == FINISH)
            .count(),
        cycle_time_s: metrics.cycle_time_s,
        program_time_s,
        cusp_height_mm: metrics
            .cusp_height_mm
            .values()
            .map(|c| c.max_mm.unwrap())
            .fold(0.0, f64::max),
        coverage: metrics
            .cusp_height_mm
            .values()
            .map(|c| c.coverage)
            .fold(1.0, f64::min),
        gouge_max_mm: metrics.gouge_max_mm,
        gouge_volume_mm3: metrics.gouge_volume_mm3,
        collisions: metrics.collisions.len(),
        failed_gates,
    };
    eprintln!("{label} {row:?}");
    (label, row)
}

#[test]
#[ignore = "runs eight full blade stock replays at the fast-tier pitch"]
fn blade_barrel_posted_comparison() {
    let ball = prepared_ball_case().unwrap();
    let plan_start = Instant::now();
    let barrel = barrel_case().unwrap();
    let plan_s = plan_start.elapsed().as_secs_f64();
    eprintln!("Matched blade setup and planning {plan_s:.3} s");
    if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|v| v == "1") {
        assert!(plan_s <= 2.0, "blade barrel planning took {plan_s:.3} s");
    }

    let mut jobs = Vec::new();
    for case in [&barrel, &ball] {
        let findings = crate::metrics::validate(case).unwrap();
        assert!(
            findings.is_empty(),
            "{}: {} validation findings, first five: {:?}",
            case.id,
            findings.len(),
            &findings[..findings.len().min(5)]
        );
        let geometry = cut_geometry(case);
        for machine in ["xyzac-table-table", "xyzbc-head-table"] {
            for dialect in ["iso-tcp", "linuxcnc-tcp"] {
                jobs.push((
                    case,
                    L4Options {
                        machine,
                        dialect,
                        setup: None,
                        native_splines: false,
                    },
                    geometry,
                ));
            }
        }
    }
    let comparison: BTreeMap<_, _> = jobs
        .par_chunks(2)
        .flat_map_iter(|pair| {
            pair.iter()
                .map(|&(case, options, geometry)| posted_finish(case, options, geometry))
        })
        .collect();
    eprintln!("{}", serde_json::to_string_pretty(&comparison).unwrap());
    let baseline: BTreeMap<String, BladeFinish> = serde_json::from_str(BASELINE).unwrap();
    assert_eq!(comparison.len(), baseline.len());
    for (label, row) in &comparison {
        check_baseline(label, row, &baseline[label]);
    }
}
