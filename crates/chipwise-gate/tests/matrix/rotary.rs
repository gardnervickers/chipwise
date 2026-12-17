//! The rotary domain: wrapped pockets, wrapped engraving, rotary roughing and
//! rotary finishing on small bars turned about each machine's part rotary.
//!
//! These strategies plan only from a wrap frame, a cylinder about the rotary
//! that carries the bar. Their tool axis comes from the pattern's own radial
//! poses, under [SolverAxes], or from a guide policy that follows the radial
//! field, as the host's rotary finish asks with [ChartNormal] or a contact
//! [OffsetNormal]. Each cell is probed with every mode the library offers the
//! host, and the modes must agree for one claim to stand for them.

use std::{
    f64::consts::{PI, TAU},
    fmt::Write,
    panic::AssertUnwindSafe,
    sync::atomic::Ordering,
};

use chipwise_camcheck::Fixture;
use chipwise_camcore::{
    axis::{AxisPolicy, ChartNormal, SolverAxes},
    chart::ChartGeometry,
    pattern::{LineDirection, Pattern},
    pipeline::{self, PlanError, PlanErrorKind, PlanOptions, Stage as PlanStage},
};
use chipwise_chain::{self as chain, Failure, FixtureMesh, PlanInput, Stage, capabilities::Expect};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, PointIn, Polyline2, Region2, Rigid,
    SurfaceHint, TriMesh, Unit3, UnitIn, Vec3, VecIn, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{
    Admissible, Joints, Lowered, LoweredItem, MachineModel, MoveFlags, Setup, Source, TcpMotion,
    TcpMove, profiles,
};
use chipwise_ops_prismatic::trace::{self, Engraving, Trace, TracePath};
use chipwise_ops_rotary::{
    finish::{self, FinishStyle, HelicalFinish, OneWayLines, RotaryFinish, RowEntry, SectorRows},
    offset::{AlongTool, OffsetNormal},
    rough::{self, Passes, RotaryLevels},
    wrapped::{WrapFrame, WrappedPocket, pocket},
};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Feed, MoveKind, OpId, Toolpath};

use super::{
    AxisMode, ChartKind, Claim, Domain, MACHINES, Machine, Observation, Observed, Probe, Strategy,
    cell_failure, claimed_cells,
    compare::{Twin, cutting_poses},
    in_domain, panic_message, refusal_code,
};

/// The axis cases of the rotary domain, both required on every machine.
pub(super) const AXES: [AxisMode; 2] = [AxisMode::SolverOwned, AxisMode::Radial];

const RADIAL_LOST: &str = "canonical cutting poses leave the rotary's radial field";
const LOWERED_RADIAL_LOST: &str = "lowered cutting poses leave the rotary's radial field";
const RADIAL_IGNORED: &str = "planner returned cuts without evaluating the radial guide";

/// Angle within which a tool axis counts as square to the rotary, or as the
/// machine's projection of a radial request, in radians: the host's reach
/// tolerance for holding a tool radial.
const ANGLE_RAD: f64 = 1e-6;

/// The rotary a probe turns about, and how far from its axis a tool axis
/// line may pass: zero for a radial pose, the cutter radius for a pocket
/// wall's flank, or a radial guide's contact offset.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wrap {
    origin: Point3,
    axis: Unit3,
    off_axis: f64,
}

impl Wrap {
    /// Cutting poses of the canonical path, as the grid's axis checks read
    /// them. Entries and links, which may ramp through air, are not cuts.
    pub(super) fn canonical_gap(self, probe: &Probe<'_>, path: &Toolpath) -> Option<&'static str> {
        (!self.holds(probe, probe.setup, cutting_poses(path))).then_some(RADIAL_LOST)
    }

    /// Lowered cutting poses must follow the radial field as the canonical
    /// ones do. A lowered move's XYZ is its part-frame tip, and the tool axis
    /// at its joints is read back through the mounting the motion was
    /// lowered for.
    pub(super) fn lowered_gap(
        self,
        probe: &Probe<'_>,
        lowered: &Lowered,
        seated: &Setup,
    ) -> Option<&'static str> {
        let kinematics = probe
            .machine
            .kinematics(seated)
            .expect("kinematics for the successfully lowered setup");
        let poses = lowered
            .moves()
            .filter(|motion| motion.semantic == MoveKind::Cut)
            .flat_map(|motion| [motion.from, motion.to])
            .map(|joints| {
                let [x, y, z, ..] = joints;
                let axis = Vec3::from_array(kinematics.forward(joints).axis);
                (Point3::new(x, y, z), axis)
            });
        (!self.holds(probe, seated, poses)).then_some(LOWERED_RADIAL_LOST)
    }

