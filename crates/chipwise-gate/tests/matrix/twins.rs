//! The same Plane Fixed job re-expressed in a rotated part frame, with the
//! mounting turned back by `Setup::work_from_part`, must cut the same work
//! on every machine: the part frame is turned, the work is not, so nothing
//! the machine does may change. A part turned on the table is other work,
//! which the matrix probes as its Tilted cells.

use std::panic::AssertUnwindSafe;

use chipwise_camcheck::Fixture;
use chipwise_camcore::axis::Fixed;
use chipwise_chain::FixtureMesh;
use chipwise_geom::{
    Bvh, Point3, Rigid, TriMesh, Vec3,
    glam::{DMat4, DQuat},
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{MachineModel, Setup, profiles};

use super::{
    AxisMode, ChartKind, Domain, Expect, MACHINES, Machine, Observation, Passed, Probe, Strategy,
    compare::{Twin, equivalent},
    coupon::{Blank, Coupon},
    domain, in_domain, panic_message, rotary,
};

/// A turn that permutes the axes, X to Y to Z to X.
pub(super) const CYCLIC: DQuat = DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5);

/// `setup` for the part frame moved by `twin`: its work frame of a moved
/// point is `setup`'s of the point, so the machine holds the same work.
pub(super) fn compensated(setup: &Setup, twin: &Twin) -> Setup {
    let work = DMat4::from_cols_array(&setup.work_from_part).transpose();
    Setup {
        work_from_part: (work * twin.inverse().to_matrix())
            .transpose()
            .to_cols_array(),
        ..setup.clone()
    }
}

/// The grid strategies whose Plane Fixed claim passes on `machine`. Twins
/// turn a planar coupon, so only the grid's strategies have one, and a
/// refused cell has no motion to compare: the matrix holds it to its code.
fn passing(machine: Machine) -> Vec<Strategy> {
    let cell = (ChartKind::Plane, AxisMode::Fixed, machine);
    in_domain(Domain::Grid)
        .into_iter()
        .filter(|strategy| strategy.lookup(cell) == Some(Expect::Pass))
        .collect()
}

