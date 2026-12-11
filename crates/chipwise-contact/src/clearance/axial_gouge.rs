use chipwise_cutter::{Profile, ProfileSegment, SegmentRole};
use chipwise_geom::{Curve3, Vec3};

use super::{
    pose_query::{Query, evaluate, validate_pose},
    scene::{ClearanceScene, ObstacleKind},
    solid::{MAX_COORDINATE, Prepared},
    support::ToolPose,
    sweep::{PoseCurve, SweepOptions, SweepStatus, SweptGouge},
    threshold::probe_translation_clear,
};

/// Below the deepest pose's upper cap, a widening cutter occupies every
/// point it occupies at shallower poses. Keep each part more than a tolerance
/// away from that cap so a ball witnessing excessive penetration into any
/// pose also fits at the deepest pose. The moving tool's burial probe still
/// needs its own continuous check.
///
/// The same containment holds against the part less its authorized removal
/// cylinders, since a pose's bound is a minimum over the points of the tool:
/// one deep pose certifies a drill retracting up the hole it has just cut,
/// whose flank runs along the removal's wall all the way (#198).
pub(super) fn certify(
    scene: &ClearanceScene<'_>,
    profile: &Profile,
    solids: &Prepared,
    path: &dyn PoseCurve,
    options: SweepOptions,
    radius: f64,
) -> Option<SweptGouge> {
    if options.validate().is_err()
        || options.max_evaluations < 2
        || scene.authorized_removal.cells().next().is_some()
        || path
            .covered_radius()
            .is_some_and(|covered| !covered.is_finite() || covered < radius)
    {
        return None;
    }
    let [solid] = solids.cutting.as_slice() else {
        return None;
    };
    if solid.z_high <= solid.z_low
        || profile
            .segments()
            .iter()
            .filter(|segment| segment.role() == SegmentRole::Cutting)
            .any(|segment| !matches!(segment, ProfileSegment::Line { start, end, .. } if end.r >= start.r))
    {
        return None;
    }
    let (Curve3::Line { from, to }, axis) = path.fixed_curve()? else {
        return None;
    };
    let direction = axis.get();
    // Each pose lies within the move's departure from the axis of a pose
    // translated purely along it. Those are covered by the deepest pose, so
    // the departure is paid for out of the margin.
    let travel = to - from;
    let lateral = (travel - direction * travel.dot(direction)).length();
    if !(lateral <= options.tolerance / 4.0) {
        return None;
    }
    let (shallow, deep) = if from.dot(direction) > to.dot(direction) {
        (from, to)
    } else {
        (to, from)
    };
    let pose = ToolPose { tip: deep, axis };
    validate_pose(pose, options.tolerance).ok()?;
    validate_pose(ToolPose { tip: shallow, axis }, options.tolerance).ok()?;
    let tool_scale = shallow.abs().max(deep.abs()).max_element() + radius;
    let mut pad = 4.0 * solid.roundoff(tool_scale);
    let cap = deep.dot(direction) + solid.z_high;
    let probe_offset = direction * solid.probe.z;
    for obstacle in scene
        .obstacles()
        .filter(|item| item.kind == ObstacleKind::Part)
    {
        let Some(bounds) = obstacle.source.bounds() else {
            continue;
        };
        let scale = bounds
            .min
            .abs()
            .max(bounds.max.abs())
            .max_element()
            .max(tool_scale);
        if bounds.is_empty() || scale > MAX_COORDINATE / 4.0 {
            return None;
        }
        let roundoff = 4.0 * solid.roundoff(scale);
        pad = pad.max(roundoff);
        let top = Vec3::select(direction.cmpge(Vec3::ZERO), bounds.max, bounds.min).dot(direction);
        if !top.is_finite()
            || cap - top <= options.tolerance + roundoff
            || !(0.0..=options.tolerance - options.required_margin - roundoff)
                .contains(&obstacle.allowance)
            || !probe_translation_clear(
                deep + probe_offset,
                shallow + probe_offset,
                roundoff,
                |point| {
                    let source = obstacle.source;
                    let nearest = source.nearest_boundary(point)?;
                    let distance = point.distance(nearest.point) - roundoff;
                    if !distance.is_finite() || distance <= 0.0 {
                        return None;
                    }
                    let (inside, radius) = if source.signed_distance_is_lipschitz() {
                        (source.contains(point), distance)
                    } else {
                        source.open_probe(point, distance)
                    };
                    (!inside && radius.is_finite()).then(|| radius.min(distance))
                },
            )
        {
            return None;
        }
    }
    let pad = pad + lateral;
    let result = evaluate(
        scene,
        solids,
        pose,
        options.tolerance,
        Query::Gouge,
        Some(options.required_margin + pad),
        false,
    )
    .ok()?;
    let lower = result.certificate.continuous_lower;
    (lower.is_finite() && lower >= options.required_margin + pad).then_some(SweptGouge {
        status: SweepStatus::Clear,
        lower_bound: options.required_margin,
        min_sampled: result.gouge.min_distance + options.tolerance,
        evaluations: 1,
    })
}

