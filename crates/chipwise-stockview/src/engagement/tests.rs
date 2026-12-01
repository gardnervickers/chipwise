use super::*;
use crate::{DexelStock, StockView, fixtures::*};
use chipwise_geom::Aabb3;
use chipwise_kinematics::Pose as SimPose;
use chipwise_sim::{
    stock::{
        PoseMove, StockShape,
        planning::{ProfileSlab, SlabRadius, sweep},
    },
    tool::Component,
};
use chipwise_toolpath::MoveKind;
use std::{collections::BTreeMap, hint::black_box, time::Instant};

const BLANK: Aabb3 = Aabb3 {
    min: Point3::new(-9.0, -9.0, -2.0),
    max: Point3::new(9.0, 9.0, 2.0),
};
const DENSITY: EngagementDensity = EngagementDensity {
    angular_samples: 144,
    axial_step_mm: 0.5,
    path_step_mm: None,
};

fn chronological_fixture(count: usize, tilted: bool) -> (PlanningStock, Vec<Motion>) {
    let at = |i: usize| {
        let t = 3.0 * PI * i as f64 / count as f64;
        let (s, c) = t.sin_cos();
        SimPose {
            tip: [5.0 * c, 5.0 * s, 0.0],
            axis: if tilted {
                axis(Vec3::new(0.01 * s, 0.0, 1.0)).get().to_array()
            } else {
                [0.0, 0.0, 1.0]
            },
        }
    };
    let poses: Vec<_> = (0..count)
        .map(|i| PoseMove {
            from: at(i),
            to: at(i + 1),
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: i,
            t0: i as f64,
            t1: (i + 1) as f64,
        })
        .collect();
    let sim = sweep(
        &poses,
        StockShape::Box {
            min: BLANK.min.to_array(),
            max: BLANK.max.to_array(),
        },
        &BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 4.0],
                radius: SlabRadius::Linear {
                    low: 2.0,
                    high: 2.0,
                },
                component: Component::Cutter,
            }],
        )]),
        settings(0.25),
        None,
    )
    .unwrap()
    .stock;
    let moves = poses
        .into_iter()
        .enumerate()
        .map(|(item, pose)| Motion {
            pose,
            kind: MoveKind::Cut,
            span: 0,
            item,
        })
        .collect();
    (sim, moves)
}

fn bits(engagement: &Engagement) -> Vec<u64> {
    let mut result = vec![
        engagement.max_angle_rad.to_bits(),
        engagement.ap_mm.to_bits(),
    ];
    let mut emit = |value: f64| result.push(value.to_bits());
    match engagement.heading {
        EngagementHeading::Lateral {
            forward,
            axial_fraction,
        } => {
            forward.get().to_array().into_iter().for_each(&mut emit);
            emit(axial_fraction);
        }
        EngagementHeading::Swing { reference } | EngagementHeading::Axial { reference, .. } => {
            reference.get().to_array().into_iter().for_each(&mut emit);
        }
    }
    engagement.ae_mm.into_iter().for_each(&mut emit);
    engagement
        .axial_extent_mm
        .into_iter()
        .flatten()
        .for_each(&mut emit);
    for band in &engagement.bands {
        band.axial_mm.into_iter().for_each(&mut emit);
        emit(band.sample_z_mm);
        emit(band.radius_mm);
        for interval in &band.angles {
            emit(interval.start_rad);
            emit(interval.end_rad);
        }
    }
    result
}

#[test]
fn engagement_batches_match_point_probes() {
    let stock = DexelStock::new(StockBlank::Box(BLANK), settings(0.25)).unwrap();
    let tool = ball(2.0, 4.0);
    let profile = tool.cutter().profile();
    let queries: Vec<_> = [Unit3::Z, axis(Vec3::new(0.4, -0.1, 1.0))]
        .into_iter()
        .flat_map(|axis| {
            [-2.0, -0.0, 1.8, 2.0, f64::NAN].map(|height| {
                (
                    Pose {
                        tip: p(7.5, -0.0, height),
                        axis,
                    },
                    Unit3::X,
                )
            })
        })
        .collect();

    for angular_samples in [8, 63, 64, 65, 144, 1000] {
        let density = EngagementDensity {
            angular_samples,
            ..DENSITY
        };
        let prepared = Prepared::new(profile, density, false).unwrap();
        let view: &dyn StockView = &stock;
        let results = view.engagement_batch(profile, &queries, density);
        assert_eq!(results.len(), queries.len());
        for ((pose, heading), batched) in queries.iter().zip(results) {
            let scalar = prepared.evaluate::<false>(
                *pose,
                heading.get(),
                Vec3::ZERO,
                None,
                Some((stock.pitch() / 2.0_f64.sqrt(), stock.blank())),
                Probes::scalar(|point| stock.contains(point)),
            );
            assert_eq!(scalar, batched);
            if let (Ok(scalar), Ok(batched)) = (scalar, batched) {
                assert_eq!(bits(&scalar), bits(&batched));
            }
        }
    }
    let invalid = EngagementDensity {
        angular_samples: 0,
        ..DENSITY
    };
    assert!(stock.engagement_batch(profile, &[], invalid).is_empty());
    assert_eq!(
        stock.engagement_batch(profile, &queries, invalid),
        queries
            .iter()
            .map(|&(pose, heading)| stock.engagement(profile, pose, heading, invalid))
            .collect::<Vec<_>>()
    );
}

