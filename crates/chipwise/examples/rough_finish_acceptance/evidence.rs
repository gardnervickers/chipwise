use std::{collections::BTreeSet, f64::consts::FRAC_PI_2};

use chipwise::{Error, Simulation, stock::StockView};
use chipwise_geom::{Aabb2, glam::DQuat};
use chipwise_stockview::{Grid2, PlaneFrame};

use super::{Mount, Operations, Outcome, SETUP};

// The STEP generator defines a 14 x 10 rounded recess with 3 mm corners
// in a 24 x 18 plate; the plate top is Z6 and the pocket floor is Z4.
const FLOOR_Z: f64 = 4.;
const WITNESS: [f64; 3] = [0., 0., FLOOR_Z + 0.30];

fn stock_before_finish(
    outcome: &Outcome,
    operations: &Operations,
) -> std::sync::Arc<dyn StockView> {
    outcome
        .plan
        .stock_before(&operations.finish)
        .expect("missing stock before finish")
}

fn replay(outcome: &Outcome) -> &Simulation {
    let [replay] = outcome.verification.setups() else {
        panic!("expected one verification setup");
    };
    assert_eq!(replay.setup(), SETUP);
    assert!(replay.posted() && replay.stock_chain_complete());
    replay
}

fn finish_start(replay: &Simulation) -> f64 {
    replay
        .motion()
        .moves
        .iter()
        .find(|motion| motion.op == Some(1))
        .expect("missing decoded finishing motion")
        .t0
}

fn checked_points() -> impl Iterator<Item = ([f64; 2], f64)> {
    let interior = [-4., -2., 0., 2., 4.]
        .into_iter()
        .flat_map(|x| [-2., 0., 2.].into_iter().map(move |y| ([x, y], FLOOR_Z)));
    // Check both sides of the rim and rounded corners. Subdivide more
    // closely near the four diagonal extrema of the corner arcs.
    let rim = [-1., 1.].into_iter().flat_map(|sign| {
        [
            ([0., sign * 4.6], FLOOR_Z),
            ([0., sign * 5.4], 6.),
            ([sign * 6.6, 0.], FLOOR_Z),
            ([sign * 7.4, 0.], 6.),
        ]
    });
    let corners = [-1., 1.].into_iter().flat_map(|sx| {
        [-1., 1.].into_iter().flat_map(move |sy| {
            [0., 0.25, 0.375, 0.4375, 0.5, 0.5625, 0.625, 0.75, 1.]
                .into_iter()
                .flat_map(move |fraction| {
                    let (sin, cos) = (fraction * FRAC_PI_2).sin_cos();
                    [
                        ([sx * (4. + 2.6 * cos), sy * (2. + 2.6 * sin)], FLOOR_Z),
                        ([sx * (4. + 3.4 * cos), sy * (2. + 3.4 * sin)], 6.),
                    ]
                })
        })
    });
    interior.chain(rim).chain(corners)
}

pub(super) fn check(
    outcome: &Outcome,
    operations: &Operations,
    mount: Mount,
    retains_witness: bool,
) -> Result<(), Error> {
    let [rough, finish] = outcome.plan.toolpaths(SETUP) else {
        panic!("expected roughing and finishing paths in one setup");
    };
    let decision = &outcome.posted.decisions[0];
    let emitted: Vec<_> = decision
        .operations
        .iter()
        .filter(|operation| operation.requested && operation.emitted)
        .map(|operation| operation.id.as_str())
        .collect();
    assert_eq!(
        emitted,
        [operations.rough.as_str(), operations.finish.as_str()]
    );
    assert_eq!(rough.op.0, operations.rough);
    assert_eq!(finish.op.0, operations.finish);
    assert!(rough.cutting_length() > 0. && finish.cutting_length() > 0.);

    let blocking: Vec<_> = outcome
        .verification
        .findings()
        .filter(|finding| finding.blocks_post())
        .map(|finding| finding.text())
        .collect();
    assert!(blocking.is_empty(), "{blocking:#?}");
    let replay = replay(outcome);
    let stock = replay.stock();
    let lookup = stock.removed_volume_by_line();
    for operation in [0, 1] {
        let lines: BTreeSet<_> = replay
            .motion()
            .moves
            .iter()
            .filter(|motion| motion.op == Some(operation))
            .map(|motion| motion.line)
            .collect();
        let removed: f64 = lines.iter().filter_map(|line| lookup.get(line)).sum();
        assert!(
            removed > 0.,
            "no replayed removal for operation {operation}"
        );
    }

    let incoming = stock_before_finish(outcome, operations);
    assert_eq!(occupied(incoming.as_ref(), WITNESS)?, retains_witness);
    let witness = mount.work_point(WITNESS);
    assert!(
        stock.contains(witness, -1.),
        "witness missing from the blank"
    );
    assert_eq!(
        stock.contains(witness, finish_start(replay)),
        retains_witness,
        "wrong replayed roughing allowance at {witness:?}"
    );
    assert!(!stock.contains(witness, f64::INFINITY));
    for ([x, y], nominal_z) in checked_points() {
        let retained = mount.work_point([x, y, nominal_z - 0.10]);
        let cleared = mount.work_point([x, y, nominal_z + 0.10]);
        assert!(
            stock.contains(retained, f64::INFINITY),
            "gouge at {retained:?}"
        );
        assert!(
            !stock.contains(cleared, f64::INFINITY),
            "residual at {cleared:?}"
        );
    }
    Ok(())
}

