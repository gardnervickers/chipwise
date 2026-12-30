//! Resolve fixed-axis indexes and connect independently planned part-frame paths.

use std::fmt;

use chipwise_geom::{Aabb3, Chart, Part, Point3, Rigid, Unit3, Vec3};
use chipwise_kinematics::{Admissible, Joints, MachineModel, Setup};
use chipwise_toolpath::{Clearance, RepositionReason, Span, Toolpath};
use serde::{Deserialize, Serialize};

const ANGULAR_EPS: f64 = 1e-9;
const RETRACT_MARGIN_MM: f64 = 2.0;

/// Operation orientation. Rotary words describe a direction through forward
/// kinematics. Equivalent joint solutions are chosen from the current index.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Orientation {
    /// Rotary angles in degrees. Omitted installed axes are zero.
    Rotary {
        /// Angle about A.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        a: Option<f64>,
        /// Angle about B.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        b: Option<f64>,
        /// Angle about C.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        c: Option<f64>,
    },
    /// Direction from the tooltip to the spindle in part coordinates.
    ToolAxis {
        /// Finite nonzero vector, normalized during resolution.
        axis: [f64; 3],
        /// The part geometry the direction was taken from, when it was
        /// picked. Applications derive `axis` from it again when the part
        /// changes; resolution reads only `axis`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<AxisPick>,
    },
}

/// A picked face or edge of the part, by its index in the part's analysis.
/// A planar face gives its normal; a round face, a straight edge or a round
/// edge gives a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AxisPick {
    /// A face of the part.
    Face(usize),
    /// An edge of the part.
    Edge(usize),
}

/// One resolved operation frame and its physical rotary solution.
#[derive(Clone, Copy, Debug)]
pub struct Index {
    /// Fixed tool axis in the part frame.
    pub axis: Unit3,
    /// Selected unwrapped rotary joints in degrees. XYZ entries are unused.
    pub joints: Joints,
    /// Chart at the setup origin. Its positive Z follows the tool axis.
    pub frame: Rigid<Chart, Part>,
}