#[test]
fn chronological_packets_match_point_probes_across_thread_counts() {
    let (sim, moves) = chronological_fixture(64, true);
    let replay = sim.engagement_replay();
    let tool = flat(2.0, 4.0);
    let profile = tool.cutter().profile();
    let blank = StockBlank::Box(BLANK);
    let axial_resolution = 0.25 / 2.0_f64.sqrt();
    let scalar =
        along_with::<false>(&sim, blank, &moves, profile, DENSITY, axial_resolution).unwrap();
    for threads in [1, 2, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let batched = pool
            .install(|| along(&sim, blank, &moves, profile, DENSITY, axial_resolution))
            .unwrap();
        assert_eq!(scalar, batched);
        for (scalar, batched) in scalar.iter().zip(&batched) {
            assert_eq!(scalar.time_s.to_bits(), batched.time_s.to_bits());
            assert_eq!(bits(&scalar.engagement), bits(&batched.engagement));
        }
    }
    let mut points = vec![
        BLANK.min.to_array(),
        BLANK.max.to_array(),
        [f64::NAN, 0.0, 0.0],
    ];
    points.extend(moves.iter().flat_map(|m| [m.pose.from.tip, m.pose.to.tip]));
    let mut seed = 0x4eb2_b1b0_9801_6d37_u64;
    points.extend((points.len()..1000).map(|_| {
        std::array::from_fn(|i| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            BLANK.min[i]
                + (BLANK.max[i] - BLANK.min[i]) * (seed >> 11) as f64 / (1_u64 << 53) as f64
        })
    }));
    for size in [0, 1, 3, 4, 5, 63, 64, 65, 1000] {
        let points = &points[..size];
        let mut flags = vec![true; size];
        for time in [
            -0.0,
            0.5,
            1.0_f64.next_down(),
            1.0,
            1.0_f64.next_up(),
            31.0,
            64.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            replay.removed_before_batch(points, time, &mut flags);
            assert!(
                points
                    .iter()
                    .zip(&flags)
                    .all(|(&point, &batch)| replay.removed_before(point, time) == batch)
            );
            sim.contains_batch(points, time, &mut flags);
            assert!(
                points
                    .iter()
                    .zip(&flags)
                    .all(|(&point, &batch)| sim.contains(point, time) == batch)
            );
        }
    }
}

#[test]
#[ignore = "release timing of scalar and packet engagement"]
fn stock_batch_timing() {
    let (sim, moves) = chronological_fixture(600, false);
    let tool = flat(2.0, 4.0);
    let profile = tool.cutter().profile();
    let blank = StockBlank::Box(BLANK);
    let axial_resolution = 0.25 / 2.0_f64.sqrt();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(rayon::current_num_threads())
        .build()
        .unwrap();
    pool.install(|| {
        let scalar = || along_with::<false>(&sim, blank, &moves, profile, DENSITY, axial_resolution).unwrap();
        let batch = || along(&sim, blank, &moves, profile, DENSITY, axial_resolution).unwrap();
        assert_eq!(scalar(), batch());
        let mut trials = [[0.0; 7]; 2];
        for trial in 0..trials[0].len() {
            for index in [trial % 2, 1 - trial % 2] {
                let start = Instant::now();
                for _ in 0..4 {
                    black_box(if index == 0 { scalar() } else { batch() });
                }
                trials[index][trial] = start.elapsed().as_secs_f64() * 1000.0 / 4.0;
            }
        }
        let [scalar_ms, batch_ms] = trials.map(|mut durations| {
            durations.sort_unstable_by(f64::total_cmp);
            durations[durations.len() / 2]
        });
        println!(
            "stock engagement, {} poses, median of seven alternating trials: {scalar_ms:.3} ms scalar, {batch_ms:.3} ms batch, {:.2}×",
            moves.len(),
            scalar_ms / batch_ms,
        );
    });
}

#[test]
#[ignore = "release timing of stock snapshot pose queries"]
fn stock_pose_backend_timing() {
    let stock = DexelStock::new(StockBlank::Box(BLANK), settings(0.25)).unwrap();
    let tool = flat(2.0, 4.0);
    let profile = tool.cutter().profile();
    let queries: Vec<_> = (0..600)
        .map(|i| {
            let angle = 3.0 * PI * f64::from(i) / 600.0;
            let (sin, cos) = angle.sin_cos();
            (
                Pose {
                    tip: p(8.2 * cos, 8.2 * sin, -0.25),
                    axis: Unit3::Z,
                },
                Unit3::X,
            )
        })
        .collect();
    let scalar = || {
        queries
            .iter()
            .map(|&(pose, heading)| stock.engagement(profile, pose, heading, DENSITY).unwrap())
            .collect::<Vec<_>>()
    };
    let batch = || {
        stock
            .engagement_batch(profile, &queries, DENSITY)
            .into_iter()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
    };
    assert_eq!(scalar(), batch());
    let mut trials = [[0.0; 7]; 2];
    for trial in 0..trials[0].len() {
        for index in [trial % 2, 1 - trial % 2] {
            let start = Instant::now();
            for _ in 0..4 {
                black_box(if index == 0 { scalar() } else { batch() });
            }
            trials[index][trial] = start.elapsed().as_secs_f64() * 1000.0 / 4.0;
        }
    }
    let [scalar, batch] = trials.map(|mut durations| {
        durations.sort_unstable_by(f64::total_cmp);
        durations[durations.len() / 2]
    });
    println!("stock snapshot engagement (600): scalar {scalar:.3} ms, batch {batch:.3} ms");
}