    /// Whether there are poses and every one holds the tool square to the
    /// rotary, pointing away from it, with its axis line passing the rotary
    /// axis within the allowed offset and the planning tolerance. A radial
    /// guide is a flexible request, so where the machine cannot hold the
    /// radial direction at a tip it may be projected onto the nearest axis
    /// the machine can on `setup`, as any flexible request may.
    fn holds(
        self,
        probe: &Probe<'_>,
        setup: &Setup,
        poses: impl IntoIterator<Item = (Point3, Vec3)>,
    ) -> bool {
        let admissible = Admissible::for_machine(probe.machine, setup);
        let along = self.axis.get();
        let reach = self.off_axis + probe.tolerance.total();
        let mut count = 0_usize;
        let all = poses.into_iter().all(|(tip, axis)| {
            count += 1;
            let from = tip - self.origin;
            let (square, out) = (axis.dot(along), from.dot(axis));
            let off = from.dot(axis.cross(along));
            let field = square.abs() <= ANGLE_RAD && out > 0.0 && off.abs() <= reach;
            let projected = || {
                let radial = Unit3::new(from - along * from.dot(along));
                let axis = Unit3::new(axis);
                radial.zip(axis).is_some_and(|(radial, axis)| {
                    let nearest = admissible.project(radial);
                    nearest.error_rad > ANGLE_RAD && axis.angle_to(&nearest.axis) <= ANGLE_RAD
                })
            };
            let holds = field || probe.axis_case == AxisMode::Radial && projected();
            if !holds {
                eprintln!(
                    "{:?} {:?} about {}: tip {tip} axis {axis}: axial {square:.3e}, \
                     outward {out:.3e}, off the rotary by {off:.3e} of {}",
                    probe.strategy,
                    probe.axis_case,
                    self.axis.get(),
                    self.off_axis,
                );
            }
            holds
        });
        if count == 0 {
            eprintln!(
                "{:?} {:?}: no cutting poses to check",
                probe.strategy, probe.axis_case
            );
        }
        all && count > 0
    }
}

// Round stock 6 mm across and 4 mm long, the bar the coupons are cut from.
const BAR: f64 = 3.0;
const HALF_LENGTH: f64 = 2.0;
const SIDES: u32 = 48;
// A groove all the way round, between shoulders, for the wrapped pocket.
const NECK: f64 = 2.4;
const GROOVE: f64 = 1.0;
// A shaft stepping from one diameter to another, for the rough.
const SHAFT: [f64; 2] = [2.2, 2.6];
const STEP: f64 = -0.4;
// A lobe that is not round, for the finish: its envelope is its widest.
const LOBE: f64 = 2.5;
const ECCENTRICITY: f64 = 0.3;
const ENVELOPE: f64 = LOBE + ECCENTRICITY;
// Depth engraved into the plain bar.
const ENGRAVE: f64 = 0.2;
// Half the chuck's square section, inside the shaft's smaller radius.
const CHUCK: f64 = 1.5;

const FLAT: CutterShape = CutterShape::Flat { diameter: 0.8 };
const BALL: CutterShape = CutterShape::Ball { diameter: 0.8 };
const CUTTER_RADIUS: f64 = 0.4;
const CONTACT_OFFSET: f64 = 0.3;
const FEED: f64 = 240.0;
const PLUNGE: f64 = 80.0;

/// A strategy's part cut from the bar, turned with the bar about the
/// machine's part rotary, and the wrap frame its passes are planned in.
struct Bar {
    strategy: Strategy,
    part: TriMesh,
    stock: AnalyticStock,
    frame: WrapFrame,
    /// The direction the frame's arc zero faces.
    seam: Unit3,
    /// A stub chuck beyond the bar's near end, inside its section, mounted
    /// with it. Only the twins hold the bar in it.
    chuck: TriMesh,
    turn: DQuat,
    /// Unused: every rotary pattern carries its own extent.
    region: Region2,
}

impl Bar {
    fn new(
        strategy: Strategy,
        machine: &MachineModel,
        setup: &Setup,
        tolerance: ToleranceBudget,
    ) -> Self {
        let (part, reference) = match strategy {
            Strategy::WrappedPocket => (
                turned(&[
                    (-HALF_LENGTH, BAR),
                    (-GROOVE, BAR),
                    (-GROOVE, NECK),
                    (GROOVE, NECK),
                    (GROOVE, BAR),
                    (HALF_LENGTH, BAR),
                ]),
                BAR,
            ),
            Strategy::WrappedTrace => (turned(&[(-HALF_LENGTH, BAR), (HALF_LENGTH, BAR)]), BAR),
            Strategy::RotaryRough => (
                turned(&[
                    (-HALF_LENGTH, SHAFT[0]),
                    (STEP, SHAFT[0]),
                    (STEP, SHAFT[1]),
                    (HALF_LENGTH, SHAFT[1]),
                ]),
                BAR,
            ),
            // The host's finish wraps at the envelope of the picked faces.
            Strategy::RotaryFinish => (
                bar(&[-HALF_LENGTH, HALF_LENGTH], |_, angle| {
                    LOBE + ECCENTRICITY * angle.cos()
                }),
                ENVELOPE,
            ),
            _ => unreachable!("{strategy:?} is not in the rotary domain"),
        };
        let axis = part_rotary(machine, setup);
        let turn = DQuat::from_rotation_arc(Vec3::X, axis.get());
        let mount: Twin = Rigid::from_rotation_translation(turn, Vec3::ZERO).unwrap();
        // Arc zero faces the spindle where the bar is square to it, and
        // starts square to both where the bar stands along the spindle.
        let seam = Unit3::new(turn * Vec3::Z).unwrap();
        let blank = StockBlank::Cylinder {
            start: turn * (-HALF_LENGTH * Vec3::X),
            end: turn * (HALF_LENGTH * Vec3::X),
            radius: BAR,
        };
        let jaw = Vec3::new(0.0, CHUCK, CHUCK);
        let near_end = -HALF_LENGTH * Vec3::X;
        let chuck = Fixture::box_from_bounds(
            "chuck",
            near_end - 0.9 * Vec3::X - jaw,
            near_end - 0.2 * Vec3::X + jaw,
        )
        .unwrap()
        .mesh;
        Self {
            strategy,
            part: part.transformed(&mount).unwrap(),
            stock: AnalyticStock::new(blank, tolerance.total()).unwrap(),
            frame: WrapFrame::on_cylinder(Point3::ZERO, axis, reference, seam).unwrap(),
            seam,
            chuck: chuck.transformed(&mount).unwrap(),
            turn,
            region: Region2::rectangle(Point2::new(-1.0, -1.0), Point2::new(1.0, 1.0)).unwrap(),
        }
    }

