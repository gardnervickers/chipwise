use std::f64::consts::{FRAC_PI_2, PI, TAU};

use chipwise_geom::{Unit3, Vec3, glam::DQuat};
use chipwise_kinematics::{Admissible, Joints, Kinematics, MachineModel, Pose, Setup, profiles};

const ANGULAR_EPS: f64 = 1e-9;

struct Random(u64);

impl Random {
    fn unit_interval(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 * (1.0 / (1_u64 << 53) as f64)
    }

    fn direction(&mut self) -> Unit3 {
        let z = 2.0 * self.unit_interval() - 1.0;
        let azimuth = TAU * self.unit_interval();
        let radial = (1.0 - z * z).sqrt();
        Unit3::new(Vec3::new(azimuth.cos() * radial, azimuth.sin() * radial, z)).unwrap()
    }

    fn mounting(&mut self) -> Setup {
        let rotation = DQuat::from_axis_angle(self.direction().get(), TAU * self.unit_interval());
        let x = rotation * Vec3::X;
        let y = rotation * Vec3::Y;
        let z = rotation * Vec3::Z;
        Setup {
            work_from_part: [
                x.x, y.x, z.x, 12.0, x.y, y.y, z.y, -8.0, x.z, y.z, z.z, 34.0, 0.0, 0.0, 0.0, 1.0,
            ],
            ..Setup::default()
        }
    }
}

fn ik_reachable(kin: &dyn Kinematics, desired: Unit3) -> bool {
    kin.inverse(
        Pose {
            tip: [10.0, 20.0, 30.0],
            axis: desired.get().to_array(),
        },
        [0.0; 6],
    )
    .is_ok()
}

fn sampled_axes(model: &MachineModel, kin: &dyn Kinematics, resolution: u32) -> Vec<Unit3> {
    let mut states: Vec<Joints> = vec![[0.0; 6]];
    for stage in model.rotaries() {
        let (min, max) = match stage.travel {
            chipwise_kinematics::RotaryTravel::Continuous => (-180.0, 180.0),
            chipwise_kinematics::RotaryTravel::Limited { min, max } => (min, max),
        };
        states = states
            .into_iter()
            .flat_map(|joints| {
                (0..=resolution).map(move |step| {
                    let mut joints = joints;
                    joints[stage.name.index()] =
                        min + (max - min) * f64::from(step) / f64::from(resolution);
                    joints
                })
            })
            .collect();
    }
    states
        .into_iter()
        .map(|joints| Unit3::new(Vec3::from_array(kin.forward(joints).axis)).unwrap())
        .collect()
}