/// An indexed setup input could not be resolved.
#[derive(Debug)]
pub enum IndexError {
    /// The request referenced a rotary letter that is absent on the machine.
    UnknownRotary(char),
    /// The request did not specify a finite direction and reference.
    InvalidDirection,
    /// The setup transform could not define a part-frame chart.
    InvalidMount,
    /// No exact direction is reachable within rotary travel.
    Unreachable {
        /// Requested direction in the part frame.
        axis: Unit3,
        /// Closest admissible direction in the part frame.
        nearest: Unit3,
        /// Angular distance to the closest admissible axis, in radians.
        error_rad: f64,
    },
    /// The underlying kinematics could not evaluate the setup.
    Kinematics(chipwise_kinematics::Error),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRotary(letter) => write!(f, "The machine has no {letter} rotary axis"),
            Self::InvalidDirection => write!(
                f,
                "The index requires a finite, nonzero tool direction and finite rotary angles"
            ),
            Self::InvalidMount => write!(f, "The setup cannot define an indexed operation frame"),
            Self::Unreachable {
                axis, error_rad, ..
            } => write!(
                f,
                "Tool axis {:?} is outside rotary travel. Nearest admissible direction is {:.6}° away",
                axis.get().to_array(),
                error_rad.to_degrees()
            ),
            Self::Kinematics(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for IndexError {}

/// Resolve a requested direction and choose the legal branch and winding
/// with the least total angular travel from the previous physical index.
/// Absent orientation means the setup's zero-angle tool direction.
pub fn resolve(
    machine: &MachineModel,
    setup: &Setup,
    orientation: Option<Orientation>,
    near: Joints,
) -> Result<Index, IndexError> {
    let kinematics = machine.kinematics(setup).map_err(IndexError::Kinematics)?;
    if !near.iter().all(|value| value.is_finite()) {
        return Err(IndexError::InvalidDirection);
    }
    let desired = match orientation {
        Some(Orientation::ToolAxis { axis, .. }) => axis,
        Some(Orientation::Rotary { a, b, c }) => {
            let mut angles = [0.0; 6];
            for (offset, value) in [a, b, c].into_iter().enumerate() {
                if let Some(value) = value {
                    let slot = offset + 3;
                    if !machine
                        .rotaries()
                        .iter()
                        .any(|axis| axis.name.index() == slot)
                    {
                        return Err(IndexError::UnknownRotary(['A', 'B', 'C'][offset]));
                    }
                    if !value.is_finite() {
                        return Err(IndexError::InvalidDirection);
                    }
                    // Ask FK for the signed command. Mapping a negative
                    // angle into [0, 360) can round a genuine tilt to the
                    // neighbouring quadrant. IK chooses a legal winding.
                    angles[slot] = value;
                }
            }
            kinematics.forward(angles).axis
        }
        None => kinematics.forward([0.0; 6]).axis,
    };
    let vector = Vec3::from_array(desired);
    let desired = unit(vector).ok_or(IndexError::InvalidDirection)?;
    let projection = Admissible::project_for_machine(machine, setup, desired);
    let unreachable = || IndexError::Unreachable {
        axis: desired,
        nearest: projection.axis,
        error_rad: projection.error_rad,
    };
    if projection.error_rad > ANGULAR_EPS {
        return Err(unreachable());
    }
    let travel = |joints: Joints| {
        machine
            .rotaries()
            .iter()
            .map(|axis| {
                let slot = axis.name.index();
                (joints[slot] - near[slot]).abs()
            })
            .sum::<f64>()
    };
    let pose = chipwise_kinematics::Pose {
        tip: [0.0; 3],
        axis: projection.axis.get().to_array(),
    };
    let solution = machine
        .inverse(setup, pose, near, 0.0)
        .map_err(|error| match error {
            chipwise_kinematics::Error::UnreachableOrientation
            | chipwise_kinematics::Error::UnreachablePosition => unreachable(),
            other => IndexError::Kinematics(other),
        })?
        .into_iter()
        .min_by(|a, b| travel(a.joints).total_cmp(&travel(b.joints)))
        .ok_or_else(unreachable)?;
    let mut joints = solution.joints;
    joints[..3].fill(0.0);
    // The connector below holds the index for directions indistinguishable
    // within ANGULAR_EPS (radians). A rounded face normal and a typed angle
    // can have slightly different inverse solutions in *degrees*. When the
    // held joints already realize the request, keep those physical positions
    // exactly. Rebuild the chart from that same pose so tiny edits cannot
    // accumulate into a turn without a reposition.
    let held = unit(Vec3::from_array(kinematics.forward(near).axis)).filter(|axis| {
        axis.angle_to(&desired) <= ANGULAR_EPS
            && axis.angle_to(&projection.axis) <= ANGULAR_EPS
            && machine
                .rotaries()
                .iter()
                .all(|rotary| rotary.travel.contains(near[rotary.name.index()]))
    });
    if held.is_some() {
        for rotary in machine.rotaries() {
            let slot = rotary.name.index();
            joints[slot] = near[slot];
        }
    }
    let axis = held.unwrap_or(projection.axis);
    let (origin, mount) = mounting(setup);
    let [x, y, _] = mount;
    // Keep the setup X direction whenever it projects stably. A head aimed
    // along that direction instead retains the setup Y direction.
    let across = x - axis.get() * axis.get().dot(x);
    let x = if across.length_squared() > 1e-12 {
        across
    } else {
        y.cross(axis.get())
    };
    let x = unit(x).ok_or(IndexError::InvalidMount)?;
    let y = unit(axis.get().cross(x.get())).ok_or(IndexError::InvalidMount)?;
    let frame =
        Rigid::from_axes(origin, x, y, ANGULAR_EPS).map_err(|_| IndexError::InvalidMount)?;
    Ok(Index {
        axis,
        joints,
        frame,
    })
}

/// Add a boundary between operations at different tool orientations in the
/// same mounting. Existing within-operation repositions remain in the path.
pub fn connect(
    previous: &Toolpath,
    next: &mut Toolpath,
    machine: &MachineModel,
    setup: &Setup,
    bounds: Aabb3,
) -> Result<(), IndexError> {
    if let Some(boundary) = boundary(previous, next, machine, setup, bounds)? {
        // After the next toolpath's spindle and coolant events, so the part
        // turns and the tool travels at that toolpath's speed.
        let events = next
            .spans
            .iter()
            .take_while(|span| matches!(span, Span::Event(_)))
            .count();
        next.spans.insert(events, boundary);
    }
    Ok(())
}

/// The boundary [`connect`] puts at the start of `next`, after its leading
/// events, or `None` when the two need none. Neither path changes.
pub fn boundary(
    previous: &Toolpath,
    next: &Toolpath,
    machine: &MachineModel,
    setup: &Setup,
    bounds: Aabb3,
) -> Result<Option<Span>, IndexError> {
    let Some((from, to)) = previous.end_pose().zip(next.start_pose()) else {
        return Ok(None);
    };
    // A toolpath that turns the part while it cuts can end pointing the
    // same way it began with the rotary wound round by whole turns. The
    // next toolpath is planned at an index, so it needs the boundary too.
    let turned = previous
        .spans
        .iter()
        .any(|span| matches!(span, Span::Simultaneous { .. }));
    if !(turned || from.axis.angle_to(&to.axis) > ANGULAR_EPS) {
        return Ok(None);
    }
    Ok(Some(Span::Reposition {
        from,
        to,
        via: clearance_for(machine, setup, bounds)?,
        reason: RepositionReason::OrientationChange,
    }))
}

/// Default index clearance around the supplied part-frame envelope. The
/// single table uses its physical axis and pivot. Other rotary layouts use
/// a sphere, which also permits transitions between opposite tool axes.
/// Lowering can raise either surface if the swept assembly needs more room.
pub fn clearance_for(
    machine: &MachineModel,
    setup: &Setup,
    bounds: Aabb3,
) -> Result<Clearance, IndexError> {
    let corners = [bounds.min.x, bounds.max.x].into_iter().flat_map(|x| {
        [bounds.min.y, bounds.max.y].into_iter().flat_map(move |y| {
            [bounds.min.z, bounds.max.z]
                .into_iter()
                .map(move |z| Point3::new(x, y, z))
        })
    });
    let (origin, [x, y, z]) = mounting(setup);
    let to_part = |v: Vec3| x * v.x + y * v.y + z * v.z;
    if let [rotary] = machine.rotaries()
        && rotary.side == chipwise_tools::RotarySide::Table
    {
        let axis = unit(to_part(rotary.direction.get())).ok_or(IndexError::InvalidMount)?;
        let point = origin + to_part(Point3::from_array(rotary.pivot));
        let radius = corners
            .map(|p| (p - point).cross(axis.get()).length())
            .fold(0., f64::max);
        Ok(Clearance::Cylinder {
            point,
            axis,
            radius: radius + RETRACT_MARGIN_MM,
        })
    } else {
        let center = bounds.min.midpoint(bounds.max);
        let radius = center.distance(bounds.max) + RETRACT_MARGIN_MM;
        Ok(Clearance::Sphere { center, radius })
    }
}

pub(crate) fn mounting(setup: &Setup) -> (Point3, [Vec3; 3]) {
    let [xx, xy, xz, tx, yx, yy, yz, ty, zx, zy, zz, tz, ..] = setup.work_from_part;
    let [x, y, z] = [
        Vec3::new(xx, xy, xz),
        Vec3::new(yx, yy, yz),
        Vec3::new(zx, zy, zz),
    ];
    (-(x * tx + y * ty + z * tz), [x, y, z])
}

fn unit(vector: Vec3) -> Option<Unit3> {
    let scale = vector.abs().max_element();
    (scale.is_finite() && scale > 0.0)
        .then(|| Unit3::new(vector / scale))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_kinematics::profiles;

    #[test]
    fn the_boundary_to_a_new_orientation_follows_the_next_spindle_start() {
        use chipwise_geom::Curve3;
        use chipwise_toolpath::{
            Feed, MachineEvent, Move, MoveKind, OpId, SpindleDirection, ToolId,
        };
        let machine = profiles::named("xyza-table").unwrap();
        let rapid = |axis: Unit3, from: Point3, to: Point3| Span::ConstantAxis {
            axis,
            moves: vec![Move {
                curve: Curve3::Line { from, to },
                kind: MoveKind::Rapid,
                feed: Feed::Rapid,
                tag: Default::default(),
            }],
        };
        let path = |op: &str, spans| Toolpath {
            op: OpId(op.into()),
            tool: ToolId("t".into()),
            spans,
            tolerance: Default::default(),
        };
        let previous = path(
            "top",
            vec![rapid(
                Unit3::Z,
                Point3::new(0., 0., 20.),
                Point3::new(0., 0., 10.),
            )],
        );
        let spindle = |rpm| {
            Span::Event(MachineEvent::Spindle {
                rpm,
                direction: SpindleDirection::Cw,
            })
        };
        let mut next = path(
            "side",
            vec![
                spindle(1700.0),
                rapid(Unit3::Y, Point3::new(0., 20., 0.), Point3::new(0., 10., 0.)),
            ],
        );
        let bounds = Aabb3::from_points([Point3::new(-5., -5., -5.), Point3::new(5., 5., 5.)]);
        let setup = Setup::default();
        let built = boundary(&previous, &next, &machine, &setup, bounds)
            .unwrap()
            .unwrap();
        let input = next.clone();
        connect(&previous, &mut next, &machine, &setup, bounds).unwrap();
        assert_eq!(next.spans[0], spindle(1700.0));
        assert!(matches!(
            next.spans[1],
            Span::Reposition {
                reason: RepositionReason::OrientationChange,
                ..
            }
        ));
        // The builder gives exactly the span connect inserts, from the end
        // of the previous path to the start of the next.
        assert_eq!(next.spans[1], built);
        let Span::Reposition { from, to, .. } = &built else {
            unreachable!()
        };
        assert_eq!(Some(*from), previous.end_pose());
        assert_eq!(Some(*to), input.start_pose());
        assert_eq!(next.spans.len(), input.spans.len() + 1);

        // The same axis needs no boundary, and connect leaves the path.
        let same = path(
            "top-again",
            vec![rapid(
                Unit3::Z,
                Point3::new(1., 0., 20.),
                Point3::new(1., 0., 10.),
            )],
        );
        assert_eq!(
            boundary(&previous, &same, &machine, &setup, bounds).unwrap(),
            None
        );
        let mut connected = same.clone();
        connect(&previous, &mut connected, &machine, &setup, bounds).unwrap();
        assert_eq!(connected, same);
        // A path of events alone has no pose to join.
        let events = path("events", vec![spindle(1700.0)]);
        assert_eq!(
            boundary(&previous, &events, &machine, &setup, bounds).unwrap(),
            None
        );
    }

    #[test]
    fn positive_a_rotates_part_y_into_the_spindle_and_uses_nearest_winding() {
        let machine = profiles::named("xyza-table").unwrap();
        let near = [0.0, 0.0, 0.0, 340.0, 0.0, 0.0];
        let index = resolve(
            &machine,
            &Setup::default(),
            Some(Orientation::Rotary {
                a: Some(90.0),
                b: None,
                c: None,
            }),
            near,
        )
        .unwrap();
        assert!(index.axis.angle_to(&Unit3::Y) < 1e-10);
        assert!((index.joints[3] - 450.0).abs() < 1e-9);
        assert!(index.frame.to_matrix().z_axis.truncate().distance(Vec3::Y) < 1e-10);
        assert!(
            (resolve(&machine, &Setup::default(), None, index.joints)
                .unwrap()
                .joints[3]
                - 360.0)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn the_indexed_chart_keeps_real_lifts_axial_without_snapping_a_small_tilt() {
        use chipwise_camcore::{link::certify_stock_path, pipeline::CancellationToken};
        use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
        use chipwise_geom::{Curve3, PointIn, tolerance::ToleranceBudget};
        use chipwise_stockview::{AnalyticStock, StockBlank};
        use chipwise_toolpath::{Feed, Move, MoveKind, OpId, ToolId};
        let machine = profiles::named("xyza-table").unwrap();
        let at = |angle| {
            resolve(
                &machine,
                &Setup::default(),
                Some(Orientation::Rotary {
                    a: Some(angle),
                    b: None,
                    c: None,
                }),
                [0.; 6],
            )
            .unwrap()
        };
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::splat(-2.),
                max: Point3::splat(2.),
            }),
            0.005,
        )
        .unwrap();
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 1.5 }, 3.).unwrap(),
            AssemblyGeometry {
                stickout: 5.,
                shank_diameter: 1.5,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let check = |axis, start, legs: &[(MoveKind, Point3)]| {
            let mut from = start;
            let moves = legs
                .iter()
                .map(|&(kind, to)| {
                    let curve = Curve3::line(from, to).unwrap();
                    from = to;
                    Move {
                        kind,
                        curve,
                        feed: Feed::PerMinute(300.),
                        tag: Default::default(),
                    }
                })
                .collect();
            let path = Toolpath {
                op: OpId("indexed".into()),
                tool: ToolId("flat".into()),
                spans: vec![Span::ConstantAxis { axis, moves }],
                tolerance: Default::default(),
            };
            certify_stock_path(
                &stock,
                &assembly,
                &path,
                ToleranceBudget::finishing(),
                &CancellationToken::default(),
            )
        };
        for (angle, normal) in [(-450., -Unit3::Y), (450., Unit3::Y), (540., -Unit3::Z)] {
            let index = at(angle);
            assert_eq!(index.axis, normal);
            assert_eq!(index.frame.to_matrix().z_axis.truncate(), normal.get());
            let point = |x, h| {
                index
                    .frame
                    .apply_point(PointIn::new(Point3::new(x, 0.125, h)))
                    .into_inner()
            };
            let run = |drift| {
                check(
                    index.axis,
                    point(-3., 1.),
                    &[
                        (MoveKind::Cut, point(0., 1.)),
                        (MoveKind::Retract, point(drift, 4.)),
                    ],
                )
            };
            run(0.).unwrap();
            // This would remove a crescent on the uncut side of the endpoint.
            assert!(run(0.1).is_err());
        }
        for angle in [
            (-90_f64).next_up(),
            (-90_f64).next_down(),
            90_f64.next_up(),
            90_f64.next_down(),
        ] {
            assert_ne!(at(angle).axis.get().z, 0., "{angle}");
        }
        // A centred flat tip clears by 0.4 micrometres. A real 0.1
        // degree tilt lowers the rim by over 1.3 micrometres into the box.
        let skim = |angle| {
            check(
                at(angle).axis,
                Point3::new(-1., 2.0004, 0.),
                &[(MoveKind::Link, Point3::new(1., 2.0004, 0.))],
            )
        };
        skim(90.).unwrap();
        assert!(skim(90.1).is_err());
    }

