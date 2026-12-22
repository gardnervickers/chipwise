//! A certified move between two locked tool orientations.
//!
//! An operation that cuts from several orientations, such as 3+2 roughing,
//! joins them with index moves: retract along the current tool axis to a
//! safe surface, turn the rotaries there, cross over, and approach along the
//! new axis. This module answers at plan time whether such a move can be
//! made and what it will be.
//!
//! It asks the lowering that every posted program goes through
//! ([`chipwise_kinematics::lower`]) to expand and certify one canonical
//! [`Span::Reposition`], so the move planned here is the move posted later:
//! the same winding, the same raising of the safe surface when the assembly
//! needs more room, the same checks of the tool against part, stock and
//! fixtures and of the machine's bodies and travel. Nothing is emitted that
//! the lowering did not certify.

use std::fmt;

use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, PoseHit, PoseHitKind, Stage};
use chipwise_contact::Contact;
use chipwise_geom::{Point3, Unit3, glam::DQuat};
use chipwise_kinematics::{
    Joints, LowerOptions, LoweredItem, LoweringError, MachineModel, PoseClearance, Setup, TcpMove,
    lower,
};
use chipwise_toolpath::{Clearance, OpId, Pose, RepositionReason, Span, ToolId, Toolpath};

/// What an index move is made in.
pub struct IndexMoveContext<'a> {
    /// The machine: its rotaries, their travel and winding, and its bodies.
    pub machine: &'a MachineModel,
    /// How the part is mounted. Its starting joints are not used: an index
    /// move starts from the joints of its first end.
    pub setup: &'a Setup,
    /// The tool assembly against the part, the fixtures and the stock as
    /// the earlier orientations left it, and the assembly and carried
    /// obstacles for the machine's bodies.
    /// [`chipwise_camcore::link::ContactPoseClearance`] is one.
    pub clearance: &'a dyn PoseClearance,
    /// The surface the tool retracts to before the rotaries turn: the safe
    /// cylinder about a single table rotary, or a sphere or plane. See
    /// [`crate::indexed::clearance_for`]. It is raised when the assembly
    /// needs more room.
    pub via: Clearance,
    /// Lowering options of the program the move will be posted in.
    pub options: &'a LowerOptions,
    /// What the tool assembly touches at a pose, if anything: the part, the
    /// stock or a fixture. When given, a refusal for contact names what
    /// was touched. A clearance checker's report at the pose is one.
    pub witness: Option<&'a dyn Fn(Pose) -> Option<Contact>>,
    /// The operation the move belongs to and its tool.
    pub op: &'a OpId,
    /// The tool the move is made with.
    pub tool: &'a ToolId,
}

/// The end of the cutting at one orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexEnd {
    /// Tool tip and axis in the part frame.
    pub pose: Pose,
    /// The machine's joints there, including the physical rotary windings.
    pub joints: Joints,
}

/// A certified index move.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexMove {
    /// The canonical span to put in the toolpath, with the safe surface as
    /// it was raised. Lowering it again in the posted program gives `moves`.
    pub span: Span,
    /// The moves it expands to, in order, each with its joints at both
    /// ends: the retract along the current axis, the turn at the safe
    /// surface, the crossing, and the approach along the new axis.
    pub moves: Vec<TcpMove>,
    /// The time the moves take, in seconds.
    pub seconds: f64,
    /// The joints at the end of the approach.
    pub joints: Joints,
    /// At least one rotary turns more than half a revolution between
    /// the two ends. This includes an explicitly requested long turn.
    pub long_way: bool,
}

