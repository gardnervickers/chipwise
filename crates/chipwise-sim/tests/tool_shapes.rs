//! Every `chipwise-cutter` shape replays in stock with its own meridian.
//!
//! A solid of revolution meets each line square to its axis in one
//! interval, so a straight side cut of length `L` removes the immersed tool
//! volume plus `L` times its silhouette area. Each coupon writes the radius
//! law by hand and integrates it, independent of the cutter library.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use chipwise_cutter::{CutterShape, Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_dexel::{
    stock::{PoseMove, Settings, StockShape},
    tool::{Component, Tool},
};
use chipwise_kinematics::Pose;
use chipwise_sim::verdict::{Simulation, simulate_poses};

const TRAVEL: f64 = 4.0;
const SPACING: f64 = 0.05;

fn side_cut(from: [f64; 3], to: [f64; 3]) -> PoseMove {
    PoseMove {
        from: Pose {
            axis: [0.0, 0.0, 1.0],
            tip: from,
        },
        to: Pose {
            axis: [0.0, 0.0, 1.0],
            tip: to,
        },
        t0: 0.0,
        t1: 1.0,
        line: 1,
        tool: Some(1),
        op: Some(0),
        rapid: false,
    }
}

fn replay(tool: Tool, travel: [[f64; 3]; 2], stock: [[f64; 3]; 2]) -> Simulation {
    simulate_poses(
        &[side_cut(travel[0], travel[1])],
        StockShape::Box {
            min: stock[0],
            max: stock[1],
        },
        &BTreeMap::from([(1, tool)]),
        None,
        Settings {
            spacing: Some(SPACING),
            ..Settings::default()
        },
    )
    .unwrap()
}

/// Simpson's rule on `[low, high]`.
fn integrate(f: impl Fn(f64) -> f64, low: f64, high: f64) -> f64 {
    let n = 20_000;
    let h = (high - low) / f64::from(n);
    let sum: f64 = (0..=n)
        .map(|i| {
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            weight * f(low + h * f64::from(i))
        })
        .sum();
    sum * h / 3.0
}

fn tool(shape: CutterShape, flute: f64) -> Tool {
    Tool::from_shape(1, shape, flute, flute + 2.0, 1.0, &[]).unwrap()
}

/// Sweep `tool` along +X through a slab spanning its cutting heights
/// `[0, height]`, and compare the removed volume with the radius law. The
/// slab stops just short of `height`, where non-cutting surfaces begin.
fn assert_removes(name: &str, tool: Tool, height: f64, radius: impl Fn(f64) -> f64) {
    let height = height - 0.02;
    let reach = (0..=100)
        .map(|i| radius(height * f64::from(i) / 100.0))
        .fold(0.0, f64::max);
    let margin = reach + 1.0;
    let sim = replay(
        tool,
        [[0.0, 0.0, 0.0], [TRAVEL, 0.0, 0.0]],
        [[-margin, -margin, 0.0], [TRAVEL + margin, margin, height]],
    );
    let block = (TRAVEL + 2.0 * margin) * (2.0 * margin) * height;
    let removed = block - sim.summary.remaining_mm3;
    let expected = integrate(|z| PI * radius(z).powi(2), 0.0, height)
        + TRAVEL * integrate(|z| 2.0 * radius(z), 0.0, height);
    assert!(
        (removed - expected).abs() <= 0.003 * expected,
        "{name}: removed {removed:.4} mm³, expected {expected:.4} mm³"
    );
    assert!(sim.collisions.is_empty(), "{name}: {:?}", sim.collisions);
}

#[test]
fn every_cutter_shape_removes_its_own_meridian() {
    let degrees = f64::to_radians;
    assert_removes(
        "flat",
        tool(CutterShape::Flat { diameter: 6.0 }, 4.0),
        4.0,
        |_| 3.0,
    );
    assert_removes(
        "ball",
        tool(CutterShape::Ball { diameter: 6.0 }, 4.0),
        3.0,
        |z| (9.0 - (3.0 - z).powi(2)).max(0.0).sqrt(),
    );
    assert_removes(
        "bull",
        tool(
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 1.0,
            },
            4.0,
        ),
        1.0,
        |z| 2.0 + (1.0 - (1.0 - z).powi(2)).max(0.0).sqrt(),
    );
    let cone = 3.0 / degrees(59.0).tan();
    assert_removes(
        "drill",
        tool(
            CutterShape::Drill {
                diameter: 6.0,
                point_angle: degrees(118.0),
            },
            6.0,
        ),
        cone,
        |z| z * degrees(59.0).tan(),
    );
    assert_removes(
        "chamfer",
        tool(
            CutterShape::Chamfer {
                diameter: 6.0,
                tip_diameter: 1.0,
                half_angle: degrees(45.0),
            },
            4.0,
        ),
        2.5,
        |z| 0.5 + z,
    );
    // The old simulator swept a tapered end mill at its largest diameter.
    assert_removes(
        "tapered flat",
        tool(
            CutterShape::TaperedFlat {
                tip_diameter: 2.0,
                half_angle: degrees(10.0),
                length: 6.0,
            },
            6.0,
        ),
        6.0,
        |z| 1.0 + z * degrees(10.0).tan(),
    );
    let (sin, cos) = degrees(8.0).sin_cos();
    let tangent = 2.0 * (1.0 - sin);
    assert_removes(
        "tapered ball",
        tool(
            CutterShape::TaperedBall {
                ball_diameter: 4.0,
                half_angle: degrees(8.0),
                length: 6.0,
            },
            6.0,
        ),
        6.0,
        |z| {
            if z < tangent {
                (4.0 - (2.0 - z).powi(2)).max(0.0).sqrt()
            } else {
                2.0 * cos + (z - tangent) * degrees(8.0).tan()
            }
        },
    );
    // Lollipop, dovetail and T-slot heads are undercut; the old simulator
    // refused them.
    let neck = 3.0 + 8f64.sqrt();
    assert_removes(
        "lollipop",
        tool(
            CutterShape::Lollipop {
                diameter: 6.0,
                neck_diameter: 2.0,
            },
            8.0,
        ),
        neck,
        |z| (9.0 - (z - 3.0).powi(2)).max(0.0).sqrt(),
    );
    assert_removes(
        "dovetail",
        tool(
            CutterShape::Dovetail {
                diameter: 10.0,
                neck_diameter: 4.0,
                half_angle: degrees(45.0),
                height: 3.0,
            },
            6.0,
        ),
        3.0,
        |z| 5.0 - z,
    );
    assert_removes(
        "t-slot",
        tool(
            CutterShape::TSlot {
                diameter: 10.0,
                width: 3.0,
                neck_diameter: 4.0,
            },
            6.0,
        ),
        3.0,
        |_| 5.0,
    );
    // A corner-rounding cutter: a concave quarter circle of radius 3 from
    // r = 1 at the tip to r = 4, replayed by chords through the arc.
    assert_removes(
        "corner rounding",
        Tool::from_shape(
            1,
            CutterShape::Generic(corner_rounding()),
            3.0,
            6.0,
            8.0,
            &[],
        )
        .unwrap(),
        3.0,
        |z| 4.0 - (9.0 - z * z).max(0.0).sqrt(),
    );
}