    #[test]
    fn rotary_travel_and_direction_are_refused_explicitly() {
        for (machine, axis) in [
            ("xyz", Vec3::Y),
            ("xyza-table", Vec3::X),
            ("xyzac-tight", -Vec3::Z),
        ] {
            let machine = profiles::named(machine).unwrap();
            let result = resolve(
                &machine,
                &Setup::default(),
                Some(Orientation::ToolAxis {
                    axis: axis.to_array(),
                    from: None,
                }),
                [0.0; 6],
            );
            assert!(
                matches!(result, Err(IndexError::Unreachable { .. })),
                "{result:?}"
            );
        }
    }

    #[test]
    fn equivalent_picked_and_typed_directions_share_the_physical_index_in_either_order() {
        let setup = Setup::default();
        for (profile, a, c, start) in [
            ("xyza-table", 120., None, [0., 0., 0., -215., 0., 0.]),
            (
                "xyzac-table-table",
                35.,
                Some(45.),
                [0., 0., 0., 30., 0., -310.],
            ),
        ] {
            let machine = profiles::named(profile).unwrap();
            let typed = Orientation::Rotary {
                a: Some(a),
                b: None,
                c,
            };
            let index = resolve(&machine, &setup, Some(typed), start).unwrap();
            // The normal crosses a finite-precision geometry interface.
            let picked = Orientation::ToolAxis {
                axis: index.axis.get().to_array().map(|v| (v * 1e9).round() / 1e9),
                from: None,
            };
            for (first, next) in [(picked, typed), (typed, picked)] {
                let held = resolve(&machine, &setup, Some(first), start).unwrap();
                let continued = resolve(&machine, &setup, Some(next), held.joints).unwrap();
                assert_eq!(continued.joints, held.joints, "{profile}: {first:?}");
                assert!(held.axis.angle_to(&continued.axis) <= ANGULAR_EPS);
                assert!(continued.axis.angle_to(&index.axis) <= ANGULAR_EPS);
            }
        }
    }