/// Every strategy passing on `machine`, twinned both ways round. Where a
/// rotary carries the part, the mounting turned back seats the turned part
/// on the table as before, so the rotaries stay where the reference has them.
fn assert_twins_cut_the_same_work(machine: Machine) {
    assert_eq!(CYCLIC * Vec3::new(1.0, 2.0, 3.0), Vec3::new(3.0, 1.0, 2.0));
    let twins = [("cyclic", CYCLIC), ("inverse", CYCLIC.conjugate())];
    let strategies = passing(machine);
    assert!(
        !strategies.is_empty(),
        "{machine:?}: no passing claim to twin"
    );
    let mismatches = twin_mismatches(machine, &strategies, &twins, Blank::Exact);
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

// One twin test for each machine, so they run side by side, and the list of
// the machines they cover: a machine cannot be listed without its test.
macro_rules! machine_twins {
    ($($test:ident => $machine:ident,)+) => {
        const TWINNED: &[Machine] = &[$(Machine::$machine),+];

        $(
            #[test]
            fn $test() {
                assert_twins_cut_the_same_work(Machine::$machine);
            }
        )+
    };
}

machine_twins! {
    rotated_twins_cut_the_same_work => Xyz,
    rotated_twins_cut_the_same_work_on_one_rotary => XyzaTable,
    rotated_twins_cut_the_same_work_on_two_rotaries => XyzacTableTable,
}

/// Every strategy has a rotated twin: a grid strategy on each machine where
/// its Plane Fixed claim passes, which must be at least one, and a rotary
/// strategy in `rotary/twins.rs`. A new machine needs a twin test above, and
/// a new domain twins of its own here.
#[test]
fn every_strategy_has_twins() {
    assert_eq!(TWINNED.to_vec(), MACHINES.map(|(machine, _)| machine));
    for &strategy in Strategy::ALL {
        let twinned = match domain(strategy) {
            Domain::Grid => TWINNED
                .iter()
                .any(|&machine| passing(machine).contains(&strategy)),
            Domain::Rotary => rotary::twinned(strategy),
        };
        assert!(twinned, "{strategy:?} has no rotated twin");
    }
}

/// The blank once turned every corner by the quaternion product. Its ulp
/// offsets under the inverse cyclic turn exposed the Pencil and RestRough
/// endpoint bugs, so those twins keep the rounded blank.
#[test]
fn rounded_blank_twins_cut_the_same_work() {
    let inverse = CYCLIC.conjugate();
    let strategies = [Strategy::Pencil, Strategy::RestRough];
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    for strategy in strategies {
        let blank = |turn| {
            Coupon::plane_permuted(strategy, tolerance, inverse, turn)
                .stock
                .blank()
        };
        assert_ne!(
            blank(Blank::Rounded),
            blank(Blank::Exact),
            "{strategy:?}: the rounded blank no longer differs from the exact one"
        );
    }
    let twins = [("inverse", inverse)];
    let mismatches = twin_mismatches(Machine::Xyz, &strategies, &twins, Blank::Rounded);
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// The compensated mounting of a moved frame takes each moved point to
/// where the original mounting takes the point, for a turn with a shift
/// on a mounting that already has both.
#[test]
fn compensated_mountings_hold_the_same_work() {
    let mounted = Rigid::<chipwise_geom::Part, chipwise_geom::Part>::from_rotation_translation(
        DQuat::from_rotation_z(0.3),
        Vec3::new(1.0, 2.0, -4.0),
    )
    .unwrap();
    let setup = Setup {
        work_from_part: mounted.to_matrix().transpose().to_cols_array(),
        ..Setup::default()
    };
    let twin = Rigid::from_rotation_translation(
        DQuat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
        Vec3::new(12.5, -7.25, 3.0),
    )
    .unwrap();
    let work = |setup: &Setup, point: Point3| {
        DMat4::from_cols_array(&setup.work_from_part)
            .transpose()
            .transform_point3(point)
    };
    let moved = compensated(&setup, &twin);
    for point in [Point3::ZERO, Point3::new(3.0, -1.0, 2.5)] {
        let turned = twin
            .apply_point(chipwise_geom::PointIn::new(point))
            .into_inner();
        let error = work(&moved, turned).distance(work(&setup, point));
        assert!(error < 1e-12, "{point}: off {error:e}");
        assert!(work(&setup, turned).distance(work(&setup, point)) > 1.0);
    }
}

/// Compare each strategy's turned twins on `machine`, built with `blank`,
/// against its identity job there.
fn twin_mismatches(
    machine: Machine,
    strategies: &[Strategy],
    twins: &[(&str, DQuat)],
    blank: Blank,
) -> Vec<String> {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let machine = profiles::named(machine.profile()).unwrap();
    // A clamp block beside and below the coupon, clear of every pass and link.
    let clamp = Fixture::box_from_bounds(
        "clamp",
        Point3::new(-1.0, -3.6, -2.6),
        Point3::new(1.0, -2.6, -2.0),
    )
    .unwrap()
    .mesh;
    let mut mismatches = Vec::new();
    for &strategy in strategies {
        let reference = lower(
            strategy,
            DQuat::IDENTITY,
            blank,
            &clamp,
            &machine,
            tolerance,
        );
        if let Err(detail) = &reference {
            mismatches.push(format!("{strategy:?} identity: {detail}"));
        }
        for &(name, rotation) in twins {
            let twin = Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
            // A missing reference is already reported; still report the twin's own failure.
            let outcome =
                lower(strategy, rotation, blank, &clamp, &machine, tolerance).and_then(|rotated| {
                    reference.as_ref().map_or(Ok(()), |reference| {
                        equivalent(reference, &rotated, &twin, &machine)
                    })
                });
            if let Err(detail) = outcome {
                mismatches.push(format!("{strategy:?} {name}: {detail}"));
            }
        }
    }
    mismatches
}

/// Plan and lower the Plane Fixed job with the part frame turned by
/// `rotation`, mounted back onto the same physical work.
fn lower(
    strategy: Strategy,
    rotation: DQuat,
    blank: Blank,
    clamp: &TriMesh,
    machine: &MachineModel,
    tolerance: ToleranceBudget,
) -> Result<Passed, String> {
    let coupon = Coupon::plane_permuted(strategy, tolerance, rotation, blank);
    let bvh = Bvh::new(&coupon.part);
    let twin = Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
    let clamp = clamp.transformed(&twin).unwrap();
    let fixtures = [FixtureMesh {
        name: "clamp",
        mesh: &clamp,
        clearance_mm: 0.1,
        retract_over: false,
    }];
    let setup = compensated(&Setup::default(), &twin);
    let fixed = Fixed(coupon.axis);
    let probe = Probe {
        strategy,
        kind: ChartKind::Plane,
        chart: coupon.chart.as_ref(),
        axis: coupon.axis,
        axis_case: AxisMode::Fixed,
        policy: &fixed,
        part: &coupon.part,
        bvh: &bvh,
        fixtures: &fixtures,
        stock: &coupon.stock,
        region: &coupon.region,
        rotation: coupon.rotation,
        machine,
        setup: &setup,
        tolerance,
        wrap: None,
    };
    match std::panic::catch_unwind(AssertUnwindSafe(|| probe.run()))
        .unwrap_or_else(|payload| Observation::Panic(panic_message(payload)))
    {
        Observation::Pass(passed) => Ok(*passed),
        observation => Err(observation.detail()),
    }
}
