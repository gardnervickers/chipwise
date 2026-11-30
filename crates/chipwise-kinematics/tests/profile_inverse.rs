use chipwise_kinematics::{JointName, Pose, RotaryTravel, Setup, profiles, rotate};

fn seeded(mut state: u64) -> impl FnMut() -> f64 {
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1_u64 << 53) as f64
    }
}

#[test]
fn inverse_enumerates_branches_and_legal_windings_in_rotated_setups() {
    use chipwise_geom::Vec3;
    let mut next = seeded(0x47a9_bc1f_cd33_f128);
    for name in profiles::NAMES {
        let profile = profiles::named(name).unwrap();
        for _ in 0..5 {
            let rotation = Vec3::new(next(), next(), next()).normalize().to_array();
            let angle = 6.0 * next();
            let [a, b, c] = rotate([1.0, 0.0, 0.0], rotation, angle);
            let [d, e, f] = rotate([0.0, 1.0, 0.0], rotation, angle);
            let [g, h, i] = rotate([0.0, 0.0, 1.0], rotation, angle);
            let setup = Setup {
                work_from_part: [
                    a,
                    d,
                    g,
                    30.0 * next(),
                    b,
                    e,
                    h,
                    20.0 * next(),
                    c,
                    f,
                    i,
                    10.0 * next(),
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                ],
                ..Setup::default()
            };
            let kin = profile.kinematics(&setup).unwrap();
            for _ in 0..240 {
                let mut physical =
                    std::array::from_fn(|index| if index < 3 { 30.0 * next() - 15.0 } else { 0.0 });
                for axis in profile.rotaries() {
                    let i = axis.name.index();
                    physical[i] = match axis.travel {
                        RotaryTravel::Continuous => 1800.0 * next() - 900.0,
                        RotaryTravel::Limited { min, max } => {
                            let value = min + (max - min) * next();
                            // Avoid the pole and ensure its reflected tilt remains in travel.
                            if value.abs() < 0.01 { 0.01 } else { value }
                        }
                    };
                }
                let gauge = 45.0 + 20.0 * next();
                let target = kin.forward_with_gauge(physical, gauge);
                let solved = profile.inverse(&setup, target, physical, gauge).unwrap();
                assert_eq!(solved.len(), profile.rotaries().len().max(1), "{name}");
                if solved.len() == 2 {
                    assert_ne!(solved[0].branch, solved[1].branch);
                }
                for branch in solved {
                    assert!(!branch.continuous);
                    assert!(branch.free_joints.is_empty());
                    let fk = kin.forward_with_gauge(branch.joints, gauge);
                    assert!(
                        Vec3::from_array(fk.tip).distance(Vec3::from_array(target.tip)) < 1e-9,
                        "{name}"
                    );
                    assert!(
                        Vec3::from_array(fk.axis).distance(Vec3::from_array(target.axis)) < 1e-9,
                        "{name}"
                    );
                    for (axis, winding) in profile.rotaries().iter().zip(branch.windings) {
                        let near = physical[axis.name.index()];
                        assert!(axis.travel.contains(branch.joints[axis.name.index()]));
                        if let Some((lo, hi)) = winding.turns {
                            let RotaryTravel::Limited { min, max } = axis.travel else {
                                panic!("finite winding on a continuous joint")
                            };
                            for turn in [lo, hi] {
                                let angle = winding.degrees + 360.0 * turn;
                                assert!(angle >= min - 1e-9 && angle <= max + 1e-9);
                            }
                        } else {
                            assert!((winding.nearest(near) - near).abs() <= 180.0 + 1e-9);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn pole_representative_holds_the_unwrapped_free_joint() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let mut near = [0.0; 6];
    near[JointName::C.index()] = 1120.0;
    let source = Pose {
        tip: [2.0, 3.0, 5.0],
        axis: [0.0, 0.0, 1.0],
    };
    let found = machine.inverse(&setup, source, near, 47.0).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].continuous);
    assert_eq!(found[0].free_joints, [JointName::C]);
    assert_eq!(
        found[0].joints[JointName::C.index()],
        near[JointName::C.index()]
    );
}