    /// This bar with its part frame moved by `twin`: the part, its blank and
    /// chuck, and the wrap frame with its seam, and so its chart, together.
    fn moved(&self, twin: &Twin, tolerance: ToleranceBudget) -> Self {
        let point = |p| twin.apply_point(PointIn::new(p)).into_inner();
        let unit = |u| twin.apply_unit(UnitIn::new(u)).into_inner();
        let StockBlank::Cylinder { start, end, radius } = self.stock.blank() else {
            unreachable!("bars are cut from round stock")
        };
        let blank = StockBlank::Cylinder {
            start: point(start),
            end: point(end),
            radius,
        };
        let (origin, axis, seam) = (
            point(self.frame.origin()),
            unit(self.frame.axis()),
            unit(self.seam),
        );
        Self {
            strategy: self.strategy,
            part: self.part.transformed(twin).unwrap(),
            stock: AnalyticStock::new(blank, tolerance.total()).unwrap(),
            frame: WrapFrame::on_cylinder(origin, axis, self.frame.radius(), seam).unwrap(),
            seam,
            chuck: self.chuck.transformed(twin).unwrap(),
            turn: DQuat::from_mat4(&twin.to_matrix()) * self.turn,
            region: self.region.clone(),
        }
    }

    /// The probe of `axis` on this bar, with no policy or wrap yet: each
    /// mode sets its own.
    fn probe<'a>(
        &'a self,
        axis: AxisMode,
        bvh: &'a Bvh<'a>,
        fixtures: &'a [FixtureMesh<'a>],
        machine: &'a MachineModel,
        setup: &'a Setup,
        tolerance: ToleranceBudget,
    ) -> Probe<'a> {
        let chart = self.frame.chart();
        Probe {
            strategy: self.strategy,
            kind: ChartKind::Cylinder,
            chart,
            axis: chart.lift(Point2::ZERO, 0.0).unwrap().normal,
            axis_case: axis,
            policy: &SolverAxes,
            part: &self.part,
            bvh,
            fixtures,
            stock: &self.stock,
            region: &self.region,
            rotation: self.turn,
            machine,
            setup,
            tolerance,
            wrap: None,
        }
    }
}

/// The axis of the rotary that carries the part, as the host wraps about it:
/// the machine's first table rotary. A machine without one keeps the bar
/// along X, square to its spindle.
fn part_rotary(machine: &MachineModel, setup: &Setup) -> Unit3 {
    [Unit3::Z, Unit3::X]
        .into_iter()
        .find_map(|seam| WrapFrame::about_part_rotary(machine, setup, BAR, seam).ok())
        .map_or(Unit3::X, |frame| frame.axis())
}

/// A bar turned to a profile of `(position along X, radius)` corners.
fn turned(profile: &[(f64, f64)]) -> TriMesh {
    let stations: Vec<f64> = profile.iter().map(|corner| corner.0).collect();
    bar(&stations, |station, _| profile[station].1)
}

/// A closed bar along X with flat ends: a ring of points at each station,
/// at `radius(station, angle)` for the angle about +X from +Z, with one
/// face for each band between rings and one for each end.
fn bar(stations: &[f64], radius: impl Fn(usize, f64) -> f64) -> TriMesh {
    let last = stations.len() - 1;
    let ring = |station: usize, step: u32| 2 + station as u32 * SIDES + step % SIDES;
    let mut vertices = vec![
        Point3::new(stations[0], 0.0, 0.0),
        Point3::new(stations[last], 0.0, 0.0),
    ];
    for (station, &x) in stations.iter().enumerate() {
        for step in 0..SIDES {
            let angle = TAU * f64::from(step) / f64::from(SIDES);
            let r = radius(station, angle);
            vertices.push(Point3::new(x, -r * angle.sin(), r * angle.cos()));
        }
    }
    let (mut triangles, mut face_of) = (Vec::new(), Vec::new());
    for step in 0..SIDES {
        for station in 0..last {
            let [a, b] = [ring(station, step), ring(station + 1, step)];
            let [c, d] = [ring(station + 1, step + 1), ring(station, step + 1)];
            triangles.extend([[a, c, b], [a, d, c]]);
            face_of.extend([FaceId(station as u32); 2]);
        }
        triangles.push([0, ring(0, step + 1), ring(0, step)]);
        triangles.push([1, ring(last, step), ring(last, step + 1)]);
        face_of.extend([FaceId(last as u32), FaceId(last as u32 + 1)]);
    }
    let faces = (0..=last as u32 + 1)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    let options = MeshBuildOptions {
        drop_degenerate: true,
        weld_tolerance_mm: None,
    };
    let part = TriMesh::new(vertices, triangles, face_of, faces, options).unwrap();
    assert!(part.is_closed());
    part
}