#[test]
fn machine_sets_and_projections_agree_with_ik_for_rotated_mountings() {
    let mut random = Random(412);
    for name in profiles::NAMES {
        let model = profiles::named(name).unwrap();
        for setup in [
            Setup::default(),
            random.mounting(),
            random.mounting(),
            random.mounting(),
        ] {
            let kin = model.kinematics(&setup).unwrap();
            let set = Admissible::for_machine(&model, &setup);
            let sampled = sampled_axes(&model, kin.as_ref(), 96);
            for sample in &sampled {
                assert!(
                    set.contains(*sample, ANGULAR_EPS),
                    "{name}: {sample:?}, {set:?}"
                );
            }
            for i in 0..2_048 {
                let desired = random.direction();
                let projection = set.project(desired);
                if projection.error_rad < 1e-11 || projection.error_rad > ANGULAR_EPS {
                    assert_eq!(
                        set.contains(desired, ANGULAR_EPS),
                        ik_reachable(kin.as_ref(), desired),
                        "{name}: {desired:?}, {set:?}",
                    );
                }
                assert_eq!(projection.error_rad, desired.angle_to(&projection.axis),);
                assert!(projection.axis.angle_to(&set.project(projection.axis).axis) < ANGULAR_EPS);
                if i < 32 {
                    let dense_min = sampled
                        .iter()
                        .map(|axis| desired.angle_to(axis))
                        .fold(f64::INFINITY, f64::min);
                    assert!(
                        projection.error_rad <= dense_min + ANGULAR_EPS,
                        "{name}: {projection:?}, dense {dense_min}",
                    );
                    assert!(
                        ik_reachable(kin.as_ref(), projection.axis),
                        "{name}: {projection:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn pole_and_union_ties_follow_camcore_contract() {
    let circle = Admissible::GreatCircle { normal: Unit3::Z };
    assert_eq!(circle.project(Unit3::Z).axis, Unit3::Y);
    assert_eq!(circle.project(Unit3::NEG_Z).axis, Unit3::Y);
    let band = Admissible::Cone {
        axis: Unit3::Z,
        min_tilt: FRAC_PI_2,
        max_tilt: FRAC_PI_2,
        azimuth: Some((Unit3::X, PI, PI + 0.5)),
    };
    let projection = band.project(Unit3::Z);
    assert!(projection.axis.angle_to(&Unit3::NEG_X) < 1e-12);
    let union = Admissible::Union(vec![
        Admissible::Single(Unit3::Y),
        Admissible::Single(Unit3::X),
    ]);
    assert_eq!(union.project(Unit3::Z).axis, Unit3::Y);
    let empty = Admissible::Union(Vec::new()).project(Unit3::Z);
    assert!(empty.error_rad.is_infinite());

    let json = serde_json::to_string(&band).unwrap();
    assert_eq!(serde_json::from_str::<Admissible>(&json).unwrap(), band);
    let json = serde_json::to_string(&projection).unwrap();
    assert_eq!(
        serde_json::from_str::<chipwise_kinematics::Projection>(&json).unwrap(),
        projection
    );
    let json = serde_json::to_string(&empty).unwrap();
    assert_eq!(
        serde_json::from_str::<chipwise_kinematics::Projection>(&json).unwrap(),
        empty
    );
}

#[test]
fn shifted_asymmetric_azimuth_and_tilt_limits_keep_both_meridians() {
    let source = profiles::named("xyzac-tight").unwrap();
    let mut machine = source.machine().clone();
    machine.rotaries[0].min = -30.0;
    machine.rotaries[0].max = 50.0;
    machine.rotaries[1].min = -15.0;
    machine.rotaries[1].max = 35.0;
    let model = MachineModel::from_machine(&machine).unwrap();
    let mut random = Random(90);
    let setup = random.mounting();
    let kin = model.kinematics(&setup).unwrap();
    let set = Admissible::for_machine(&model, &setup);
    assert!(matches!(set, Admissible::Union(ref sectors) if sectors.len() == 2));
    for reached in sampled_axes(&model, kin.as_ref(), 50) {
        assert!(set.contains(reached, ANGULAR_EPS), "{reached:?}: {set:?}");
    }
    for _ in 0..4_096 {
        let desired = random.direction();
        assert_eq!(
            set.contains(desired, ANGULAR_EPS),
            ik_reachable(kin.as_ref(), desired),
            "{desired:?}: {set:?}",
        );
    }
}

#[test]
fn limited_single_rotary_is_a_latitude_arc_with_configured_sign() {
    let source = profiles::named("xyza-table").unwrap();
    let mut machine = source.machine().clone();
    let axis = &mut machine.rotaries[0];
    axis.axis = [1.0, 0.0, 1.0];
    axis.sign = -1.0;
    axis.min = 20.0;
    axis.max = 100.0;
    machine.additional_fields.remove("continuous_rotaries");
    let model = MachineModel::from_machine(&machine).unwrap();
    let mut random = Random(9292);
    let setup = random.mounting();
    let kin = model.kinematics(&setup).unwrap();
    let set = Admissible::for_machine(&model, &setup);
    let Admissible::Cone {
        min_tilt,
        max_tilt,
        azimuth: Some((_, start, end)),
        ..
    } = set
    else {
        panic!("Expected a latitude arc, got {set:?}");
    };
    assert_eq!(min_tilt, max_tilt);
    assert!((min_tilt - PI / 4.0).abs() < ANGULAR_EPS);
    assert!((start.to_degrees() - 20.0).abs() < ANGULAR_EPS);
    assert!((end.to_degrees() - 100.0).abs() < ANGULAR_EPS);
    let sampled = sampled_axes(&model, kin.as_ref(), 500);
    for axis in &sampled {
        assert!(set.contains(*axis, ANGULAR_EPS));
    }
    for _ in 0..256 {
        let desired = random.direction();
        let projection = set.project(desired);
        let dense_min = sampled
            .iter()
            .map(|axis| desired.angle_to(axis))
            .fold(f64::INFINITY, f64::min);
        assert!(projection.error_rad <= dense_min + ANGULAR_EPS);
        assert!(ik_reachable(kin.as_ref(), projection.axis));
    }
}

#[test]
fn nonmeridional_travel_window_projects_to_analytic_boundary() {
    let source = profiles::named("xyzac-tight").unwrap();
    let mut machine = source.machine().clone();
    machine.rotaries[0].axis = [0.25, 0.1, 1.0];
    machine.rotaries[0].min = -30.0;
    machine.rotaries[0].max = 50.0;
    machine.rotaries[1].axis = [1.0, 0.25, 0.45];
    machine.rotaries[1].min = -40.0;
    machine.rotaries[1].max = 70.0;
    let model = MachineModel::from_machine(&machine).unwrap();
    let mut random = Random(1081);
    let setup = random.mounting();
    let kin = model.kinematics(&setup).unwrap();
    let sampled = sampled_axes(&model, kin.as_ref(), 130);
    let latitude_band = Admissible::for_machine(&model, &setup);
    let mut overapproximations = 0;
    for _ in 0..256 {
        let desired = random.direction();
        let projection = Admissible::project_for_machine(&model, &setup, desired);
        let dense_min = sampled
            .iter()
            .map(|axis| desired.angle_to(axis))
            .fold(f64::INFINITY, f64::min);
        assert!(projection.error_rad <= dense_min + ANGULAR_EPS);
        assert!(
            ik_reachable(kin.as_ref(), projection.axis),
            "{desired:?}: {projection:?}"
        );
        if latitude_band.contains(desired, ANGULAR_EPS) && projection.error_rad > 1e-6 {
            overapproximations += 1;
        }
    }
    assert!(overapproximations > 0);
}
