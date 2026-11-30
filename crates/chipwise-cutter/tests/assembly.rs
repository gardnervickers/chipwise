use chipwise_cutter::{
    Assembly, AssemblyGeometry, AssemblyIssue, AxialCylinder, BandSurface, ComponentKind, Cutter,
    CutterError, CutterShape, ProfileSegment, SegmentRole,
};
use chipwise_tools::{Holder, HolderSegment};

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() <= 1e-9, "{actual} != {expected}");
}

fn test_holder() -> Holder {
    Holder {
        id: "holder".into(),
        gauge_length: Some(7.0),
        segments: vec![
            HolderSegment {
                lower_diameter: 8.0,
                upper_diameter: 14.0,
                height: 3.0,
            },
            HolderSegment {
                lower_diameter: 16.0,
                upper_diameter: 12.0,
                height: 4.0,
            },
        ],
        ..Holder::default()
    }
}

#[test]
fn assembly_stacks_steps_tapers_and_spindle_with_roles_in_the_tip_frame() {
    let cutter = Cutter::new(CutterShape::Ball { diameter: 10.0 }, 6.0).unwrap();
    let holder = test_holder();
    let assembly = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: 12.0,
            shank_diameter: 8.0,
            neck: Some(AxialCylinder {
                diameter: 6.0,
                length: 2.0,
            }),
            gauge_length: Some(19.0),
            spindle_nose: Some(AxialCylinder {
                diameter: 24.0,
                length: 2.0,
            }),
        },
        Some(&holder),
    )
    .unwrap();
    assert_eq!(assembly.check(), &[]);
    assert_eq!(assembly.profile().z_range(), (0.0, 21.0));
    assert_eq!(assembly.stickout(), 12.0);
    assert_eq!(assembly.gauge_length(), 19.0);
    for (z, r) in [
        (1.0, 3.0),
        (6.0, 5.0),
        (7.0, 3.0),
        (8.0, 4.0),
        (11.0, 4.0),
        (12.0, 4.0),
        (14.0, 6.0),
        (15.0, 8.0),
        (16.0, 7.5),
        (19.0, 12.0),
        (20.0, 12.0),
        (21.0, 12.0),
    ] {
        near(assembly.radius_at(z).unwrap(), r);
    }
    assert_eq!(assembly.radius_at(22.0), None);
    near(assembly.reach(), 13.0);
    near(assembly.reach_for_opening(12.0).unwrap(), 14.0);
    near(assembly.reach_for_opening(100.0).unwrap(), 21.0);
    assert!(
        matches!(assembly.reach_for_opening(f64::NAN), Err(CutterError::InvalidDimension { field, .. }) if field == "opening_diameter")
    );
    let components = assembly.components();
    for kind in [
        ComponentKind::Cutter,
        ComponentKind::Neck,
        ComponentKind::Shank,
        ComponentKind::Holder,
        ComponentKind::SpindleNose,
    ] {
        assert!(components.iter().any(|component| component.kind == kind));
    }
    assert_eq!(components[0].role, SegmentRole::Cutting);
    assert!(
        components[1..]
            .iter()
            .all(|component| component.role == SegmentRole::NonCutting)
    );
    let bands = assembly.non_cutting_bands();
    assert!(
        bands
            .iter()
            .all(|band| band.role == SegmentRole::NonCutting)
    );
    assert!(matches!(
        bands.last().unwrap().surface,
        BandSurface::Disc {
            z: 21.0,
            r_inner: 0.0,
            r_outer: 12.0
        }
    ));
    assert_eq!(
        serde_json::from_str::<Assembly>(&serde_json::to_string(&assembly).unwrap()).unwrap(),
        assembly
    );

    // Closed band boundaries can share a shoulder, so compare the whole-solid
    // radius against the largest active band at each sampled height.
    let bounds = assembly.bounding_cylinders();
    let mut state = 0xa2b5_416c_f362_03d7_u64;
    for _ in 0..2048 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let z = (state >> 11) as f64 * (21.0 / ((1_u64 << 53) as f64));
        let bound = bounds
            .iter()
            .filter(|band| z >= band.z_low && z <= band.z_high)
            .map(|band| band.r_max)
            .fold(0.0, f64::max);
        assert!(assembly.radius_at(z).unwrap() <= bound + 1e-12);
    }
}

#[test]
fn assembly_reports_clipped_dimensions_and_invalid_geometry() {
    let cutter = Cutter::new(CutterShape::Ball { diameter: 10.0 }, 8.0).unwrap();
    let geometry = AssemblyGeometry {
        stickout: 3.0,
        shank_diameter: 4.0,
        neck: Some(AxialCylinder {
            diameter: 6.0,
            length: 1.0,
        }),
        gauge_length: Some(4.0),
        spindle_nose: None,
    };
    let holder = test_holder();
    let assembly = Assembly::new(cutter.clone(), geometry, Some(&holder)).unwrap();
    assert!(matches!(
        assembly.check(),
        [
            AssemblyIssue::FluteExceedsStickout { .. },
            AssemblyIssue::CutterExceedsStickout { .. },
            AssemblyIssue::NeckExceedsStickout { .. },
            AssemblyIssue::NeckWiderThanShank { .. },
            AssemblyIssue::HolderNarrowerThanTool { .. },
            AssemblyIssue::HolderAboveGauge { .. },
        ]
    ));
    assert_eq!(assembly.profile().cutting_z_range(), Some((0.0, 3.0)));
    near(
        assembly.profile().radius_at(2.5).unwrap(),
        (25.0_f64 - 2.5_f64.powi(2)).sqrt(),
    );
    near(assembly.radius_at(3.0).unwrap(), 21.0_f64.sqrt());

    assert!(
        matches!(Assembly::new(cutter.clone(), AssemblyGeometry { stickout: f64::NAN, ..geometry }, None), Err(CutterError::InvalidDimension { field, .. }) if field == "stickout")
    );
    let mut invalid_holder = holder;
    invalid_holder.segments[1].upper_diameter = -1.0;
    assert!(
        matches!(Assembly::new(cutter, geometry, Some(&invalid_holder)), Err(CutterError::InvalidDimension { field, .. }) if field == "holder.segments[1].upper_diameter")
    );
}

#[test]
fn only_exposed_part_of_undercut_shoulder_remains_cutting() {
    let cutter = Cutter::new(
        CutterShape::TSlot {
            diameter: 10.0,
            width: 3.0,
            neck_diameter: 4.0,
        },
        3.0,
    )
    .unwrap();
    let assembly = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: 10.0,
            shank_diameter: 8.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let shoulder = assembly.profile().segments()[2];
    assert!(matches!(
        shoulder,
        ProfileSegment::Line {
            role: SegmentRole::Cutting,
            ..
        }
    ));
    assert_eq!((shoulder.start().r, shoulder.end().r), (5.0, 4.0));
    near(assembly.radius_at(3.0).unwrap(), 5.0);
    near(assembly.radius_at(3.001).unwrap(), 4.0);
    near(assembly.reach(), 10.0);
}
