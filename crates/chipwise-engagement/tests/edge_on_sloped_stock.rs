//! A manufactured 3D stock case with a closed-form roof and a drilled hole.
//! Compare the sampled edge model to direct quadrature on the physical ball
//! and shank. The reference does not query any production engagement/sweep.

use chipwise_engagement::edge_force::{
    EdgeForceModel, EdgeStation, ForceCoefficients, RevolutionLoads, Rotation, Tooth,
};
use chipwise_engagement::swept_stock::StockColumns;
use chipwise_engagement::{Bounds, EngagementModel, Move, Point, Settings, Shape, Tool};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const R: f64 = 3.0;
const FLUTE: f64 = 5.0;
const TWIST: f64 = 0.28; // rad/mm, about the tool axis
const FEED: f64 = 0.075; // mm per tooth passage
const K: ForceCoefficients = ForceCoefficients {
    shear_n_per_mm2: [780.0, 215.0, -85.0],
    edge_n_per_mm: [4.0, 1.75, 0.85],
};
const START: Point = [-7.0, -5.0, 0.8];
const END: Point = [7.0, 5.0, -4.8];
const HOLE: [f64; 2] = [1.3, 1.15];
const HOLE_R: f64 = 0.9;
const HOLE_BOTTOM: f64 = -2.8;
const TOOTH_PHASES: [f64; 2] = [0.13, PI + 0.13];

fn roof(x: f64, y: f64) -> f64 {
    0.7 + 0.25 * x - 0.17 * y
}

struct SlopingBillet;

impl StockColumns for SlopingBillet {
    fn bounds(&self) -> Bounds {
        Bounds {
            min: [-12.0, -12.0, -10.0],
            max: [12.0, 12.0, 6.0],
        }
    }
    fn intervals_into(&self, x: f64, y: f64, low: f64, high: f64, out: &mut Vec<[f64; 2]>) {
        out.clear();
        let z0 = low.max(-10.0);
        let z1 = high.min(roof(x, y));
        if x.abs() <= 12.0 && y.abs() <= 12.0 && z0 < z1 {
            out.push([z0, z1]);
        }
    }
}

fn program() -> EngagementModel<SlopingBillet> {
    let flat = Tool {
        shape: Shape::Flat,
        radius: HOLE_R,
        flute_length: 8.0,
    };
    let ball = Tool {
        shape: Shape::Ball,
        radius: R,
        flute_length: FLUTE,
    };
    let drill = Move {
        from: [HOLE[0], HOLE[1], 6.0],
        to: [HOLE[0], HOLE[1], HOLE_BOTTOM],
        dir: 1,
        tool: Some(flat),
        rapid: false,
    };
    let ramp = Move {
        from: START,
        to: END,
        dir: 1,
        tool: Some(ball),
        rapid: false,
    };
    EngagementModel::from_columns(SlopingBillet, vec![drill, ramp], Settings::default()).unwrap()
}