/// Why an index move cannot be made.
#[derive(Debug, Clone, PartialEq)]
pub enum IndexMoveError {
    /// The tool assembly cannot be certified clear of the part, the stock
    /// or a fixture on the way, however far the safe surface is raised.
    Contact {
        /// Programmed tip where the move is blocked, in the part frame.
        at: Point3,
        /// What the assembly touches on the way and where, when the
        /// context can say. It is found by walking the move as asked for:
        /// out along the first axis, round at the safe surface, in along
        /// the next axis. A move blocked only between those poses, or
        /// after the surface was raised, has none.
        contact: Option<Box<Contact>>,
    },
    /// A body of the machine meets another body, the part, the stock or a
    /// fixture, or could not be certified clear of it.
    Machine {
        /// Programmed tip at the finding, in the part frame.
        at: Point3,
        /// The moving body or tool component.
        first: String,
        /// What it meets.
        second: String,
        /// Clearance could not be established and no contact was seen.
        unresolved: bool,
    },
    /// A joint would leave its travel.
    Travel {
        /// Programmed tip at the finding, in the part frame.
        at: Point3,
        /// The joint.
        joint: &'static str,
        /// Where it would be, in millimetres or degrees.
        position: f64,
    },
    /// The machine cannot hold the next orientation within its rotary
    /// travel and winding.
    Unreachable {
        /// Programmed tip, in the part frame.
        at: Point3,
    },
    /// The request itself could not be lowered.
    Invalid(String),
}

impl fmt::Display for IndexMoveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contact { .. } => f.write_str(
                "The tool cannot turn to the next orientation clear of the part, the stock and the workholding",
            ),
            Self::Machine {
                first,
                second,
                unresolved: true,
                ..
            } => write!(
                f,
                "{first} could not be certified clear of {second} while turning to the next orientation"
            ),
            Self::Machine { first, second, .. } => {
                write!(f, "{first} cannot clear {second} while turning to the next orientation")
            }
            Self::Travel { joint, position, .. } => write!(
                f,
                "{joint} would leave its travel at {position:.3} while turning to the next orientation"
            ),
            Self::Unreachable { .. } => {
                f.write_str("The machine cannot hold the next orientation within its rotary travel")
            }
            Self::Invalid(reason) => write!(f, "The index move could not be planned: {reason}"),
        }
    }
}

impl std::error::Error for IndexMoveError {}

impl IndexMoveError {
    /// Where the move is blocked, in the part frame.
    pub fn location(&self) -> Option<Point3> {
        match self {
            Self::Contact { at, .. }
            | Self::Machine { at, .. }
            | Self::Travel { at, .. }
            | Self::Unreachable { at } => Some(*at),
            Self::Invalid(_) => None,
        }
    }

    /// The failure as a located, typed plan error of an operation. A
    /// machine body or travel finding is carried as the error's pose hit.
    pub fn plan_error(&self, op: &OpId) -> PlanError {
        let kind = match self {
            Self::Invalid(_) => PlanErrorKind::InvalidInput,
            _ => PlanErrorKind::CollisionUnresolved,
        };
        let mut error = PlanError::new(op, Stage::Linking, self.location(), kind, self.to_string());
        error.pose_hit = match self {
            Self::Machine {
                at,
                first,
                second,
                unresolved,
            } => Some(Box::new(PoseHit {
                kind: PoseHitKind::Body,
                first: first.clone(),
                second: second.clone(),
                location: *at,
                unresolved: *unresolved,
            })),
            Self::Travel { at, joint, .. } => Some(Box::new(PoseHit {
                kind: PoseHitKind::Travel,
                first: (*joint).to_owned(),
                second: String::new(),
                location: *at,
                unresolved: false,
            })),
            _ => None,
        };
        if let Self::Contact { contact, .. } = self {
            error.assembly_contact = contact.clone();
        }
        error
    }
}

impl From<LoweringError> for IndexMoveError {
    fn from(error: LoweringError) -> Self {
        match error {
            LoweringError::RepositionBlocked { at } => Self::Contact {
                at: at.tip,
                contact: None,
            },
            LoweringError::MachineCollision { at, collision, .. } => Self::Machine {
                at: at.tip,
                first: collision.first,
                second: collision.second,
                unresolved: collision.unresolved,
            },
            LoweringError::TravelExceeded {
                at,
                joint,
                position,
            } => Self::Travel {
                at: at.tip,
                joint,
                position,
            },
            LoweringError::UnreachableOrientation { at }
            | LoweringError::WindingExhausted { at } => Self::Unreachable { at: at.tip },
            other => Self::Invalid(other.to_string()),
        }
    }
}