#[cfg(test)]
mod tests {
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Point3, TriMesh, Unit3};

    use super::super::{
        ClearanceScene, DistanceSource, LinearMove, MeshSource, SweepOptions, SweepStatus, gouge,
        swept_gouge,
        test_support::{bore, box_mesh, counterbored_hole, tilted_axis},
    };
    use super::*;
    use chipwise_geom::{RemovalCylinder, removal::RemovalVolumes};

    fn drill() -> Cutter {
        Cutter::new(
            CutterShape::Drill {
                diameter: 4.0,
                point_angle: 118_f64.to_radians(),
            },
            14.0,
        )
        .unwrap()
    }

    fn at(z: f64) -> ToolPose {
        ToolPose {
            tip: Point3::Z * z,
            axis: Unit3::Z,
        }
    }

    #[test]
    fn terminal_gouge_certifies_an_axial_drill_with_an_open_part_mesh() {
        let bore = bore();
        let part = TriMesh::new(
            bore.vertices().to_vec(),
            bore.triangles()[1..].to_vec(),
            bore.face_of()[1..].to_vec(),
            bore.faces().to_vec(),
            Default::default(),
        )
        .unwrap();
        let source = MeshSource::new(&part);
        assert!(!source.signed_distance_is_lipschitz());
        let mut scene = ClearanceScene::new();
        scene
            .add_source("bore", ObstacleKind::Part, source, 0.0, 0.0)
            .unwrap();
        let tool = drill();
        let descent = LinearMove::for_gouge(at(1.0), at(-9.5), &tool).unwrap();
        let options = SweepOptions {
            tolerance: 0.01,
            ..Default::default()
        };
        let report = swept_gouge(&scene, &tool, &descent, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        assert_eq!(report.evaluations, 1);
    }

    #[test]
    fn terminal_gouge_does_not_skip_material_above_the_deep_cutting_cap() {
        let part = box_mesh(Point3::new(-1.0, -1.0, 14.0), Point3::new(1.0, 1.0, 16.0));
        let mut scene = ClearanceScene::new();
        scene.add_part("above cap", &part, 0.0, 0.0).unwrap();
        let tool = drill();
        let options = SweepOptions::default();
        assert!(
            !gouge(&scene, &tool, at(-2.0), options.tolerance)
                .unwrap()
                .gouging
        );
        let descent = LinearMove::for_gouge(at(17.0), at(-2.0), &tool).unwrap();
        let report = swept_gouge(&scene, &tool, &descent, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Violation { .. }));
    }

    #[test]
    fn terminal_gouge_checks_burial_between_clear_endpoints() {
        let part = box_mesh(Point3::new(-1.0, -1.0, 3.0), Point3::new(1.0, 1.0, 6.0));
        let mut scene = ClearanceScene::new();
        scene.add_part("interior", &part, 0.0, 0.0).unwrap();
        let tool = Cutter::new(CutterShape::Flat { diameter: 0.1 }, 17.0).unwrap();
        let options = SweepOptions {
            tolerance: 0.1,
            ..Default::default()
        };
        let shallow = at(7.0);
        let deep = at(-9.5);
        for pose in [shallow, deep] {
            assert!(
                !gouge(&scene, &tool, pose, options.tolerance)
                    .unwrap()
                    .gouging
            );
        }
        let descent = LinearMove::for_gouge(shallow, deep, &tool).unwrap();
        let report = swept_gouge(&scene, &tool, &descent, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Violation { report, .. } if report.buried));
    }

    /// From #198: a drill plunging through and retracting up the hole it
    /// cuts below a counterbore. Its flank runs along the removal's wall the
    /// whole way, so no pose clears it by more than the tolerance and a
    /// sampled sweep took minutes. The deepest pose proves either move.
    #[test]
    fn a_drill_in_its_own_removal_certifies_from_the_deepest_pose() {
        let part = counterbored_hole();
        let mut scene = ClearanceScene::new();
        scene.add_part("plate", &part, 0.0, 0.0).unwrap();
        scene.set_authorized_removal(RemovalVolumes::from_cylinders(vec![
            RemovalCylinder::new(Point3::Z * 7.0, Unit3::Z, 7.0, 2.5).unwrap(),
        ]));
        let tool = Cutter::new(
            CutterShape::Drill {
                diameter: 5.0,
                point_angle: 118_f64.to_radians(),
            },
            14.0,
        )
        .unwrap();
        let options = SweepOptions {
            tolerance: 0.1,
            ..Default::default()
        };
        let pose = |x, z| ToolPose {
            tip: Point3::new(x, 0.0, z),
            axis: Unit3::Z,
        };
        for (from, to) in [(10.5, -2.5), (-2.5, 13.0)] {
            let path = LinearMove::for_gouge(pose(0.0, from), pose(0.0, to), &tool).unwrap();
            let report = swept_gouge(&scene, &tool, &path, options).unwrap();
            assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
            assert_eq!(report.evaluations, 1);
        }
        // Off its axis, the same plunge cuts the wall outside the removal.
        let path = LinearMove::for_gouge(pose(0.3, 10.5), pose(0.3, -2.5), &tool).unwrap();
        let report = swept_gouge(&scene, &tool, &path, options).unwrap();
        assert!(
            matches!(report.status, SweepStatus::Violation { .. }),
            "{report:?}"
        );
    }

    /// From #201: the plunge of #198 along a tilted axis, in a scene whose
    /// removal was never prepared. The deepest pose still covers the move.
    #[test]
    fn a_tilted_drill_in_its_own_removal_certifies_without_prepared_headroom() {
        // A turn of 0.3 rad about +Y, taking +Z to the tilted axis.
        let Vec3 { x: sin, z: cos, .. } = tilted_axis(0.3, 0.0).get();
        let rotate = |p: Point3| Point3::new(p.x * cos + p.z * sin, p.y, p.z * cos - p.x * sin);
        let plate = counterbored_hole();
        let part = TriMesh::new(
            plate.vertices().iter().copied().map(rotate).collect(),
            plate.triangles().to_vec(),
            plate.face_of().to_vec(),
            plate.faces().to_vec(),
            Default::default(),
        )
        .unwrap();
        let axis = Unit3::new(rotate(Point3::Z)).unwrap();
        let mut scene = ClearanceScene::new();
        scene.add_part("plate", &part, 0.0, 0.0).unwrap();
        scene.set_authorized_removal(RemovalVolumes::from_cylinders(vec![
            RemovalCylinder::new(rotate(Point3::Z * 7.0), axis, 7.0, 2.5).unwrap(),
        ]));
        let tool = Cutter::new(
            CutterShape::Drill {
                diameter: 5.0,
                point_angle: 118_f64.to_radians(),
            },
            24.0,
        )
        .unwrap();
        let options = SweepOptions {
            tolerance: 0.1,
            ..Default::default()
        };
        let pose = |z| ToolPose {
            tip: rotate(Point3::Z * z),
            axis,
        };
        let path = LinearMove::for_gouge(pose(10.5), pose(-2.5), &tool).unwrap();
        let report = swept_gouge(&scene, &tool, &path, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        assert_eq!(report.evaluations, 1);
        // Sideways within the tolerance, every pose crosses the mouth. The
        // default headroom above it proves the part clear there.
        let side = ToolPose {
            tip: rotate(Point3::new(0.05, 0.0, 3.0)),
            axis,
        };
        let path = LinearMove::for_gouge(pose(3.0), side, &tool).unwrap();
        let report = swept_gouge(&scene, &tool, &path, options).unwrap();
        assert!(matches!(report.status, SweepStatus::Clear), "{report:?}");
        assert_eq!(
            scene.obstacles[0].default_headroom.get().map(Vec::len),
            Some(1)
        );
    }
}