/// One mode the library offers the host for a strategy.
struct Mode {
    name: &'static str,
    /// Sideways distance a radial guide holds the tool axis from the
    /// rotary axis, as the host's contact offset does.
    offset: f64,
    /// Farthest a tool axis line may pass from the rotary axis.
    off_axis: f64,
    plan: fn(&Probe<'_>) -> Observation,
}

const fn mode(name: &'static str, off_axis: f64, plan: fn(&Probe<'_>) -> Observation) -> Mode {
    Mode {
        name,
        offset: 0.0,
        off_axis,
        plan,
    }
}

fn modes(strategy: Strategy) -> &'static [Mode] {
    // The flank of a pocket's wall pass lies on a radial wall, a cutter
    // radius to its side.
    const POCKET: &[Mode] = &[
        mode("band", CUTTER_RADIUS, |p| {
            let half_turn = PI * BAR;
            pocket(
                p,
                rectangle([-GROOVE, -half_turn], [GROOVE, half_turn]),
                true,
            )
        }),
        mode("local", CUTTER_RADIUS, |p| {
            pocket(p, rectangle([-0.8, -1.5], [0.8, 1.5]), false)
        }),
    ];
    const ENGRAVING: &[Mode] = &[
        mode("ring", 0.0, |p| {
            engrave(p, [0.0, -PI * BAR], [0.0, PI * BAR], 24)
        }),
        mode("helix", 0.0, |p| engrave(p, [-1.2, -2.5], [1.2, 2.5], 8)),
    ];
    const ROUGH: &[Mode] = &[
        mode("along", 0.0, |p| rough(p, Passes::Along)),
        mode("around", 0.0, |p| rough(p, Passes::Around)),
    ];
    const FINISH: &[Mode] = &[
        mode("helix", 0.0, |p| finishing(p, &helix())),
        mode("sector", 0.0, |p| finishing(p, &sector())),
        mode("one-way lines", 0.0, |p| {
            finishing(
                p,
                &OneWayLines {
                    finish: RotaryFinish {
                        style: FinishStyle::Axial,
                        ..layout()
                    },
                    clear_level: CLEAR,
                    ramp_length: 0.5,
                },
            )
        }),
        mode("zigzag lines", 0.0, |p| {
            finishing(
                p,
                &RotaryFinish {
                    style: FinishStyle::Axial,
                    direction: LineDirection::Zigzag,
                    ..layout()
                },
            )
        }),
        Mode {
            name: "offset helix",
            offset: CONTACT_OFFSET,
            off_axis: CONTACT_OFFSET,
            plan: |p| finishing(p, &AlongTool(&helix())),
        },
    ];
    match strategy {
        Strategy::WrappedPocket => POCKET,
        Strategy::WrappedTrace => ENGRAVING,
        Strategy::RotaryRough => ROUGH,
        Strategy::RotaryFinish => FINISH,
        _ => unreachable!("{strategy:?} is not in the rotary domain"),
    }
}

fn rectangle(min: [f64; 2], max: [f64; 2]) -> Region2 {
    Region2::rectangle(Point2::from_array(min), Point2::from_array(max)).unwrap()
}

/// Clear the coupon's groove from the bar's surface to its neck.
fn pocket(probe: &Probe<'_>, region: Region2, around: bool) -> Observation {
    let floor = NECK - BAR;
    let pattern = WrappedPocket {
        region,
        start_level: 0.0,
        final_level: floor,
        stepdown: 0.3,
        stepover: 0.5,
        wall_allowance: 0.0,
        ramp_angle: 5.0_f64.to_radians(),
        wall_pass: true,
        cut_feed_mm_min: FEED,
        around,
        slot_ends: None,
    };
    probe.plan(&pattern, FLAT, pocket::link_options(), |op| {
        op.region = None;
        op.depth = floor;
    })
}

/// A line engraved into the plain bar with the host's engraving pattern:
/// each level plunged in at the surface, and the groove it cuts authorized
/// for planning and for lowering.
fn engrave(probe: &Probe<'_>, from: [f64; 2], to: [f64; 2], segments: u32) -> Observation {
    let [from, to] = [from, to].map(Point2::from_array);
    let points = (0..=segments)
        .map(|i| from.lerp(to, f64::from(i) / f64::from(segments)))
        .collect();
    let pattern = Engraving(vec![Trace {
        path: TracePath::Continuous(Polyline2::new(points).unwrap()),
        start_level: 0.0,
        final_level: -ENGRAVE,
        stepdown: Some(0.1),
        cut_feed_mm_min: FEED,
        plunge_entry_mm_min: Some(PLUNGE),
        ramp_angle_rad: None,
    }]);
    probe.plan_with(
        &pattern,
        BALL,
        trace::link_options(),
        |op| {
            op.region = None;
            op.depth = -ENGRAVE;
        },
        |job, input| {
            let options = PlanOptions {
                trim_setup_fixtures: true,
                ..chain::planning_options(&input.link_options)
            };
            let lowering = PlanInput {
                link_options: input.link_options.clone(),
                cancellation: input.cancellation.clone(),
                ..input
            };
            let (path, removal) =
                chain::with_authorized_removal(job, input, |job, env, linker| {
                    pipeline::resolve_and_link(job, env, linker, &options)
                        .map(|(linked, _)| linked.path)
                })?;
            let ((), scene) =
                chain::with_permitted_removal(job, lowering, &removal, |_, _, _| Ok(()))?;
            Ok((Some(path), scene))
        },
    )
}