/// Plan and certify the move from the end of one orientation's cutting to
/// the start of the next: retract along the current axis to the safe
/// surface, turn there, cross over, and approach along the new axis to
/// `to`.
///
/// Lowering selects and checks the winding from the supplied starting
/// joints. It may take the complementary turn when the short one is
/// blocked. An exact index in the lowering options stays pinned.
///
/// With no `from` the move is the approach alone, from the safe surface
/// above `to` along its axis, as at the start of an operation.
pub fn index_move(
    context: &IndexMoveContext<'_>,
    from: Option<IndexEnd>,
    to: Pose,
) -> Result<IndexMove, IndexMoveError> {
    // Keep the lowerer's physical choice. Retrying with a synthetic
    // index here would also replace a caller's explicit winding.
    attempt(context, from, to).map_err(|error| match (error, from) {
        (IndexMoveError::Contact { at, .. }, Some(end)) => match touched(context, end.pose, to) {
            Some((contact, at)) => IndexMoveError::Contact {
                at,
                contact: Some(Box::new(contact)),
            },
            None => IndexMoveError::Contact { at, contact: None },
        },
        (other, _) => other,
    })
}

/// What the assembly first touches on the move as asked for, and the tip
/// there: out along the first axis to the safe surface, round the shorter
/// way about a cylinder's axis, and in along the next axis.
fn touched(context: &IndexMoveContext<'_>, from: Pose, to: Pose) -> Option<(Contact, Point3)> {
    const STEP_MM: f64 = 1.0;
    const STEP_RAD: f64 = 0.04;
    const FARTHEST_MM: f64 = 2_000.0;
    let witness = context.witness?;
    let beyond = |point: Point3| match context.via {
        Clearance::Cylinder {
            point: on,
            axis,
            radius,
        } => (point - on).cross(axis.get()).length() - radius,
        Clearance::Sphere { center, radius } => point.distance(center) - radius,
        Clearance::Plane { point: on, normal } => (point - on).dot(normal.get()),
    };
    // Along a tool axis from a tip out to the safe surface.
    let leg = |pose: Pose| {
        let mut poses = Vec::new();
        let mut out = 0.0;
        while out < FARTHEST_MM {
            let tip = pose.tip + pose.axis.get() * out;
            poses.push(Pose {
                tip,
                axis: pose.axis,
            });
            if beyond(tip) >= 0.0 {
                break;
            }
            out += STEP_MM;
        }
        poses
    };
    let retract = leg(from);
    let mut approach = leg(to);
    approach.reverse();
    let mut turn = Vec::new();
    if let (Clearance::Cylinder { point, axis, .. }, Some(parked)) = (context.via, retract.last()) {
        let (a, b) = (from.axis.get(), to.axis.get());
        let angle = chipwise_trig::atan2(a.cross(b).dot(axis.get()), a.dot(b));
        let steps = (angle.abs() / STEP_RAD).ceil().max(1.0) as usize;
        for step in 1..steps {
            let turned = DQuat::from_axis_angle(axis.get(), angle * step as f64 / steps as f64);
            if let Some(axis) = Unit3::new(turned * a) {
                turn.push(Pose {
                    tip: point + turned * (parked.tip - point),
                    axis,
                });
            }
        }
    }
    retract
        .into_iter()
        .chain(turn)
        .chain(approach)
        .find_map(|pose| witness(pose).map(|contact| (contact, pose.tip)))
}

