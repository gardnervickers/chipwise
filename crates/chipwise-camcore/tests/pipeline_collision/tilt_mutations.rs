use super::*;

fn resolve_with_wall(
    machine: &dyn AdmissibleAxes,
    max_tilt: f64,
    directions: usize,
) -> Result<ResolvedOperation, chipwise_camcore::pipeline::PlanError> {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let wall = [Coupon::wall(12.0, DQuat::IDENTITY)];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&wall);
    let env = coupon.env(&bvh, &scene, machine);
    let policy = normal_policy();
    let response = CollisionResponse::TiltAway {
        max_tilt,
        directions,
    };
    resolve(&coupon.job(&policy, response), &env)
}

fn machine_with_tilt(axis: Unit3) -> Admissible {
    Admissible::Union(vec![Admissible::Single(Unit3::Z), Admissible::Single(axis)])
}

fn assert_blocked(result: Result<ResolvedOperation, chipwise_camcore::pipeline::PlanError>) {
    let error = result.expect_err("the wall leaves no valid TiltAway proposal");
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.stage, Stage::Clearance);
    assert!(error.location.is_some());
}

#[test]
fn tilt_away_does_not_credit_machine_projection_with_raw_clearance() {
    // The two raw azimuths follow ±X along the wall. The machine projects
    // one to a diagonal away from the wall, so check raw clearance separately.
    let away_diagonal = Unit3::new(Vec3::new(1.0, -1.0, 0.0)).unwrap();
    let reachable_axis = tilted(0.22, away_diagonal);
    let machine = machine_with_tilt(reachable_axis);
    assert_eq!(machine.project(Unit3::Z).axis, Unit3::Z);
    assert_eq!(
        machine.project(tilted(MAX_TILT, Unit3::X)).axis,
        reachable_axis
    );

    // More azimuths include genuinely clear raw proposals for the same
    // reachable axis. This also establishes that the final path clears.
    let control = resolve_with_wall(&machine, MAX_TILT, 8).unwrap();
    assert!(
        control
            .passes
            .iter()
            .flat_map(|piece| &piece.samples)
            .all(|sample| { sample.axis == reachable_axis })
    );
    assert_blocked(resolve_with_wall(&machine, MAX_TILT, 2));
}

#[test]
fn tilt_away_caps_the_final_projected_departure() {
    let max_tilt = 0.18;
    let reachable_axis = tilted(0.24, Unit3::NEG_Y);
    let machine = machine_with_tilt(reachable_axis);
    let raw = tilted(max_tilt, Unit3::NEG_Y);
    assert_eq!(machine.project(Unit3::Z).axis, Unit3::Z);
    assert_eq!(machine.project(raw).axis, reachable_axis);
    assert!(max_tilt > minimum_holder_tilt());
    assert!(Unit3::Z.angle_to(&reachable_axis) > max_tilt);

    // The raw search radius alone can clear the holder on a free machine.
    resolve_with_wall(&Admissible::All, max_tilt, 4).unwrap();
    assert_blocked(resolve_with_wall(&machine, max_tilt, 4));
}

#[test]
fn tilt_away_includes_its_machine_projection_in_operation_diagnostics() {
    let reachable_axis = tilted(0.22, Unit3::NEG_Y);
    let machine = machine_with_tilt(reachable_axis);
    let result = resolve_with_wall(&machine, MAX_TILT, 4).unwrap();
    let mut maximum: f64 = 0.0;
    for decision in result.passes.iter().flat_map(|piece| &piece.axis_decisions) {
        assert_eq!(decision.binding, AxisPriority::MachineLimits);
        assert_eq!(decision.final_axis, reachable_axis);
        maximum = maximum.max(decision.after_collision.angle_to(&decision.final_axis));
    }
    assert!(
        maximum > 0.01,
        "the fixture must project at least one accepted tilt"
    );
    assert!(
        (result.max_projection_error_rad - maximum).abs() <= 1e-12,
        "reported {} rad for a measured {maximum} rad machine projection",
        result.max_projection_error_rad,
    );
}