pub(super) fn compare(
    a: &Outcome,
    b: &Outcome,
    operations: &Operations,
    mount: Mount,
) -> Result<(), Error> {
    assert!(
        a.plan.toolpaths(SETUP) == b.plan.toolpaths(SETUP),
        "planned motion differs"
    );
    assert!(
        a.verification.findings().eq(b.verification.findings()),
        "replay findings differ"
    );
    assert!(a.posted == b.posted, "released files or decisions differ");

    // Compare incoming planning stock in the part frame across the whole
    // blank. The analytic witnesses above independently check its change.
    let frame = PlaneFrame::from_rotation_translation(DQuat::IDENTITY, [0.; 3].into())
        .map_err(|error| Error::Plan(error.to_string()))?;
    let grid = Grid2::new(
        Aabb2 {
            min: [-12., -9.].into(),
            max: [12., 9.].into(),
        },
        [96, 72],
    )
    .map_err(|error| Error::Plan(error.to_string()))?;
    let heightfield = |outcome| {
        stock_before_finish(outcome, operations)
            .heightfield(&frame, grid)
            .map_err(|error| Error::Plan(error.to_string()))
    };
    assert!(
        heightfield(a)? == heightfield(b)?,
        "stock before finish differs"
    );

    let (a, b) = (replay(a), replay(b));
    let (ma, mb) = (a.motion(), b.motion());
    assert_eq!(ma.tools, mb.tools);
    assert_eq!(ma.timing, mb.timing);
    assert_eq!(ma.total, mb.total);
    assert_eq!(ma.moves.len(), mb.moves.len());
    for (a, b) in ma.moves.iter().zip(&mb.moves) {
        assert!(
            a.kind == b.kind
                && a.interp == b.interp
                && a.from == b.from
                && a.to == b.to
                && a.gauge_length == b.gauge_length
                && a.feed == b.feed
                && a.spindle_rpm == b.spindle_rpm
                && a.tool == b.tool
                && a.op == b.op
                && a.source == b.source
                && a.semantic == b.semantic
                && a.blend_mm == b.blend_mm
                && a.line == b.line
                && a.t0 == b.t0
                && a.t1 == b.t1,
            "decoded motion differs at line {}",
            a.line,
        );
    }
    assert_eq!(
        a.stock().removed_volume_by_line(),
        b.stock().removed_volume_by_line()
    );
    for ([x, y], nominal_z) in checked_points() {
        for dz in [-0.25, -0.10, 0.10, 0.25, 0.40, 0.55] {
            let at = mount.work_point([x, y, nominal_z + dz]);
            assert_eq!(
                a.stock().contains(at, finish_start(a)),
                b.stock().contains(at, finish_start(b)),
                "replay stock before finish differs at {at:?}"
            );
        }
    }
    Ok(())
}

fn occupied(stock: &dyn StockView, point: [f64; 3]) -> Result<bool, Error> {
    stock
        .occupied(point.into())
        .map(|occupancy| occupancy.inside)
        .map_err(|error| Error::Plan(format!("occupancy at {point:?}: {error}")))
}
