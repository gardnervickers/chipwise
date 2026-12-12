use super::*;
use crate::{DexelStock, StockView, fixtures::*, measure::Engage};
use chipwise_dexel::{
    stock::{
        PoseMove, StockShape,
        planning::{ProfileSlab, SlabRadius, sweep},
    },
    tool::Component,
};
use chipwise_geom::Aabb3;
use chipwise_geom::array::Pose as SimPose;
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
            distance_mm: [item as f64, (item + 1) as f64],
            pose,
            ends: [pose.from, pose.to].map(|end| Pose {
                tip: chipwise_geom::Point3::from_array(end.tip),
                axis: Unit3::new(chipwise_geom::Vec3::from_array(end.axis)).unwrap(),
            }),
            kind: MoveKind::Cut,
            span: 0,
            item,
        })
        .collect();
    (sim, moves)
}

fn summary_bits(engagement: EngagementSummary) -> Vec<u64> {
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
    result
}

fn bits(engagement: &Engagement) -> Vec<u64> {
    let mut result = summary_bits(EngagementSummary::from(engagement));
    let mut emit = |value: f64| result.push(value.to_bits());
    for band in &engagement.bands {
        band.axial_mm.into_iter().for_each(&mut emit);
        band.radial_mm.into_iter().for_each(&mut emit);
        band.slope.into_iter().for_each(&mut emit);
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
fn mask_transitions_match_adjacent_sectors_across_word_boundaries() {
    for len in [1, 8, 63, 64, 65, 127, 128, 129] {
        let occupied: Vec<_> = (0..len).map(|i| (i % 7 < 3) ^ (i >= 64)).collect();
        let masks: Vec<_> = occupied
            .chunks(64)
            .map(|word| {
                word.iter()
                    .enumerate()
                    .fold(0, |mask, (i, &inside)| mask | (u64::from(inside) << i))
            })
            .collect();
        let expected: Vec<_> = (1..len)
            .filter(|&i| occupied[i - 1] != occupied[i])
            .collect();
        assert_eq!(
            probes::transitions(&masks, len).collect::<Vec<_>>(),
            expected
        );
    }
}

// Frozen from the full evaluator before adding the summary-only path.
#[test]
fn full_engagement_matches_original_intervals_and_summary() {
    let blank = StockBlank::Box(bounds(p(-6.0, 0.5, -2.0), p(6.0, 4.0, 1.0)));
    let stock = DexelStock::new(blank, settings(0.25)).unwrap();
    let tool = flat(1.0, 2.0);
    let tools = table(&[("t", tool.clone())]);
    let density = EngagementDensity {
        angular_samples: 8,
        axial_step_mm: 1.0,
        path_step_mm: None,
    };
    let pose = Pose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };
    let static_wall = stock
        .engagement(tool.profile(), pose, Unit3::X, density)
        .unwrap();
    let job = path(
        "reverse",
        "t",
        vec![lines(
            Unit3::Z,
            &[p(-3.0, 0.0, 0.0), p(3.0, 0.0, 0.0), p(-3.0, 0.0, 0.0)],
        )],
    );
    let (_, samples) = stock
        .commit_with_engagement(&job, &tools, crate::CommitOptions::default(), density)
        .unwrap();
    let side = EngagementBand {
        axial_mm: [0.0, 1.0],
        radial_mm: [1.0, 1.0],
        slope: Some(0.0),
        sample_z_mm: 0.5,
        radius_mm: 1.0,
        resolution: BandResolution::Resolved,
        angles: vec![AngleInterval {
            start_rad: f64::from_bits(0x3fe0_b090_e5f5_45ee),
            end_rad: f64::from_bits(0x3ff9_08d9_58ef_e8ed),
        }],
    };
    let angle = f64::from_bits(0x3ff0_b090_e5f5_45f6);
    let wall = Engagement {
        heading: EngagementHeading::Lateral {
            forward: Unit3::X,
            axial_fraction: 0.0,
        },
        bands: vec![
            EngagementBand {
                axial_mm: [0.0, 0.0],
                radial_mm: [0.0, 1.0],
                slope: None,
                sample_z_mm: 0.0,
                radius_mm: 0.5,
                resolution: BandResolution::Unresolved,
                angles: vec![],
            },
            side,
            EngagementBand {
                axial_mm: [1.0, 2.0],
                radial_mm: [1.0, 1.0],
                slope: Some(0.0),
                sample_z_mm: 1.5,
                radius_mm: 1.0,
                resolution: BandResolution::Resolved,
                angles: vec![],
            },
        ],
        max_angle_rad: angle,
        summary_uses_unresolved: false,
        axial_extent_mm: Some([0.0, 1.0]),
        ap_mm: 1.0,
        // Compute cosine on this platform's libm from the frozen immersion bits.
        ae_mm: Some(1.0 - angle.cos()),
    };
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[0].time_s.to_bits(), 0.3_f64.to_bits());
    assert_eq!(samples[1].time_s.to_bits(), (0.6 + 0.6 * 0.5_f64).to_bits());
    for full in [&static_wall, &samples[0].engagement] {
        assert_eq!(full, &wall);
        assert_eq!(bits(full), bits(&wall));
    }
    let mut air = wall;
    air.heading = EngagementHeading::Lateral {
        forward: -Unit3::X,
        axial_fraction: 0.0,
    };
    air.bands[1].angles.clear();
    air.max_angle_rad = 0.0;
    air.ae_mm = Some(0.0);
    air.ap_mm = 0.0;
    air.axial_extent_mm = None;
    assert_eq!(samples[1].engagement, air);
    // The heading's perpendicular zero components can be signed by the math backend.
    assert_eq!(&bits(&samples[1].engagement)[6..], &bits(&air)[6..]);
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
        for (&(pose, heading), batched) in queries.iter().zip(results) {
            let packet = prepared
                .at_with::<true, true>(&stock, pose, heading, None)
                .map(Evaluated::into_full);
            assert_eq!(packet, batched);
            if let (Ok(scalar), Ok(batched)) = (batched, packet) {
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
fn snapshot_summaries_match_single_pose_bits_across_thread_counts() {
    let blank = StockBlank::Box(BLANK);
    let analytic = AnalyticStock::new(blank, 0.01).unwrap();
    let stock = DexelStock::new(blank, settings(0.25)).unwrap();
    let tool = ball(2.0, 4.0);
    let profile = tool.cutter().profile();
    let queries: Vec<_> = (0..48)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / 48.0).sin_cos();
            let pose = Pose {
                tip: p(8.2 * cos, 8.2 * sin, if i == 11 { f64::NAN } else { -0.25 }),
                axis: if i % 2 == 0 {
                    Unit3::Z
                } else {
                    axis(p(0.25, -0.1, 1.0))
                },
            };
            (pose, [Unit3::X, -Unit3::Y, -pose.axis][i as usize % 3])
        })
        .collect();
    for view in [&analytic as &dyn Engage, &stock] {
        let single: Vec<_> = queries
            .iter()
            .map(|&(pose, heading)| {
                view.engagement(profile, pose, heading, DENSITY)
                    .map(|full| EngagementSummary::from(&full))
            })
            .collect();
        for threads in [1, 8] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let batch = pool.install(|| view.engagement_summary_batch(profile, &queries, DENSITY));
            assert_eq!(batch, single);
            for (batch, single) in batch.into_iter().zip(&single) {
                if let (Ok(batch), Ok(single)) = (batch, single) {
                    assert_eq!(summary_bits(batch), summary_bits(*single));
                }
            }
        }
    }
}