fn edge_model(n_ball: usize, n_wall: usize) -> EdgeForceModel {
    let mut stations = Vec::new();
    // The simulated stations are uniformly spaced in meridian arclength.
    for i in 0..n_ball {
        let angle = FRAC_PI_2 * (i as f64 + 0.5) / n_ball as f64;
        let (s, c) = angle.sin_cos();
        let radius = R * s;
        let height = R * (1.0 - c);
        let width = R * FRAC_PI_2 / n_ball as f64;
        stations.push(EdgeStation {
            radius_mm: radius,
            height_mm: height,
            phase_offset_rad: TWIST * height,
            normal: [s, -c],
            width_mm: width,
            edge_length_mm: width * (radius * TWIST * s).hypot(1.0),
            feed_per_passage_mm: FEED,
        });
    }
    let width = (FLUTE - R) / n_wall as f64;
    for i in 0..n_wall {
        let height = R + width * (i as f64 + 0.5);
        stations.push(EdgeStation {
            radius_mm: R,
            height_mm: height,
            phase_offset_rad: TWIST * height,
            normal: [1.0, 0.0],
            width_mm: width,
            edge_length_mm: width * (R * TWIST).hypot(1.0),
            feed_per_passage_mm: FEED,
        });
    }
    let teeth = TOOTH_PHASES.map(|phase| Tooth {
        phase_offset_rad: phase,
        stations: stations.clone(),
    });
    EdgeForceModel::new(teeth.to_vec(), K, Rotation::Clockwise).unwrap()
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

struct SurfaceStrip {
    r: f64,
    h: f64,
    dr: f64,
    dh: f64,
    meridian_length: f64,
}

fn reference_strips() -> Vec<SurfaceStrip> {
    // Integrate in sqrt(height) on the sphere rather than the model's
    // polar-angle stations. r(t)=t*sqrt(2R-t²) has regular derivatives at the pole.
    let n = 1024;
    let dt = R.sqrt() / n as f64;
    let mut strips = Vec::new();
    for i in 0..n {
        let t = (i as f64 + 0.5) * dt;
        let root = (2.0 * R - t * t).sqrt();
        let dr = (2.0 * R - 2.0 * t * t) / root * dt;
        let dh = 2.0 * t * dt;
        strips.push(SurfaceStrip {
            r: t * root,
            h: t * t,
            dr,
            dh,
            meridian_length: dr.hypot(dh),
        });
    }
    let dh = (FLUTE - R) / 512.0;
    for i in 0..512 {
        strips.push(SurfaceStrip {
            r: R,
            h: R + (i as f64 + 0.5) * dh,
            dr: 0.0,
            dh,
            meridian_length: dh,
        });
    }
    strips
}

fn reference(strips: &[SurfaceStrip], fraction: f64, phase: f64) -> [f64; 4] {
    let step: Point = std::array::from_fn(|k| END[k] - START[k]);
    let tip: Point = std::array::from_fn(|k| START[k] + step[k] * fraction);
    let speed = dot(step, step).sqrt();
    let direction = step.map(|v| v / speed);
    let mut load = [0.0; 4];
    for tooth in TOOTH_PHASES {
        for strip in strips {
            let (sin, cos) = (tooth + TWIST * strip.h - phase).sin_cos();
            let arm = [strip.r * cos, strip.r * sin, strip.h];
            let [x, y, z] = std::array::from_fn(|k| tip[k] + arm[k]);
            if z > roof(x, y) || ((x - HOLE[0]).hypot(y - HOLE[1]) < HOLE_R && z >= HOLE_BOTTOM) {
                continue;
            }
            // The ball+shank envelope is convex. For a straight ramp its
            // advancing support plane lies wholly ahead of the earlier
            // envelope, so membership in roof minus pilot hole suffices.
            let theta = [-sin, cos, 0.0];
            let meridian =
                [strip.dr * cos, strip.dr * sin, strip.dh].map(|v| v / strip.meridian_length);
            let outward = cross(theta, meridian);
            let penetration = dot(direction, outward);
            if penetration <= 0.0 {
                continue;
            }
            let d_area = FEED * penetration * strip.meridian_length;
            let d_length = strip.meridian_length.hypot(strip.r * TWIST * strip.dh);
            let [t, n, b] = std::array::from_fn(|k| {
                d_area * K.shear_n_per_mm2[k] + d_length * K.edge_n_per_mm[k]
            });
            // Clockwise rotation gives an opposing load along +theta.
            let df: Point =
                std::array::from_fn(|k| t * theta[k] - n * outward[k] + b * meridian[k]);
            for k in 0..3 {
                load[k] += df[k];
            }
            load[3] += cross(arm, df)[2] / 1000.0;
        }
    }
    load
}

fn reference_revolution(strips: &[SurfaceStrip], fraction: f64) -> ([f64; 4], f64) {
    let n = 720;
    let mut mean = [0.0; 4];
    let mut peak: f64 = 0.0;
    for i in 0..n {
        let load = reference(strips, fraction, TAU * (i as f64 + 0.5) / n as f64);
        for k in 0..4 {
            mean[k] += load[k] / n as f64;
        }
        peak = peak.max(load[0].hypot(load[1]).hypot(load[2]));
    }
    (mean, peak)
}

fn summary(result: &RevolutionLoads) -> [f64; 4] {
    let [x, y, z] = result.mean.force_world_n;
    [x, y, z, result.mean.torque_nm]
}

#[test]
fn helical_ball_edges_on_a_sloping_drilled_roof_converge_in_signed_force_torque_and_peak() {
    let stock = program();
    let strips = reference_strips();
    let coarse = edge_model(5, 3);
    let fine = edge_model(256, 96);
    let mid = 0.5;
    let (expected, peak) = reference_revolution(&strips, mid);
    let c = coarse.over_revolution(&stock, 1, mid, 18).unwrap();
    let f = fine.over_revolution(&stock, 1, mid, 180).unwrap();
    let coarse_force = summary(&c);
    let fine_force = summary(&f);
    for k in 0..4 {
        let tolerance = 0.008 * expected[k].abs().max(if k == 3 { 0.001 } else { 1.0 });
        assert!(
            (fine_force[k] - expected[k]).abs() < tolerance,
            "component {k}: coarse {}, fine {}, reference {} ± {tolerance}",
            coarse_force[k],
            fine_force[k],
            expected[k]
        );
    }
    assert!(
        (f.peak_norm_n - peak).abs() < 0.008 * peak,
        "peak: coarse {}, fine {}, reference {peak}",
        c.peak_norm_n,
        f.peak_norm_n
    );
    let force_error = |v: [f64; 4]| {
        (v[0] - expected[0])
            .hypot(v[1] - expected[1])
            .hypot(v[2] - expected[2])
    };
    assert!(force_error(fine_force) < 0.2 * force_error(coarse_force));
    assert!((f.peak_norm_n - peak).abs() < 0.2 * (c.peak_norm_n - peak).abs());
    assert!((fine_force[3] - expected[3]).abs() < 0.2 * (coarse_force[3] - expected[3]).abs());

    // A phase-resolved check catches world-frame errors hidden by a full revolution.
    for (fraction, phase) in [(0.43, 0.31), (0.5, 0.70), (0.57, 2.04)] {
        let sample = fine.at_phase(&stock, 1, fraction, phase).unwrap();
        let expected = reference(&strips, fraction, phase);
        let [x, y, z] = sample.force_world_n;
        for (k, actual) in [x, y, z, sample.torque_nm].into_iter().enumerate() {
            let tolerance = if k == 3 { 0.002 } else { 1.0 };
            assert!(
                (actual - expected[k]).abs() < tolerance,
                "f={fraction}, phase={phase}, component {k}: {actual} vs {}",
                expected[k]
            );
        }
    }
}