/// Rough the bar down onto the stepped shaft, leaving a little on it.
fn rough(probe: &Probe<'_>, passes: Passes) -> Observation {
    let bottom = SHAFT[0] - BAR;
    let pattern = RotaryLevels {
        axial: [-1.4, 1.4],
        start_arc: 0.0,
        top_level: 0.0,
        bottom_level: bottom,
        stepdown: 0.4,
        stepover: 0.6,
        ramp_angle: 5.0_f64.to_radians(),
        passes,
    };
    probe.plan(&pattern, FLAT, rough::link_options(), |op| {
        op.region = None;
        op.depth = bottom;
        op.allowance = 0.05;
    })
}

/// Level clear of the bar, where finishing passes travel back.
const CLEAR: f64 = BAR + 0.5 - ENVELOPE;

/// Finishing rows over the middle of the lobe, guided inside its lowest
/// point as the host lays them.
fn layout() -> RotaryFinish {
    RotaryFinish {
        style: FinishStyle::Rings,
        axial: [-1.0, 1.0],
        start_arc: 0.0,
        sweep: None,
        level: LOBE - ECCENTRICITY - ENVELOPE - 0.5,
        envelope_radius: ENVELOPE,
        stepover: finish::Stepover::Distance(0.4),
        direction: LineDirection::OneWay,
        run_off: [0.0; 2],
    }
}

/// A turn of ramp from the bar onto the lobe, then one helix.
fn helix() -> HelicalFinish {
    HelicalFinish {
        finish: layout(),
        top_level: BAR - ENVELOPE,
        surface: layout().level,
        rows: None,
    }
}

/// One-way arcs across a quarter of the lobe, each ramped onto.
fn sector() -> SectorRows {
    let sweep = 0.25 * TAU * ENVELOPE;
    let rows = vec![-1.0, 0.0, 1.0];
    let entry = RowEntry {
        surface: layout().level,
        ceiling: CLEAR,
    };
    SectorRows {
        finish: RotaryFinish {
            start_arc: -0.5 * sweep,
            sweep: Some(sweep),
            ..layout()
        },
        entries: vec![entry; rows.len()],
        rows,
        clear_level: CLEAR,
    }
}

fn finishing(probe: &Probe<'_>, pattern: &dyn Pattern) -> Observation {
    let level = layout().level;
    let links = {
        let mut policy = finish::link_options();
        policy.transfers.join_contact_transitions = true;
        policy
    };
    probe.plan(pattern, BALL, links, |op| {
        op.region = None;
        op.depth = level;
    })
}

/// One mode planned on a cell. A radial guide must have been asked for the
/// axis of any cuts it returns.
fn observe_mode(probe: Probe<'_>, bar: &Bar, mode: &Mode) -> Observation {
    let radial = Observed::new(ChartNormal);
    let offset = Observed::new(OffsetNormal {
        origin: bar.frame.origin(),
        direction: bar.frame.axis(),
        offset: mode.offset,
    });
    let policy: &dyn AxisPolicy = match probe.axis_case {
        AxisMode::SolverOwned => &SolverAxes,
        AxisMode::Radial if mode.offset == 0.0 => &radial,
        AxisMode::Radial => &offset,
        AxisMode::Fixed | AxisMode::LeadLean => {
            unreachable!("the rotary domain probes only its own axis cases")
        }
    };
    let wrap = Wrap {
        origin: bar.frame.origin(),
        axis: bar.frame.axis(),
        off_axis: mode.off_axis,
    };
    let probe = Probe {
        policy,
        wrap: Some(wrap),
        ..probe
    };
    let actual = std::panic::catch_unwind(AssertUnwindSafe(|| (mode.plan)(&probe)))
        .unwrap_or_else(|payload| Observation::Panic(panic_message(payload)));
    let evaluated = [&radial.evaluated, &offset.evaluated]
        .iter()
        .any(|flag| flag.load(Ordering::Relaxed));
    if probe.axis_case == AxisMode::Radial && matches!(actual, Observation::Pass(_)) && !evaluated {
        Observation::Gap(RADIAL_IGNORED)
    } else {
        actual
    }
}