fn attempt(
    context: &IndexMoveContext<'_>,
    from: Option<IndexEnd>,
    to: Pose,
) -> Result<IndexMove, IndexMoveError> {
    let (start, reason) = match from {
        Some(end) => (end.pose, RepositionReason::OrientationChange),
        None => (to, RepositionReason::Start),
    };
    let path = Toolpath {
        op: context.op.clone(),
        tool: context.tool.clone(),
        spans: vec![Span::Reposition {
            from: start,
            to,
            via: context.via,
            reason,
        }],
        tolerance: Default::default(),
    };
    let setup = Setup {
        start_joints: from.map(|end| end.joints),
        ..context.setup.clone()
    };
    let lowered = lower(
        std::slice::from_ref(&path),
        context.machine,
        &setup,
        context.options,
        Some(context.clearance),
    )?;
    let reposition = lowered
        .items
        .into_iter()
        .find_map(|item| match item {
            LoweredItem::Reposition(reposition) => Some(reposition),
            _ => None,
        })
        .ok_or_else(|| IndexMoveError::Invalid("the lowering made no move".into()))?;
    let joints = reposition
        .expanded
        .last()
        .map(|last| last.to)
        .or(from.map(|end| end.joints))
        .ok_or_else(|| IndexMoveError::Invalid("the move has no end".into()))?;
    Ok(IndexMove {
        span: Span::Reposition {
            from: start,
            to,
            via: reposition.via,
            reason,
        },
        seconds: reposition
            .expanded
            .iter()
            .map(|motion| motion.achievable_duration_s.unwrap_or(motion.duration_s))
            .sum(),
        moves: reposition.expanded,
        joints,
        long_way: from.is_some_and(|start| {
            (3..6).any(|i| (joints[i] - start.joints[i]).abs() > 180.0 + 1e-9)
        }),
    })
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::link::ContactPoseClearance;
    use chipwise_contact::{ClearanceScene, ObstacleKind, SweepOptions};
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh, Unit3};
    use chipwise_kinematics::profiles;
    use chipwise_toolpath::MoveKind;

    use super::*;

    fn box_mesh(min: Point3, max: Point3) -> TriMesh {
        let vertices = vec![
            min,
            Point3::new(max.x, min.y, min.z),
            Point3::new(max.x, max.y, min.z),
            Point3::new(min.x, max.y, min.z),
            Point3::new(min.x, min.y, max.z),
            Point3::new(max.x, min.y, max.z),
            max,
            Point3::new(min.x, max.y, max.z),
        ];
        let triangles = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        TriMesh::new(
            vertices,
            triangles,
            vec![FaceId(0); 12],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    fn tool() -> Assembly {
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 6.0 }, 12.0).unwrap(),
            AssemblyGeometry {
                stickout: 25.0,
                shank_diameter: 6.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap()
    }

    /// A 20 mm square bar along X about the rotary of the A-table mill,
    /// and a clamp standing 22 mm out from the axis beside the +Y face.
    fn scene<'a>(part: &'a TriMesh, clamp: &'a TriMesh) -> ClearanceScene<'a> {
        let mut scene = ClearanceScene::new();
        scene.add_part("bar", part, 0.0, 0.0).unwrap();
        scene
            .add_mesh("clamp", ObstacleKind::Fixture, clamp, 0.0)
            .unwrap();
        scene
    }

    fn meshes() -> (TriMesh, TriMesh) {
        (
            box_mesh(
                Point3::new(0.0, -10.0, -10.0),
                Point3::new(60.0, 10.0, 10.0),
            ),
            box_mesh(Point3::new(20.0, 10.0, 12.0), Point3::new(30.0, 22.0, 22.0)),
        )
    }

    /// The end of a cut on the top face at A0, 2 mm above it beside the
    /// clamp, and the start of one on the +Y face.
    fn ends(machine: &MachineModel, setup: &Setup) -> (IndexEnd, Pose) {
        let pose = Pose {
            tip: Point3::new(25.0, 0.0, 12.0),
            axis: Unit3::Z,
        };
        let kinematics = machine.kinematics(setup).unwrap();
        let mut joints = [0.0; 6];
        joints[..3].copy_from_slice(&pose.tip.to_array());
        assert!(
            Point3::from_array(kinematics.forward(joints).axis).distance(Point3::Z) < 1e-9,
            "the table's home turns the tool off +Z"
        );
        let next = Pose {
            tip: Point3::new(40.0, 12.0, 0.0),
            axis: Unit3::Y,
        };
        (IndexEnd { pose, joints }, next)
    }

    /// The safe cylinder about the table's rotary that clears the bar and
    /// the clamp, and the same cylinder at another radius.
    fn safe_cylinder(machine: &MachineModel, setup: &Setup, radius: Option<f64>) -> Clearance {
        let bounds = chipwise_geom::Aabb3 {
            min: Point3::new(0.0, -10.0, -10.0),
            max: Point3::new(60.0, 22.0, 22.0),
        };
        match crate::indexed::clearance_for(machine, setup, bounds).unwrap() {
            Clearance::Cylinder {
                point,
                axis,
                radius: clear,
            } => Clearance::Cylinder {
                point,
                axis,
                radius: radius.unwrap_or(clear),
            },
            other => panic!("a single table turns about a cylinder: {other:?}"),
        }
    }

    /// How far a tip is from the cylinder's axis, less its radius.
    fn outside(via: &Clearance, tip: Point3) -> f64 {
        let Clearance::Cylinder {
            point,
            axis,
            radius,
        } = via
        else {
            panic!("a cylinder");
        };
        (tip - *point).cross(axis.get()).length() - radius
    }

    /// From the top face to the side face past a clamp: the tool first
    /// retracts along its axis to the safe cylinder, the table turns only
    /// out there, and the approach comes in along the new axis. Turned
    /// where the cut ended, the tool would sweep through the clamp.
    #[test]
    fn the_tool_retracts_past_a_clamp_before_the_table_turns() {
        let machine = profiles::named("xyza-table").unwrap();
        let setup = Setup::default();
        let (part, clamp) = meshes();
        let scene = scene(&part, &clamp);
        let assembly = tool();
        let clearance =
            ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
        let (from, to) = ends(&machine, &setup);
        // Turning in place is blocked: the cutter passes through the clamp.
        let in_place = Pose {
            tip: Point3::new(25.0, 12.0, 12.0),
            axis: Unit3::new(Point3::new(0.0, 1.0, 1.0)).unwrap(),
        };
        assert!(clearance.pose_margin(in_place.tip, in_place.axis) < 0.0);
        let options = LowerOptions {
            clearance_radius_mm: clearance.clearance_radius_mm(),
            ..LowerOptions::default()
        };
        let (op, tool_id) = (OpId("rough".into()), ToolId("em6".into()));
        let context = IndexMoveContext {
            machine: &machine,
            setup: &setup,
            clearance: &clearance,
            // Outside the clamp's far corner.
            via: safe_cylinder(&machine, &setup, None),
            options: &options,
            witness: None,
            op: &op,
            tool: &tool_id,
        };
        let asked = context.via;
        let planned = index_move(&context, Some(from), to).unwrap();
        let first = planned.moves.first().unwrap();
        assert_eq!(first.semantic, MoveKind::Retract);
        assert_eq!(first.from, from.joints);
        assert_eq!(first.from[3..], first.to[3..], "the retract turns nothing");
        let tip_of = |joints: Joints| Point3::new(joints[0], joints[1], joints[2]);
        assert!(outside(&asked, tip_of(first.to)) >= -1e-9);
        // The table turns only at or beyond the safe cylinder.
        let turning: Vec<_> = planned
            .moves
            .iter()
            .filter(|motion| motion.from[3..] != motion.to[3..])
            .collect();
        assert!(!turning.is_empty());
        for motion in &turning {
            for joints in [motion.from, motion.to] {
                assert!(outside(&asked, tip_of(joints)) >= -1e-6, "{joints:?}");
            }
        }
        let last = planned.moves.last().unwrap();
        assert_eq!(last.to, planned.joints);
        assert!(
            (planned.joints[3].abs() - 90.0).abs() < 1e-9,
            "{:?}",
            planned.joints
        );
        assert!(planned.seconds > 0.0);
        let Span::Reposition { via, reason, .. } = &planned.span else {
            panic!("an index move is a reposition");
        };
        assert_eq!(*reason, RepositionReason::OrientationChange);
        assert!(!planned.long_way);
        let (Clearance::Cylinder { radius, .. }, Clearance::Cylinder { radius: least, .. }) =
            (via, &asked)
        else {
            panic!("the safe surface stays a cylinder");
        };
        assert!(radius >= least);
        // Lowering the span in a program gives the same moves.
        let again = index_move(&context, Some(from), to).unwrap();
        assert_eq!(planned, again);
    }

    /// With the safe cylinder inside the clamp's reach and no room allowed
    /// to raise it, the move is refused as a contact where it is blocked,
    /// and the refusal is a located plan error.
    #[test]
    fn a_turn_that_cannot_clear_the_clamp_is_refused_where_it_is_blocked() {
        let machine = profiles::named("xyza-table").unwrap();
        let setup = Setup::default();
        let (part, clamp) = meshes();
        let scene = scene(&part, &clamp);
        let assembly = tool();
        let clearance =
            ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
        let (from, to) = ends(&machine, &setup);
        let options = LowerOptions {
            clearance_radius_mm: clearance.clearance_radius_mm(),
            rewind_distance_mm: 0.001,
            ..LowerOptions::default()
        };
        let (op, tool_id) = (OpId("rough".into()), ToolId("em6".into()));
        let context = IndexMoveContext {
            machine: &machine,
            setup: &setup,
            clearance: &clearance,
            // Just beyond where the cut ended, well inside the clamp.
            via: safe_cylinder(&machine, &setup, Some(14.0)),
            options: &options,
            witness: None,
            op: &op,
            tool: &tool_id,
        };
        let error = index_move(&context, Some(from), to).unwrap_err();
        assert!(
            matches!(
                error,
                IndexMoveError::Contact { .. } | IndexMoveError::Machine { .. }
            ),
            "{error:?}"
        );
        let plan_error = error.plan_error(&op);
        assert_eq!(plan_error.kind, PlanErrorKind::CollisionUnresolved);
        assert!(plan_error.location.is_some());
        assert_eq!(
            plan_error.pose_hit.is_some(),
            matches!(error, IndexMoveError::Machine { .. })
        );
        // Told how to look, the refusal names what the tool meets.
        let checker =
            chipwise_contact::ClearanceChecker::new(&scene, &assembly, SweepOptions::default())
                .unwrap();
        let witness = |pose: Pose| {
            let report = checker.pose_report(pose.tip, pose.axis).ok()?.clearance;
            report.worst.filter(|_| !report.ok)
        };
        let context = IndexMoveContext {
            witness: Some(&witness),
            ..context
        };
        let error = index_move(&context, Some(from), to).unwrap_err();
        if let IndexMoveError::Contact { contact, .. } = &error {
            let contact = contact.as_ref().expect("a witness of the contact");
            assert_eq!(contact.obstacle_name, "clamp");
            assert_eq!(contact.obstacle_kind, ObstacleKind::Fixture);
            assert!(error.plan_error(&op).assembly_contact.is_some());
        }
    }

    /// With nothing before it, the move is the approach alone, from the
    /// safe surface above the start along its own axis.
    #[test]
    fn an_operation_starts_with_the_approach_alone() {
        let machine = profiles::named("xyza-table").unwrap();
        let setup = Setup::default();
        let (part, clamp) = meshes();
        let scene = scene(&part, &clamp);
        let assembly = tool();
        let clearance =
            ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
        let (from, _) = ends(&machine, &setup);
        let options = LowerOptions {
            clearance_radius_mm: clearance.clearance_radius_mm(),
            ..LowerOptions::default()
        };
        let (op, tool_id) = (OpId("rough".into()), ToolId("em6".into()));
        let context = IndexMoveContext {
            machine: &machine,
            setup: &setup,
            clearance: &clearance,
            via: safe_cylinder(&machine, &setup, None),
            options: &options,
            witness: None,
            op: &op,
            tool: &tool_id,
        };
        let planned = index_move(&context, None, from.pose).unwrap();
        assert!(!planned.moves.is_empty());
        for motion in &planned.moves {
            assert_eq!(
                motion.from[3..],
                motion.to[3..],
                "the approach turns nothing"
            );
        }
        let last = planned.moves.last().unwrap();
        assert!(
            Point3::new(last.to[0], last.to[1], last.to[2]).distance(from.pose.tip) < 1e-9,
            "{:?}",
            last.to
        );
    }

    /// A post stands out past the safe cylinder in the quarter turn the
    /// nearest winding goes through, and the cylinder may not be raised.
    /// The table goes the other way round, three quarters of a turn, and
    /// the move says so.
    #[test]
    fn the_table_goes_the_long_way_round_a_post_in_the_short_way() {
        let machine = profiles::named("xyza-table").unwrap();
        let setup = Setup::default();
        let (part, _) = meshes();
        // The table's axis runs 20 mm above the bar's. Seen from it the
        // post stands between +Z and +Y, from 42 mm out to beyond the
        // tool's reach, at the station where the cut ended.
        let post = box_mesh(Point3::new(20.0, 30.0, 50.0), Point3::new(30.0, 70.0, 90.0));
        let scene = scene(&part, &post);
        let assembly = tool();
        let clearance =
            ContactPoseClearance::new(&scene, &assembly, None, SweepOptions::default()).unwrap();
        let (from, to) = ends(&machine, &setup);
        let options = LowerOptions {
            clearance_radius_mm: clearance.clearance_radius_mm(),
            rewind_distance_mm: 0.001,
            ..LowerOptions::default()
        };
        let (op, tool_id) = (OpId("rough".into()), ToolId("em6".into()));
        let context = IndexMoveContext {
            machine: &machine,
            setup: &setup,
            clearance: &clearance,
            via: safe_cylinder(&machine, &setup, None),
            options: &options,
            witness: None,
            op: &op,
            tool: &tool_id,
        };
        let planned = index_move(&context, Some(from), to).unwrap();
        assert!(planned.long_way);
        assert!((planned.joints[3] + 270.0).abs() < 1e-9);

        // The short turn really is blocked. No operation-local retry may
        // replace an explicit physical winding with the clear one.
        let pinned = |angle| {
            let mut options = options.clone();
            options.exact_index_windings = true;
            options
                .indexed_rotaries
                .insert(op.0.clone(), [0., 0., 0., angle, 0., 0.]);
            index_move(
                &IndexMoveContext {
                    options: &options,
                    ..context
                },
                Some(from),
                to,
            )
        };
        assert!(matches!(pinned(90.), Err(IndexMoveError::Contact { .. })));
        let exact = pinned(-270.).unwrap();
        assert!(exact.long_way);
        assert_eq!(exact.moves, planned.moves);

        // Turning from one full revolution farther on ends at +90, still
        // a long turn. The winding at the end alone cannot tell us this.
        let mut wound = from;
        wound.joints[3] = 360.;
        let shifted = index_move(&context, Some(wound), to).unwrap();
        assert!(shifted.long_way);
        assert!((shifted.joints[3] - 90.).abs() < 1e-9);

        // Independently bound the assembly's travel about the midpoint
        // of each commanded turn chord to verify the post really clears.
        let kin = machine.kinematics(&setup).unwrap();
        let tip = |q: Joints| Point3::new(q[0], q[1], q[2]);
        let mut previous = from.joints;
        for motion in &planned.moves {
            assert_eq!(previous, motion.from);
            let next = motion.to;
            assert!(next[3] <= previous[3] && machine.rotaries()[0].travel.contains(next[3]));
            if next[3] < previous[3] {
                let mid = std::array::from_fn(|i| previous[i].midpoint(next[i]));
                let axis = Unit3::new(kin.forward(mid).axis.into()).unwrap();
                let travel = tip(previous).distance(tip(next))
                    + clearance.clearance_radius_mm() * (previous[3] - next[3]).to_radians();
                assert!(clearance.pose_margin(tip(mid), axis) > travel / 2.);
            }
            previous = next;
        }
        assert_eq!(previous, planned.joints);
        assert_eq!(tip(previous), to.tip);
    }
}
