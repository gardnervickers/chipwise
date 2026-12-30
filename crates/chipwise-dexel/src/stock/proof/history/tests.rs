//! Compare reconstructed leaves to the submitted sequence, independently
//! of broad-phase pruning, and reconcile charges across shared branches.

use super::*;
use crate::{
    stock::{StockShape, seed},
    tool::Tool,
};
use chipwise_cutter::CutterShape;
use std::collections::HashMap;

fn blank() -> Prefix {
    seed::shape(StockShape::Box {
        min: [-2.; 3],
        max: [2.; 3],
    })
    .unwrap()
}

fn tool() -> Tool {
    Tool::from_shape(
        3,
        CutterShape::Ball { diameter: 1. },
        2.,
        3.,
        1.,
        &[(2., 5.)],
    )
    .unwrap()
}

fn make(profile: Profile, i: usize) -> Stroke {
    let x = (i % 137) as f64 / 137.;
    Stroke {
        from: Pose {
            tip: [x, -0., -0.1],
            axis: [0., 0., 1.],
        },
        end: [0.75, x, 0.],
        cutting: i % 3 != 0,
        error: i as f64 * 1e-9,
        profile,
    }
}

fn bytes(stocks: &[&Prefix]) -> usize {
    let mut seen = HashMap::new();
    for s in stocks {
        s.visit_shared_allocations(&mut |address, size| {
            if let Some(old) = seen.insert(address, size) {
                assert_eq!(size, old);
                false
            } else {
                true
            }
        });
    }
    seen.values().sum()
}

#[test]
fn every_stroke_and_motion_bound_survives_reverse_traversal() {
    let mut stock = blank();
    let mut budget = Budget::new(4 << 20, 4 << 20, &|| false);
    let t = tool();
    let profile = Profile::new(&t).unwrap();
    let curved = profile
        .clone()
        .with_angle(0.01)
        .unwrap()
        .with_ball_chord([0., 0., 1.], 0.0001)
        .unwrap();
    let variants = [
        profile.clone(),
        profile.clone().with_gauge(0.).unwrap(),
        profile.clone().with_domain([1; 32]),
        profile.clone().with_angle(-0.).unwrap(),
        profile.clone().with_angle(0.01).unwrap(),
        curved.clone(),
        curved
            .clone()
            .with_ball_chord([0., 0., 1.], 0.00010000000001)
            .unwrap(),
        curved
            .with_ball_chord(
                [0.001, 0., (1. - 0.001f64.powi(2)).sqrt()],
                0.00010000000001,
            )
            .unwrap(),
        profile.clone(),
        // Exact same geometry and digest, independently allocated.
        Profile::new(&t).unwrap(),
    ];
    let mut expected = Vec::new();
    let base = bytes(&[&stock]);
    for (group, p) in variants.into_iter().enumerate() {
        for i in 0..17 {
            let mut s = make(p.clone(), expected.len());
            if i >= 13 && p.angle == 0. {
                s.from.axis[1] = -0.;
            }
            stock.push(s.clone(), &mut budget).unwrap();
            if i == 0 && matches!(group, 0 | 1 | 2 | 3 | 9) {
                let forest = stock.forest.as_ref().unwrap();
                assert_eq!(
                    forest.basis.as_ref().unwrap().from.tip.map(f64::to_bits),
                    s.from.tip.map(f64::to_bits)
                );
            }
            expected.push(s);
        }
    }
    assert_eq!(
        bytes(&[&stock]),
        base + budget.stats().bytes + 2 * profile.retained_bytes()
    );
    stock
        .search(stock.bounds(), &mut budget, false, &mut |s, _| {
            let prior = expected.pop().unwrap();
            assert_eq!(
                s.from.axis.map(f64::to_bits),
                prior.from.axis.map(f64::to_bits)
            );
            assert_eq!(
                s.from.tip.map(f64::to_bits),
                prior.from.tip.map(f64::to_bits)
            );
            assert_eq!(s.end.map(f64::to_bits), prior.end.map(f64::to_bits));
            assert_eq!(s.cutting, prior.cutting);
            assert_eq!(s.error.to_bits(), prior.error.to_bits());
            assert!(Arc::ptr_eq(&s.profile.bands, &prior.profile.bands));
            assert_eq!(s.profile.digest, prior.profile.digest);
            let motion = |p: &Profile| {
                let mut h = Sha256::new();
                p.hash_motion(&mut h);
                h.finalize()
            };
            assert_eq!(motion(&s.profile), motion(&prior.profile));
            Ok(false)
        })
        .unwrap();
    assert!(expected.is_empty());
}