#[test]
fn chronological_packets_match_point_probes_across_thread_counts() {
    let (sim, moves) = chronological_fixture(64, true);
    let replay = sim.engagement_replay();
    let tool = flat(2.0, 4.0);
    let profile = tool.cutter().profile();
    let blank = StockBlank::Box(BLANK);
    let axial_resolution = 0.25 / 2.0_f64.sqrt();
    let scalar = along_with::<false, true, _>(
        &sim,
        Some(blank),
        &moves,
        profile,
        DENSITY,
        axial_resolution,
        None,
        full_sample,
    )
    .unwrap();
    for threads in [1, 2, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let batched = pool
            .install(|| {
                along(
                    &sim,
                    Some(blank),
                    &moves,
                    profile,
                    DENSITY,
                    axial_resolution,
                )
            })
            .unwrap();
        assert_eq!(scalar, batched);
        for (scalar, batched) in scalar.iter().zip(&batched) {
            assert_eq!(scalar.time_s.to_bits(), batched.time_s.to_bits());
            assert_eq!(bits(&scalar.engagement), bits(&batched.engagement));
        }
        let summaries = pool
            .install(|| {
                along_summary(
                    &sim,
                    Some(blank),
                    &moves,
                    profile,
                    DENSITY,
                    axial_resolution,
                )
            })
            .unwrap();
        assert_eq!(summaries.samples().len(), scalar.len());
        for (summary, original) in summaries.samples().iter().zip(&scalar) {
            assert_eq!(
                (summary.span, summary.item, summary.lowered_move),
                (original.span, original.item, original.lowered_move)
            );
            assert_eq!(summary.time_s.to_bits(), original.time_s.to_bits());
            let expected = EngagementSummary::from(&original.engagement);
            assert_eq!(summary.engagement, expected);
            assert_eq!(summary_bits(summary.engagement), summary_bits(expected));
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
        let scalar = || along_with::<false, true, _>(&sim, Some(blank), &moves, profile, DENSITY, axial_resolution, None, full_sample).unwrap();
        let batch = || along(&sim, Some(blank), &moves, profile, DENSITY, axial_resolution).unwrap();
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
fn engaged_flanks_match_filtered_full_engagement() {
    let stock = DexelStock::new(StockBlank::Box(BLANK), settings(0.25)).unwrap();
    let tool = flat(2.0, 4.0);
    let profile = tool.cutter().profile();
    let queries: Vec<_> = (0..64)
        .map(|i| {
            let pose = Pose {
                tip: p(8.2 - f64::from(i) * 0.30, 0.0, -1.0),
                axis: Unit3::Z,
            };
            let heading = if i % 2 == 0 { Unit3::X } else { Unit3::Z };
            (pose, heading)
        })
        .collect();
    let expected = stock.engagement_batch(profile, &queries, DENSITY);
    for height in [0.0, 0.51, 2.0] {
        let filtered: Vec<_> = expected
            .iter()
            .map(|result| {
                let engagement = result.as_ref().unwrap();
                engagement
                    .bands
                    .iter()
                    .filter(|band| {
                        engagement.ae_mm.is_some()
                            && band.sample_z_mm > height
                            && band.axial_mm[0] < band.axial_mm[1]
                            && !band.angles.is_empty()
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(filtered.iter().any(|bands| !bands.is_empty()));
        let actual: Vec<_> = stock
            .engaged_flanks_above(profile, &queries, DENSITY, height)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(actual, filtered);
    }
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

#[test]
#[ignore = "release timing of full and summary-only snapshot queries"]
fn stock_summary_batch_timing() {
    let stock = DexelStock::new(StockBlank::Box(BLANK), settings(0.25)).unwrap();
    let tool = flat(2.0, 4.0);
    let profile = tool.cutter().profile();
    let queries: Vec<_> = (0..600)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / 600.0).sin_cos();
            (
                Pose {
                    tip: p(8.2 * cos, 8.2 * sin, -0.25),
                    axis: Unit3::Z,
                },
                Unit3::X,
            )
        })
        .collect();
    rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap().install(|| {
        let full = || stock.engagement_batch(profile, &queries, DENSITY);
        let summary = || stock.engagement_summary_batch(profile, &queries, DENSITY);
        let packet_full = || Prepared::batch(&stock, profile, &queries, DENSITY, |prepared, pose, heading| {
            prepared.at_with::<true, true>(&stock, pose, heading, None).map(Evaluated::into_full)
        });
        let expected: Vec<_> = full().into_iter().map(|full| full.map(|full| EngagementSummary::from(&full))).collect();
        assert_eq!(summary(), expected);
        assert_eq!(packet_full(), full());
        let run = |index| match index {
            0 => drop(black_box(full())),
            1 => drop(black_box(summary())),
            _ => drop(black_box(packet_full())),
        };
        let mut trials = [[0.0; 9]; 3];
        for trial in 0..trials[0].len() {
            for index in [trial % 3, (trial + 1) % 3, (trial + 2) % 3] {
                let start = Instant::now();
                for _ in 0..4 {
                    run(index);
                }
                trials[index][trial] = start.elapsed().as_secs_f64() * 1000.0 / 4.0;
            }
        }
        let [full, summary, packet_full] = trials.map(|mut durations| {
            durations.sort_unstable_by(f64::total_cmp);
            durations[durations.len() / 2]
        });
        println!("snapshot engagement (600 poses, 1 thread, median of 9 alternating runs): engagement_batch {full:.3} ms, summary {summary:.3} ms, full with batched probes {packet_full:.3} ms");
    });
}

#[test]
fn adaptive_probes_are_ordered_independently_of_worker_count() {
    let (sim, moves) = chronological_fixture(32, true);
    let tool = flat(2.0, 4.0);
    let density = EngagementDensity {
        path_step_mm: Some(0.6),
        angular_samples: 24,
        ..DENSITY
    };
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                along_adaptive(
                    &sim,
                    Some(StockBlank::Box(BLANK)),
                    &moves,
                    tool.cutter().profile(),
                    density,
                    0.18,
                    0.1,
                )
                .unwrap()
            })
    };
    let samples = run(1);
    assert_eq!(samples, run(4));
    assert!(samples.windows(2).all(|s| s[0].time_s < s[1].time_s));
    for group in samples.chunk_by(|a, b| a.lowered_move == b.lowered_move) {
        let sum: f64 = group.iter().map(|s| s.interval_fraction).sum();
        assert!((sum - 1.0).abs() < 1e-12);
    }
}

#[test]
fn refinement_cannot_exceed_the_shared_path_budget() {
    let budget = std::sync::atomic::AtomicUsize::new(0);
    let result = adaptive::refine(
        1,
        0.1,
        &budget,
        |_| panic!("must reserve before probing"),
        |_, _| (),
    );
    assert!(matches!(result, Err(StockError::LimitExceeded(_))));
}

#[test]
fn tip_support_requires_stock_above_each_engaged_sector() {
    // A prior pass clears the negative angles from its floor upwards.
    // Changing that floor by less than a cell can turn a supported wall
    // into a mixture of wall and a residual sliver on the cleared side.
    let tool = flat(1.0, 2.0);
    let density = EngagementDensity {
        angular_samples: 48,
        axial_step_mm: 0.1,
        path_step_mm: None,
    };
    let cutter = Prepared::new(tool.profile(), density, false).unwrap();
    let engagement = |floor: f64, top: f64| {
        let inside = |point: Point3| point.z <= top;
        let occupied = |point: Point3| inside(point) && (point.y >= 0.0 || point.z < floor);
        cutter
            .evaluate::<false, true>(
                Pose {
                    tip: Point3::ZERO,
                    axis: Unit3::Z,
                },
                Vec3::X,
                Vec3::ZERO,
                None,
                None,
                Some((0.125, &inside)),
                Probes {
                    prior: None,
                    point: occupied,
                    batch: None::<fn(&[Point3], &mut [bool])>,
                },
            )
            .unwrap()
            .into_full()
    };
    let engaged = |e: &Engagement| {
        e.bands
            .iter()
            .filter(|b| !b.angles.is_empty())
            .map(|b| b.resolution)
            .collect::<Vec<_>>()
    };
    // Same-floor material below the cutter alone is irrelevant. The last
    // ring at 0.95 also straddles the known top of the blank, not a floor.
    let wall = engagement(0.0, 1.0);
    assert_eq!(engaged(&wall), vec![BandResolution::Resolved; 10]);
    check(wall.max_angle_rad, PI / 2.0, 0.003);
    // A thin remnant overlaps an otherwise supported wall. Keep the
    // sampled sliver visible. The summary is for the resolved rings.
    let mixed = engagement(0.08, 1.0);
    let rings = engaged(&mixed);
    assert_eq!(rings[0], BandResolution::Unresolved);
    assert!(rings[1..].iter().all(|r| *r == BandResolution::Resolved));
    assert!(!mixed.summary_uses_unresolved);
    check(mixed.max_angle_rad, PI / 2.0, 0.003);
    let thin = engagement(0.0, 0.08);
    assert_eq!(engaged(&thin), vec![BandResolution::Unresolved]);
    assert!(thin.summary_uses_unresolved);
}

#[test]
fn meridian_endpoints_follow_the_directed_profile_and_midpoint_slope() {
    let slot = chipwise_cutter::CutterShape::TSlot {
        diameter: 4.,
        width: 1.,
        neck_diameter: 2.,
    }
    .profile(3.)
    .unwrap();
    let bands = rings(&slot, 0.5).unwrap();
    assert_eq!(bands[0].radial, [0., 0.5]);
    assert_eq!(bands[4].radial, [2., 2.]);
    assert_eq!(bands[6].radial, [2., 1.5]);
    assert_eq!(bands[7].radial, [1.5, 1.]);
    assert!(matches!(bands[0].surface, RingKind::Face(-1.)));
    assert!(matches!(bands[7].surface, RingKind::Face(1.)));
    let ball = chipwise_cutter::CutterShape::Ball { diameter: 4. }
        .profile(3.)
        .unwrap();
    let first = rings(&ball, 1.).unwrap()[0];
    check(first.radial[0], 0., 1e-12);
    check(first.radial[1], 3.0_f64.sqrt(), 1e-12);
    let RingKind::Side(slope) = first.surface else {
        panic!("expected a spherical band")
    };
    // dr/dz = (2-z)/sqrt(4-(2-z)^2) evaluated at z=0.5.
    check(slope, 1.5 / 1.75_f64.sqrt(), 1e-12);
}