    #[test]
    fn the_same_direction_outside_rotary_travel_cannot_be_held() {
        let machine = profiles::named("xyzac-tight").unwrap();
        let near = [0., 0., 0., 360., 0., 0.];
        let index = resolve(&machine, &Setup::default(), None, near).unwrap();
        assert!(index.axis.angle_to(&Unit3::Z) <= ANGULAR_EPS);
        assert!(index.joints[3].abs() < 1e-9);
    }

    #[test]
    fn tiny_successive_requests_are_compared_to_the_held_direction_without_drift() {
        let machine = profiles::named("xyza-table").unwrap();
        let setup = Setup::default();
        let held = [0., 0., 0., -320., 0., 0.];
        let step = |fraction, near| {
            let angle = 40. + fraction * ANGULAR_EPS.to_degrees();
            let request = Orientation::Rotary {
                a: Some(angle),
                b: None,
                c: None,
            };
            resolve(&machine, &setup, Some(request), near).unwrap()
        };
        let same = step(0.7, held);
        assert_eq!(same.joints, held);
        let moved = step(1.4, same.joints);
        assert!(moved.axis.angle_to(&same.axis) > ANGULAR_EPS);
        assert!(moved.joints[3] > held[3] + ANGULAR_EPS.to_degrees());
    }

    #[test]
    fn compound_direction_chooses_the_nearer_of_two_branches() {
        let machine = profiles::named("xyzac-table-table").unwrap();
        let setup = Setup::default();
        let orientation = Some(Orientation::Rotary {
            a: Some(35.0),
            b: None,
            c: Some(45.0),
        });
        let near_positive = [0.0, 0.0, 0.0, 30.0, 0.0, 40.0];
        let near_negative = [0.0, 0.0, 0.0, -30.0, 0.0, 230.0];
        let positive = resolve(&machine, &setup, orientation, near_positive).unwrap();
        let negative = resolve(&machine, &setup, orientation, near_negative).unwrap();
        assert!(positive.axis.angle_to(&negative.axis) < 1e-10);
        assert!((positive.joints[3] - 35.0).abs() < 1e-9);
        assert!((positive.joints[5] - 45.0).abs() < 1e-9);
        assert!((negative.joints[3] + 35.0).abs() < 1e-9);
        assert!((negative.joints[5] - 225.0).abs() < 1e-9);
    }
}
