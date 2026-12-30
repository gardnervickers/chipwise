//! Set CHIPWISE_PROOF_PAIRS=30 for the paired benchmark. The ordinary
//! regression checks the same decisions on a smaller input.
//!
//! `env CHIPWISE_PROOF_PAIRS=30 cargo test --locked --profile quick -p chipwise-dexel --lib paired_index_and_reference -- --nocapture`
//!
//! The output columns are proof, pair, indexed, strokes, build ns,
//! first-batch ns, reused-prefix batch ns, work units, index bytes.
//! Both methods use the same immutable trees and analytical oracle.
//! Only the indexed traversal may reject a subtree by its bounds.
use super::*;
use std::time::Instant;

#[test]
fn paired_index_and_reference() {
    let pairs = std::env::var("CHIPWISE_PROOF_PAIRS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1usize);
    let n = if pairs > 1 { 8192 } else { 257 };
    let profile = cutter(0.4);
    let build = || {
        let mut stock = blank([-2., -2., -2.], [2., n as f64 + 2., 2.]);
        let mut budget = work();
        for i in 0..n {
            let y = i as f64;
            stock
                .push(line(&profile, [-1., y, 0.], [1., y, 0.], true), &mut budget)
                .unwrap();
        }
        (stock, budget.stats())
    };
    let (stock, _) = build();
    let queries: Vec<_> = (0..32)
        .map(|i| {
            let y = (i * 113 % n) as f64;
            let (dy, expected) = match i % 4 {
                0 => (0., Class::Air),
                1 => (0.5, Class::Solid),
                2 => (0.4, Class::Unknown(Reason::Boundary)),
                _ => (0.1, Class::Air),
            };
            (
                Bounds {
                    min: [-0.5, y + dy - 0.01, 0.2],
                    max: [0.5, y + dy + 0.01, 1.],
                },
                expected,
            )
        })
        .collect();
    let run = |stock: &Prefix, indexed| {
        let mut budget = work();
        let now = Instant::now();
        for &(region, expected) in &queries {
            assert_eq!(
                stock.classify_with(region, &mut budget, indexed).unwrap(),
                expected
            );
        }
        (now.elapsed().as_nanos(), budget.stats().work)
    };
    for i in 0..pairs {
        let now = Instant::now();
        let (cold, stats) = build();
        let build_ns = now.elapsed().as_nanos();
        let order = [i % 2 == 0, i % 2 != 0];
        for indexed in order {
            let (cold_ns, units) = run(&cold, indexed);
            let (warm_ns, warm_units) = run(&stock, indexed);
            assert_eq!(units, warm_units);
            if indexed {
                assert!(units < 32 * 100);
            }
            eprintln!(
                "proof,{i},{indexed},{n},{build_ns},{cold_ns},{warm_ns},{units},{}",
                stats.peak_bytes
            );
        }
    }
}

#[test]
fn a_remote_holder_neither_widens_every_leaf_nor_disappears_on_tilt() {
    let assembly = Profile::from_slabs(
        &[
            cylinder(0.25, 0., 3., Component::Cutter),
            cylinder(0.6, 3., 8., Component::Shank),
            cylinder(28., 8., 15., Component::Holder),
        ],
        0.,
    )
    .unwrap();
    let mut stock = blank([-1., -1., -1.], [1., 60., 2.]);
    for i in 0..256 {
        let y = i as f64 * 0.2;
        stock
            .push(
                line(&assembly, [-2., y, 0.], [2., y, 0.], true),
                &mut work(),
            )
            .unwrap();
    }
    let point = Bounds::point([0., -0.5, 1.]);
    let mut indexed = work();
    assert_eq!(stock.classify(point, &mut indexed), Ok(Class::Solid));
    assert_eq!(
        stock.classify_with(point, &mut work(), false),
        Ok(Class::Solid)
    );
    assert!(indexed.stats().work < 32);
    let holder = Stroke {
        profile: assembly,
        from: Pose {
            tip: [-10., -20., 0.],
            axis: [1., 0., 0.],
        },
        end: [-10., -19., 0.],
        error: 0.,
        cutting: false,
    };
    stock.push(holder, &mut work()).unwrap();
    assert_eq!(
        stock.classify(point, &mut work()),
        Ok(Class::Unknown(Reason::Contact))
    );
}

#[test]
fn wrong_level_requires_only_one_search_of_a_dense_prefix() {
    let f = cutter(1.);
    let mut stock = blank([-2.; 3], [2.; 3]);
    let n = 4096;
    for i in 0..n {
        let z = -(i as f64 + 1.) / (n as f64);
        stock
            .push(line(&f, [-1., 0., z], [1., 0., z], true), &mut work())
            .unwrap();
    }
    let mut query = work();
    let stroke = line(&f, [0., 0., 4.], [0.; 3], false);
    assert!(stroke.axial_withdrawal(true));
    assert!(!stroke.axial_withdrawal(false));
    let policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.,
        allow_retrace: false,
    };
    let start = Instant::now();
    assert_eq!(stock.landing(&stroke, policy, &mut query), Ok(false));
    let elapsed = start.elapsed();
    if std::env::var_os("CHIPWISE_PROOF_PAIRS").is_some() {
        eprintln!(
            "wrong-level {} strokes {} work {:?}",
            n,
            query.stats().work,
            elapsed
        );
    }
    assert!(query.stats().work <= n * 6);
}

#[test]
fn matching_swaths_reuse_footprint_work_without_accepting_a_thin_strip() {
    let f = cutter(1.);
    for (offset, covered) in [(0.6, true), (1.00001, false)] {
        let mut stock = blank([-4.; 3], [4., 4., 2.]);
        for side in [-1., 1.] {
            for i in 0..384 {
                let y = side * (offset + i as f64 * 0.00001);
                stock
                    .push(line(&f, [-3., y, 0.], [3., y, 0.], true), &mut work())
                    .unwrap();
            }
        }
        let level = line(&f, [-1., 0., 0.], [1., 0., 0.], false);
        let policy = Policy {
            cutter_gap: 0.,
            body_gap: 0.,
            allow_retrace: false,
        };
        let mut budget = Budget::new(120_000, 1 << 20, &|| false);
        assert_eq!(stock.level_feed(&level, policy, &mut budget), Ok(covered));
        assert_eq!(budget.stats().bytes, 0);
        let mut small = Budget::new(120_000, 512, &|| false);
        assert_eq!(
            stock.level_feed(&level, policy, &mut small),
            Err(Stop::Unknown(Reason::Memory))
        );
        assert_eq!(small.stats().bytes, 0);
        let mut exhausted = Budget::new(125, 1 << 20, &|| false);
        assert_eq!(
            stock.level_feed(&level, policy, &mut exhausted),
            Err(Stop::Unknown(Reason::Work))
        );
        assert_eq!(exhausted.stats().bytes, 0);
    }
}