/// One observation for a cell from each mode's: theirs when every mode
/// passed or every mode refused with the same typed code, and otherwise each
/// mode named with what it observed.
fn combine(mut observed: Vec<(&'static str, Observation)>) -> Observation {
    let outcome = |actual: &Observation| match actual {
        Observation::Pass(_) => Some("pass".to_owned()),
        Observation::Refuse(error) => refusal_code(error).map(str::to_owned),
        _ => None,
    };
    let first = outcome(&observed[0].1);
    let agree = first.is_some() && observed.iter().all(|(_, actual)| outcome(actual) == first);
    if observed.len() == 1 || agree {
        return observed.swap_remove(0).1;
    }
    Observation::Modes(observed)
}

#[test]
fn rotary_capability_matrix() {
    // Claim errors fail the gate after every probe has still run.
    let strategies = in_domain(Domain::Rotary);
    let (claims, mut failures) = claimed_cells(&strategies, Strategy::claims);
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let setup = Setup::default();
    let machines = MACHINES.map(|(machine, name)| (machine, profiles::named(name).unwrap()));
    let mut table = format!("{:<14}", "Strategy");
    for axis in AXES {
        write!(&mut table, " | {:<11}", format!("{axis:?}")).unwrap();
    }
    for strategy in strategies {
        write!(&mut table, "\n{:<14}", strategy.name()).unwrap();
        let bars = machines
            .each_ref()
            .map(|(_, machine)| Bar::new(strategy, machine, &setup, tolerance));
        let bvhs = bars.each_ref().map(|bar| Bvh::new(&bar.part));
        for axis in AXES {
            let mut results = String::new();
            for (((catalogued, machine), bar), bvh) in machines.iter().zip(&bars).zip(&bvhs) {
                let cell = (strategy, ChartKind::Cylinder, axis, *catalogued);
                // Every cell of the domain is required.
                let claim = claims[&cell];
                let probe = bar.probe(axis, bvh, &[], machine, &setup, tolerance);
                let observed = modes(strategy)
                    .iter()
                    .map(|mode| (mode.name, observe_mode(probe, bar, mode)))
                    .collect();
                let actual = combine(observed);
                results.push(actual.symbol());
                failures.extend(cell_failure(cell, claim, &actual));
            }
            write!(&mut table, " | {results:<11}").unwrap();
        }
    }
    eprintln!(
        "Machine order within each cell: {}\n\
         P = Pass, R = typed Refuse, U = Refuse without a finding, G = Gap, \
         ? = invalid probe, M = modes differ\n\
         {table}",
        MACHINES.map(|(_, name)| name).join(", "),
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each machine's bar turns about the rotary the host wraps about, and its
/// wrap frame's arc zero is square to that rotary.
#[test]
fn bars_turn_about_each_machines_part_rotary() {
    let setup = Setup::default();
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    // A: about X. Table-table: about C, the first rotary, along Z. No
    // rotary: along X, square to the spindle.
    for ((_, name), expected) in MACHINES.into_iter().zip([Vec3::X, Vec3::X, Vec3::Z]) {
        let machine = profiles::named(name).unwrap();
        let bar = Bar::new(Strategy::WrappedTrace, &machine, &setup, tolerance);
        let axis = bar.frame.axis().get();
        assert!(axis.distance(expected) < 1e-12, "{name}: {axis}");
        let seam = bar
            .frame
            .chart()
            .lift(Point2::ZERO, 0.0)
            .unwrap()
            .normal
            .get();
        assert!(seam.dot(axis).abs() < 1e-12, "{name}: seam {seam}");
        // Every vertex of the plain bar is on the bar's surface or an end.
        for &vertex in bar.part.vertices() {
            let (along, radius) = bar.frame.cylindrical(vertex);
            assert!(along.abs() <= HALF_LENGTH + 1e-9, "{name}: {vertex}");
            assert!(
                radius < 1e-9 || (radius - BAR).abs() < 1e-9,
                "{name}: {vertex}"
            );
        }
    }
}

/// Lowered cuts are held to the whole radial field, read as each move's
/// part-frame tip with the seated machine's tool axis at its joints. On
/// every machine a tool radial at its tip holds, while the same square axis
/// at a tip a quarter turn round the bar, or on its far side, does not
/// unless the machine cannot hold the radial there. Where a rotary carries
/// the bar, turning it a twelfth holds with the tip turned too, and fails
/// with the tip left where it was. Without cuts there is no evidence.
#[test]
fn lowered_cuts_follow_the_radial_field_not_only_square_to_it() {
    let setup = Setup::default();
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    for (_, name) in MACHINES {
        let machine = profiles::named(name).unwrap();
        let bar = Bar::new(Strategy::WrappedTrace, &machine, &setup, tolerance);
        let bvh = Bvh::new(&bar.part);
        let chart = bar.frame.chart();
        let kinematics = machine.kinematics(&setup).unwrap();
        let admissible = Admissible::for_machine(&machine, &setup);
        let (origin, along) = (bar.frame.origin(), bar.frame.axis().get());
        let axis_at = |joints: Joints| Vec3::from_array(kinematics.forward(joints).axis);
        // The first mounting of quarter turns that holds the tool square.
        let base = (0..8_u32)
            .map(|turns| {
                std::array::from_fn(|i| 90.0 * f64::from(i >= 3 && turns >> (i - 3) & 1 == 1))
            })
            .find(|&joints: &Joints| axis_at(joints).dot(along).abs() <= ANGLE_RAD)
            .unwrap_or_else(|| panic!("{name}: no mounting holds the tool square to the bar"));
        let radial = axis_at(base);
        // Joints with the tip on the bar's surface in `direction`, `shift`
        // along it.
        let at = |direction: Vec3, shift: f64, joints: Joints| -> Joints {
            let tip = origin + direction * BAR + along * shift;
            [tip.x, tip.y, tip.z, joints[3], joints[4], joints[5]]
        };
        let stroke = |direction, joints| [at(direction, -1.0, joints), at(direction, 1.0, joints)];
        let lowered = |kind: MoveKind, poses: &[Joints]| Lowered {
            items: poses
                .windows(2)
                .map(|pair| {
                    LoweredItem::Move(TcpMove {
                        motion: TcpMotion::Linear,
                        semantic: kind,
                        from: pair[0],
                        to: pair[1],
                        feed: Feed::PerMinute(FEED),
                        spindle_rpm: None,
                        start_s: 0.0,
                        duration_s: 0.0,
                        achievable_duration_s: None,
                        tool: 0,
                        op: 0,
                        stations: Box::default(),
                        source: Source { span: 0, index: 0 },
                        tag: None,
                        flags: MoveFlags::default(),
                    })
                })
                .collect(),
            ..Lowered::default()
        };
        // A twelfth turn of the rotary carrying the bar, which keeps the tool
        // square and turns it about the bar.
        let turned = (3..6).find_map(|slot| {
            let mut joints = base;
            joints[slot] += 30.0;
            let axis = axis_at(joints);
            (axis.dot(along).abs() <= ANGLE_RAD
                && (axis.dot(radial) - 30.0_f64.to_radians().cos()).abs() <= ANGLE_RAD)
                .then_some((joints, axis))
        });
        let carried = [Unit3::Z, Unit3::X]
            .into_iter()
            .any(|seam| WrapFrame::about_part_rotary(&machine, &setup, BAR, seam).is_ok());
        assert_eq!(
            turned.is_some(),
            carried,
            "{name}: turning the bar's rotary"
        );

        for axis_case in AXES {
            let probe = Probe {
                strategy: Strategy::WrappedTrace,
                kind: ChartKind::Cylinder,
                chart,
                axis: chart.lift(Point2::ZERO, 0.0).unwrap().normal,
                axis_case,
                policy: &SolverAxes,
                part: &bar.part,
                bvh: &bvh,
                fixtures: &[],
                stock: &bar.stock,
                region: &bar.region,
                rotation: bar.turn,
                machine: &machine,
                setup: &setup,
                tolerance,
                wrap: None,
            };
            let wrap = Wrap {
                origin,
                axis: bar.frame.axis(),
                off_axis: 0.0,
            };
            let holds = |kind, poses: &[Joints]| {
                wrap.lowered_gap(&probe, &lowered(kind, poses), &setup)
                    .is_none()
            };
            // A radial guide may be projected where the machine cannot hold
            // the radial direction at the tip.
            let projects = |direction: Vec3| {
                axis_case == AxisMode::Radial
                    && admissible.project(Unit3::new(direction).unwrap()).error_rad > ANGLE_RAD
            };
            let context = format!("{name} {axis_case:?}");
            assert!(
                holds(MoveKind::Cut, &stroke(radial, base)),
                "{context}: radial"
            );
            for wrong in [along.cross(radial), -radial] {
                assert_eq!(
                    holds(MoveKind::Cut, &stroke(wrong, base)),
                    projects(wrong),
                    "{context}: square tool at a tip toward {wrong}"
                );
            }
            // Only cutting moves are evidence, and there must be some.
            assert!(!holds(MoveKind::Cut, &[]), "{context}: no moves");
            assert!(
                !holds(MoveKind::Rapid, &stroke(radial, base)),
                "{context}: no cuts"
            );
            if let Some((joints, axis)) = turned {
                assert!(
                    holds(MoveKind::Cut, &stroke(axis, joints)),
                    "{context}: turned"
                );
                // The rotary carrying the bar can hold any radial, so a
                // radial guide is never projected here.
                assert!(
                    !projects(radial) && !projects(along.cross(radial)),
                    "{context}"
                );
                let away = holds(MoveKind::Cut, &stroke(radial, joints));
                assert_eq!(away, projects(radial), "{context}: turned away");
                // One wrong pose among good ones is enough.
                let mut mixed = stroke(axis, joints).to_vec();
                mixed.push(at(radial, 0.0, joints));
                let mixed = holds(MoveKind::Cut, &mixed);
                assert_eq!(mixed, projects(radial), "{context}: one pose turned away");
            }
        }
    }
}

/// The rotary domain probes each of its strategies on the cylinder only,
/// with solver-owned and radial axes, on every machine. A missing cell is
/// probed without an expectation; a duplicate, or a claim on any other
/// chart or axis case, fails before probing. Grid strategies are never
/// probed with the radial axis.
#[test]
fn rotary_claims_are_checked_against_their_own_domain() {
    use AxisMode::{Fixed, LeadLean, Radial, SolverOwned};
    use ChartKind::{Cylinder, Plane, Tilted};
    use Machine::{Xyz, XyzaTable, XyzacTableTable};

    let rotary = in_domain(Domain::Rotary);
    let grid = in_domain(Domain::Grid);
    assert_eq!(rotary.len() + grid.len(), Strategy::ALL.len());
    assert!(!rotary.is_empty() && rotary.iter().all(|s| !grid.contains(s)));

    let strategy = rotary[0];
    let mut complete = Vec::new();
    for axis in [SolverOwned, Radial] {
        for (machine, _) in MACHINES {
            complete.push((Cylinder, axis, machine, Expect::Pass));
        }
    }
    let (probed, errors) = claimed_cells(&[strategy], |_| complete.as_slice());
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(probed.len(), 6);
    assert!(probed.values().all(Option::is_some));

    let mut broken: Vec<Claim> = complete
        .iter()
        .copied()
        .filter(|claim| (claim.1, claim.2) != (Radial, Xyz))
        .collect();
    broken.extend([
        (
            Cylinder,
            SolverOwned,
            XyzaTable,
            Expect::RefuseCode("plan.unreachable"),
        ),
        (Cylinder, Fixed, XyzaTable, Expect::Pass),
        (Cylinder, LeadLean, XyzacTableTable, Expect::Pass),
        (Plane, SolverOwned, XyzaTable, Expect::Pass),
        (Tilted, Radial, XyzacTableTable, Expect::Pass),
    ]);
    let (probed, errors) = claimed_cells(&[strategy], |_| broken.as_slice());
    let name = format!("{strategy:?}");
    assert_eq!(
        errors,
        [
            format!("duplicate row for ({name}, Cylinder, SolverOwned, XyzaTable)"),
            format!("no probe for claimed ({name}, Cylinder, Fixed, XyzaTable)"),
            format!("no probe for claimed ({name}, Cylinder, LeadLean, XyzacTableTable)"),
            format!("no probe for claimed ({name}, Plane, SolverOwned, XyzaTable)"),
            format!("no probe for claimed ({name}, Tilted, Radial, XyzacTableTable)"),
        ]
    );
    assert_eq!(probed.len(), 6);
    assert_eq!(probed[&(strategy, Cylinder, Radial, Xyz)], None);

    let other = grid[0];
    let radial: &[Claim] = &[(Cylinder, Radial, XyzaTable, Expect::Pass)];
    let (probed, errors) = claimed_cells(&[other], |_| radial);
    assert_eq!(
        errors,
        [format!(
            "no probe for claimed ({other:?}, Cylinder, Radial, XyzaTable)"
        )]
    );
    assert_eq!(probed.len(), 18);
}

/// A cell's modes stand for it together only when they agree on a pass or
/// on one exact typed code. Otherwise each is named, and only a claim
/// naming every mode's own outcome in order holds; a gap never does.
#[test]
fn modes_that_differ_need_a_claim_for_each_mode() {
    let refuse = |kind| {
        let error = PlanError::new(
            &OpId("matrix/rotary".into()),
            PlanStage::Pattern,
            None,
            kind,
            "refused",
        );
        Observation::Refuse(Failure {
            stage: Stage::Plan,
            detail: error.to_string(),
            finding: Some(Box::new(error.finding())),
            plan_error: Some(Box::new(error)),
        })
    };
    let pass = || Observation::Pass(Box::default());
    let invalid = || refuse(PlanErrorKind::InvalidInput);
    let conflict = || refuse(PlanErrorKind::AxisPolicyConflict);
    let code = Expect::RefuseCode("plan.invalid_input");

    const CONFLICTING: Expect = Expect::RefuseCode("plan.axis_policy_conflict");
    let each = Expect::Modes(&[("helix", Expect::Pass), ("sector", CONFLICTING)]);

    assert_eq!(
        combine(vec![("a", pass()), ("b", pass())]).mismatch(Expect::Pass),
        None
    );
    assert_eq!(
        combine(vec![("a", invalid()), ("b", invalid())]).mismatch(code),
        None
    );
    // Agreeing modes are claimed as one outcome, never mode by mode.
    let agreeing = combine(vec![("helix", pass()), ("sector", pass())]);
    assert!(agreeing.mismatch(each).is_some());
    for observed in [
        vec![("a", pass()), ("b", invalid())],
        vec![("a", invalid()), ("b", conflict())],
        vec![
            ("a", Observation::Gap(RADIAL_LOST)),
            ("b", Observation::Gap(RADIAL_LOST)),
        ],
    ] {
        let actual = combine(observed);
        assert_eq!(actual.symbol(), 'M');
        assert!(actual.mismatch(Expect::Pass).is_some());
        assert!(actual.mismatch(code).is_some());
    }
    let differing = || combine(vec![("helix", pass()), ("sector", conflict())]);
    assert_eq!(
        differing().detail(),
        "modes differ: helix: pass; sector: refusal code plan.axis_policy_conflict \
         (Plan: matrix/rotary (Pattern) — refused)"
    );
    assert_eq!(differing().mismatch(each), None);
    // A wrong code, a missing or renamed mode, or another order fails.
    for claim in [
        Expect::Modes(&[
            ("helix", Expect::Pass),
            ("sector", Expect::RefuseCode("plan.clearance")),
        ]),
        Expect::Modes(&[("helix", Expect::Pass)]),
        Expect::Modes(&[("ring", Expect::Pass), ("sector", CONFLICTING)]),
        Expect::Modes(&[("sector", CONFLICTING), ("helix", Expect::Pass)]),
    ] {
        assert!(differing().mismatch(claim).is_some(), "{claim}");
    }
    let gapped = combine(vec![
        ("helix", pass()),
        ("sector", Observation::Gap(RADIAL_LOST)),
    ]);
    assert!(
        gapped
            .mismatch(Expect::Modes(&[
                ("helix", Expect::Pass),
                ("sector", Expect::Pass)
            ]))
            .is_some()
    );
}

/// Each rotary job re-expressed in a part frame moved by a rigid transform,
/// with its mounting turned back so the machine holds the same work, must
/// cut that work the same way: canonical and lowered motion, feeds, tool
/// axes and rotary winding. The bar is held in its chuck, and the part,
/// blank, chuck and wrap frame with its seam move together.
#[path = "rotary/twins.rs"]
mod twins;

/// Whether `strategy` has a twin test of its own in `rotary/twins.rs`.
pub(super) fn twinned(strategy: Strategy) -> bool {
    twins::TWINNED.contains(&strategy)
}
