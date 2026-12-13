//! #271: replay contacts within the planner's allowed penetration.

use super::*;
use chipwise_cutter::{AssemblyGeometry, Cutter};
use chipwise_geom::Unit3;
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, ToolId};

/// A link along a floor whose skin stands `skin` mm above the tip, on a
/// 10 x 10 x 5 mm block, and the contact the replay reports on it.
fn skim(skin: f64, kind: MoveKind) -> (DexelStock, Toolpath, Assembly, StockContact) {
    let stock = DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::new(0.0, 0.0, 0.0),
            max: Point3::new(10.0, 10.0, 5.0),
        }),
        DexelSettings {
            spacing: Some(0.1),
            finish_tolerance: 0.01,
        },
    )
    .unwrap();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 2.0 }, 6.0).unwrap(),
        AssemblyGeometry {
            stickout: 8.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let z = 5.0 - skin;
    let path = Toolpath {
        op: OpId("rest".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(2.0, 5.0, z), Point3::new(8.0, 5.0, z)).unwrap(),
                kind,
                feed: Feed::PerMinute(5000.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    };
    let contact = StockContact {
        cycle_visit: None,
        kind,
        span: 0,
        item: 0,
        fraction: 0.5,
        tip: Point3::new(5.0, 5.0, z),
        component: Component::Cutter,
    };
    (stock, path, assembly, contact)
}

/// A link skimming a 5 µm skin is within a 0.02 mm allowance; one half a
/// millimetre into the block is not, nor is the shank touching there; and a
/// cut is never this check's business.
#[test]
fn a_link_skimming_a_skin_within_the_tolerance_is_no_collision() {
    let check = |skin, kind, tolerance| {
        let (stock, path, assembly, contact) = skim(skin, kind);
        within_allowance(&stock, &path, &assembly, &contact, tolerance)
    };
    assert!(check(0.005, MoveKind::Link, 0.02));
    assert!(!check(0.5, MoveKind::Link, 0.02));
    assert!(!check(0.005, MoveKind::Cut, 0.02));
    let (stock, path, assembly, mut contact) = skim(0.005, MoveKind::Link);
    contact.component = Component::Shank;
    assert!(!within_allowance(&stock, &path, &assembly, &contact, 0.02));
}
