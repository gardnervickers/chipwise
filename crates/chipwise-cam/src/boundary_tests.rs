use super::*;
use chipwise_geom::Region2;

fn lip(part: &Part) -> GeometryChain {
    let top = part.bbox.max[2];
    (0..part.mesh["edges"].as_array().unwrap().len())
        .filter_map(|i| part.geometry_chain(&[format!("edge-{i}")], false).ok())
        .find(|chain| {
            let p = part.resolve_chain(chain).unwrap();
            p.iter().all(|p| (p[2] - top).abs() < 1e-6)
                && ((p[0][0] - p.last().unwrap()[0]).abs() - 14.).abs() < 1e-6
        })
        .unwrap()
}

fn pocket(angle: f64) -> (Part, Job, String) {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/pocket.step")).unwrap();
    let (s, c) = chipwise_trig::sin_cos(angle.to_radians());
    let mut job = Job {
        stock: Stock::grown([1.; 3], [1.; 3]),
        setups: vec![Setup {
            id: "top".into(),
            axes: SetupAxes {
                x: SetupAxis::along([c, s, 0.]),
                z: SetupAxis::along([0., 0., 1.]),
            },
            ..Setup::default()
        }],
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let id = job
        .add_operation(
            spec::OpKind::Roughing.as_str(),
            "top",
            OperationTargets {
                chains: vec![lip(&part)],
                ..Default::default()
            },
            None,
            Default::default(),
        )
        .unwrap();
    (part, job, id)
}

fn applied(part: &Part, job: Job, id: &str) -> (Region2, Bounds) {
    let plan = Planner::default().plan_preview(part, job).unwrap();
    let setup = &plan.plan["setups"][0];
    let op = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    (
        serde_json::from_value(op["machining_boundary"]["area"].clone()).unwrap(),
        serde_json::from_value(setup["stock"].clone()).unwrap(),
    )
}

#[test]
fn both_lip_returns_equal_fresh_planning_in_the_receivers_rotated_chart() {
    for angle in [0., 30.] {
        let (part, mut job, id) = pocket(angle);
        let prior = Planner::default().plan_preview(&part, job.clone()).unwrap();
        let mut areas = Vec::new();
        let mut stock_area = 0.;
        for reverse in [false, true] {
            job.operations[0].targets.as_mut().unwrap().chains[0].reversed = reverse;
            let b = prior
                .open_area_boundary(job.clone(), &id, &part)
                .unwrap()
                .unwrap();
            let (actual, stock) = applied(&part, job.clone(), &id);
            assert_eq!(b.area, actual);
            let [ret] = b.returns.as_slice() else {
                panic!()
            };
            assert_eq!(ret.chain_index, 0);
            assert_eq!(ret.points.first(), ret.points.last());
            assert_eq!(b.frame.rotation, job.setups[0].axes.rows().unwrap());
            for p in &ret.points[ret.end + 1..ret.points.len() - 1] {
                let on_edge = (0..2).any(|i| {
                    (p[i] - stock.min[i]).abs() < 1e-6 || (p[i] - stock.max[i]).abs() < 1e-6
                });
                assert!(on_edge);
                assert!((0..2).all(|i| p[i] >= stock.min[i] - 1e-6 && p[i] <= stock.max[i] + 1e-6));
            }
            let source = part
                .resolve_chain(&job.operations[0].targets.as_ref().unwrap().chains[0])
                .unwrap();
            for (p, q) in source.iter().zip(&ret.points[..=ret.end]) {
                let projected = b.frame.rotation.map(|r| {
                    (0..3)
                        .map(|j| r[j] * (p[j] - b.frame.origin_model[j]))
                        .sum::<f64>()
                });
                assert!(q.distance(chipwise_geom::Point2::new(projected[0], projected[1])) < 1e-6);
            }
            areas.push(actual.area());
            stock_area = (stock.max[0] - stock.min[0]) * (stock.max[1] - stock.min[1]);
        }
        assert!((areas[0] + areas[1] - stock_area).abs() < 1e-6);
        if angle == 0. {
            areas.sort_by(f64::total_cmp);
            assert!((areas[0] - 42. * 9.).abs() < 1e-6);
            assert!((areas[1] - 42. * 23.).abs() < 1e-6);
        }
    }
}

#[test]
fn closest_ties_belong_only_to_the_effective_receiver_refusal() {
    let (part, mut job, id) = pocket(0.);
    // Lip ends at (±7, ±7) on a 40 x 30 plate. At the negative X tip,
    // both nearest sides are 14 mm away. The positive X tip has a unique nearest side.
    job.stock = Stock::grown([1., 6., 1.], [2., 6., 1.]);
    let prior = Planner::default().plan_preview(&part, job.clone()).unwrap();
    let target = job.operations[0].targets.as_mut().unwrap();
    target.open_closure = Some(OpenClosure::Closest);
    let rim = (0..part.mesh["faces"].as_array().unwrap().len())
        .filter_map(|i| part.face_chains(i).ok()?.into_iter().next())
        .find(|c| {
            part.resolve_chain(c)
                .unwrap()
                .iter()
                .all(|p| (p[2] - part.bbox.min[2]).abs() < 1e-6)
        })
        .unwrap();
    target.chains.insert(0, rim);
    let tie = prior
        .open_area_boundary(job.clone(), &id, &part)
        .unwrap_err();
    let OpenAreaError::ClosestTie {
        chain_index: 1,
        reason,
    } = tie
    else {
        panic!("{tie:?}")
    };
    assert_eq!(
        reason,
        prior
            .validate_target_edit(job.clone(), &id, &part)
            .unwrap_err()
    );
    job.operations[0].targets.as_mut().unwrap().chains.remove(0);
    let linked = job
        .add_operation(
            spec::OpKind::Roughing.as_str(),
            "top",
            OperationTargets {
                chain_source: Some(id.clone()),
                open_closure: Some(OpenClosure::Closest),
                ..Default::default()
            },
            None,
            Default::default(),
        )
        .unwrap();
    // Both source and receiver would tie. Only the source failure survives.
    let refusal = prior
        .open_area_boundary(job.clone(), &linked, &part)
        .unwrap_err();
    let OpenAreaError::Other(reason) = refusal else {
        panic!("{refusal:?}")
    };
    assert_eq!(
        reason,
        prior
            .validate_target_edit(job.clone(), &linked, &part)
            .unwrap_err()
    );
    assert!(reason.contains(&id));
    job.operations[0].targets.as_mut().unwrap().open_closure = None;
    assert!(matches!(
        prior.open_area_boundary(job.clone(), &linked, &part),
        Err(OpenAreaError::ClosestTie { chain_index: 0, .. })
    ));
    let mut missing = job.clone();
    missing.operations.remove(0);
    assert!(matches!(
        prior.open_area_boundary(missing, &linked, &part),
        Err(OpenAreaError::Other(_))
    ));
    job.operations[1].targets.as_mut().unwrap().open_closure = Some(OpenClosure::Parallel);
    let before = prior
        .open_area_boundary(job.clone(), &linked, &part)
        .unwrap()
        .unwrap();
    job.operations[0].targets.as_mut().unwrap().chains[0].reversed = true;
    let after = prior
        .open_area_boundary(job.clone(), &linked, &part)
        .unwrap()
        .unwrap();
    assert_ne!(before.area, after.area);
    assert_eq!(after.area, applied(&part, job, &linked).0);
}

#[test]
fn trace_is_not_an_area_and_a_vertical_pick_is_not_a_tie() {
    let (part, mut job, id) = pocket(0.);
    let prior = Planner::default().plan_preview(&part, job.clone()).unwrap();
    job.operations[0].kind = spec::OpKind::Trace;
    assert!(
        prior
            .open_area_boundary(job.clone(), &id, &part)
            .unwrap()
            .is_none()
    );
    job.operations[0].kind = spec::OpKind::Roughing;
    let target = job.operations[0].targets.as_mut().unwrap();
    target.open_closure = Some(OpenClosure::Closest);
    target.chains[0] = (0..part.mesh["edges"].as_array().unwrap().len())
        .filter_map(|i| part.geometry_chain(&[format!("edge-{i}")], false).ok())
        .find(|c| {
            let points = part.resolve_chain(c).unwrap();
            points
                .iter()
                .all(|p| (p[0] - points[0][0]).abs() < 1e-6 && (p[1] - points[0][1]).abs() < 1e-6)
        })
        .unwrap();
    let error = prior
        .open_area_boundary(job.clone(), &id, &part)
        .unwrap_err();
    let OpenAreaError::Other(reason) = error else {
        panic!("{error:?}")
    };
    assert_eq!(
        prior.validate_target_edit(job, &id, &part).unwrap_err(),
        reason
    );
    assert!(reason.contains("projected length"), "{reason}");
}

#[test]
fn two_open_returns_resolve_to_separate_stock_sides_in_a_tight_rotated_blank() {
    let (part, mut job, id) = pocket(30.);
    // The top and bottom margins are flush with the part. The asymmetric
    // X allowance makes the independently known stock chart non-symmetric.
    job.stock = Stock::grown([3., 0., 0.], [0.; 3]);
    let baseline = Planner::default().plan_preview(&part, job.clone()).unwrap();
    let top = part.bbox.max[2];
    let (sin, cos) = chipwise_trig::sin_cos(30_f64.to_radians());
    let mut lips: Vec<_> = (0..part.mesh["edges"].as_array().unwrap().len())
        .filter_map(|i| part.geometry_chain(&[format!("edge-{i}")], false).ok())
        .filter_map(|mut chain| {
            let points = part.resolve_chain(&chain).ok()?;
            let a = points.first()?;
            let b = points.last()?;
            if (b[1] - a[1]).abs() > 1e-6
                || ((b[0] - a[0]).abs() - 14.).abs() > 1e-6
                || points.iter().any(|p| (p[2] - top).abs() > 1e-6)
            {
                return None;
            }
            // Look from the tool along -Z. A counterclockwise return
            // selects the material on the left, outward from the pocket.
            let upper = a[1] > (part.bbox.min[1] + part.bbox.max[1]) * 0.5;
            chain.reversed = (b[0] > a[0]) != upper;
            Some((upper, chain))
        })
        .collect();
    assert_eq!(lips.len(), 2);
    lips.sort_by_key(|(upper, _)| *upper);
    let target = job.operations[0].targets.as_mut().unwrap();
    target.chains = lips.into_iter().map(|(_, chain)| chain).collect();
    let boundary = baseline
        .open_area_boundary(job.clone(), &id, &part)
        .unwrap()
        .unwrap();
    let (actual, stock) = applied(&part, job.clone(), &id);
    assert_eq!(boundary.area, actual);
    assert_eq!(actual.components().len(), 2);
    assert_eq!(boundary.returns.len(), 2);
    let [xmin, ymin, _] = part.bbox.min;
    let [xmax, ymax, _] = part.bbox.max;
    let exact_width = (xmax - xmin + 3.) * cos + (ymax - ymin) * sin;
    // The MinMin origin is the stock's low corner. The plan serializes
    // each setup bound to four decimals in millimetres.
    let serialized_width = (exact_width * 10_000.).round() / 10_000.;
    assert_eq!([stock.min[0], stock.max[0]], [0., serialized_width]);
    let in_area = |x, y| {
        let p = [x, y, top];
        let [u, v, _] = boundary.frame.rotation.map(|row| {
            (0..3)
                .map(|i| row[i] * (p[i] - boundary.frame.origin_model[i]))
                .sum()
        });
        actual.signed_clearance(chipwise_geom::Point2::new(u, v)) > 0.
    };
    let x = (xmin + xmax) * 0.5;
    assert!(in_area(x, ymin + 1.));
    assert!(in_area(x, ymax - 1.));
    assert!(!in_area(x, (ymin + ymax) * 0.5));
    for (index, ret) in boundary.returns.iter().enumerate() {
        assert_eq!(ret.chain_index, index);
        assert_eq!(ret.points.first(), ret.points.last());
        assert!(ret.points.len() > ret.end + 2);
        for p in [ret.points[ret.end + 1], ret.points[ret.points.len() - 2]] {
            assert!((0..2).any(|i| {
                (p[i] - stock.min[i]).abs() < 1e-6 || (p[i] - stock.max[i]).abs() < 1e-6
            }));
        }
    }
    // Flip the lower lip into the stock side already selected by the
    // upper lip. The crossing perimeter routes cannot define an area.
    job.operations[0].targets.as_mut().unwrap().chains[0].reversed ^= true;
    let refusal = baseline
        .open_area_boundary(job.clone(), &id, &part)
        .unwrap_err();
    let OpenAreaError::Other(reason) = refusal else {
        panic!("{refusal:?}")
    };
    assert_eq!(
        baseline.validate_target_edit(job, &id, &part).unwrap_err(),
        reason
    );
}
