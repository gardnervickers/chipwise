use super::*;

#[rustfmt::skip]
const MOUNT: Transform = [
    0.0, -1.0, 0.0, 17.0,
    0.0, 0.0, -1.0, -11.0,
    1.0, 0.0, 0.0, 6.0,
    0.0, 0.0, 0.0, 1.0,
];

fn profile_joints(profile: &MachineModel) -> ([Joint; 3], RotaryAxis) {
    let [axis] = profile.machine().rotary_axes() else {
        panic!("xyza-table must have one rotary axis");
    };
    (profile.linear().try_into().unwrap(), axis.clone())
}

// Independent single-table reference. The mount maps (x,y,z) to
// (17-y, -11-z, 6+x). Undo table motion about the measured pivot first.
fn reference_pose(axis: &RotaryAxis, [x, y, z, a, ..]: Joints) -> Pose {
    let direction = normalize(axis.direction()).unwrap();
    let (sin, cos) = chipwise_trig::sin_cos((-axis.sign * (a % TURN)).to_radians());
    let undo = |v| math::rotate_with(v, direction, sin, cos);
    let [x, y, z] = add(axis.center, undo(sub([x, y, z], axis.center)));
    let [i, j, k] = undo(SPINDLE_AXIS);
    Pose {
        tip: [z - 6.0, 17.0 - x, -11.0 - y],
        axis: [k, -i, -j],
    }
}

#[test]
fn single_a_preserves_the_mount_pivot_sign_and_winding() {
    let profile = profiles::named("xyza-table").unwrap();
    let (linear, base) = profile_joints(&profile);
    for (direction, pivot) in [
        (base.axis, base.center),
        ([2.0, -0.4, 0.6], [3.0, -7.0, 20.0]),
    ] {
        for sign in [1.0, -1.0] {
            let rotary = RotaryAxis {
                axis: direction,
                parallel_to: None,
                center: pivot,
                sign,
                ..base.clone()
            };
            let chain = RotaryChain::new(MOUNT, linear, vec![rotary.clone()]).unwrap();
            for angle in [-527.25, -360.0, -1e-12, 0.0, 360.0, 450.0, 898.5] {
                let commanded = [35.0, -40.0, 125.0, angle, 0.0, 0.0];
                let expected = reference_pose(&rotary, commanded);
                let actual = chain.forward_with_gauge(commanded, 26.0);
                close(actual.tip, expected.tip);
                close(actual.axis, expected.axis);
                close(
                    chain.joints_for_tip(expected.tip, commanded, 26.0),
                    commanded,
                );

                for offset in [-360.0, 0.0, 360.0] {
                    let expected_angles: Vec<_> = (-13..=13)
                        .map(|turn| angle + 360.0 * f64::from(turn))
                        .filter(|candidate| {
                            (rotary.min - POSITION_EPS..=rotary.max + POSITION_EPS)
                                .contains(&(candidate + offset))
                        })
                        .map(|a| a.clamp(rotary.min - offset, rotary.max - offset))
                        .collect();
                    for near_a in [-3501.0, 91.0, 3501.0] {
                        let near = [0.0, 0.0, 0.0, near_a, 15.0, -28.0];
                        let offsets = [offset, 0.0, 0.0];
                        let new = chain
                            .inverse_with_rotary_offsets(expected, near, 26.0, offsets)
                            .unwrap();
                        let best_a = *expected_angles
                            .iter()
                            .min_by(|a, b| (*a - near_a).abs().total_cmp(&(*b - near_a).abs()))
                            .unwrap();
                        assert!(!new.continuous);
                        close(new.best, [35.0, -40.0, 125.0, best_a, 0.0, 0.0]);
                        let candidates: Vec<_> = new.candidates().collect();
                        assert_eq!(candidates.len(), expected_angles.len());
                        for (candidate, expected_a) in candidates.into_iter().zip(&expected_angles)
                        {
                            close(candidate, [35.0, -40.0, 125.0, *expected_a, 0.0, 0.0]);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn single_a_checks_linear_travel_after_machine_offsets() {
    let profile = profiles::named("xyza-table").unwrap();
    let (linear, rotary) = profile_joints(&profile);
    let work = RotaryChain::with_work_limits(MOUNT, linear, vec![rotary.clone()]).unwrap();
    let chain = for_machine(profile.machine(), MOUNT).unwrap();
    let commanded = [35.0, -40.0, 125.0, 90.0, 0.0, 0.0];
    let pose = reference_pose(&rotary, commanded);
    let near = [0.0, 0.0, 0.0, 3501.0, 0.0, 0.0];
    let offsets = [463.0, -458.0, 373.0, 360.0, 0.0, 0.0];
    let new = chain
        .inverse_with_machine_offsets(pose, near, 26.0, offsets)
        .unwrap();
    close(new.best, [35.0, -40.0, 125.0, 2970.0, 0.0, 0.0]);

    // Each offset alone moves the corresponding carriage 1 mm beyond travel.
    for (axis, delta) in [(0, 3.0), (1, -3.0), (2, 3.0)] {
        let mut outside = offsets;
        outside[axis] += delta;
        for machine in [&work as &dyn Kinematics, chain.as_ref()] {
            assert_eq!(
                machine
                    .inverse_with_machine_offsets(pose, near, 26.0, outside)
                    .unwrap_err(),
                Error::UnreachablePosition,
            );
        }
    }

    // Work limits are known at construction. Carriage limits require offsets.
    let commanded = [510.0, -40.0, 125.0, 90.0, 0.0, 0.0];
    let pose = reference_pose(&rotary, commanded);
    assert_eq!(
        work.inverse(pose, commanded).unwrap_err(),
        Error::UnreachablePosition
    );
    close(chain.inverse(pose, commanded).unwrap().best, commanded);
    let offsets = [-20.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    close(
        chain
            .inverse_with_machine_offsets(pose, commanded, 0.0, offsets)
            .unwrap()
            .best,
        commanded,
    );
}

#[test]
fn single_a_spindle_parallel_axis_selects_the_nearest_feasible_interval() {
    let profile = profiles::named("xyza-table").unwrap();
    let (linear, base) = profile_joints(&profile);
    let rotary = RotaryAxis {
        axis: SPINDLE_AXIS,
        parallel_to: None,
        center: [2.0, 3.0, 7.0],
        min: -100.0,
        max: 100.0,
        ..base
    };
    let chain = RotaryChain::new(IDENTITY, linear, vec![rotary]).unwrap();
    let pose = Pose {
        tip: [3.0, 3.0, 7.0],
        axis: SPINDLE_AXIS,
    };
    let near = [0.0, 0.0, 0.0, 5.0, 0.0, 0.0];
    // X = 2 + cos(A) in work coordinates, and its carriage limit maps to 2.5.
    let offsets = [497.5, 0.0, 0.0, 0.0, 0.0, 0.0];
    let new = chain
        .inverse_with_machine_offsets(pose, near, 26.0, offsets)
        .unwrap();
    assert!(new.continuous);
    close(
        new.best,
        [2.5, 3.0 + 3.0_f64.sqrt() / 2.0, 7.0, 60.0, 0.0, 0.0],
    );
    let candidates: Vec<_> = new.candidates().collect();
    assert_eq!(candidates.len(), 2);
}
