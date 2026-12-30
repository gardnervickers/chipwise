//! Certify the entire shortest-arc turn. The tip follows a chord, whereas
//! each band can move at a different radius. No endpoint-only permission
//! and no removal from a partially checked turn.
use super::*;
use chipwise_geom::Vec3;

pub(super) fn check(
    prefix: &Prefix,
    stroke: &Stroke,
    end_axis: array::Point,
    policy: Policy,
    budget: &mut Budget<'_>,
) -> Result<Clearance, Stop> {
    // Each pose must clear earlier stock, even when an end pose could
    // retrace a fixed-axis cut. A turn has no exact return privilege.
    let policy = Policy {
        allow_retrace: false,
        ..policy
    };
    let result = interval(prefix, stroke, end_axis, policy, 0, budget)?;
    // A body witness on a child might be removed by an earlier portion
    // of the same cut. Never advertise it as a definite collision.
    Ok(match result {
        Clearance::Contact { component, .. } if stroke.cutting => Clearance::Unknown {
            component,
            reason: Reason::Contact,
        },
        other => other,
    })
}

fn interval(
    prefix: &Prefix,
    stroke: &Stroke,
    end_axis: array::Point,
    policy: Policy,
    depth: u8,
    budget: &mut Budget<'_>,
) -> Result<Clearance, Stop> {
    if prefix.exterior_turn(stroke, end_axis, policy, budget)? {
        return Ok(Clearance::Clear);
    }
    let from_axis = stroke.from.axis;
    let a = Vec3::from_array(from_axis).normalize();
    let b = Vec3::from_array(end_axis).normalize();
    let sum = a + b;
    // Near antipodes, the normalized sum is poorly conditioned. Keep
    // the complete unsplit enclosure and refuse if that cannot decide.
    let indivisible = depth == 14 || sum.length_squared() < 0.25;
    let mut part = stroke.clone();
    part.profile = part.profile.with_turn(from_axis, end_axis)?;
    if indivisible || a.distance_squared(b) <= 0.0625 {
        let answer = prefix.check(&part, policy, budget)?;
        // Contact as an uncertainty reason means a prior non-cutting
        // envelope overlapped this query box. A smaller angular interval
        // can still miss that box. A strict Contact answer stays final.
        if indivisible
            || !matches!(
                answer,
                Clearance::Unknown {
                    reason: Reason::Boundary | Reason::Precision | Reason::Contact,
                    ..
                }
            )
        {
            return Ok(answer);
        }
    }
    // Bisect independently of the stock cells. At each split, normalized
    // vector addition gives the exact angular midpoint in real arithmetic.
    // For a sum of length >=1/2 allow 256 eps of absolute error for both
    // normalizations, addition and rounding. Each child has arc length
    // <= pi/2 up to roundoff. A perturbation of its split endpoint moves
    // any intermediate direction by < twice that perturbation: transverse
    // amplification is sin(t θ)/sin θ, and longitudinal amplification t.
    // Add the corresponding displacement to the uniform parent error.
    let mid_axis = sum.normalize().to_array();
    let start = stroke.from.tip;
    let end = stroke.end;
    let mid = std::array::from_fn(|i| start[i].midpoint(end[i]));
    let scale = start
        .into_iter()
        .chain(end)
        .map(f64::abs)
        .fold(1., f64::max);
    let pad = (scale + stroke.profile.reach()) * (1024. * f64::EPSILON);
    let error = (stroke.error + pad).next_up();
    let halves = [
        (start, from_axis, mid, mid_axis),
        (mid, mid_axis, end, end_axis),
    ];
    for (tip, axis, finish, direction) in halves {
        let child = Stroke {
            profile: stroke.profile.clone(),
            from: array::Pose { tip, axis },
            end: finish,
            error,
            cutting: stroke.cutting,
        };
        let result = interval(prefix, &child, direction, policy, depth + 1, budget)?;
        if result != Clearance::Clear {
            return Ok(result);
        }
    }
    Ok(Clearance::Clear)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnalyticStock, StockBlank};
    use chipwise_cutter::{AssemblyGeometry, AxialCylinder, Cutter, CutterShape};
    use chipwise_dexel::tool::Component;
    use chipwise_geom::Aabb3;

    fn mill() -> Assembly {
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 0.4 }, 1.).unwrap(),
            AssemblyGeometry {
                stickout: 6.,
                shank_diameter: 0.4,
                neck: None,
                gauge_length: Some(6.),
                spindle_nose: Some(AxialCylinder {
                    diameter: 1.,
                    length: 2.,
                }),
            },
            None,
        )
        .unwrap()
    }

    fn around(p: Point3) -> StockMotion {
        let half = Vec3::splat(0.03);
        let blank = StockBlank::Box(Aabb3 {
            min: p - half,
            max: p + half,
        });
        let stock = AnalyticStock::new(blank, 0.001).unwrap();
        StockMotion::new(&stock, &mill()).unwrap()
    }

    fn budget() -> Budget<'static> {
        Budget::new(2_000_000, 32 << 20, &|| false)
    }
    const STRICT: Policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.,
        allow_retrace: false,
    };

    #[test]
    fn clear_ends_do_not_clear_a_mid_turn_shank_or_spindle() {
        for (x, y, z) in [(Vec3::X, Vec3::Y, Vec3::Z), (Vec3::Z, -Vec3::X, -Vec3::Y)] {
            let pose = |s: f64| Pose {
                tip: y * (s * 0.2),
                axis: Unit3::new(z + x * s).unwrap(),
            };
            let (a, b) = (pose(-1.), pose(1.));
            for (height, component) in [(4., Component::Shank), (7., Component::Holder)] {
                let center = z * height;
                let mut motion = around(center);
                let initial = motion.prefix.fingerprint().unwrap();
                for p in [a, b] {
                    assert_eq!(
                        motion
                            .travel(p.tip, p.tip, p.axis, 0., &mut budget())
                            .unwrap(),
                        Clearance::Clear
                    );
                }
                let mid = pose(0.);
                assert!(
                    matches!(motion.travel(mid.tip,mid.tip,mid.axis,0.,&mut budget()),
                    Ok(Clearance::Contact {component:c,..}) if c==component)
                );
                for cutting in [true, false] {
                    let result = motion
                        .advance(a, b, cutting, true, 0., STRICT, &mut budget())
                        .unwrap();
                    assert!(
                        matches!(result,Clearance::Unknown{component:c,..}|Clearance::Contact{component:c,..} if c==component),
                        "{result:?}"
                    );
                    assert_eq!(motion.prefix.fingerprint(), Some(initial));
                }
            }
        }
    }

    #[test]
    fn tilted_band_support_contains_known_shank_and_nose_points() {
        // Independent great circles in the XZ plane. A physical point
        // on either band must prevent a whole-interval exterior proof.
        for tilt in [0.02_f64, 0.75, 1.51] {
            let axis = |theta: f64| {
                let (sin, cos) = chipwise_trig::sin_cos(theta);
                Unit3::new(Vec3::new(sin, 0., cos)).unwrap()
            };
            for i in -8..=8 {
                let s = f64::from(i) / 8.;
                let u = axis(tilt * s).get();
                let tip = 0.7 * s * Vec3::X;
                let tangent = u.cross(Vec3::Y);
                for (h, r) in [(4., 0.2), (7., 0.5)] {
                    for edge in [tangent, -tangent, Vec3::Y] {
                        let motion = around(tip + h * u + r * edge);
                        let start = Pose {
                            tip: -0.7 * Vec3::X,
                            axis: axis(-tilt),
                        };
                        let turn = motion.stroke(start, 0.7 * Vec3::X, 0., true);
                        assert!(
                            !motion
                                .prefix
                                .exterior_turn(
                                    &turn,
                                    axis(tilt).get().to_array(),
                                    STRICT,
                                    &mut budget()
                                )
                                .unwrap()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn refined_turn_keeps_the_margin_and_stops_without_publishing() {
        let pose = |s: f64| Pose {
            tip: Vec3::Y * (s * 0.2),
            axis: Unit3::new(Vec3::Z + Vec3::X * s).unwrap(),
        };
        let (a, b) = (pose(-1.), pose(1.));
        // At z=4 and |x|<=.03, the axis passes near y=0. All shank
        // sections miss the stock box, but the required 0.25 gap fails
        // at the middle pose. The spindle nose stays farther out.
        let mut motion = around(Point3::new(0., 0.35, 4.));
        let initial = motion.prefix.fingerprint().unwrap();
        let gap = Policy {
            body_gap: 0.25,
            ..STRICT
        };
        let run = |m: &mut StockMotion, p, budget: &mut Budget<'_>| {
            m.advance(a, b, false, true, 0., p, budget)
        };
        assert_eq!(
            run(&mut motion, STRICT, &mut Budget::new(4, 1 << 20, &|| false)),
            Err(Stop::Unknown(Reason::Work))
        );
        assert_eq!(
            run(&mut motion, STRICT, &mut Budget::new(99, 1 << 20, &|| true)),
            Err(Stop::Canceled)
        );
        assert!(matches!(
            run(&mut motion, gap, &mut budget()),
            Ok(Clearance::Unknown { .. })
        ));
        assert_eq!(motion.prefix.fingerprint(), Some(initial));
        assert_eq!(
            run(&mut motion, STRICT, &mut budget()),
            Ok(Clearance::Clear)
        );
        assert_ne!(motion.prefix.fingerprint(), Some(initial));
    }
}
