//! Machined-slot coupons with independently authored paths from blank stock.

use std::f64::consts::FRAC_PI_2;

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, FaceId, Point3, TriMesh, Unit3};
use chipwise_toolpath::{
    Feed, MachineEvent, Move, MoveKind, MoveTag, OpId, Span, SpindleDirection, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::{
    Case, Error, Operation,
    case::geom_error,
    gate::{Expected, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
};

/// Stable operation ID for the slot path.
pub const SLOT: &str = "mill-slot";
/// Stable operation ID for independent preparation of the open slot.
pub const PREPARE: &str = "prepare-slot";
const TOOL: &str = "flat2";
const RADIUS: f64 = 1.0;
const HALF_X: f64 = 9.0;
const HALF_Y: f64 = 3.0;
const SAFE_Z: f64 = 2.0;
const CUT_FEED: Feed = Feed::PerMinute(360.0);
const ENTRY_FEED: Feed = Feed::PerMinute(120.0);
const FLOOR: &str = "slot-floor";
const SOUTH: &str = "south-wall";
const NORTH: &str = "north-wall";

/// Independent fixed-axis slot coupons.
#[derive(Clone, Copy, Debug)]
pub enum Coupon {
    /// Rounded closed slot exactly as wide as the cutter.
    ClosedWidth,
    /// Slot with an open mouth and a wider track than the cutter.
    OpenNarrow,
    /// Cutter-width blind slot below the chip evacuation threshold.
    DeepClosed,
}

/// Nominal setup-frame slot geometry for a generated-plan acceptance test.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    /// X at the left end cap center or open stock boundary.
    pub start_x: f64,
    /// X at the right end cap center.
    pub end_x: f64,
    /// Distance between the two parallel walls.
    pub width: f64,
    /// True when the left end is open through the stock.
    pub open_start: bool,
    /// Floor Z, relative to the stock top at zero.
    pub floor: f64,
}

impl Coupon {
    /// All slot fixtures for focused verification.
    pub const ALL: [Self; 3] = [Self::ClosedWidth, Self::OpenNarrow, Self::DeepClosed];

    /// Nominal geometry of this coupon.
    pub const fn slot(self) -> Slot {
        match self {
            Self::ClosedWidth => Slot {
                start_x: -6.0,
                end_x: 6.0,
                width: 2.0,
                open_start: false,
                floor: -1.2,
            },
            Self::OpenNarrow => Slot {
                start_x: -HALF_X,
                end_x: 5.0,
                width: 3.0,
                open_start: true,
                floor: -1.5,
            },
            Self::DeepClosed => Slot {
                start_x: -7.0,
                end_x: 7.0,
                width: 2.0,
                open_start: false,
                floor: -6.25,
            },
        }
    }
}

/// Build the mesh, initial blank, handwritten path, and mutation gates.
pub fn coupon(kind: Coupon) -> Result<Case, Error> {
    let (id, title) = match kind {
        Coupon::ClosedWidth => ("coupon/slot-closed-width/flat2", "Closed cutter-width slot"),
        Coupon::OpenNarrow => (
            "coupon/slot-open-narrow/flat2",
            "Open slot with a narrower cutter",
        ),
        Coupon::DeepClosed => ("coupon/slot-deep-closed/flat2", "Deep closed slot"),
    };
    let slot = kind.slot();
    let bottom = slot.floor - 1.0;
    let mut case = Case::from_mesh(
        id,
        title,
        mesh(slot, bottom)?,
        StockShape::Box {
            min: [-HALF_X, -HALF_Y, bottom],
            max: [HALF_X, HALF_Y, 0.0],
        },
    );
    case.tags = ["prismatic", "slot", "blank-stock"]
        .map(str::to_owned)
        .into();
    case.tolerance_mm = 0.04;
    for (id, name) in [FLOOR, SOUTH, NORTH].into_iter().enumerate() {
        case.face_sets
            .insert(name.into(), [FaceId(id as u32)].into());
    }
    case.tools.push(tool(
        TOOL,
        1,
        ToolKind::FlatEndmill,
        2.0 * RADIUS,
        8.0,
        10.0,
        Some((4.0, 2.0)),
    ));
    case.operations
        .push(reference(slot, slot.floor, slot.end_x)?);

    let threshold = Threshold::with_spacing(0.045, 0.7);
    let floor_probe = p(slot.end_x - 0.6, 0.0, slot.floor);
    let wall_probe = |sign: f64| p(0.0, sign * slot.width / 2.0, slot.floor / 2.0);
    case.expectations = vec![
        Expected::surface(
            "analytic/slot-end-floor",
            FLOOR,
            floor_probe,
            Unit3::Z,
            0.0,
            threshold,
        ),
        Expected::surface(
            "analytic/south-wall",
            SOUTH,
            wall_probe(-1.0),
            Unit3::Y,
            0.0,
            threshold,
        ),
        Expected::surface(
            "analytic/north-wall",
            NORTH,
            wall_probe(1.0),
            -Unit3::Y,
            0.0,
            threshold,
        ),
    ];
    case.mutations = mutations(slot, floor_probe);
    Ok(case)
}

/// The open slot with independent preparation leaving radial and axial skins.
pub fn prepared_open() -> Result<Case, Error> {
    let kind = Coupon::OpenNarrow;
    let mut case = coupon(kind)?;
    let mut rough = kind.slot();
    rough.width -= 2.0 * 0.20;
    rough.floor += 0.20;
    let mut preparation = reference(rough, rough.floor, rough.end_x)?;
    preparation.path.op = OpId(PREPARE.into());
    preparation.target_faces.clear();
    case.operations.insert(0, preparation);
    case.mutations.clear();
    Ok(case)
}

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

/// A closed block with a slot described by transverse sections. The stations
/// follow the analytic end radius; every top edge has a matching wall edge.
fn mesh(slot: Slot, bottom: f64) -> Result<TriMesh, Error> {
    let r = slot.width / 2.0;
    let quarter = |center: f64, sign: f64| {
        (1..32).map(move |i| {
            let angle = f64::from(i) * FRAC_PI_2 / 32.0;
            (center + sign * r * angle.cos(), r * angle.sin())
        })
    };
    let mut stations = Vec::new();
    if !slot.open_start {
        stations.extend([(-HALF_X, 0.0), (slot.start_x - r, 0.0)]);
        stations.extend(quarter(slot.start_x, -1.0));
    }
    stations.extend([(slot.start_x, r), (slot.end_x, r)]);
    stations.extend(quarter(slot.end_x, 1.0).rev());
    stations.extend([(slot.end_x + r, 0.0), (HALF_X, 0.0)]);

    let mut mesh = MeshBuilder::default();
    let f = slot.floor;
    let section = |half: f64| [-HALF_Y, -half, half, HALF_Y];
    for pair in stations.windows(2) {
        let [(a, u), (b, v)] = [pair[0], pair[1]];
        let [sa, sb] = [section(u), section(v)];
        for i in 0..3 {
            let [al, ar, bl, br] = [sa[i], sa[i + 1], sb[i], sb[i + 1]];
            let strip = |z| [p(a, al, z), p(b, bl, z), p(b, br, z), p(a, ar, z)];
            let mut underside = strip(bottom);
            underside.reverse();
            mesh.quad(underside, 5);
            match i {
                1 if u > 0.0 || v > 0.0 => mesh.quad(strip(f), 0),
                0 | 2 => mesh.quad(strip(0.0), 3),
                _ => {}
            }
        }
        if u > 0.0 || v > 0.0 {
            mesh.quad([p(a, -u, f), p(a, -u, 0.0), p(b, -v, 0.0), p(b, -v, f)], 1);
            mesh.quad([p(a, u, f), p(b, v, f), p(b, v, 0.0), p(a, u, 0.0)], 2);
        }
        for (lo, hi) in [(bottom, f), (f, 0.0)] {
            mesh.quad(
                [
                    p(a, -HALF_Y, lo),
                    p(b, -HALF_Y, lo),
                    p(b, -HALF_Y, hi),
                    p(a, -HALF_Y, hi),
                ],
                4,
            );
            mesh.quad(
                [
                    p(a, HALF_Y, lo),
                    p(a, HALF_Y, hi),
                    p(b, HALF_Y, hi),
                    p(b, HALF_Y, lo),
                ],
                4,
            );
        }
    }
    for (x, half) in [stations[0], *stations.last().expect("slot end")] {
        for (i, ys) in section(half).windows(2).enumerate() {
            let [a, b] = [ys[0], ys[1]];
            for (lo, hi) in [(bottom, f), (f, 0.0)] {
                if i == 1 && lo == f {
                    continue;
                }
                let mut face = [p(x, a, lo), p(x, a, hi), p(x, b, hi), p(x, b, lo)];
                if x > 0.0 {
                    face.reverse();
                }
                mesh.quad(face, 4);
            }
        }
    }
    mesh.build()
}

fn reference(slot: Slot, floor: f64, end_x: f64) -> Result<Operation, Error> {
    let start_x = if slot.open_start {
        slot.start_x - RADIUS - 0.5
    } else {
        slot.start_x
    };
    let count = (-floor / 0.5).ceil() as u32;
    let first = if slot.open_start {
        floor / f64::from(count)
    } else {
        0.0
    };
    let mut moves = vec![line(
        p(start_x, 0.0, SAFE_Z),
        p(start_x, 0.0, first),
        MoveKind::Plunge,
        ENTRY_FEED,
    )?];
    for level in 1..=count {
        let z = floor * f64::from(level) / f64::from(count);
        if slot.open_start {
            if level > 1 {
                push_line(
                    &mut moves,
                    p(start_x, 0.0, z),
                    MoveKind::Plunge,
                    ENTRY_FEED,
                    false,
                )?;
            }
            push_line(&mut moves, p(end_x, 0.0, z), MoveKind::Cut, CUT_FEED, false)?;
            push_line(
                &mut moves,
                p(start_x, 0.0, z),
                MoveKind::Cut,
                CUT_FEED,
                false,
            )?;
            let side = slot.width / 2.0 - RADIUS;
            push_line(
                &mut moves,
                p(start_x, -side, z),
                MoveKind::Link,
                ENTRY_FEED,
                false,
            )?;
            push_line(
                &mut moves,
                p(end_x, -side, z),
                MoveKind::Cut,
                CUT_FEED,
                false,
            )?;
            moves.push(Move {
                curve: Curve3::arc_from_center(
                    p(end_x, -side, z),
                    p(end_x, side, z),
                    p(end_x, 0.0, z),
                    Unit3::Z,
                    1e-9,
                )
                .map_err(geom_error)?,
                kind: MoveKind::Cut,
                feed: CUT_FEED,
                tag: MoveTag::default(),
            });
            push_line(
                &mut moves,
                p(start_x, side, z),
                MoveKind::Cut,
                CUT_FEED,
                false,
            )?;
            push_line(
                &mut moves,
                p(start_x, 0.0, z),
                MoveKind::Link,
                ENTRY_FEED,
                false,
            )?;
        } else {
            push_line(
                &mut moves,
                p(end_x, 0.0, z),
                MoveKind::Ramp,
                ENTRY_FEED,
                false,
            )?;
            push_line(
                &mut moves,
                p(start_x, 0.0, z),
                MoveKind::Cut,
                CUT_FEED,
                false,
            )?;
            if z < -5.0 && level < count {
                let chip_x = (start_x + end_x) * 0.5;
                push_line(
                    &mut moves,
                    p(chip_x, 0.0, z),
                    MoveKind::Cut,
                    CUT_FEED,
                    false,
                )?;
                push_line(
                    &mut moves,
                    p(chip_x, 0.0, SAFE_Z),
                    MoveKind::Retract,
                    ENTRY_FEED,
                    true,
                )?;
                push_line(
                    &mut moves,
                    p(chip_x, 0.0, z),
                    MoveKind::Link,
                    ENTRY_FEED,
                    true,
                )?;
                push_line(
                    &mut moves,
                    p(start_x, 0.0, z),
                    MoveKind::Cut,
                    CUT_FEED,
                    false,
                )?;
            }
        }
    }
    let retract_x = if slot.open_start {
        start_x
    } else {
        let mid = (start_x + end_x) * 0.5;
        push_line(
            &mut moves,
            p(mid, 0.0, floor),
            MoveKind::Cut,
            CUT_FEED,
            false,
        )?;
        mid
    };
    push_line(
        &mut moves,
        p(retract_x, 0.0, SAFE_Z),
        MoveKind::Retract,
        ENTRY_FEED,
        false,
    )?;
    Ok(Operation {
        path: Toolpath {
            op: OpId(SLOT.into()),
            tool: ToolId(TOOL.into()),
            spans: vec![
                Span::Event(MachineEvent::Spindle {
                    rpm: 8500.0,
                    direction: SpindleDirection::Cw,
                }),
                Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves,
                },
            ],
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: [FLOOR, SOUTH, NORTH].map(str::to_owned).into(),
    })
}

fn push_line(
    moves: &mut Vec<Move>,
    to: Point3,
    kind: MoveKind,
    feed: Feed,
    chip_clearance: bool,
) -> Result<(), Error> {
    let from = moves.last().expect("reference entry").curve.end();
    let mut motion = line(from, to, kind, feed)?;
    motion.tag.chip_clearance = chip_clearance;
    moves.push(motion);
    Ok(())
}

fn mutations(slot: Slot, floor_probe: Point3) -> Vec<Mutation> {
    let op_gate = |gate: String| ExpectedFailure {
        gate,
        window: LocationWindow {
            op_id: Some(SLOT.into()),
            ..LocationWindow::default()
        },
    };
    vec![
        Mutation::new(
            MutationKind::CutterRadiusIgnored,
            "oversized-slot-cutter",
            vec![op_gate("gouge".into())],
            |case| {
                case.tools[0].definition.geometry.diameter = Some(2.0 * (RADIUS + 0.46));
                Ok(())
            },
        ),
        Mutation::new(
            MutationKind::Other,
            "omit-slot-end",
            vec![
                op_gate(format!("leftover/{SLOT}/{FLOOR}")),
                ExpectedFailure {
                    gate: "analytic/slot-end-floor".into(),
                    window: LocationWindow {
                        min_mm: Some(floor_probe - Point3::splat(0.25)),
                        max_mm: Some(p(floor_probe.x + 0.25, 0.25, 0.1)),
                        ..Default::default()
                    },
                },
            ],
            move |case| {
                case.operations[0] = reference(slot, slot.floor, slot.end_x - 2.8)?;
                Ok(())
            },
        ),
    ]
}