#[test]
fn forks_and_remounts_charge_each_live_allocation_once() {
    let mut stock = blank();
    let seed_bytes = bytes(&[&stock]);
    let mut b = Budget::new(32 << 20, 32 << 20, &|| false);
    let p = Profile::new_in(&tool(), &mut b).unwrap();
    // Preparation reserves every input segment. Buried discs need
    // no live band. Reconcile exactly after this known overcharge.
    let slack = b.stats().bytes - p.retained_bytes();
    for i in 0..32_767 {
        let mut s = make(p.clone(), i);
        if i == 32_766 {
            s.from.axis = [0., 0.6, 0.8];
        }
        stock.push(s, &mut b).unwrap();
    }
    assert_eq!(bytes(&[&stock]), seed_bytes + b.stats().bytes - slack);
    assert!(b.stats().bytes < 8 << 20);
    let forest = Arc::downgrade(stock.forest.as_ref().unwrap());
    let leaf = Arc::downgrade(stock.forest.as_ref().unwrap().basis.as_ref().unwrap());
    let turn_leaf = Arc::downgrade(stock.forest.as_ref().unwrap().last_turn.as_ref().unwrap());
    let initial = stock.fingerprint();
    let mut fork = stock.clone();
    let start = b.stats().bytes;
    fork.push(make(p.clone(), 32_767), &mut b).unwrap();
    let extra = b.stats().bytes - start;
    let mut short = stock.clone();
    let mut limited = Budget::new(100, extra - 1, &|| false);
    assert_eq!(
        short.push(make(p.clone(), 32_767), &mut limited),
        Err(Stop::Unknown(Reason::Memory))
    );
    assert!(!short.is_complete());
    drop(short);
    let mut retry = stock.clone();
    retry
        .push(
            make(p.clone(), 32_767),
            &mut Budget::new(100, extra, &|| false),
        )
        .unwrap();
    assert_eq!(retry.fingerprint(), fork.fingerprint());
    drop(retry);
    assert_eq!(stock.fingerprint(), initial);
    assert_ne!(fork.fingerprint(), initial);
    assert_eq!(
        bytes(&[&stock, &fork]),
        seed_bytes + b.stats().bytes - slack
    );
    assert_eq!(
        bytes(&[&fork, &stock]),
        seed_bytes + b.stats().bytes - slack
    );
    drop(stock);
    assert!(forest.upgrade().is_none());
    assert!(leaf.upgrade().is_some());
    assert!(turn_leaf.upgrade().is_some());
    let live = bytes(&[&fork]);
    let start = b.stats().bytes;
    let turn = [
        0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    b.reserve(seed::MOUNT_BYTES).unwrap();
    let mut mounted = seed::remount(&fork, turn).unwrap();
    mounted.push(make(p.clone(), 11), &mut b).unwrap();
    mounted.push(make(p, 12), &mut b).unwrap();
    assert_eq!(bytes(&[&fork, &mounted]), live + b.stats().bytes - start);
    drop(fork);
    assert!(leaf.upgrade().is_some());
    assert!(turn_leaf.upgrade().is_some());
    drop(mounted);
    assert!(leaf.upgrade().is_none());
    assert!(turn_leaf.upgrade().is_none());
}