fn corner_rounding() -> Profile {
    let cutting = SegmentRole::Cutting;
    Profile::new(vec![
        ProfileSegment::Line {
            start: ProfilePoint::new(0.0, 0.0),
            end: ProfilePoint::new(1.0, 0.0),
            role: cutting,
        },
        ProfileSegment::Arc {
            start: ProfilePoint::new(1.0, 0.0),
            end: ProfilePoint::new(4.0, 3.0),
            center: ProfilePoint::new(4.0, 0.0),
            ccw: false,
            role: cutting,
        },
        ProfileSegment::Line {
            start: ProfilePoint::new(4.0, 3.0),
            end: ProfilePoint::new(4.0, 4.0),
            role: SegmentRole::NonCutting,
        },
    ])
    .unwrap()
}

/// The component that touches a small block of stock as the tool moves
/// 0.1 mm along X, or `None` when nothing but the cutter does.
fn touched(tool: &Tool, block: [[f64; 3]; 2]) -> Option<Component> {
    let sim = replay(tool.clone(), [[0.0; 3], [0.1, 0.0, 0.0]], block);
    assert!(sim.collisions.len() <= 1, "{:?}", sim.collisions);
    sim.collisions.first().map(|collision| collision.component)
}

#[test]
fn a_tapered_holder_is_a_cone_not_its_widest_cylinder() {
    // A 2 mm cutter 5 mm out of a holder whose nose widens from 4 mm to
    // 12 mm over 8 mm: radius 3 at 7 mm above the tip.
    let mut definition = chipwise_tools::Tool {
        id: "flat2".into(),
        kind: chipwise_tools::ToolKind::FlatEndmill,
        geometry: chipwise_tools::Geometry {
            diameter: Some(2.0),
            flute_length: Some(3.0),
            shank_diameter: Some(2.0),
            ..Default::default()
        },
        stickout: Some(5.0),
        ..Default::default()
    };
    definition.holder = Some(chipwise_tools::HolderRef::Inline(chipwise_tools::Holder {
        segments: vec![chipwise_tools::HolderSegment {
            lower_diameter: 4.0,
            upper_diameter: 12.0,
            height: 8.0,
        }],
        ..Default::default()
    }));
    let tool = Tool::from_definition(1, &definition, None).unwrap();
    // Outside the cone, inside the old 6 mm cylinder.
    assert_eq!(touched(&tool, [[4.2, -0.2, 7.0], [4.6, 0.2, 7.4]]), None);
    // Inside the cone.
    assert_eq!(
        touched(&tool, [[2.8, -0.2, 7.0], [3.0, 0.2, 7.4]]),
        Some(Component::Holder)
    );
}

#[test]
fn undercut_heads_cut_while_their_necks_collide() {
    let tslot = tool(
        CutterShape::TSlot {
            diameter: 10.0,
            width: 3.0,
            neck_diameter: 4.0,
        },
        6.0,
    );
    let lollipop = tool(
        CutterShape::Lollipop {
            diameter: 6.0,
            neck_diameter: 2.0,
        },
        8.0,
    );
    // Under the head's upper shoulder: cut by the head, clear of the neck.
    assert_eq!(touched(&tslot, [[3.0, -0.2, 2.0], [4.0, 0.2, 2.8]]), None);
    assert_eq!(touched(&tslot, [[3.0, -0.2, 3.4], [4.0, 0.2, 4.0]]), None);
    assert_eq!(
        touched(&tslot, [[1.2, -0.2, 3.4], [1.8, 0.2, 4.0]]),
        Some(Component::Shank)
    );
    // Above the lollipop's equator the head still cuts.
    assert_eq!(
        touched(&lollipop, [[2.0, -0.2, 4.5], [2.4, 0.2, 5.0]]),
        None
    );
    assert_eq!(
        touched(&lollipop, [[0.6, -0.2, 6.2], [0.9, 0.2, 6.6]]),
        Some(Component::Shank)
    );
}
